use super::super::*;
use super::quiet_graphite::make_test_app;

fn run_app(
    ctx: &egui::Context,
    app: &mut DbdSuiteApp,
    frame: &mut eframe::Frame,
    size: egui::Vec2,
    t: &mut f64,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    *t += 0.05;
    let mut input = egui::RawInput {
        time: Some(*t),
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
}

fn click_app(
    ctx: &egui::Context,
    app: &mut DbdSuiteApp,
    frame: &mut eframe::Frame,
    size: egui::Vec2,
    t: &mut f64,
    pt: egui::Pos2,
) -> egui::FullOutput {
    let _ = run_app(
        ctx,
        app,
        frame,
        size,
        t,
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
    run_app(
        ctx,
        app,
        frame,
        size,
        t,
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
}

fn collect_texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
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
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

fn find_text(out: &egui::FullOutput, needle: &str) -> Option<egui::Rect> {
    collect_texts(out)
        .into_iter()
        .rev()
        .find(|(t, _)| t == needle)
        .map(|(_, r)| r)
}

fn find_text_containing(out: &egui::FullOutput, sub: &str) -> Option<(String, egui::Rect)> {
    collect_texts(out)
        .into_iter()
        .rev()
        .find(|(t, _)| t.contains(sub))
}

#[test]
fn topbar_search_popup_handles_wrong_layout_and_live_keybinds_end_to_end() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.hotkeys.insert("c_toggle".into(), "Mouse4".into());
    let mut app = make_test_app(cfg, Tab::Bloodweb);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1080.0, 760.0);
    let mut t = 0.0;

    // 1. Wrong keyboard layout: "ghbwtk" finds "Прицел" and Enter navigates to StreakCrosshair!
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "ghbwtk".into();
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out_layout = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(
        find_text_containing(&out_layout, "Прицел").is_some(),
        "popup must display 'Прицел' when searching 'ghbwtk'"
    );
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tab, Tab::StreakCrosshair);

    // 2. Keybind search: "Ctrl+F5" shows 1v1 Timer + "Ctrl+F5" badge, Enter navigates to Timer1v1!
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "Ctrl+F5".into();
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out_hk = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(find_text_containing(&out_hk, "1v1 Таймер").is_some());
    assert!(
        find_text(&out_hk, "Ctrl+F5").is_some(),
        "keybind search popup row must render the matched 'Ctrl+F5' badge"
    );
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tab, Tab::Timer1v1);

    // 3. Rebound Mouse4 keybind is immediately searchable in current profile!
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "Mouse4".into();
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out_m4 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(find_text_containing(&out_m4, "Прицел").is_some());
    assert!(find_text(&out_m4, "Mouse4").is_some());
    app.dirty_cfg = false;
}

#[test]
fn settings_hotkey_conflict_warns_names_owner_allows_save_anyway_and_resets_individually() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::Graphite;
    cfg.ui_lang = UiLang::Ru;
    let mut app = make_test_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1060.0, 3400.0);
    let mut t = 0.0;

    // 1. Click-to-record "c_toggle" (default F10) and press F6 (used by t_toggle = 1v1 Timer):
    app.editing_hotkey = Some("c_toggle".into());
    app.hotkey_buf = "F10".into();
    app.hotkey_just_opened = false;
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::F6,
            physical_key: Some(egui::Key::F6),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    // Must stay open with conflict warning rather than silently overwriting!
    assert_eq!(app.editing_hotkey.as_deref(), Some("c_toggle"));
    assert_eq!(
        app.shared.read_or_recover().cfg.hotkey("c_toggle"),
        Some("F10"),
        "conflicting capture must warn before committing"
    );

    let out_warn = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let warn_line = find_text_containing(&out_warn, "уже используется")
        .expect("conflict warning banner must appear naming the conflicting action");
    assert!(
        warn_line.0.contains("1v1 Таймер: Показать / скрыть"),
        "warning must name the action holding F6, got {:?}",
        warn_line.0
    );

    // Clicking "Сохранить всё равно" saves the conflicting F6 binding anyway!
    let save_btn = find_text(&out_warn, "Сохранить всё равно")
        .expect("'Save Anyway' button must be visible on conflict");
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, save_btn.center());
    assert!(app.editing_hotkey.is_none());
    assert_eq!(
        app.shared.read_or_recover().cfg.hotkey("c_toggle"),
        Some("F6"),
        "user must be allowed to save a conflicting keybind"
    );

    // Verify conflict indicator appears on saved duplicate row, and feature search for F6 finds BOTH!
    let out_saved = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(
        find_text(&out_saved, "⚠ F6").is_some(),
        "saved conflicting keybinds must show amber warning indicator"
    );
    {
        let s = app.shared.read_or_recover();
        let hits = search_features_with_config("F6", UiLang::Ru, &s.cfg);
        let ids: Vec<&str> = hits.iter().take(2).map(|r| r.entry.id).collect();
        assert!(
            ids.contains(&"timer_1v1") && ids.contains(&"crosshair"),
            "searching F6 after saving duplicate must find both 1v1 Timer and Crosshair, got {ids:?}"
        );
    }

    // 2. Manual entry mode: typing "Ctrl+F5" warns about t_pause while keeping OK enabled!
    app.editing_hotkey = Some("c_toggle".into());
    app.hotkey_buf = "Ctrl+F5".into();
    app.hotkey_just_opened = false;
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("hk_manual_type_mode"), true));
    let out_manual = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let manual_warn = find_text_containing(&out_manual, "уже используется")
        .expect("manual hotkey entry must also display conflict warning");
    assert!(manual_warn.0.contains("Пауза"));
    let ok_btn = find_text(&out_manual, "OK").expect("OK button must remain clickable on conflict");
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, ok_btn.center());
    assert_eq!(
        app.shared.read_or_recover().cfg.hotkey("c_toggle"),
        Some("Ctrl+F5"),
        "manual OK must still allow saving conflicting keybind"
    );
    app.dirty_cfg = false;
}

#[test]
fn hud_editor_ctrl_z_undoes_sequential_widget_moves_respects_profiles_and_text_focus() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    let mut app = make_test_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1080.0, 720.0);
    let mut t = 0.0;

    // Enter HUD Editor and perform 3 sequential widget moves.
    {
        let mut s = app.shared.write_or_recover();
        s.layout_studio_mode = true;
        assert!(s.apply_overlay_moves(&[(OverlayId::Map, 300, 200)]));
        assert!(s.apply_overlay_moves(&[(OverlayId::Map, 450, 260)]));
        assert!(s.apply_overlay_moves(&[(OverlayId::Timer, 600, 90)]));
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (450, 260, 0));
        assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (600, 90));
    }

    let out_banner = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(
        find_text(&out_banner, "↩ Ctrl+Z").is_some(),
        "HUD Editor banner must surface '↩ Ctrl+Z' button when move undo history exists"
    );

    // While topbar search is open, Ctrl+Z must NOT hijack undo!
    app.topbar_tools.open_search();
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: Some(egui::Key::Z),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    assert_eq!(
        (
            app.shared.read_or_recover().cfg.timer.x,
            app.shared.read_or_recover().cfg.timer.y
        ),
        (600, 90),
        "Ctrl+Z must not fire while search popup is open"
    );
    // Dismiss search via Escape (real user flow that closes popup and surrenders TextEdit focus).
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(!app.topbar_tools.search_open);
    assert!(!ctx.wants_keyboard_input());

    // 1st Ctrl+Z (EN Key::Z): undoes Timer move, keeps Map at (450, 260).
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: Some(egui::Key::Z),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (-1, -1));
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (450, 260, 0));
    }

    // 2nd Ctrl+Z (RU layout physical_key = Some(Key::Z), logical key != Z): undoes 2nd Map move!
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Questionmark,
            physical_key: Some(egui::Key::Z),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (300, 200, 0));
    }

    // Profile isolation: switching to PublicKiller hides PublicSurvivor's move undo stack.
    app.apply_profile_action(&ctx, ModeProfileId::PublicKiller);
    assert!(
        !app.shared.read_or_recover().has_hud_move_undo(),
        "move undo history must be isolated per mode profile"
    );
    app.apply_profile_action(&ctx, ModeProfileId::PublicSurvivor);
    assert!(app.shared.read_or_recover().has_hud_move_undo());

    // 3rd Ctrl+Z via clicking banner "↩ Ctrl+Z" button: restores Map back to default preset 1!
    let out_btn = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let undo_btn = find_text(&out_btn, "↩ Ctrl+Z").expect("banner Ctrl+Z button");
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, undo_btn.center());
    {
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.map_corner_preset, 1, "final undo must restore Map corner preset 1");
        assert!(!s.has_hud_move_undo());
    }
    app.dirty_cfg = false;
}

#[test]
fn last_active_tab_persists_handles_legacy_configs_theme_isolation_and_update_override() {
    // 1. Round-trip every Tab variant through as_key / from_key.
    for tab in [
        Tab::Bloodweb,
        Tab::Timer1v1,
        Tab::Map,
        Tab::Ds,
        Tab::TeammatePerks,
        Tab::Swf,
        Tab::StreakCrosshair,
        Tab::Pablo,
        Tab::Settings,
        Tab::EventTimers,
        Tab::SpinWheels,
        Tab::WinLoss,
        Tab::Scoreboard,
        Tab::Scrims,
        Tab::Tournament,
        Tab::Broadcast,
        Tab::EventCountdown,
        Tab::Ladder,
    ] {
        assert_eq!(Tab::from_key(tab.as_key()), Some(tab));
    }

    // 2. Legacy config without `last_tab` field defaults cleanly to Bloodweb.
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("settings.json");
    std::fs::write(&cfg_path, r#"{"ui_lang":"ru","hud_scale_pct":90}"#).unwrap();
    let legacy = Config::load_from(&cfg_path);
    assert_eq!(Tab::resolve_for_startup(&legacy, false), Tab::Bloodweb);

    // 3. Unknown future `last_tab` value falls back safely to Bloodweb.
    let mut future_cfg = Config::default();
    future_cfg.last_tab = "future_v9_tab".into();
    assert_eq!(Tab::resolve_for_startup(&future_cfg, false), Tab::Bloodweb);

    // 4. OverlayTools-exclusive tab restores under OverlayTools, clamps to Timer1v1 under other themes.
    let mut ot_cfg = Config::default();
    ot_cfg.last_tab = Tab::Ladder.as_key().into();
    ot_cfg.ui_theme = UiTheme::OverlayTools;
    assert_eq!(Tab::resolve_for_startup(&ot_cfg, false), Tab::Ladder);
    ot_cfg.ui_theme = UiTheme::QuietGraphite;
    assert_eq!(Tab::resolve_for_startup(&ot_cfg, false), Tab::Timer1v1);

    // 5. Post-update startup still opens Settings so user sees update confirmation banner.
    ot_cfg.ui_theme = UiTheme::OverlayTools;
    assert_eq!(Tab::resolve_for_startup(&ot_cfg, true), Tab::Settings);

    // 6. select_tab persists `last_tab` cleanly without needlessly flagging `overlays_dirty`!
    let ctx = egui::Context::default();
    let mut app = make_test_app(Config::default(), Tab::Bloodweb);
    app.shared.write_or_recover().overlays_dirty = false;
    app.select_tab(&ctx, Tab::Pablo, false);
    assert_eq!(app.tab, Tab::Pablo);
    assert!(app.dirty_cfg, "tab switch must schedule debounced config save");
    {
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.last_tab, "pablo");
        assert!(
            !s.overlays_dirty,
            "switching UI tabs must not needlessly mark overlays dirty"
        );
        s.cfg.save_to(&cfg_path).unwrap();
    }
    let reloaded = Config::load_from(&cfg_path);
    assert_eq!(Tab::resolve_for_startup(&reloaded, false), Tab::Pablo);
    app.dirty_cfg = false;
}

#[test]
fn settings_slider_exact_input_and_per_setting_reset_interact_cleanly() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.hud_scale_pct = 90;
    let mut app = make_test_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1060.0, 2200.0);
    let mut t = 0.0;

    // Render Settings page: find "90%" readout next to DBD HUD Scale slider.
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out0 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let hud_lbl = find_text(&out0, "Масштаб HUD в DBD").expect("HUD scale label");
    let hud_pill = collect_texts(&out0)
        .into_iter()
        .find(|(txt, r)| txt == "90%" && (r.center().y - hud_lbl.center().y).abs() < 26.0)
        .expect("90% HUD scale slider pill")
        .1;

    // Double-click "90%" pill -> type "82" -> Enter -> cfg.hud_scale_pct becomes 82!
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, hud_pill.center());
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, hud_pill.center());
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Text("82".into())],
    );
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.shared.read_or_recover().cfg.hud_scale_pct, 82);

    // Next frame renders "82%" and the per-setting ↺ reset button sits just left of the 160px slider track.
    let out_82 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let pill_82 = collect_texts(&out_82)
        .into_iter()
        .find(|(txt, r)| txt == "82%" && (r.center().y - hud_lbl.center().y).abs() < 26.0)
        .expect("82% HUD scale pill")
        .1;
    // Reset button is left of the 160px track + 8px gap + 58px value pill.
    let approx_reset_pt = egui::pos2(pill_82.center().x - 29.0 - 8.0 - 160.0 - 18.0, pill_82.center().y);
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::PointerMoved(approx_reset_pt)],
    );
    t += 0.4;
    let out_tip = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::PointerMoved(approx_reset_pt)],
    );
    assert!(
        find_text_containing(&out_tip, "100%").is_some(),
        "hovering per-setting ↺ button must show default value '100%'"
    );
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, approx_reset_pt);
    assert_eq!(
        app.shared.read_or_recover().cfg.hud_scale_pct,
        100,
        "clicking per-setting ↺ on HUD Scale must restore default 100%"
    );
    app.dirty_cfg = false;
}

#[test]
fn ot_event_timer_hotkey_conflict_warns_allows_save_anyway_and_compact_banner_fits_860w() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::OverlayTools);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::OverlayTools;
    cfg.ui_lang = UiLang::En;
    let mut app = make_test_app(cfg, Tab::EventTimers);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1080.0, 2600.0);
    let mut t = 0.0;

    // 1. Recording F6 (already used by 1v1 Timer) on Builtin HookStage timer shows conflict warning & allows Save Anyway!
    let hook_key = format!("ot_et_b:{}", crate::overlay_tools::BuiltinEventTimerId::HookStage.key());
    app.editing_hotkey = Some(hook_key.clone());
    app.hotkey_just_opened = false;
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::F6,
            physical_key: Some(egui::Key::F6),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let out_warn = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let warn = find_text_containing(&out_warn, "is already used by")
        .expect("OT Event Timer hotkey conflict warning must persist across frames");
    assert!(
        warn.0.contains("1v1 Timer"),
        "OT conflict warning must name the 1v1 Timer owner, got {:?}",
        warn.0
    );
    let save_btn = find_text(&out_warn, "Save Anyway").expect("OT Save Anyway button");
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, save_btn.center());
    assert!(app.editing_hotkey.is_none());
    assert_eq!(
        app.shared
            .read_or_recover()
            .cfg
            .ot_suite
            .event_timers
            .builtins
            .get(crate::overlay_tools::BuiltinEventTimerId::HookStage.key())
            .map(|s| s.hotkey.as_str()),
        Some("F6"),
        "OT Event Timer Save Anyway must commit conflicting F6 bind"
    );

    // 2. Compact 860w HUD Editor banner with '↩ Ctrl+Z' active must NOT collide in RU or EN!
    let compact_size = egui::vec2(860.0, 580.0);
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::Graphite;
        s.layout_studio_mode = true;
        s.apply_overlay_moves(&[(OverlayId::Map, 300, 200)]);
    }
    app.tab = Tab::Map;
    for lang in [UiLang::Ru, UiLang::En] {
        app.shared.write_or_recover().cfg.ui_lang = lang;
        let _ = run_app(&ctx, &mut app, &mut frame, compact_size, &mut t, vec![]);
        let out = run_app(&ctx, &mut app, &mut frame, compact_size, &mut t, vec![]);
        let banner = find_text_containing(&out, "Alt")
            .expect("860w HUD Editor banner must mention Alt")
            .1;
        let undo_btn = find_text(&out, "↩ Ctrl+Z").expect("860w ↩ Ctrl+Z button");
        let reset_btn = find_text(&out, lang.t("По умолчанию", "Reset Positions"))
            .expect("860w Reset Positions button");
        let done_btn = find_text(&out, lang.t("Готово", "Done")).expect("860w Done button");
        assert!(
            banner.right() + 4.0 < undo_btn.left()
                && undo_btn.right() + 4.0 < reset_btn.left()
                && reset_btn.right() + 4.0 < done_btn.left()
                && done_btn.right() <= compact_size.x - 10.0,
            "860w HUD Editor banner collided with ↩ Ctrl+Z ({lang:?}): banner={banner:?}, undo={undo_btn:?}, reset={reset_btn:?}, done={done_btn:?}"
        );
    }
    app.dirty_cfg = false;
}

#[test]
fn hud_editor_ctrl_z_preserves_chronological_order_across_moves_and_reset_all() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    let mut app = make_test_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(860.0, 580.0);
    let mut t = 0.0;

    {
        let mut s = app.shared.write_or_recover();
        s.layout_studio_mode = true;
        assert!(s.apply_overlay_moves(&[(OverlayId::Map, 300, 200)]));
        assert!(s.apply_overlay_moves(&[(OverlayId::Map, 450, 260)]));
    }
    // Reset All via real confirmation flow!
    app.request_position_reset(PendingPositionReset::All, UiLang::Ru);
    assert!(app.confirm_position_reset(&ctx, UiLang::Ru));
    assert_eq!(app.shared.read_or_recover().cfg.map_corner_preset, 1);

    // At 860w right after Reset All, banner must NOT show both "↩ Вернуть раскладку" AND "↩ Ctrl+Z".
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out_post_reset = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    assert!(find_text(&out_post_reset, "↩ Вернуть раскладку").is_some());
    assert!(
        find_text(&out_post_reset, "↩ Ctrl+Z").is_none(),
        "banner must not duplicate undo buttons after Reset All"
    );

    let send_ctrl_z = |ctx: &egui::Context,
                       app: &mut DbdSuiteApp,
                       frame: &mut eframe::Frame,
                       t: &mut f64| {
        let _ = run_app(
            ctx,
            app,
            frame,
            size,
            t,
            vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: Some(egui::Key::Z),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
        );
    };

    // 1st Ctrl+Z must undo Reset All -> restores Move 2 (450, 260), NOT Move 1!
    send_ctrl_z(&ctx, &mut app, &mut frame, &mut t);
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (450, 260, 0));
    }
    assert!(
        !app.has_undo_positions_for_active_profile(),
        "undoing the Reset All via Ctrl+Z must keep TopbarToolsState undo stack synchronized"
    );

    // 2nd Ctrl+Z undoes Move 2 -> restores Move 1 (300, 200).
    send_ctrl_z(&ctx, &mut app, &mut frame, &mut t);
    {
        let s = app.shared.read_or_recover();
        assert_eq!((s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset), (300, 200, 0));
    }

    // 3rd Ctrl+Z undoes Move 1 -> restores default preset 1.
    send_ctrl_z(&ctx, &mut app, &mut frame, &mut t);
    {
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.map_corner_preset, 1);
        assert!(!s.has_hud_move_undo());
    }
    app.dirty_cfg = false;
}

#[test]
fn topbar_search_popup_multi_bind_and_ot_conflict_text_focus_safety() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::OverlayTools);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::OverlayTools;
    cfg.ui_lang = UiLang::Ru;
    let cid = cfg
        .ot_suite
        .event_timers
        .add_custom("My Custom".into(), 30, [200, 120, 250], "DONE".into());
    let mut app = make_test_app(cfg, Tab::EventTimers);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1080.0, 2200.0);
    let mut t = 0.0;

    // 1. Topbar search "Ctrl+Alt" renders 4 separate Streak badges cleanly without overlapping titles!
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "Ctrl+Alt".into();
    let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let out_ca = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    for badge in ["Ctrl+Alt+Up", "Ctrl+Alt+Down", "Ctrl+Alt+Left", "Ctrl+Alt+S"] {
        let br = find_text(&out_ca, badge)
            .unwrap_or_else(|| panic!("expected individual badge {badge:?} in Ctrl+Alt popup"));
        assert!(
            br.width() < 150.0,
            "hotkey badge {badge:?} must stay compact, got width {}",
            br.width()
        );
    }
    app.topbar_tools.close_all();

    // 2. OT custom timer conflict: pressing Enter while a TextEdit has focus MUST NOT commit conflict!
    let custom_key = format!("ot_et_c:{cid}");
    app.editing_hotkey = Some(custom_key.clone());
    app.hotkey_just_opened = false;
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::F6,
            physical_key: Some(egui::Key::F6),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let out_ot = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
    let name_r = find_text(&out_ot, "My Custom").expect("custom timer name text edit");
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, name_r.center());
    assert!(ctx.wants_keyboard_input(), "custom timer name TextEdit must have focus");
    let _ = run_app(
        &ctx,
        &mut app,
        &mut frame,
        size,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.shared
            .read_or_recover()
            .cfg
            .ot_suite
            .event_timers
            .custom
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.hotkey.as_str()),
        Some(""),
        "pressing Enter inside a TextEdit must NOT commit a pending OT hotkey conflict"
    );

    // Deleting the custom timer clears both editing_hotkey and pending conflict temp data!
    let del_r = collect_texts(&out_ot)
        .into_iter()
        .find(|(txt, r)| txt == "×" && (r.center().y - name_r.center().y).abs() < 20.0)
        .expect("custom timer delete button")
        .1;
    let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, del_r.center());
    assert!(app.editing_hotkey.is_none());
    assert!(ctx
        .data(|d| d.get_temp::<(String, String)>(egui::Id::new("ot_hk_pending_conflict")))
        .is_none());
    app.dirty_cfg = false;
}

#[test]
fn astra_max_qol8_regressions_all_8_fixes() {
    use crate::capture::MonitorSnap;
    use crate::overlay::placement::{
        overlay_size_signature, reconcile_recorded_clipped_placements,
        recover_offscreen_overlay_positions, PlacementStatus, RecordedPlacement,
    };

    let mon_1080 = vec![MonitorSnap {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        dpi_x: 96,
        primary: true,
    }];
    let mon_720 = vec![MonitorSnap {
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
        dpi_x: 96,
        primary: true,
    }];

    // #1: Ctrl+Z restores ONLY the dragged widget & validates against current monitor topology
    //     without reversing off-screen recovery on unrelated widgets!
    {
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.map_corner_preset = 0;
        cfg.map.x = 2200; // secondary monitor
        cfg.map.y = 200;
        cfg.timer.x = 100;
        cfg.timer.y = 100;
        let app = make_test_app(cfg, Tab::Bloodweb);
        {
            let mut s = app.shared.write_or_recover();
            assert!(s.apply_overlay_moves(&[(OverlayId::Timer, 450, 120)]));
            // Disconnect secondary monitor -> Map is automatically recovered onto primary 1920x1080.
            let moved = recover_offscreen_overlay_positions(&mut s.cfg, &mon_1080, (0, 0, 1920, 1080));
            assert_eq!(moved, 1);
            let recovered_map = (s.cfg.map.x, s.cfg.map.y);
            assert!(recovered_map.0 < 1920);
            // Ctrl+Z undoes ONLY Timer -> Map stays recovered on primary monitor!
            assert!(s
                .undo_last_position_action_with_monitors(&mon_1080, (0, 0, 1920, 1080))
                .is_some());
            assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (100, 100));
            assert_eq!(
                (s.cfg.map.x, s.cfg.map.y),
                recovered_map,
                "Ctrl+Z on Timer must NEVER revert Map back to disconnected monitor"
            );
        }
    }

    // #2: Undoing a Reset while DBD has focus pops the single shared undo stack cleanly -> zero stale entry!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.active_profile = Some(ModeProfileId::PublicSurvivor);
        let mut app = make_test_app(cfg, Tab::Bloodweb);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 680.0);
        let mut t = 0.0;
        {
            let mut s = app.shared.write_or_recover();
            s.layout_studio_mode = true;
            assert!(s.apply_overlay_moves(&[(OverlayId::Timer, 360, 140)]));
        }
        app.request_position_reset(PendingPositionReset::All, UiLang::Ru);
        assert!(app.confirm_position_reset(&ctx, UiLang::Ru));
        // Simulate 2x Ctrl+Z while DBD is focused (uses SharedRuntime directly).
        {
            let mut s = app.shared.write_or_recover();
            assert!(s.undo_last_position_action().is_some()); // undoes Reset -> Timer=(360,140)
            assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (360, 140));
            assert!(s.undo_last_position_action().is_some()); // undoes Move -> Timer=(-1,-1)
            assert_eq!((s.cfg.timer.x, s.cfg.timer.y), (-1, -1));
        }
        assert!(
            !app.has_undo_positions_for_active_profile(),
            "Reset undo must be popped when undone via DBD-focused Ctrl+Z"
        );
        // Pressing Ctrl+Z again in Settings window must be a clean no-op!
        let _ = run_app(
            &ctx,
            &mut app,
            &mut frame,
            size,
            &mut t,
            vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: Some(egui::Key::Z),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
        );
        assert_eq!((app.shared.read_or_recover().cfg.timer.x, app.shared.read_or_recover().cfg.timer.y), (-1, -1));
        app.dirty_cfg = false;
    }

    // #3: Severely clipped Map (320x348 at (1180, 650) on 1280x720) is reconciled as soon as live rendered dims arrive!
    {
        let mut cfg = Config::default();
        cfg.map_corner_preset = 0;
        cfg.map.x = 1180;
        cfg.map.y = 650;
        let sig = overlay_size_signature(&cfg, OverlayId::Map);
        let rec = vec![RecordedPlacement {
            id: OverlayId::Map,
            status: PlacementStatus::RecoveredFromOffScreen,
            saved_xy: (1180, 650),
            resolved_xy: (960, 372),
            size: (320, 348),
            size_sig: sig,
        }];
        let moved = reconcile_recorded_clipped_placements(&mut cfg, &mon_720, (0, 0, 1280, 720), &rec);
        assert_eq!(moved, 1);
        assert!(cfg.map.x + 320 <= 1280 && cfg.map.y + 348 <= 720);
    }

    // #4 & #5: Individual hotkey reset warns on conflict; manual hotkey typing "0" + Enter in same frame commits "F10"!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_lang = UiLang::Ru;
        cfg.hotkeys.insert("t_toggle".into(), "F7".into());
        cfg.hotkeys.insert("c_toggle".into(), "F6".into());
        let mut app = make_test_app(cfg, Tab::Settings);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 3400.0);
        let mut t = 0.0;

        // #4: Click ↺ on t_toggle (default F6, now held by c_toggle) -> MUST show conflict banner, NOT silently assign!
        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let t_toggle_row = find_text(&out, "F7").expect("t_toggle F7 button");
        // right_to_left row: 76px bind button is rightmost, 22px ↺ button sits immediately to its left.
        let reset_pt = egui::pos2(t_toggle_row.center().x - 56.0, t_toggle_row.center().y);
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, reset_pt);
        assert_eq!(app.editing_hotkey.as_deref(), Some("t_toggle"));
        assert_eq!(
            app.shared.read_or_recover().cfg.hotkey("t_toggle"),
            Some("F7"),
            "conflicting hotkey ↺ reset must confirm before overwriting"
        );
        let out_conf = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text_containing(&out_conf, "уже используется").is_some());
        let save_anyway = find_text(&out_conf, "Сохранить всё равно").expect("Save Anyway on reset conflict");
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, save_anyway.center());
        assert_eq!(app.shared.read_or_recover().cfg.hotkey("t_toggle"), Some("F6"));

        // #5: Manual mode with "F1" + typing "0" + Enter in the SAME frame commits "F10", NOT "F1"!
        app.editing_hotkey = Some("c_toggle".into());
        app.hotkey_buf = "F1".into();
        app.hotkey_just_opened = true;
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("hk_manual_type_mode"), true));
        let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let _ = run_app(
            &ctx,
            &mut app,
            &mut frame,
            size,
            &mut t,
            vec![
                egui::Event::Text("0".into()),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            app.shared.read_or_recover().cfg.hotkey("c_toggle"),
            Some("F10"),
            "same-frame text input + Enter in manual hotkey entry must commit updated buffer"
        );
        app.dirty_cfg = false;
    }

    // #6: Teammate Perks Row layout is removed and resetting Icon Size ↺ preserves custom HUD coordinates!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.tp_size_mode = 2;
        cfg.teammate_perks.x = 310;
        cfg.teammate_perks.y = 260;
        let mut app = make_test_app(cfg, Tab::TeammatePerks);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 900.0);
        let mut t = 0.0;
        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text(&out, "В ряд (4 перка)").is_none(), "Row layout segment must be removed");
        let med_seg = find_text(&out, "Средний").expect("Medium icon size segment");
        // setting_row uses right_to_left: segmented control is rightmost, ↺ sits immediately to its left.
        let reset_pt = egui::pos2(med_seg.left() - 26.0, med_seg.center().y);
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, reset_pt);
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.tp_size_mode, 1, "Icon Size ↺ must reset to Large (1)");
        assert_eq!(
            (s.cfg.teammate_perks.x, s.cfg.teammate_perks.y),
            (310, 260),
            "Resetting Teammate Perks Icon Size must preserve custom HUD coordinates"
        );
        drop(s);
        app.dirty_cfg = false;
    }

    // #7: Resetting Auto Score switch preserves custom threshold (40s)!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.auto_score_enabled = false;
        cfg.auto_score_threshold_sec = 40;
        let mut app = make_test_app(cfg, Tab::Timer1v1);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 900.0);
        let mut t = 0.0;
        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let lbl_r = find_text(&out, "Авто-подсчёт очков").expect("Auto Scoring row");
        // In right-to-left row, switch is rightmost, ↺ is immediately to its left.
        let reset_pt = egui::pos2(size.x - 102.0, lbl_r.center().y);
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, reset_pt);
        let s = app.shared.read_or_recover();
        assert!(s.cfg.auto_score_enabled, "Auto Score switch ↺ must re-enable auto scoring");
        assert_eq!(
            s.cfg.auto_score_threshold_sec, 40,
            "Resetting Auto Score switch must preserve custom 40s threshold"
        );
        drop(s);
        app.dirty_cfg = false;
    }

    // #8: OverlayTools Event Timer keybind has conditional ↺ reset button!
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::OverlayTools);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::OverlayTools;
        cfg.ui_lang = UiLang::Ru;
        let cid = cfg
            .ot_suite
            .event_timers
            .add_custom("ResetBind".into(), 30, [200, 120, 250], "DONE".into());
        cfg.ot_suite
            .event_timers
            .custom
            .iter_mut()
            .find(|c| c.id == cid)
            .unwrap()
            .hotkey = "F7".into();
        let mut app = make_test_app(cfg, Tab::EventTimers);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1080.0, 2200.0);
        let mut t = 0.0;
        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let hk_r = find_text(&out, "F7").expect("custom timer F7 bind button");
        // In right_to_left row: 94px bind button is drawn, then 22px ↺ immediately to its left.
        let reset_pt = egui::pos2(hk_r.center().x - 64.0, hk_r.center().y);
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, reset_pt);
        assert_eq!(
            app.shared
                .read_or_recover()
                .cfg
                .ot_suite
                .event_timers
                .custom
                .iter()
                .find(|c| c.id == cid)
                .map(|c| c.hotkey.as_str()),
            Some(""),
            "OT Event Timer keybind ↺ must reset hotkey back to unbound default"
        );
        app.dirty_cfg = false;
    }
}
