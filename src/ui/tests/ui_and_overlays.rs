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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
                let prof_1v1 = find_rect("1v1");
                let has_stream = output.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) => matches!(t.galley.job.text.as_str(), "Стрим" | "Stream"),
                    _ => false,
                });
                assert!(!has_stream, "removed Stream profile must not appear in topbar ({theme:?}/{lang:?})");
                let studio = find_rect(if compact { lang.t("Редактор", "Editor") } else { lang.t("Редактор HUD", "HUD Editor") });
                let move_btn = find_rect(if compact { lang.t("Позиции", "Move") } else { lang.t("Позиции", "Move HUD") });
                let dbd_only = find_rect(if compact { "DBD" } else { lang.t("Только DBD", "DBD Only") });
                let hide_obs = find_rect("OBS");
                let lang_btn = find_rect(if lang.is_en() { "EN" } else { "RU" });

                // Strict left-to-right non-overlapping order across the Top Command Bar
                assert!(brand.right() < prof_surv.left() - 6.0, "Brand overlaps profiles ({size:?}): {brand:?} vs {prof_surv:?}");
                assert!(prof_surv.right() < prof_1v1.left(), "Profiles misordered: {prof_surv:?} vs {prof_1v1:?}");
                assert!(prof_1v1.right() < studio.left() - 6.0, "Profiles overlap utility buttons ({size:?}): {prof_1v1:?} vs {studio:?}");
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        from_intro: false,
        match_gen: 0,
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
        from_intro: false,
        match_gen: 0,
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
        from_intro: false,
        match_gen: 0,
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
        from_intro: true,
        match_gen: 0,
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
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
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
        ("preview_google_swf.png", UiTheme::Graphite, Tab::Swf, 0u8),
        ("preview_glass_swf.png", UiTheme::LiquidGlass, Tab::Swf, 1u8),
    ] {
        app.shared.write_or_recover().cfg.ui_theme = theme;
        app.shared.write_or_recover().cfg.swf_nick = "Professional".into();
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

    // Render OPEN Winstreak character dropdown under Windows Light Theme (`system_theme = Some(Light)`)
    // in both Graphite and Liquid Glass so visual QA verifies popup background + Cyrillic search + rows directly.
    for (file, theme, bg_mode) in [
        ("preview_streak_dropdown_light_os.png", UiTheme::Graphite, 0u8),
        ("preview_streak_dropdown_glass_light_os.png", UiTheme::LiquidGlass, 1u8),
    ] {
        let drop_ctx = egui::Context::default();
        let mut drop_store = TexStore(HashMap::new());
        configure_theme(&drop_ctx, theme);
        app.shared.write_or_recover().cfg.ui_theme = theme;
        app.shared.write_or_recover().cfg.streak_character = "The Blight".into();
        app.streak_char_search = "Вескер".into();
        app.tab = Tab::StreakCrosshair;
        let run_light_step = |ctx: &egui::Context,
                              app: &mut DbdSuiteApp,
                              frame: &mut eframe::Frame,
                              store: &mut TexStore,
                              t: f64,
                              events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                system_theme: Some(egui::Theme::Light),
                time: Some(t),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            let out = ctx.run(input, |ctx| eframe::App::update(app, ctx, frame));
            store.apply(&out.textures_delta);
            out
        };
        let mut out0 = run_light_step(&drop_ctx, &mut app, &mut frame, &mut drop_store, 0.0, vec![]);
        for step in 1..4 {
            out0 = run_light_step(&drop_ctx, &mut app, &mut frame, &mut drop_store, step as f64 * 0.1, vec![]);
        }
        let combo_txt = crate::i18n::format_character_name("The Blight", UiLang::Ru);
        let mut combo_pt = None;
        fn find_txt(shape: &egui::Shape, want: &str, out: &mut Option<egui::Pos2>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == want => *out = Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(v) => for s in v { find_txt(s, want, out); },
                _ => {}
            }
        }
        for cs in &out0.shapes { find_txt(&cs.shape, combo_txt, &mut combo_pt); }
        let pt = combo_pt.expect("locate Winstreak ComboBox for dropdown preview");
        let _ = run_light_step(&drop_ctx, &mut app, &mut frame, &mut drop_store, 0.5, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        let _ = run_light_step(&drop_ctx, &mut app, &mut frame, &mut drop_store, 0.55, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        let out_open = run_light_step(&drop_ctx, &mut app, &mut frame, &mut drop_store, 0.6, vec![]);
        let prims = drop_ctx.tessellate(out_open.shapes, 1.0);
        rasterize(&prims, &drop_store, w, h, bg_mode).save(out_dir.join(file)).unwrap();
        app.streak_char_search.clear();
    }

    // Also render SWF at minimum 860x580 width & in Connected state, plus Settings UpToDate shortcut state
    {
        app.shared.write_or_recover().cfg.ui_theme = UiTheme::Graphite;
        app.shared.write_or_recover().cfg.swf_nick = "Professional".into();
        app.shared.write_or_recover().cfg.swf_last_invite = "K7M9P2".into();
        app.tab = Tab::Swf;
        let min_w = 860u32;
        let min_h = 580u32;
        let min_size = egui::vec2(min_w as f32, min_h as f32);
        let mut last_prims = Vec::new();
        for step in 0..6 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                time: Some(step as f64 * 0.12),
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            store.apply(&out.textures_delta);
            last_prims = ctx.tessellate(out.shapes, 1.0);
        }
        rasterize(&last_prims, &store, min_w, min_h, 0).save(out_dir.join("preview_google_swf_min860.png")).unwrap();

        // Connected SWF state
        let _ = app.shared.write_or_recover().swf.start_direct_host(
            "127.0.0.1",
            "127.0.0.1",
            0,
            "Professional".into(),
            Some("K7M9P2".into()),
        );
        for step in 0..4 {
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
        rasterize(&last_prims, &store, w, h, 0).save(out_dir.join("preview_google_swf_connected.png")).unwrap();
        app.shared.write_or_recover().swf.leave();

        // Settings tab with ShortcutStatus::UpToDate + synced note
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_theme = UiTheme::Graphite;
            s.desktop_shortcut_status = Some(crate::desktop_shortcut::ShortcutStatus::UpToDate);
            s.desktop_shortcut_note = Some((false, "Ярлык на рабочем столе обновлён до v4.9.4.".into()));
        }
        app.tab = Tab::Settings;
        for step in 0..4 {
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
        rasterize(&last_prims, &store, w, h, 0).save(out_dir.join("preview_google_settings_shortcut_uptodate.png")).unwrap();

        // Also render Liquid Glass SWF over bright background + Connected Direct Host at 860x580 + Settings Outdated at 860x580
        app.shared.write_or_recover().cfg.ui_theme = UiTheme::LiquidGlass;
        app.shared.write_or_recover().cfg.swf_nick = "Professional".into();
        app.shared.write_or_recover().cfg.swf_last_invite.clear();
        app.tab = Tab::Swf;
        for step in 0..4 {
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
        rasterize(&last_prims, &store, w, h, 2).save(out_dir.join("preview_glass_swf_bright_bg.png")).unwrap();

        app.shared.write_or_recover().cfg.ui_theme = UiTheme::Graphite;
        let _ = app.shared.write_or_recover().swf.start_direct_host(
            "127.0.0.1",
            "192.168.100.123",
            0,
            "Professional".into(),
            Some("K7M9P2".into()),
        );
        for step in 0..4 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                time: Some(step as f64 * 0.12),
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            store.apply(&out.textures_delta);
            last_prims = ctx.tessellate(out.shapes, 1.0);
        }
        rasterize(&last_prims, &store, min_w, min_h, 0).save(out_dir.join("preview_google_swf_connected_min860.png")).unwrap();
        app.shared.write_or_recover().swf.leave();

        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_theme = UiTheme::Graphite;
            s.desktop_shortcut_status = Some(crate::desktop_shortcut::ShortcutStatus::Outdated);
            s.desktop_shortcut_syncing = false;
            s.desktop_shortcut_note = None;
        }
        app.tab = Tab::Settings;
        for step in 0..4 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                time: Some(step as f64 * 0.12),
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            store.apply(&out.textures_delta);
            last_prims = ctx.tessellate(out.shapes, 1.0);
        }
        rasterize(&last_prims, &store, min_w, min_h, 0).save(out_dir.join("preview_google_settings_min860_outdated.png")).unwrap();

        // Extract 256px PNG frame from generated desktop shortcut ICO for visual check
        let ico = crate::desktop_shortcut::render_app_icon_ico().unwrap();
        if ico.len() > 6 + 5 * 16 {
            let entry_off = 6 + 4 * 16; // 5th frame = 256px
            let len = u32::from_le_bytes(ico[entry_off + 8..entry_off + 12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(ico[entry_off + 12..entry_off + 16].try_into().unwrap()) as usize;
            std::fs::write(out_dir.join("preview_app_icon_256.png"), &ico[off..off + len]).unwrap();
        }

        // Visual previews for Tutorial Offer & interactive Spotlight steps (Graphite + Liquid Glass + min 860x580)
        for (file, theme, lang, bg_mode, sz_w, sz_h, stage_opt) in [
            ("preview_tutorial_offer_graphite.png", UiTheme::Graphite, UiLang::Ru, 0u8, w, h, None),
            ("preview_tutorial_offer_glass.png", UiTheme::LiquidGlass, UiLang::Ru, 1u8, w, h, None),
            ("preview_tutorial_offer_glass_bright.png", UiTheme::LiquidGlass, UiLang::En, 2u8, w, h, None),
            ("preview_tutorial_step0_profiles.png", UiTheme::Graphite, UiLang::Ru, 0u8, w, h, Some(0usize)),
            ("preview_tutorial_step1_topbar_min860.png", UiTheme::Graphite, UiLang::Ru, 0u8, min_w, min_h, Some(1usize)),
            ("preview_tutorial_step2_sidebar_glass.png", UiTheme::LiquidGlass, UiLang::Ru, 1u8, w, h, Some(2usize)),
            ("preview_tutorial_step3_bloodweb.png", UiTheme::Graphite, UiLang::Ru, 0u8, w, h, Some(3usize)),
            ("preview_tutorial_step4_status_min860.png", UiTheme::LiquidGlass, UiLang::Ru, 1u8, min_w, min_h, Some(4usize)),
            ("preview_tutorial_step5_done.png", UiTheme::Graphite, UiLang::Ru, 0u8, w, h, Some(5usize)),
        ] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
            }
            app.tab = Tab::Bloodweb;
            if let Some(target_step) = stage_opt {
                app.start_tutorial_from_settings(&ctx);
                for _ in 0..target_step {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(sz_w as f32, sz_h as f32))),
                        events: vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    };
                    let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                    store.apply(&out.textures_delta);
                }
            } else {
                let mut fresh_cfg = Config::default();
                app.tutorial = TutorialState::for_startup(&mut fresh_cfg, false).0;
            }
            let sz = egui::vec2(sz_w as f32, sz_h as f32);
            for pass in 0..5 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                    time: Some(10.0 + pass as f64 * 0.15),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                store.apply(&out.textures_delta);
                last_prims = ctx.tessellate(out.shapes, 1.0);
            }
            rasterize(&last_prims, &store, sz_w, sz_h, bg_mode)
                .save(out_dir.join(file))
                .unwrap();
        }
        app.tutorial = TutorialState::inactive();

        // Visual previews for recommended-setting badges & sidebar profile recommendations across all templates at 860px
        for (file, theme, lang, tab, profile, bg_mode, sz_w, sz_h) in [
            ("preview_rec_bloodweb_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Bloodweb, Some(ModeProfileId::PublicSurvivor), 0u8, min_w, min_h),
            ("preview_rec_bloodweb_min860_en.png", UiTheme::Graphite, UiLang::En, Tab::Bloodweb, Some(ModeProfileId::PublicSurvivor), 0u8, min_w, min_h),
            ("preview_rec_map_min860.png", UiTheme::Graphite, UiLang::Ru, Tab::Map, Some(ModeProfileId::PublicSurvivor), 0u8, min_w, 920u32),
            ("preview_rec_ds_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Ds, Some(ModeProfileId::PublicKiller), 0u8, min_w, 660u32),
            ("preview_rec_ds_min860_en.png", UiTheme::Graphite, UiLang::En, Tab::Ds, Some(ModeProfileId::PublicKiller), 0u8, min_w, 660u32),
            ("preview_rec_perks_min860_en.png", UiTheme::LiquidGlass, UiLang::En, Tab::TeammatePerks, Some(ModeProfileId::PublicSurvivor), 1u8, min_w, min_h),
            ("preview_rec_pablo_min860_glass.png", UiTheme::LiquidGlass, UiLang::Ru, Tab::Pablo, Some(ModeProfileId::PublicSurvivor), 2u8, min_w, 720u32),
            ("preview_rec_1v1_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Timer1v1, Some(ModeProfileId::OneVOne), 0u8, min_w, 940u32),
            ("preview_rec_1v1_min860_en.png", UiTheme::Graphite, UiLang::En, Tab::Timer1v1, Some(ModeProfileId::OneVOne), 0u8, min_w, 940u32),
            ("preview_rec_swf_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Swf, Some(ModeProfileId::PublicSurvivor), 0u8, min_w, 1280u32),
            ("preview_rec_swf_min860_glass.png", UiTheme::LiquidGlass, UiLang::Ru, Tab::Swf, Some(ModeProfileId::PublicKiller), 1u8, min_w, 1280u32),
            ("preview_rec_streak_min860.png", UiTheme::Graphite, UiLang::Ru, Tab::StreakCrosshair, Some(ModeProfileId::PublicKiller), 0u8, min_w, 960u32),
            ("preview_rec_settings_min860_glass.png", UiTheme::LiquidGlass, UiLang::Ru, Tab::Settings, None, 1u8, min_w, 1360u32),
        ] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
                if let Some(id) = profile {
                    let _ = s.apply_mode_profile(id);
                } else {
                    s.cfg.active_profile = None;
                }
                s.cfg.auto_score_enabled = true;
            }
            app.tab = tab;
            let sz = egui::vec2(sz_w as f32, sz_h as f32);
            for pass in 0..8 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                    time: Some(20.0 + pass as f64 * 0.12),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                store.apply(&out.textures_delta);
                last_prims = ctx.tessellate(out.shapes, 1.0);
            }
            rasterize(&last_prims, &store, sz_w, sz_h, bg_mode)
                .save(out_dir.join(file))
                .unwrap();
        }

        // Visual previews for Version Rollback card, Show Recommendations OFF, and 3-profile top bar at 860px
        let rb_notes = "## 🇷🇺 Что нового в v4.9.3\n- **Стабильность** — проверенный релиз.\n---\n## 🇬🇧 What's New in v4.9.3\n- **Stability** — verified release.";
        for (file, theme, lang, tab, show_rec, show_rb, bg_mode, sz_w, sz_h) in [
            ("preview_settings_rollback_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Settings, true, true, 0u8, min_w, 920u32),
            ("preview_settings_rollback_min860_en_glass.png", UiTheme::LiquidGlass, UiLang::En, Tab::Settings, false, true, 1u8, min_w, 920u32),
            ("preview_bloodweb_rec_off_min860_ru.png", UiTheme::Graphite, UiLang::Ru, Tab::Bloodweb, false, false, 0u8, min_w, min_h),
        ] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
                s.cfg.show_recommendations = show_rec;
                let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
            }
            app.tab = tab;
            app.updater = if show_rb {
                crate::updater::Updater::new(crate::updater::Status::RollbackAvailable(
                    crate::updater::test_release("4.9.3", rb_notes, 41_500_000),
                ))
            } else {
                crate::updater::Updater::new(crate::updater::Status::Idle)
            };
            let sz = egui::vec2(sz_w as f32, sz_h as f32);
            for pass in 0..8 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                    time: Some(30.0 + pass as f64 * 0.12),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                store.apply(&out.textures_delta);
                last_prims = ctx.tessellate(out.shapes, 1.0);
            }
            rasterize(&last_prims, &store, sz_w, sz_h, bg_mode)
                .save(out_dir.join(file))
                .unwrap();
        }

        // Visual previews for Topbar Feature Search + Reset Positions popover + Edit Mode banner
        app.updater = crate::updater::Updater::new(crate::updater::Status::Idle);
        #[derive(Clone, Copy)]
        enum PreviewToolMode {
            ResetPopover,
            SearchQuick,
            SearchQuery(&'static str),
            EditBanner,
        }
        for (file, theme, lang, mode, bg_mode, sz_w, sz_h) in [
            (
                "preview_topbar_reset_min860_ru_google.png",
                UiTheme::Graphite,
                UiLang::Ru,
                PreviewToolMode::ResetPopover,
                0u8,
                860u32,
                580u32,
            ),
            (
                "preview_topbar_reset_1200_en_glass.png",
                UiTheme::LiquidGlass,
                UiLang::En,
                PreviewToolMode::ResetPopover,
                1u8,
                1200u32,
                700u32,
            ),
            (
                "preview_topbar_search_quick_min860_ru_google.png",
                UiTheme::Graphite,
                UiLang::Ru,
                PreviewToolMode::SearchQuick,
                0u8,
                860u32,
                580u32,
            ),
            (
                "preview_topbar_search_query_1200_ru_glass.png",
                UiTheme::LiquidGlass,
                UiLang::Ru,
                PreviewToolMode::SearchQuery("сброс"),
                1u8,
                1200u32,
                700u32,
            ),
            (
                "preview_topbar_search_query_min860_en_glass_bright.png",
                UiTheme::LiquidGlass,
                UiLang::En,
                PreviewToolMode::SearchQuery("crosshair"),
                2u8,
                860u32,
                580u32,
            ),
            (
                "preview_edit_mode_banner_min860_ru_google.png",
                UiTheme::Graphite,
                UiLang::Ru,
                PreviewToolMode::EditBanner,
                0u8,
                860u32,
                580u32,
            ),
        ] {
            app.topbar_tools.close_all();
            app.topbar_tools.reset_feedback = None;
            ctx.memory_mut(|m| m.stop_text_input());
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
                s.cfg.show_recommendations = true;
                let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
                s.cfg.map.x = 340;
                s.cfg.map.y = 140;
                s.cfg.map_corner_preset = 0;
                s.cfg.ds.x = 720;
                s.cfg.ds.y = 280;
                s.cfg.ds_position_mode = 2;
                s.layout_studio_mode = false;
                s.cfg.edit_mode = matches!(mode, PreviewToolMode::EditBanner);
            }
            app.tab = Tab::Map;
            match mode {
                PreviewToolMode::ResetPopover => app.topbar_tools.open_reset_positions(),
                PreviewToolMode::SearchQuick => app.topbar_tools.open_search(),
                PreviewToolMode::SearchQuery(q) => {
                    app.topbar_tools.open_search();
                    app.topbar_tools.search_query = q.to_owned();
                }
                PreviewToolMode::EditBanner => {}
            }
            let sz = egui::vec2(sz_w as f32, sz_h as f32);
            for pass in 0..8 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                    time: Some(40.0 + pass as f64 * 0.12),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                store.apply(&out.textures_delta);
                last_prims = ctx.tessellate(out.shapes, 1.0);
            }
            rasterize(&last_prims, &store, sz_w, sz_h, bg_mode)
                .save(out_dir.join(file))
                .unwrap();
        }
        app.topbar_tools.close_all();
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

fn new_test_ui_app(cfg: Config, tab: Tab) -> DbdSuiteApp {
    static SHARED_BW: std::sync::OnceLock<(Arc<IconCatalog>, Arc<BloodwebDetector>)> =
        std::sync::OnceLock::new();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let (bw_catalog, bw_detector) = SHARED_BW.get_or_init(|| {
        (
            Arc::new(IconCatalog::load(&root)),
            Arc::new(BloodwebDetector::load(&root)),
        )
    });
    let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    DbdSuiteApp {
        bw_catalog: bw_catalog.clone(),
        bw_detector: bw_detector.clone(),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root,
        tab,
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
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    }
}

#[test]
fn swf_room_card_and_settings_shortcut_layout_aligned_and_within_bounds() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(Config::default(), Tab::Swf);
    let mut frame = eframe::Frame::_new_kittest();

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            for size in [egui::vec2(860.0, 960.0), egui::vec2(1040.0, 960.0)] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                    s.cfg.swf_nick = "Professional".into();
                    s.cfg.swf_last_invite.clear();
                }
                app.tab = Tab::Swf;
                let mut output = egui::FullOutput::default();
                for _ in 0..2 {
                    let mut input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(1.0);
                    output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                }

                // Every non-empty painted label inside the content area must stay strictly within window width.
                for shape in &output.shapes {
                    if let egui::Shape::Text(t) = &shape.shape {
                        if t.galley.job.text.trim().is_empty() {
                            continue;
                        }
                        let r = t.visual_bounding_rect();
                        if !r.is_finite() {
                            continue;
                        }
                        assert!(
                            r.right() <= size.x - 4.0,
                            "SWF text {:?} overflows right edge ({:.1} > {:.1}) at {size:?}/{theme:?}/{lang:?}",
                            t.galley.job.text,
                            r.right(),
                            size.x - 4.0
                        );
                    }
                }

                let create_lbl = lang.t("Создать комнату", "Create Room");
                let join_lbl = lang.t("Подключиться", "Join");
                let create_rects: Vec<egui::Rect> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text == create_lbl => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .collect();
                let join_rect = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text == join_lbl => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing join button {join_lbl:?}"));

                // Create CTA button & Join CTA button must align horizontally on the same baseline
                // (side-by-side balanced pods instead of jagged mismatched rows).
                let create_btn_rect = create_rects
                    .iter()
                    .copied()
                    .max_by(|a, b| a.center().y.total_cmp(&b.center().y))
                    .unwrap_or_else(|| panic!("missing create button {create_lbl:?}"));
                assert!(
                    (create_btn_rect.center().y - join_rect.center().y).abs() <= 2.5,
                    "Create button (y={:.1}) and Join button (y={:.1}) should share the same horizontal baseline ({theme:?}/{lang:?}/{size:?})",
                    create_btn_rect.center().y,
                    join_rect.center().y
                );
                assert!(
                    create_btn_rect.right() < join_rect.left() - 24.0,
                    "Create button ({create_btn_rect:?}) and Join button ({join_rect:?}) should sit in separate side-by-side pods"
                );
                // Create button text must be horizontally centered inside the left pod (not left-aligned against pod edge).
                let pod_title_rect = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.galley.job.text == lang.t("Новая комната", "New Room") =>
                        {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("missing left pod title");
                assert!(
                    create_btn_rect.left() > pod_title_rect.left() + 24.0,
                    "Create button text ({create_btn_rect:?}) must be centered inside button, not flush-left with title ({pod_title_rect:?})"
                );

                // Settings tab must expose the Desktop Shortcut section within bounds.
                app.tab = Tab::Settings;
                for _ in 0..2 {
                    let mut input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(1.0);
                    output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                }
                let shortcut_lbl = lang.t("Ярлык на рабочем столе", "Desktop Shortcut");
                let shortcut_rect = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text == shortcut_lbl => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        panic!("missing desktop shortcut row {shortcut_lbl:?} on Settings ({theme:?}/{lang:?})")
                    });
                assert!(shortcut_rect.right() <= size.x - 4.0);
            }
        }
    }
}

#[test]
fn swf_connected_direct_invite_and_long_join_input_stay_within_bounds_at_min_860x580() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(Config::default(), Tab::Swf);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let find_text = |shapes: &[egui::epaint::ClippedShape], needle: &str| -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                _ => None,
            }
        }
        shapes.iter().find_map(|cs| walk(&cs.shape, needle))
    };

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            // 1. Disconnected with a long Direct VPN invite pasted into the Join input at 860x580 (with scrollbar!)
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
                s.cfg.swf_nick = "Professional".into();
                s.cfg.swf_last_invite = "dbdswf://192.168.100.123:47717/K7M9P2".into();
                s.swf.leave();
            }
            app.tab = Tab::Swf;
            let mut output = egui::FullOutput::default();
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            }
            let create_lbl = lang.t("Создать комнату", "Create Room");
            let join_lbl = lang.t("Подключиться", "Join");
            let create_rect = find_text(&output.shapes, create_lbl).expect("create button");
            let join_rect = find_text(&output.shapes, join_lbl).expect("join button");
            assert!(
                (create_rect.center().y - join_rect.center().y).abs() <= 2.5,
                "Create (y={:.1}) and Join (y={:.1}) misaligned at 860x580 with long invite ({theme:?}/{lang:?})",
                create_rect.center().y,
                join_rect.center().y
            );
            assert!(
                join_rect.right() <= min_size.x - 16.0,
                "Join button {:?} overflows card/window right edge at 860x580 ({theme:?}/{lang:?})",
                join_rect
            );

            // 2. Connected Direct Host with a long LAN/VPN IP invite at 860x580
            let invite = app
                .shared
                .write_or_recover()
                .swf
                .start_direct_host(
                    "127.0.0.1",
                    "192.168.100.123",
                    0,
                    "Professional".into(),
                    Some("K7M9P2".into()),
                )
                .unwrap();
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            }
            let copy_lbl = lang.t("Копировать", "Copy");
            let leave_lbl = lang.t("Выйти", "Leave");
            let invite_rect = find_text(&output.shapes, &invite).expect("direct invite pill");
            let copy_rect = find_text(&output.shapes, copy_lbl).expect("copy button");
            let leave_rect = find_text(&output.shapes, leave_lbl).expect("leave button");
            let copy_half_w = if lang.is_en() { 43.0 } else { 52.0 };
            let leave_half_w = if lang.is_en() { 40.0 } else { 43.0 };
            let copy_btn_left = copy_rect.center().x - copy_half_w;
            let copy_btn_right = copy_rect.center().x + copy_half_w;
            let leave_btn_left = leave_rect.center().x - leave_half_w;
            let leave_btn_right = leave_rect.center().x + leave_half_w;
            assert!(
                leave_btn_right <= min_size.x - 16.0,
                "Leave button outer right ({leave_btn_right:.1}) overflows right edge at 860x580 ({theme:?}/{lang:?})"
            );
            assert!(
                copy_btn_right <= leave_btn_left - 4.0,
                "Copy button outer right ({copy_btn_right:.1}) overlaps Leave button outer left ({leave_btn_left:.1}) at 860x580 ({theme:?}/{lang:?})"
            );
            assert!(
                invite_rect.right() <= copy_btn_left - 6.0,
                "Invite ({invite_rect:?}) overlaps Copy button outer left ({copy_btn_left:.1}) at 860x580 ({theme:?}/{lang:?})"
            );
            app.shared.write_or_recover().swf.leave();
        }
    }
}

#[test]
fn styled_text_input_does_not_steal_focus_behind_foreground_modal() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.swf_nick = "Nick".into();
    let mut app = new_test_ui_app(cfg, Tab::Swf);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1040.0, 680.0);

    // Warmup frame without modal to locate the exact Nickname input rect
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
    }
    let nick_rect = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Nick" => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("locate Nick text inside styled_text_input");
    // Click on the right-side padding area of the Nickname frame while a foreground Update Modal is open
    let click_pos = egui::pos2(nick_rect.right() + 40.0, nick_rect.center().y);

    // Open foreground Update Modal (scrim covers the entire window, blocking background input!)
    app.updater.status = crate::updater::Status::Available(crate::updater::test_release(
        "5.0.0",
        "Release notes",
        1024 * 1024,
    ));
    let render_events = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| eframe::App::update(app, ctx, frame));
    };
    render_events(&ctx, &mut app, &mut frame, vec![]);
    render_events(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    render_events(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    render_events(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Text("Z".into())],
    );
    assert_eq!(
        app.shared.read_or_recover().cfg.swf_nick,
        "Nick",
        "styled_text_input behind foreground modal scrim must NOT steal focus on click"
    );
}

#[test]
fn settings_shortcut_row_handles_syncing_state_and_two_button_width_at_860x580() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(Config::default(), Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let find_text = |shapes: &[egui::epaint::ClippedShape], needle: &str| -> Option<egui::Rect> {
        shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
            _ => None,
        })
    };

    // 1. Outdated & UpToDate states with 2 buttons at 860x580 must not collide with hint or overflow!
    for (status, left_ru, left_en) in [
        (crate::desktop_shortcut::ShortcutStatus::Outdated, "Обновить", "Update"),
        (crate::desktop_shortcut::ShortcutStatus::UpToDate, "Обновить", "Refresh"),
    ] {
        for lang in [UiLang::Ru, UiLang::En] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_lang = lang;
                s.desktop_shortcut_syncing = false;
                s.desktop_shortcut_status = Some(status.clone());
            }
            let mut out = egui::FullOutput::default();
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                    ..Default::default()
                };
                out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            }
            let update_lbl = lang.t(left_ru, left_en);
            let remove_lbl = lang.t("Удалить", "Remove");
            let update_rect = find_text(&out.shapes, update_lbl).expect("left shortcut button");
            let remove_rect = find_text(&out.shapes, remove_lbl).expect("remove shortcut button");
            let update_btn_left = update_rect.left() - 12.0;
            let remove_btn_right = remove_rect.right() + 12.0;
            assert!(
                remove_btn_right <= min_size.x - 16.0,
                "Remove button ({remove_btn_right:.1}) overflows right edge at 860x580 ({status:?}/{lang:?})"
            );
            assert!(
                update_rect.right() + 12.0 < remove_rect.left() - 12.0,
                "Left btn ({update_rect:?}) and Remove ({remove_rect:?}) overlap at 860x580 ({status:?}/{lang:?})"
            );
            for cs in &out.shapes {
                if let egui::Shape::Text(t) = &cs.shape {
                    let txt = t.galley.job.text.as_str();
                    if txt == update_lbl || txt == remove_lbl {
                        continue;
                    }
                    let r = t.visual_bounding_rect();
                    if r.is_finite()
                        && (r.center().y - update_rect.center().y).abs() < 22.0
                        && r.left() < update_rect.left()
                    {
                        assert!(
                            r.right() <= update_btn_left - 6.0,
                            "Shortcut row text {:?} (right={:.1}) collides with left button outer left ({:.1}) at 860x580 ({status:?}/{lang:?})",
                            txt,
                            r.right(),
                            update_btn_left
                        );
                    }
                }
            }
        }
    }

    // 2. While startup/background sync is running (`desktop_shortcut_syncing == true`, status == None),
    //    Settings MUST NOT falsely display "Создать ярлык" / "Create Shortcut" and must show syncing state!
    for lang in [UiLang::Ru, UiLang::En] {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
            s.desktop_shortcut_status = None;
            s.desktop_shortcut_syncing = true;
        }
        let mut out = egui::FullOutput::default();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
                ..Default::default()
            };
            out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
        }
        assert!(
            find_text(&out.shapes, lang.t("Создать ярлык", "Create Shortcut")).is_none(),
            "Settings must not falsely show Create Shortcut while startup sync is still in progress ({lang:?})"
        );
        assert!(
            find_text(&out.shapes, lang.t("Синхронизация…", "Syncing…")).is_some(),
            "Settings must display Syncing indicator while startup sync is in progress ({lang:?})"
        );
    }
}

#[test]
fn tutorial_first_run_offer_only_triggers_once_and_never_after_updates() {
    let mut fresh_cfg = Config::default();
    let (fresh_state, fresh_migrated) = TutorialState::for_startup(&mut fresh_cfg, false);
    assert_eq!(
        fresh_state.stage(),
        TutorialStage::Offer,
        "fresh install must offer tutorial on first launch"
    );
    assert!(!fresh_migrated);
    assert!(!fresh_cfg.tutorial_prompt_seen);

    // Post-update startup even WITHOUT a prior settings.json must suppress the Offer AND
    // permanently migrate `tutorial_prompt_seen = true` so the NEXT normal launch never prompts!
    let mut post_update_cfg = Config::default();
    let (post_update_state, post_update_migrated) =
        TutorialState::for_startup(&mut post_update_cfg, true);
    assert_eq!(
        post_update_state.stage(),
        TutorialStage::Inactive,
        "post-update startup must never offer the first-run tutorial"
    );
    assert!(
        post_update_migrated && post_update_cfg.tutorial_prompt_seen,
        "post-update startup with unset flag must persist tutorial_prompt_seen=true for future launches"
    );
    let next_launch_state = TutorialState::for_startup(&mut post_update_cfg, false).0;
    assert_eq!(
        next_launch_state.stage(),
        TutorialStage::Inactive,
        "subsequent normal launch after an update must never offer the tutorial"
    );

    let mut seen_cfg = Config {
        tutorial_prompt_seen: true,
        ..Config::default()
    };
    let (seen_state, seen_migrated) = TutorialState::for_startup(&mut seen_cfg, false);
    assert_eq!(
        seen_state.stage(),
        TutorialStage::Inactive,
        "already-seen config must never re-offer the tutorial on startup"
    );
    assert!(!seen_migrated);

    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(Config::default(), Tab::Bloodweb);
    app.tutorial = TutorialState::for_startup(&mut Config::default(), false).0;
    let mut frame = eframe::Frame::_new_kittest();

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let collect_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                    out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    };

    // 1. Offer card renders cleanly within bounds in both themes, languages, and window sizes.
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for (lang, welcome, skip_lbl, start_lbl) in [
            (UiLang::Ru, "Добро пожаловать в DBD Overlay", "Пропустить", "Начать обучение"),
            (UiLang::En, "Welcome to DBD Overlay", "Skip", "Start Tutorial"),
        ] {
            for size in [egui::vec2(860.0, 580.0), egui::vec2(1060.0, 710.0)] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                }
                let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
                let out = run(&ctx, &mut app, &mut frame, size, vec![]);
                let labels = collect_labels(&out.shapes);
                for needle in [welcome, skip_lbl, start_lbl] {
                    let r = labels
                        .iter()
                        .find(|(t, _)| t == needle)
                        .unwrap_or_else(|| panic!("missing offer label {needle:?} ({theme:?}/{lang:?}/{size:?})"))
                        .1;
                    assert!(
                        r.left() >= 0.0 && r.right() <= size.x - 4.0 && r.bottom() <= size.y - 4.0,
                        "offer label {needle:?} out of bounds: {r:?} in {size:?}"
                    );
                }
                let skip_r = labels.iter().find(|(t, _)| t == skip_lbl).unwrap().1;
                let start_r = labels.iter().find(|(t, _)| t == start_lbl).unwrap().1;
                assert!(
                    skip_r.right() + 24.0 < start_r.left(),
                    "offer footer buttons overlapped ({theme:?}/{lang:?}): skip={skip_r:?}, start={start_r:?}"
                );
                // Feature pod titles must stack vertically ABOVE their descriptions (never side-by-side narrow ribbons!).
                let pod_title = lang.t("Редактор HUD", "HUD Editor");
                let pod_desc_snip = lang.t("Позиции", "Drag");
                let pod_title_r = labels
                    .iter()
                    .find(|(t, r)| t == pod_title && r.top() > 120.0)
                    .expect("offer middle feature pod title")
                    .1;
                let pod_desc_r = labels
                    .iter()
                    .find(|(t, r)| t.contains(pod_desc_snip) && r.top() > 120.0)
                    .expect("offer middle feature pod description")
                    .1;
                assert!(
                    pod_desc_r.top() >= pod_title_r.bottom() + 2.0 && pod_desc_r.width() >= 90.0,
                    "offer feature pod description must stack below title across full pod width ({theme:?}/{lang:?}): title={pod_title_r:?}, desc={pod_desc_r:?}"
                );
            }
        }
    }

    // 2. Switching RU -> EN inside the Offer keeps the offer open and updates UI language live.
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::Graphite;
        s.cfg.ui_lang = UiLang::Ru;
    }
    let size = egui::vec2(960.0, 640.0);
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let out = run(&ctx, &mut app, &mut frame, size, vec![]);
    // Pick the RU pill inside the foreground Offer dialog (y > 46, below top command bar).
    let offer_ru_pos = collect_labels(&out.shapes)
        .into_iter()
        .find_map(|(t, r)| (t == "RU" && r.top() > 46.0).then_some(r.center()))
        .expect("RU language pill inside welcome offer");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(offer_ru_pos),
            egui::Event::PointerButton {
                pos: offer_ru_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: offer_ru_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.shared.read_or_recover().cfg.ui_lang, UiLang::En);
    assert_eq!(app.tutorial.stage(), TutorialStage::Offer);

    // 3. Clicking "Skip" marks tutorial_prompt_seen = true, closes offer, and persists to isolated test config!
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let out = run(&ctx, &mut app, &mut frame, size, vec![]);
    let skip_pos = collect_labels(&out.shapes)
        .into_iter()
        .find_map(|(t, r)| (t == "Skip").then_some(r.center()))
        .expect("Skip button in welcome offer");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(skip_pos),
            egui::Event::PointerButton {
                pos: skip_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: skip_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Inactive);
    assert!(app.shared.read_or_recover().cfg.tutorial_prompt_seen);
    let persisted = Config::load();
    assert!(
        persisted.tutorial_prompt_seen,
        "skipping tutorial must immediately persist tutorial_prompt_seen=true"
    );

    // 4. Closing app via on_exit while Offer was visible also persists tutorial_prompt_seen=true.
    let mut exit_app = new_test_ui_app(Config::default(), Tab::Bloodweb);
    exit_app.tutorial = TutorialState::for_startup(&mut Config::default(), false).0;
    let _ = run(&ctx, &mut exit_app, &mut frame, size, vec![]);
    assert!(exit_app.tutorial.was_shown);
    assert!(!exit_app.shared.read_or_recover().cfg.tutorial_prompt_seen);
    eframe::App::on_exit(&mut exit_app, None);
    assert!(
        exit_app.shared.read_or_recover().cfg.tutorial_prompt_seen,
        "closing window after seeing welcome offer must mark tutorial_prompt_seen=true"
    );

    // 5. Clicking "Start Tutorial" on fresh Offer persists tutorial_prompt_seen=true immediately
    //    and enters Step(0), plus Liquid Glass registers the modal plate geometry.
    let mut start_app = new_test_ui_app(
        Config {
            ui_theme: UiTheme::LiquidGlass,
            ui_lang: UiLang::Ru,
            ..Config::default()
        },
        Tab::Bloodweb,
    );
    start_app.tutorial = TutorialState::for_startup(&mut Config::default(), false).0;
    let _ = run(&ctx, &mut start_app, &mut frame, size, vec![]);
    let (out, surfaces) = crate::glass_scene::collect(|| run(&ctx, &mut start_app, &mut frame, size, vec![]));
    assert!(
        surfaces.iter().any(|s| s.w >= 400 && s.h >= 250),
        "Liquid Glass Offer dialog must register its glass plate surface: {surfaces:?}"
    );
    let start_pos = collect_labels(&out.shapes)
        .into_iter()
        .find_map(|(t, r)| (t == "Начать обучение").then_some(r.center()))
        .expect("Start Tutorial button in Offer");
    let _ = run(
        &ctx,
        &mut start_app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(start_pos),
            egui::Event::PointerButton {
                pos: start_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: start_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(start_app.tutorial.stage(), TutorialStage::Step(0));
    assert!(
        start_app.shared.read_or_recover().cfg.tutorial_prompt_seen,
        "starting tutorial from Offer must immediately mark tutorial_prompt_seen=true"
    );
}

#[test]
fn tutorial_interactive_tour_steps_spotlight_hotkeys_keyboard_and_settings_replay() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.hotkeys.insert("profile_next".into(), "Alt+P".into());
    cfg.hotkeys.insert("bw_start_pause".into(), "F7".into());
    cfg.hotkeys.insert("bw_stop".into(), String::new());
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    {
        let mut s = app.shared.write_or_recover();
        s.layout_studio_mode = true;
        s.cfg.edit_mode = true;
        s.hotkey_editing = true;
    }
    app.editing_hotkey = Some("edit".into());
    app.confirm_profile_reset = Some((ModeProfileId::OneVOne, Instant::now()));
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let collect_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                    out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    };

    // 1. Settings row (title + hint) renders cleanly at minimum 860px width in RU & EN without colliding with its action button.
    let settings_size = egui::vec2(860.0, 710.0);
    for (lang, row_title, row_hint, btn_lbl) in [
        (
            UiLang::Ru,
            "Обучение по оверлею",
            "Интерактивный тур по профилям, редактору HUD и модулям",
            "Запустить обучение",
        ),
        (
            UiLang::En,
            "Overlay Tutorial",
            "Interactive tour of profiles, HUD editor, and modules",
            "Start Tutorial",
        ),
    ] {
        app.shared.write_or_recover().cfg.ui_lang = lang;
        let _ = run(&ctx, &mut app, &mut frame, settings_size, vec![]);
        let out = run(&ctx, &mut app, &mut frame, settings_size, vec![]);
        let labels = collect_labels(&out.shapes);
        let title_r = labels
            .iter()
            .find(|(t, _)| t == row_title)
            .unwrap_or_else(|| panic!("missing Settings row {row_title:?}"))
            .1;
        let hint_r = labels
            .iter()
            .find(|(t, _)| t == row_hint)
            .unwrap_or_else(|| panic!("missing Settings hint {row_hint:?}"))
            .1;
        let btn_r = labels
            .iter()
            .find(|(t, _)| t == btn_lbl)
            .unwrap_or_else(|| panic!("missing Settings button {btn_lbl:?}"))
            .1;
        let btn_outer_left = btn_r.left() - 12.0;
        let btn_outer_right = btn_r.right() + 12.0;
        assert!(
            title_r.right() < btn_outer_left - 8.0
                && hint_r.right() < btn_outer_left - 8.0
                && btn_outer_right <= settings_size.x - 16.0,
            "Settings tutorial row layout broken at 860w ({lang:?}): title={title_r:?}, hint={hint_r:?}, btn={btn_r:?}"
        );
    }

    // 2. Clicking "Запустить обучение" jumps directly to Step 0 and clears conflicting overlay/edit states.
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    let _ = run(&ctx, &mut app, &mut frame, settings_size, vec![]);
    let out = run(&ctx, &mut app, &mut frame, settings_size, vec![]);
    let start_pos = collect_labels(&out.shapes)
        .into_iter()
        .find_map(|(t, r)| (t == "Запустить обучение").then_some(r.center()))
        .expect("Start Tutorial button in Settings");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        settings_size,
        vec![
            egui::Event::PointerMoved(start_pos),
            egui::Event::PointerButton {
                pos: start_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: start_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Step(0));
    assert!(app.editing_hotkey.is_none(), "opening tutorial must cancel active hotkey editing");
    assert!(app.confirm_profile_reset.is_none(), "opening tutorial must clear armed profile reset");
    {
        let s = app.shared.read_or_recover();
        assert!(!s.layout_studio_mode, "opening tutorial must deactivate Layout Studio");
        assert!(!s.cfg.edit_mode, "opening tutorial must deactivate overlay Edit Mode");
        assert!(!s.hotkey_editing);
        assert!(s.cfg.tutorial_prompt_seen);
    }

    // 3. Walk all 6 steps across both themes & both languages at minimum 860x580,
    //    checking zero off-screen overflow, rebound hotkeys, and tab synchronization.
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            app.shared.write_or_recover().cfg.ui_theme = theme;
            app.shared.write_or_recover().cfg.ui_lang = lang;
            app.start_tutorial_from_settings(&ctx);
            for step in 0..TUTORIAL_STEP_COUNT {
                assert_eq!(app.tutorial.stage(), TutorialStage::Step(step));
                let _ = run(&ctx, &mut app, &mut frame, min_size, vec![]);
                let out = run(&ctx, &mut app, &mut frame, min_size, vec![]);
                let labels = collect_labels(&out.shapes);
                let step_badge = if lang.is_en() {
                    format!("STEP {} OF {}", step + 1, TUTORIAL_STEP_COUNT)
                } else {
                    format!("ШАГ {} ИЗ {}", step + 1, TUTORIAL_STEP_COUNT)
                };
                let badge_r = labels
                    .iter()
                    .find(|(t, _)| t == &step_badge)
                    .unwrap_or_else(|| panic!("missing badge {step_badge:?} on step {step} ({theme:?}/{lang:?})"))
                    .1;
                // Spotlight non-overlap check: steps highlighting the top bar must sit below y=46,
                // and steps highlighting the left sidebar must sit to the right of x=214!
                if matches!(step, 0 | 1) {
                    assert!(
                        badge_r.top() - 18.0 >= 46.0,
                        "Step {step} card overlaps top command bar ({theme:?}/{lang:?}): badge={badge_r:?}"
                    );
                }
                if matches!(step, 2 | 4) {
                    assert!(
                        badge_r.left() - 18.0 >= 204.0,
                        "Step {step} card overlaps left sidebar spotlight ({theme:?}/{lang:?}): badge={badge_r:?}"
                    );
                }
                if step == 0 {
                    assert!(
                        labels.iter().any(|(t, _)| t == "Alt+P"),
                        "Step 0 must display rebound profile_next hotkey Alt+P"
                    );
                }
                if step == 2 {
                    assert_eq!(app.tab, Tab::Map);
                }
                if step == 3 {
                    assert_eq!(app.tab, Tab::Bloodweb);
                    assert!(
                        labels.iter().any(|(t, _)| t == "F7"),
                        "Step 3 must display rebound bw_start_pause hotkey F7"
                    );
                }
                if step == 4 {
                    assert_eq!(app.tab, Tab::Settings);
                }
                // Check footer buttons stay within bounds and never overlap
                let left_lbl = if step == 0 {
                    lang.t("Пропустить", "Skip")
                } else {
                    lang.t("Назад", "Back")
                };
                let right_lbl = if step + 1 < TUTORIAL_STEP_COUNT {
                    lang.t("Далее", "Next")
                } else {
                    lang.t("Готово", "Finish")
                };
                let left_r = labels
                    .iter()
                    .find(|(t, r)| t == left_lbl && r.top() > 80.0)
                    .unwrap_or_else(|| panic!("missing footer {left_lbl:?} on step {step}"))
                    .1;
                let right_r = labels
                    .iter()
                    .find(|(t, r)| t == right_lbl && r.top() > 80.0)
                    .unwrap_or_else(|| panic!("missing footer {right_lbl:?} on step {step}"))
                    .1;
                assert!(
                    left_r.left() >= 0.0
                        && right_r.right() <= min_size.x - 10.0
                        && right_r.bottom() <= min_size.y - 10.0,
                    "step {step} footer out of 860x580 bounds ({theme:?}/{lang:?}): left={left_r:?}, right={right_r:?}"
                );
                assert!(
                    left_r.right() + 16.0 < right_r.left(),
                    "step {step} footer buttons overlap ({theme:?}/{lang:?}): left={left_r:?}, right={right_r:?}"
                );
                if step + 1 == TUTORIAL_STEP_COUNT {
                    let studio_lbl = lang.t("Открыть Редактор HUD", "Open HUD Editor");
                    let studio_r = labels
                        .iter()
                        .find(|(t, _)| t == studio_lbl)
                        .expect("final step Open HUD Layout button")
                        .1;
                    assert!(
                        left_r.right() + 12.0 < studio_r.left()
                            && studio_r.right() + 12.0 < right_r.left(),
                        "final step 3-button footer overlapped ({theme:?}/{lang:?}): back={left_r:?}, studio={studio_r:?}, finish={right_r:?}"
                    );
                }
                // Advance via ArrowRight key (verifying keyboard nav through entire tour)
                if step + 1 < TUTORIAL_STEP_COUNT {
                    let _ = run(
                        &ctx,
                        &mut app,
                        &mut frame,
                        min_size,
                        vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                }
            }
        }
    }

    // 4. Modifier-guarded keyboard check: Ctrl+ArrowLeft must NOT navigate back; bare ArrowLeft MUST.
    assert_eq!(app.tutorial.stage(), TutorialStage::Step(TUTORIAL_STEP_COUNT - 1));
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        min_size,
        vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    assert_eq!(
        app.tutorial.stage(),
        TutorialStage::Step(TUTORIAL_STEP_COUNT - 1),
        "Ctrl+ArrowLeft must not hijack tutorial navigation"
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        min_size,
        vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Step(TUTORIAL_STEP_COUNT - 2));

    // 5. Esc closes tutorial and restores the original Settings tab.
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        min_size,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Inactive);
    assert_eq!(app.tab, Tab::Settings);

    // 6. Clicking "Open HUD Layout" on the final step closes tutorial and enables layout_studio_mode!
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    app.start_tutorial_from_settings(&ctx);
    for _ in 0..(TUTORIAL_STEP_COUNT - 1) {
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            min_size,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    let _ = run(&ctx, &mut app, &mut frame, min_size, vec![]);
    let out = run(&ctx, &mut app, &mut frame, min_size, vec![]);
    let open_studio_pos = collect_labels(&out.shapes)
        .into_iter()
        .find_map(|(t, r)| (t == "Открыть Редактор HUD").then_some(r.center()))
        .expect("Open HUD Editor button");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        min_size,
        vec![
            egui::Event::PointerMoved(open_studio_pos),
            egui::Event::PointerButton {
                pos: open_studio_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: open_studio_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Inactive);
    assert!(app.shared.read_or_recover().layout_studio_mode);
}

#[test]
fn tutorial_never_conflicts_with_update_modal_or_steals_background_input() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.swf_nick = "Nick".into();
    let mut app = new_test_ui_app(cfg, Tab::Swf);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1040.0, 680.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    // Locate SWF nickname input before opening tutorial
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let out = run(&ctx, &mut app, &mut frame, vec![]);
    let nick_rect = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Nick" => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("locate Nick input");

    // 1. Both first-run tutorial AND an available update exist simultaneously:
    //    Update modal MUST wait until the tutorial closes (no double scrim / Esc conflict).
    app.tutorial = TutorialState::for_startup(&mut Config::default(), false).0;
    app.updater.status = crate::updater::Status::Available(crate::updater::test_release(
        "5.0.0",
        "New release",
        1024 * 1024,
    ));
    assert!(
        !app.should_show_update_modal(""),
        "update modal must stay suppressed while tutorial is open"
    );
    let out = run(&ctx, &mut app, &mut frame, vec![]);
    assert!(
        !out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.job.text.contains("Доступно обновление"),
            _ => false,
        }),
        "update modal must not render on top of tutorial"
    );

    // 2. Clicking over SWF Nickname input while tutorial spotlight scrim is open must NOT steal focus!
    let click_pos = egui::pos2(nick_rect.right() + 24.0, nick_rect.center().y);
    app.start_tutorial_from_settings(&ctx);
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("Z".into()),
        ],
    );
    assert_eq!(
        app.shared.read_or_recover().cfg.swf_nick,
        "Nick",
        "background SWF input must not steal focus behind tutorial spotlight scrim"
    );

    // 3. Closing tutorial via Esc unblocks the deferred startup update modal cleanly.
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.tutorial.is_open());
    assert!(
        app.should_show_update_modal(""),
        "update modal should resume cleanly once tutorial is closed"
    );

    // 4. While an update is actively downloading, start_tutorial_from_settings must be a no-op.
    app.updater.status = crate::updater::Status::Downloading(
        Arc::new(std::sync::atomic::AtomicU64::new(0)),
        1024,
    );
    app.start_tutorial_from_settings(&ctx);
    assert!(
        !app.tutorial.is_open(),
        "tutorial must not open over an active update download"
    );
}

#[test]
fn tutorial_focus_trap_keyboard_nav_hotkeys_progress_pills_and_layout_studio_isolation() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.active_profile = None;
    cfg.swf_nick = "Nick".into();
    let mut app = new_test_ui_app(cfg, Tab::Swf);
    app.tutorial = TutorialState::for_startup(&mut Config::default(), false).0;
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1040.0, 680.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               sz: egui::Vec2,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    // Warmup frames so modal layer settles
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    assert!(
        app.shared.read_or_recover().tutorial_open,
        "SharedRuntime::tutorial_open must reflect active Offer"
    );

    // 1. Pressing Tab + Enter while Offer is open MUST NOT activate background topbar controls
    //    (e.g., switching active_profile to PublicSurvivor behind the scrim!).
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.shared.read_or_recover().cfg.active_profile,
        None,
        "Tab + Enter behind tutorial Offer must NEVER activate hidden background topbar profile buttons!"
    );

    // 2. While in Step(0) with a tutorial button focused via Tab, ArrowRight MUST still advance to Step(1)
    //    and Escape MUST still close the tutorial (egui wants_keyboard_input() is true for focused buttons!).
    app.start_tutorial_from_settings(&ctx);
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        ctx.memory(|m| m.focused().is_some()),
        "Tab inside tutorial step card should focus a tutorial control"
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.tutorial.stage(),
        TutorialStage::Step(1),
        "ArrowRight must still advance tutorial step even when a tutorial button has keyboard focus!"
    );

    // 3. Clicking a progress pill directly jumps to that step and switches to its tab.
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let out_step1 = run(&ctx, &mut app, &mut frame, size, vec![]);
    let badge_rect = out_step1
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "ШАГ 2 ИЗ 6" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("step 2 badge");
    // Locate the 6 rendered progress indicator pills (5.5px tall) to the right of the step badge.
    let mut pills: Vec<egui::Rect> = out_step1
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Rect(r)
                if (r.rect.height() - 5.5).abs() < 0.6
                    && r.rect.left() > badge_rect.right()
                    && (r.rect.center().y - badge_rect.center().y).abs() < 8.0 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect();
    pills.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert_eq!(
        pills.len(),
        TUTORIAL_STEP_COUNT,
        "expected {TUTORIAL_STEP_COUNT} rendered progress pills next to step badge, got {pills:?}"
    );
    let pill3_pos = pills[3].center();
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(pill3_pos),
            egui::Event::PointerButton {
                pos: pill3_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: pill3_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        app.tutorial.stage(),
        TutorialStage::Step(3),
        "clicking progress pill #4 must jump directly to Step(3)"
    );
    assert_eq!(app.tab, Tab::Bloodweb);

    // 4. Escape closes tutorial even when a tutorial control has keyboard focus, clears `tutorial_open`,
    //    and leaves ZERO dead-click frame on the very next frame!
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(ctx.memory(|m| m.focused().is_some()));
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tutorial.stage(), TutorialStage::Inactive);
    assert!(!app.shared.read_or_recover().tutorial_open);
    let out_open_ui = run(&ctx, &mut app, &mut frame, size, vec![]);
    let surv_btn_pos = out_open_ui
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Паблик Сурв" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("Public Surv button immediately clickable after tutorial closes");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(surv_btn_pos),
            egui::Event::PointerButton {
                pos: surv_btn_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: surv_btn_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        app.shared.read_or_recover().cfg.active_profile,
        Some(ModeProfileId::PublicSurvivor),
        "first click on background UI after closing tutorial must work immediately (no stale modal_layer)"
    );

    // 5. Global hotkey dispatch guard: while tutorial is open outside DBD, non-emergency hotkeys
    //    must NOT spawn edit overlays or start Auto Bloodweb, while bw_stop ALWAYS fires.
    assert!(
        !should_dispatch_hotkey("edit", false, true, false, false, false),
        "Ctrl+Shift+E must not open Edit Mode over the tutorial outside DBD"
    );
    assert!(
        !should_dispatch_hotkey("bw_start_pause", false, true, false, false, false),
        "F8 must not start Auto Bloodweb during tutorial outside DBD"
    );
    assert!(
        !should_dispatch_hotkey("map_toggle", false, true, false, false, false),
        "Ctrl+H must not toggle map during tutorial outside DBD"
    );
    assert!(
        should_dispatch_hotkey("bw_stop", false, true, false, false, true),
        "F9 emergency stop must ALWAYS fire even while tutorial is open"
    );
    assert!(
        should_dispatch_hotkey("edit", false, true, false, true, false),
        "hotkeys remain available if user explicitly alt-tabs into focused DBD"
    );
    assert!(
        should_dispatch_hotkey("edit", false, false, false, false, false),
        "hotkeys work normally once tutorial is closed"
    );

    // 6. Finishing Step 5 via "Открыть Макет HUD" while an update is Available must NOT immediately pop up
    //    the Update Modal under HWND_TOPMOST Layout Studio overlays; closing Layout Studio resumes it.
    app.start_tutorial_from_settings(&ctx);
    app.updater.status = crate::updater::Status::Available(crate::updater::test_release(
        "5.0.0",
        "Release notes",
        1024 * 1024,
    ));
    for _ in 0..(TUTORIAL_STEP_COUNT - 1) {
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
    let out = run(&ctx, &mut app, &mut frame, size, vec![]);
    let open_studio_pos = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Открыть Редактор HUD" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("Open HUD Layout button");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        size,
        vec![
            egui::Event::PointerMoved(open_studio_pos),
            egui::Event::PointerButton {
                pos: open_studio_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: open_studio_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(app.shared.read_or_recover().layout_studio_mode);
    let out_after = run(&ctx, &mut app, &mut frame, size, vec![]);
    assert!(
        !out_after.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.job.text.contains("Доступно обновление"),
            _ => false,
        }),
        "Update modal must NOT stack underneath active Layout Studio HWND_TOPMOST overlays!"
    );
    app.shared.write_or_recover().layout_studio_mode = false;
    assert!(
        app.should_show_update_modal(""),
        "Update modal should resume cleanly once Layout Studio is closed"
    );

    // 7. At 860x580 with a tall sidebar status error banner, Step 2 sidebar_nav spotlight must
    //    remain clipped above sidebar_status_footer (never bleeding over the DBD status card).
    app.updater.status = crate::updater::Status::Idle;
    app.shared.write_or_recover().overlay_error =
        Some("Ошибка захвата: проверьте права администратора и режим окна DBD.".into());
    app.start_tutorial_from_settings(&ctx);
    for _ in 0..2 {
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            egui::vec2(860.0, 580.0),
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    let _ = run(&ctx, &mut app, &mut frame, egui::vec2(860.0, 580.0), vec![]);
    let out_step2 = run(&ctx, &mut app, &mut frame, egui::vec2(860.0, 580.0), vec![]);
    let dbd_status_top = out_step2
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Ожидание DBD" => {
                Some(t.visual_bounding_rect().top())
            }
            _ => None,
        })
        .expect("DBD status card label");
    // Find the spotlight accent ring (`Stroke` width 1.6) drawn around sidebar_nav on Step 2.
    let spotlight_ring_bottom = out_step2
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Rect(r) if (r.stroke.width - 1.6).abs() < 0.05 && r.rect.left() < 30.0 => {
                Some(r.rect.bottom())
            }
            _ => None,
        })
        .next()
        .expect("Step 2 spotlight accent ring");
    assert!(
        spotlight_ring_bottom <= dbd_status_top,
        "Step 2 sidebar_nav spotlight (bottom={spotlight_ring_bottom:.1}) must stay clipped above DBD status card (top={dbd_status_top:.1})"
    );
}

#[test]
fn recommended_setting_badges_render_cleanly_across_all_tabs_at_860w_in_ru_and_en() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let collect_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                    out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    };

    // Use minimum supported width (860px) with tall viewport (1600px) so every section/row renders unclipped vertically.
    let tall_min_w = egui::vec2(860.0, 1600.0);
    let min_size = egui::vec2(860.0, 580.0);

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
            }
            let rec = lang.t("Рекомендуется", "Recommended");

            // Exact restrained counts: only core hands-free automation toggles carry the full badge,
            // never abbreviated "Рек."/"Rec." and never on layout/calibration/cosmetic tabs.
            let expectations: &[(Tab, usize)] = &[
                (Tab::Bloodweb, 2),
                (Tab::Pablo, 2),
                (Tab::Map, 2),
                (Tab::Ds, 1),
                (Tab::TeammatePerks, 0),
                (Tab::Swf, 0),
                (Tab::Timer1v1, 2),
                (Tab::StreakCrosshair, 0),
                (Tab::Settings, 0),
            ];

            for &(tab, expected_count) in expectations {
                app.tab = tab;
                let sz = if tab == Tab::Bloodweb { min_size } else { tall_min_w };
                let _ = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let out = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let labels = collect_labels(&out.shapes);

                // Never render abbreviated "Рек." / "Рек.:" / "Rec." / "Rec:" badges anywhere!
                for (txt, _) in &labels {
                    assert!(
                        !txt.starts_with("Рек.") && !txt.starts_with("Rec.") && !txt.starts_with("Rec:"),
                        "unexpected abbreviated recommended badge {txt:?} on {tab:?} ({theme:?}/{lang:?})"
                    );
                }

                let matches: Vec<egui::Rect> = labels
                    .iter()
                    .filter(|(t, _)| t == rec)
                    .map(|(_, r)| *r)
                    .collect();
                assert_eq!(
                    matches.len(),
                    expected_count,
                    "unexpected recommended badge count on {tab:?} ({theme:?}/{lang:?}): got {}, expected {expected_count}",
                    matches.len()
                );
                for r in matches {
                    assert!(
                        r.left() >= 214.0 && r.right() <= sz.x - 12.0,
                        "badge {rec:?} clipped horizontally on {tab:?} ({theme:?}/{lang:?}): {r:?}"
                    );
                    // Every inline recommended label must sit optically aligned beside its row title on the same line.
                    let aligned_to_title = labels.iter().any(|(t, tr)| {
                        t != rec
                            && tr.right() <= r.left() + 1.0
                            && (r.center().y - tr.center().y).abs() <= 2.0
                    });
                    assert!(
                        aligned_to_title,
                        "badge {rec:?} vertically misaligned or orphaned on {tab:?} ({theme:?}/{lang:?}): {r:?}"
                    );
                }

                match tab {
                    Tab::Ds => {
                        // Long toggle hints must wrap cleanly BEFORE the 38px right-aligned toggle switch!
                        let ds_hint = labels
                            .iter()
                            .find(|(t, _)| t.contains(lang.t("Запуск при снятии", "Starts on unhook")))
                            .expect("DS auto-detect hint")
                            .1;
                        assert!(
                            ds_hint.right() <= sz.x - 90.0,
                            "DS auto-detect hint runs into toggle switch at 860w ({theme:?}/{lang:?}): {ds_hint:?}"
                        );
                    }
                    Tab::Settings => {
                        // HUD Scale hint must stay cleanly left of the 160px slider track + 58px value box!
                        let hud_hint = labels
                            .iter()
                            .find(|(t, _)| t.contains(lang.t("Как в настройках DBD", "Match in-game DBD scale")))
                            .expect("HUD scale hint")
                            .1;
                        let slider_val = labels
                            .iter()
                            .find(|(t, r)| t == "100%" && (r.center().y - hud_hint.center().y).abs() < 28.0)
                            .expect("HUD scale slider value")
                            .1;
                        let slider_track_left = slider_val.left() - 178.0;
                        assert!(
                            hud_hint.right() + 6.0 < slider_track_left,
                            "HUD scale hint overlaps slider track at 860w ({theme:?}/{lang:?}): hint={hud_hint:?}, track_left={slider_track_left:.1}"
                        );
                    }
                    _ => {}
                }
            }

            // Tutorial Step 5 must display the live recommended badge legend and stay within 860x580.
            app.tab = Tab::Settings;
            app.start_tutorial_from_settings(&ctx);
            for _ in 0..(TUTORIAL_STEP_COUNT - 1) {
                let _ = run(
                    &ctx,
                    &mut app,
                    &mut frame,
                    min_size,
                    vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            let _ = run(&ctx, &mut app, &mut frame, min_size, vec![]);
            let out = run(&ctx, &mut app, &mut frame, min_size, vec![]);
            let labels = collect_labels(&out.shapes);
            assert!(
                labels.iter().any(|(t, r)| t == rec && r.left() > 140.0 && r.right() < min_size.x - 20.0),
                "Tutorial Step 5 must display live recommended badge {rec:?} ({theme:?}/{lang:?})"
            );
            let _ = run(
                &ctx,
                &mut app,
                &mut frame,
                min_size,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
}

#[test]
fn recommended_and_setting_rows_never_overlap_or_bloat_at_min_860w() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.auto_score_enabled = true;
    cfg.active_profile = Some(ModeProfileId::PublicSurvivor);
    cfg.hex_x = 120;
    cfg.hex_y = 220;
    cfg.optical_streak = true;
    let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let collect_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                    out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    };

    let mut failures: Vec<String> = Vec::new();
    let tall_min_w = egui::vec2(860.0, 1900.0);
    let min_size = egui::vec2(860.0, 580.0);

    for theme in [UiTheme::QuietGraphite, UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
            }

            // 1. Bloodweb Row 2 must stay within 2 lines at 860x580 across 100%/125%/150% DPI
            // and never create a 4+1 orphan row at intermediate 1280px width!
            for role in ["killer", "survivor"] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.bw_role = role.into();
                    if role == "killer" {
                        s.cfg.bw_character = "executioner".into();
                    }
                }
                app.tab = Tab::Bloodweb;
                for (win_sz, ppp) in [
                    (min_size, 1.0_f32),
                    (min_size, 1.25_f32),
                    (min_size, 1.5_f32),
                    (egui::vec2(1280.0, 720.0), 1.0_f32),
                ] {
                    let run_dpi = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
                        let mut input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, win_sz)),
                            ..Default::default()
                        };
                        input
                            .viewports
                            .get_mut(&egui::ViewportId::ROOT)
                            .unwrap()
                            .native_pixels_per_point = Some(ppp);
                        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
                    };
                    let _ = run_dpi(&ctx, &mut app, &mut frame);
                    let out = run_dpi(&ctx, &mut app, &mut frame);
                    let labels = collect_labels(&out.shapes);
                    let toggle_names = [
                        lang.t("Авто-покупка через центр", "Center Auto-Buy"),
                        lang.t("Авто-Престиж (ур. 50)", "Auto-Prestige (Lv 50)"),
                        lang.t("Подсветка сканера", "Scanner Overlay"),
                        lang.t("Любые перки", "Any Perks"),
                        lang.t("Ивент-предметы", "Event Items"),
                    ];
                    let mut row_counts: Vec<(f32, usize)> = Vec::new();
                    for name in toggle_names {
                        if let Some((_, r)) = labels.iter().find(|(t, _)| t == name) {
                            if let Some((_, cnt)) =
                                row_counts.iter_mut().find(|(y, _)| (*y - r.center().y).abs() < 10.0)
                            {
                                *cnt += 1;
                            } else {
                                row_counts.push((r.center().y, 1));
                            }
                            if r.right() > win_sz.x - 16.0 {
                                failures.push(format!(
                                    "Bloodweb({role}/{theme:?}/{lang:?} {}w@{ppp}x) label {name:?} overflows right edge: {r:?}",
                                    win_sz.x as i32
                                ));
                            }
                        } else {
                            failures.push(format!(
                                "Bloodweb({role}/{theme:?}/{lang:?} {}w@{ppp}x) missing toggle label {name:?}",
                                win_sz.x as i32
                            ));
                        }
                    }
                    if row_counts.len() > 2 || row_counts.iter().any(|&(_, cnt)| cnt == 1) {
                        failures.push(format!(
                            "Bloodweb({role}/{theme:?}/{lang:?} {}w@{ppp}x) Row 2 bad line balance (expected <=2 lines, no 1-item orphan): {row_counts:?}",
                            win_sz.x as i32
                        ));
                    }
                    if win_sz == min_size && (ppp - 1.0).abs() < 0.01 {
                        if let Some((_, hk_r)) = labels.iter().find(|(t, _)| t == "Ctrl+F10") {
                            if hk_r.right() > min_size.x - 32.0 {
                                failures.push(format!(
                                    "Bloodweb({role}/{theme:?}/{lang:?}) Ctrl+F10 badge overflows 860w card: {hk_r:?}"
                                ));
                            }
                        } else {
                            failures.push(format!(
                                "Bloodweb({role}/{theme:?}/{lang:?}) missing Ctrl+F10 kbd badge"
                            ));
                        }
                        if let Some((_, ms_r)) = labels.iter().find(|(t, _)| t.contains("420")) {
                            if ms_r.right() > min_size.x - 32.0 {
                                failures.push(format!(
                                    "Bloodweb({role}/{theme:?}/{lang:?}) Row 3 click hold overflows 860w card: {ms_r:?}"
                                ));
                            }
                        }
                    }
                }
            }
            if theme == UiTheme::QuietGraphite {
                continue;
            }

            // Helper: check a hint text does not overlap a right-side control's outer frame on the same row.
            let check_hint_vs_right = |failures: &mut Vec<String>,
                                       tab: Tab,
                                       labels: &[(String, egui::Rect)],
                                       hint_sub: &str,
                                       right_exact: &str,
                                       min_gap: f32| {
                let Some((_, h)) = labels.iter().find(|(t, _)| t.contains(hint_sub)) else {
                    failures.push(format!("{tab:?}({theme:?}/{lang:?}) missing hint {hint_sub:?}"));
                    return;
                };
                let Some((_, r)) = labels
                    .iter()
                    .find(|(t, rr)| t == right_exact && (rr.center().y - h.center().y).abs() < 36.0)
                else {
                    failures.push(format!(
                        "{tab:?}({theme:?}/{lang:?}) missing right control {right_exact:?} near hint {hint_sub:?}"
                    ));
                    return;
                };
                if h.right() + min_gap > r.left() {
                    failures.push(format!(
                        "{tab:?}({theme:?}/{lang:?}) COLLISION hint {hint_sub:?} (right={:.1}) vs {right_exact:?} (left={:.1}, need gap>={min_gap:.0})",
                        h.right(),
                        r.left()
                    ));
                }
                if r.right() > tall_min_w.x - 16.0 {
                    failures.push(format!(
                        "{tab:?}({theme:?}/{lang:?}) OVERFLOW right control {right_exact:?} (right={:.1} > {:.1})",
                        r.right(),
                        tall_min_w.x - 16.0
                    ));
                }
            };

            // 2. Timer1v1: Auto Scoring hint vs Min:/Порог: when auto_score_enabled = true
            app.tab = Tab::Timer1v1;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            check_hint_vs_right(
                &mut failures,
                Tab::Timer1v1,
                &labels,
                lang.t("Засчитывать очко", "Award a point"),
                lang.t("Порог:", "Min:"),
                10.0,
            );

            // 3. Pablo: Hex Name Font hint vs Gothic segmented (+16px frame pad), Hex Panel Position hint vs Reset
            app.tab = Tab::Pablo;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            check_hint_vs_right(
                &mut failures,
                Tab::Pablo,
                &labels,
                lang.t("Стиль текста", "Font style"),
                lang.t("Готика", "Gothic"),
                16.0,
            );
            check_hint_vs_right(
                &mut failures,
                Tab::Pablo,
                &labels,
                lang.t("Перемещено вручную", "Moved manually"),
                lang.t("Сбросить", "Reset"),
                14.0,
            );

            // 4. TeammatePerks: Icon Size & Placement hints vs segmented controls (+16px frame pad)
            app.tab = Tab::TeammatePerks;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            assert!(
                !labels.iter().any(|(t, _)| t == lang.t("В ряд (4 перка)", "Row (4 Perks)") || t == lang.t("Раскладка", "Layout")),
                "Removed Teammate Perks Row layout must not render"
            );
            check_hint_vs_right(
                &mut failures,
                Tab::TeammatePerks,
                &labels,
                lang.t("Размер иконок в ромбе", "Icon size in 2×2"),
                lang.t("Средний", "Medium"),
                16.0,
            );
            check_hint_vs_right(
                &mut failures,
                Tab::TeammatePerks,
                &labels,
                lang.t("Ромб 2×2 помещается", "2×2 diamond fits"),
                lang.t("Слева от портретов", "Left of Portraits"),
                16.0,
            );

            // 5. DS: Position hint vs Left of Portraits (+16px segmented frame pad)
            app.tab = Tab::Ds;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            check_hint_vs_right(
                &mut failures,
                Tab::Ds,
                &labels,
                lang.t("Не перекрывает перки", "Avoids perks"),
                lang.t("Слева от портретов", "Left of Portraits"),
                16.0,
            );

            // 6. Settings: Language, Mode Profiles (with active_profile = Some!), Optical sliders
            app.tab = Tab::Settings;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            check_hint_vs_right(
                &mut failures,
                Tab::Settings,
                &labels,
                lang.t("Независим от темы", "Independent of UI theme"),
                "Русский",
                16.0,
            );
            check_hint_vs_right(
                &mut failures,
                Tab::Settings,
                &labels,
                lang.t("Переключают активные", "Switch active overlays"),
                lang.t("Сбросить профиль", "Reset Profile"),
                14.0,
            );
            if theme == UiTheme::LiquidGlass {
                for (hint_sub, val_txt) in [
                    (lang.t("Интенсивность Kawase", "Kawase blur intensity"), "78%"),
                    (lang.t("Искажение граней", "Edge refraction index"), "154"),
                    (lang.t("Лёгкое цветовое", "Subtle chromatic light"), "6"),
                ] {
                    if let (Some((_, h)), Some((_, v))) = (
                        labels.iter().find(|(t, _)| t.contains(hint_sub)),
                        labels.iter().find(|(t, rr)| {
                            t == val_txt
                                && labels
                                    .iter()
                                    .find(|(ht, _)| ht.contains(hint_sub))
                                    .is_some_and(|(_, hr)| (rr.center().y - hr.center().y).abs() < 36.0)
                        }),
                    ) {
                        let track_left = v.left() - 178.0;
                        if h.right() + 6.0 > track_left {
                            failures.push(format!(
                                "Settings Optical({theme:?}/{lang:?}) COLLISION hint {hint_sub:?} (right={:.1}) vs slider track (left={:.1})",
                                h.right(),
                                track_left
                            ));
                        }
                    }
                }
            }

            // 7. StreakCrosshair: Portrait Pack & Streak Counters (both Classic and Solo Q)
            app.tab = Tab::StreakCrosshair;
            app.shared.write_or_recover().cfg.streak_theme = 2;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            check_hint_vs_right(
                &mut failures,
                Tab::StreakCrosshair,
                &labels,
                lang.t("Портрет виден", "Portraits appear"),
                lang.t("Перечитать пакет", "Reload Pack"),
                14.0,
            );
            check_hint_vs_right(
                &mut failures,
                Tab::StreakCrosshair,
                &labels,
                lang.t("Текущий · Рекорд", "Current · Personal Best"),
                lang.t("Тек. 0", "Cur 0"),
                12.0,
            );

            // 8. Map: Screen Corner 5-option segmented must not overflow 860w OR collide with its label
            app.tab = Tab::Map;
            let _ = run(&ctx, &mut app, &mut frame, tall_min_w);
            let out = run(&ctx, &mut app, &mut frame, tall_min_w);
            let labels = collect_labels(&out.shapes);
            if let (Some((_, lbl)), Some((_, free)), Some((_, br))) = (
                labels.iter().find(|(t, _)| t == lang.t("Угол экрана", "Screen Corner")),
                labels.iter().find(|(t, _)| t == lang.t("Свободно", "Free")),
                labels.iter().find(|(t, _)| t == lang.t("Прав. низ", "Bottom-Right")),
            ) {
                if lbl.right() + 14.0 > free.left() {
                    failures.push(format!(
                        "Map({theme:?}/{lang:?}) Screen Corner label collides with segmented: lbl={lbl:?}, free={free:?}"
                    ));
                }
                if br.right() > tall_min_w.x - 16.0 {
                    failures.push(format!(
                        "Map({theme:?}/{lang:?}) Screen Corner overflows 860w: right={:.1}",
                        br.right()
                    ));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Found {} layout collisions/overflows at 860w:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn hud_editor_and_positions_banners_render_cleanly_and_dismiss() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shared = SharedRuntime::new(Config::default(), &root, MapCatalog::load(&root), None);
    let mut app = DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root,
        tab: Tab::Settings,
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
    let size = egui::vec2(860.0, 580.0);
    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    for lang in [UiLang::Ru, UiLang::En] {
        // 1. HUD Editor banner fits inside 860w without overlapping its Reset / Done buttons.
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
            s.layout_studio_mode = true;
            s.cfg.edit_mode = false;
        }
        let _ = run(&ctx, &mut app, &mut frame, vec![]);
        let out = run(&ctx, &mut app, &mut frame, vec![]);
        let labels: Vec<(&str, egui::Rect)> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.job.text.as_str(), t.visual_bounding_rect())),
                _ => None,
            })
            .collect();
        let banner_r = labels
            .iter()
            .find(|(t, _)| t.contains("Alt"))
            .expect("HUD Editor banner mentions Alt bypass")
            .1;
        let reset_r = labels
            .iter()
            .find(|(t, _)| *t == lang.t("По умолчанию", "Reset Positions"))
            .expect("HUD Editor Reset button")
            .1;
        let done_r = labels
            .iter()
            .find(|(t, _)| *t == lang.t("Готово", "Done"))
            .expect("HUD Editor Done button")
            .1;
        assert!(
            banner_r.right() + 6.0 < reset_r.left() && reset_r.right() + 4.0 < done_r.left() && done_r.right() <= size.x - 10.0,
            "HUD Editor banner collided at 860w ({lang:?}): banner={banner_r:?}, reset={reset_r:?}, done={done_r:?}"
        );

        // 2. Positions (Move HUD) banner fits inside 860w and clicking Done turns off edit_mode!
        {
            let mut s = app.shared.write_or_recover();
            s.layout_studio_mode = false;
            s.cfg.edit_mode = true;
        }
        let _ = run(&ctx, &mut app, &mut frame, vec![]);
        let out = run(&ctx, &mut app, &mut frame, vec![]);
        let labels: Vec<(&str, egui::Rect)> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.job.text.as_str(), t.visual_bounding_rect())),
                _ => None,
            })
            .collect();
        let pos_banner_r = labels
            .iter()
            .find(|(t, _)| t.contains("Alt"))
            .expect("Positions banner mentions Alt bypass")
            .1;
        let pos_done_r = labels
            .iter()
            .find(|(t, _)| *t == lang.t("Готово", "Done"))
            .expect("Positions Done button")
            .1;
        assert!(
            pos_banner_r.right() + 6.0 < pos_done_r.left() && pos_done_r.right() <= size.x - 10.0,
            "Positions banner collided at 860w ({lang:?}): banner={pos_banner_r:?}, done={pos_done_r:?}"
        );
        let click_pt = pos_done_r.center();
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            vec![
                egui::Event::PointerMoved(click_pt),
                egui::Event::PointerButton {
                    pos: click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !app.shared.read_or_recover().cfg.edit_mode,
            "clicking Done on Positions banner must exit edit_mode ({lang:?})"
        );
    }
    app.dirty_cfg = false;
}

#[test]
fn sidebar_recommended_labels_follow_active_mode_profile_in_ru_and_en_at_860x580() {
    // 1. Canonical profile-to-tab recommendation mapping for every template.
    let expected_for = |profile: ModeProfileId| -> &'static [Tab] {
        match profile {
            ModeProfileId::PublicSurvivor => &[Tab::Pablo, Tab::Map, Tab::TeammatePerks, Tab::Swf],
            ModeProfileId::PublicKiller => &[Tab::Ds, Tab::StreakCrosshair],
            ModeProfileId::OneVOne => &[Tab::Timer1v1],
        }
    };
    let all_tabs = [
        Tab::Bloodweb,
        Tab::Pablo,
        Tab::Map,
        Tab::Ds,
        Tab::TeammatePerks,
        Tab::Swf,
        Tab::Timer1v1,
        Tab::StreakCrosshair,
        Tab::Settings,
    ];
    for profile in ModeProfileId::ALL {
        let expected = expected_for(profile);
        let actual: Vec<Tab> = all_tabs
            .into_iter()
            .filter(|t| t.is_recommended_for_profile(profile))
            .collect();
        assert_eq!(actual, expected, "Tab::is_recommended_for_profile mismatch for {profile:?}");
    }

    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Pablo);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let collect_sidebar_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                    let r = t.visual_bounding_rect();
                    if r.right() <= 214.0 && r.top() >= 46.0 {
                        out.push((t.galley.job.text.clone(), r));
                    }
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    };

    let tab_title = |tab: Tab, lang: UiLang| -> &'static str {
        match tab {
            Tab::Bloodweb => "Auto Bloodweb",
            Tab::Pablo => "Pablo",
            Tab::Map => lang.t("Карта и коллауты", "Map & Callouts"),
            Tab::Ds => "Decisive Strike",
            Tab::TeammatePerks => lang.t("Перки тиммейтов", "Teammate Perks"),
            Tab::Swf => lang.t("SWF Пати", "SWF Party"),
            Tab::Timer1v1 => lang.t("1v1 Таймер", "1v1 Timer"),
            Tab::StreakCrosshair => lang.t("Винстрик и прицел", "Streak & Crosshair"),
            Tab::Settings => lang.t("Настройки и бинды", "Settings & Binds"),
        }
    };

    // 2. Verify all 4 profile states (None + 3 templates) across both themes and both languages at 860x580.
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            let rec = lang.t("Рекомендуется", "Recommended");
            let states: [Option<ModeProfileId>; 4] = [
                None,
                Some(ModeProfileId::PublicSurvivor),
                Some(ModeProfileId::PublicKiller),
                Some(ModeProfileId::OneVOne),
            ];
            for profile in states {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                    if let Some(id) = profile {
                        let _ = s.apply_mode_profile(id);
                        // Manually turn off Map in PublicSurvivor to prove template recommendation stays
                        // decoupled from whether the user currently toggled the overlay on/off.
                        if id == ModeProfileId::PublicSurvivor {
                            s.cfg.map.enabled = false;
                        }
                    } else {
                        s.cfg.active_profile = None;
                    }
                }
                let _ = run(&ctx, &mut app, &mut frame, vec![]);
                let out = run(&ctx, &mut app, &mut frame, vec![]);
                let labels = collect_sidebar_labels(&out.shapes);

                let expected_tabs: &[Tab] = profile.map_or(&[], expected_for);
                let rec_rects: Vec<egui::Rect> = labels
                    .iter()
                    .filter(|(t, _)| t == rec)
                    .map(|(_, r)| *r)
                    .collect();
                assert_eq!(
                    rec_rects.len(),
                    expected_tabs.len(),
                    "sidebar recommended count mismatch for {profile:?} ({theme:?}/{lang:?}): got {}, expected {}",
                    rec_rects.len(),
                    expected_tabs.len()
                );

                for &tab in expected_tabs {
                    let title = tab_title(tab, lang);
                    let title_r = labels
                        .iter()
                        .find(|(t, _)| t == title)
                        .unwrap_or_else(|| panic!("missing sidebar tab {title:?} ({theme:?}/{lang:?})"))
                        .1;
                    let paired = rec_rects.iter().any(|r| {
                        (r.left() - title_r.left()).abs() <= 1.0
                            && r.top() >= title_r.bottom() - 2.0
                            && r.top() <= title_r.bottom() + 8.0
                            && r.right() <= 182.0
                    });
                    assert!(
                        paired,
                        "expected {rec:?} flush-left beneath {title:?} for {profile:?} ({theme:?}/{lang:?}): title={title_r:?}, recs={rec_rects:?}"
                    );
                }

                // Every nav item (down to Settings & Binds) must fit cleanly above the DBD status card at 860x580!
                let settings_r = labels
                    .iter()
                    .find(|(t, _)| t == tab_title(Tab::Settings, lang))
                    .expect("Settings nav item")
                    .1;
                let dbd_r = labels
                    .iter()
                    .find(|(t, _)| t == lang.t("Ожидание DBD", "Waiting DBD"))
                    .expect("DBD status card")
                    .1;
                assert!(
                    settings_r.bottom() + 12.0 < dbd_r.top(),
                    "sidebar overflowed into DBD status card for {profile:?} at 860x580 ({theme:?}/{lang:?}): settings={settings_r:?}, dbd={dbd_r:?}"
                );
            }
        }
    }

    // 3. Clicking a template button in the top command bar immediately updates sidebar recommendations.
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::Graphite;
        s.cfg.ui_lang = UiLang::Ru;
        s.cfg.active_profile = None;
    }
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let out_before = run(&ctx, &mut app, &mut frame, vec![]);
    let killer_btn_r = out_before
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Киллер" && t.visual_bounding_rect().bottom() <= 46.0 => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("top-bar Killer template button at 860w");
    let pt = killer_btn_r.center();
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton {
                pos: pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let out_after = run(&ctx, &mut app, &mut frame, vec![]);
    assert_eq!(
        app.shared.read_or_recover().cfg.active_profile,
        Some(ModeProfileId::PublicKiller)
    );
    let sidebar_recs: Vec<_> = collect_sidebar_labels(&out_after.shapes)
        .into_iter()
        .filter(|(t, _)| t == "Рекомендуется")
        .collect();
    assert_eq!(
        sidebar_recs.len(),
        2,
        "clicking Killer template must immediately show 2 sidebar recommendations"
    );
    app.dirty_cfg = false;
}

#[test]
fn sidebar_recommended_active_pill_settings_sync_and_banner_fit_at_860x580() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);
    let tall_size = egui::vec2(860.0, 1200.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               ppp: f32,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(ppp);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let find_sidebar_active_pill = |out: &egui::FullOutput, theme: UiTheme| -> Option<egui::Rect> {
        let want_fill = if theme.is_glass() {
            egui::Color32::from_rgba_premultiplied(36, 64, 102, 204)
        } else {
            crate::ui_kit::BG_CONTROL_ACTIVE
        };
        fn walk(shape: &egui::Shape, want_fill: egui::Color32) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Rect(rs)
                    if rs.rect.right() <= 214.0
                        && rs.rect.top() >= 46.0
                        && rs.rect.bottom() <= 525.0
                        && rs.rect.width() >= 180.0
                        && rs.fill == want_fill =>
                {
                    Some(rs.rect)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, want_fill)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|cs| walk(&cs.shape, want_fill))
    };

    // 1. Same-tab layout shift: switching profile while staying on Settings (+40px shift)
    //    or Pablo (31px -> 41px -> 31px) must keep the active pill glued to the tab on Frame 0!
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = UiLang::Ru;
            s.cfg.ui_theme = theme;
            s.cfg.active_profile = None;
        }
        app.tab = Tab::Settings;
        for _ in 0..50 {
            let _ = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
        }
        {
            let mut s = app.shared.write_or_recover();
            let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
        }
        let out_settings = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
        let settings_txt = out_settings
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Настройки и бинды" => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .expect("Settings text");
        let pill = find_sidebar_active_pill(&out_settings, theme).expect("Settings active pill");
        assert!(
            pill.contains_rect(settings_txt),
            "active pill detached from Settings on profile switch ({theme:?}): txt={settings_txt:?}, pill={pill:?}"
        );

        // Stay on Pablo: 31px -> 41px (must cover Рекомендуется on Frame 0) -> 31px (must not bleed into Map below)
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.active_profile = None;
        }
        app.tab = Tab::Pablo;
        for _ in 0..50 {
            let _ = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
        }
        {
            let mut s = app.shared.write_or_recover();
            let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
        }
        let out_grow = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
        let pablo_rec = out_grow
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t)
                    if t.galley.job.text == "Рекомендуется"
                        && t.visual_bounding_rect().right() <= 214.0
                        && t.visual_bounding_rect().top() < 160.0 =>
                {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("Pablo recommended subtitle");
        let grow_pill = find_sidebar_active_pill(&out_grow, theme).expect("Pablo grown pill");
        assert!(
            (grow_pill.height() - 41.0).abs() < 0.5 && grow_pill.bottom() >= pablo_rec.bottom() + 2.0,
            "Pablo pill sliced through subtitle on Frame 0 ({theme:?}): rec={pablo_rec:?}, pill={grow_pill:?}"
        );

        {
            let mut s = app.shared.write_or_recover();
            let _ = s.apply_mode_profile(ModeProfileId::OneVOne);
        }
        let out_shrink = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
        let shrink_pill = find_sidebar_active_pill(&out_shrink, theme).expect("Pablo shrunk pill");
        assert!(
            (shrink_pill.height() - 31.0).abs() < 0.5,
            "Pablo pill bled below 31px row on Frame 0 shrink ({theme:?}): pill={shrink_pill:?}"
        );
    }

    // 2. Switching a profile inside Settings -> Mode Profiles requests an immediate repaint
    //    and updates the sidebar recommended count on the very next frame.
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::Graphite;
        s.cfg.ui_lang = UiLang::Ru;
        let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
    }
    app.tab = Tab::Settings;
    app.dirty_cfg = false;
    for _ in 0..4 {
        let _ = run(&ctx, &mut app, &mut frame, tall_size, 1.0, vec![]);
    }
    let out_settings = run(&ctx, &mut app, &mut frame, tall_size, 1.0, vec![]);
    let killer_btn = out_settings
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t)
                if t.galley.job.text == "Паблик Киллер" && t.visual_bounding_rect().left() > 214.0 =>
            {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("Settings Public Killer button");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        tall_size,
        1.0,
        vec![
            egui::Event::PointerMoved(killer_btn),
            egui::Event::PointerButton {
                pos: killer_btn,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let out_click = run(
        &ctx,
        &mut app,
        &mut frame,
        tall_size,
        1.0,
        vec![egui::Event::PointerButton {
            pos: killer_btn,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.shared.read_or_recover().cfg.active_profile,
        Some(ModeProfileId::PublicKiller)
    );
    assert_eq!(
        out_click.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        Duration::ZERO,
        "Settings profile click must schedule an immediate repaint for sidebar/topbar sync"
    );
    let out_next = run(&ctx, &mut app, &mut frame, tall_size, 1.0, vec![]);
    let sidebar_recs = out_next
        .shapes
        .iter()
        .filter(|cs| match &cs.shape {
            egui::Shape::Text(t) => {
                t.galley.job.text == "Рекомендуется" && t.visual_bounding_rect().right() <= 214.0
            }
            _ => false,
        })
        .count();
    assert_eq!(sidebar_recs, 2, "sidebar must show 2 Killer recommendations on next frame");

    // 3. All 9 sidebar tab titles must stay unclipped horizontally when active + live_dot across RU/EN & 100-150% DPI.
    for lang in [UiLang::Ru, UiLang::En] {
        for ppp in [1.0_f32, 1.25, 1.5] {
            for tab in [
                Tab::Bloodweb,
                Tab::Pablo,
                Tab::Map,
                Tab::Ds,
                Tab::TeammatePerks,
                Tab::Swf,
                Tab::Timer1v1,
                Tab::StreakCrosshair,
                Tab::Settings,
            ] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_lang = lang;
                    s.cfg.ui_theme = UiTheme::Graphite;
                    s.cfg.active_profile = Some(ModeProfileId::PublicKiller);
                    s.cfg.map.enabled = true;
                    s.cfg.ds.enabled = true;
                    s.cfg.tp_enabled = true;
                    s.cfg.timer.enabled = true;
                    s.cfg.streak.enabled = true;
                    s.cfg.chase_timer.enabled = true;
                }
                app.tab = tab;
                let _ = run(&ctx, &mut app, &mut frame, min_size, ppp, vec![]);
                let out = run(&ctx, &mut app, &mut frame, min_size, ppp, vec![]);
                let want_title = match tab {
                    Tab::Bloodweb => "Auto Bloodweb",
                    Tab::Pablo => "Pablo",
                    Tab::Map => lang.t("Карта и коллауты", "Map & Callouts"),
                    Tab::Ds => "Decisive Strike",
                    Tab::TeammatePerks => lang.t("Перки тиммейтов", "Teammate Perks"),
                    Tab::Swf => lang.t("SWF Пати", "SWF Party"),
                    Tab::Timer1v1 => lang.t("1v1 Таймер", "1v1 Timer"),
                    Tab::StreakCrosshair => lang.t("Винстрик и прицел", "Streak & Crosshair"),
                    Tab::Settings => lang.t("Настройки и бинды", "Settings & Binds"),
                };
                let (r, clip) = out
                    .shapes
                    .iter()
                    .find_map(|cs| match &cs.shape {
                        egui::Shape::Text(t)
                            if t.galley.job.text == want_title && t.visual_bounding_rect().right() <= 214.0 =>
                        {
                            Some((t.visual_bounding_rect(), cs.clip_rect))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing active sidebar tab {want_title:?} ({lang:?} @{ppp}x)"));
                assert!(
                    r.right() <= clip.right() - 4.0,
                    "sidebar tab {want_title:?} clipped or tight against live dot ({lang:?} @{ppp}x): text={r:?}, clip={clip:?}"
                );
            }
        }
    }

    // 4. Tallest template (PublicSurvivor, 4 two-line rows) fits cleanly at 860x580 even with
    //    HUD Editor banner, Move HUD banner, overlay error, and Tutorial Step 2 across 100%-150% DPI.
    for (label, studio, edit, err) in [
        ("normal", false, false, None),
        ("hud_editor_banner", true, false, None),
        ("move_hud_banner", false, true, None),
        ("overlay_err", false, false, Some("DXGI fallback: using GDI capture")),
    ] {
        for ppp in [1.0_f32, 1.25, 1.5] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_lang = UiLang::Ru;
                s.cfg.ui_theme = UiTheme::Graphite;
                let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
                s.layout_studio_mode = studio;
                s.cfg.edit_mode = edit;
                s.overlay_error = err.map(str::to_owned);
            }
            app.tab = Tab::Pablo;
            let _ = run(&ctx, &mut app, &mut frame, min_size, ppp, vec![]);
            let out = run(&ctx, &mut app, &mut frame, min_size, ppp, vec![]);
            let (settings_r, settings_clip) = out
                .shapes
                .iter()
                .find_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "Настройки и бинды" => {
                        Some((t.visual_bounding_rect(), cs.clip_rect))
                    }
                    _ => None,
                })
                .expect("Settings nav item");
            let dbd_r = out
                .shapes
                .iter()
                .find_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "Ожидание DBD" => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .expect("DBD status card");
            assert!(
                settings_r.bottom() <= settings_clip.bottom() && settings_clip.bottom() + 8.0 < dbd_r.top(),
                "sidebar overflowed or clipped at 860x580 ({label} @{ppp}x): settings={settings_r:?}, clip={settings_clip:?}, dbd={dbd_r:?}"
            );
        }
    }

    // Tutorial Step 2 (sidebar spotlight) stays completely inside 860x580 with PublicSurvivor active.
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_lang = UiLang::Ru;
        s.cfg.ui_theme = UiTheme::LiquidGlass;
        let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
        s.layout_studio_mode = false;
        s.cfg.edit_mode = false;
        s.overlay_error = None;
    }
    app.start_tutorial_from_settings(&ctx);
    for _ in 0..2 {
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            min_size,
            1.0,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    let _ = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
    let out_tut = run(&ctx, &mut app, &mut frame, min_size, 1.0, vec![]);
    let tut_next = out_tut
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Далее" => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("Tutorial Step 2 Next button");
    assert!(
        tut_next.bottom() <= min_size.y - 16.0 && tut_next.right() <= min_size.x - 16.0,
        "Tutorial Step 2 overflowed 860x580 under PublicSurvivor: {tut_next:?}"
    );
    app.dirty_cfg = false;
}

#[test]
fn disabling_recommendations_hides_sidebar_and_page_badges_in_both_themes_and_languages() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, size: egui::Vec2, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let count_rec = |out: &egui::FullOutput, needle: &str| -> (usize, usize) {
        let mut sidebar = 0usize;
        let mut page = 0usize;
        fn walk(shape: &egui::Shape, needle: &str, sidebar: &mut usize, page: &mut usize) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => {
                    if t.visual_bounding_rect().right() <= 214.0 {
                        *sidebar += 1;
                    } else {
                        *page += 1;
                    }
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, needle, sidebar, page);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk(&cs.shape, needle, &mut sidebar, &mut page);
        }
        (sidebar, page)
    };

    // 1. Toggle "Показывать рекомендации" off inside Settings -> immediately hides 4 sidebar labels
    //    and keeps the Settings active pill glued on Frame 0!
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::Graphite;
        s.cfg.ui_lang = UiLang::Ru;
        s.cfg.show_recommendations = true;
        let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
    }
    app.tab = Tab::Settings;
    let tall = egui::vec2(860.0, 1200.0);
    for _ in 0..4 {
        let _ = run(&ctx, &mut app, &mut frame, tall, vec![]);
    }
    let out_before = run(&ctx, &mut app, &mut frame, tall, vec![]);
    assert_eq!(count_rec(&out_before, "Рекомендуется").0, 4);
    let rec_row_r = out_before
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Показывать рекомендации" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("Show Recommendations toggle row in Settings");
    // Toggle switch is right-aligned inside the card (right edge ~860 - 20 - 16 = 824 -> center ~805).
    let toggle_pt = egui::Pos2::new(805.0, rec_row_r.center().y + 6.0);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        tall,
        vec![
            egui::Event::PointerMoved(toggle_pt),
            egui::Event::PointerButton {
                pos: toggle_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        tall,
        vec![egui::Event::PointerButton {
            pos: toggle_pt,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        !app.shared.read_or_recover().cfg.show_recommendations,
        "clicking Show Recommendations toggle must turn show_recommendations off"
    );
    let out_after = run(&ctx, &mut app, &mut frame, tall, vec![]);
    assert_eq!(count_rec(&out_after, "Рекомендуется").0, 0, "sidebar recommendations must disappear when disabled");

    // 2. Across every tab with recommended badges, BOTH themes, BOTH languages:
    //    disabled => 0 sidebar + 0 page badges; enabled => badges reappear!
    let tabs_with_badges = [
        (Tab::Bloodweb, 2usize, egui::vec2(860.0, 620.0)),
        (Tab::Map, 2usize, egui::vec2(860.0, 900.0)),
        (Tab::Ds, 1usize, egui::vec2(860.0, 660.0)),
        (Tab::Pablo, 2usize, egui::vec2(860.0, 720.0)),
        (Tab::Timer1v1, 2usize, egui::vec2(860.0, 940.0)),
        (Tab::Swf, 0usize, egui::vec2(860.0, 1280.0)),
    ];
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            let needle = lang.t("Рекомендуется", "Recommended");
            for (tab, expected_page_badges, sz) in tabs_with_badges {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                    let _ = s.apply_mode_profile(ModeProfileId::PublicSurvivor);
                    s.cfg.show_recommendations = false;
                }
                app.tab = tab;
                let _ = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let out_off = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let (sb_off, pg_off) = count_rec(&out_off, needle);
                assert_eq!(
                    (sb_off, pg_off),
                    (0, 0),
                    "expected zero recommendations when disabled on {tab:?} ({theme:?}/{lang:?}), got sidebar={sb_off}, page={pg_off}"
                );

                app.shared.write_or_recover().cfg.show_recommendations = true;
                let _ = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let out_on = run(&ctx, &mut app, &mut frame, sz, vec![]);
                let (sb_on, pg_on) = count_rec(&out_on, needle);
                assert_eq!(sb_on, 4, "sidebar recommendations must restore on {tab:?} ({theme:?}/{lang:?})");
                assert_eq!(
                    pg_on, expected_page_badges,
                    "page recommendation count mismatch when enabled on {tab:?} ({theme:?}/{lang:?})"
                );
            }
        }
    }
    app.dirty_cfg = false;
}

#[test]
fn settings_version_rollback_ui_fits_860x580_and_never_triggers_update_modal() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
            events,
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
            _ => None,
        })
    };

    let rb_notes = "## 🇷🇺 Что нового в v4.9.3\n- **Фикс** — стабильный релиз.\n---\n## 🇬🇧 What's New in v4.9.3\n- **Fix** — stable release.";

    // 1. Rollback statuses must NEVER trigger the startup update modal.
    app.update_prompt_deferred = false;
    app.update_modal_downloading = false;
    for st in [
        crate::updater::Status::CheckingRollback,
        crate::updater::Status::NoPreviousRelease,
        crate::updater::Status::RollbackAvailable(crate::updater::test_release("4.9.3", rb_notes, 41_500_000)),
        crate::updater::Status::RolledBack,
    ] {
        app.updater = crate::updater::Updater::new(st);
        assert!(
            !app.should_show_update_modal(""),
            "rollback updater status must never trigger the startup update modal"
        );
    }

    // 2. Across RU/EN and Google UI / Liquid Glass at 860x580:
    //    Rollback section and RollbackAvailable controls fit cleanly with zero horizontal overlap or clipping!
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
            }
            app.updater = crate::updater::Updater::new(crate::updater::Status::Idle);
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out_idle = run(&ctx, &mut app, &mut frame, vec![]);
            let ver_title = find_text(&out_idle, lang.t("Версия приложения", "App Version"))
                .expect("App Version row title");
            let rb_btn = find_text(&out_idle, lang.t("Откат версии", "Roll Back"))
                .expect("Roll Back button");
            let chk_btn = find_text(&out_idle, lang.t("Проверить обновления", "Check for Updates"))
                .expect("Check for Updates button");
            assert!(
                ver_title.right() + 12.0 < rb_btn.left()
                    && rb_btn.right() + 10.0 < chk_btn.left()
                    && chk_btn.right() <= min_size.x - 24.0,
                "App Version + Roll Back + Check for Updates overlapped/clipped ({theme:?}/{lang:?}): title={ver_title:?}, rb={rb_btn:?}, chk={chk_btn:?}"
            );

            // RollbackAvailable state: shows target version, Cancel, Roll Back & Restart, and Release Notes cleanly!
            app.updater = crate::updater::Updater::new(crate::updater::Status::RollbackAvailable(
                crate::updater::test_release("4.9.3", rb_notes, 41_500_000),
            ));
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out_avail = run(&ctx, &mut app, &mut frame, vec![]);
            let target_lbl = if lang.is_en() { "Previous version v4.9.3" } else { "Предыдущая версия v4.9.3" };
            let target_r = find_text(&out_avail, target_lbl).expect("previous version heading");
            let cancel_r = find_text(&out_avail, lang.t("Отмена", "Cancel")).expect("Cancel button");
            let apply_r = find_text(
                &out_avail,
                lang.t("Откатиться и перезапустить", "Roll Back & Restart"),
            )
            .expect("Roll Back & Restart button");
            assert!(
                target_r.right() + 10.0 < cancel_r.left()
                    && cancel_r.right() + 10.0 < apply_r.left()
                    && apply_r.right() <= min_size.x - 24.0,
                "RollbackAvailable row overlapped or clipped at 860x580 ({theme:?}/{lang:?}): target={target_r:?}, cancel={cancel_r:?}, apply={apply_r:?}"
            );
            assert!(
                find_text(&out_avail, lang.t("Что изменилось", "Release Notes")).is_some(),
                "expected Release Notes collapsing header for rollback candidate ({theme:?}/{lang:?})"
            );

            // Clicking Cancel returns updater to Idle cleanly.
            let pt = cancel_r.center();
            let _ = run(
                &ctx,
                &mut app,
                &mut frame,
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            let _ = run(
                &ctx,
                &mut app,
                &mut frame,
                vec![egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(
                matches!(app.updater.status, crate::updater::Status::Idle),
                "clicking Cancel must reset RollbackAvailable to Idle ({theme:?}/{lang:?})"
            );

            // NoPreviousRelease and RolledBack states render localized messages cleanly.
            app.updater = crate::updater::Updater::new(crate::updater::Status::NoPreviousRelease);
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out_none = run(&ctx, &mut app, &mut frame, vec![]);
            assert!(
                find_text(
                    &out_none,
                    lang.t(
                        "Предыдущая совместимая версия на GitHub не найдена.",
                        "No compatible previous release found on GitHub.",
                    ),
                )
                .is_some(),
                "NoPreviousRelease text missing ({theme:?}/{lang:?})"
            );

            app.updater = crate::updater::Updater::new(crate::updater::Status::RolledBack);
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out_done = run(&ctx, &mut app, &mut frame, vec![]);
            assert!(
                find_text(
                    &out_done,
                    lang.t("Выполнен откат на предыдущую версию.", "Rolled back to the previous version."),
                )
                .is_some(),
                "RolledBack confirmation text missing ({theme:?}/{lang:?})"
            );

            // Long rollback error must localize cleanly (zero Cyrillic in EN) and stay inside card bounds at 860w.
            app.updater = crate::updater::Updater::new(crate::updater::Status::Error(
                "Откат отменён. Текущая версия восстановлена. Не удалось заменить файлы (access denied).".into(),
            ));
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out_err = run(&ctx, &mut app, &mut frame, vec![]);
            let err_needle = lang.t(
                "Откат отменён. Текущая версия восстановлена. Не удалось заменить файлы (access denied).",
                "Rollback cancelled. Current version restored. Failed to replace files (access denied).",
            );
            let err_r = find_text(&out_err, err_needle)
                .expect("localized rollback error message in Settings");
            assert!(
                err_r.right() <= min_size.x - 24.0,
                "rollback error text clipped past card right edge ({theme:?}/{lang:?}): {err_r:?}"
            );
        }
    }
    app.dirty_cfg = false;
}

#[test]
fn app_ui_scale_settings_ui_and_live_zoom_resize_pipeline() {
    use crate::config::AppUiScale;
    use crate::glass_scene::MonitorMetrics;
    use windows::Win32::Foundation::RECT;

    let mk_metrics = |w: i32, h: i32, dpi: f32| MonitorMetrics {
        work: RECT { left: 0, top: 0, right: w, bottom: h },
        native_dpi: dpi,
    };

    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|cs| walk(&cs.shape, needle))
    };

    let root_commands = |out: &egui::FullOutput| -> Vec<egui::ViewportCommand> {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    };

    // 1. Settings -> Appearance renders Interface Scale + all 7 segments cleanly inside 860x580
    //    across both themes (Graphite / Liquid Glass) and both languages (Ru / En).
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let cfg = Config {
        tutorial_prompt_seen: true,
        ui_scale_pct: 90,
        ..Config::default()
    };
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let min_size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               ppp: f32,
               maximized: bool,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.native_pixels_per_point = Some(ppp);
        vp.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(100.0, 80.0), size));
        vp.outer_rect = Some(egui::Rect::from_min_size(
            egui::pos2(92.0, 48.0),
            egui::vec2(size.x + 16.0, size.y + 44.0),
        ));
        vp.maximized = Some(maximized);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_theme = theme;
                s.cfg.ui_lang = lang;
                s.cfg.app_ui_scale = AppUiScale::Auto;
            }
            let _ = run(&ctx, &mut app, &mut frame, min_size, 1.0, false, vec![]);
            let _ = run(&ctx, &mut app, &mut frame, min_size, 1.0, false, vec![]);
            let out = run(&ctx, &mut app, &mut frame, min_size, 1.0, false, vec![]);
            let title_r = find_text(&out, lang.t("Масштаб интерфейса", "Interface Scale"))
                .expect("Interface Scale row title in Appearance");
            let mut prev_right = title_r.right() + 6.0;
            for opt in AppUiScale::ALL {
                let lbl = opt.label(lang);
                let r = find_text(&out, lbl).unwrap_or_else(|| {
                    panic!("missing scale segment {lbl:?} ({theme:?}/{lang:?})")
                });
                assert!(
                    r.left() > prev_right && r.right() <= min_size.x - 24.0,
                    "scale segment {lbl:?} overlapped title/sibling or clipped ({theme:?}/{lang:?}): prev_right={prev_right}, rect={r:?}"
                );
                prev_right = r.right();
            }
        }
    }

    // 2. Auto mode on simulated 2K @ 100% monitor (2560x1392) smoothly scales to 1.25
    //    and emits MinInnerSize + proportional InnerSize ONLY after zoom_factor commits!
    let ctx2 = egui::Context::default();
    configure_theme(&ctx2, UiTheme::LiquidGlass);
    let cfg2 = Config {
        tutorial_prompt_seen: true,
        ui_theme: UiTheme::LiquidGlass,
        ui_scale_pct: 90,
        ..Config::default()
    };
    let mut app2 = new_test_ui_app(cfg2, Tab::Settings);
    app2.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));

    let norm = egui::vec2(1060.0, 710.0);
    // Frame 1: requests set_zoom_factor(1.25), does NOT emit InnerSize with stale zoom 1.0,
    // and suppresses geometry recording while resizing!
    let out1 = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    assert!(
        !root_commands(&out1)
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_))),
        "must not emit InnerSize before egui commits new zoom_factor"
    );
    assert!(app2.ui_scale.should_suppress_geometry_record());

    // Frame 2: egui commits zoom_factor=1.25 -> emits MinInnerSize([860,580]) + InnerSize([1060,710])!
    let out2 = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    assert!((ctx2.zoom_factor() - 1.25).abs() < 1e-4);
    assert!((out2.pixels_per_point - 1.25).abs() < 1e-4);
    let cmds2 = root_commands(&out2);
    assert!(cmds2.contains(&egui::ViewportCommand::MinInnerSize(egui::vec2(860.0, 580.0))));
    assert!(cmds2.contains(&egui::ViewportCommand::InnerSize(egui::vec2(1060.0, 710.0))));
    assert!(!ctx2.options(|o| o.zoom_with_keyboard), "keyboard zoom must stay disabled");

    // Verify Liquid Glass surfaces collected at zoom=1.25 scale cleanly to physical coords.
    let (_, surfaces) = crate::glass_scene::collect_optical(false, || {
        run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![])
    });
    assert!(!surfaces.is_empty(), "Liquid Glass controls must register physical surfaces at 1.25x zoom");

    // 3. Auto mode on 2K @ 125% Windows DPI (2560x1380 @ 1.25) returns zoom_factor back to 1.00!
    app2.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1380, 1.25));
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.25, false, vec![]);
    let out_125dpi = run(&ctx2, &mut app2, &mut frame, norm, 1.25, false, vec![]);
    assert!((ctx2.zoom_factor() - 1.0).abs() < 1e-4, "2K @ 125% Win DPI must keep Auto zoom at 100%");
    assert!((out_125dpi.pixels_per_point - 1.25).abs() < 1e-4);

    // 4. Dragging to 2K @ 100% while in movesize DEFERS zoom change until drag ends!
    app2.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));
    app2.ui_scale.test_in_movesize = Some(true);
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    assert!((ctx2.zoom_factor() - 1.0).abs() < 1e-4, "zoom must defer while user drags window");
    app2.ui_scale.test_in_movesize = Some(false);
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    assert!((ctx2.zoom_factor() - 1.25).abs() < 1e-4, "zoom must apply cleanly after drag ends");

    // 5. Clicking "150%" in Liquid Glass (press -> hold -> release) updates config without ping-pong
    //    and leaves DBD's in-game `ui_scale_pct` completely untouched!
    let out_before_click = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    let pt_150 = find_text(&out_before_click, "150%").expect("150% segment").center();
    // Press down & hold 1 frame: zoom MUST NOT jump while pointer is still down!
    let _ = run(
        &ctx2,
        &mut app2,
        &mut frame,
        norm,
        1.0,
        false,
        vec![
            egui::Event::PointerMoved(pt_150),
            egui::Event::PointerButton {
                pos: pt_150,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app2.shared.read_or_recover().cfg.app_ui_scale, AppUiScale::Pct150);
    assert!(app2.dirty_cfg, "changing Interface Scale must mark config dirty for persistence");
    assert!(
        (ctx2.zoom_factor() - 1.25).abs() < 1e-4,
        "must not rescale window underneath a held pointer in Liquid Glass"
    );
    // Release pointer -> zoom smoothly applies to 1.50!
    let _ = run(
        &ctx2,
        &mut app2,
        &mut frame,
        norm,
        1.0,
        false,
        vec![egui::Event::PointerButton {
            pos: pt_150,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    let out_150 = run(&ctx2, &mut app2, &mut frame, norm, 1.0, false, vec![]);
    assert!((ctx2.zoom_factor() - 1.50).abs() < 1e-4);
    assert!((out_150.pixels_per_point - 1.50).abs() < 1e-4);
    assert_eq!(app2.shared.read_or_recover().cfg.ui_scale_pct, 90, "in-game DBD UI scale must stay untouched");

    // 6. Changing scale while MAXIMIZED updates zoom + MinInnerSize ONLY (never InnerSize/OuterPosition)!
    app2.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    let _ = run(&ctx2, &mut app2, &mut frame, norm, 1.0, true, vec![]);
    let out_max = run(&ctx2, &mut app2, &mut frame, norm, 1.0, true, vec![]);
    assert!((ctx2.zoom_factor() - 1.0).abs() < 1e-4);
    let cmds_max = root_commands(&out_max);
    assert!(cmds_max.contains(&egui::ViewportCommand::MinInnerSize(egui::vec2(860.0, 580.0))));
    assert!(
        !cmds_max
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::OuterPosition(_))),
        "maximized window must never emit InnerSize or OuterPosition on scale change: {cmds_max:?}"
    );

    // 7. Startup reconciliation when app.ron had stale zoom 1.0 on 2K @ 100% sets zoom immediately
    //    before Frame 0 and queues exact startup resize + clamped position!
    let ctx3 = egui::Context::default();
    let ctrl = crate::ui::app_shell::UiScaleController::init_for_startup(
        &ctx3,
        AppUiScale::Auto,
        None,
        Some(mk_metrics(2560, 1392, 1.0)),
        Some((1480, 630)),
    );
    assert!((ctx3.zoom_factor() - 1.25).abs() < 1e-4);
    assert!(!ctx3.options(|o| o.zoom_with_keyboard));
    let pending = ctrl.pending_dispatch.expect("startup zoom mismatch must queue Frame 0 resize");
    assert_eq!(pending.inner_size_pt, egui::vec2(1060.0, 710.0));
    assert!(pending.outer_pos_pt.is_some(), "overhanging initial position must clamp above taskbar");

    // 8. Cramped high-DPI monitor (1920x1020 @ 150%) displays honest clamped hint without colliding with segments!
    app.ui_scale.test_monitor_metrics = Some(mk_metrics(1920, 1020, 1.5));
    for lang in [UiLang::Ru, UiLang::En] {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
            s.cfg.app_ui_scale = AppUiScale::Pct150;
        }
        let _ = run(&ctx, &mut app, &mut frame, min_size, 1.5, false, vec![]);
        let _ = run(&ctx, &mut app, &mut frame, min_size, 1.5, false, vec![]);
        let out_clamp = run(&ctx, &mut app, &mut frame, min_size, 1.5, false, vec![]);
        let hint_txt = if lang.is_en() {
            "Clamped to 109% to fit screen"
        } else {
            "Ограничено до 109% под экран"
        };
        let hint_r = find_text(&out_clamp, hint_txt)
            .unwrap_or_else(|| panic!("expected clamped hint {hint_txt:?} for {lang:?}"));
        let auto_r = find_text(&out_clamp, AppUiScale::Auto.label(lang))
            .expect("Auto segment on clamped monitor");
        assert!(
            hint_r.right() + 6.0 < auto_r.left(),
            "clamped hint overlapped scale selector ({lang:?}): hint={hint_r:?}, auto={auto_r:?}"
        );
    }

    app.dirty_cfg = false;
    app2.dirty_cfg = false;
}

#[test]
fn app_ui_scale_tooltip_scrub_hint_order_and_min_size_rounding_regressions() {
    use crate::config::AppUiScale;
    use crate::glass_scene::MonitorMetrics;
    use windows::Win32::Foundation::RECT;

    let mk_metrics = |w: i32, h: i32, dpi: f32| MonitorMetrics {
        work: RECT { left: 0, top: 0, right: w, bottom: h },
        native_dpi: dpi,
    };

    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|cs| walk(&cs.shape, needle))
    };

    let has_text_containing = |out: &egui::FullOutput, sub: &str| -> bool {
        fn walk(shape: &egui::Shape, sub: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.job.text.contains(sub),
                egui::Shape::Vec(v) => v.iter().any(|s| walk(s, sub)),
                _ => false,
            }
        }
        out.shapes.iter().any(|cs| walk(&cs.shape, sub))
    };

    let root_commands = |out: &egui::FullOutput| -> Vec<egui::ViewportCommand> {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    };

    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::LiquidGlass);
    let mut app = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            ui_theme: UiTheme::LiquidGlass,
            ui_lang: UiLang::En,
            ..Config::default()
        },
        Tab::Settings,
    );
    app.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));
    let mut frame = eframe::Frame::_new_kittest();
    let norm = egui::vec2(1060.0, 710.0);

    let run_at = |ctx: &egui::Context,
                  app: &mut DbdSuiteApp,
                  frame: &mut eframe::Frame,
                  t: f64,
                  size: egui::Vec2,
                  outer_origin_pt: egui::Pos2,
                  native_dpi: f32,
                  events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            time: Some(t),
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.native_pixels_per_point = Some(native_dpi);
        vp.inner_rect = Some(egui::Rect::from_min_size(
            egui::pos2(outer_origin_pt.x + 8.0, outer_origin_pt.y + 32.0),
            size,
        ));
        vp.outer_rect = Some(egui::Rect::from_min_size(
            outer_origin_pt,
            egui::vec2(size.x + 16.0, size.y + 44.0),
        ));
        vp.maximized = Some(false);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    // Settle onto 2K @ 100% -> 125% Auto.
    let mut t = 1.0;
    for _ in 0..5 {
        t += 0.05;
        let _ = run_at(&ctx, &mut app, &mut frame, t, norm, egui::pos2(100.0, 80.0), 1.0, vec![]);
    }
    let out_settled = run_at(&ctx, &mut app, &mut frame, t + 0.05, norm, egui::pos2(100.0, 80.0), 1.0, vec![]);
    let pt_150 = find_text(&out_settled, "150%").expect("150% button").center();

    // 1. Bug 1: Hovering directly over the "150%" segment button MUST display the scale tooltip!
    t += 0.1;
    let _ = run_at(
        &ctx,
        &mut app,
        &mut frame,
        t,
        norm,
        egui::pos2(100.0, 80.0),
        1.0,
        vec![egui::Event::PointerMoved(pt_150)],
    );
    t += 1.0; // well past egui's default tooltip_delay (0.5s)
    let out_hover = run_at(&ctx, &mut app, &mut frame, t, norm, egui::pos2(100.0, 80.0), 1.0, vec![]);
    assert!(
        has_text_containing(&out_hover, "never modifies Windows DPI"),
        "hovering a scale segment button must display the localized Windows-safe tooltip"
    );

    // 2. Bug 2: Pressing & holding "150%" on a 2K monitor in Liquid Glass MUST NOT falsely flash
    //    "Clamped to 125% to fit screen" while zoom commit is deferred until pointer release!
    t += 0.05;
    let out_hold1 = run_at(
        &ctx,
        &mut app,
        &mut frame,
        t,
        norm,
        egui::pos2(100.0, 80.0),
        1.0,
        vec![egui::Event::PointerButton {
            pos: pt_150,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    t += 0.05;
    let out_hold2 = run_at(&ctx, &mut app, &mut frame, t, norm, egui::pos2(100.0, 80.0), 1.0, vec![]);
    assert_eq!(app.shared.read_or_recover().cfg.app_ui_scale, AppUiScale::Pct150);
    assert!(
        !has_text_containing(&out_hold1, "Clamped to") && !has_text_containing(&out_hold2, "Clamped to"),
        "holding/scrubbing 150% on a 2K monitor must never falsely flash a clamped hint"
    );

    // 3. Bug 6: Releasing while overhanging bottom-right of 2K monitor must emit OuterPosition
    //    BEFORE InnerSize so the window moves inward before expanding past the monitor edge!
    // First settle `last_stable_outer_px` near bottom-right: (1480, 630) px at ppp=1.25 => (1184, 504) pt.
    t += 0.05;
    let _ = run_at(
        &ctx,
        &mut app,
        &mut frame,
        t,
        norm,
        egui::pos2(1480.0 / 1.25, 630.0 / 1.25),
        1.0,
        vec![],
    );
    t += 0.05;
    let _ = run_at(
        &ctx,
        &mut app,
        &mut frame,
        t,
        norm,
        egui::pos2(1480.0 / 1.25, 630.0 / 1.25),
        1.0,
        vec![egui::Event::PointerButton {
            pos: pt_150,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    t += 0.05;
    let out_phase2 = run_at(
        &ctx,
        &mut app,
        &mut frame,
        t,
        norm,
        egui::pos2(1480.0 / 1.25, 630.0 / 1.25),
        1.0,
        vec![],
    );
    let cmds = root_commands(&out_phase2);
    let pos_idx = cmds.iter().position(|c| matches!(c, egui::ViewportCommand::OuterPosition(_)));
    let sz_idx = cmds.iter().position(|c| matches!(c, egui::ViewportCommand::InnerSize(_)));
    assert!(
        matches!((pos_idx, sz_idx), (Some(p), Some(s)) if p < s),
        "OuterPosition must be emitted before InnerSize when clamping inward: {cmds:?}"
    );

    // 4. Bug 3: Under fractional ppp (1.5625), a window shrunk to minimum size reports 860.16 x 579.84 pt;
    //    UiScaleController must record that as 860x580 instead of staying stuck at 1060x710!
    let ctx4 = egui::Context::default();
    configure_theme(&ctx4, UiTheme::Graphite);
    let mut app4 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Pct125,
            ..Config::default()
        },
        Tab::Settings,
    );
    app4.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1380, 1.25));
    let min_q = egui::vec2(1344.0 / 1.5625, 906.0 / 1.5625); // 860.16 x 579.84
    let mut t4 = 1.0;
    for _ in 0..8 {
        t4 += 0.05;
        let _ = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    }
    // Switch 125% -> 110%: must keep minimum size (~860x580), NOT jump back up to 1060x710!
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct110;
    t4 += 0.05;
    let _ = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    t4 += 0.05;
    let out_110 = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    let inner_cmd = root_commands(&out_110).into_iter().find_map(|c| match c {
        egui::ViewportCommand::InnerSize(v) => Some(v),
        _ => None,
    });
    assert!(
        inner_cmd.is_some_and(|v| v.x <= 862.0 && v.y <= 582.0),
        "quantized min-size window must not jump back up to 1060x710 on scale change: {inner_cmd:?}"
    );

    // 5. Bug 6b: Rapid scale change while Phase 2 is pending (110% -> 140% on Frame 1, then
    //    overridden to 100% before Frame 2) skips the obsolete intermediate 140% InnerSize!
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct140;
    t4 += 0.05;
    let _ = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    t4 += 0.05;
    let out_superseded = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    assert!(
        !root_commands(&out_superseded)
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::OuterPosition(_))),
        "superseded intermediate scale must skip obsolete InnerSize/OuterPosition"
    );
    t4 += 0.05;
    let out_final = run_at(&ctx4, &mut app4, &mut frame, t4, min_q, egui::pos2(100.0, 80.0), 1.25, vec![]);
    assert!((ctx4.zoom_factor() - 1.0).abs() < 1e-4);
    assert!(
        root_commands(&out_final)
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_))),
        "final target scale must still dispatch InnerSize cleanly"
    );

    app.dirty_cfg = false;
    app4.dirty_cfg = false;
}

#[test]
fn app_ui_scale_rollback_resets_persisted_zoom_across_closing_frame_while_update_keeps_it() {
    use crate::config::AppUiScale;
    use crate::glass_scene::MonitorMetrics;
    use crate::updater::OperationKind;
    use windows::Win32::Foundation::RECT;

    let mk_metrics = |w: i32, h: i32, dpi: f32| MonitorMetrics {
        work: RECT { left: 0, top: 0, right: w, bottom: h },
        native_dpi: dpi,
    };

    let root_commands = |out: &egui::FullOutput| -> Vec<egui::ViewportCommand> {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    };

    let run_frame = |ctx: &egui::Context,
                     app: &mut DbdSuiteApp,
                     frame: &mut eframe::Frame,
                     size: egui::Vec2,
                     close_requested: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.native_pixels_per_point = Some(1.0);
        vp.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(160.0, 96.0), size));
        vp.outer_rect = Some(egui::Rect::from_min_size(
            egui::pos2(152.0, 64.0),
            egui::vec2(size.x + 16.0, size.y + 44.0),
        ));
        vp.maximized = Some(false);
        if close_requested {
            vp.events.push(egui::ViewportEvent::Close);
        }
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    // 1. Rollback at active 1.25x zoom must reset egui::Options::zoom_factor to 1.0 (and restore
    //    zoom_with_keyboard = true) on Frame N AND keep it at 1.0 across eframe 0.31's closing
    //    update() frame (Frame N+1 where Status::Restarting is active and updater.poll returns false).
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));
    let mut frame = eframe::Frame::_new_kittest();
    let norm = egui::vec2(1060.0, 710.0);

    for _ in 0..5 {
        let _ = run_frame(&ctx, &mut app, &mut frame, norm, false);
    }
    assert!((ctx.zoom_factor() - 1.25).abs() < 1e-4, "precondition: settled at 1.25x");
    assert!(!ctx.options(|o| o.zoom_with_keyboard));

    app.updater.arm_test_prepared_op(OperationKind::Rollback);
    // Frame N: updater.poll returns true -> closes app and resets zoom_factor for rolled-back binary.
    // Also inject Ctrl+= on Frame N (end_pass zoom_with_keyboard) to prove Frame N+1 still persists 1.0!
    let mut input_n = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, norm)),
        time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
        events: vec![egui::Event::Key {
            key: egui::Key::Plus,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        ..Default::default()
    };
    let vp_n = input_n.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    vp_n.native_pixels_per_point = Some(1.0);
    vp_n.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(160.0, 96.0), norm));
    vp_n.outer_rect = Some(egui::Rect::from_min_size(
        egui::pos2(152.0, 64.0),
        egui::vec2(norm.x + 16.0, norm.y + 44.0),
    ));
    vp_n.maximized = Some(false);
    let out_n = ctx.run(input_n, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
    assert!(
        root_commands(&out_n).contains(&egui::ViewportCommand::Close),
        "prepared rollback must emit ViewportCommand::Close"
    );
    assert!(
        (ctx.zoom_factor() - 1.0).abs() < 1e-4,
        "rollback must reset persisted zoom_factor to 1.0 immediately, got {}",
        ctx.zoom_factor()
    );
    assert!(
        ctx.options(|o| o.zoom_with_keyboard),
        "rollback must restore egui default zoom_with_keyboard=true for legacy binaries"
    );

    // Frame N+1: eframe runs one closing update() frame with ViewportEvent::Close while
    // updater.status == Status::Restarting (and unzoomed physical rect now appears as 1325x888pt).
    let unzoomed_size = egui::vec2(1325.0, 888.0);
    let out_closing = run_frame(&ctx, &mut app, &mut frame, unzoomed_size, true);
    let (mem_zoom, mem_kbd_zoom) = ctx.memory(|m| (m.options.zoom_factor, m.options.zoom_with_keyboard));
    assert!(
        (mem_zoom - 1.0).abs() < 1e-4,
        "closing frame after rollback must keep persisted egui::Memory zoom_factor at 1.0, got {mem_zoom}"
    );
    assert!(
        mem_kbd_zoom,
        "closing frame after rollback must keep persisted egui::Memory zoom_with_keyboard=true"
    );
    assert!(
        app.ui_scale.should_suppress_geometry_record(),
        "closing frame during Status::Restarting must skip geometry recording"
    );
    assert!(
        !root_commands(&out_closing)
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::OuterPosition(_))),
        "closing frame after rollback must not dispatch scale resize commands: {:?}",
        root_commands(&out_closing)
    );
    // Verify no deferred ctx.set_zoom_factor(1.25) was queued onto the next pass either.
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    assert!(
        (ctx.zoom_factor() - 1.0).abs() < 1e-4,
        "closing frame must not queue a deferred set_zoom_factor(1.25), got {}",
        ctx.zoom_factor()
    );

    // 2. Contrast: forward Update MUST preserve the active 1.25x zoom across both frames.
    let ctx_up = egui::Context::default();
    configure_theme(&ctx_up, UiTheme::Graphite);
    let mut app_up = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app_up.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));
    for _ in 0..5 {
        let _ = run_frame(&ctx_up, &mut app_up, &mut frame, norm, false);
    }
    assert!((ctx_up.zoom_factor() - 1.25).abs() < 1e-4);

    app_up.updater.arm_test_prepared_op(OperationKind::Update);
    let out_up_n = run_frame(&ctx_up, &mut app_up, &mut frame, norm, false);
    assert!(root_commands(&out_up_n).contains(&egui::ViewportCommand::Close));
    assert!(
        (ctx_up.zoom_factor() - 1.25).abs() < 1e-4,
        "forward update must keep zoom_factor at 1.25, got {}",
        ctx_up.zoom_factor()
    );
    let _ = run_frame(&ctx_up, &mut app_up, &mut frame, norm, true);
    assert!(
        (ctx_up.zoom_factor() - 1.25).abs() < 1e-4,
        "closing frame after forward update must keep zoom_factor at 1.25, got {}",
        ctx_up.zoom_factor()
    );

    // 3. Contrast: a failed rollback (e.g. helper launch error -> Status::Error) must NOT reset zoom_factor!
    let ctx_err = egui::Context::default();
    configure_theme(&ctx_err, UiTheme::Graphite);
    let mut app_err = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app_err.ui_scale.test_monitor_metrics = Some(mk_metrics(2560, 1392, 1.0));
    for _ in 0..5 {
        let _ = run_frame(&ctx_err, &mut app_err, &mut frame, norm, false);
    }
    assert!((ctx_err.zoom_factor() - 1.25).abs() < 1e-4);
    app_err.updater.arm_test_failed_op(OperationKind::Rollback);
    let out_err = run_frame(&ctx_err, &mut app_err, &mut frame, norm, false);
    assert!(
        !root_commands(&out_err).contains(&egui::ViewportCommand::Close),
        "failed rollback must not close the app"
    );
    assert!(
        (ctx_err.zoom_factor() - 1.25).abs() < 1e-4,
        "failed rollback must preserve active zoom_factor 1.25, got {}",
        ctx_err.zoom_factor()
    );
    assert!(
        !ctx_err.options(|o| o.zoom_with_keyboard),
        "failed rollback must keep keyboard zoom disabled"
    );

    app.dirty_cfg = false;
    app_up.dirty_cfg = false;
    app_err.dirty_cfg = false;
}

#[test]
fn app_ui_scale_preserves_preferred_inner_size_across_clamped_presets_and_tight_monitors() {
    use crate::config::AppUiScale;
    use crate::glass_scene::{MonitorMetrics, WindowPlacementState};
    use windows::Win32::Foundation::RECT;

    let mk_metrics = |w: i32, h: i32, dpi: f32| MonitorMetrics {
        work: RECT { left: 0, top: 0, right: w, bottom: h },
        native_dpi: dpi,
    };

    let root_commands = |out: &egui::FullOutput| -> Vec<egui::ViewportCommand> {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    };

    let last_inner_cmd = |out: &egui::FullOutput| -> Option<egui::Vec2> {
        root_commands(out).into_iter().rev().find_map(|c| match c {
            egui::ViewportCommand::InnerSize(v) => Some(v),
            _ => None,
        })
    };

    let run_step = |ctx: &egui::Context,
                    app: &mut DbdSuiteApp,
                    frame: &mut eframe::Frame,
                    cur_size: &mut egui::Vec2,
                    outer_origin_pt: egui::Pos2,
                    native_dpi: f32| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, *cur_size)),
            time: Some(ctx.input(|i| i.time) + 0.05),
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.native_pixels_per_point = Some(native_dpi);
        vp.inner_rect = Some(egui::Rect::from_min_size(
            egui::pos2(outer_origin_pt.x + 8.0, outer_origin_pt.y + 32.0),
            *cur_size,
        ));
        vp.outer_rect = Some(egui::Rect::from_min_size(
            outer_origin_pt,
            egui::vec2(cur_size.x + 16.0, cur_size.y + 44.0),
        ));
        vp.maximized = Some(false);
        let out = ctx.run(input, |ctx| eframe::App::update(app, ctx, frame));
        if let Some(sz) = last_inner_cmd(&out) {
            *cur_size = sz;
        }
        out
    };

    let mut frame = eframe::Frame::_new_kittest();

    // 1. 1080p @ 100% (1920x1032): preferred 1120x740 -> switch to 150% (clamps height to ~658.67)
    //    -> settle well past suppress_record_frames -> switch back to Auto (100%) -> MUST restore 1120x740!
    let ctx1 = egui::Context::default();
    configure_theme(&ctx1, UiTheme::Graphite);
    let mut app1 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app1.ui_scale.test_monitor_metrics = Some(mk_metrics(1920, 1032, 1.0));
    let mut size1 = egui::vec2(1120.0, 740.0);
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(100.0, 80.0), 1.0);
    }

    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    for _ in 0..8 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    assert!((ctx1.zoom_factor() - 1.5).abs() < 1e-4);
    assert!(
        size1.y < 660.0 && (size1.x - 1120.0).abs() < 1.0,
        "150% on 1080p should clamp height (~658.67) while preserving width (1120): {size1:?}"
    );
    assert!(
        !app1.ui_scale.should_suppress_geometry_record(),
        "precondition: suppress_record_frames must have expired while at 150%"
    );
    // Verify window.json geometry persistence keeps unclamped 1120x740 while updating moved origin (40,20)!
    let (rec_inner, rec_outer, rec_max, _) =
        crate::ui::app_shell::viewport_geometry_for_record(&ctx1, Some(&app1.ui_scale))
            .expect("clamped viewport geometry for record");
    assert!(!rec_max);
    assert!(
        (rec_inner.width() - 1120.0).abs() < 1.0 && (rec_inner.height() - 740.0).abs() < 1.0,
        "window.json must preserve preferred unclamped 1120x740 while clamped at 150%, got {:?}",
        rec_inner.size()
    );
    assert!(
        (rec_outer.min.x - 40.0).abs() < 1.0 && (rec_outer.min.y - 20.0).abs() < 1.0,
        "window.json must still track live moved outer origin while clamped, got {:?}",
        rec_outer.min
    );

    // Degenerate minimized 0x0 viewport must NEVER be substituted with preferred size!
    let mut min_input = egui::RawInput::default();
    let min_vp = min_input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    min_vp.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(-32000.0, -32000.0), egui::Vec2::ZERO));
    min_vp.outer_rect = Some(egui::Rect::from_min_size(egui::pos2(-32000.0, -32000.0), egui::Vec2::ZERO));
    let _ = ctx1.run(min_input, |ctx| {
        let (bad_inner, _, _, _) =
            crate::ui::app_shell::viewport_geometry_for_record(ctx, Some(&app1.ui_scale))
                .expect("degenerate rect passed through unmodified");
        assert_eq!(
            bad_inner.size(),
            egui::Vec2::ZERO,
            "clamped preferred override must never mask minimized 0x0 geometry"
        );
    });
    // Restore valid 150% clamped viewport rect in ctx1 before switching back to Auto.
    let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);

    // Switch back to Auto (100%): must restore the unclamped 1120x740 preferred logical size!
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Auto;
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    assert!((ctx1.zoom_factor() - 1.0).abs() < 1e-4);
    assert!(
        (size1.x - 1120.0).abs() < 1.0 && (size1.y - 740.0).abs() < 1.0,
        "switching 150% -> Auto on 1080p@100% must restore 1120x740 instead of staying squashed: {size1:?}"
    );

    // 2. Deliberate manual resize while clamped at 150%:
    //    - Widening unclamped width 1120 -> 1180 updates width while keeping clamped preferred height 740.
    //    - Shrinking clamped height down to 600 releases height clamp so Auto restores 1180x600.
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    for _ in 0..8 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    size1.x = 1180.0; // manual widen while height stays clamped
    for _ in 0..3 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    assert!(
        (size1.x - 1180.0).abs() < 1.0 && (size1.y - 740.0).abs() < 1.0,
        "manual width change at clamped 150% must update width to 1180 while still restoring height 740: {size1:?}"
    );

    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    for _ in 0..8 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    size1.y = 600.0; // deliberate shrink well below ~658.67 ceiling
    for _ in 0..3 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, &mut size1, egui::pos2(40.0, 20.0), 1.0);
    }
    assert!(
        (size1.x - 1180.0).abs() < 1.0 && (size1.y - 600.0).abs() < 1.0,
        "deliberate manual shrink below clamp ceiling must persist as new preferred height 600: {size1:?}"
    );

    // 3. 1080p @ 125% (1920x1020, logical 1536x816): 1060x710 -> 150% (clamped to 133% & ~580.45h) -> 100% restores 1060x710.
    let ctx2 = egui::Context::default();
    configure_theme(&ctx2, UiTheme::Graphite);
    let mut app2 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app2.ui_scale.test_monitor_metrics = Some(mk_metrics(1920, 1020, 1.25));
    let mut size2 = egui::vec2(1060.0, 710.0);
    for _ in 0..4 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, &mut size2, egui::pos2(80.0, 40.0), 1.25);
    }
    app2.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    for _ in 0..8 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, &mut size2, egui::pos2(20.0, 10.0), 1.25);
    }
    assert!(size2.y <= 582.0, "150% on 1080p@125% must clamp height near 580: {size2:?}");
    app2.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    for _ in 0..4 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, &mut size2, egui::pos2(20.0, 10.0), 1.25);
    }
    assert!(
        (size2.x - 1060.0).abs() < 1.0 && (size2.y - 710.0).abs() < 1.0,
        "switching 150% -> 100% on 1080p@125% must restore 1060x710: {size2:?}"
    );

    // 4. 1080p @ 150% (1920x1020, logical 1280x680): 1060x620 -> 110% (clamped to 109% & ~583.5h) -> Auto restores 1060x620.
    let ctx3 = egui::Context::default();
    configure_theme(&ctx3, UiTheme::Graphite);
    let mut app3 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app3.ui_scale.test_monitor_metrics = Some(mk_metrics(1920, 1020, 1.5));
    let mut size3 = egui::vec2(1060.0, 620.0);
    for _ in 0..4 {
        let _ = run_step(&ctx3, &mut app3, &mut frame, &mut size3, egui::pos2(40.0, 20.0), 1.5);
    }
    app3.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct110;
    for _ in 0..8 {
        let _ = run_step(&ctx3, &mut app3, &mut frame, &mut size3, egui::pos2(10.0, 10.0), 1.5);
    }
    assert!(size3.y < 590.0, "110% on 1080p@150% should clamp height near 583.5: {size3:?}");
    app3.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Auto;
    for _ in 0..4 {
        let _ = run_step(&ctx3, &mut app3, &mut frame, &mut size3, egui::pos2(10.0, 10.0), 1.5);
    }
    assert!(
        (size3.x - 1060.0).abs() < 1.0 && (size3.y - 620.0).abs() < 1.0,
        "switching 110% -> Auto on 1080p@150% must restore 1060x620: {size3:?}"
    );

    // 5. Dragging onto a tighter monitor and back (both with zoom change AND same zoom 100%)
    //    must restore the original preferred logical size!
    let ctx4 = egui::Context::default();
    configure_theme(&ctx4, UiTheme::Graphite);
    let mut app4 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    let mon_2k = mk_metrics(2560, 1392, 1.0);
    let mon_tight = mk_metrics(1920, 1020, 1.5); // logical 1280x680 -> max_inner(1.0) = 1264x636
    let mon_1080 = mk_metrics(1920, 1032, 1.0);  // logical 1920x1032 -> max_inner(1.0) = 1904x988
    app4.ui_scale.test_monitor_metrics = Some(mon_2k);
    let mut size4 = egui::vec2(1200.0, 800.0);
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    }
    // Drag onto tight monitor (zoom changes 1.25 -> 1.0 and height clamps 800 -> 636):
    app4.ui_scale.test_in_movesize = Some(true);
    app4.ui_scale.test_monitor_metrics = Some(mon_tight);
    let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(20.0, 10.0), 1.5);
    app4.ui_scale.test_in_movesize = Some(false);
    for _ in 0..8 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(20.0, 10.0), 1.5);
    }
    assert!(size4.y <= 637.0, "tight monitor must clamp height to <=636: {size4:?}");
    // Drag back onto 2K monitor (zoom 1.0 -> 1.25): must restore 1200x800!
    app4.ui_scale.test_in_movesize = Some(true);
    app4.ui_scale.test_monitor_metrics = Some(mon_2k);
    let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    app4.ui_scale.test_in_movesize = Some(false);
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    }
    assert!(
        (size4.x - 1200.0).abs() < 1.0 && (size4.y - 800.0).abs() < 1.0,
        "dragging back from tight monitor to 2K must restore 1200x800: {size4:?}"
    );

    // Same-zoom drag: 1080p@100% (1.0x, 1100x740) -> 1080p@150% (1.0x, clamps height to 636) -> back to 1080p@100%!
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    app4.ui_scale.test_monitor_metrics = Some(mon_1080);
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    }
    size4 = egui::vec2(1100.0, 740.0);
    for _ in 0..4 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    }
    app4.ui_scale.test_in_movesize = Some(true);
    app4.ui_scale.test_monitor_metrics = Some(mon_tight);
    // Simulate OS pre-clamping window height to 636 during drag before WM_EXITSIZEMOVE fires!
    size4.y = 636.0;
    let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(20.0, 10.0), 1.5);
    app4.ui_scale.test_in_movesize = Some(false);
    for _ in 0..8 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(20.0, 10.0), 1.5);
    }
    assert!(size4.y <= 637.0, "same-zoom drag onto tight monitor must clamp height to <=636: {size4:?}");
    let (rec_tight_inner, _, _, _) =
        crate::ui::app_shell::viewport_geometry_for_record(&ctx4, Some(&app4.ui_scale))
            .expect("tight-monitor geometry for record");
    assert!(
        (rec_tight_inner.width() - 1100.0).abs() < 1.0
            && (rec_tight_inner.height() - 740.0).abs() < 1.0,
        "OS pre-clamping during drag onto tighter monitor must preserve preferred 1100x740: {:?}",
        rec_tight_inner.size()
    );
    app4.ui_scale.test_in_movesize = Some(true);
    app4.ui_scale.test_monitor_metrics = Some(mon_1080);
    let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    app4.ui_scale.test_in_movesize = Some(false);
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, &mut size4, egui::pos2(100.0, 80.0), 1.0);
    }
    assert!(
        (size4.x - 1100.0).abs() < 1.0 && (size4.y - 740.0).abs() < 1.0,
        "same-zoom drag back to spacious 1080p@100% must restore 1100x740: {size4:?}"
    );

    // 6. Startup across restart while clamped: saved window.json holds unclamped 1060x710,
    //    app starts at 150% on 1080p@100% (loaded_zoom=1.5), settles at clamped 1060x658.67,
    //    then switching to 100% restores 1060x710!
    let ctx5 = egui::Context::default();
    configure_theme(&ctx5, UiTheme::Graphite);
    ctx5.options_mut(|o| o.zoom_factor = 1.5);
    let saved_unclamped = WindowPlacementState {
        x: 60.0,
        y: 20.0,
        width: 1060.0,
        height: 710.0,
        maximized: false,
        dpi_scale: 1.5,
        phys_x: Some(90),
        phys_y: Some(30),
    };
    let mut app5 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Pct150,
            ..Config::default()
        },
        Tab::Settings,
    );
    app5.ui_scale = crate::ui::app_shell::UiScaleController::init_for_startup(
        &ctx5,
        AppUiScale::Pct150,
        Some(saved_unclamped),
        Some(mon_1080),
        Some((90, 30)),
    );
    app5.ui_scale.test_monitor_metrics = Some(mon_1080);
    let mut size5 = egui::vec2(1060.0, 658.67);
    for _ in 0..8 {
        let _ = run_step(&ctx5, &mut app5, &mut frame, &mut size5, egui::pos2(60.0, 20.0), 1.0);
    }
    app5.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    for _ in 0..4 {
        let _ = run_step(&ctx5, &mut app5, &mut frame, &mut size5, egui::pos2(60.0, 20.0), 1.0);
    }
    assert!(
        (size5.x - 1060.0).abs() < 1.0 && (size5.y - 710.0).abs() < 1.0,
        "restarting while clamped at 150% and later switching to 100% must restore saved 1060x710: {size5:?}"
    );

    app1.dirty_cfg = false;
    app2.dirty_cfg = false;
    app3.dirty_cfg = false;
    app4.dirty_cfg = false;
    app5.dirty_cfg = false;
}

#[test]
fn app_ui_scale_unmaximize_and_async_resize_preserve_preferred_size() {
    use crate::config::AppUiScale;
    use crate::glass_scene::{MonitorMetrics, WindowPlacementState};
    use windows::Win32::Foundation::RECT;

    let mk_metrics = |w: i32, h: i32, dpi: f32| MonitorMetrics {
        work: RECT { left: 0, top: 0, right: w, bottom: h },
        native_dpi: dpi,
    };

    let last_inner_cmd = |out: &egui::FullOutput| -> Option<egui::Vec2> {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .and_then(|v| {
                v.commands.iter().rev().find_map(|c| match c {
                    egui::ViewportCommand::InnerSize(sz) => Some(*sz),
                    _ => None,
                })
            })
    };

    let run_step = |ctx: &egui::Context,
                    app: &mut DbdSuiteApp,
                    frame: &mut eframe::Frame,
                    dt: f64,
                    cur_size: &mut egui::Vec2,
                    apply_inner_cmd: bool,
                    maximized: bool,
                    native_dpi: f32| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, *cur_size)),
            time: Some(ctx.input(|i| i.time) + dt),
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.native_pixels_per_point = Some(native_dpi);
        vp.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(80.0, 50.0), *cur_size));
        vp.outer_rect = Some(egui::Rect::from_min_size(
            egui::pos2(72.0, 18.0),
            egui::vec2(cur_size.x + 16.0, cur_size.y + 44.0),
        ));
        vp.maximized = Some(maximized);
        let out = ctx.run(input, |ctx| eframe::App::update(app, ctx, frame));
        if apply_inner_cmd {
            if let Some(sz) = last_inner_cmd(&out) {
                *cur_size = sz;
            }
        }
        out
    };

    let mut frame = eframe::Frame::_new_kittest();
    let mon_1080 = mk_metrics(1920, 1032, 1.0);
    let mon_tight = mk_metrics(1920, 1020, 1.5); // max_inner(1.0) = 1264x636
    let mon_2k = mk_metrics(2560, 1392, 1.0);

    // 1. Scale change while maximized (100% -> 150%) then unmaximize:
    //    OS restores stale 100%-sized physical frame (clamped to min 860x580pt at 1.5x);
    //    controller must resize unmaximized window to clamped 1120x658.67 AND keep preferred 1120x740!
    let ctx1 = egui::Context::default();
    configure_theme(&ctx1, UiTheme::Graphite);
    let mut app1 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app1.ui_scale.test_monitor_metrics = Some(mon_1080);
    let mut size1 = egui::vec2(1120.0, 740.0);
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, 0.05, &mut size1, true, false, 1.0);
    }
    // Maximize and switch to 150% while maximized:
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    let mut max_size1 = egui::vec2(1920.0, 1032.0);
    for _ in 0..4 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, 0.05, &mut max_size1, true, true, 1.0);
    }
    assert!((ctx1.zoom_factor() - 1.5).abs() < 1e-4);
    // User unmaximizes -> OS restores old 1120x740px normal frame which at 1.5x is 860x580pt (min-clamped):
    size1 = egui::vec2(860.0, 580.0);
    for _ in 0..6 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, 0.05, &mut size1, true, false, 1.0);
    }
    assert!(
        (size1.x - 1120.0).abs() < 1.0 && (size1.y - 658.67).abs() < 1.5,
        "unmaximizing after 100%->150% while maximized must resize to clamped 1120x658.67, got {size1:?}"
    );
    app1.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    for _ in 0..5 {
        let _ = run_step(&ctx1, &mut app1, &mut frame, 0.05, &mut size1, true, false, 1.0);
    }
    assert!(
        (size1.x - 1120.0).abs() < 1.0 && (size1.y - 740.0).abs() < 1.0,
        "switching back to 100% after maximized scale change must restore preferred 1120x740, got {size1:?}"
    );

    // 2. Clamped on tight monitor -> maximize -> move maximized window to spacious monitor -> unmaximize:
    //    OS restores stale clamped 1100x636; controller must automatically restore preferred 1100x740!
    let ctx2 = egui::Context::default();
    configure_theme(&ctx2, UiTheme::Graphite);
    let mut app2 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Pct100,
            ..Config::default()
        },
        Tab::Settings,
    );
    app2.ui_scale.test_monitor_metrics = Some(mon_1080);
    let mut size2 = egui::vec2(1100.0, 740.0);
    for _ in 0..4 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, 0.05, &mut size2, true, false, 1.0);
    }
    app2.ui_scale.test_monitor_metrics = Some(mon_tight);
    for _ in 0..6 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, 0.05, &mut size2, true, false, 1.5);
    }
    assert!(size2.y <= 637.0, "precondition: clamped on tight monitor: {size2:?}");
    // Maximize on tight monitor, then move maximized window back to spacious 1080p@100%:
    let mut max_size2 = egui::vec2(1280.0, 680.0);
    let _ = run_step(&ctx2, &mut app2, &mut frame, 0.05, &mut max_size2, true, true, 1.5);
    app2.ui_scale.test_monitor_metrics = Some(mon_1080);
    let mut max_size2_big = egui::vec2(1920.0, 1032.0);
    for _ in 0..4 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, 0.05, &mut max_size2_big, true, true, 1.0);
    }
    // Unmaximize on spacious monitor (OS restores stale 1100x636 from tight monitor):
    size2 = egui::vec2(1100.0, 636.0);
    for _ in 0..6 {
        let _ = run_step(&ctx2, &mut app2, &mut frame, 0.05, &mut size2, true, false, 1.0);
    }
    assert!(
        (size2.x - 1100.0).abs() < 1.0 && (size2.y - 740.0).abs() < 1.0,
        "unmaximizing after moving maximized clamped window to spacious monitor must restore 1100x740, got {size2:?}"
    );

    // 3. Startup maximized on 2K@100% (Auto=1.25x) with stale app.ron zoom=1.0 then unmaximize:
    //    OS normal frame has stale 1120x740px = 896x592pt at 1.25x; unmaximizing must restore 1120x740pt!
    let ctx3 = egui::Context::default();
    configure_theme(&ctx3, UiTheme::Graphite);
    let saved_max = WindowPlacementState {
        x: 200.0,
        y: 120.0,
        width: 1120.0,
        height: 740.0,
        maximized: true,
        dpi_scale: 1.0,
        phys_x: Some(200),
        phys_y: Some(120),
    };
    let mut app3 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Auto,
            ..Config::default()
        },
        Tab::Settings,
    );
    app3.ui_scale = crate::ui::app_shell::UiScaleController::init_for_startup(
        &ctx3,
        AppUiScale::Auto,
        Some(saved_max),
        Some(mon_2k),
        Some((200, 120)),
    );
    app3.ui_scale.test_monitor_metrics = Some(mon_2k);
    let mut max_size3 = egui::vec2(2048.0, 1113.6);
    for _ in 0..4 {
        let _ = run_step(&ctx3, &mut app3, &mut frame, 0.05, &mut max_size3, true, true, 1.0);
    }
    let mut size3 = egui::vec2(896.0, 592.0); // stale 1120x740px / 1.25
    for _ in 0..6 {
        let _ = run_step(&ctx3, &mut app3, &mut frame, 0.05, &mut size3, true, false, 1.0);
    }
    assert!(
        (size3.x - 1120.0).abs() < 1.0 && (size3.y - 740.0).abs() < 1.0,
        "unmaximizing after startup zoom mismatch must restore saved 1120x740pt instead of 896x592pt, got {size3:?}"
    );

    // 4. Rapid mouse-move frames (dt=5ms) before winit's SWP_ASYNCWINDOWPOS delivers InnerSize:
    //    must NOT exhaust suppression and corrupt preferred_inner_pt with stale old_px / new_zoom!
    let ctx4 = egui::Context::default();
    configure_theme(&ctx4, UiTheme::Graphite);
    let mut app4 = new_test_ui_app(
        Config {
            tutorial_prompt_seen: true,
            app_ui_scale: AppUiScale::Pct100,
            ..Config::default()
        },
        Tab::Settings,
    );
    app4.ui_scale.test_monitor_metrics = Some(mon_1080);
    let mut size4 = egui::vec2(1400.0, 950.0);
    for _ in 0..4 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, 0.05, &mut size4, true, false, 1.0);
    }
    // Switch 100% -> 150%: Phase 1 queues 1.5x, Phase 2 emits InnerSize(1269.33, 658.67),
    // then 6 rapid 5ms frames occur while OS still reports stale 1400x950px / 1.5 = 933.3x633.3pt!
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct150;
    let _ = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut size4, false, false, 1.0);
    let mut stale_size4 = egui::vec2(1400.0 / 1.5, 950.0 / 1.5);
    let out_p2 = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut stale_size4, false, false, 1.0);
    let dispatched_150 = last_inner_cmd(&out_p2).expect("Phase 2 InnerSize for 150%");
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut stale_size4, false, false, 1.0);
    }
    assert!(
        app4.ui_scale.should_suppress_geometry_record(),
        "geometry recording must stay suppressed across rapid 5ms frames while async InnerSize is still in flight"
    );
    // Async WM_SIZE arrives with the dispatched 150% clamped size:
    size4 = dispatched_150;
    for _ in 0..4 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, 0.05, &mut size4, true, false, 1.0);
    }
    // Now switch back 150% -> 100% with another 6 rapid 5ms frames of stale 150% physical rect
    // (dispatched_150 * 1.5 = 1904x988pt at 1.0x) before async WM_SIZE lands:
    app4.shared.write_or_recover().cfg.app_ui_scale = AppUiScale::Pct100;
    let _ = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut size4, false, false, 1.0);
    let mut stale_unzoomed = egui::vec2(dispatched_150.x * 1.5, dispatched_150.y * 1.5);
    let out_back = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut stale_unzoomed, false, false, 1.0);
    let dispatched_100 = last_inner_cmd(&out_back).expect("Phase 2 InnerSize for 100%");
    assert!(
        (dispatched_100.x - 1400.0).abs() < 1.0 && (dispatched_100.y - 950.0).abs() < 1.0,
        "rapid 5ms frames before 150% WM_SIZE must not corrupt preferred 1400x950: got {dispatched_100:?}"
    );
    for _ in 0..6 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, 0.005, &mut stale_unzoomed, false, false, 1.0);
    }
    assert!(app4.ui_scale.should_suppress_geometry_record());
    size4 = dispatched_100;
    for _ in 0..4 {
        let _ = run_step(&ctx4, &mut app4, &mut frame, 0.05, &mut size4, true, false, 1.0);
    }
    let (rec_final, _, _, _) =
        crate::ui::app_shell::viewport_geometry_for_record(&ctx4, Some(&app4.ui_scale))
            .expect("settled final geometry");
    assert!(
        (rec_final.width() - 1400.0).abs() < 1.0 && (rec_final.height() - 950.0).abs() < 1.0,
        "rapid 5ms frames before 100% WM_SIZE must not corrupt final preferred 1400x950: {:?}",
        rec_final.size()
    );

    app1.dirty_cfg = false;
    app2.dirty_cfg = false;
    app3.dirty_cfg = false;
    app4.dirty_cfg = false;
}

#[test]
fn topbar_feature_search_and_reset_positions_fit_all_widths_and_themes() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.exclude_from_capture = true;
    cfg.only_when_dbd_active = true;
    cfg.edit_mode = true; // Worst-case 3 active topbar dots simultaneously!
    let mut app = new_test_ui_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            for size in [
                egui::vec2(860.0, 580.0),
                egui::vec2(1008.0, 640.0), // Exact non-compact boundary (full_w = 980)
                egui::vec2(1040.0, 680.0),
                egui::vec2(1060.0, 710.0),
                egui::vec2(1148.0, 720.0), // Exact wide Reset-label boundary (full_w = 1120)
                egui::vec2(1280.0, 800.0),
            ] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                    s.cfg.edit_mode = true;
                    s.layout_studio_mode = false;
                }
                let mut out = egui::FullOutput::default();
                for _ in 0..2 {
                    let mut input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(1.0);
                    out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                }
                let find = |needle: &str| -> egui::Rect {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.job.text == needle => {
                                Some(t.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            panic!("missing topbar label {needle:?} at {size:?} ({theme:?}/{lang:?})")
                        })
                };
                let full_w = size.x - 28.0;
                let compact = full_w < 980.0;
                let show_reset_label = full_w >= 1120.0;
                let brand = find("DBD Overlay");
                let prof_1v1 = find("1v1");
                let studio = find(if compact {
                    lang.t("Редактор", "Editor")
                } else {
                    lang.t("Редактор HUD", "HUD Editor")
                });
                let move_btn = find(if compact {
                    lang.t("Позиции", "Move")
                } else {
                    lang.t("Позиции", "Move HUD")
                });
                let dbd_only = find(if compact {
                    "DBD"
                } else {
                    lang.t("Только DBD", "DBD Only")
                });
                let search_hint = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.galley.job.text == lang.t("Поиск функций…", "Search features…")
                                || t.galley.job.text == lang.t("Поиск…", "Search…") =>
                        {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        panic!("missing topbar search input at {size:?} ({theme:?}/{lang:?})")
                    });
                assert!(
                    prof_1v1.right() + 6.0 < search_hint.left()
                        && search_hint.right() + 6.0 < studio.left(),
                    "search box overlaps neighbors at {size:?} ({theme:?}/{lang:?}): 1v1={prof_1v1:?}, search={search_hint:?}, studio={studio:?}"
                );
                assert!(
                    (brand.center().y - search_hint.center().y).abs() <= 4.0,
                    "search box misaligned vertically at {size:?}: brand={brand:?}, search={search_hint:?}"
                );
                if show_reset_label {
                    let reset_lbl = find(lang.t("Сброс", "Reset"));
                    assert!(
                        move_btn.right() + 4.0 < reset_lbl.left()
                            && reset_lbl.right() + 4.0 < dbd_only.left(),
                        "Reset label overlaps neighbors at {size:?} ({theme:?}/{lang:?}): move={move_btn:?}, reset={reset_lbl:?}, dbd={dbd_only:?}"
                    );
                } else {
                    // Compact icon button still reserves at least 26px between Move HUD and DBD Only.
                    assert!(
                        dbd_only.left() - move_btn.right() >= 30.0,
                        "insufficient room for compact Reset icon button at {size:?} ({theme:?}/{lang:?}): move={move_btn:?}, dbd={dbd_only:?}"
                    );
                }

                // Edit mode banner fits BOTH Reset Positions & Done buttons cleanly even at 860w!
                let banner_txt = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text.contains("Alt") => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("edit_mode banner text");
                let banner_reset = find(lang.t("По умолчанию", "Reset Positions"));
                let banner_done = find(lang.t("Готово", "Done"));
                assert!(
                    banner_txt.right() + 6.0 < banner_reset.left()
                        && banner_reset.right() + 4.0 < banner_done.left()
                        && banner_done.right() <= size.x - 10.0,
                    "edit_mode banner buttons collided at {size:?} ({lang:?}): txt={banner_txt:?}, reset={banner_reset:?}, done={banner_done:?}"
                );
            }
        }
    }
    app.dirty_cfg = false;
}

#[test]
fn topbar_reset_positions_popover_resets_single_all_and_dismisses() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::LiquidGlass);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::LiquidGlass;
    cfg.map.x = 340;
    cfg.map.y = 140;
    cfg.map_corner_preset = 0;
    cfg.ds.x = 720;
    cfg.ds.y = 290;
    cfg.ds_position_mode = 2;
    let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let click = |ctx: &egui::Context,
                 app: &mut DbdSuiteApp,
                 frame: &mut eframe::Frame,
                 pt: egui::Pos2| {
        let _ = run(
            ctx,
            app,
            frame,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run(
            ctx,
            app,
            frame,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
    };

    let out0 = run(&ctx, &mut app, &mut frame, vec![]);
    let move_r = out0
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Позиции" => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("Move button");
    let dbd_r = out0
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "DBD" => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("DBD button");
    // Reset icon button sits centered horizontally between Move and DBD buttons.
    let reset_btn_pt = egui::pos2((move_r.right() + dbd_r.left()) * 0.5, move_r.center().y);
    let _ = click(&ctx, &mut app, &mut frame, reset_btn_pt);
    assert!(app.topbar_tools.reset_pos_open, "clicking reset icon must open popover");

    let out_open = run(&ctx, &mut app, &mut frame, vec![]);
    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
            _ => None,
        })
    };
    let header_r = find_text(&out_open, "Позиции оверлеев").expect("popover header");
    let moved_badge = find_text(&out_open, "смещено: 2").expect("moved count badge");
    let reset_all_r = find_text(&out_open, "Сбросить все позиции").expect("Reset All button");
    assert!(
        header_r.left() >= 12.0 && moved_badge.right() <= size.x - 12.0 && reset_all_r.bottom() <= size.y - 12.0,
        "popover must fit completely inside 860x580: header={header_r:?}, badge={moved_badge:?}, all={reset_all_r:?}"
    );

    // 1. Click the first individual "Сбросить" button (Map) -> shows warning FIRST without resetting!
    let single_reset_r = find_text(&out_open, "Сбросить").expect("single overlay Reset button");
    let _ = click(&ctx, &mut app, &mut frame, single_reset_r.center());
    {
        let s = app.shared.read_or_recover();
        assert!(s.cfg.is_overlay_position_custom(OverlayPosSlot::Map), "Map must NOT reset before confirmation");
        assert!(s.cfg.is_overlay_position_custom(OverlayPosSlot::Ds), "DS must stay moved");
    }
    let out_warn_single = run(&ctx, &mut app, &mut frame, vec![]);
    let cancel_single_r = find_text(&out_warn_single, "Отмена").expect("Cancel button in single reset warning");
    assert!(
        find_text(&out_warn_single, "Подтвердить").is_some(),
        "Confirm button must appear in single reset warning"
    );
    // Clicking "Отмена" cancels reset and preserves Map position intact!
    let _ = click(&ctx, &mut app, &mut frame, cancel_single_r.center());
    assert!(app.topbar_tools.pending_reset_confirm.is_none());
    assert!(app.shared.read_or_recover().cfg.is_overlay_position_custom(OverlayPosSlot::Map));

    // Confirm single-slot Map reset -> resets ONLY Map, leaves DS moved, and offers 1-click Undo!
    let out_open2 = run(&ctx, &mut app, &mut frame, vec![]);
    let single_reset_r2 = find_text(&out_open2, "Сбросить").expect("single overlay Reset button");
    let _ = click(&ctx, &mut app, &mut frame, single_reset_r2.center());
    let out_warn_single2 = run(&ctx, &mut app, &mut frame, vec![]);
    let confirm_single_r = find_text(&out_warn_single2, "Подтвердить").expect("Confirm single reset");
    let _ = click(&ctx, &mut app, &mut frame, confirm_single_r.center());
    {
        let s = app.shared.read_or_recover();
        assert!(!s.cfg.is_overlay_position_custom(OverlayPosSlot::Map), "Map must be reset after confirm");
        assert!(s.cfg.is_overlay_position_custom(OverlayPosSlot::Ds), "DS must stay moved");
        assert_eq!(s.cfg.custom_overlay_position_count(), 1);
    }
    assert!(app.dirty_cfg);

    // 1-click Undo restores Map back to (340, 140) with map_corner_preset = 0!
    let out_after_single = run(&ctx, &mut app, &mut frame, vec![]);
    let undo_single_r = find_text(&out_after_single, "↩ Вернуть предыдущую раскладку")
        .expect("1-click Undo button after single reset");
    let _ = click(&ctx, &mut app, &mut frame, undo_single_r.center());
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (340, 140, 0));
        assert_eq!((s.cfg.ds.x, s.cfg.ds.y, s.cfg.ds_position_mode), (720, 290, 2));
        assert_eq!(s.cfg.custom_overlay_position_count(), 2);
    }

    // 2. Click "Сбросить все позиции" -> warning appears, Escape cancels warning while keeping popover open!
    let out_mid = run(&ctx, &mut app, &mut frame, vec![]);
    let reset_all_r2 = find_text(&out_mid, "Сбросить все позиции").expect("Reset All button");
    let _ = click(&ctx, &mut app, &mut frame, reset_all_r2.center());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 2);
    let out_warn_all = run(&ctx, &mut app, &mut frame, vec![]);
    let confirm_all_r = find_text(&out_warn_all, "Подтвердить").expect("Confirm Reset All");
    assert!(
        confirm_all_r.bottom() <= size.y - 12.0,
        "reset warning footer must fit inside 860x580: {confirm_all_r:?}"
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.topbar_tools.reset_pos_open, "first Escape cancels warning and keeps popover open");
    assert!(app.topbar_tools.pending_reset_confirm.is_none());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 2);

    // Now confirm Reset All -> resets BOTH Map & DS -> close & reopen popover -> 1-click Undo STILL restores ALL!
    let out_mid2 = run(&ctx, &mut app, &mut frame, vec![]);
    let reset_all_r3 = find_text(&out_mid2, "Сбросить все позиции").expect("Reset All button");
    let _ = click(&ctx, &mut app, &mut frame, reset_all_r3.center());
    let out_warn_all2 = run(&ctx, &mut app, &mut frame, vec![]);
    let confirm_all_r2 = find_text(&out_warn_all2, "Подтвердить").expect("Confirm Reset All");
    let _ = click(&ctx, &mut app, &mut frame, confirm_all_r2.center());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 0);
    let out_done = run(&ctx, &mut app, &mut frame, vec![]);
    assert!(find_text(&out_done, "Все позиции по умолчанию").is_some());
    assert!(find_text(&out_done, "↩ Вернуть предыдущую раскладку").is_some());

    // Escape closes the popover cleanly without losing the saved Undo snapshot.
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.topbar_tools.reset_pos_open);
    assert!(app.has_undo_positions_for_active_profile());

    // Reopen popover and click 1-click Undo -> restores BOTH Map and DS completely!
    let _ = click(&ctx, &mut app, &mut frame, reset_btn_pt);
    let out_reopen = run(&ctx, &mut app, &mut frame, vec![]);
    let undo_all_r = find_text(&out_reopen, "↩ Вернуть предыдущую раскладку")
        .expect("Undo must persist after reopening popover");
    let _ = click(&ctx, &mut app, &mut frame, undo_all_r.center());
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (340, 140, 0));
        assert_eq!((s.cfg.ds.x, s.cfg.ds.y, s.cfg.ds_position_mode), (720, 290, 2));
        assert_eq!(s.cfg.custom_overlay_position_count(), 2);
    }
    app.topbar_tools.close_popovers();

    // 3. Edit mode banner "По умолчанию" warns first -> Cancel keeps layout -> Confirm resets -> 1-click Undo restores!
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.edit_mode = true;
        s.cfg.timer.x = 400;
        s.cfg.timer.y = 120;
    }
    app.topbar_tools.reset_feedback = None;
    let out_banner = run(&ctx, &mut app, &mut frame, vec![]);
    let banner_reset_r = find_text(&out_banner, "По умолчанию").expect("edit_mode banner reset");
    let _ = click(&ctx, &mut app, &mut frame, banner_reset_r.center());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 3);
    let out_banner_warn = run(&ctx, &mut app, &mut frame, vec![]);
    let banner_cancel_r = find_text(&out_banner_warn, "Отмена").expect("banner reset Cancel");
    let _ = click(&ctx, &mut app, &mut frame, banner_cancel_r.center());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 3);

    let out_banner2 = run(&ctx, &mut app, &mut frame, vec![]);
    let banner_reset_r2 = find_text(&out_banner2, "По умолчанию").expect("edit_mode banner reset");
    let _ = click(&ctx, &mut app, &mut frame, banner_reset_r2.center());
    let out_banner_warn2 = run(&ctx, &mut app, &mut frame, vec![]);
    let banner_confirm_r = find_text(&out_banner_warn2, "Подтвердить").expect("banner reset Confirm");
    let _ = click(&ctx, &mut app, &mut frame, banner_confirm_r.center());
    assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 0);
    let out_banner_after = run(&ctx, &mut app, &mut frame, vec![]);
    let banner_undo_r = find_text(&out_banner_after, "↩ Вернуть раскладку")
        .expect("banner must show 1-click Undo right after confirmed reset");
    let _ = click(&ctx, &mut app, &mut frame, banner_undo_r.center());
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (340, 140, 0));
        assert_eq!((s.cfg.ds.x, s.cfg.ds.y, s.cfg.ds_position_mode), (720, 290, 2));
        assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (400, 120));
        assert_eq!(s.cfg.custom_overlay_position_count(), 3);
    }
    app.dirty_cfg = false;
}

#[test]
fn topbar_feature_search_navigates_executes_actions_and_respects_modals() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(860.0, 580.0);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    // 1. Ctrl+K (even via physical_key on non-Latin layout) opens search with Quick Access clamped inside 860x580.
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::K,
            physical_key: Some(egui::Key::K),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
    );
    assert!(app.topbar_tools.search_open);
    let out_open = run(&ctx, &mut app, &mut frame, vec![]);
    let quick_hdr = out_open
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "БЫСТРЫЙ ДОСТУП" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("Quick Access header");
    assert!(quick_hdr.left() >= 12.0 && quick_hdr.right() <= size.x - 12.0);

    // 2. Stationary pointer hovering row 0 must NOT fight keyboard ArrowDown!
    let first_row_r = out_open
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Сбросить позиции оверлеев" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("first quick-access row");
    let _ = run(&ctx, &mut app, &mut frame, vec![egui::Event::PointerMoved(first_row_r.center())]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.topbar_tools.search_selected, 1, "ArrowDown must advance even with mouse parked over row 0");

    // 3. Typing "прицел" + Enter navigates to StreakCrosshair & queues "crosshair" section scroll!
    app.topbar_tools.search_query = "прицел".into();
    app.topbar_tools.search_selected = 0;
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tab, Tab::StreakCrosshair);
    assert!(!app.topbar_tools.search_open);
    assert!(app.topbar_tools.search_query.is_empty());

    // 4. Searching "сброс позиций" and clicking the result opens the Reset Positions popover!
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "сброс позиций".into();
    let out_reset_q = run(&ctx, &mut app, &mut frame, vec![]);
    let row_r = out_reset_q
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Сбросить позиции оверлеев" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("Reset Positions search hit");
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(row_r.center()),
            egui::Event::PointerButton {
                pos: row_r.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![
            egui::Event::PointerMoved(row_r.center()),
            egui::Event::PointerButton {
                pos: row_r.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(!app.topbar_tools.search_open);
    assert!(app.topbar_tools.reset_pos_open, "activating Reset Positions from search must open its popover");

    // 5. Searching "obs" + Enter toggles exclude_from_capture directly.
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "obs".into();
    app.topbar_tools.search_selected = 0;
    assert!(!app.shared.read_or_recover().cfg.exclude_from_capture);
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.shared.read_or_recover().cfg.exclude_from_capture);

    // 6. Opening Tutorial closes popovers and suppresses Ctrl+K.
    app.topbar_tools.open_search();
    app.start_tutorial_from_settings(&ctx);
    assert!(!app.topbar_tools.search_open);
    let _ = run(
        &ctx,
        &mut app,
        &mut frame,
        vec![egui::Event::Key {
            key: egui::Key::K,
            physical_key: Some(egui::Key::K),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
    );
    assert!(!app.topbar_tools.search_open, "Ctrl+K must be suppressed while Tutorial is open");
    app.dirty_cfg = false;
}

#[test]
fn topbar_tools_regressions_scroll_focus_hotkeys_and_armed_reset() {
    let run_at = |ctx: &egui::Context,
                  app: &mut DbdSuiteApp,
                  frame: &mut eframe::Frame,
                  size: egui::Vec2,
                  time: f64,
                  events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               frame: &mut eframe::Frame,
               size: egui::Vec2,
               events: Vec<egui::Event>| {
        run_at(ctx, app, frame, size, 0.0, events)
    };
    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
            _ => None,
        })
    };

    // 1. Deep-section scroll from Feature Search works on first jump (both Enter in Google UI & Click in Liquid Glass).
    for (theme, use_click, query, expected_tab, expected_heading) in [
        (UiTheme::Graphite, false, "горячие клавиши", Tab::Settings, "ГОРЯЧИЕ КЛАВИШИ"),
        (UiTheme::LiquidGlass, true, "горячие клавиши", Tab::Settings, "ГОРЯЧИЕ КЛАВИШИ"),
        (UiTheme::Graphite, false, "разрешение", Tab::Settings, "РАЗРЕШЕНИЕ И ОБЛАСТЬ ИГРЫ"),
        (UiTheme::Graphite, false, "масштаб hud", Tab::Settings, "Масштаб HUD в DBD"),
        (UiTheme::LiquidGlass, true, "масштаб hud", Tab::Settings, "Масштаб HUD в DBD"),
        (UiTheme::Graphite, false, "мини оверлей", Tab::Swf, "МИНИ-ОВЕРЛЕЙ ПАТИ"),
        (UiTheme::Graphite, false, "авторы схем", Tab::Map, "АВТОРЫ СХЕМ И ОФФЛАЙН-КЭШ"),
        (UiTheme::Graphite, false, "прицел", Tab::StreakCrosshair, "ПРИЦЕЛ"),
    ] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(860.0, 580.0);
        let mut t = 0.0;
        let _ = run_at(&ctx, &mut app, &mut frame, size, t, vec![]);
        app.topbar_tools.open_search();
        app.topbar_tools.search_query = query.into();
        t += 0.05;
        let _ = run_at(&ctx, &mut app, &mut frame, size, t, vec![]);
        t += 0.05;
        let out_q = run_at(&ctx, &mut app, &mut frame, size, t, vec![]);
        t += 0.05;
        if use_click {
            let first = search_features(query, UiLang::Ru)
                .first()
                .copied()
                .expect("expected search hit");
            let hit_r = find_text(&out_q, first.title(UiLang::Ru)).unwrap_or_else(|| {
                let texts: Vec<_> = out_q
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some((t.galley.job.text.clone(), t.visual_bounding_rect())),
                        _ => None,
                    })
                    .collect();
                panic!(
                    "missing search hit row {:?} for query {:?} ({:?}); search_open={}; shapes={:?}",
                    first.title(UiLang::Ru),
                    query,
                    theme,
                    app.topbar_tools.search_open,
                    texts.iter().filter(|(_, r)| r.top() < 260.0).collect::<Vec<_>>()
                );
            });
            let _ = run_at(
                &ctx,
                &mut app,
                &mut frame,
                size,
                t,
                vec![
                    egui::Event::PointerMoved(hit_r.center()),
                    egui::Event::PointerButton {
                        pos: hit_r.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            t += 0.05;
            let _ = run_at(
                &ctx,
                &mut app,
                &mut frame,
                size,
                t,
                vec![
                    egui::Event::PointerMoved(hit_r.center()),
                    egui::Event::PointerButton {
                        pos: hit_r.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        } else {
            let _ = run_at(
                &ctx,
                &mut app,
                &mut frame,
                size,
                t,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert_eq!(app.tab, expected_tab);
        let mut out_final = egui::FullOutput::default();
        for _ in 0..25 {
            t += 0.05;
            out_final = run_at(&ctx, &mut app, &mut frame, size, t, vec![]);
        }
        let r = find_text(&out_final, expected_heading).unwrap_or_else(|| {
            panic!("deep section {expected_heading:?} not scrolled into view for {query:?} ({theme:?}, click={use_click})")
        });
        assert!(
            r.top() >= 46.0 && r.bottom() <= size.y,
            "deep section {expected_heading:?} outside viewport: {r:?}"
        );
        app.dirty_cfg = false;
    }

    // 2. Armed profile reset ("Сбросить?" / "Reset?") + 3 active dots never hides or overlaps search across ALL boundary widths!
    for lang in [UiLang::Ru, UiLang::En] {
        for size in [
            egui::vec2(860.0, 580.0),
            egui::vec2(1008.0, 640.0),
            egui::vec2(1058.0, 710.0),
            egui::vec2(1148.0, 720.0),
            egui::vec2(1188.0, 720.0),
            egui::vec2(1280.0, 800.0),
        ] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, UiTheme::Graphite);
            let mut cfg = Config::default();
            cfg.tutorial_prompt_seen = true;
            cfg.ui_lang = lang;
            cfg.exclude_from_capture = true;
            cfg.only_when_dbd_active = true;
            cfg.edit_mode = true;
            let mut app = new_test_ui_app(cfg, Tab::Map);
            app.confirm_profile_reset = Some((ModeProfileId::OneVOne, Instant::now()));
            let mut frame = eframe::Frame::_new_kittest();
            let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
            let out = run(&ctx, &mut app, &mut frame, size, vec![]);
            let search_r = find_text(&out, lang.t("Поиск…", "Search…"))
                .or_else(|| find_text(&out, lang.t("Поиск функций…", "Search features…")))
                .unwrap_or_else(|| {
                    panic!("search box disappeared at {size:?} ({lang:?}) when profile reset armed")
                });
            let arm_r = find_text(&out, lang.t("Сбросить?", "Reset?")).expect("armed profile pill");
            let studio_r = find_text(&out, lang.t("Редактор", "Editor"))
                .or_else(|| find_text(&out, lang.t("Редактор HUD", "HUD Editor")))
                .expect("HUD Editor pill");
            assert!(
                arm_r.right() + 4.0 < search_r.left() && search_r.right() + 4.0 < studio_r.left(),
                "armed topbar overlap at {size:?} ({lang:?}): arm={arm_r:?}, search={search_r:?}, studio={studio_r:?}"
            );
            let _ = run(
                &ctx,
                &mut app,
                &mut frame,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::K,
                    physical_key: Some(egui::Key::K),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
            );
            let out_k = run(&ctx, &mut app, &mut frame, size, vec![]);
            assert!(app.topbar_tools.search_open);
            assert!(
                find_text(&out_k, lang.t("БЫСТРЫЙ ДОСТУП", "QUICK ACCESS")).is_some(),
                "Ctrl+K popup failed to render at {size:?} ({lang:?})"
            );
            app.dirty_cfg = false;
        }
    }

    // 3. Clicking empty area inside Reset popover never clicks through to underlying Map button,
    //    and right-clicking outside dismisses the popover cleanly.
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.map.x = 340;
        cfg.map.y = 140;
        cfg.map_corner_preset = 0;
        let mut app = new_test_ui_app(cfg, Tab::Map);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(860.0, 580.0);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let out_base = run(&ctx, &mut app, &mut frame, size, vec![]);
        let under_btn = out_base
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains("Считать сейчас") => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("Map Detect Now button");
        app.topbar_tools.open_reset_positions();
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let pt = under_btn.center();
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !app.shared.read_or_recover().force_ocr_now,
            "click inside Reset popover must not pass through to underlying Map button"
        );
        assert!(app.topbar_tools.reset_pos_open);

        let out_pop = run(&ctx, &mut app, &mut frame, size, vec![]);
        let p_1v1 = find_text(&out_pop, "1v1").expect("1v1 pill");
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![
                egui::Event::PointerMoved(p_1v1.center()),
                egui::Event::PointerButton {
                    pos: p_1v1.center(),
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            !app.topbar_tools.reset_pos_open,
            "right-clicking outside Reset popover must dismiss it"
        );
        app.dirty_cfg = false;
    }

    // 4. Clicking outside Feature Search directly into another TextEdit preserves focus on that TextEdit.
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.swf_nick = "Nick".into();
        let mut app = new_test_ui_app(cfg, Tab::Swf);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1280.0, 720.0);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let out0 = run(&ctx, &mut app, &mut frame, size, vec![]);
        let nick_r = find_text(&out0, "Nick").expect("SWF Nick input");
        app.topbar_tools.open_search();
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        assert!(app.shared.read_or_recover().ui_search_open);
        let pt = nick_r.center();
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Text("X".into()),
            ],
        );
        assert_eq!(app.tab, Tab::Swf);
        assert!(!app.topbar_tools.search_open);
        assert!(!app.shared.read_or_recover().ui_search_open);
        assert!(
            app.shared.read_or_recover().cfg.swf_nick.contains('X'),
            "clicking SWF Nick outside search must keep focus on SWF Nick"
        );
        app.dirty_cfg = false;
    }

    // 5. Hovering '×' clear button keeps PointingHand cursor; Ctrl+K selects existing query so typing replaces it;
    //    ui_search_open suppresses non-emergency hotkeys while keeping emergency bw_stop active.
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        let mut app = new_test_ui_app(cfg, Tab::Map);
        app.topbar_tools.open_search();
        app.topbar_tools.search_query = "прицел".into();
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 680.0);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        let out = run(&ctx, &mut app, &mut frame, size, vec![]);
        assert!(app.shared.read_or_recover().ui_search_open);
        assert!(!should_dispatch_hotkey(
            "map_toggle",
            false,
            app.shared.read_or_recover().ui_search_open,
            false,
            false,
            false
        ));
        assert!(should_dispatch_hotkey(
            "bw_stop",
            false,
            app.shared.read_or_recover().ui_search_open,
            false,
            false,
            true
        ));
        let x_r = find_text(&out, "×").expect("clear button");
        let out_hov = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![egui::Event::PointerMoved(x_r.center())],
        );
        assert_eq!(
            out_hov.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );

        // Dismiss keeping query, then press Ctrl+K and type "карта" -> replaces query cleanly.
        app.topbar_tools.close_search(false);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        assert!(!app.shared.read_or_recover().ui_search_open);
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![egui::Event::Key {
                key: egui::Key::K,
                physical_key: Some(egui::Key::K),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        let _ = run(
            &ctx,
            &mut app,
            &mut frame,
            size,
            vec![egui::Event::Text("карта".into())],
        );
        assert_eq!(app.topbar_tools.search_query, "карта");
        app.dirty_cfg = false;
    }

    // 6. Duplicate Overlay Positions row stays removed from Settings (lives in the topbar Reset popover).
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.timer.x = 500;
        cfg.timer.y = 80;
        let mut app = new_test_ui_app(cfg, Tab::Settings);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(960.0, 900.0);
        let _ = run(&ctx, &mut app, &mut frame, size, vec![]);
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "dbd_scale"));
        let mut t = 0.0;
        let mut out_s = egui::FullOutput::default();
        for _ in 0..20 {
            t += 0.05;
            out_s = run_at(&ctx, &mut app, &mut frame, size, t, vec![]);
        }
        assert!(
            find_text(&out_s, "Сбросить позиции").is_none(),
            "duplicate Settings Reset Positions button must remain removed"
        );
        app.dirty_cfg = false;
    }
}

#[test]
fn windows_light_theme_keeps_dark_dropdowns_search_and_inputs_across_all_sections() {
    use eframe::App as _;

    let luminance = |color: Color32| {
        let lin = |c: u8| {
            let v = f32::from(c) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(color.r()) + 0.7152 * lin(color.g()) + 0.0722 * lin(color.b())
    };
    let contrast = |a: Color32, b: Color32| {
        let la = luminance(a);
        let lb = luminance(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    };
    let collect = |out: &egui::FullOutput| {
        fn walk(
            shape: &egui::Shape,
            rects: &mut Vec<(egui::Rect, Color32)>,
            texts: &mut Vec<(String, egui::Rect, Color32)>,
        ) {
            match shape {
                egui::Shape::Rect(rs) if rs.fill.a() > 0 => rects.push((rs.rect, rs.fill)),
                egui::Shape::Text(t) => {
                    let col = t
                        .galley
                        .job
                        .sections
                        .first()
                        .map(|s| s.format.color)
                        .filter(|c| *c != Color32::PLACEHOLDER)
                        .or(t.override_text_color)
                        .unwrap_or(Color32::WHITE);
                    texts.push((t.galley.job.text.clone(), t.visual_bounding_rect(), col));
                }
                egui::Shape::Vec(v) => {
                    for child in v {
                        walk(child, rects, texts);
                    }
                }
                _ => {}
            }
        }
        let mut rects = Vec::new();
        let mut texts = Vec::new();
        for cs in &out.shapes {
            walk(&cs.shape, &mut rects, &mut texts);
        }
        (rects, texts)
    };
    let run_light = |ctx: &egui::Context,
                     app: &mut DbdSuiteApp,
                     frame: &mut eframe::Frame,
                     events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 820.0))),
            system_theme: Some(egui::Theme::Light),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| app.update(ctx, frame))
    };
    let click = |ctx: &egui::Context,
                 app: &mut DbdSuiteApp,
                 frame: &mut eframe::Frame,
                 pt: egui::Pos2| {
        let _ = run_light(
            ctx,
            app,
            frame,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run_light(
            ctx,
            app,
            frame,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run_light(ctx, app, frame, vec![])
    };

    // 1. Winstreak character picker ComboBox + search_input under Windows Light Theme across all 3 themes.
    for theme in [
        UiTheme::Graphite,
        UiTheme::QuietGraphite,
        UiTheme::LiquidGlass,
    ] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        cfg.ui_lang = UiLang::Ru;
        cfg.streak_character = "The Blight".into();
        let mut app = new_test_ui_app(cfg, Tab::StreakCrosshair);
        let mut frame = eframe::Frame::_new_kittest();

        let _ = run_light(&ctx, &mut app, &mut frame, vec![]);
        let out0 = run_light(&ctx, &mut app, &mut frame, vec![]);
        assert_eq!(ctx.theme(), egui::Theme::Dark, "Winstreak must stay Dark ({theme:?})");
        assert!(ctx.style().visuals.dark_mode);

        let (_, texts0) = collect(&out0);
        let combo_txt = crate::i18n::format_character_name("The Blight", UiLang::Ru);
        let (_, combo_r, _) = texts0
            .iter()
            .find(|(t, _, _)| t == combo_txt)
            .unwrap_or_else(|| panic!("locate Winstreak character ComboBox ({theme:?})"));

        // Click to open character dropdown with EMPTY search first (verify hint text contrast),
        // then verify typed Cyrillic query + filtered character row contrast.
        app.streak_char_search.clear();
        let out_hint = click(&ctx, &mut app, &mut frame, combo_r.center());
        let (hint_rects, hint_texts) = collect(&out_hint);
        let (_, hint_r, hint_col) = hint_texts
            .iter()
            .find(|(t, _, _)| t.contains("Поиск убийцы"))
            .unwrap_or_else(|| panic!("expected search hint text in Winstreak popup ({theme:?})"));
        let hint_bg = hint_rects
            .iter()
            .filter(|(r, _)| r.contains(hint_r.center()) && r.height() <= 40.0)
            .map(|(_, c)| *c)
            .next_back()
            .unwrap_or_else(|| panic!("expected search_input bg for hint ({theme:?})"));
        assert!(
            luminance(hint_bg) < 0.06 && contrast(*hint_col, hint_bg) >= 4.0,
            "Winstreak popup search hint must stay readable on dark bg ({theme:?}): fg={hint_col:?}, bg={hint_bg:?}"
        );

        app.streak_char_search = "Вескер".into();
        let out_open = run_light(&ctx, &mut app, &mut frame, vec![]);
        let (rects, texts) = collect(&out_open);
        let (_, wesker_r, wesker_col) = texts
            .iter()
            .find(|(t, _, _)| t.contains("Вескер") && t != "Вескер")
            .unwrap_or_else(|| panic!("expected filtered Wesker item in Winstreak popup ({theme:?})"));
        let popup_bg = rects
            .iter()
            .filter(|(r, _)| r.contains_rect(*wesker_r) && r.width() >= 220.0 && r.height() >= 60.0)
            .map(|(_, c)| *c)
            .next()
            .unwrap_or_else(|| panic!("expected Winstreak ComboBox popup rect ({theme:?})"));
        assert!(
            luminance(popup_bg) < 0.08,
            "Winstreak ComboBox popup must remain dark under Windows Light Theme ({theme:?}), got {popup_bg:?}"
        );
        assert!(
            contrast(*wesker_col, popup_bg) >= 4.5,
            "Winstreak character text must stay readable on popup bg ({theme:?}): fg={wesker_col:?}, bg={popup_bg:?}"
        );

        let (_, query_r, query_col) = texts
            .iter()
            .find(|(t, _, _)| t == "Вескер")
            .unwrap_or_else(|| panic!("expected search query text in Winstreak popup ({theme:?})"));
        let search_bg = rects
            .iter()
            .filter(|(r, _)| r.contains(query_r.center()) && r.height() <= 40.0)
            .map(|(_, c)| *c)
            .next_back()
            .unwrap_or_else(|| panic!("expected search_input background ({theme:?})"));
        assert!(
            luminance(search_bg) < 0.06 && contrast(*query_col, search_bg) >= 7.0,
            "Winstreak popup search field must keep dark bg & bright text ({theme:?}): fg={query_col:?}, bg={search_bg:?}"
        );
        app.dirty_cfg = false;
    }

    // 2. Verify persisted ThemePreference::System + live Dark -> Light OS transition recovers cleanly.
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::Graphite;
        cfg.ui_lang = UiLang::Ru;
        let mut app = new_test_ui_app(cfg, Tab::StreakCrosshair);
        let mut frame = eframe::Frame::_new_kittest();
        // Start in Dark OS theme, then simulate stale persisted ThemePreference::System + live switch to Light OS.
        let mut dark_in = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 820.0))),
            system_theme: Some(egui::Theme::Dark),
            ..Default::default()
        };
        dark_in.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        let _ = ctx.run(dark_in, |ctx| app.update(ctx, &mut frame));
        ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::System);
        let _ = run_light(&ctx, &mut app, &mut frame, vec![]);
        assert_eq!(ctx.theme(), egui::Theme::Dark, "app must recover from persisted ThemePreference::System on Light OS");
        assert!(ctx.style().visuals.dark_mode && luminance(ctx.style().visuals.window_fill) < 0.08);
        app.dirty_cfg = false;
    }

    // 3. Click open Bloodweb killer ComboBox under Windows Light Theme and verify dark popup fill + readable character text.
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::Graphite;
        cfg.ui_lang = UiLang::Ru;
        cfg.bw_role = "killer".into();
        let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
        let first_killer = app.bw_catalog.killers.first().cloned().unwrap_or_else(|| "trapper".into());
        app.shared.write_or_recover().cfg.bw_character = first_killer.clone();
        let mut frame = eframe::Frame::_new_kittest();
        let _ = run_light(&ctx, &mut app, &mut frame, vec![]);
        let out0 = run_light(&ctx, &mut app, &mut frame, vec![]);
        let (_, texts0) = collect(&out0);
        let killer_lbl = crate::i18n::format_killer_slug(&first_killer, UiLang::Ru);
        let (_, bw_combo_r, _) = texts0
            .iter()
            .find(|(t, _, _)| t == &killer_lbl)
            .unwrap_or_else(|| panic!("locate Bloodweb killer ComboBox (`{killer_lbl}`)"));
        app.bw_killer_search = "Мор".into();
        let out_bw = click(&ctx, &mut app, &mut frame, bw_combo_r.center());
        let (bw_rects, bw_texts) = collect(&out_bw);
        let (_, q_r, q_col) = bw_texts
            .iter()
            .find(|(t, _, _)| t == "Мор")
            .expect("expected search query in Bloodweb killer ComboBox");
        let bw_search_bg = bw_rects
            .iter()
            .filter(|(r, _)| r.contains(q_r.center()) && r.height() <= 40.0)
            .map(|(_, c)| *c)
            .next_back()
            .expect("expected Bloodweb killer search_input bg");
        let bw_popup_bg = bw_rects
            .iter()
            .filter(|(r, _)| r.contains(q_r.center()) && r.width() >= 200.0 && r.height() >= 60.0)
            .map(|(_, c)| *c)
            .next()
            .expect("expected Bloodweb killer ComboBox popup bg");
        assert!(luminance(bw_popup_bg) < 0.08, "Bloodweb killer popup must stay dark, got {bw_popup_bg:?}");
        assert!(luminance(bw_search_bg) < 0.06 && contrast(*q_col, bw_search_bg) >= 7.0);
        app.dirty_cfg = false;
    }

    // 4. Sweep every section of the app under Windows Light Theme to ensure Dark visuals persist.
    let all_tabs = [
        Tab::Bloodweb,
        Tab::Pablo,
        Tab::Map,
        Tab::Ds,
        Tab::TeammatePerks,
        Tab::Swf,
        Tab::Timer1v1,
        Tab::StreakCrosshair,
        Tab::Settings,
    ];
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::Graphite;
    cfg.ui_lang = UiLang::Ru;
    let mut app = new_test_ui_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();
    for tab in all_tabs {
        app.tab = tab;
        let _ = run_light(&ctx, &mut app, &mut frame, vec![]);
        assert_eq!(ctx.theme(), egui::Theme::Dark, "Tab {tab:?} must stay Dark under Windows Light Theme");
        let visuals = &ctx.style().visuals;
        assert!(visuals.dark_mode, "Tab {tab:?} visuals.dark_mode must stay true");
        assert!(
            luminance(visuals.window_fill) < 0.08 && luminance(visuals.extreme_bg_color) < 0.06,
            "Tab {tab:?} must keep dark popup/input visuals (window={:?}, extreme={:?})",
            visuals.window_fill,
            visuals.extreme_bg_color
        );
    }
    app.dirty_cfg = false;
}

#[test]
fn topbar_feature_search_box_respects_disabled_state_and_overlapping_same_layer_clicks() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let palette = theme_palette(UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut app = new_test_ui_app(cfg, Tab::Map);

    let run = |ctx: &egui::Context,
               app: &mut DbdSuiteApp,
               enabled: bool,
               with_overlap: bool,
               events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(480.0, 120.0),
            )),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        let mut box_rect = egui::Rect::NOTHING;
        let mut overlap_clicked = false;
        let out = ctx.run(input, |ctx| {
            sync_frame_font_weights(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    box_rect = app.draw_topbar_feature_search_box(ui, palette, UiLang::Ru, 220.0);
                    if with_overlap {
                        let overlap_rect = egui::Rect::from_min_size(
                            box_rect.min,
                            egui::vec2(44.0, box_rect.height()),
                        );
                        if ui
                            .put(overlap_rect, egui::Button::new("Top"))
                            .clicked()
                        {
                            overlap_clicked = true;
                        }
                    }
                });
            });
        });
        (out, box_rect, overlap_clicked)
    };

    let (_, box_rect, _) = run(&ctx, &mut app, true, false, vec![]);
    let icon_pt = egui::pos2(box_rect.left() + 14.0, box_rect.center().y);

    let has_rect_stroke = |shapes: &[egui::epaint::ClippedShape], col: Color32, pt: egui::Pos2| {
        fn walk(shape: &egui::Shape, col: Color32, pt: egui::Pos2) -> bool {
            match shape {
                egui::Shape::Rect(rs) => rs.stroke.color == col && rs.rect.contains(pt),
                egui::Shape::Vec(v) => v.iter().any(|s| walk(s, col, pt)),
                _ => false,
            }
        }
        shapes.iter().any(|cs| walk(&cs.shape, col, pt))
    };

    // 1. Disabled topbar search box (behind modal) must not hover-highlight, set Text cursor, or open search on click.
    let (out_dis_hov, _, _) = run(
        &ctx,
        &mut app,
        false,
        false,
        vec![egui::Event::PointerMoved(icon_pt)],
    );
    let _ = run(
        &ctx,
        &mut app,
        false,
        false,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let _ = run(
        &ctx,
        &mut app,
        false,
        false,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(
        !app.topbar_tools.search_open,
        "disabled topbar search box must not open on click"
    );
    assert!(
        !has_rect_stroke(&out_dis_hov.shapes, palette.strong_border, icon_pt),
        "disabled topbar search box must not paint strong_border hover stroke"
    );
    assert_ne!(
        out_dis_hov.platform_output.cursor_icon,
        egui::CursorIcon::Text,
        "disabled topbar search box must not show Text cursor on hover"
    );

    // 2. Overlapping same-layer button must own the click and not open/focus topbar search.
    let _ = run(&ctx, &mut app, true, true, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        true,
        true,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let (_, _, overlap_clicked) = run(
        &ctx,
        &mut app,
        true,
        true,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(overlap_clicked, "overlapping button over topbar search must receive click");
    assert!(
        !app.topbar_tools.search_open,
        "clicking overlapping same-layer button must not open topbar feature search"
    );
    assert!(
        !ctx.memory(|m| m.has_focus(egui::Id::new("topbar_feature_search_input"))),
        "clicking overlapping same-layer button must not steal focus into topbar search"
    );

    // 3. Without overlap, clicking the magnifying glass icon of enabled topbar search opens and focuses it.
    let _ = run(&ctx, &mut app, true, false, vec![]);
    let _ = run(
        &ctx,
        &mut app,
        true,
        false,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let _ = run(
        &ctx,
        &mut app,
        true,
        false,
        vec![
            egui::Event::PointerMoved(icon_pt),
            egui::Event::PointerButton {
                pos: icon_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let _ = run(&ctx, &mut app, true, false, vec![]);
    assert!(
        app.topbar_tools.search_open,
        "clicking icon of enabled topbar search box must open feature search"
    );
    assert!(
        ctx.memory(|m| m.has_focus(egui::Id::new("topbar_feature_search_input"))),
        "clicking icon of enabled topbar search box must focus topbar TextEdit"
    );
    app.dirty_cfg = false;
}

#[test]
fn topbar_feature_search_ctrl_k_badge_hover_and_click() {
    let find_text = |out: &egui::FullOutput, want: &str| -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, want: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == want => {
                    Some(t.visual_bounding_rect())
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, want)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|cs| walk(&cs.shape, want))
    };
    let has_rect_stroke = |shapes: &[egui::epaint::ClippedShape], col: Color32, pt: egui::Pos2| {
        fn walk(shape: &egui::Shape, col: Color32, pt: egui::Pos2) -> bool {
            match shape {
                egui::Shape::Rect(rs) => rs.stroke.color == col && rs.rect.contains(pt),
                egui::Shape::Vec(v) => v.iter().any(|s| walk(s, col, pt)),
                _ => false,
            }
        }
        shapes.iter().any(|cs| walk(&cs.shape, col, pt))
    };

    // 1. Clicking and hovering the "Ctrl+K" shortcut hint badge inside the topbar search box
    //    must hover-highlight the box and focus/open search (both solid and Liquid Glass).
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let palette = theme_palette(theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        let mut app = new_test_ui_app(cfg, Tab::Map);

        let run = |ctx: &egui::Context,
                   app: &mut DbdSuiteApp,
                   enabled: bool,
                   events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 120.0),
                )),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| {
                sync_frame_font_weights(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let _ = app.draw_topbar_feature_search_box(ui, palette, UiLang::Ru, 220.0);
                    });
                });
            })
        };

        let out0 = run(&ctx, &mut app, true, vec![]);
        let ctrl_k_rect = find_text(&out0, "Ctrl+K")
            .unwrap_or_else(|| panic!("expected Ctrl+K hint badge ({theme:?})"));
        let ctrl_k_pt = ctrl_k_rect.center();

        let out_hov = run(&ctx, &mut app, true, vec![egui::Event::PointerMoved(ctrl_k_pt)]);
        assert!(
            has_rect_stroke(&out_hov.shapes, palette.strong_border, ctrl_k_pt),
            "hovering Ctrl+K badge must keep topbar search strong_border highlight ({theme:?})"
        );

        let _ = run(
            &ctx,
            &mut app,
            true,
            vec![
                egui::Event::PointerMoved(ctrl_k_pt),
                egui::Event::PointerButton {
                    pos: ctrl_k_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run(
            &ctx,
            &mut app,
            true,
            vec![
                egui::Event::PointerMoved(ctrl_k_pt),
                egui::Event::PointerButton {
                    pos: ctrl_k_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run(&ctx, &mut app, true, vec![]);
        assert!(
            app.topbar_tools.search_open,
            "clicking Ctrl+K badge inside topbar search box must open feature search ({theme:?})"
        );
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new("topbar_feature_search_input"))),
            "clicking Ctrl+K badge inside topbar search box must focus topbar TextEdit ({theme:?})"
        );
        app.dirty_cfg = false;
    }
}

#[test]
fn topbar_feature_search_disabled_ignores_queued_focus_request() {
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let palette = theme_palette(theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        let mut app = new_test_ui_app(cfg, Tab::Map);

        let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, enabled: bool| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 120.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| {
                sync_frame_font_weights(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let _ = app.draw_topbar_feature_search_box(ui, palette, UiLang::Ru, 220.0);
                    });
                });
            })
        };

        let _ = run(&ctx, &mut app, false);
        app.topbar_tools.search_focus_requested = true;
        let out_dis = run(&ctx, &mut app, false);
        let has_accent_stroke = out_dis.shapes.iter().any(|cs| {
            fn walk(shape: &egui::Shape, col: Color32) -> bool {
                match shape {
                    egui::Shape::Rect(rs) => rs.stroke.color == col,
                    egui::Shape::Vec(v) => v.iter().any(|s| walk(s, col)),
                    _ => false,
                }
            }
            walk(&cs.shape, palette.accent)
        });
        assert!(
            !app.topbar_tools.search_focus_requested,
            "stale search_focus_requested must be cleared even while disabled ({theme:?})"
        );
        assert!(
            !ctx.memory(|m| m.has_focus(egui::Id::new("topbar_feature_search_input"))),
            "disabled topbar search box must NOT gain focus on the frame search_focus_requested is consumed ({theme:?})"
        );
        assert!(
            !has_accent_stroke,
            "disabled topbar search box must NOT flash accent focus border ({theme:?})"
        );
        app.dirty_cfg = false;
    }
}

#[test]
fn swf_diagnostics_drawer_and_overlay_mismatch_banner_fit_860x580_all_themes() {
    let themes = [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ];
    let langs = [UiLang::Ru, UiLang::En];
    let size = egui::vec2(860.0, 580.0);

    for theme in themes {
        for lang in langs {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut cfg = Config::default();
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            cfg.tutorial_prompt_seen = true;
            cfg.swf_sync_map = true;
            cfg.swf_sync_hex = true;
            cfg.swf_sync_perks = true;
            cfg.map.enabled = true;
            cfg.pablo_hex_tracker = false;
            cfg.tp_enabled = false;
            let mut app = new_test_ui_app(cfg, Tab::Swf);
            let mut frame = eframe::Frame::_new_kittest();
            {
                let mut s = app.shared.write_or_recover();
                s.swf
                    .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("DIAG01".into()))
                    .unwrap();
                s.swf.note_rx_filtered("hex", "Hex [Ruin] (Friend) skipped: Hex overlay OFF in Pablo");
                s.swf.note_rx_buffered("perks", "Perks 4r (Friend) buffered in Lobby");
                s.swf.last_event_note = "Friend → Coal Tower".into();
            }
            let wait_start = Instant::now();
            while !app.shared.read_or_recover().swf.is_connected()
                && wait_start.elapsed() < Duration::from_secs(3)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(app.shared.read_or_recover().swf.is_connected());

            let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
            };

            let collect_texts = |out: &egui::FullOutput| -> Vec<(String, egui::Rect)> {
                let mut texts = Vec::new();
                fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
                    match shape {
                        egui::Shape::Text(t) => {
                            out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                        }
                        egui::Shape::Vec(v) => {
                            for s in v {
                                walk(s, out);
                            }
                        }
                        _ => {}
                    }
                }
                for cs in &out.shapes {
                    walk(&cs.shape, &mut texts);
                }
                texts
            };

            // 1. Collapsed by default: shows "Диагностика !" / "Diagnostics !" and fits horizontally.
            for _ in 0..3 {
                let _ = run(&ctx, &mut app, &mut frame);
            }
            let out_collapsed = run(&ctx, &mut app, &mut frame);
            let texts_c = collect_texts(&out_collapsed);
            let expected_diag_btn = lang.t("Диагностика !", "Diagnostics !");
            assert!(
                texts_c.iter().any(|(t, _)| t == expected_diag_btn),
                "Expected '{expected_diag_btn}' button when rx_filtered > 0 ({theme:?}, {lang:?})"
            );
            for (t, r) in &texts_c {
                if t.is_empty() || !r.is_finite() {
                    continue;
                }
                assert!(
                    r.right() <= size.x + 2.0,
                    "SWF collapsed text overflowed 860px ({theme:?}, {lang:?}): '{t}' rect={r:?}"
                );
            }

            // 2. Expanded diagnostics drawer: shows Resync / Copy Report + events without horizontal overflow.
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("swf_show_diag"), true));
            for _ in 0..2 {
                let _ = run(&ctx, &mut app, &mut frame);
            }
            let out_expanded = run(&ctx, &mut app, &mut frame);
            let texts_e = collect_texts(&out_expanded);
            let expected_copy = lang.t("Скопировать отчёт", "Copy Report");
            assert!(
                texts_e.iter().any(|(t, _)| t == expected_copy),
                "Expanded SWF diagnostics drawer must render '{expected_copy}' ({theme:?}, {lang:?})"
            );
            assert!(
                texts_e.iter().any(|(t, _)| t.contains("Hex overlay OFF in Pablo")),
                "Expanded SWF diagnostics drawer must show recorded skip reason ({theme:?}, {lang:?})"
            );
            for (t, r) in &texts_e {
                if t.is_empty() || !r.is_finite() {
                    continue;
                }
                assert!(
                    r.right() <= size.x + 2.0,
                    "SWF expanded diag text overflowed 860px ({theme:?}, {lang:?}): '{t}' rect={r:?}"
                );
            }

            app.shared.write_or_recover().swf.leave();
            app.dirty_cfg = false;
        }
    }
}

#[test]
fn swf_r2_diagnostics_error_state_clean_badge_and_localized_labels_fit_860x580() {
    let themes = [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ];
    let langs = [UiLang::Ru, UiLang::En];
    let size = egui::vec2(860.0, 580.0);

    let collect_texts = |out: &egui::FullOutput| -> Vec<(String, egui::Rect)> {
        let mut texts = Vec::new();
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, out);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk(&cs.shape, &mut texts);
        }
        texts
    };

    let run_sized =
        |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, sz: egui::Vec2| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
        };
    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        run_sized(ctx, app, frame, size)
    };

    // 1. Clean warning badge: routine Lobby snapshot skip (note_rx_filtered) with all overlays ON
    //    must show plain "Диагностика" / "Diagnostics" (NO "!" alarm!).
    for lang in langs {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.ui_lang = lang;
        cfg.tutorial_prompt_seen = true;
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.map.enabled = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        let mut app = new_test_ui_app(cfg, Tab::Swf);
        let mut frame = eframe::Frame::_new_kittest();
        {
            let mut s = app.shared.write_or_recover();
            s.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("CLEAN1".into()))
                .unwrap();
            s.swf.note_rx_filtered("hex", "Hex [Ruin] (Friend, snap) skipped in Lobby");
        }
        let t0 = Instant::now();
        while !app.shared.read_or_recover().swf.is_connected() && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..2 {
            let _ = run(&ctx, &mut app, &mut frame);
        }
        let texts = collect_texts(&run(&ctx, &mut app, &mut frame));
        assert!(
            texts.iter().any(|(t, _)| t == lang.t("Диагностика", "Diagnostics")),
            "Routine Lobby snapshot skip must NOT trigger warning '!' ({lang:?})"
        );
        assert!(
            !texts.iter().any(|(t, _)| t == lang.t("Диагностика !", "Diagnostics !")),
            "Routine Lobby snapshot skip must NOT show 'Диагностика !' ({lang:?})"
        );

        // Actionable overlay-OFF drop DOES trigger "Диагностика !" / "Diagnostics !"
        app.shared
            .read_or_recover()
            .swf
            .note_rx_overlay_off("hex", "Hex [Ruin] (Friend) skipped: Hex overlay OFF in Pablo");
        let texts_warn = collect_texts(&run(&ctx, &mut app, &mut frame));
        assert!(
            texts_warn.iter().any(|(t, _)| t == lang.t("Диагностика !", "Diagnostics !")),
            "Actionable rx_overlay_off must trigger 'Диагностика !' ({lang:?})"
        );
        app.shared.write_or_recover().swf.leave();
        app.dirty_cfg = false;
    }

    // 2. Item 14 + Item 16: Diagnostics accessible in Error state (e.g. failed Direct host bind)
    //    AND localized RU/EN labels render cleanly without clipping at 860x580 across all 3 themes!
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = blocker.local_addr().unwrap().port();
    for theme in themes {
        for lang in langs {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut cfg = Config::default();
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            cfg.tutorial_prompt_seen = true;
            let mut app = new_test_ui_app(cfg, Tab::Swf);
            let mut frame = eframe::Frame::_new_kittest();
            let err_res = app.shared.write_or_recover().swf.start_direct_host(
                "127.0.0.1",
                "127.0.0.1",
                busy_port,
                "Host".into(),
                Some("ERR001".into()),
            );
            assert!(err_res.is_err(), "binding busy port must enter SwfConnState::Error");
            assert_eq!(
                app.shared.read_or_recover().swf.snapshot().state,
                crate::swf::SwfConnState::Error
            );

            for _ in 0..2 {
                let _ = run(&ctx, &mut app, &mut frame);
            }
            let texts_collapsed = collect_texts(&run(&ctx, &mut app, &mut frame));
            assert!(
                texts_collapsed
                    .iter()
                    .any(|(t, _)| t == lang.t("Диагностика !", "Diagnostics !")),
                "Error state must expose Diagnostics button ({theme:?}, {lang:?})"
            );

            ctx.data_mut(|d| d.insert_temp(egui::Id::new("swf_show_diag"), true));
            let err_sz = egui::vec2(860.0, 760.0);
            for _ in 0..2 {
                let _ = run_sized(&ctx, &mut app, &mut frame, err_sz);
            }
            let texts_err = collect_texts(&run_sized(&ctx, &mut app, &mut frame, err_sz));
            assert!(
                texts_err
                    .iter()
                    .any(|(t, _)| t == lang.t("Скопировать отчёт", "Copy Report")),
                "Error-state Diagnostics must expose Copy Report ({theme:?}, {lang:?})"
            );
            assert!(
                texts_err.iter().any(|(t, _)| t.contains(lang.t("Фаза", "Phase"))),
                "Diagnostics must show localized Phase label ({theme:?}, {lang:?})"
            );
            assert!(
                texts_err.iter().any(|(t, _)| t.contains(lang.t("Сканирование", "Scan"))),
                "Diagnostics must show localized Scan label ({theme:?}, {lang:?})"
            );
            assert!(
                texts_err.iter().any(|(t, _)| t.contains(lang.t("Потери", "Drop"))),
                "Diagnostics must show localized Drop label ({theme:?}, {lang:?})"
            );
            for (t, r) in &texts_err {
                if t.is_empty() || !r.is_finite() {
                    continue;
                }
                assert!(
                    r.right() <= size.x + 2.0,
                    "SWF Error-state diag text overflowed 860px ({theme:?}, {lang:?}): '{t}' rect={r:?}"
                );
            }
            app.dirty_cfg = false;
        }
    }
    drop(blocker);
}

#[test]
fn winstreak_character_dropdown_separates_killers_and_survivors_by_role() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.streak_character = "The Blight (Мор)".into();
    let mut app = new_test_ui_app(cfg, Tab::StreakCrosshair);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(960.0, 720.0);

    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let click = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, pt: egui::Pos2| {
        let _ = run(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        run(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ])
    };
    let collect_texts = |out: &egui::FullOutput| -> Vec<(String, egui::Rect)> {
        let mut acc = Vec::new();
        fn walk(shape: &egui::Shape, acc: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => acc.push((t.galley.job.text.clone(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => for s in v { walk(s, acc); },
                _ => {}
            }
        }
        for cs in &out.shapes { walk(&cs.shape, &mut acc); }
        acc
    };

    // 1. Role = Killer: open ComboBox -> Killers visible, searching a Survivor ("Нэнси") must yield NO match!
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let out0 = run(&ctx, &mut app, &mut frame, vec![]);
    let combo_r = collect_texts(&out0)
        .into_iter()
        .find(|(t, _)| t == "The Blight (Мор)")
        .expect("Killer ComboBox")
        .1;
    let _ = click(&ctx, &mut app, &mut frame, combo_r.center());
    app.streak_char_search = "Нэнси".into();
    let out_k_surv_search = run(&ctx, &mut app, &mut frame, vec![]);
    let k_texts = collect_texts(&out_k_surv_search);
    assert!(
        !k_texts.iter().any(|(t, _)| t.contains("Nancy")),
        "Killer role dropdown must NOT contain survivors when searching 'Нэнси'"
    );
    app.streak_char_search = "Вескер".into();
    let out_k_killer_search = run(&ctx, &mut app, &mut frame, vec![]);
    assert!(
        collect_texts(&out_k_killer_search).iter().any(|(t, _)| t.contains("The Mastermind")),
        "Killer role dropdown must contain killers"
    );

    // Close popup & switch role to Survivor via UI button "Выживший"
    let _ = run(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    let out_closed = run(&ctx, &mut app, &mut frame, vec![]);
    let surv_btn = collect_texts(&out_closed)
        .into_iter()
        .find(|(t, _)| t == "Выживший")
        .expect("Survivor role toggle")
        .1;
    let _ = click(&ctx, &mut app, &mut frame, surv_btn.center());
    assert_eq!(app.shared.read_or_recover().cfg.streak_role(), crate::config::StreakRole::Survivor);

    // 2. Role = Survivor: open ComboBox -> Survivors visible, searching a Killer ("Вескер") must yield NO match!
    let out_surv = run(&ctx, &mut app, &mut frame, vec![]);
    let surv_combo_r = collect_texts(&out_surv)
        .into_iter()
        .find(|(t, _)| t.contains("Dwight Fairfield"))
        .expect("Survivor ComboBox")
        .1;
    let _ = click(&ctx, &mut app, &mut frame, surv_combo_r.center());
    app.streak_char_search = "Вескер".into();
    let out_s_killer_search = run(&ctx, &mut app, &mut frame, vec![]);
    let s_texts = collect_texts(&out_s_killer_search);
    assert!(
        !s_texts.iter().any(|(t, _)| t.contains("Mastermind")),
        "Survivor role dropdown must NOT contain killers when searching 'Вескер'"
    );
    app.streak_char_search = "Нэнси".into();
    let out_s_surv_search = run(&ctx, &mut app, &mut frame, vec![]);
    assert!(
        collect_texts(&out_s_surv_search).iter().any(|(t, _)| t.contains("Nancy Wheeler")),
        "Survivor role dropdown must contain survivors"
    );
    app.dirty_cfg = false;
}

#[test]
fn teammate_perks_settings_preview_shows_three_slots_without_game_running() {
    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ] {
        for lang in [UiLang::Ru, UiLang::En] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut cfg = Config::default();
            cfg.tutorial_prompt_seen = true;
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            let mut app = new_test_ui_app(cfg, Tab::TeammatePerks);
            app.shared.write_or_recover().dbd_running = false;
            let mut frame = eframe::Frame::_new_kittest();
            let size = egui::vec2(860.0, 680.0);

            let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
            };

            let _ = run(&ctx, &mut app, &mut frame);
            let out = run(&ctx, &mut app, &mut frame);
            let mut texts = Vec::new();
            fn walk(shape: &egui::Shape, acc: &mut Vec<(String, egui::Rect)>) {
                match shape {
                    egui::Shape::Text(t) => {
                        acc.push((t.galley.job.text.clone(), t.visual_bounding_rect()))
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            walk(s, acc);
                        }
                    }
                    _ => {}
                }
            }
            for cs in &out.shapes {
                walk(&cs.shape, &mut texts);
            }
            let preview_hdr = lang.t("Живой вид в игре", "Live HUD Preview");
            assert!(
                texts.iter().any(|(t, _)| t == preview_hdr),
                "Teammate Perks settings must render live preview in {theme:?}/{lang:?} even without game running"
            );
            assert!(
                !app.shared.read_or_recover().tp.any_assigned(),
                "settings preview must not mutate live TeammatePerksState"
            );
            app.dirty_cfg = false;
        }
    }

    // Verify rendered preview pixmap covers all 3 teammate rows and visibly reflects
    // 2x2 diamond icon size and left/right placement without disturbing recorded live overlay placements.
    let empty_tp = TeammatePerksState::new();
    let mut d2x2_med = Config::default();
    d2x2_med.tp_size_mode = 0;
    d2x2_med.tp_position_mode = 1;
    let pm_med = pages::build_teammate_perks_preview_pixmap(
        &d2x2_med,
        &empty_tp,
        UiLang::Ru,
    );
    assert_eq!(
        (pm_med.width(), pm_med.height()),
        (436, 292),
        "2x2 preview canvas must be tightly framed without dead 4-in-a-row padding"
    );

    let opaque_in_box = |pm: &tiny_skia::Pixmap, x0: u32, x1: u32, y0: u32, y1: u32| -> usize {
        let w = pm.width();
        let data = pm.data();
        let mut count = 0usize;
        for y in y0.min(pm.height())..y1.min(pm.height()) {
            for x in x0.min(w)..x1.min(w) {
                if data[((y * w + x) * 4 + 3) as usize] > 180 {
                    count += 1;
                }
            }
        }
        count
    };
    // All 3 teammate rows on the right (`x >= 330`) must contain crisp 2x2 diamond perk pixels!
    for (slot_i, (y0, y1)) in [(20, 96), (108, 184), (196, 272)].into_iter().enumerate() {
        assert!(
            opaque_in_box(&pm_med, 330, 450, y0, y1) > 400,
            "row {slot_i} must render visible 2x2 perk icons in settings preview"
        );
    }

    let mut d2x2_xl = d2x2_med.clone();
    d2x2_xl.tp_size_mode = 2;
    let pm_xl = pages::build_teammate_perks_preview_pixmap(
        &d2x2_xl,
        &empty_tp,
        UiLang::Ru,
    );
    assert_ne!(
        pm_med.data(),
        pm_xl.data(),
        "changing icon size must visibly update the 2x2 preview"
    );
    assert!(
        opaque_in_box(&pm_xl, 330, 450, 10, 280) > opaque_in_box(&pm_med, 330, 450, 10, 280),
        "Extra Large 2x2 diamond must cover more pixels than Medium 2x2"
    );

    let mut d2x2_left = d2x2_med.clone();
    d2x2_left.tp_position_mode = 0;
    let pm_left = pages::build_teammate_perks_preview_pixmap(
        &d2x2_left,
        &empty_tp,
        UiLang::Ru,
    );
    let mut d2x2_right = d2x2_left.clone();
    d2x2_right.tp_position_mode = 1;
    let pm_right = pages::build_teammate_perks_preview_pixmap(
        &d2x2_right,
        &empty_tp,
        UiLang::Ru,
    );
    assert!(
        opaque_in_box(&pm_left, 0, 92, 10, 280) > 1000 && opaque_in_box(&pm_left, 325, 436, 10, 280) == 0,
        "2x2 Left placement must draw perks to the left of portraits"
    );
    assert!(
        opaque_in_box(&pm_right, 0, 92, 10, 280) == 0 && opaque_in_box(&pm_right, 325, 436, 10, 280) > 1000,
        "2x2 Right placement must draw perks to the right of nicknames"
    );
    // XL 2x2 perks on the right must stay clear of the right canvas boundary (no clipping in any theme).
    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ] {
        let mut cfg_xl_r = d2x2_xl.clone();
        cfg_xl_r.ui_theme = theme;
        cfg_xl_r.tp_position_mode = 1;
        let pm_t = pages::build_teammate_perks_preview_pixmap(&cfg_xl_r, &empty_tp, UiLang::En);
        assert_eq!(
            opaque_in_box(&pm_t, 432, 436, 0, 292),
            0,
            "XL 2x2 right perks must not clip against right preview boundary ({theme:?})"
        );
    }
}

#[test]
fn reset_positions_warn_cancel_and_undo_work_in_hud_editor_pablo_and_swf() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::Graphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.hex_x = 1350;
    cfg.hex_y = 240;
    cfg.swf_party.x = 1240;
    cfg.swf_party.y = 410;
    cfg.streak.x = 910;
    cfg.streak.y = 74;
    cfg.streak_anchor_right = false;
    cfg.streak_right_margin = 38;
    let initial_snap = cfg.snapshot_overlay_positions();
    let mut app = new_test_ui_app(cfg, Tab::Pablo);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1040.0, 1200.0);

    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let click = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, pt: egui::Pos2| {
        let _ = run(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        run(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ])
    };
    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, needle: &str, out: &mut Option<egui::Rect>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => {
                    *out = Some(t.visual_bounding_rect());
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, needle, out);
                    }
                }
                _ => {}
            }
        }
        // Keep the topmost (last-painted) match so foreground modals win over occluded background pages.
        let mut found = None;
        for cs in &out.shapes {
            walk(&cs.shape, needle, &mut found);
        }
        found
    };

    // 1. Pablo Hex panel reset: warns -> Cancel preserves -> Confirm resets only Hex -> 1-click Undo restores all!
    let _ = run(&ctx, &mut app, &mut frame, vec![]);
    let out_pablo = run(&ctx, &mut app, &mut frame, vec![]);
    let pablo_reset = find_text(&out_pablo, "Сбросить").expect("Pablo Hex reset button");
    let _ = click(&ctx, &mut app, &mut frame, pablo_reset.center());
    assert_eq!(app.shared.read_or_recover().cfg.hex_x, 1350, "Pablo reset must warn before mutating");
    let out_pablo_warn = run(&ctx, &mut app, &mut frame, vec![]);
    let pablo_confirm = find_text(&out_pablo_warn, "Подтвердить").expect("Pablo confirm button");
    let _ = click(&ctx, &mut app, &mut frame, pablo_confirm.center());
    assert_eq!(app.shared.read_or_recover().cfg.hex_x, -1);
    let out_pablo_done = run(&ctx, &mut app, &mut frame, vec![]);
    let pablo_undo = find_text(&out_pablo_done, "↩ Вернуть раскладку").expect("Pablo 1-click undo");
    let _ = click(&ctx, &mut app, &mut frame, pablo_undo.center());
    assert_eq!(app.shared.read_or_recover().cfg.snapshot_overlay_positions(), initial_snap);

    // 2. HUD Editor banner reset: warns -> Confirm -> 1-click Undo restores full layout!
    app.shared.write_or_recover().layout_studio_mode = true;
    let out_studio = run(&ctx, &mut app, &mut frame, vec![]);
    let studio_reset = find_text(&out_studio, "По умолчанию").expect("HUD Editor banner reset");
    let _ = click(&ctx, &mut app, &mut frame, studio_reset.center());
    assert_eq!(app.shared.read_or_recover().cfg.snapshot_overlay_positions(), initial_snap);
    let out_studio_warn = run(&ctx, &mut app, &mut frame, vec![]);
    let studio_confirm = find_text(&out_studio_warn, "Подтвердить").expect("HUD Editor confirm");
    let _ = click(&ctx, &mut app, &mut frame, studio_confirm.center());
    assert!(!app.shared.read_or_recover().cfg.any_overlay_position_custom());
    let out_studio_done = run(&ctx, &mut app, &mut frame, vec![]);
    let studio_undo = find_text(&out_studio_done, "↩ Вернуть раскладку").expect("HUD Editor 1-click undo");
    let _ = click(&ctx, &mut app, &mut frame, studio_undo.center());
    assert_eq!(app.shared.read_or_recover().cfg.snapshot_overlay_positions(), initial_snap);
    app.shared.write_or_recover().layout_studio_mode = false;

    // 4. SWF page Mini-Overlay Position reset: warns -> Cancel preserves -> Confirm -> 1-click Undo restores all!
    app.tab = Tab::Swf;
    let tall = egui::vec2(1040.0, 1400.0);
    let run_tall = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, tall)),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let click_tall = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, pt: egui::Pos2| {
        let _ = run_tall(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        run_tall(ctx, app, frame, vec![
            egui::Event::PointerMoved(pt),
            egui::Event::PointerButton { pos: pt, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ])
    };
    let _ = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let out_swf = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let swf_reset = find_text(&out_swf, "Сбросить позицию").expect("SWF mini-overlay reset");
    let _ = click_tall(&ctx, &mut app, &mut frame, swf_reset.center());
    assert_eq!(app.shared.read_or_recover().cfg.swf_party.x, 1240, "SWF reset must warn first");
    let out_swf_warn = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let swf_cancel = find_text(&out_swf_warn, "Отмена").expect("SWF cancel button");
    let _ = click_tall(&ctx, &mut app, &mut frame, swf_cancel.center());
    assert_eq!(app.shared.read_or_recover().cfg.swf_party.x, 1240, "SWF cancel must preserve position");
    let out_swf2 = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let swf_reset2 = find_text(&out_swf2, "Сбросить позицию").expect("SWF mini-overlay reset 2");
    let _ = click_tall(&ctx, &mut app, &mut frame, swf_reset2.center());
    let out_swf_warn2 = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let swf_confirm = find_text(&out_swf_warn2, "Подтвердить").expect("SWF confirm button");
    let _ = click_tall(&ctx, &mut app, &mut frame, swf_confirm.center());
    assert_eq!(app.shared.read_or_recover().cfg.swf_party.x, -1);
    let out_swf_done = run_tall(&ctx, &mut app, &mut frame, vec![]);
    let swf_undo = find_text(&out_swf_done, "↩ Вернуть раскладку").expect("SWF 1-click undo");
    let _ = click_tall(&ctx, &mut app, &mut frame, swf_undo.center());
    assert_eq!(app.shared.read_or_recover().cfg.snapshot_overlay_positions(), initial_snap);
    app.dirty_cfg = false;
}

#[test]
fn reset_positions_adversarial_layout_bounds_sequential_undo_and_profile_isolation() {
    let run_at = |ctx: &egui::Context,
                  app: &mut DbdSuiteApp,
                  frame: &mut eframe::Frame,
                  size: egui::Vec2,
                  events: Vec<egui::Event>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let click_at = |ctx: &egui::Context,
                    app: &mut DbdSuiteApp,
                    frame: &mut eframe::Frame,
                    size: egui::Vec2,
                    pt: egui::Pos2| {
        let _ = run_at(
            ctx,
            app,
            frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run_at(
            ctx,
            app,
            frame,
            size,
            vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
    };
    let collect_texts = |out: &egui::FullOutput| -> Vec<(String, egui::Rect)> {
        let mut acc = Vec::new();
        fn walk(shape: &egui::Shape, acc: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => acc.push((t.galley.job.text.clone(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, acc);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk(&cs.shape, &mut acc);
        }
        acc
    };
    let find_text = |out: &egui::FullOutput, needle: &str| -> Option<egui::Rect> {
        collect_texts(out)
            .into_iter()
            .find(|(t, _)| t == needle)
            .map(|(_, r)| r)
    };

    // 1. HUD Editor & Move HUD banners at 860x580 in RU & EN:
    //    no overlap between text and right buttons, and Undo stays visible even after a single-slot reset!
    for lang in [UiLang::Ru, UiLang::En] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::QuietGraphite;
        cfg.ui_lang = lang;
        cfg.map.x = 340;
        cfg.map.y = 140;
        cfg.map_corner_preset = 0;
        cfg.ds.x = 720;
        cfg.ds.y = 290;
        cfg.ds_position_mode = 2;
        let mut app = new_test_ui_app(cfg, Tab::Map);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(860.0, 580.0);

        // Single-slot Map reset via API so DS is still custom while Undo is available.
        app.request_position_reset(PendingPositionReset::Single(OverlayPosSlot::Map), lang);
        assert!(app.confirm_position_reset(&ctx, lang));

        for studio in [true, false] {
            {
                let mut s = app.shared.write_or_recover();
                s.layout_studio_mode = studio;
                s.cfg.edit_mode = !studio;
            }
            let out_b = run_at(&ctx, &mut app, &mut frame, size, vec![]);
            let undo_lbl = lang.t("↩ Вернуть", "↩ Undo");
            let undo_r = find_text(&out_b, undo_lbl).unwrap_or_else(|| {
                panic!("banner (studio={studio}, {lang:?}) must show 1-click Undo at 860px even when another slot is custom")
            });
            let done_r = find_text(&out_b, lang.t("Готово", "Done")).expect("banner Done");
            let banner_texts: Vec<_> = collect_texts(&out_b)
                .into_iter()
                .filter(|(_, r)| r.top() >= 44.0 && r.bottom() <= 84.0)
                .collect();
            let left_label = banner_texts
                .iter()
                .find(|(_, r)| r.left() < 120.0)
                .expect("banner left status text");
            assert!(
                left_label.1.right() < undo_r.left() - 4.0 && undo_r.right() < done_r.left(),
                "banner text & buttons must not overlap at 860px (studio={studio}, {lang:?}): left={:?}, undo={undo_r:?}, done={done_r:?}",
                left_label
            );
            assert!(done_r.right() <= size.x - 4.0, "banner Done clipped: {done_r:?}");
        }
        app.dirty_cfg = false;
    }

    // 3. Sequential resets (multi-step undo stack) + cross-profile undo isolation!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::LiquidGlass);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::LiquidGlass;
        cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
        cfg.map.x = 340;
        cfg.map.y = 140;
        cfg.map_corner_preset = 0;
        cfg.ds.x = 720;
        cfg.ds.y = 290;
        cfg.ds_position_mode = 2;
        cfg.hex_x = 1350;
        cfg.hex_y = 240;
        cfg.swf_party.x = 1240;
        cfg.swf_party.y = 410;
        cfg.sync_active_profile_snapshot();
        let full_snap = cfg.snapshot_overlay_positions();
        let mut app = new_test_ui_app(cfg, Tab::Pablo);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1040.0, 1300.0);

        // Reset Map first, then Reset All -> 2 steps on undo stack!
        app.request_position_reset(PendingPositionReset::Single(OverlayPosSlot::Map), UiLang::Ru);
        assert!(app.confirm_position_reset(&ctx, UiLang::Ru));
        let after_map_reset = app.shared.read_or_recover().cfg.snapshot_overlay_positions();
        app.request_position_reset(PendingPositionReset::All, UiLang::Ru);
        assert!(app.confirm_position_reset(&ctx, UiLang::Ru));
        assert_eq!(app.shared.read_or_recover().cfg.custom_overlay_position_count(), 0);

        // After Reset All, Pablo page must STILL show 1-click Undo for Hex (which was custom before Reset All)!
        let _ = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let out_pablo = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        assert!(
            find_text(&out_pablo, "↩ Вернуть раскладку").is_some(),
            "Pablo page must offer 1-click Undo after Reset All cleared Hex"
        );
        app.tab = Tab::Swf;
        let _ = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let out_swf = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        assert!(
            find_text(&out_swf, "↩ Вернуть раскладку").is_some(),
            "SWF page must offer 1-click Undo after Reset All cleared SWF party"
        );

        // Switching to PublicKiller MUST NOT expose PublicSurvivor's undo or overwrite Killer's positions!
        app.apply_profile_action(&ctx, ModeProfileId::PublicKiller);
        let killer_before = app.shared.read_or_recover().cfg.snapshot_overlay_positions();
        assert!(
            !app.has_undo_positions_for_active_profile(),
            "Undo from PublicSurvivor must NOT be active on PublicKiller"
        );
        assert!(!app.restore_previous_overlay_positions(&ctx, UiLang::Ru));
        assert_eq!(app.shared.read_or_recover().cfg.snapshot_overlay_positions(), killer_before);

        // Switching back to PublicSurvivor restores access to BOTH undo steps!
        app.apply_profile_action(&ctx, ModeProfileId::PublicSurvivor);
        assert!(app.has_undo_positions_for_active_profile());
        assert!(app.restore_previous_overlay_positions(&ctx, UiLang::Ru));
        assert_eq!(
            app.shared.read_or_recover().cfg.snapshot_overlay_positions(),
            after_map_reset,
            "1st undo restores layout right before Reset All"
        );
        assert!(app.has_undo_positions_for_active_profile());
        assert!(app.restore_previous_overlay_positions(&ctx, UiLang::Ru));
        assert_eq!(
            app.shared.read_or_recover().cfg.snapshot_overlay_positions(),
            full_snap,
            "2nd undo restores original layout before Map reset"
        );
        assert!(!app.has_undo_positions_for_active_profile());
        app.dirty_cfg = false;
    }

    // 3b. English Reset Popover at 860x580 across Google UI, LiquidGlass & QuietGraphite: warning, Confirm/Cancel, and Undo fit cleanly!
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        cfg.ui_lang = UiLang::En;
        cfg.map.x = 340;
        cfg.map.y = 140;
        cfg.map_corner_preset = 0;
        cfg.ds.x = 720;
        cfg.ds.y = 290;
        cfg.ds_position_mode = 2;
        let mut app = new_test_ui_app(cfg, Tab::Map);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(860.0, 580.0);
        app.topbar_tools.open_reset_positions();
        let _ = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let out_en = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let reset_all_r = find_text(&out_en, "Reset All Positions").expect("EN Reset All");
        let _ = click_at(&ctx, &mut app, &mut frame, size, reset_all_r.center());
        let out_en_warn = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let confirm_r = find_text(&out_en_warn, "Confirm").expect("EN Confirm");
        let cancel_r = find_text(&out_en_warn, "Cancel").expect("EN Cancel");
        assert!(
            confirm_r.bottom() <= size.y - 8.0
                && cancel_r.bottom() <= size.y - 8.0
                && !confirm_r.intersects(cancel_r),
            "EN Reset Popover warning must fit inside 860x580 ({theme:?}): confirm={confirm_r:?}, cancel={cancel_r:?}"
        );
        let _ = click_at(&ctx, &mut app, &mut frame, size, confirm_r.center());
        let out_en_done = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let undo_r = find_text(&out_en_done, "↩ Restore Previous Layout").expect("EN Restore Previous Layout");
        assert!(
            undo_r.bottom() <= size.y - 8.0 && undo_r.right() <= size.x - 8.0,
            "EN Restore Previous Layout must fit inside 860x580 ({theme:?}): {undo_r:?}"
        );
        app.dirty_cfg = false;
    }

    // 4. Winstreak UI: clicking Survivor after AllKillers mode preserves Survivor's streak counters!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::QuietGraphite;
        cfg.ui_lang = UiLang::Ru;
        cfg.select_streak_character("Surv: Dwight Fairfield (Дуайт)");
        cfg.streak_current = 12;
        cfg.streak_best = 15;
        cfg.switch_streak_role(crate::config::StreakRole::Killer);
        cfg.set_streak_mode(crate::config::StreakMode::AllKillers);
        cfg.streak_win();
        let mut app = new_test_ui_app(cfg, Tab::StreakCrosshair);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(960.0, 720.0);
        let _ = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let out0 = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let surv_btn = find_text(&out0, "Выживший").expect("Survivor role toggle");
        let _ = click_at(&ctx, &mut app, &mut frame, size, surv_btn.center());
        let _ = run_at(&ctx, &mut app, &mut frame, size, vec![]);
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.streak_role(), crate::config::StreakRole::Survivor);
        assert_eq!(s.cfg.streak_mode, crate::config::StreakMode::Standard);
        assert_eq!(s.cfg.streak_current, 12, "Survivor streak_current must NOT be clobbered by AllKillers");
        assert_eq!(s.cfg.streak_best, 15, "Survivor streak_best must NOT be clobbered by AllKillers");
        drop(s);
        app.dirty_cfg = false;
    }
}

#[test]
fn removed_controls_absent_across_all_three_themes_and_both_languages() {
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let run_tall = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        let sz = egui::vec2(1020.0, 1650.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(1.0),
            ..Default::default()
        };
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let collect_all_text = |out: &egui::FullOutput| -> Vec<String> {
        let mut texts = Vec::new();
        fn walk(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<String>) {
            for cs in shapes {
                match &cs.shape {
                    egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            if let egui::Shape::Text(t) = s {
                                out.push(t.galley.job.text.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        walk(&out.shapes, &mut texts);
        texts
    };

    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ] {
        for lang in [UiLang::Ru, UiLang::En] {
            configure_theme(&ctx, theme);
            let mut cfg = Config::default();
            cfg.tutorial_prompt_seen = true;
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            let mut app = new_test_ui_app(cfg, Tab::Map);

            // 1. Map tab: no "Подпись названия на оверлее" / "Show Map Title Bar"
            app.tab = Tab::Map;
            let _ = run_tall(&ctx, &mut app, &mut frame);
            let map_txt = collect_all_text(&run_tall(&ctx, &mut app, &mut frame));
            assert!(
                !map_txt.iter().any(|t| t.contains("Подпись названия") || t.contains("Show Map Title")),
                "Map title toggle must be removed ({theme:?}/{lang:?})"
            );

            // 2. Teammate Perks tab: no "В ряд (4 перка)" / "Row (4 Perks)" or Layout row
            app.tab = Tab::TeammatePerks;
            let _ = run_tall(&ctx, &mut app, &mut frame);
            let tp_txt = collect_all_text(&run_tall(&ctx, &mut app, &mut frame));
            assert!(
                !tp_txt.iter().any(|t| t.contains("В ряд (4 перка)") || t.contains("Row (4 Perks)") || t == "Раскладка" || t == "Layout"),
                "Teammate Perks Row layout must be removed ({theme:?}/{lang:?})"
            );

            // 3. SWF tab: no "Показывать только во время погони" / "Show only during active chase"
            app.tab = Tab::Swf;
            let _ = run_tall(&ctx, &mut app, &mut frame);
            let swf_txt = collect_all_text(&run_tall(&ctx, &mut app, &mut frame));
            assert!(
                !swf_txt.iter().any(|t| t.contains("только во время погони") || t.contains("during active chase")),
                "SWF only-during-chase toggle must be removed ({theme:?}/{lang:?})"
            );

            // 4. StreakCrosshair tab: no "Flat Dark" or "Neon Border"; Classic & Solo Q remain in Google UI / Liquid Glass
            app.tab = Tab::StreakCrosshair;
            let _ = run_tall(&ctx, &mut app, &mut frame);
            let st_txt = collect_all_text(&run_tall(&ctx, &mut app, &mut frame));
            assert!(
                !st_txt.iter().any(|t| t == "Flat Dark" || t == "Neon Border"),
                "Flat Dark and Neon Border card styles must be removed ({theme:?}/{lang:?})"
            );
            if matches!(theme, UiTheme::Graphite | UiTheme::LiquidGlass) {
                assert!(
                    st_txt.iter().any(|t| t == "Classic") && st_txt.iter().any(|t| t == "Solo Q"),
                    "Classic and Solo Q card styles must remain in {theme:?}/{lang:?}"
                );
            }

            // 5. At minimum width (860w), verify all 4 edited tabs render without horizontal text overflow!
            let run_min_w = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
                let sz = egui::vec2(860.0, 1650.0);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
                    time: Some(2.0),
                    ..Default::default()
                };
                ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
            };
            for tab in [Tab::Map, Tab::TeammatePerks, Tab::Swf, Tab::StreakCrosshair] {
                app.tab = tab;
                let _ = run_min_w(&ctx, &mut app, &mut frame);
                let out_860 = run_min_w(&ctx, &mut app, &mut frame);
                let mut overflow: Vec<String> = Vec::new();
                fn check_bounds(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<String>) {
                    for cs in shapes {
                        match &cs.shape {
                            egui::Shape::Text(t) if !t.galley.job.text.trim().is_empty() => {
                                let r = t.visual_bounding_rect();
                                if r.right() > 860.0 - 8.0 {
                                    out.push(format!("{:?} right={:.1}", t.galley.job.text, r.right()));
                                }
                            }
                            egui::Shape::Vec(v) => {
                                for s in v {
                                    if let egui::Shape::Text(t) = s {
                                        if !t.galley.job.text.trim().is_empty() {
                                            let r = t.visual_bounding_rect();
                                            if r.right() > 860.0 - 8.0 {
                                                out.push(format!("{:?} right={:.1}", t.galley.job.text, r.right()));
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                check_bounds(&out_860.shapes, &mut overflow);
                assert!(
                    overflow.is_empty(),
                    "Text overflow at 860w on {tab:?} ({theme:?}/{lang:?}): {overflow:?}"
                );
            }
            app.dirty_cfg = false;
        }
    }
}

#[test]
fn swf_party_overlay_cache_tracks_live_connect_idle_chase_and_reconnect_transitions() {
    use crate::ui::overlays::build_swf_party_overlay;
    let mut cfg = Config::default();
    cfg.swf_party.enabled = true;
    cfg.chase_timer.enabled = true;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    let mut caches = OverlayRenderCaches::default();
    let game = Some(WindowRect {
        hwnd: 0,
        pid: 0,
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    });

    // 1. Disconnected -> hidden.
    let (upd0, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(!upd0.visible && upd0.pixmap.is_none());

    // 2. Solo host connects (idle) -> immediately visible!
    let _ = shared
        .swf
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "HostPlayer".into(), Some("LIVE42".into()))
        .unwrap();
    let t_conn = Instant::now();
    while t_conn.elapsed() < Duration::from_secs(2) && !shared.swf.is_connected() {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(shared.swf.is_connected());
    let (upd_solo, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(upd_solo.visible, "solo connected host must show SWF party overlay");
    let pm_solo = upd_solo.pixmap.as_ref().expect("solo pixmap").clone();

    // 3. Repeated idle build reuses cached Arc<Pixmap> (zero idle re-rasterization!).
    let (upd_solo_cached, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(
        std::sync::Arc::ptr_eq(&pm_solo, upd_solo_cached.pixmap.as_ref().unwrap()),
        "idle SWF party overlay must hit render cache"
    );

    // 4. Remote peer joins (idle) -> invalidates cache and renders both members.
    let port = shared.swf.snapshot().host_port;
    let mut peer = crate::swf::SwfManager::new();
    peer.join_direct("127.0.0.1".into(), port, "LIVE42".into(), "GuestMate".into());
    let t_join = Instant::now();
    while t_join.elapsed() < Duration::from_secs(3) && shared.swf.snapshot().members.len() < 2 {
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(shared.swf.snapshot().members.len(), 2);
    let (upd_two, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(upd_two.visible);
    let pm_two = upd_two.pixmap.as_ref().unwrap().clone();
    assert!(!std::sync::Arc::ptr_eq(&pm_solo, &pm_two));
    assert!(pm_two.height() > pm_solo.height(), "2-member party must be taller than 1-member");

    // 5. Remote peer starts chase -> any_in_chase() flips true & cache invalidates.
    assert!(peer.publish_chase(true, 12_000, None));
    let t_ch = Instant::now();
    while t_ch.elapsed() < Duration::from_secs(3) && !shared.swf.any_in_chase() {
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(shared.swf.any_in_chase());
    let (upd_chase, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(upd_chase.visible);
    let pm_chase = upd_chase.pixmap.as_ref().unwrap().clone();
    assert!(!std::sync::Arc::ptr_eq(&pm_two, &pm_chase));

    // 6. Remote peer ends chase -> any_in_chase() flips false, cache invalidates, overlay STAYS visible!
    assert!(peer.publish_chase(false, 0, Some(18.0)));
    let t_end = Instant::now();
    while t_end.elapsed() < Duration::from_secs(3) && shared.swf.any_in_chase() {
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(!shared.swf.any_in_chase());
    let (upd_after, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(upd_after.visible, "SWF party overlay must stay visible after chase ends");
    let pm_after = upd_after.pixmap.as_ref().unwrap().clone();
    assert!(!std::sync::Arc::ptr_eq(&pm_chase, &pm_after));

    // 7. Disconnect -> hides; Reconnect -> shows again!
    peer.leave();
    shared.swf.leave();
    let (upd_disc, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(!upd_disc.visible && upd_disc.pixmap.is_none());

    let _ = shared
        .swf
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "HostPlayer".into(), Some("LIVE43".into()))
        .unwrap();
    let t_re = Instant::now();
    while t_re.elapsed() < Duration::from_secs(2) && !shared.swf.is_connected() {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(shared.swf.is_connected());
    let (upd_re, _) = build_swf_party_overlay(&shared, &mut caches, true, game);
    assert!(upd_re.visible && upd_re.pixmap.is_some());
    shared.swf.leave();
}

#[test]
fn streaks_world_records_all_killers_copycat_and_cycle() {
    use crate::config::{
        builtin_world_record, is_individual_killer, ALL_KILLERS_ROSTER_LEN, COPYCAT_WORLD_RECORD,
        KILLER_WORLD_RECORDS, SURVIVOR_ESCAPE_WORLD_RECORD,
    };
    use crate::small_overlays::POPULAR_CHARACTERS;

    // 1. All 45 individual Killers in POPULAR_CHARACTERS exist in KILLER_WORLD_RECORDS.
    let roster_killers: Vec<&str> = POPULAR_CHARACTERS
        .iter()
        .copied()
        .filter(|name| is_individual_killer(name))
        .collect();
    assert_eq!(roster_killers.len(), ALL_KILLERS_ROSTER_LEN);
    assert_eq!(KILLER_WORLD_RECORDS.len(), ALL_KILLERS_ROSTER_LEN);
    let positive_wrs = roster_killers
        .iter()
        .filter(|&&k| builtin_world_record(k, StreakMode::Standard) > 0)
        .count();
    assert!(positive_wrs >= 42);
    assert!(SURVIVOR_ESCAPE_WORLD_RECORD > 0);
    assert!(COPYCAT_WORLD_RECORD > 0);
    assert_eq!(
        builtin_world_record("Surv: Meg Thomas (Мэг)", StreakMode::Standard),
        SURVIVOR_ESCAPE_WORLD_RECORD
    );
    assert_eq!(
        builtin_world_record("The Nurse (Медсестра)", StreakMode::Copycat),
        COPYCAT_WORLD_RECORD
    );

    // 2. RosterOrder wraps cleanly from last killer to first; HighestFirst visits distinct killers
    //    in descending streak/WR order without 2-killer ping-pong and preserves per-killer records.
    let mut cfg = Config::default();
    let last_killer = *roster_killers.last().unwrap();
    cfg.select_streak_character(last_killer);
    cfg.streak_cycle_mode = StreakCycleMode::RosterOrder;
    assert!(cfg.streak_win_and_cycle());
    assert_eq!(cfg.streak_character, roster_killers[0]);

    let mut cyc = Config {
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        ..Config::default()
    };
    cyc.select_streak_character("The Blight (Мор)");
    let mut visited = std::collections::HashSet::new();
    visited.insert(cyc.streak_character.clone());
    for _ in 0..5 {
        assert!(cyc.streak_win_and_cycle());
        visited.insert(cyc.streak_character.clone());
    }
    assert!(visited.len() >= 5, "HighestFirst must visit distinct killers: {visited:?}");
    assert_eq!(
        cyc.streak_by_character.get("The Blight (Мор)").map(|r| r.current),
        Some(1),
        "cycled killer must retain its own saved streak count"
    );

    // 3. All-Killers mode (X/45, %, runs) + Copycat + Reset All Killers.
    cfg.set_streak_mode(StreakMode::AllKillers);
    assert_eq!(cfg.streak_mode, StreakMode::AllKillers);
    assert_eq!(cfg.streak_world_record, ALL_KILLERS_ROSTER_LEN as i32);
    for _ in 0..12 {
        cfg.streak_win_and_cycle();
    }
    assert_eq!(cfg.all_killers_completed.len(), 12);
    assert_eq!(cfg.all_killers_best, 12);
    assert_eq!(cfg.all_killers_percent(), 27);
    let prev_runs = cfg.all_killers_runs;
    cfg.streak_loss();
    assert!(cfg.all_killers_completed.is_empty());
    assert_eq!(cfg.all_killers_best, 12);
    assert_eq!(cfg.all_killers_runs, prev_runs + 1);

    cfg.set_streak_mode(StreakMode::Copycat);
    assert_eq!(cfg.streak_world_record, COPYCAT_WORLD_RECORD);

    cfg.reset_all_killer_streaks();
    assert!(cfg.streak_by_character.is_empty());
    assert!(cfg.all_killers_completed.is_empty());
}

#[test]
fn crosshair_preset_codes_mouse_hotkeys_obs_titles_and_dbd_folder() {
    use crate::input::{format_key_combo, vk_to_name};
    use crate::ui::pages::{capture_hotkey_input, resolve_dbd_config_folder};

    for style in 0..=5 {
        let mut src = Config::default();
        src.cross_style = style;
        src.cross_size = 18;
        src.cross_thickness = 3;
        src.cross_gap = 5;
        src.cross_color = [255, 64, 168, 220];
        src.cross_outline = style % 2 == 0;
        src.cross_center_dot = style % 3 == 0;
        let code = encode_crosshair_preset(&src);
        assert!(code.starts_with("DBDCH1-"));
        let mut dst = Config::default();
        decode_crosshair_preset(&code, &mut dst).expect("valid preset code must decode");
        assert_eq!(dst.cross_style, src.cross_style);
        assert_eq!(dst.cross_size, src.cross_size);
        assert_eq!(dst.cross_thickness, src.cross_thickness);
        assert_eq!(dst.cross_gap, src.cross_gap);
        assert_eq!(dst.cross_color, src.cross_color);
        assert_eq!(dst.cross_outline, src.cross_outline);
        assert_eq!(dst.cross_center_dot, src.cross_center_dot);
    }

    let mut untouched = Config::default();
    let orig_size = untouched.cross_size;
    for bad in [
        "",
        "INVALID",
        "DBDCH2-0-10-2-3-1-0-FFFFFFFF",
        "DBDCH1-99-10-2-3-1-0-FFFFFFFF",
        "DBDCH1-0-10-2-3-1-0-ZZZZZZZZ",
        "DBDCH1-0-10-2",
    ] {
        assert!(decode_crosshair_preset(bad, &mut untouched).is_err());
    }
    assert_eq!(untouched.cross_size, orig_size);

    assert_eq!(KeyCombo::parse("MButton").unwrap().vk, 0x04);
    assert_eq!(KeyCombo::parse("Mouse3").unwrap().vk, 0x04);
    assert_eq!(KeyCombo::parse("Mouse4").unwrap().vk, 0x05);
    assert_eq!(KeyCombo::parse("XButton1").unwrap().vk, 0x05);
    assert_eq!(KeyCombo::parse("Mouse5").unwrap().vk, 0x06);
    assert!(KeyCombo::parse("Ctrl+Mouse4").unwrap().ctrl);
    assert!(KeyCombo::parse("Alt+Shift+MButton").unwrap().alt);
    assert_eq!(vk_to_name(0x04), Some("MButton".to_string()));
    assert_eq!(vk_to_name(0x05), Some("Mouse4".to_string()));
    assert_eq!(vk_to_name(0x06), Some("Mouse5".to_string()));
    assert_eq!(format_key_combo(true, false, false, 0x05), Some("Ctrl+Mouse4".to_string()));

    let ctx = egui::Context::default();
    let mut captured_mouse = None;
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(10.0, 10.0),
                button: egui::PointerButton::Extra1,
                pressed: true,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        },
        |ctx| captured_mouse = capture_hotkey_input(ctx),
    );
    assert_eq!(captured_mouse.as_deref(), Some("Ctrl+Mouse4"));

    let mut titles = std::collections::HashSet::new();
    for id in OverlayId::ALL {
        let t = id.window_title();
        assert!(t.starts_with("DBDOverlaySuite - "));
        assert!(titles.insert(t), "duplicate OBS window title: {t}");
    }

    if std::env::var_os("LOCALAPPDATA").is_some() {
        let dir = resolve_dbd_config_folder().expect("LOCALAPPDATA should resolve DBD config folder");
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        assert!(matches!(name, "WindowsClient" | "EGS" | "WinGDK" | "WindowsNoEditor" | "Config"));
    }
}

#[test]
fn map_transparent_cutout_and_local_custom_folder_import() {
    let picture = crate::map_overlay::decode_map(include_bytes!(
        "../../../tests/fixtures/map-ocr/hens-midwich.webp"
    ))
    .expect("decode Midwich fixture");
    let loaded_midwich = LoadedMapImage {
        file_path: "hens/midwich.webp".into(),
        md5: Some("fixture".into()),
        creator: "Hens333".into(),
        title: "Midwich Elementary School".into(),
        picture,
    };
    let mut cfg_orig = Config::default();
    cfg_orig.map_transparent_style = false;
    cfg_orig.map.scale = 100;
    let mut cfg_trans = cfg_orig.clone();
    cfg_trans.map_transparent_style = true;

    let (orig_pm, _, _) = render_map_overlay(&cfg_orig, Some(&loaded_midwich), None, 0);
    let (trans_pm, _, _) = render_map_overlay(&cfg_trans, Some(&loaded_midwich), None, 0);
    let count_transparent = |pm: &tiny_skia::Pixmap| -> usize {
        pm.data().chunks_exact(4).filter(|px| px[3] < 24).count()
    };
    let count_opaque = |pm: &tiny_skia::Pixmap| -> usize {
        pm.data().chunks_exact(4).filter(|px| px[3] > 200).count()
    };
    assert!(count_transparent(&trans_pm) > count_transparent(&orig_pm) + 2000);
    assert!(count_opaque(&trans_pm) > 4000);

    let tmp = tempfile::tempdir().expect("temp dir");
    let img_a = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 210, 255]));
    let img_b = image::RgbaImage::from_pixel(48, 48, image::Rgba([180, 60, 140, 255]));
    img_a.save(tmp.path().join("My_Shack_Callout.png")).unwrap();
    img_b.save(tmp.path().join("Main_Building.png")).unwrap();
    std::fs::write(tmp.path().join("readme.txt"), "ignore me").unwrap();

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut catalog = MapCatalog::load(&root);
    assert_eq!(catalog.load_custom_folder(tmp.path()), Ok(2));
    let custom_entries: Vec<_> = catalog
        .entries
        .iter()
        .filter(|m| m.creator == "Custom")
        .cloned()
        .collect();
    assert_eq!(custom_entries.len(), 2);
    let (loaded, _md5) = MapCatalog::download_or_cached_map(&custom_entries[0]).unwrap();
    assert!(loaded.frame(0).width() >= 48);
    let _ = catalog.apply_images_index_json("[]");
    assert_eq!(catalog.entries.iter().filter(|m| m.creator == "Custom").count(), 2);
    catalog.clear_custom_folder();
    assert_eq!(catalog.entries.iter().filter(|m| m.creator == "Custom").count(), 0);
}

#[test]
fn bloodweb_elevation_error_detector_and_uac_banner_states() {
    use super::super::pages::{draw_bloodweb_elevation_strip, is_bloodweb_elevation_error};

    assert!(!is_bloodweb_elevation_error("Готов — откройте паутину крови в DBD"));
    assert!(!is_bloodweb_elevation_error("Остановлено: недостаточно Bloodpoints"));
    assert!(is_bloodweb_elevation_error("Ошибка клика: SendInput failed (запустите приложение от имени администратора)"));
    assert!(is_bloodweb_elevation_error("Ошибка клика: SetPhysicalCursorPos failed (нужны права администратора для клика в DBD)"));
    assert!(is_bloodweb_elevation_error("Input blocked: run via run-admin.bat"));

    let collect_texts = |elevated: bool, blocked: bool, lang: UiLang| -> Vec<String> {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let palette = theme_palette(UiTheme::Graphite);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 260.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = draw_bloodweb_elevation_strip(ui, palette, lang, elevated, blocked, None);
            });
        });
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    };

    assert!(collect_texts(true, false, UiLang::Ru).is_empty());
    let idle_ru = collect_texts(false, false, UiLang::Ru).join(" | ");
    assert!(idle_ru.contains("Запустить от администратора"));
    let blocked_ru = collect_texts(false, true, UiLang::Ru).join(" | ");
    assert!(blocked_ru.contains("Клики заблокированы Windows"));
    let blocked_en = collect_texts(false, true, UiLang::En).join(" | ");
    assert!(blocked_en.contains("Clicks blocked by Windows"));
}

#[test]
fn settings_auto_calibrate_from_dbd_ini_button_syncs_and_updates_ui() {
    struct EnvRestore(Option<std::ffi::OsString>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.0 {
                Some(v) => std::env::set_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA", v),
                None => std::env::remove_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA"),
            }
        }
    }

    let temp_local = tempfile::tempdir().unwrap();
    let ini_dir = temp_local
        .path()
        .join("DeadByDaylight")
        .join("Saved")
        .join("Config")
        .join("WindowsClient");
    std::fs::create_dir_all(&ini_dir).unwrap();
    std::fs::write(
        ini_dir.join("GameUserSettings.ini"),
        "[/Script/DeadByDaylight.DBDGameUserSettings]\n\
         HUDScaleFactor=86\n\
         MenuScaleFactor=94\n\
         ResolutionSizeX=1920\n\
         ResolutionSizeY=1080\n\
         FullscreenMode=0\n",
    )
    .unwrap();
    let _restore = EnvRestore(std::env::var_os("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA"));
    std::env::set_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA", temp_local.path());

    let mut cfg = Config {
        ui_theme: UiTheme::Graphite,
        ui_lang: UiLang::Ru,
        hud_scale_pct: 100,
        ui_scale_pct: 100,
        tutorial_prompt_seen: true,
        ..Config::default()
    };
    cfg.fix();
    let mut app = new_test_ui_app(cfg, Tab::Settings);
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1200.0, 1400.0);
    let mut sim_time = 0.0_f64;

    let mut step = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| -> egui::FullOutput {
        sim_time += 0.04;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(sim_time),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
    };

    let _ = step(&mut app, Vec::new());
    let out = step(&mut app, Vec::new());
    let sync_btn = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Синхронизировать" => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find 'Синхронизировать' Auto-Calibrate button in Settings");
    let pos = sync_btn.center();
    let _ = step(&mut app, vec![egui::Event::PointerMoved(pos)]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
    let after = step(&mut app, Vec::new());

    {
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.hud_scale_pct, 86);
        assert_eq!(s.cfg.ui_scale_pct, 94);
        assert_eq!(s.cfg.game_render_width, 1920);
        assert_eq!(s.cfg.game_render_height, 1080);
    }
    let rendered = after
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(rendered.contains("Синхронизировано: HUD 86% · UI 94% · 1920×1080 · Fullscreen (WindowsClient)"));
    app.dirty_cfg = false;
}

#[test]
fn settings_and_search_never_expose_removed_overlay_tools_and_legacy_startup_falls_back_to_google_ui() {
    // 1. Legacy OverlayTools config starts cleanly in Google UI on Bloodweb when last_tab was an OT tab.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(
        &file,
        r#"{
            "ui_theme": "overlay_tools",
            "ui_lang": "ru",
            "last_tab": "spin_wheels",
            "tutorial_prompt_seen": true,
            "ot_suite": { "event_timers": { "pos": { "enabled": true } } }
        }"#,
    )
    .unwrap();
    let cfg = Config::load_from(&file);
    assert_eq!(cfg.ui_theme, UiTheme::Graphite);
    assert!(cfg.migrated_legacy_overlay_tools);
    assert!(cfg.last_tab.is_empty());
    assert_eq!(Tab::resolve_for_startup(&cfg, false), Tab::Bloodweb);

    // 2. Settings UI shows only the 3 remaining themes (Google UI, Liquid Glass, Quiet Graphite)
    //    and every remaining theme x language x tab renders cleanly with zero OverlayTools mentions.
    let all_tabs = [
        Tab::Bloodweb,
        Tab::Pablo,
        Tab::Map,
        Tab::Ds,
        Tab::TeammatePerks,
        Tab::Swf,
        Tab::Timer1v1,
        Tab::StreakCrosshair,
        Tab::Settings,
    ];
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut sim_t = 1.0_f64;
    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
        for lang in [UiLang::Ru, UiLang::En] {
            configure_theme(&ctx, theme);
            let mut c = cfg.clone();
            c.ui_theme = theme;
            c.ui_lang = lang;
            let mut app = new_test_ui_app(c, Tab::Settings);
            for tab in all_tabs {
                app.tab = tab;
                sim_t += 0.1;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 1400.0))),
                    time: Some(sim_t),
                    ..Default::default()
                };
                let _ = ctx.run(input.clone(), |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                sim_t += 0.1;
                let out = ctx.run(
                    egui::RawInput {
                        time: Some(sim_t),
                        ..input
                    },
                    |ctx| eframe::App::update(&mut app, ctx, &mut frame),
                );
                let mut all_text = String::new();
                for cs in &out.shapes {
                    if let egui::Shape::Text(t) = &cs.shape {
                        all_text.push_str(&t.galley.job.text);
                        all_text.push('\n');
                    }
                }
                let lower = all_text.to_lowercase();
                assert!(
                    !lower.contains("overlaytools")
                        && !lower.contains("spin wheel")
                        && !lower.contains("dbdleague ladder")
                        && !lower.contains("event timers")
                        && !lower.contains("event countdown")
                        && !lower.contains("broadcast match")
                        && !lower.contains("win/loss")
                        && !lower.contains("таймеры событий")
                        && !lower.contains("колесо персонажей")
                        && !lower.contains("ладдер")
                        && !lower.contains("обратный отсчёт")
                        && !lower.contains("трансляция матча")
                        && !lower.contains("табло матча"),
                    "Theme {theme:?} ({lang:?}) tab {tab:?} must not expose removed OverlayTools UI"
                );
                if tab == Tab::Settings {
                    assert!(all_text.contains("Google UI"));
                    assert!(all_text.contains("Liquid Glass"));
                    assert!(all_text.contains(lang.t("Тихий Графит (Beta)", "Quiet Graphite (Beta)")));
                }
            }
            app.dirty_cfg = false;
        }
    }

    // 3. Feature search returns zero results for removed OverlayTools modules/keywords (EN + RU).
    for q in [
        "overlaytools",
        "spin wheel",
        "dbdleague",
        "event timers",
        "scrims",
        "tournament",
        "broadcast",
        "таймеры событий",
        "колесо",
        "ладдер",
        "скримы",
        "турнир",
    ] {
        let hits_en = search_features(q, UiLang::En);
        let hits_ru = search_features(q, UiLang::Ru);
        assert!(
            hits_en.is_empty() && hits_ru.is_empty(),
            "Feature search must not return removed OverlayTools entries for {q:?}: en={:?}, ru={:?}",
            hits_en.iter().map(|e| e.id).collect::<Vec<_>>(),
            hits_ru.iter().map(|e| e.id).collect::<Vec<_>>(),
        );
    }
}

#[test]
fn startup_migration_persistence_blocks_partial_recovery_and_protects_healthy_backup() {
    use crate::config::ConfigLoadHealth;

    let dir = tempfile::tempdir().unwrap();
    let healthy_bak = r#"{
        "ui_theme": "overlay_tools",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "streak_world_record": 500,
        "streak_by_character": {
            "The Blight (Мор)": { "current": 8, "best": 21, "world_record": 1947 }
        }
    }"#;
    let partial_primary = r#"{
        "ui_theme": "overlay_tools",
        "last_tab": "event_timers",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "streak_by_character": {
            "The Blight (Мор)": { "current": "malformed", "best": 21, "world_record": 1947 }
        }
    }"#;

    // 1. RecoveredPartial must NEVER auto-save on startup even when other startup migration flags
    //    (e.g. pruned_priorities / recovered_offscreen / tutorial_migrated) fire — otherwise
    //    overwriting primary with clean damaged JSON causes the next user save to clobber `.bak`!
    let p_file = dir.path().join("partial_settings.json");
    let p_bak = dir.path().join("partial_settings.json.bak");
    std::fs::write(&p_bak, healthy_bak).unwrap();
    std::fs::write(&p_file, partial_primary).unwrap();
    let (mut p_cfg, p_sum) = Config::load_from_with_dbd_local_tracked(&p_file, None);
    assert_eq!(p_sum.health, ConfigLoadHealth::RecoveredPartial);
    assert!(!p_cfg.migrated_legacy_overlay_tools);

    // Even if another startup flag fires (or migrated flag were manually forced), startup must not write.
    assert!(persist_startup_migrations_to(&mut p_cfg, &p_file, p_sum.health, true).is_none());
    p_cfg.migrated_legacy_overlay_tools = true;
    assert!(persist_startup_migrations_to(&mut p_cfg, &p_file, p_sum.health, true).is_none());
    assert_eq!(
        std::fs::read_to_string(&p_file).unwrap(),
        partial_primary,
        "RecoveredPartial startup must leave primary untouched on disk"
    );
    assert_eq!(std::fs::read_to_string(&p_bak).unwrap(), healthy_bak);

    // A subsequent explicit user save still sees the partial primary and leaves `.bak` intact.
    p_cfg.only_when_dbd_active = true;
    p_cfg.save_to(&p_file).unwrap();
    assert_eq!(
        std::fs::read_to_string(&p_bak).unwrap(),
        healthy_bak,
        "healthy .bak must survive a user save following RecoveredPartial startup"
    );

    // 2. Clean Ok legacy OverlayTools load persists clean Google UI JSON, backs up pre-update file,
    //    and clears migrated_legacy_overlay_tools.
    let ok_file = dir.path().join("clean_legacy.json");
    let ok_bak = dir.path().join("clean_legacy.json.bak");
    std::fs::write(&ok_file, healthy_bak).unwrap();
    let (mut ok_cfg, ok_sum) = Config::load_from_with_dbd_local_tracked(&ok_file, None);
    assert_eq!(ok_sum.health, ConfigLoadHealth::Ok);
    assert!(ok_cfg.migrated_legacy_overlay_tools);
    assert!(persist_startup_migrations_to(&mut ok_cfg, &ok_file, ok_sum.health, false).is_none());
    assert!(!ok_cfg.migrated_legacy_overlay_tools);
    assert!(std::fs::read_to_string(&ok_file).unwrap().contains(r#""ui_theme": "graphite""#));
    assert_eq!(std::fs::read_to_string(&ok_bak).unwrap(), healthy_bak);

    // 3. RecoveredFromBackup with a clean legacy OT `.bak` repairs primary without clobbering `.bak`.
    let bak_file = dir.path().join("corrupt_primary.json");
    let bak_sidecar = dir.path().join("corrupt_primary.json.bak");
    std::fs::write(&bak_sidecar, healthy_bak).unwrap();
    std::fs::write(&bak_file, "{corrupt json").unwrap();
    let (mut bak_cfg, bak_sum) = Config::load_from_with_dbd_local_tracked(&bak_file, None);
    assert_eq!(bak_sum.health, ConfigLoadHealth::RecoveredFromBackup);
    assert!(bak_cfg.migrated_legacy_overlay_tools);
    assert!(persist_startup_migrations_to(&mut bak_cfg, &bak_file, bak_sum.health, false).is_none());
    assert!(!bak_cfg.migrated_legacy_overlay_tools);
    assert!(std::fs::read_to_string(&bak_file).unwrap().contains(r#""ui_theme": "graphite""#));
    assert_eq!(std::fs::read_to_string(&bak_sidecar).unwrap(), healthy_bak);

    // 4. DefaultsFallback & ReadIoErrorFallback never auto-save on startup even with other flags.
    let fb_file = dir.path().join("fallback.json");
    std::fs::write(&fb_file, "{broken").unwrap();
    let (mut fb_cfg, fb_sum) = Config::load_from_with_dbd_local_tracked(&fb_file, None);
    assert_eq!(fb_sum.health, ConfigLoadHealth::DefaultsFallback);
    assert!(persist_startup_migrations_to(&mut fb_cfg, &fb_file, fb_sum.health, true).is_none());
    assert_eq!(std::fs::read_to_string(&fb_file).unwrap(), "{broken");

    fb_cfg.save_inhibited_read_error = true;
    assert!(
        persist_startup_migrations_to(
            &mut fb_cfg,
            &fb_file,
            ConfigLoadHealth::ReadIoErrorFallback,
            true,
        )
        .is_none()
    );
    assert_eq!(std::fs::read_to_string(&fb_file).unwrap(), "{broken");
}

#[test]
fn swf_map_pins_ui_all_themes_langs_preview_conflicts_and_engine_sync() {
    use crate::swf::{SwfMapPinKind, player_color_for_peer};

    // 1. Hotkey conflict detection includes `swf_map_ping` (default Alt+M) in both RU & EN.
    {
        let cfg = Config::default();
        let ru = find_hotkey_conflicts(&cfg, "map_toggle", "Alt+M", UiLang::Ru);
        assert_eq!(ru.len(), 1);
        assert_eq!(ru[0].action_id, "swf_map_ping");
        let en = find_hotkey_conflicts(&cfg, "map_toggle", "alt + m", UiLang::En);
        assert_eq!(en.len(), 1);
        assert_eq!(en[0].action_id, "swf_map_ping");
        assert!(find_hotkey_conflicts(&cfg, "swf_map_ping", "Alt+M", UiLang::En).is_empty());
    }

    // 2. Render Tab::Swf across all 3 active themes & RU/EN; verify Interactive Map Pins card
    //    (7 types, Hold/Toggle, sliders, Preview button without game running) works cleanly.
    let collect_texts = |out: &egui::FullOutput| -> Vec<(String, egui::Rect)> {
        let mut acc = Vec::new();
        fn walk(shape: &egui::Shape, acc: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => acc.push((t.galley.job.text.clone(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk(s, acc);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk(&cs.shape, &mut acc);
        }
        acc
    };

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
        for lang in [UiLang::Ru, UiLang::En] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut cfg = Config::default();
            cfg.tutorial_prompt_seen = true;
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            let mut app = new_test_ui_app(cfg, Tab::Swf);
            let mut frame = eframe::Frame::_new_kittest();
            let tall = egui::vec2(1040.0, 2200.0);
            let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, events: Vec<egui::Event>| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, tall)),
                    events,
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
            };
            let _ = run(&ctx, &mut app, &mut frame, vec![]);
            let out = run(&ctx, &mut app, &mut frame, vec![]);
            let texts = collect_texts(&out);
            let section_title = lang.t("ИНТЕРАКТИВНЫЕ МЕТКИ НА КАРТЕ", "INTERACTIVE MAP PINS");
            assert!(
                texts.iter().any(|(t, _)| t == section_title),
                "missing Interactive Map Pins header in ({theme:?}, {lang:?})"
            );
            for (idx, kind) in SwfMapPinKind::ALL.iter().enumerate() {
                let chip = format!("{} · {}", idx + 1, kind.label(lang));
                assert!(
                    texts.iter().any(|(t, _)| t == &chip),
                    "missing marker chip {chip:?} in ({theme:?}, {lang:?})"
                );
            }
            let preview_lbl = lang.t("Предпросмотр карты", "Preview Map");
            let preview_rect = texts
                .iter()
                .find(|(t, _)| t == preview_lbl)
                .map(|(_, r)| *r)
                .expect("Preview Map button must render");
            assert!(
                preview_rect.right() <= tall.x - 4.0,
                "Preview Map button clipped in ({theme:?}, {lang:?}): {preview_rect:?}"
            );

            // Clicking Preview Map requests tactical map preview even with NO game running!
            let pt = preview_rect.center();
            let _ = run(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            let _ = run(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(pt),
                egui::Event::PointerButton {
                    pos: pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            assert_eq!(
                app.shared.read_or_recover().tactical_map_request_open,
                Some(true),
                "Preview Map button must trigger preview open without DBD running ({theme:?}, {lang:?})"
            );
            app.dirty_cfg = false;
        }
    }

    // 3. End-to-end SwfSyncTracker pin sync over Direct TCP loopback:
    //    place pin -> peer receives with distinct player color -> remove pin -> syncs removal
    //    -> swf_sync_pins=false filters inbound remote pins cleanly.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg_a = Config::default();
    cfg_a.swf_nick = "Alice".into();
    cfg_a.swf_sync_pins = true;
    let mut cfg_b = Config::default();
    cfg_b.swf_nick = "Bob".into();
    cfg_b.swf_sync_pins = true;
    let shared_a = Arc::new(RwLock::new(SharedRuntime::new(cfg_a, &root, MapCatalog::load(&root), None)));
    let shared_b = Arc::new(RwLock::new(SharedRuntime::new(cfg_b, &root, MapCatalog::load(&root), None)));
    let ctx_a = egui::Context::default();
    let ctx_b = egui::Context::default();
    let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
    let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

    let port = {
        let mut sa = shared_a.write_or_recover();
        let _ = sa
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("SYNC99".into()))
            .unwrap();
        sa.swf.snapshot().host_port
    };
    {
        let mut sb = shared_b.write_or_recover();
        sb.swf.join_direct("127.0.0.1".into(), port, "SYNC99".into(), "Bob".into());
    }
    let t_start = Instant::now();
    while t_start.elapsed() < Duration::from_secs(3) {
        tr_a.tick(&shared_a, &ctx_a);
        tr_b.tick(&shared_b, &ctx_b);
        if shared_a.read_or_recover().swf.snapshot().members.len() == 2
            && shared_b.read_or_recover().swf.snapshot().members.len() == 2
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(shared_a.read_or_recover().swf.snapshot().members.len(), 2);
    assert_eq!(shared_b.read_or_recover().swf.snapshot().members.len(), 2);

    // Load a real Coal Tower map image on Alice & Bob so live pins are allowed to transmit (Finding #5).
    let make_loaded = |fp: &str, title: &str| {
        crate::map_overlay::LoadedMapImage {
            file_path: fp.into(),
            md5: Some("abc123".into()),
            creator: "Hens333".into(),
            title: title.into(),
            picture: image::RgbaImage::from_pixel(128, 128, image::Rgba([40, 44, 52, 255])).into(),
        }
    };
    {
        let coal_fp = shared_a
            .read_or_recover()
            .map_catalog
            .entries
            .iter()
            .find(|e| e.name_en.eq_ignore_ascii_case("Coal Tower"))
            .map(|e| e.file_path.clone())
            .unwrap_or_else(|| "maps/Hens333/MacMillan Estate/Coal Tower.webp".into());
        shared_a.write_or_recover().loaded_map = Some(make_loaded(&coal_fp, "Coal Tower"));
        shared_b.write_or_recover().loaded_map = Some(make_loaded(&coal_fp, "Coal Tower"));
    }

    // Alice places a Killer pin; Bob must receive it via SwfSyncTracker with Alice's deterministic color.
    let now = Instant::now();
    let pin_id = {
        let mut sa = shared_a.write_or_recover();
        sa.place_local_map_pin(SwfMapPinKind::Killer, 0.35, 0.65, now);
        sa.map_pins.active_pins(now)[0].id.clone()
    };
    let t_wait = Instant::now();
    let mut bob_got = false;
    while t_wait.elapsed() < Duration::from_secs(3) {
        tr_a.tick(&shared_a, &ctx_a);
        tr_b.tick(&shared_b, &ctx_b);
        let sb = shared_b.read_or_recover();
        let views = sb.map_pins.active_pins(Instant::now());
        if views.iter().any(|v| v.id == pin_id && !v.is_local && v.kind == SwfMapPinKind::Killer) {
            // Confirm Alice and Bob have distinct deterministic player colors on both sides!
            let snap_b = sb.swf.snapshot();
            let roster: Vec<&str> = snap_b.members.iter().map(|m| m.peer_id.as_str()).collect();
            let c0 = player_color_for_peer(roster[0], &roster);
            let c1 = player_color_for_peer(roster[1], &roster);
            assert_ne!(c0, c1, "teammates must have distinct marker colors");
            bob_got = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(bob_got, "Bob must receive Alice's map pin via SwfSyncTracker");

    // Alice removes her own pin; Bob must drop it immediately.
    {
        let mut sa = shared_a.write_or_recover();
        sa.remove_local_map_pin(&pin_id);
    }
    let t_rem = Instant::now();
    let mut bob_removed = false;
    while t_rem.elapsed() < Duration::from_secs(3) {
        tr_a.tick(&shared_a, &ctx_a);
        tr_b.tick(&shared_b, &ctx_b);
        let sb = shared_b.read_or_recover();
        if sb.map_pins.active_count(Instant::now()) == 0 {
            bob_removed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(bob_removed, "Bob must drop Alice's pin when Alice removes it");

    // When Bob turns `swf_sync_pins = false`, new pins from Alice are ignored cleanly.
    {
        shared_b.write_or_recover().cfg.swf_sync_pins = false;
        let mut sa = shared_a.write_or_recover();
        sa.place_local_map_pin(SwfMapPinKind::Danger, 0.5, 0.5, Instant::now());
    }
    for _ in 0..8 {
        tr_a.tick(&shared_a, &ctx_a);
        tr_b.tick(&shared_b, &ctx_b);
        std::thread::sleep(Duration::from_millis(15));
    }
    {
        let sb = shared_b.read_or_recover();
        assert_eq!(
            sb.map_pins.active_count(Instant::now()),
            0,
            "Bob must ignore remote pins when swf_sync_pins is disabled"
        );
    }

    shared_b.write_or_recover().swf.leave();
    shared_a.write_or_recover().swf.leave();

    // 4. Verify unbound `swf_map_ping` hotkey does NOT fabricate a ghost "Alt+M" bind or badge,
    //    Hold mode still lets the hotkey close an open Preview, and minimum width (860px) with
    //    active own pins (live pill + Clear Mine + Preview Map) fits cleanly without clipping.
    {
        let mut cfg_u = Config::default();
        cfg_u.tutorial_prompt_seen = true;
        cfg_u.swf_map_ping_hold_mode = true;
        cfg_u.hotkeys.insert("swf_map_ping".into(), String::new());
        let mut app = new_test_ui_app(cfg_u, Tab::Swf);
        {
            let mut s = app.shared.write_or_recover();
            s.place_local_map_pin(SwfMapPinKind::Killer, 0.5, 0.5, Instant::now());
            let tac_st = s.build_tactical_map_state(Instant::now(), None, false, true);
            assert!(tac_st.hotkey_label.is_empty());
            assert!(tac_st.hotkey_combo.is_none());
            // Hold mode + open preview -> hotkey closes preview cleanly!
            s.tactical_map_open = true;
            s.tactical_map_open_preview = true;
        }
        handle_hotkey(
            "swf_map_ping",
            &app.shared,
            &app.bw_catalog,
            &app.bw_detector,
            &app.bw_ctrl,
        );
        assert!(
            app.shared.read_or_recover().tactical_map_request_close,
            "swf_map_ping hotkey must close an open Preview even in Hold mode"
        );
        {
            let mut s = app.shared.write_or_recover();
            s.tactical_map_open = false;
            s.tactical_map_open_preview = false;
            s.tactical_map_request_close = false;
        }

        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut frame = eframe::Frame::_new_kittest();
        let min_w_tall = egui::vec2(860.0, 2200.0);
        let mut run = || {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_w_tall)),
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame))
        };
        let _ = run();
        let out = run();
        let texts = collect_texts(&out);
        assert!(
            !texts.iter().any(|(t, _)| t == "Alt+M"),
            "unbound swf_map_ping must NOT render a fake Alt+M badge"
        );
        for lbl in ["1 акт.", "Очистить свои", "Предпросмотр карты"] {
            let rect = texts
                .iter()
                .find(|(t, _)| t == lbl)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("expected {lbl:?} to render when own pin is active"));
            assert!(
                rect.right() <= min_w_tall.x - 4.0,
                "{lbl:?} clipped at minimum 860px width: {rect:?}"
            );
        }
        app.dirty_cfg = false;

        // Verify minimum width (860px) across all 3 themes & RU/EN renders ALL new Interactive Map Pins
        // controls (Permanent/Temp, Auto-close, Clear-on-open, Clear Mine, Preview) without clipping or collisions!
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
            for lang in [UiLang::Ru, UiLang::En] {
                let mut cfg_min = Config::default();
                cfg_min.tutorial_prompt_seen = true;
                cfg_min.ui_theme = theme;
                cfg_min.ui_lang = lang;
                cfg_min.swf_map_ping_permanent = true;
                cfg_min.swf_map_ping_close_on_place = true;
                cfg_min.swf_map_ping_clear_on_open = true;
                let mut app_min = new_test_ui_app(cfg_min, Tab::Swf);
                app_min
                    .shared
                    .write_or_recover()
                    .place_local_map_pin(SwfMapPinKind::Totem, 0.5, 0.5, Instant::now());
                let ctx_min = egui::Context::default();
                configure_theme(&ctx_min, theme);
                let mut frame_min = eframe::Frame::_new_kittest();
                let min_w_tall = egui::vec2(860.0, 2600.0);
                let mut run_min = || {
                    let mut input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_w_tall)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(1.0);
                    ctx_min.run(input, |ctx| eframe::App::update(&mut app_min, ctx, &mut frame_min))
                };
                let _ = run_min();
                let _ = run_min();
                let out_min = run_min();
                let texts_min = collect_texts(&out_min);
                for lbl in [
                    lang.t("Временная", "Temporary"),
                    lang.t("Навсегда", "Permanent"),
                    lang.t(
                        "Закрывать карту сразу после установки метки",
                        "Close map right after placing a pin",
                    ),
                    lang.t(
                        "Очищать свои метки сразу при открытии карты",
                        "Clear own pins immediately when opening map",
                    ),
                    lang.t("Очистить свои", "Clear Mine"),
                    lang.t("Предпросмотр карты", "Preview Map"),
                ] {
                    let rect = texts_min
                        .iter()
                        .find(|(t, _)| t == lbl)
                        .map(|(_, r)| *r)
                        .unwrap_or_else(|| {
                            panic!("expected {lbl:?} in ({theme:?}, {lang:?}) at 860w")
                        });
                    assert!(
                        rect.right() <= min_w_tall.x - 4.0,
                        "{lbl:?} clipped at 860w ({theme:?}, {lang:?}): {rect:?}"
                    );
                }
                if let (Some((_, hint_r)), Some((_, temp_r))) = (
                    texts_min.iter().find(|(t, _)| {
                        t.contains(lang.t("до ручной очистки", "until cleared manually"))
                    }),
                    texts_min
                        .iter()
                        .find(|(t, _)| t == lang.t("Временная", "Temporary")),
                ) {
                    assert!(
                        hint_r.right() + 6.0 <= temp_r.left(),
                        "Permanent hint collided with segmented at 860w ({theme:?}, {lang:?}): hint={hint_r:?}, temp={temp_r:?}"
                    );
                }
                app_min.dirty_cfg = false;
            }
        }
    }
}

#[test]
fn swf_map_pins_audit_regressions_decoupled_map_session_ttl_diagram_cache_and_retry() {
    use crate::swf::{SwfInboundEvent, SwfMapPinKind, SwfMapPinWire, SwfMapWire};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ctx = egui::Context::default();
    let sample_cat = MapCatalog::load(&root);
    let coal_fp = sample_cat
        .entries
        .iter()
        .find(|e| e.creator == "Hens333" && e.name_en.eq_ignore_ascii_case("Coal Tower"))
        .map(|e| e.file_path.clone())
        .unwrap_or_else(|| "maps/Hens333/The MacMillan Estate/Coal Tower.webp".into());
    let game_fp = sample_cat
        .entries
        .iter()
        .find(|e| e.creator == "Hens333" && e.name_en.eq_ignore_ascii_case("The Game"))
        .map(|e| e.file_path.clone())
        .unwrap_or_else(|| "maps/Hens333/Gideon Meat Plant/The Game.webp".into());
    let make_loaded = |fp: &str, creator: &str, title: &str| crate::map_overlay::LoadedMapImage {
        file_path: fp.into(),
        md5: Some(format!("md5-{creator}-{title}")),
        creator: creator.into(),
        title: title.into(),
        picture: image::RgbaImage::from_pixel(256, 256, image::Rgba([38, 42, 50, 255])).into(),
    };

    // 1. Finding #5: With `cfg.map.enabled == false` (mini-map OFF) and `swf_sync_pins == true`:
    //    - Placeholder grid (`loaded_map == None`) MUST NEVER publish live SWF pins!
    //    - Incoming SWF Map MUST still be acquired in background for tactical map WITHOUT turning on mini-map!
    {
        let mut cfg_a = Config::default();
        cfg_a.map.enabled = false;
        cfg_a.swf_sync_map = true;
        cfg_a.swf_sync_pins = true;
        let mut cfg_b = cfg_a.clone();
        cfg_a.swf_nick = "Alice".into();
        cfg_b.swf_nick = "Bob".into();
        let sa = Arc::new(RwLock::new(SharedRuntime::new(cfg_a, &root, MapCatalog::load(&root), None)));
        let sb = Arc::new(RwLock::new(SharedRuntime::new(cfg_b, &root, MapCatalog::load(&root), None)));
        let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
        let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

        let port = {
            let mut g = sa.write_or_recover();
            g.swf.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("DEC001".into())).unwrap();
            g.swf.snapshot().host_port
        };
        sb.write_or_recover().swf.join_direct("127.0.0.1".into(), port, "DEC001".into(), "Bob".into());
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sa.read_or_recover().swf.snapshot().members.len() == 2
                && sb.read_or_recover().swf.snapshot().members.len() == 2
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(sb.read_or_recover().swf.snapshot().members.len(), 2);

        // Alice has NO real map loaded (`loaded_map == None`): placing a pin stays in preview_map_pins
        // and MUST NOT transmit to Bob!
        sa.write_or_recover().place_local_map_pin(SwfMapPinKind::Killer, 0.5, 0.5, Instant::now());
        for _ in 0..8 {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(sa.read_or_recover().map_pins.active_count(Instant::now()), 0);
        assert_eq!(sa.read_or_recover().preview_map_pins.active_count(Instant::now()), 1);
        assert_eq!(
            sb.read_or_recover().map_pins.active_count(Instant::now()),
            0,
            "Finding #5: placeholder pin with no loaded map MUST NOT transmit to teammates"
        );

        // Incoming Map while Bob has `cfg.map.enabled == false` & `swf_sync_pins == true`
        // MUST trigger map acquisition (`map_requests.generation > 0`) WITHOUT enabling mini-map!
        let gen_before = sb.read_or_recover().map_requests.generation;
        assert!(sa.read_or_recover().swf.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
            match_gen: 1,
        }));
        let t_map = Instant::now();
        let mut bob_acquired = false;
        while t_map.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            let g = sb.read_or_recover();
            if g.map_requests.generation > gen_before || g.loaded_map.is_some() {
                assert!(
                    !g.cfg.map.enabled,
                    "Finding #5: tactical map acquisition must NOT flip mini-map overlay on"
                );
                bob_acquired = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(bob_acquired, "Finding #5: Bob with mini-map OFF and pins ON must still acquire SWF match map");

        sb.write_or_recover().map_requests.invalidate();
        sb.write_or_recover().swf.leave();
        sa.write_or_recover().swf.leave();
    }

    // 2. Findings #6, #7, #8, #9, #10, #12:
    //    - Sender 5s TTL expires at 5s even when receiver configured 120s TTL (#8)
    //    - Preview & previous-room pins NEVER leak across rooms or SyncReq (#7)
    //    - Stale match_gen pin rejected by receiver SwfSyncTracker (#6)
    //    - Failed outbound pin delete retries cleanly on next tick (#9)
    //    - MembersChanged `in_match: true -> false` clears remote pins even without MapPinRemove (#10)
    //    - Different diagram_key pins are hidden from plotting & counted in incompatible_pin_count (#12)
    {
        let mut cfg = Config::default();
        cfg.swf_sync_pins = true;
        cfg.swf_map_ping_ttl_sec = 120; // Receiver wants 120s
        let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None)));
        let mut tr = crate::ui::engine::SwfSyncTracker::default();
        let _rx1 = shared.write_or_recover().swf.attach_test_connected_queue(8);
        tr.tick(&shared, &ctx);

        let now = Instant::now();
        {
            let mut s = shared.write_or_recover();
            s.loaded_map = Some(make_loaded(&game_fp, "Hens333", "The Game"));
            // Place a Preview pin AND a Room 1 live pin
            s.tactical_map_open_preview = true;
            s.place_local_map_pin(SwfMapPinKind::Totem, 0.2, 0.2, now);
            s.tactical_map_open_preview = false;
            s.place_local_map_pin(SwfMapPinKind::Killer, 0.5, 0.5, now);
            assert_eq!(s.preview_map_pins.active_count(now), 1);
            assert_eq!(s.map_pins.active_count(now), 1);
        }

        // Switch to Room 2 (new session_id) + receive SyncReq -> NEITHER Room 1 pin NOR preview pin leaks!
        let rx2 = shared.write_or_recover().swf.attach_test_connected_queue(8);
        tr.tick(&shared, &ctx);
        assert_eq!(
            shared.read_or_recover().map_pins.active_count(now),
            0,
            "Finding #7: switching rooms must clear Room 1 live pins"
        );
        shared.read_or_recover().swf.push_test_inbound(SwfInboundEvent::SyncRequested {
            from_peer_id: "teammate-r2".into(),
        });
        tr.tick(&shared, &ctx);
        assert_eq!(rx2.drain_all().len(), 0);

        // Advance room to gen=2 via Map event, then deliver a stale gen=1 pin -> MUST be rejected (#6).
        shared.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Map {
            from_nick: "Mate".into(),
            data: SwfMapWire {
                name_en: "The Game".into(),
                name_ru: String::new(),
                realm: "Gideon Meat Plant".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 8000,
                from_intro: true,
                match_gen: 2,
            },
            from_snapshot: false,
        });
        tr.tick(&shared, &ctx);
        {
            let mut s = shared.write_or_recover();
            s.map_requests.invalidate();
            s.loaded_map = Some(make_loaded(&game_fp, "Hens333", "The Game"));
        }
        shared.read_or_recover().swf.push_test_inbound(SwfInboundEvent::MapPin {
            from_peer_id: "mate-1".into(),
            from_nick: "Mate".into(),
            pin: SwfMapPinWire {
                id: "stale-r2".into(),
                peer_id: "mate-1".into(),
                nick: "Mate".into(),
                kind: SwfMapPinKind::Killer,
                x: 0.5,
                y: 0.5,
                ttl_sec: 15,
                age_ms: 0,
                sent_ms: 8100,
                match_gen: 1,
                map_id: String::new(),
                diagram_key: game_fp.to_ascii_lowercase(),
                auth_sig: String::new(),
            },
            from_snapshot: false,
        });
    tr.tick(&shared, &ctx);
    assert_eq!(
        shared.read_or_recover().map_pins.active_count(Instant::now()),
        0,
        "Finding #6: SwfSyncTracker must reject stale gen=1 pin after gen=2 map"
    );

    // Sender TTL = 5s on a gen=2 pin with an incompatible floor diagram (#8 + #12):
    shared.read_or_recover().swf.push_test_inbound(SwfInboundEvent::MapPin {
        from_peer_id: "mate-1".into(),
        from_nick: "Mate".into(),
        pin: SwfMapPinWire {
            id: "upper-5s".into(),
            peer_id: "mate-1".into(),
            nick: "Mate".into(),
            kind: SwfMapPinKind::ThreeGen,
            x: 0.4,
            y: 0.6,
            ttl_sec: 5,
            age_ms: 0,
            sent_ms: 8200,
            match_gen: 2,
            map_id: String::new(),
            diagram_key: "maps/kaiseraleex/gideon/the_game_upper.webp".into(),
            auth_sig: String::new(),
        },
            from_snapshot: false,
        });
        tr.tick(&shared, &ctx);
        {
            let s = shared.read_or_recover();
            let t_check = Instant::now();
            // Finding #12: tactical state hides incompatible diagram pin & reports incompatible_pin_count == 1
            let tac = s.build_tactical_map_state(t_check, None, false, false);
            assert!(tac.pins.is_empty(), "incompatible floor pin must not plot on combined diagram");
            assert_eq!(tac.incompatible_pin_count, 1);
            // Finding #8: expires at +6s (sender's 5s TTL), NOT receiver's 120s setting!
            assert_eq!(s.map_pins.active_count(t_check), 1);
            assert_eq!(
                s.map_pins.active_count(t_check + Duration::from_secs(6)),
                0,
                "Finding #8: sender 5s TTL must expire at 5s even when receiver TTL is 120s"
            );
        }

        // Finding #7: Preview Clear must NOT delete live room pins!
        {
            let mut s = shared.write_or_recover();
            let now_c = Instant::now();
            s.loaded_map = Some(make_loaded(&game_fp, "Hens333", "The Game"));
            s.tactical_map_open_preview = true;
            s.place_local_map_pin(SwfMapPinKind::Totem, 0.25, 0.25, now_c);
            assert!(s.preview_map_pins.active_count(now_c) >= 1);
            s.tactical_map_open_preview = false;
            s.place_local_map_pin(SwfMapPinKind::Killer, 0.55, 0.55, now_c);
            assert!(s.map_pins.own_active_count(now_c) >= 1);
            // Clearing OR removing by ID from preview tactical map must NEVER touch live pins!
            let live_id = s.map_pins.active_pins(now_c)[0].id.clone();
            s.tactical_map_open_preview = true;
            assert!(
                !s.remove_local_map_pin(&live_id),
                "Finding #7: preview RMB remove must NEVER delete a live room pin"
            );
            assert!(s.clear_local_map_pins_for_tactical());
            assert_eq!(s.preview_map_pins.active_count(now_c), 0);
            assert!(
                s.map_pins.own_active_count(now_c) >= 1,
                "Finding #7: clearing preview pins must NEVER clear live room pins"
            );
            s.tactical_map_open_preview = false;
        }

        // Finding #10: Returning to Lobby clears live pins even when mini-map overlay is OFF!
        {
            let mut s = shared.write_or_recover();
            let now_l = Instant::now();
            s.cfg.map.enabled = false;
            assert!(s.map_pins.active_count(now_l) >= 1);
            let _ = s.enter_lobby_and_cleanup(now_l, LobbyReason::EndgameOcr, "Lobby");
            assert_eq!(
                s.map_pins.active_count(now_l),
                0,
                "Finding #10: enter_lobby_and_cleanup must clear live pins even when map overlay is OFF"
            );
        }

        // Finding #9: Outbound pin deletion failure queues into `pending_pin_removes`,
        // survives a transient `Reconnecting` tick in the same room, and retries cleanly on reconnect!
        let rx_full = shared.write_or_recover().swf.attach_test_connected_queue(1);
        tr.tick(&shared, &ctx);
        let removed_pid = {
            let mut s = shared.write_or_recover();
            s.loaded_map = Some(make_loaded(&game_fp, "Hens333", "The Game"));
            s.place_local_map_pin(SwfMapPinKind::Pallet, 0.5, 0.5, Instant::now());
            // Queue capacity = 1 is now FULL from the pin publish above! Removing must queue retry!
            let pid = s.map_pins.active_pins(Instant::now())[0].id.clone();
            assert!(s.remove_local_map_pin(&pid));
            assert_eq!(
                s.pending_pin_removes.len(),
                1,
                "Finding #9: failed outbound MapPinRemove must queue for retry"
            );
            // Transient Reconnecting state must NOT wipe pending_pin_removes!
            s.swf.set_test_conn_state(crate::swf::SwfConnState::Reconnecting, 1);
            pid
        };
        tr.tick(&shared, &ctx);
        assert_eq!(
            shared.read_or_recover().pending_pin_removes.len(),
            1,
            "Finding #9: transient Reconnecting tick must preserve pending_pin_removes for same-room reconnect"
        );
        // Reconnect to same room (conn_gen=2): first tick may enqueue reconnect SyncReq/clears
        // into the 1-slot test queue, then once the worker drains slots the queued delete flushes!
        let _ = rx_full.drain_all();
        shared
            .read_or_recover()
            .swf
            .set_test_conn_state(crate::swf::SwfConnState::Connected, 2);
        let mut flushed_removes = Vec::new();
        for _ in 0..5 {
            tr.tick(&shared, &ctx);
            flushed_removes.extend(rx_full.drain_pin_removes());
            if shared.read_or_recover().pending_pin_removes.is_empty() {
                break;
            }
        }
        assert!(
            shared.read_or_recover().pending_pin_removes.is_empty(),
            "Finding #9: queued MapPinRemove must flush once reconnected & outbound queue frees up"
        );
        assert!(
            flushed_removes.iter().any(|id| id == &removed_pid),
            "Finding #9: expected flushed MapPinRemove for {removed_pid:?} after reconnect, got {flushed_removes:?}"
        );
        // Leaving directly from Reconnecting MUST clear all live pins & pending_pin_removes!
        {
            let mut s = shared.write_or_recover();
            s.place_local_map_pin(SwfMapPinKind::Generator, 0.4, 0.4, Instant::now());
            s.swf.set_test_conn_state(crate::swf::SwfConnState::Reconnecting, 2);
        }
        tr.tick(&shared, &ctx);
        assert_eq!(shared.read_or_recover().map_pins.own_active_count(Instant::now()), 1);
        shared.write_or_recover().swf.leave();
        tr.tick(&shared, &ctx);
        assert_eq!(
            shared.read_or_recover().map_pins.active_count(Instant::now()),
            0,
            "Finding #7: leaving from Reconnecting must wipe all live room pins"
        );
    }

    // 2.5. Finding #6 (manual map pick gen alignment): Alice manually picks a map (from_intro=false)
    //      and places a pin -> Bob receives the map AND accepts Alice's live pin!
    {
        let mut cfg_a = Config::default();
        cfg_a.map.enabled = true;
        cfg_a.swf_sync_map = true;
        cfg_a.swf_sync_pins = true;
        let mut cfg_b = cfg_a.clone();
        cfg_a.swf_nick = "Alice".into();
        cfg_b.swf_nick = "Bob".into();
        let sa = Arc::new(RwLock::new(SharedRuntime::new(cfg_a, &root, MapCatalog::load(&root), None)));
        let sb = Arc::new(RwLock::new(SharedRuntime::new(cfg_b, &root, MapCatalog::load(&root), None)));
        let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
        let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

        let port = {
            let mut g = sa.write_or_recover();
            g.swf.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("MAN001".into())).unwrap();
            g.swf.snapshot().host_port
        };
        sb.write_or_recover().swf.join_direct("127.0.0.1".into(), port, "MAN001".into(), "Bob".into());
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sa.read_or_recover().swf.snapshot().members.len() == 2
                && sb.read_or_recover().swf.snapshot().members.len() == 2
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        // Alice selects Coal Tower manually (from_intro=false) and ticks SwfSyncTracker to publish it!
        {
            let mut g = sa.write_or_recover();
            g.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
            g.map_from_startup = false;
            g.map_from_intro = false;
        }
        tr_a.tick(&sa, &ctx);
        for _ in 0..10 {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sb.read_or_recover().swf_room_map_gen >= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(sa.read_or_recover().swf_room_map_gen, 1);
        assert_eq!(sb.read_or_recover().swf_room_map_gen, 1);
        {
            let mut gb = sb.write_or_recover();
            gb.map_requests.invalidate();
            gb.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
        }
        sa.write_or_recover().place_local_map_pin(SwfMapPinKind::Generator, 0.35, 0.65, Instant::now());
        let t_pin = Instant::now();
        let mut bob_got_pin = false;
        while t_pin.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sb.read_or_recover().map_pins.active_count(Instant::now()) == 1 {
                bob_got_pin = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            bob_got_pin,
            "Finding #6: manual map pick must align match_gen>=1 so Bob accepts Alice's live pins"
        );
        sb.write_or_recover().swf.leave();
        sa.write_or_recover().swf.leave();
    }

    // 3. Finding #13: Caching base mini-map independently of pins ensures 6 staggered pins ticking
    //    over 1 second rebuild the resized/rotated/cutout base mini-map ONLY ONCE!
    {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.map_hidden = false;
        cfg.map_rotation = 90;
        cfg.map_transparent_style = true;
        cfg.swf_map_ping_show_mini = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
        let t0 = Instant::now();
        for i in 0..6 {
            rt.place_local_map_pin(
                SwfMapPinKind::Generator,
                0.1 + i as f32 * 0.12,
                0.5,
                t0 + Duration::from_millis(i as u64 * 40),
            );
        }
        let mut caches = OverlayRenderCaches::default();
        let mut distinct_pixmaps = 0usize;
        let mut last_ptr: Option<*const tiny_skia::Pixmap> = None;
        for step in 0..=40 {
            let now = t0 + Duration::from_millis(300 + step * 25);
            let (upd, _) = build_map_overlay_at(&rt, &mut caches, true, None, now);
            let ptr = Arc::as_ptr(upd.pixmap.as_ref().unwrap());
            if last_ptr != Some(ptr) {
                distinct_pixmaps += 1;
                last_ptr = Some(ptr);
            }
        }
        assert_eq!(
            caches.map_base_rebuilds, 1,
            "Finding #13: base resized/rotated/cutout mini-map must build ONCE across all pin countdown ticks"
        );
        assert!(
            distinct_pixmaps <= 6,
            "Finding #13: 6 staggered pins over 1s must share one 250ms cadence (<=6 frames, got {distinct_pixmaps})"
        );
    }

    // 4. Permanent pins (`ttl_sec == 0`) & `clear_on_open`:
    //    - Permanent pins sync over SWF, stay alive indefinitely, and incur ZERO idle redraws on mini-map.
    //    - `clear_on_open = true` clears ONLY own pins (local + SWF broadcast) on opening tactical map,
    //      leaving teammate pins intact; `clear_on_open = false` preserves own pins on open!
    {
        let mut cfg_a = Config::default();
        cfg_a.map.enabled = true;
        cfg_a.swf_sync_map = true;
        cfg_a.swf_sync_pins = true;
        cfg_a.swf_map_ping_permanent = true;
        cfg_a.swf_map_ping_clear_on_open = false;
        let mut cfg_b = cfg_a.clone();
        cfg_a.swf_nick = "Alice".into();
        cfg_b.swf_nick = "Bob".into();
        let sa = Arc::new(RwLock::new(SharedRuntime::new(cfg_a, &root, MapCatalog::load(&root), None)));
        let sb = Arc::new(RwLock::new(SharedRuntime::new(cfg_b, &root, MapCatalog::load(&root), None)));
        let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
        let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

        let port = {
            let mut g = sa.write_or_recover();
            g.swf.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("PRM001".into())).unwrap();
            g.swf.snapshot().host_port
        };
        sb.write_or_recover().swf.join_direct("127.0.0.1".into(), port, "PRM001".into(), "Bob".into());
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sa.read_or_recover().swf.snapshot().members.len() == 2
                && sb.read_or_recover().swf.snapshot().members.len() == 2
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        // Load matching map on both peers & sync room gen
        {
            let mut g = sa.write_or_recover();
            g.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
            g.map_from_startup = false;
            g.map_from_intro = false;
        }
        let t_map = Instant::now();
        while t_map.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sa.read_or_recover().swf_room_map_gen >= 1
                && sb.read_or_recover().swf_room_map_gen >= 1
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        {
            let mut gb = sb.write_or_recover();
            gb.map_requests.invalidate();
            gb.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
        }

        // Alice places a permanent pin and Bob places a permanent pin
        let t_place = Instant::now();
        sa.write_or_recover().place_local_map_pin(SwfMapPinKind::Totem, 0.25, 0.75, t_place);
        sb.write_or_recover().place_local_map_pin(SwfMapPinKind::ThreeGen, 0.75, 0.25, t_place);

        let t_sync = Instant::now();
        while t_sync.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sa.read_or_recover().map_pins.active_count(Instant::now()) == 2
                && sb.read_or_recover().map_pins.active_count(Instant::now()) == 2
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        // 1 hour later: both permanent pins are still active and marked `is_permanent == true`!
        let t_future = t_place + Duration::from_secs(3600);
        {
            let gb = sb.read_or_recover();
            let views = gb.map_pins.active_pins(t_future);
            assert_eq!(views.len(), 2, "permanent pins must stay alive 1 hour later across SWF");
            assert!(views.iter().all(|v| v.is_permanent));

            // Mini-map overlay with ONLY permanent pins does ZERO redundant redraws over 10 seconds!
            let mut caches = OverlayRenderCaches::default();
            let mut first_ptr = None;
            let mut redraws = 0usize;
            for step in 0..20 {
                let (upd, _) = build_map_overlay_at(&gb, &mut caches, true, None, t_future + Duration::from_millis(step * 500));
                let ptr = Arc::as_ptr(upd.pixmap.as_ref().unwrap());
                if first_ptr != Some(ptr) {
                    redraws += 1;
                    first_ptr = Some(ptr);
                }
            }
            assert_eq!(redraws, 1, "permanent-only pins must produce exactly 1 cached mini-map pixmap with 0 idle ticks");
        }

        // Opening tactical map with `clear_on_open = false` preserves Alice's own permanent pin!
        {
            let mut ga = sa.write_or_recover();
            let tac = ga.prepare_tactical_map_open(Instant::now(), None, false, false);
            assert_eq!(tac.pins.len(), 2);
            assert!(tac.pin_permanent);
            assert!(!tac.close_on_place);
            assert!(!tac.clear_on_open);
            ga.tactical_map_open = false;
        }

        // Preview actions carry explicit `from_preview: true` so even if `tactical_map_open_preview`
        // was already cleared (e.g. Esc closed preview before draining queue), preview Place/Clear
        // NEVER affects live room pins!
        {
            let mut ga = sa.write_or_recover();
            ga.tactical_map_open = false;
            ga.tactical_map_open_preview = false;
            ga.place_local_map_pin_for(SwfMapPinKind::Danger, 0.1, 0.1, Instant::now(), true);
            assert_eq!(ga.preview_map_pins.active_count(Instant::now()), 1);
            assert_eq!(ga.map_pins.active_count(Instant::now()), 2);
            assert!(ga.clear_local_map_pins_for_tactical_ctx(true));
            assert_eq!(ga.preview_map_pins.active_count(Instant::now()), 0);
            assert_eq!(
                ga.map_pins.active_count(Instant::now()),
                2,
                "preview ClearOwnPins must NEVER clear live pins even after preview flag reset"
            );
        }

        // Enabling `clear_on_open = true`: prepare_tactical_map_open passes `clear_on_open: true`
        // without prematurely deleting pins before window show; once window emits `ClearOwnPins { from_preview: false }`,
        // ONLY Alice's own pins clear and broadcast removal to Bob while Bob's pin stays intact!
        {
            let mut ga = sa.write_or_recover();
            ga.cfg.swf_map_ping_clear_on_open = true;
            let tac = ga.prepare_tactical_map_open(Instant::now(), None, false, false);
            assert!(tac.clear_on_open);
            assert_eq!(
                ga.map_pins.active_count(Instant::now()),
                2,
                "prepare_tactical_map_open must not delete pins before HWND actually opens"
            );
            assert!(ga.clear_local_map_pins_for_tactical_ctx(false));
            assert_eq!(ga.map_pins.own_active_count(Instant::now()), 0);
            assert_eq!(ga.map_pins.active_count(Instant::now()), 1);
        }
        let t_rm = Instant::now();
        while t_rm.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sb.read_or_recover().map_pins.active_count(Instant::now()) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        {
            let gb = sb.read_or_recover();
            let views = gb.map_pins.active_pins(Instant::now());
            assert_eq!(views.len(), 1, "Bob must receive Alice's clear-on-open removal broadcast");
            assert!(views[0].is_local, "Bob's own permanent pin must survive Alice's clear-on-open");
        }

        // Disabling `swf_sync_pins` mid-match immediately clears BOTH our previously shared permanent
        // pins on teammates' screens AND teammates' remote permanent pins on our own screen!
        // First re-place a permanent pin from Alice so Bob has a remote permanent pin to clear.
        sa.write_or_recover().place_local_map_pin(SwfMapPinKind::Killer, 0.2, 0.2, Instant::now());
        let t_alice_re = Instant::now();
        while t_alice_re.elapsed() < Duration::from_secs(3) {
            tr_a.tick(&sa, &ctx);
            tr_b.tick(&sb, &ctx);
            if sb.read_or_recover().map_pins.active_count(Instant::now()) == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(sb.read_or_recover().map_pins.active_count(Instant::now()), 2);

        sb.write_or_recover().cfg.swf_sync_pins = false;
        let t_dis = Instant::now();
        while t_dis.elapsed() < Duration::from_secs(3) {
            tr_b.tick(&sb, &ctx);
            tr_a.tick(&sa, &ctx);
            if sa.read_or_recover().map_pins.active_count(Instant::now()) == 1
                && sb.read_or_recover().map_pins.active_count(Instant::now()) == 1
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(
            sa.read_or_recover().map_pins.active_count(Instant::now()),
            1,
            "turning off swf_sync_pins on Bob must clear Bob's shared permanent pin on Alice while keeping Alice's own pin"
        );
        assert!(sa.read_or_recover().map_pins.active_pins(Instant::now())[0].is_local);
        assert_eq!(
            sb.read_or_recover().map_pins.active_count(Instant::now()),
            1,
            "turning off swf_sync_pins on Bob must also clear Alice's remote permanent pin from Bob while keeping Bob's own local pin"
        );
        assert!(sb.read_or_recover().map_pins.active_pins(Instant::now())[0].is_local);

        sb.write_or_recover().swf.leave();
        sa.write_or_recover().swf.leave();
    }

    // 5. Reconnect republish (including pins placed DURING Reconnecting) + FIFO remove ordering
    //    even under concurrent `SyncReq` backpressure:
    //    - Pins placed while `SwfConnState::Reconnecting` inherit the room's session & peer_id and
    //      republish automatically once reconnected (`conn_gen = 2`).
    //    - Queued wildcard `MapPinRemove("")` ALWAYS flushes strictly BEFORE newer pins, even when
    //      a `SyncRequested` arrives on the same tick!
    {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.swf_sync_pins = true;
        cfg.swf_map_ping_permanent = true;
        let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None)));
        let mut tr = crate::ui::engine::SwfSyncTracker::default();
        let rx = shared.write_or_recover().swf.attach_test_connected_queue(16);
        tr.tick(&shared, &ctx);
        let _ = rx.drain_all();

        {
            let mut s = shared.write_or_recover();
            s.loaded_map = Some(make_loaded(&coal_fp, "Hens333", "Coal Tower"));
            s.place_local_map_pin_for(SwfMapPinKind::Totem, 0.4, 0.6, Instant::now(), false);
        }
        let _ = rx.drain_all();

        // Simulate transient disconnect -> place a NEW permanent pin while Reconnecting ->
        // reconnect in same room (`conn_gen = 2`) -> BOTH pins must republish!
        shared.read_or_recover().swf.set_test_conn_state(crate::swf::SwfConnState::Reconnecting, 1);
        tr.tick(&shared, &ctx);
        {
            let mut s = shared.write_or_recover();
            s.place_local_map_pin_for(SwfMapPinKind::ThreeGen, 0.6, 0.4, Instant::now(), false);
        }
        shared.read_or_recover().swf.set_test_conn_state(crate::swf::SwfConnState::Connected, 2);
        tr.tick(&shared, &ctx);

        let pins_repub = rx.drain_pins();
        assert!(
            pins_repub.iter().any(|pin| {
                pin.ttl_sec == crate::swf::PERMANENT_MAP_PIN_TTL_SEC
                    && pin.kind == SwfMapPinKind::Totem
            }),
            "reconnecting in same room must republish pre-existing local permanent pin, got {pins_repub:?}"
        );
        assert!(
            pins_repub.iter().any(|pin| {
                pin.ttl_sec == crate::swf::PERMANENT_MAP_PIN_TTL_SEC
                    && pin.kind == SwfMapPinKind::ThreeGen
            }),
            "pin placed during transient Reconnecting must inherit session & republish on reconnect, got {pins_repub:?}"
        );

        // Concurrent SyncReq while wildcard `pending_pin_removes = [""]` is queued:
        // `MapPinRemove("")` MUST hit the wire strictly BEFORE the newly placed pin!
        {
            let mut s = shared.write_or_recover();
            s.map_pins.clear_local_pins();
            s.enqueue_pin_remove_retry(String::new());
            // Temporarily switch to Reconnecting so place_local_map_pin_for queues republish behind ""
            s.swf.set_test_conn_state(crate::swf::SwfConnState::Reconnecting, 2);
            s.place_local_map_pin_for(SwfMapPinKind::Pallet, 0.7, 0.3, Instant::now(), false);
            s.swf.set_test_conn_state(crate::swf::SwfConnState::Connected, 2);
            s.swf.push_test_inbound(SwfInboundEvent::SyncRequested {
                from_peer_id: "late-peer".into(),
            });
        }
        tr.tick(&shared, &ctx);
        let ops = rx.drain_pin_ops();
        let rm_pos = ops.iter().position(|(op, id)| *op == "rm" && id.is_empty());
        let pin_pos = ops.iter().position(|(op, _)| *op == "pin");
        assert!(
            rm_pos.is_some() && pin_pos.is_some() && rm_pos.unwrap() < pin_pos.unwrap(),
            "wildcard MapPinRemove(\"\") must flush strictly BEFORE newer MapPin even on concurrent SyncReq, got {ops:?}"
        );
    }

    // 6. Floor-switch local pin diagram isolation, off-floor `own_pin_count` for `clear_on_open`,
    //    and `request_map` stale-pin pruning while `loaded_map == None`:
    {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.swf_sync_pins = true;
        cfg.swf_map_ping_permanent = true;
        cfg.swf_map_ping_clear_on_open = true;
        let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None)));
        let (upper_fp, lower_fp, midwich_entry) = {
            let s = shared.read_or_recover();
            let u = s
                .map_catalog
                .entries
                .iter()
                .find(|e| e.name_en.contains("The Game") && e.name_en.contains("Upper"))
                .map(|e| e.file_path.clone())
                .unwrap_or_else(|| "maps/KaiserAleex/Gideon Meat Plant/The Game 1 (Upper Floor).png".into());
            let l = s
                .map_catalog
                .entries
                .iter()
                .find(|e| e.name_en.contains("The Game") && e.name_en.contains("Lower"))
                .map(|e| e.file_path.clone())
                .unwrap_or_else(|| "maps/KaiserAleex/Gideon Meat Plant/The Game 2 (Lower Floor).png".into());
            let mid = s
                .map_catalog
                .entries
                .iter()
                .find(|e| e.name_en.eq_ignore_ascii_case("Midwich Elementary School"))
                .cloned()
                .expect("Midwich entry in catalog");
            (u, l, mid)
        };
        let now = Instant::now();
        {
            let mut s = shared.write_or_recover();
            s.loaded_map = Some(make_loaded(&upper_fp, "KaiserAleex", "The Game 1 (Upper Floor)"));
            s.place_local_map_pin_for(SwfMapPinKind::Totem, 0.3, 0.4, now, false);
            assert_eq!(s.map_pins.own_active_count(now), 1);

            // Switch to Lower Floor of the same map: Upper Floor local pin MUST NOT plot onto Lower Floor,
            // yet `own_pin_count` MUST remain 1 so `clear_on_open` and "Clear mine" still work!
            s.loaded_map = Some(make_loaded(&lower_fp, "KaiserAleex", "The Game 2 (Lower Floor)"));
            let tac_lower = s.build_tactical_map_state(now, None, false, false);
            assert!(
                tac_lower.pins.is_empty(),
                "Upper Floor local pin must NOT be plotted onto Lower Floor diagram"
            );
            assert_eq!(tac_lower.incompatible_pin_count, 1);
            assert_eq!(tac_lower.own_pin_count, 1);

            // Switching back to Upper Floor restores the local permanent pin intact!
            s.loaded_map = Some(make_loaded(&upper_fp, "KaiserAleex", "The Game 1 (Upper Floor)"));
            let tac_upper = s.build_tactical_map_state(now, None, false, false);
            assert_eq!(tac_upper.pins.len(), 1);
            assert_eq!(tac_upper.incompatible_pin_count, 0);

            // Switching maps via `request_map` while `loaded_map == None` MUST still prune stale
            // previous-map pins (`The Game` -> `Midwich`)!
            s.loaded_map = None;
            request_map(&shared, &mut s, midwich_entry);
            s.map_requests.invalidate();
            assert_eq!(
                s.map_pins.active_count(now),
                0,
                "request_map to a different map while loaded_map==None must prune stale previous-map pins"
            );
        }
    }
}

#[test]
fn update_modal_shows_target_version_not_old_version_while_downloading_and_restarting() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut app = new_test_ui_app(Config::default(), Tab::Bloodweb);
    app.tutorial = TutorialState::inactive();
    app.update_prompt_deferred = false;
    app.update_modal_downloading = true;
    app.updater.set_test_target_version("5.8.0");
    app.updater.status = crate::updater::Status::Downloading(
        Arc::new(std::sync::atomic::AtomicU64::new(38 * 1024 * 1024)),
        43 * 1024 * 1024,
    );
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1040.0, 680.0);

    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let current_ver = crate::updater::VERSION
        .split('-')
        .next()
        .unwrap_or(crate::updater::VERSION);
    let stale_old_label = format!("DBDOverlaySuite · v{current_ver}");

    let collect_texts = |out: &egui::FullOutput| -> Vec<String> {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    };

    // 1. Downloading state with known target version: shows target `v5.8.0` transition pill,
    //    never `DBDOverlaySuite · v{current_ver}`!
    let _ = run(&ctx, &mut app, &mut frame);
    let dl_texts = collect_texts(&run(&ctx, &mut app, &mut frame));
    assert!(
        dl_texts.iter().any(|t| t.contains("Загрузка обновления")),
        "update modal must be rendered in Downloading state"
    );
    assert!(
        dl_texts.iter().any(|t| t == "v5.8.0"),
        "Downloading update modal must display the NEW target version `v5.8.0`, got: {dl_texts:?}"
    );
    assert!(
        !dl_texts.iter().any(|t| t == &stale_old_label),
        "Downloading update modal must NEVER display old version as `{stale_old_label}`, got: {dl_texts:?}"
    );

    // 2. Restarting state: still displays target `v5.8.0`, never `DBDOverlaySuite · v{current_ver}`!
    app.updater.status = crate::updater::Status::Restarting;
    let rs_texts = collect_texts(&run(&ctx, &mut app, &mut frame));
    assert!(
        rs_texts.iter().any(|t| t.contains("Установка обновления")),
        "update modal must render in Restarting state"
    );
    assert!(
        rs_texts.iter().any(|t| t == "v5.8.0"),
        "Restarting update modal must display target version `v5.8.0`, got: {rs_texts:?}"
    );
    assert!(!rs_texts.iter().any(|t| t == &stale_old_label));

    // 3. Error state after failed download: displays target `v5.8.0`, never `DBDOverlaySuite · v{current_ver}`!
    app.updater.status = crate::updater::Status::Error("network error".into());
    let err_texts = collect_texts(&run(&ctx, &mut app, &mut frame));
    assert!(err_texts.iter().any(|t| t == "v5.8.0"));
    assert!(!err_texts.iter().any(|t| t == &stale_old_label));

    // 4. Even when target_version is unavailable (None), fallback label must be plain
    //    `DBDOverlaySuite` without the misleading old `v{current_ver}`!
    let mut app_no_target = new_test_ui_app(Config::default(), Tab::Bloodweb);
    app_no_target.tutorial = TutorialState::inactive();
    app_no_target.update_prompt_deferred = false;
    app_no_target.update_modal_downloading = true;
    app_no_target.updater.status = crate::updater::Status::Downloading(
        Arc::new(std::sync::atomic::AtomicU64::new(10)),
        100,
    );
    let _ = run(&ctx, &mut app_no_target, &mut frame);
    let nt_texts = collect_texts(&run(&ctx, &mut app_no_target, &mut frame));
    assert!(
        nt_texts.iter().any(|t| t == "DBDOverlaySuite"),
        "fallback subtitle without target version should be plain `DBDOverlaySuite`"
    );
    assert!(!nt_texts.iter().any(|t| t == &stale_old_label));

    // 5. Inline Settings -> Updates section at minimum 860x580 across RU & EN must show target
    //    version cleanly during Downloading and Restarting (for both forward update & rollback)!
    let min_size = egui::vec2(860.0, 580.0);
    let run_860 = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, min_size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    let mut settings_app = new_test_ui_app(cfg, Tab::Settings);
    settings_app.tutorial = TutorialState::inactive();
    settings_app.update_prompt_deferred = true;
    settings_app.update_modal_downloading = false;

    for lang in [UiLang::Ru, UiLang::En] {
        settings_app.shared.write_or_recover().cfg.ui_lang = lang;

        // Forward update Downloading & Restarting
        settings_app.updater = crate::updater::Updater::new(crate::updater::Status::Available(
            crate::updater::test_release("5.8.0", "", 43 * 1024 * 1024),
        ));
        settings_app.updater.status = crate::updater::Status::Downloading(
            Arc::new(std::sync::atomic::AtomicU64::new(10 * 1024 * 1024)),
            43 * 1024 * 1024,
        );
        let _ = run_860(&ctx, &mut settings_app, &mut frame);
        let out_dl = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_dl = collect_texts(&out_dl);
        assert!(
            texts_dl.iter().any(|t| t.contains("v5.8.0")),
            "Settings inline Downloading ({lang:?}) must show target v5.8.0, got: {texts_dl:?}"
        );

        settings_app.updater.status = crate::updater::Status::Restarting;
        let out_rs = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_rs = collect_texts(&out_rs);
        assert!(
            texts_rs.iter().any(|t| t.contains("v5.8.0")),
            "Settings inline Restarting ({lang:?}) must show target v5.8.0, got: {texts_rs:?}"
        );

        // Rollback Downloading & Restarting
        settings_app.updater =
            crate::updater::Updater::new(crate::updater::Status::RollbackAvailable(
                crate::updater::test_release("5.6.0", "", 41 * 1024 * 1024),
            ));
        settings_app.updater.status = crate::updater::Status::Downloading(
            Arc::new(std::sync::atomic::AtomicU64::new(41 * 1024 * 1024)),
            41 * 1024 * 1024,
        );
        let _ = run_860(&ctx, &mut settings_app, &mut frame);
        let out_rb_dl = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_rb_dl = collect_texts(&out_rb_dl);
        assert!(
            texts_rb_dl.iter().any(|t| t.contains("v5.6.0")),
            "Settings inline rollback verifying ({lang:?}) must show target v5.6.0, got: {texts_rb_dl:?}"
        );

        settings_app.updater.status = crate::updater::Status::Restarting;
        let out_rb_rs = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_rb_rs = collect_texts(&out_rb_rs);
        assert!(
            texts_rb_rs.iter().any(|t| t.contains("v5.6.0")),
            "Settings inline rollback Restarting ({lang:?}) must show target v5.6.0, got: {texts_rb_rs:?}"
        );

        // Forward update Error with target_version -> must display `v{VERSION} → v5.8.0` alongside error!
        let cur_full = crate::updater::VERSION;
        settings_app.updater = crate::updater::Updater::new(crate::updater::Status::Available(
            crate::updater::test_release("5.8.0", "", 43 * 1024 * 1024),
        ));
        settings_app.updater.status =
            crate::updater::Status::Error("Не удалось скачать обновление (timeout).".into());
        let out_err = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_err = collect_texts(&out_err);
        let expected_fwd = format!("v{cur_full} → v5.8.0");
        assert!(
            texts_err.iter().any(|t| t.contains(&expected_fwd)),
            "Settings inline update Error ({lang:?}) must display `{expected_fwd}`, got: {texts_err:?}"
        );

        // Rollback Error with target_version -> must display `v{VERSION} → v5.6.0` alongside error!
        settings_app.updater =
            crate::updater::Updater::new(crate::updater::Status::RollbackAvailable(
                crate::updater::test_release("5.6.0", "", 41 * 1024 * 1024),
            ));
        settings_app.updater.status =
            crate::updater::Status::Error("Не удалось скачать предыдущую версию (timeout).".into());
        let out_rb_err = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_rb_err = collect_texts(&out_rb_err);
        let expected_rb = format!("v{cur_full} → v5.6.0");
        assert!(
            texts_rb_err.iter().any(|t| t.contains(&expected_rb)),
            "Settings inline rollback Error ({lang:?}) must display `{expected_rb}`, got: {texts_rb_err:?}"
        );

        // Error without target_version (e.g. check failure) -> must NOT render dangling `→` arrow!
        settings_app.updater =
            crate::updater::Updater::new(crate::updater::Status::Error("network error".into()));
        let out_no_ver_err = run_860(&ctx, &mut settings_app, &mut frame);
        let texts_no_ver_err = collect_texts(&out_no_ver_err);
        assert!(
            !texts_no_ver_err
                .iter()
                .any(|t| t.contains(&format!("v{cur_full} →"))),
            "Settings inline Error without target_version ({lang:?}) must not show target arrow, got: {texts_no_ver_err:?}"
        );
    }
}

#[test]
fn hybrid_ocr_supplement_retry_banner_and_status_preservation() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.pablo_hex_tracker = true;
    let mut app = new_test_ui_app(cfg, Tab::Pablo);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(860.0, 780.0);

    let run = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };
    let collect_texts = |out: &egui::FullOutput| -> Vec<String> {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    };

    // 1. Item 8: Offline first launch on Russian-only Windows (`ru-RU` native, Built-in Failed("offline")):
    //    Pablo -> Revealed Hexes MUST show a visible supplemental retry button in both RU & EN!
    for lang in [UiLang::Ru, UiLang::En] {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
            s.ocr_initialized = true;
            s.ocr_languages = vec!["ru-RU".into()];
            s.ocr_using_builtin = false;
            s.ocr_builtin_status = crate::vision::BuiltinOcrStatus::Failed("offline".into());
        }
        app.tab = Tab::Pablo;
        let _ = run(&ctx, &mut app, &mut frame);
        let texts = collect_texts(&run(&ctx, &mut app, &mut frame));
        let expected_btn = lang.t(
            "Повторить загрузку OCR (9.8 МБ)",
            "Retry OCR Download (9.8 MB)",
        );
        assert!(
            texts.iter().any(|t| t == expected_btn),
            "Pablo Hex section ({lang:?}) must show supplemental OCR retry button `{expected_btn}` when ru-RU only and offline failed, got: {texts:?}"
        );

        // Once both RU and EN are available (supplement Ready), banner MUST be completely hidden!
        {
            let mut s = app.shared.write_or_recover();
            s.ocr_languages = vec!["ru-RU".into(), "en-US".into()];
            s.ocr_native_languages = vec!["ru-RU".into()];
            s.ocr_builtin_supplement = true;
            s.ocr_builtin_status = crate::vision::BuiltinOcrStatus::Ready;
        }
        let texts_ready = collect_texts(&run(&ctx, &mut app, &mut frame));
        assert!(
            !texts_ready.iter().any(|t| t.contains("9.8 МБ") || t.contains("9.8 MB")),
            "Supplemental OCR banner ({lang:?}) must disappear once both RU and EN are available, got: {texts_ready:?}"
        );

        // Idle (not loaded yet) with Russian-only native WinRT also exposes the download button on Map & Pablo!
        {
            let mut s = app.shared.write_or_recover();
            s.ocr_languages = vec!["ru-RU".into()];
            s.ocr_native_languages = vec!["ru-RU".into()];
            s.ocr_builtin_supplement = false;
            s.ocr_builtin_status = crate::vision::BuiltinOcrStatus::Idle;
        }
        app.tab = Tab::Map;
        let _ = run(&ctx, &mut app, &mut frame);
        let map_idle_texts = collect_texts(&run(&ctx, &mut app, &mut frame));
        let expected_dl_btn = lang.t("Скачать RU+EN OCR (9.8 МБ)", "Download RU+EN OCR (9.8 MB)");
        assert!(
            map_idle_texts.iter().any(|t| t == expected_dl_btn),
            "Map page ({lang:?}) must expose `{expected_dl_btn}` when supplement is Idle on ru-RU only, got: {map_idle_texts:?}"
        );
    }

    // 2. Item 9: Automatic supplemental reload preserves active map recognition results in `ocr_status`,
    //    updates generic statuses cleanly, and Map page distinguishes WinRT native vs Built-in supplement!
    {
        let mut s = app.shared.write_or_recover();
        s.ocr_status = "OCR: найдена карта Coal Tower (Hens333)".into();
        crate::ui::workers::apply_ocr_init_state(
            &mut s,
            vec!["ru-RU".into()],
            vec!["ru-RU".into(), "en-US".into()],
            false,
            true,
            crate::vision::BuiltinOcrStatus::Ready,
        );
        assert_eq!(
            s.ocr_status, "OCR: найдена карта Coal Tower (Hens333)",
            "automatic supplemental reload must NEVER overwrite an active map recognition result"
        );
        assert_eq!(s.ocr_native_languages, vec!["ru-RU".to_string()]);
        assert_eq!(s.ocr_languages, vec!["ru-RU".to_string(), "en-US".to_string()]);
        assert!(s.ocr_builtin_supplement);
        assert!(!s.ocr_using_builtin);

        // Generic ready status updates to explicit native + supplement label.
        s.ocr_status = "Готов (WinRT OCR: ru-RU)".into();
        crate::ui::workers::apply_ocr_init_state(
            &mut s,
            vec!["ru-RU".into()],
            vec!["ru-RU".into(), "en-US".into()],
            false,
            true,
            crate::vision::BuiltinOcrStatus::Ready,
        );
        assert_eq!(s.ocr_status, "Готов (WinRT [ru-RU] + Встроенный [ru, en])");
        assert_eq!(
            crate::i18n::localize_status(&s.ocr_status, UiLang::En),
            "Ready (WinRT [ru-RU] + Built-in [ru, en])"
        );
    }

    app.tab = Tab::Map;
    for (lang, expected_badge) in [
        (UiLang::Ru, "WinRT [ru-RU] + Встроенный [ru, en]"),
        (UiLang::En, "WinRT [ru-RU] + Built-in [ru, en]"),
    ] {
        app.shared.write_or_recover().cfg.ui_lang = lang;
        let _ = run(&ctx, &mut app, &mut frame);
        let texts = collect_texts(&run(&ctx, &mut app, &mut frame));
        assert!(
            texts.iter().any(|t| t.contains(expected_badge)),
            "Map page ({lang:?}) must show `{expected_badge}`, got: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.matches(expected_badge).count() > 1),
            "Map page ({lang:?}) must NOT duplicate `{expected_badge}` twice on the same status line: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("Windows OCR: [ru-RU, en-US]")),
            "Map page ({lang:?}) must NOT misreport Built-in EN supplement as native Windows OCR: {texts:?}"
        );
    }

    // 3. `apply_builtin_ocr_status(Ready)` immediately reflects hybrid supplement without flicker
    //    AND preserves active map recognition status; real async `OcrJob::Reload` on the worker
    //    thread ALSO preserves active map recognition status!
    {
        let mut s = app.shared.write_or_recover();
        s.ocr_native_languages = vec!["ru-RU".into()];
        s.ocr_languages = vec!["ru-RU".into()];
        s.ocr_using_builtin = false;
        s.ocr_builtin_supplement = false;
        s.ocr_builtin_status = crate::vision::BuiltinOcrStatus::Downloading {
            done_bytes: 5_000_000,
            total_bytes: 10_000_000,
        };
        s.ocr_status = "OCR: найдена карта Midwich Elementary School (Hens333)".into();
        let gen_before = s.ocr_reload_gen;
        s.apply_builtin_ocr_status(crate::vision::BuiltinOcrStatus::Ready);
        assert_eq!(s.ocr_reload_gen, gen_before.wrapping_add(1));
        assert!(s.ocr_builtin_supplement);
        assert_eq!(s.ocr_native_languages, vec!["ru-RU".to_string()]);
        assert_eq!(s.ocr_languages, vec!["ru-RU".to_string(), "en-US".to_string()]);
        assert_eq!(
            s.ocr_status, "OCR: найдена карта Midwich Elementary School (Hens333)",
            "apply_builtin_ocr_status(Ready) must preserve active map result"
        );
    }
    {
        let worker_shared = Arc::clone(&app.shared);
        let reload_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reload_count_bg = Arc::clone(&reload_count);
        let tx = crate::ui::workers::spawn_ocr_worker_reloadable(
            Arc::clone(&worker_shared),
            ctx.clone(),
            move |shared, _ctx| {
                let n = reload_count_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                let mut s = shared.write_or_recover();
                crate::ui::workers::apply_ocr_init_state(
                    &mut s,
                    vec!["ru-RU".into()],
                    if n >= 2 {
                        vec!["ru-RU".into(), "en-US".into()]
                    } else {
                        vec!["ru-RU".into()]
                    },
                    false,
                    n >= 2,
                    if n >= 2 {
                        crate::vision::BuiltinOcrStatus::Ready
                    } else {
                        crate::vision::BuiltinOcrStatus::Idle
                    },
                );
                |_frame: &crate::capture::Frame, _mode: i32| Vec::new()
            },
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while reload_count.load(std::sync::atomic::Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(reload_count.load(std::sync::atomic::Ordering::SeqCst), 1);
        worker_shared.write_or_recover().ocr_status =
            "OCR: найдена карта Coal Tower (Hens333)".into();
        tx.send(crate::ui::workers::OcrJob::Reload).unwrap();
        let deadline2 = Instant::now() + Duration::from_secs(2);
        while reload_count.load(std::sync::atomic::Ordering::SeqCst) < 2 && Instant::now() < deadline2 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            reload_count.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "OcrJob::Reload must re-run recognizer initialization on the worker thread"
        );
        let s = worker_shared.read_or_recover();
        assert_eq!(
            s.ocr_status, "OCR: найдена карта Coal Tower (Hens333)",
            "async OcrJob::Reload must NEVER clobber active map recognition result"
        );
        assert!(s.ocr_builtin_supplement);
        assert_eq!(s.ocr_native_languages, vec!["ru-RU".to_string()]);
        assert_eq!(s.ocr_languages, vec!["ru-RU".to_string(), "en-US".to_string()]);
    }
}
