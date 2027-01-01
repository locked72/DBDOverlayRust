use super::super::*;
use super::quiet_graphite::{make_test_app, EguiSoftwareRaster};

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
    ] {
        assert_eq!(Tab::from_key(tab.as_key()), Some(tab));
    }

    // 2. Legacy config without `last_tab` field defaults cleanly to Bloodweb.
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("settings.json");
    std::fs::write(&cfg_path, r#"{"ui_lang":"ru","hud_scale_pct":90}"#).unwrap();
    let legacy = Config::load_from(&cfg_path);
    assert_eq!(Tab::resolve_for_startup(&legacy, false), Tab::Bloodweb);

    // 3. Unknown future or removed legacy `last_tab` values fall back safely to Bloodweb.
    for stale_key in [
        "future_v9_tab",
        "event_timers",
        "spin_wheels",
        "win_loss",
        "scoreboard",
        "scrims",
        "tournament",
        "broadcast",
        "event_countdown",
        "ladder",
    ] {
        let mut stale_cfg = Config::default();
        stale_cfg.last_tab = stale_key.into();
        assert_eq!(Tab::resolve_for_startup(&stale_cfg, false), Tab::Bloodweb);
    }

    // 4. Post-update startup still opens Settings so user sees update confirmation banner.
    let mut upd_cfg = Config::default();
    upd_cfg.last_tab = Tab::Map.as_key().into();
    assert_eq!(Tab::resolve_for_startup(&upd_cfg, true), Tab::Settings);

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
fn compact_hud_editor_banner_with_ctrl_z_fits_860w() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::Graphite;
    cfg.ui_lang = UiLang::En;
    let mut app = make_test_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();
    let mut t = 0.0;

    // Compact 860w HUD Editor banner with '↩ Ctrl+Z' active must NOT collide in RU or EN!
    let compact_size = egui::vec2(860.0, 580.0);
    {
        let mut s = app.shared.write_or_recover();
        s.layout_studio_mode = true;
        s.apply_overlay_moves(&[(OverlayId::Map, 300, 200)]);
    }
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
fn topbar_search_popup_multi_bind_renders_compact_badges() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::Graphite;
    cfg.ui_lang = UiLang::Ru;
    let mut app = make_test_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1080.0, 900.0);
    let mut t = 0.0;

    // Topbar search "Ctrl+Alt" renders 4 separate Streak badges cleanly without overlapping titles!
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
}

#[test]
fn ui_simplification_map_workspace_creator_picker_and_disclosures() {
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/ui-simplify");
    let _ = std::fs::create_dir_all(&qa_dir);

    for (theme, slug, clear_rgb) in [
        (UiTheme::Graphite, "google_ui", [17, 19, 24]),
        (UiTheme::LiquidGlass, "liquid_glass", [14, 18, 28]),
        (UiTheme::QuietGraphite, "quiet_graphite", [22, 23, 25]),
    ] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = theme;
        cfg.ui_lang = UiLang::Ru;
        cfg.map.enabled = true;
        cfg.map_hidden = false;
        let mut app = make_test_app(cfg, Tab::Map);
        let mut frame = eframe::Frame::_new_kittest();
        let mut raster = EguiSoftwareRaster::new();
        let mut t = 0.0;
        let size_1200 = egui::vec2(1200.0, 760.0);

        // Settle initial frames & save 1200x760 + 860x580 Map screenshots (top of page) before clicks.
        let mut out = egui::FullOutput::default();
        for _ in 0..8 {
            out = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
            raster.apply_textures(&out.textures_delta);
        }
        let prims = ctx.tessellate(out.shapes.clone(), 1.0);
        raster
            .render_primitives(1200, 760, clear_rgb, &prims)
            .save(qa_dir.join(format!("{slug}_1200_map.png")))
            .expect("save map PNG");

        let size_860 = egui::vec2(860.0, 580.0);
        let mut out860 = egui::FullOutput::default();
        for _ in 0..4 {
            out860 = run_app(&ctx, &mut app, &mut frame, size_860, &mut t, vec![]);
            raster.apply_textures(&out860.textures_delta);
        }
        let prims860 = ctx.tessellate(out860.shapes.clone(), 1.0);
        raster
            .render_primitives(860, 580, clear_rgb, &prims860)
            .save(qa_dir.join(format!("{slug}_860_map.png")))
            .expect("save 860 map PNG");

        // Re-settle at 1200x760 for interactive assertions.
        for _ in 0..2 {
            out = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
            raster.apply_textures(&out.textures_delta);
        }

        // Primary Map controls + Map Picker + Live Preview + Rotate must sit above the fold,
        // with NO duplicate Hide/Show button while map is enabled and visible.
        let picker_r = find_text(&out, "Выбор карты").expect("Map picker heading above fold");
        let rotate_r = find_text(&out, "Поворот").expect("Live rotation control above fold");
        assert!(
            picker_r.top() < 320.0 && rotate_r.bottom() < 760.0,
            "{theme:?}: Map Picker & Rotation must be visible above the fold (picker={picker_r:?}, rotate={rotate_r:?})"
        );
        assert!(
            find_text(&out, "Скрыть карту").is_none(),
            "{theme:?}: redundant 'Скрыть карту' button must not duplicate top toggle"
        );
        assert!(
            find_text(&out, "Считать сейчас (Ctrl+F8)").is_some(),
            "{theme:?}: Detect Now button must be accessible in top control strip"
        );
        assert!(
            find_text(&out, "Обновить список с GitHub").is_none(),
            "{theme:?}: rare GitHub refresh button must stay out of top strip"
        );

        // Creator ComboBox switches creator without overflowing into chip rows.
        let (creator_lbl, creator_r) = find_text_containing(&out, "Hens333 (")
            .expect("Creator dropdown must display active creator and count");
        assert!(
            creator_r.bottom() < picker_r.bottom() + 20.0,
            "{theme:?}: Creator ComboBox should stay aligned in the Map Picker header ({creator_lbl:?})"
        );
        let out_popup = click_app(&ctx, &mut app, &mut frame, size_1200, &mut t, creator_r.center());
        raster.apply_textures(&out_popup.textures_delta);
        if let Some((_, other_r)) = find_text_containing(&out_popup, "EagerFace (") {
            let out_sel = click_app(&ctx, &mut app, &mut frame, size_1200, &mut t, other_r.center());
            raster.apply_textures(&out_sel.textures_delta);
            assert_eq!(
                app.shared.read_or_recover().cfg.map_creator,
                "EagerFace",
                "{theme:?}: selecting creator in dropdown must switch active creator"
            );
        }

        // Inline rotation control updates rotation live.
        let rot90 = find_text(&out, "90°").expect("90° rotation segment");
        let out_rot = click_app(&ctx, &mut app, &mut frame, size_1200, &mut t, rot90.center());
        raster.apply_textures(&out_rot.textures_delta);
        assert_eq!(app.shared.read_or_recover().cfg.map_rotation, 90);

        // Tall viewport to test disclosures & Feature Search auto-expansion cleanly.
        let size_tall = egui::vec2(1060.0, 2200.0);
        let out_tall = run_app(&ctx, &mut app, &mut frame, size_tall, &mut t, vec![]);
        raster.apply_textures(&out_tall.textures_delta);
        assert!(
            find_text(&out_tall, "Определять карту по Tab").is_none(),
            "{theme:?}: advanced OCR fine-tuning should start collapsed"
        );
        let adv_hdr = find_text(&out_tall, "Тонкая настройка автодетекта и OCR")
            .expect("OCR fine-tuning disclosure header");
        let out_click = click_app(&ctx, &mut app, &mut frame, size_tall, &mut t, adv_hdr.center());
        raster.apply_textures(&out_click.textures_delta);
        let out_adv = run_app(&ctx, &mut app, &mut frame, size_tall, &mut t, vec![]);
        raster.apply_textures(&out_adv.textures_delta);
        assert!(
            find_text(&out_adv, "Определять карту по Tab").is_some(),
            "{theme:?}: clicking OCR fine-tuning disclosure must reveal Tab verification toggle"
        );

        // Feature Search jump to "map_creators" auto-expands Custom Folder & Creator Filter!
        assert!(find_text(&out_adv, "Своя локальная папка схем (Custom)").is_none());
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "map_creators"));
        let out_jump = run_app(&ctx, &mut app, &mut frame, size_tall, &mut t, vec![]);
        raster.apply_textures(&out_jump.textures_delta);
        assert!(
            find_text(&out_jump, "Своя локальная папка схем (Custom)").is_some(),
            "{theme:?}: Feature Search jump to 'map_creators' must auto-expand custom folder disclosure"
        );

        // Capture clean 1200x760 SWF, Streak & Settings screenshots using the same loaded app
        // (avoids redundant disk catalog loads while keeping glyph deltas complete via fresh ctx+raster).
        let base_map_creator = app.shared.read_or_recover().cfg.map_creator.clone();
        for (tab, tab_slug) in [
            (Tab::Swf, "swf"),
            (Tab::StreakCrosshair, "streak"),
            (Tab::Settings, "settings"),
        ] {
            let tab_ctx = egui::Context::default();
            configure_theme(&tab_ctx, theme);
            app.tab = tab;
            app.map_preview_tex = None;
            let mut tab_raster = EguiSoftwareRaster::new();
            let mut tab_t = 0.0;
            let mut tab_out = egui::FullOutput::default();
            for _ in 0..8 {
                tab_out = run_app(&tab_ctx, &mut app, &mut frame, size_1200, &mut tab_t, vec![]);
                tab_raster.apply_textures(&tab_out.textures_delta);
            }
            let p = tab_ctx.tessellate(tab_out.shapes.clone(), 1.0);
            tab_raster
                .render_primitives(1200, 760, clear_rgb, &p)
                .save(qa_dir.join(format!("{slug}_1200_{tab_slug}.png")))
                .expect("save multi-theme PNG");
        }
        app.shared.write_or_recover().cfg.map_creator = base_map_creator;
        app.dirty_cfg = false;
    }
}

#[test]
fn ui_simplification_swf_timers_streak_and_settings_workflows() {
    // 1. SWF compact sync chips + counter + reset + Feature Search auto-expand
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.ui_theme = UiTheme::QuietGraphite;
        cfg.ui_lang = UiLang::Ru;
        let mut app = make_test_app(cfg, Tab::Swf);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 2200.0);
        let mut t = 0.0;

        let out0 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text(&out0, "5/5").is_some(), "all 5 SWF sync channels enabled by default");
        let chip_map = find_text(&out0, "✓ Карта").expect("compact SWF Map sync chip");
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, chip_map.center());
        assert!(!app.shared.read_or_recover().cfg.swf_sync_map);
        let out1 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text(&out1, "4/5").is_some(), "disabling 1 sync chip updates counter to 4/5");

        // Scale & opacity disclosure starts collapsed, then auto-expands on "swf_overlay" jump.
        assert!(find_text(&out1, "Прозрачность").is_none());
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "swf_overlay"));
        let out2 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            find_text(&out2, "Прозрачность").is_some(),
            "Feature Search 'swf_overlay' must auto-expand party overlay appearance disclosure"
        );
        app.dirty_cfg = false;
    }

    // 2. 1v1 Timer: one-click switch from Pablo when Pablo is active
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        cfg.chase_timer.enabled = true;
        cfg.timer.enabled = false;
        let mut app = make_test_app(cfg, Tab::Timer1v1);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 900.0);
        let mut t = 0.0;

        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let switch_btn = find_text(&out, "Переключить на 1v1")
            .expect("1v1 tab must show 1-click switch when Pablo is active");
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, switch_btn.center());
        let s = app.shared.read_or_recover();
        assert!(!s.cfg.chase_timer.enabled && s.cfg.timer.enabled);
        drop(s);
        app.dirty_cfg = false;
    }

    // 3. Streak & Crosshair: primary actions above fold, destructive reset & crosshair preset tucked away
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        let _ = cfg.streak_win_and_cycle();
        let mut app = make_test_app(cfg, Tab::StreakCrosshair);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1100.0, 1800.0);
        let mut t = 0.0;

        let out = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let (_, win_btn) = find_text_containing(&out, "+1 Победа").expect("+1 Win button");
        assert!(win_btn.top() < 500.0, "+1 Win must stay near top of Streak tab");
        assert!(
            find_text(&out, "Сбросить всех киллеров").is_none(),
            "destructive reset of all killers must stay tucked inside disclosure"
        );
        assert!(
            find_text(&out, "Копировать код").is_none(),
            "Crosshair shareable preset code must stay tucked inside disclosure"
        );

        let streak_adv = find_text(&out, "Режим серии, оформление, скриншоты и сброс")
            .expect("Streak advanced disclosure");
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, streak_adv.center());
        let out_open = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text(&out_open, "Сбросить всех киллеров").is_some());
        app.dirty_cfg = false;
    }

    // 4. Settings: Hotkeys category filters + Feature Search auto-expand for OBS & Resolution
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut cfg = Config::default();
        cfg.tutorial_prompt_seen = true;
        let mut app = make_test_app(cfg, Tab::Settings);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 3400.0);
        let mut t = 0.0;

        let out0 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            find_text(&out0, "Совместимость захвата OBS").is_none(),
            "OBS capture row should start collapsed inside advanced calibration disclosure"
        );
        assert!(
            find_text(&out0, "Auto Bloodweb: Старт / Пауза").is_some(),
            "all hotkeys visible under default 'Все' filter"
        );

        // Filter hotkeys to "Карта и SWF": Bloodweb bind disappears, Map bind remains!
        let map_chip = find_text(&out0, "Карта и SWF").expect("Hotkeys category chip");
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, map_chip.center());
        let out_cat = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(find_text(&out_cat, "Auto Bloodweb: Старт / Пауза").is_none());
        assert!(find_text(&out_cat, "Карта: Показать / скрыть оверлей").is_some());

        // Feature Search jumps auto-expand OBS and Resolution disclosures!
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "obs_capture"));
        let out_obs = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            find_text(&out_obs, "Совместимость захвата OBS").is_some(),
            "'obs_capture' Feature Search jump must auto-expand OBS disclosure"
        );

        ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "resolution"));
        let out_res = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            find_text(&out_res, "Режим соотношения сторон и полос").is_some(),
            "'resolution' Feature Search jump must auto-expand stretched/custom resolution disclosure"
        );
        app.dirty_cfg = false;
    }
}

#[test]
fn ui_simplification_expanded_spacing_narrow_wraps_and_search_jumps() {
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/review-after");
    let _ = std::fs::create_dir_all(&qa_dir);

    let mut cfg = Config::default();
    cfg.tutorial_prompt_seen = true;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.ui_lang = UiLang::Ru;
    cfg.map.enabled = true;
    let mut app = make_test_app(cfg, Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();

    let render_png = |app: &mut DbdSuiteApp,
                      frame: &mut eframe::Frame,
                      theme: UiTheme,
                      lang: UiLang,
                      tab: Tab,
                      size: egui::Vec2,
                      jump: Option<&'static str>,
                      file: &str|
     -> egui::FullOutput {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_theme = theme;
            s.cfg.ui_lang = lang;
        }
        app.tab = tab;
        app.map_preview_tex = None;
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        set_lang(&ctx, lang);
        if let Some(key) = jump {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), key));
        }
        let mut raster = EguiSoftwareRaster::new();
        let mut t = 0.0;
        let mut out = egui::FullOutput::default();
        for _ in 0..8 {
            out = run_app(&ctx, app, frame, size, &mut t, vec![]);
            raster.apply_textures(&out.textures_delta);
        }
        let clear = match theme {
            UiTheme::QuietGraphite => [22, 23, 25],
            UiTheme::LiquidGlass => [14, 18, 28],
            UiTheme::Graphite => [17, 19, 24],
        };
        let prims = ctx.tessellate(out.shapes.clone(), 1.0);
        raster
            .render_primitives(size.x as u32, size.y as u32, clear, &prims)
            .save(qa_dir.join(file))
            .expect("save review-after PNG");
        out
    };

    // 1. Map at 860x580 with rot=90, longest real creator ("Hens333 (Dark)"), and long custom hotkey
    {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.map_rotation = 90;
            s.cfg.map_creator = "Hens333 (Dark)".into();
            s.cfg.hotkeys.insert("map_rotate".into(), "Ctrl+Shift+R".into());
        }
        let out_rot = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Map,
            egui::vec2(860.0, 580.0),
            None,
            "after_map_860_rot90_longhk_ru.png",
        );
        let hk_r = find_text(&out_rot, "Ctrl+Shift+R").expect("custom rotate hotkey");
        let seg0 = find_text(&out_rot, "0°").expect("0° rotate segment");
        assert!(
            !hk_r.intersects(seg0) && (seg0.top() >= hk_r.bottom() || seg0.left() >= hk_r.right() + 4.0),
            "Map 860w rot=90 + long hotkey must wrap cleanly without overlap: hk={hk_r:?}, 0°={seg0:?}"
        );

        // Also check expanded map_creators disclosure has real spacing between author filter chips!
        let out_exp = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Map,
            egui::vec2(860.0, 1450.0),
            Some("map_creators"),
            "after_map_860_expanded_ru.png",
        );
        let chip_all = find_text(&out_exp, "Все авторы").expect("All creators chip");
        let chip_hens = find_text(&out_exp, "Hens333").expect("Hens333 chip");
        let chip_gap = chip_hens.left() - chip_all.right();
        assert!(
            chip_gap >= 12.0,
            "filter chips inside expanded disclosure must keep clear horizontal gap (text-to-text gap={chip_gap:.1}px)"
        );

        // Temporary hidden state shows clear indicator + 'Показать карту' and restores on click.
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.map_hidden = true;
            s.cfg.map_rotation = 0;
            s.cfg.hotkeys.insert("map_rotate".into(), "Ctrl+R".into());
            s.cfg.map_creator = "UnknownCreator".into();
        }
        let ctx_hid = egui::Context::default();
        configure_theme(&ctx_hid, UiTheme::QuietGraphite);
        set_lang(&ctx_hid, UiLang::Ru);
        let mut t = 0.0;
        let out_hid = run_app(&ctx_hid, &mut app, &mut frame, egui::vec2(1060.0, 760.0), &mut t, vec![]);
        assert!(find_text(&out_hid, "· скрыта").is_some(), "hidden indicator must appear");
        let show_btn = find_text(&out_hid, "Показать карту").expect("Show Map button when temp hidden");
        assert!(
            find_text_containing(&out_hid, "У этого автора пока нет схем").is_some(),
            "empty creator with empty search must show creator empty-state message, not query-miss message"
        );
        let _ = click_app(&ctx_hid, &mut app, &mut frame, egui::vec2(1060.0, 760.0), &mut t, show_btn.center());
        assert!(!app.shared.read_or_recover().cfg.map_hidden);

        // Feature Search "map_display" auto-opens OCR fine-tuning disclosure.
        let out_md = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Map,
            egui::vec2(1060.0, 1450.0),
            Some("map_display"),
            "after_map_search_display.png",
        );
        assert!(
            find_text(&out_md, "Определять карту по Tab").is_some(),
            "Feature Search 'map_display' must reveal OCR fine-tuning disclosure"
        );
    }

    // 2. 1v1 Timer at 860w with Pablo active (RU + EN, Google UI + Quiet Graphite) + Quiet Graphite title
    {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.chase_timer.enabled = true;
            s.cfg.timer.enabled = false;
        }
        for (theme, lang, slug) in [
            (UiTheme::QuietGraphite, UiLang::Ru, "qg_ru"),
            (UiTheme::Graphite, UiLang::Ru, "gui_ru"),
            (UiTheme::QuietGraphite, UiLang::En, "qg_en"),
        ] {
            let out_1v1 = render_png(
                &mut app,
                &mut frame,
                theme,
                lang,
                Tab::Timer1v1,
                egui::vec2(860.0, 820.0),
                None,
                &format!("after_1v1_pablo_860_{slug}.png"),
            );
            let warn_key = lang.t("Управление 1v1 заблокировано", "1v1 controls are paused");
            let btn_key = lang.t("Переключить на 1v1", "Switch to 1v1");
            let (_, wr) = find_text_containing(&out_1v1, warn_key).expect("Pablo warning");
            let br = find_text(&out_1v1, btn_key).expect("Switch to 1v1 button");
            assert!(
                !wr.intersects(br) && br.left() >= wr.right() + 4.0,
                "1v1 {slug} 860w warning must never collide with Switch button: warn={wr:?}, btn={br:?}"
            );
            if theme == UiTheme::QuietGraphite {
                assert!(
                    find_text_containing(&out_1v1, lang.t("и цвета", "& colors")).is_none(),
                    "Quiet Graphite 1v1 disclosure must not promise accent colors when swatch grid is hidden"
                );
            }
        }
    }

    // 3. DS at 860w with long hotkey (RU & EN)
    {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.hotkeys.insert("ds_test".into(), "Ctrl+Shift+F6".into());
        }
        for (lang, slug) in [(UiLang::Ru, "ru"), (UiLang::En, "en")] {
            let out_ds = render_png(
                &mut app,
                &mut frame,
                UiTheme::QuietGraphite,
                lang,
                Tab::Ds,
                egui::vec2(860.0, 820.0),
                None,
                &format!("after_ds_860_{slug}.png"),
            );
            let hdr_key = lang.t("СОСТОЯНИЕ 4 СЛОТОВ ВЫЖИВШИХ", "SURVIVOR SLOT STATUS");
            let demo_key = lang.t("Демо-тест 4 слотов", "Demo 4 Slots");
            let hr = find_text(&out_ds, hdr_key).expect("DS slots header");
            let (_, dr) = find_text_containing(&out_ds, demo_key).expect("DS demo button");
            assert!(
                !hr.intersects(dr) && (dr.top() >= hr.bottom() || dr.left() >= hr.right() + 6.0),
                "DS {slug} 860w header must never collide with Demo button: hdr={hr:?}, demo={dr:?}"
            );
        }
    }

    // 4. Bloodweb expanded timing disclosure at 860w (verifies restored spacing)
    {
        app.shared.write_or_recover().cfg.bw_stop_after_levels = 5;
        let out_bw = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Bloodweb,
            egui::vec2(860.0, 680.0),
            None,
            "after_bloodweb_860_expanded.png",
        );
        let lim_lbl = find_text(&out_bw, "Лимит уровней (0 = без лимита):").expect("limit label");
        let val_5 = find_text(&out_bw, "5").expect("limit value 5");
        assert!(
            val_5.left() - lim_lbl.right() >= 8.0,
            "Bloodweb expanded disclosure must preserve horizontal gap between label and DragValue (gap={:.1}px)",
            val_5.left() - lim_lbl.right()
        );
    }

    // 5. Feature Search jumps reveal tucked settings across Streak, Crosshair, Pablo, SWF, Settings & Diagnostics
    {
        let out_ch = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::StreakCrosshair,
            egui::vec2(860.0, 2400.0),
            Some("crosshair"),
            "after_crosshair_search_860.png",
        );
        assert!(
            find_text(&out_ch, "Копировать код").is_some()
                && find_text(&out_ch, "Режим клавиши прицела").is_some(),
            "Feature Search 'crosshair' must reveal preset code and hold mode"
        );

        let out_st = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::StreakCrosshair,
            egui::vec2(860.0, 2400.0),
            Some("streak"),
            "after_streak_search_860.png",
        );
        assert!(
            find_text(&out_st, "Режим серии").is_some()
                && find_text(&out_st, "Скриншот итогов матча").is_some(),
            "Feature Search 'streak' must reveal All-Killers/Copycat mode and screenshots"
        );

        let out_pb = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Pablo,
            egui::vec2(860.0, 1100.0),
            Some("pablo_chase"),
            "after_pablo_search_860.png",
        );
        assert!(
            find_text(&out_pb, "Масштаб оверлея").is_some(),
            "Feature Search 'pablo_chase' must reveal chase overlay scale & opacity"
        );

        let out_swf_pins = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::En,
            Tab::Swf,
            egui::vec2(860.0, 2200.0),
            Some("swf_map_pins"),
            "after_swf_pins_860_en.png",
        );
        assert!(
            find_text(&out_swf_pins, "Map Size (Screen Height)").is_some(),
            "Feature Search 'swf_map_pins' must reveal tactical map size & opacity"
        );

        let out_swf_room = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Swf,
            egui::vec2(860.0, 2200.0),
            Some("swf_room"),
            "after_swf_room_860_ru.png",
        );
        assert!(
            find_text(&out_swf_room, "Локальный TCP порт:").is_some(),
            "Feature Search 'swf_room' must reveal custom Relay & Direct LAN Host controls"
        );

        let out_sc = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Settings,
            egui::vec2(860.0, 3400.0),
            Some("dbd_scale"),
            "after_settings_dbd_scale_860.png",
        );
        assert!(
            find_text(&out_sc, "Шрифт Squarefont на цифрах").is_some(),
            "Feature Search 'dbd_scale' must reveal Squarefont and Diagnostics Log"
        );

        let out_diag = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Settings,
            egui::vec2(860.0, 3400.0),
            Some("diagnostics"),
            "after_settings_diag_860.png",
        );
        assert!(
            find_text(&out_diag, "Режим совместимости (классические слои)").is_some(),
            "Feature Search 'diagnostics' must reveal Compatibility Mode"
        );

        // OBS conflict warning auto-opens general advanced disclosure without needing Feature Search.
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.obs_capture_mode = ObsCaptureMode::WindowCapture;
            s.cfg.exclude_from_capture = true;
        }
        let out_obs_warn = render_png(
            &mut app,
            &mut frame,
            UiTheme::QuietGraphite,
            UiLang::Ru,
            Tab::Settings,
            egui::vec2(860.0, 3400.0),
            None,
            "after_settings_obs_conflict_860.png",
        );
        assert!(
            find_text_containing(&out_obs_warn, "включено «Скрыть от OBS»").is_some(),
            "active OBS capture conflict warning must auto-expand advanced disclosure"
        );

        // Stale hotkey filter resets when jumping to "hotkeys" via Feature Search!
        let ctx_hk = egui::Context::default();
        configure_theme(&ctx_hk, UiTheme::QuietGraphite);
        set_lang(&ctx_hk, UiLang::Ru);
        app.tab = Tab::Settings;
        let sz_hk = egui::vec2(1060.0, 3600.0);
        let mut t_hk = 0.0;
        let out_hk0 = run_app(&ctx_hk, &mut app, &mut frame, sz_hk, &mut t_hk, vec![]);
        let cat_map = find_text(&out_hk0, "Карта и SWF").expect("Map & SWF hotkey chip");
        let _ = click_app(&ctx_hk, &mut app, &mut frame, sz_hk, &mut t_hk, cat_map.center());
        let out_hk1 = run_app(&ctx_hk, &mut app, &mut frame, sz_hk, &mut t_hk, vec![]);
        assert!(find_text(&out_hk1, "Auto Bloodweb: Старт / Пауза").is_none());
        ctx_hk.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "hotkeys"));
        let out_hk2 = run_app(&ctx_hk, &mut app, &mut frame, sz_hk, &mut t_hk, vec![]);
        assert!(
            find_text(&out_hk2, "Auto Bloodweb: Старт / Пауза").is_some(),
            "Feature Search jump to 'hotkeys' must clear stale hotkey filter so all binds are visible"
        );
    }
    app.dirty_cfg = false;
}

#[test]
fn astra_audit_18_fixes_regressions_and_qa_screenshots() {
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/audit-fixes");
    let _ = std::fs::create_dir_all(&qa_dir);

    let save_png = |ctx: &egui::Context,
                    raster: &mut EguiSoftwareRaster,
                    out: &egui::FullOutput,
                    size: egui::Vec2,
                    theme: UiTheme,
                    file: &str| {
        let clear = match theme {
            UiTheme::QuietGraphite => [22, 23, 25],
            UiTheme::LiquidGlass => [14, 18, 28],
            UiTheme::Graphite => [17, 19, 24],
        };
        let prims = ctx.tessellate(out.shapes.clone(), 1.0);
        raster
            .render_primitives(size.x as u32, size.y as u32, clear, &prims)
            .save(qa_dir.join(file))
            .expect("save audit-fixes QA PNG");
    };

    // Reuse one loaded app instance across sub-scenarios (avoids redundant disk catalog loads in debug builds).
    let base_cfg = {
        let mut c = Config::default();
        c.tutorial_prompt_seen = true;
        c.ui_theme = UiTheme::QuietGraphite;
        c.ui_lang = UiLang::Ru;
        c
    };
    let mut app = make_test_app(base_cfg.clone(), Tab::Map);
    let mut frame = eframe::Frame::_new_kittest();

    // 1. Map fixes (#1 Hide/Show independent of map.enabled, #9 ComboBox no overlap at 860w RU,
    //    #10 ComboBox closes on selection, #11 partial cache cached/cnt, #12 failed custom folder summary)
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.map.enabled = true;
            s.cfg.map_hidden = false;
            s.cfg.map_creator = "Hens333 (Dark)".into();
        }
        app.tab = Tab::Map;
        app.map_preview_tex = None;
        let mut raster = EguiSoftwareRaster::new();
        let mut t = 0.0;
        let size_860 = egui::vec2(860.0, 620.0);

        // Seed partial cache count for Hens333 (Dark) (1 < total) and full cache for Hens333, 0 for EagerFace.
        let (hens_dark_total, hens_total) = {
            let mut s = app.shared.write_or_recover();
            let hd_cnt = s.map_catalog.count_for_creator("Hens333 (Dark)");
            let h_cnt = s.map_catalog.count_for_creator("Hens333");
            s.map_catalog.cached_counts.clear();
            if hd_cnt >= 2 {
                s.map_catalog
                    .cached_counts
                    .insert("Hens333 (Dark)".into(), 1);
            }
            if h_cnt > 0 {
                s.map_catalog.cached_counts.insert("Hens333".into(), h_cnt);
            }
            // Also test failed custom folder import (#12): non-empty path with 0 loaded Custom maps.
            s.cfg.map_custom_dir = "C:\\nonexistent_custom_maps_dir".into();
            (hd_cnt, h_cnt)
        };
        app.map_search = "Hens333".into();

        let mut out_860 = egui::FullOutput::default();
        for _ in 0..8 {
            out_860 = run_app(&ctx, &mut app, &mut frame, size_860, &mut t, vec![]);
            raster.apply_textures(&out_860.textures_delta);
        }
        save_png(
            &ctx,
            &mut raster,
            &out_860,
            size_860,
            UiTheme::QuietGraphite,
            "map_860_ru_hens333_dark_search.png",
        );

        // #9: Search result count `· N` must NOT intersect or overlap the Creator ComboBox text at 860px RU!
        let title_r = find_text(&out_860, "Выбор карты").expect("Map picker title");
        let (_, count_r) = find_text_containing(&out_860, "· ").expect("search result count");
        let (combo_txt, combo_r) =
            find_text_containing(&out_860, "Hens333").expect("creator ComboBox label");
        assert!(
            combo_r.left() >= count_r.right() + 4.0 && !combo_r.intersects(count_r) && !combo_r.intersects(title_r),
            "860px RU Creator ComboBox ({combo_txt:?} @ {combo_r:?}) must NEVER overlap search count ({count_r:?}) or title ({title_r:?})"
        );

        // Map Workspace left & right surface cards should share matching bottom edges at 860px RU.
        let card_rects_860: Vec<egui::Rect> = out_860
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.rect.top() > 170.0
                        && r.rect.height() > 260.0
                        && r.rect.width() > 200.0
                        && r.rect.width() < 420.0 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        if card_rects_860.len() >= 2 {
            let left_b = card_rects_860[0].bottom();
            let right_b = card_rects_860[1].bottom();
            assert!(
                (left_b - right_b).abs() <= 4.0,
                "860px RU Map workspace cards must have matching bottom edges: left={left_b}, right={right_b}"
            );
        }

        // #1: Independent Hide/Show preserves map.enabled == true and clears auto-hide/endgame flags on Show!
        let hide_btn = find_text(&out_860, "Скрыть").expect("compact 'Скрыть' button when map.enabled && !map_hidden");
        let _ = click_app(&ctx, &mut app, &mut frame, size_860, &mut t, hide_btn.center());
        {
            let mut s = app.shared.write_or_recover();
            assert!(
                s.cfg.map.enabled && s.cfg.map_hidden,
                "clicking 'Скрыть' must set map_hidden=true while preserving map.enabled=true"
            );
            s.cfg.map_auto_hidden = true;
            s.match_state.hidden_by_endgame_at = Some(Instant::now());
            s.loaded_map = None;
        }
        let out_hidden = run_app(&ctx, &mut app, &mut frame, size_860, &mut t, vec![]);
        assert!(find_text(&out_hidden, "· скрыта").is_some());
        let show_btn = find_text(&out_hidden, "Показать карту").expect("primary 'Показать карту' when hidden");
        let detect_btn = find_text(&out_hidden, "Считать сейчас (Ctrl+F8)").expect("secondary Detect Now when hidden");
        let pal_q = theme_palette(UiTheme::QuietGraphite);
        let has_accent_fill = |out: &egui::FullOutput, r: egui::Rect| {
            out.shapes.iter().any(|cs| match &cs.shape {
                egui::Shape::Rect(rs) => rs.fill == pal_q.accent && rs.rect.contains(r.center()),
                _ => false,
            })
        };
        assert!(
            has_accent_fill(&out_hidden, show_btn) && !has_accent_fill(&out_hidden, detect_btn),
            "When map is hidden with no loaded map, only 'Показать карту' should be primary (not competing with Detect Now)"
        );
        let _ = click_app(&ctx, &mut app, &mut frame, size_860, &mut t, show_btn.center());
        {
            let s = app.shared.read_or_recover();
            assert!(
                s.cfg.map.enabled
                    && !s.cfg.map_hidden
                    && !s.cfg.map_auto_hidden
                    && s.match_state.hidden_by_endgame_at.is_none(),
                "clicking 'Показать карту' must clear map_hidden, map_auto_hidden & endgame flag while preserving map.enabled"
            );
        }
        // When map.enabled == false, neither 'Скрыть' nor 'Показать карту' should appear.
        app.shared.write_or_recover().cfg.map.enabled = false;
        let out_disabled = run_app(&ctx, &mut app, &mut frame, size_860, &mut t, vec![]);
        assert!(find_text(&out_disabled, "Скрыть").is_none());
        assert!(find_text(&out_disabled, "Показать карту").is_none());
        app.shared.write_or_recover().cfg.map.enabled = true;
        app.map_search.clear();

        // #10 & #11: Open Creator ComboBox at 1200x760 -> verify partial cache `(1/N)` + full `(M ✓)` + popup CLOSES on selection!
        let size_1200 = egui::vec2(1200.0, 760.0);
        let _ = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
        let out_1200 = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
        let expected_partial = format!("Hens333 (Dark) (1/{hens_dark_total})");
        let (_, combo_1200_r) =
            find_text_containing(&out_1200, &expected_partial).unwrap_or_else(|| {
                panic!("partial cache indicator {expected_partial:?} missing in ComboBox")
            });
        let _ = click_app(&ctx, &mut app, &mut frame, size_1200, &mut t, combo_1200_r.center());
        let out_popup = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
        let expected_full = format!("Hens333 ({hens_total} ✓)");
        let full_opt_r = find_text(&out_popup, &expected_full).unwrap_or_else(|| {
            let texts: Vec<String> = collect_texts(&out_popup)
                .into_iter()
                .map(|(s, _)| s)
                .filter(|s| s.contains("Hens") || s.contains("Eager") || s.contains("Luca"))
                .collect();
            panic!("full cache option {expected_full:?} missing in popup; matching texts={texts:?}")
        });
        let (_, eager_opt_r) =
            find_text_containing(&out_popup, "EagerFace (").expect("EagerFace option in popup");
        assert!(
            !find_text_containing(&out_popup, "EagerFace (").unwrap().0.contains('✓'),
            "uncached creator must show (cnt) without checkmark"
        );
        // Click EagerFace -> active creator changes AND popup closes immediately on the very next frame!
        let _ = click_app(&ctx, &mut app, &mut frame, size_1200, &mut t, eager_opt_r.center());
        assert_eq!(app.shared.read_or_recover().cfg.map_creator, "EagerFace");
        let out_after_sel = run_app(&ctx, &mut app, &mut frame, size_1200, &mut t, vec![]);
        assert!(
            find_text(&out_after_sel, &expected_full).is_none(),
            "Creator ComboBox popup MUST close immediately after selecting a creator (saw {expected_full:?} still rendered; full_opt_r={full_opt_r:?})"
        );

        // #12: Failed custom folder (non-empty path, 0 Custom maps) shows neutral "Указан путь", NOT "Своя папка подключена".
        let size_tall = egui::vec2(1060.0, 2200.0);
        // Collapse custom disclosure manually first so summary is rendered.
        let out_tall0 = run_app(&ctx, &mut app, &mut frame, size_tall, &mut t, vec![]);
        let disc_hdr = find_text(&out_tall0, "Фильтр автодетекта по авторам и своя папка схем")
            .expect("custom folder disclosure header");
        let _ = click_app(&ctx, &mut app, &mut frame, size_tall, &mut t, disc_hdr.center());
        let out_tall1 = run_app(&ctx, &mut app, &mut frame, size_tall, &mut t, vec![]);
        assert!(
            find_text(&out_tall1, "Указан путь").is_some(),
            "non-empty map_custom_dir with 0 loaded Custom maps must show neutral 'Указан путь'"
        );
        assert!(
            find_text(&out_tall1, "Своя папка подключена").is_none(),
            "must NOT claim 'Своя папка подключена' when 0 Custom maps are loaded"
        );
        app.dirty_cfg = false;
    }

    // 2. Hotkey filter fixes (#2 cancels recording & never overwrites, #3 suppresses desktop global shortcuts
    //    while keeping F9 bw_stop, and clears suppression cleanly on blur, window unfocus, and tab change)
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.only_when_dbd_active = false;
            s.cfg.hotkeys.insert("edit".into(), "M".into());
            s.hotkey_editing = false;
        }
        app.tab = Tab::Settings;
        app.editing_hotkey = None;
        let size = egui::vec2(1060.0, 3400.0);
        let mut t = 0.0;

        let out0 = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let filter_r = find_text(&out0, "Фильтр биндов…").expect("Hotkey filter input");

        // Start recording "edit" (Move HUD = M), then click Hotkey Filter and type "map":
        app.editing_hotkey = Some("edit".into());
        app.hotkey_buf = "M".into();
        app.hotkey_just_opened = false;
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, filter_r.center());
        assert!(
            app.editing_hotkey.is_none(),
            "clicking/focusing Hotkey Filter must immediately cancel active hotkey recording"
        );
        // Type 'm', 'a', 'p' while focused in Hotkey Filter:
        let _ = run_app(
            &ctx,
            &mut app,
            &mut frame,
            size,
            &mut t,
            vec![
                egui::Event::Key {
                    key: egui::Key::M,
                    physical_key: Some(egui::Key::M),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Text("map".into()),
            ],
        );
        assert_eq!(
            app.shared.read_or_recover().cfg.hotkey("edit"),
            Some("M"),
            "typing in Hotkey Filter must never overwrite active binding"
        );
        // #3: Global desktop shortcuts (including Move HUD = M!) are suppressed while filter has focus,
        //     while Bloodweb emergency stop (bw_stop / F9) stays active!
        let hk_editing_while_typing = app.shared.read_or_recover().hotkey_editing;
        assert!(
            hk_editing_while_typing,
            "focusing Hotkey Filter must set hotkey_editing suppression flag"
        );
        assert!(
            !should_dispatch_hotkey("edit", hk_editing_while_typing, false, false, false, false),
            "Move HUD ('edit') must be suppressed while typing in Hotkey Filter"
        );
        assert!(
            should_dispatch_hotkey("bw_stop", hk_editing_while_typing, false, false, false, true),
            "Bloodweb emergency stop ('bw_stop' / F9) must NEVER be suppressed"
        );

        // Window unfocus clears suppression cleanly (e.g. Alt+Tab into DBD while cursor left in filter).
        t += 0.05;
        let mut unfocus_in = egui::RawInput {
            time: Some(t),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: false,
            ..Default::default()
        };
        unfocus_in
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        let _ = ctx.run(unfocus_in, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
        assert!(
            !app.shared.read_or_recover().hotkey_editing,
            "losing window focus must clear hotkey_editing suppression"
        );

        // Re-focus window -> suppression active again -> blur via Esc -> clears cleanly!
        let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(app.shared.read_or_recover().hotkey_editing);
        let _ = run_app(
            &ctx,
            &mut app,
            &mut frame,
            size,
            &mut t,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            !app.shared.read_or_recover().hotkey_editing,
            "blurring Hotkey Filter must clear hotkey_editing suppression"
        );

        // Re-focus filter via its LEFT magnifying-glass padding (where search_input calls request_focus
        // after TextEdit): must cancel recording AND set hotkey_editing on that exact frame!
        app.editing_hotkey = Some("edit".into());
        app.hotkey_just_opened = false;
        let filter_pad_pt = egui::pos2((filter_r.left() - 14.0).max(220.0), filter_r.center().y);
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, filter_pad_pt);
        assert!(
            app.editing_hotkey.is_none(),
            "clicking Hotkey Filter magnifying-glass padding must cancel active recording"
        );
        assert!(
            app.shared.read_or_recover().hotkey_editing,
            "clicking Hotkey Filter magnifying-glass padding must immediately suppress global shortcuts"
        );

        // Focusing another Settings text input (Custom Crop X DragValue) while recording must also cancel
        // live recording so finishing the edit never leaves a hotkey silently armed!
        app.shared.write_or_recover().cfg.game_viewport_mode = GameViewportMode::Custom;
        let out_vp = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        let x_lbl = find_text(&out_vp, "X:").expect("Custom Crop X: label");
        let x_drag_pt = egui::pos2(x_lbl.right() + 26.0, x_lbl.center().y);
        app.editing_hotkey = Some("edit".into());
        app.hotkey_just_opened = false;
        let _ = click_app(&ctx, &mut app, &mut frame, size, &mut t, x_drag_pt);
        let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
        assert!(
            app.editing_hotkey.is_none(),
            "focusing Custom Crop X DragValue must cancel active live hotkey recording"
        );
        assert!(
            app.shared.read_or_recover().hotkey_editing,
            "editing Custom Crop X DragValue must suppress non-emergency desktop shortcuts"
        );
        // Switching tab via select_tab clears suppression immediately!
        app.select_tab(&ctx, Tab::Map, false);
        assert!(
            !app.shared.read_or_recover().hotkey_editing,
            "switching away from Settings tab must clear hotkey_editing suppression"
        );
        app.shared.write_or_recover().cfg.game_viewport_mode = GameViewportMode::Auto;
        app.dirty_cfg = false;
    }

    // 3. Ctrl+K navigation fixes (#5 Map Ctrl+R / Ctrl+F1 -> map_workspace; #6 DS 'слоты' & 1v1 'миллисекунды'/'accent')
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        set_lang(&ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.ui_theme = UiTheme::Graphite;
            s.cfg.ui_lang = UiLang::Ru;
        }
        app.tab = Tab::Map;
        app.map_search.clear();
        let size = egui::vec2(1060.0, 620.0);
        let mut t = 0.0;

        // #5: Searching Ctrl+R, Ctrl+F1, and Rotation keywords resolves to map_workspace and keeps Rotation & Creator Picker in view!
        for (query, lang) in [
            ("Ctrl+R", UiLang::Ru),
            ("Ctrl+F1", UiLang::Ru),
            ("поворот", UiLang::Ru),
            ("rotation", UiLang::En),
        ] {
            let hits = {
                let s = app.shared.read_or_recover();
                search_features_with_config(query, lang, &s.cfg)
            };
            let first = hits.first().unwrap_or_else(|| panic!("no Ctrl+K hit for {query}"));
            assert_eq!(
                first.entry.id, "map_workspace",
                "Ctrl+K {query} must route to map_workspace, got {}",
                first.entry.id
            );
        }
        for query in ["Ctrl+R", "Ctrl+F1"] {
            let hits = {
                let s = app.shared.read_or_recover();
                search_features_with_config(query, UiLang::Ru, &s.cfg)
            };
            let first = hits.first().unwrap_or_else(|| panic!("no Ctrl+K hit for {query}"));
            // First scroll down to bottom ("map_creators"), letting scroll animation finish, then jump via Ctrl+K to map_workspace!
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "map_creators"));
            for _ in 0..10 {
                let _ = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
            }

            app.execute_feature_target(&ctx, first.entry.target, false);
            let mut out_ws = egui::FullOutput::default();
            for _ in 0..10 {
                out_ws = run_app(&ctx, &mut app, &mut frame, size, &mut t, vec![]);
            }
            let picker_r = find_text(&out_ws, "Выбор карты").expect("Map picker visible after Ctrl+K jump");
            let rot_r = find_text(&out_ws, "Поворот").expect("Rotation visible after Ctrl+K jump");
            assert!(
                picker_r.top() >= 40.0 && rot_r.bottom() <= size.y,
                "Ctrl+K {query} must scroll directly to Map Workspace without scrolling past Picker/Rotation: picker={picker_r:?}, rot={rot_r:?}"
            );
        }

        // #6a: DS Ctrl+K "слоты" opens Tab::Ds with ds_advanced_options expanded!
        let ds_hits = {
            let s = app.shared.read_or_recover();
            search_features_with_config("слоты", UiLang::Ru, &s.cfg)
        };
        let ds_entry = ds_hits
            .iter()
            .find(|r| r.entry.id == "ds")
            .expect("Ctrl+K 'слоты' must find DS")
            .entry;
        app.execute_feature_target(&ctx, ds_entry.target, false);
        let _ = run_app(&ctx, &mut app, &mut frame, egui::vec2(1060.0, 960.0), &mut t, vec![]);
        let out_ds = run_app(&ctx, &mut app, &mut frame, egui::vec2(1060.0, 960.0), &mut t, vec![]);
        assert_eq!(app.tab, Tab::Ds);
        assert!(
            find_text(&out_ds, "Показывать слоты всегда").is_some(),
            "Ctrl+K 'слоты' must auto-expand DS disclosure so slot visibility toggle is immediately reachable"
        );

        // #6b: 1v1 Ctrl+K "миллисекунды" and "accent" open Tab::Timer1v1 with timer_appearance_options expanded!
        for (q, lang, expected_lbl) in [
            ("миллисекунды", UiLang::Ru, "Показывать миллисекунды"),
            ("accent", UiLang::En, "Accent Color"),
        ] {
            let t_ctx = egui::Context::default();
            configure_theme(&t_ctx, UiTheme::Graphite);
            set_lang(&t_ctx, lang);
            app.shared.write_or_recover().cfg.ui_lang = lang;
            app.tab = Tab::Map;
            let hits = {
                let s = app.shared.read_or_recover();
                search_features_with_config(q, lang, &s.cfg)
            };
            let entry = hits
                .iter()
                .find(|r| r.entry.id == "timer_1v1")
                .unwrap_or_else(|| panic!("Ctrl+K {q:?} must find timer_1v1"))
                .entry;
            app.execute_feature_target(&t_ctx, entry.target, false);
            let mut tt = 0.0;
            let _ = run_app(&t_ctx, &mut app, &mut frame, egui::vec2(1060.0, 1200.0), &mut tt, vec![]);
            let out_t = run_app(&t_ctx, &mut app, &mut frame, egui::vec2(1060.0, 1200.0), &mut tt, vec![]);
            assert_eq!(app.tab, Tab::Timer1v1);
            assert!(
                find_text(&out_t, expected_lbl).is_some(),
                "Ctrl+K {q:?} must auto-expand 1v1 appearance disclosure and reveal {expected_lbl:?}"
            );
        }
        app.dirty_cfg = false;
    }

    // 4. Collapsed active warning fixes (#8 Settings OBS conflict & Streak screenshot failure)
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.obs_capture_mode = ObsCaptureMode::WindowCapture;
            s.cfg.exclude_from_capture = true;
        }
        app.tab = Tab::Settings;
        let mut raster = EguiSoftwareRaster::new();
        let size_settings = egui::vec2(960.0, 1600.0);
        let mut t = 0.0;

        // Starts open with OBS conflict; user clicks header to collapse it -> warning MUST STILL be visible!
        let mut out_open = egui::FullOutput::default();
        for _ in 0..4 {
            out_open = run_app(&ctx, &mut app, &mut frame, size_settings, &mut t, vec![]);
            raster.apply_textures(&out_open.textures_delta);
        }
        let open_warn_cnt = collect_texts(&out_open)
            .into_iter()
            .filter(|(txt, _)| txt.contains("включено «Скрыть от OBS»"))
            .count();
        assert_eq!(open_warn_cnt, 1, "OBS warning must appear once when expanded");

        let disc_r = find_text(&out_open, "Дополнительно: OBS, шрифт цифр, журнал и папка DBD")
            .expect("Settings advanced disclosure");
        for pressed in [true, false] {
            let out_step = run_app(
                &ctx,
                &mut app,
                &mut frame,
                size_settings,
                &mut t,
                vec![
                    egui::Event::PointerMoved(disc_r.center()),
                    egui::Event::PointerButton {
                        pos: disc_r.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            raster.apply_textures(&out_step.textures_delta);
        }
        let mut out_collapsed = egui::FullOutput::default();
        for _ in 0..4 {
            out_collapsed = run_app(&ctx, &mut app, &mut frame, size_settings, &mut t, vec![]);
            raster.apply_textures(&out_collapsed.textures_delta);
        }
        assert!(
            find_text(&out_collapsed, "Совместимость захвата OBS").is_none(),
            "Settings advanced disclosure should now be collapsed"
        );
        assert!(
            find_text_containing(&out_collapsed, "включено «Скрыть от OBS»").is_some(),
            "OBS conflict warning MUST remain visible even when disclosure is collapsed"
        );
        save_png(
            &ctx,
            &mut raster,
            &out_collapsed,
            size_settings,
            UiTheme::QuietGraphite,
            "settings_obs_conflict_collapsed.png",
        );

        // Streak screenshot failure stays visible even when Streak advanced disclosure was manually collapsed!
        let s_ctx = egui::Context::default();
        configure_theme(&s_ctx, UiTheme::QuietGraphite);
        set_lang(&s_ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.set_streak_mode(StreakMode::AllKillers);
            s.streak_screenshot_status.clear();
        }
        app.tab = Tab::StreakCrosshair;
        let size_streak = egui::vec2(1060.0, 1200.0);
        let mut st = 0.0;
        let out_s0 = run_app(&s_ctx, &mut app, &mut frame, size_streak, &mut st, vec![]);
        let s_disc = find_text(&out_s0, "Режим серии, оформление, скриншоты и сброс")
            .expect("Streak advanced disclosure");
        // Collapse while streak_mode == AllKillers (default_open was already true)
        let _ = click_app(&s_ctx, &mut app, &mut frame, size_streak, &mut st, s_disc.center());
        let out_s1 = run_app(&s_ctx, &mut app, &mut frame, size_streak, &mut st, vec![]);
        assert!(find_text(&out_s1, "Скриншот итогов матча").is_none());
        // Now a Ctrl+Alt+S capture fails!
        app.shared.write_or_recover().streak_screenshot_status =
            "Ошибка сохранения PNG: disk full".into();
        let out_s2 = run_app(&s_ctx, &mut app, &mut frame, size_streak, &mut st, vec![]);
        assert!(
            find_text_containing(&out_s2, "Ошибка сохранения PNG: disk full").is_some(),
            "Streak screenshot failure MUST stay visible even when disclosure was previously collapsed"
        );
        app.dirty_cfg = false;
    }

    // 5. Bloodweb 860x640 RU Quiet Graphite with level limit + expanded disclosure keeps icon library reachable (#4)
    {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.bw_stop_after_levels = 5;
        }
        app.tab = Tab::Bloodweb;
        let mut raster = EguiSoftwareRaster::new();
        let size_640 = egui::vec2(860.0, 640.0);
        let mut t = 0.0;

        let mut out_top = egui::FullOutput::default();
        for _ in 0..8 {
            out_top = run_app(&ctx, &mut app, &mut frame, size_640, &mut t, vec![]);
            raster.apply_textures(&out_top.textures_delta);
        }
        save_png(
            &ctx,
            &mut raster,
            &out_top,
            size_640,
            UiTheme::QuietGraphite,
            "bloodweb_860x640_expanded_top.png",
        );

        // Card 1 (Run/Stop) & Card 2 (Parameters) must share identical right edges with zero horizontal overflow!
        let top_card_rects: Vec<egui::Rect> = out_top
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.rect.left() > 215.0
                        && r.rect.top() > 40.0
                        && r.rect.top() < 260.0
                        && r.rect.width() > 500.0 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        assert!(
            top_card_rects.len() >= 2,
            "expected Card 1 and Card 2 rects on Bloodweb 860x640, got {top_card_rects:?}"
        );
        assert!(
            (top_card_rects[0].right() - top_card_rects[1].right()).abs() <= 2.0
                && top_card_rects[1].right() <= size_640.x - 16.0,
            "Bloodweb 860x640 RU Card 1 & Card 2 must share equal right edges inside viewport (c1={:?}, c2={:?})",
            top_card_rects[0],
            top_card_rects[1]
        );

        // Also check tall 1200x760 Bloodweb fits completely without overflowing viewport height!
        {
            let tall_ctx = egui::Context::default();
            configure_theme(&tall_ctx, UiTheme::QuietGraphite);
            set_lang(&tall_ctx, UiLang::Ru);
            let size_tall_bw = egui::vec2(1200.0, 760.0);
            let mut tt = 0.0;
            let mut out_tall_bw = egui::FullOutput::default();
            for _ in 0..4 {
                out_tall_bw = run_app(&tall_ctx, &mut app, &mut frame, size_tall_bw, &mut tt, vec![]);
            }
            let lib_card_max_b = out_tall_bw
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Rect(r)
                        if r.rect.left() > 215.0
                            && r.rect.top() > 200.0
                            && r.rect.height() > 200.0
                            && r.rect.width() > 220.0 =>
                    {
                        Some(r.rect.bottom())
                    }
                    _ => None,
                })
                .fold(0.0_f32, f32::max);
            assert!(
                lib_card_max_b > 500.0 && lib_card_max_b <= size_tall_bw.y - 12.0,
                "Tall 1200x760 Bloodweb cards must fit inside viewport without outer scroll overflow (max_bottom={lib_card_max_b})"
            );
        }

        // Scroll outer Bloodweb page down so the 2-pane workspace is brought fully into the 640px viewport!
        let outer_hover = egui::pos2(240.0, 140.0);
        let mut out_scrolled = out_top;
        for _ in 0..10 {
            out_scrolled = run_app(
                &ctx,
                &mut app,
                &mut frame,
                size_640,
                &mut t,
                vec![
                    egui::Event::PointerMoved(outer_hover),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -80.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            raster.apply_textures(&out_scrolled.textures_delta);
        }
        save_png(
            &ctx,
            &mut raster,
            &out_scrolled,
            size_640,
            UiTheme::QuietGraphite,
            "bloodweb_860x640_expanded_scrolled.png",
        );
        let lib_hdr = find_text(&out_scrolled, "Библиотека иконок").expect("Icon Library header");
        // Verify the library pane header and scroll area sit well inside the 640px viewport (leaving >= 180px for tiles!)
        assert!(
            lib_hdr.top() >= 40.0 && size_640.y - lib_hdr.bottom() >= 180.0,
            "After scrolling Bloodweb at 860x640 expanded, Icon Library must have >=180px inside viewport below header (lib_hdr={lib_hdr:?})"
        );
        // Also scroll inside lib_scroll itself to confirm the bottom icon rows are genuinely reachable within 640px!
        let lib_inner_pt = egui::pos2(lib_hdr.left() + 80.0, (lib_hdr.bottom() + 130.0).min(size_640.y - 40.0));
        let mut out_lib_bottom = out_scrolled;
        for _ in 0..20 {
            out_lib_bottom = run_app(
                &ctx,
                &mut app,
                &mut frame,
                size_640,
                &mut t,
                vec![
                    egui::Event::PointerMoved(lib_inner_pt),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -180.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            raster.apply_textures(&out_lib_bottom.textures_delta);
        }
        save_png(
            &ctx,
            &mut raster,
            &out_lib_bottom,
            size_640,
            UiTheme::QuietGraphite,
            "bloodweb_860x640_expanded_lib_bottom.png",
        );
        // Verify the icon grid has rendered tiles inside the 640px viewport after scrolling to the bottom of lib_scroll.
        let lib_tile_rects: Vec<egui::Rect> = out_lib_bottom
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.rect.left() >= lib_hdr.left() - 10.0
                        && r.rect.top() >= lib_hdr.bottom() + 40.0
                        && (r.rect.width() - 52.0).abs() <= 4.0
                        && (r.rect.height() - 52.0).abs() <= 4.0 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        assert!(
            !lib_tile_rects.is_empty()
                && lib_tile_rects.iter().all(|r| r.bottom() <= size_640.y + 4.0),
            "Bottom Bloodweb library tiles at 860x640 must be visible inside the 640px window (count={}, max_bottom={:?})",
            lib_tile_rects.len(),
            lib_tile_rects.iter().map(|r| r.bottom()).fold(0.0_f32, f32::max)
        );
        app.dirty_cfg = false;
    }

    // 6. Pablo (#14), SWF (#13, #15, #16, #18), and 1v1 tooltips (#17) + SWF EN/RU QA PNGs
    {
        // #14: Pablo Hex font selector stays enabled when pablo_hex_tracker == false
        let p_ctx = egui::Context::default();
        configure_theme(&p_ctx, UiTheme::QuietGraphite);
        set_lang(&p_ctx, UiLang::Ru);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg = base_cfg.clone();
            s.cfg.pablo_hex_tracker = false;
            s.cfg.hex_font_style = crate::config::HexFontStyle::Gothic;
        }
        app.tab = Tab::Pablo;
        let size_p = egui::vec2(1060.0, 960.0);
        let mut pt = 0.0;
        let out_p = run_app(&p_ctx, &mut app, &mut frame, size_p, &mut pt, vec![]);
        let modern_r = find_text(&out_p, crate::config::HexFontStyle::Modern.label(UiLang::Ru))
            .expect("Pablo Hex Modern font option");
        let _ = click_app(&p_ctx, &mut app, &mut frame, size_p, &mut pt, modern_r.center());
        assert_eq!(
            app.shared.read_or_recover().cfg.hex_font_style,
            crate::config::HexFontStyle::Modern,
            "Pablo Hex font selector must remain clickable even when pablo_hex_tracker is off"
        );

        // #13, #15, #16, #18: SWF EN & RU checks + QA screenshots
        for (lang, slug) in [(UiLang::Ru, "ru"), (UiLang::En, "en")] {
            let s_ctx = egui::Context::default();
            configure_theme(&s_ctx, UiTheme::QuietGraphite);
            set_lang(&s_ctx, lang);
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ui_lang = lang;
                s.cfg.swf_map_ping_hold_mode = false;
                s.cfg.swf_map_ping_permanent = true;
                s.cfg.swf_sync_map = false;
            }
            app.tab = Tab::Swf;
            let mut raster = EguiSoftwareRaster::new();
            let size_swf = egui::vec2(960.0, 1400.0);
            let mut st = 0.0;
            let mut out_swf = egui::FullOutput::default();
            for _ in 0..8 {
                out_swf = run_app(&s_ctx, &mut app, &mut frame, size_swf, &mut st, vec![]);
                raster.apply_textures(&out_swf.textures_delta);
            }
            save_png(
                &s_ctx,
                &mut raster,
                &out_swf,
                size_swf,
                UiTheme::QuietGraphite,
                &format!("swf_960_{slug}.png"),
            );

            // #18: Stale Space copy removed!
            assert!(
                find_text_containing(&out_swf, "Space").is_none(),
                "SWF {slug}: stale 'Space' close copy must be gone"
            );
            assert!(
                find_text(
                    &out_swf,
                    lang.t(
                        "Повторное нажатие или Esc закрывают карту",
                        "Press again or Esc to close",
                    )
                )
                .is_some(),
                "SWF {slug}: accurate Toggle hotkey mode copy must be rendered"
            );

            // #16: Permanent pin description mentions match end!
            assert!(
                find_text_containing(&out_swf, lang.t("конца матча", "match end")).is_some(),
                "SWF {slug}: permanent pin lifetime hint must mention match end"
            );

            // #15: Network disclosure summary defaults to Built-in E2EE cloud, or Custom Relay set when URL set
            assert!(
                find_text(
                    &out_swf,
                    lang.t("Встроенное облако E2EE", "Built-in E2EE cloud")
                )
                .is_some(),
                "SWF {slug}: default network summary must show built-in E2EE cloud"
            );

            // #13: Hover disabled sync chip ('Карта'/'Map') and bulk ↺ reset button -> verify exact tooltips,
            //      then click bulk reset to verify all 5 sync channels restore!
            let disabled_chip_lbl = lang.t("Карта", "Map");
            let sync_hdr_r = find_text(&out_swf, lang.t("Что синхронизируется с пати", "Synced with party"))
                .expect("SWF sync header");
            let disabled_chip_r = collect_texts(&out_swf)
                .into_iter()
                .find(|(txt, r)| txt == disabled_chip_lbl && r.top() > sync_hdr_r.bottom() && r.top() < sync_hdr_r.bottom() + 60.0)
                .map(|(_, r)| r)
                .expect("disabled Map sync chip");
            let mut out_chip_tip = egui::FullOutput::default();
            for step in 0..4 {
                st += if step == 0 { 0.05 } else { 0.35 };
                out_chip_tip = run_app(
                    &s_ctx,
                    &mut app,
                    &mut frame,
                    size_swf,
                    &mut st,
                    vec![egui::Event::PointerMoved(disabled_chip_r.center())],
                );
            }
            assert!(
                find_text_containing(&out_chip_tip, lang.t("По умолчанию: Вкл", "Default: On")).is_some(),
                "SWF {slug}: disabled sync chip hover tooltip must mention default On"
            );

            let count_r = find_text(&out_swf, "4/5").expect("4/5 sync counter");
            let reset_btn_pt = egui::pos2(count_r.right() + 14.0, count_r.center().y);
            let mut out_reset_tip = egui::FullOutput::default();
            for step in 0..4 {
                st += if step == 0 { 0.05 } else { 0.35 };
                out_reset_tip = run_app(
                    &s_ctx,
                    &mut app,
                    &mut frame,
                    size_swf,
                    &mut st,
                    vec![egui::Event::PointerMoved(reset_btn_pt)],
                );
            }
            assert!(
                find_text(
                    &out_reset_tip,
                    lang.t("Включить все 5 каналов синхронизации", "Enable all 5 sync channels")
                )
                .is_some(),
                "SWF {slug}: bulk sync reset ↺ button must show clear 5-channel tooltip"
            );
            let _ = click_app(&s_ctx, &mut app, &mut frame, size_swf, &mut st, reset_btn_pt);
            assert!(
                app.shared.read_or_recover().cfg.swf_sync_map,
                "SWF {slug}: clicking bulk sync reset ↺ must re-enable all 5 sync channels"
            );

            // #15: Custom Relay URL summary when disclosure is collapsed + active DirectHost summary!
            app.shared.write_or_recover().cfg.swf_relay_url = "wss://relay.example.dev".into();
            let out_rel_open = run_app(&s_ctx, &mut app, &mut frame, size_swf, &mut st, vec![]);
            let net_disc_r = find_text(
                &out_rel_open,
                lang.t(
                    "Дополнительно: свой Relay или прямой хост (LAN / VPN)",
                    "Advanced: custom Relay or Direct Host (LAN / VPN)",
                ),
            )
            .expect("SWF network disclosure header");
            let _ = click_app(&s_ctx, &mut app, &mut frame, size_swf, &mut st, net_disc_r.center());
            let out_rel_closed = run_app(&s_ctx, &mut app, &mut frame, size_swf, &mut st, vec![]);
            assert!(
                find_text(&out_rel_closed, lang.t("Свой Relay указан", "Custom Relay set")).is_some(),
                "SWF {slug}: collapsed network disclosure with relay URL must show Custom Relay set"
            );
            app.shared.write_or_recover().cfg.swf_relay_url.clear();
        }

        // #15 exhaustive SwfMode summary matrix (DirectHost / DirectClient / Relay / Cloud / Disconnected, RU & EN)
        use crate::swf::SwfMode;
        use crate::ui::pages::swf_network_summary;
        assert_eq!(swf_network_summary(SwfMode::DirectHost, "", UiLang::Ru), "Прямой хост (LAN / VPN)");
        assert_eq!(swf_network_summary(SwfMode::DirectHost, "", UiLang::En), "Direct Host (LAN / VPN)");
        assert_eq!(swf_network_summary(SwfMode::DirectClient, "", UiLang::Ru), "Прямое подключение (LAN / VPN)");
        assert_eq!(swf_network_summary(SwfMode::DirectClient, "", UiLang::En), "Direct Client (LAN / VPN)");
        assert_eq!(swf_network_summary(SwfMode::Relay, "", UiLang::Ru), "Свой Relay");
        assert_eq!(swf_network_summary(SwfMode::Relay, "", UiLang::En), "Custom Relay");
        assert_eq!(swf_network_summary(SwfMode::Cloud, "wss://x", UiLang::Ru), "Свой Relay указан");
        assert_eq!(swf_network_summary(SwfMode::Cloud, "wss://x", UiLang::En), "Custom Relay set");
        assert_eq!(swf_network_summary(SwfMode::Disconnected, "", UiLang::Ru), "Встроенное облако E2EE");
        assert_eq!(swf_network_summary(SwfMode::Disconnected, "", UiLang::En), "Built-in E2EE cloud");

        // #17: 1v1 Arm & Swap tooltips in RU & EN
        for lang in [UiLang::Ru, UiLang::En] {
            let t_ctx = egui::Context::default();
            configure_theme(&t_ctx, UiTheme::QuietGraphite);
            set_lang(&t_ctx, lang);
            {
                let mut s = app.shared.write_or_recover();
                s.cfg = base_cfg.clone();
                s.cfg.ui_lang = lang;
                s.cfg.chase_timer.enabled = false;
            }
            app.tab = Tab::Timer1v1;
            let size_t = egui::vec2(1060.0, 960.0);
            let mut tt = 0.0;
            let out_t0 = run_app(&t_ctx, &mut app, &mut frame, size_t, &mut tt, vec![]);
            let arm_r = find_text(&out_t0, lang.t("Взвести Arm", "Arm")).expect("1v1 Arm button");
            let (_, swap_r) = find_text_containing(&out_t0, "Swap").expect("1v1 Swap button");

            let mut out_arm_tip = egui::FullOutput::default();
            for step in 0..4 {
                tt += if step == 0 { 0.05 } else { 0.35 };
                out_arm_tip = run_app(
                    &t_ctx,
                    &mut app,
                    &mut frame,
                    size_t,
                    &mut tt,
                    vec![egui::Event::PointerMoved(arm_r.center())],
                );
            }
            assert!(
                find_text_containing(&out_arm_tip, lang.t("авто-режим", "auto mode")).is_some(),
                "1v1 ({lang:?}): Arm hover tooltip must clarify auto-start on next Ctrl/LMB when auto mode is enabled"
            );

            let mut out_swap_tip = egui::FullOutput::default();
            for step in 0..4 {
                tt += if step == 0 { 0.05 } else { 0.35 };
                out_swap_tip = run_app(
                    &t_ctx,
                    &mut app,
                    &mut frame,
                    size_t,
                    &mut tt,
                    vec![egui::Event::PointerMoved(swap_r.center())],
                );
            }
            assert!(
                find_text_containing(&out_swap_tip, lang.t("не во время погони", "not during an active chase")).is_some(),
                "1v1 ({lang:?}): Swap hover tooltip must clarify swapping between rounds when idle or armed"
            );
        }
        app.dirty_cfg = false;
    }
}
