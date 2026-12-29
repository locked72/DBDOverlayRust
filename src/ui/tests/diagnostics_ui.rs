use super::super::*;
use super::quiet_graphite::make_test_app;

fn render_diagnostics_section(app: &mut DbdSuiteApp, theme: UiTheme, lang: UiLang) -> Vec<String> {
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = theme;
        s.cfg.ui_lang = lang;
    }
    let ctx = egui::Context::default();
    configure_theme(&ctx, theme);
    set_lang(&ctx, lang);
    let mut texts = Vec::new();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.ui_diagnostics_section(ui);
        });
    });
    let out = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.ui_diagnostics_section(ui);
        });
    });
    for clipped in out.shapes {
        collect_texts(&clipped.shape, &mut texts);
    }
    texts
}

fn collect_texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
    match shape {
        egui::epaint::Shape::Text(t) => out.push(t.galley.text().to_owned()),
        egui::epaint::Shape::Vec(v) => {
            for s in v {
                collect_texts(s, out);
            }
        }
        _ => {}
    }
}

#[test]
fn diagnostics_section_renders_cleanly_across_all_4_themes_and_both_languages() {
    let mut app = make_test_app(Config::default(), Tab::Settings);
    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
        UiTheme::OverlayTools,
    ] {
        let ru = render_diagnostics_section(&mut app, theme, UiLang::Ru).join(" ");
        assert!(
            ru.contains("ДИАГНОСТИКА И ВОССТАНОВЛЕНИЕ") && ru.contains("Скопировать отчёт"),
            "missing RU diagnostics UI for {theme:?}: {ru}"
        );
        let en = render_diagnostics_section(&mut app, theme, UiLang::En).join(" ");
        assert!(
            en.contains("DIAGNOSTICS & AUTO-REPAIR") && en.contains("Copy Report"),
            "missing EN diagnostics UI for {theme:?}: {en}"
        );
    }
}

#[test]
fn feature_search_finds_diagnostics_section_in_ru_and_en() {
    let ru_hits = search_features("пропал оверлей диагностика", UiLang::Ru);
    assert!(
        ru_hits.iter().any(|e| e.id == "diagnostics"),
        "RU search must find diagnostics entry"
    );
    let en_hits = search_features("overlay missing diagnostics fso", UiLang::En);
    assert!(
        en_hits.iter().any(|e| e.id == "diagnostics"),
        "EN search must find diagnostics entry"
    );
}

#[test]
fn partial_sentinel_map_position_uses_default_axis_and_preview_does_not_pollute_placements() {
    crate::overlay::clear_overlay_placement(OverlayId::Map);
    crate::overlay::clear_overlay_placement(OverlayId::Streak);

    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_corner_preset = 0;
    cfg.map.x = -1;
    cfg.map.y = 120;
    cfg.streak.enabled = true;
    cfg.streak_anchor_right = false;
    cfg.streak.x = 1500;
    cfg.streak.y = 820;

    // Preview/non-live renderers (`record_placement = false`) must NOT pollute LAST_PLACEMENTS
    let game = WindowRect { hwnd: 0, pid: 0, x: 40, y: 20, width: 1280, height: 720 };
    let (_, mx, my) = render_map_overlay(&cfg, None, Some(game), 0);
    assert_eq!(mx, 40, "partial custom map.x == -1 must resolve to game.x (40), not -1");
    assert_eq!(my, 120);
    let _ = render_streak_overlay(&cfg, None, Some(game));
    let after_preview = crate::overlay::placement::recorded_placements_snapshot();
    assert!(
        !after_preview.iter().any(|p| p.id == OverlayId::Map || p.id == OverlayId::Streak),
        "non-live preview renders must never pollute live Diagnostics placement records"
    );

    // Live render (`record_placement = true`) records cleanly
    let _ = crate::map_overlay::render_map_overlay_ex(&cfg, None, Some(game), 0, false, true);
    let after_live = crate::overlay::placement::recorded_placements_snapshot();
    assert!(
        after_live.iter().any(|p| p.id == OverlayId::Map && p.saved_xy == (40, 120)),
        "live map render must record resolved default axis (40, 120)"
    );
    crate::overlay::clear_overlay_placement(OverlayId::Map);
}

#[test]
fn overlay_tools_help_modal_surfaces_warn_over_info_in_ru_and_en() {
    let mut cfg = Config::default();
    cfg.ui_theme = UiTheme::OverlayTools;
    cfg.timer.enabled = false;
    cfg.ds.enabled = false;
    cfg.swf_party.enabled = false;
    let mut app = make_test_app(cfg, Tab::Timer1v1);
    for lang in [UiLang::Ru, UiLang::En] {
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
        }
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::OverlayTools);
        set_lang(&ctx, lang);
        crate::ui::ot_shell::set_ot_help_modal_open(&ctx, true);
        let palette = theme_palette(UiTheme::OverlayTools);
        let mut texts = Vec::new();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(1060.0, 710.0))),
            ..Default::default()
        };
        let _ = ctx.run(raw_input.clone(), |ctx| {
            app.ui_ot_help_modal(ctx, palette, lang);
        });
        let out = ctx.run(raw_input, |ctx| {
            app.ui_ot_help_modal(ctx, palette, lang);
        });
        for clipped in out.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        let joined = texts.join(" ");
        if lang.is_en() {
            assert!(
                joined.contains("No gameplay overlays are currently enabled"),
                "OT help modal must show Warn check over Info in EN: {joined}"
            );
        } else {
            assert!(
                joined.contains("Ни один игровой оверлей сейчас не включён"),
                "OT help modal must show Warn check over Info in RU: {joined}"
            );
        }
    }
}

fn render_teammate_perks_page(app: &mut DbdSuiteApp, theme: UiTheme, lang: UiLang) -> Vec<String> {
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = theme;
        s.cfg.ui_lang = lang;
    }
    let ctx = egui::Context::default();
    configure_theme(&ctx, theme);
    set_lang(&ctx, lang);
    let raw_input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            Vec2::new(860.0, 720.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(raw_input.clone(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.ui_teammate_perks(ui);
        });
    });
    let out = ctx.run(raw_input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.ui_teammate_perks(ui);
        });
    });
    let mut texts = Vec::new();
    for clipped in out.shapes {
        collect_texts(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn teammate_perks_preview_live_indicator_tracks_all_visibility_and_hide_reasons() {
    use crate::match_state::{HudObservation, LobbyReason, MatchPhase};
    use crate::overlay::{OverlayBackendKind, OverlayHostTelemetry};
    use crate::ui::pages::{
        evaluate_tp_overlay_live_state, TpOverlayLiveState, TpOverlayLiveTone,
    };

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let now = Instant::now();
    let make_rt = || {
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        cfg.only_when_dbd_active = true;
        SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None)
    };

    // 1. Disabled
    let mut rt = make_rt();
    rt.cfg.tp_enabled = false;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::Disabled);

    // 2. DBD not running
    let mut rt = make_rt();
    rt.dbd_running = false;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenDbdNotRunning);

    // 3. DBD running, HUD not detected yet (Unknown)
    let mut rt = make_rt();
    rt.dbd_running = true;
    rt.dbd_foreground = true;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenNoHudYet);

    // 4. InMatch HUD detected, waiting for Tab
    rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenWaitingTab);

    // 5. Tab open hides perks
    rt.tab_hides_perks = true;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenTabOpen);
    rt.tab_hides_perks = false;

    // 6. Tab capture failed -> Warn HiddenCaptureIssue
    rt.last_tab_capture_failed = true;
    let st_cap = evaluate_tp_overlay_live_state(&rt, now);
    assert_eq!(st_cap, TpOverlayLiveState::HiddenCaptureIssue);
    assert_eq!(st_cap.tone(), TpOverlayLiveTone::Warn);
    rt.last_tab_capture_failed = false;

    // 7. DXGI init failure -> Warn HiddenCaptureIssue
    rt.using_dxgi = false;
    rt.diag_capture.dxgi_init_failures = 2;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenCaptureIssue);
    rt.diag_capture.dxgi_init_failures = 0;
    rt.using_dxgi = true;

    // 8. Lobby -> HiddenLobby
    rt.enter_lobby_and_cleanup(now, LobbyReason::EndgameOcr, "");
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenLobby);

    // 9. Prolonged HUD absence (>= 4s) -> Warn HiddenHudAbsent
    let mut rt = make_rt();
    rt.dbd_running = true;
    rt.dbd_foreground = true;
    rt.match_state.phase = MatchPhase::HudAbsent {
        absent_since: now,
        last_hud_entered_at: now,
    };
    let st_abs = evaluate_tp_overlay_live_state(&rt, now + Duration::from_secs(5));
    assert_eq!(st_abs, TpOverlayLiveState::HiddenHudAbsent { prolonged: true });
    assert_eq!(st_abs.tone(), TpOverlayLiveTone::Warn);

    // 10. Demo mode: hidden when DBD unfocused (only_when_dbd_active=true), warns when host renders
    //     0 layers, and shows green DemoVisible once host confirms the perks layer is visible!
    let mut rt = make_rt();
    rt.dbd_running = true;
    rt.dbd_foreground = false;
    rt.tp.toggle_demo();
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::HiddenDbdUnfocused { ready_teammates: 3, demo: true }
    );
    rt.dbd_foreground = true;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::ZeroRenderedLayers
    );
    assert_eq!(TpOverlayLiveState::ZeroRenderedLayers.tone(), TpOverlayLiveTone::Warn);
    rt.diag_host_telemetry.visible_gameplay_count = 1;
    rt.diag_host_telemetry.tp_layer_visible = true;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::DemoVisible);
    assert_eq!(TpOverlayLiveState::DemoVisible.tone(), TpOverlayLiveTone::Ok);

    // 11. Edit mode -> Ok EditMode
    let mut rt = make_rt();
    rt.cfg.edit_mode = true;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::EditMode);

    // 12. Compositor occluded / unhealthy -> Warn
    let mut rt = make_rt();
    rt.diag_host_telemetry = OverlayHostTelemetry {
        backend: OverlayBackendKind::UnifiedDComp,
        dcomp_healthy: true,
        dcomp_occluded: true,
        occluded_for_ms: 2500,
        ..OverlayHostTelemetry::default()
    };
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::CompositorOccluded);
    rt.diag_host_telemetry.dcomp_occluded = false;
    rt.diag_host_telemetry.dcomp_healthy = false;
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::CompositorUnhealthy);

    // 13. Unbound Tab perks -> HiddenWaitingHudBind; bound live perks -> VisibleOverGame / HiddenDbdUnfocused
    let mut rt = make_rt();
    rt.dbd_running = true;
    rt.dbd_foreground = true;
    rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
    let swf_wire = crate::swf::SwfPerksWire {
        rows: vec![crate::swf::SwfPerkRowWire {
            portrait_q: None,
            perk_ids: [Some("perk_survivor_dead_hard".into()), None, None, None],
            perk_bgs: [[82, 52, 100]; 4],
            tab_names: vec!["Alice".into()],
            is_obsession: false,
        }],
        sent_ms: 1000,
    };
    assert!(rt.tp.apply_swf_perks(&swf_wire, "Alice"));
    // Without bound HUD portraits: `has_match_perks=true`, `any_assigned=false` -> HiddenWaitingHudBind!
    assert_eq!(evaluate_tp_overlay_live_state(&rt, now), TpOverlayLiveState::HiddenWaitingHudBind);
    // Bind slot 1 via lazy name match -> warns ZeroRenderedLayers while host draws 0 layers
    // (or only unrelated overlays), then turns green VisibleOverGame once host confirms perks layer!
    assert!(rt.tp.apply_lazy_name_slots([Some(1), None, None, None]));
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::ZeroRenderedLayers
    );
    rt.diag_host_telemetry.visible_gameplay_count = 1;
    rt.diag_host_telemetry.tp_layer_visible = false;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::ZeroRenderedLayers
    );
    rt.diag_host_telemetry.tp_layer_visible = true;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::VisibleOverGame { assigned_teammates: 1 }
    );
    rt.dbd_foreground = false;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now),
        TpOverlayLiveState::HiddenDbdUnfocused { ready_teammates: 1, demo: false }
    );

    // 14. Brief 200ms HUD dip followed by 10s Alt-Tab into Settings must freeze effective HUD
    //     absence at 200ms -> stays HiddenDbdUnfocused, NEVER falsely warns HiddenHudAbsent!
    rt.match_state.phase = MatchPhase::HudAbsent {
        absent_since: now,
        last_hud_entered_at: now,
    };
    rt.match_state.on_focus_change(false, now + Duration::from_millis(200));
    assert_eq!(
        rt.match_state
            .effective_hud_absent_duration(now + Duration::from_secs(10)),
        Some(Duration::from_millis(200))
    );
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt, now + Duration::from_secs(10)),
        TpOverlayLiveState::HiddenDbdUnfocused { ready_teammates: 1, demo: false }
    );

    // 15. DWM-cloaked / unhealthy HWND when layers report visible -> Warn OverlayWindowHidden!
    rt.dbd_foreground = true;
    rt.match_state.on_focus_change(true, now + Duration::from_secs(10));
    rt.match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, now + Duration::from_secs(10));
    rt.diag_host_telemetry.visible_gameplay_count = 1;
    rt.diag_host_telemetry.unhealthy_hwnd_count = 1;
    rt.diag_host_telemetry.os_hwnd_cloaked = true;
    let st_cloak = evaluate_tp_overlay_live_state(&rt, now + Duration::from_secs(10));
    assert_eq!(st_cloak, TpOverlayLiveState::OverlayWindowHidden { cloaked: true });
    assert_eq!(st_cloak.tone(), TpOverlayLiveTone::Warn);

    // 16. Transient single-probe DXGI failure (`dxgi_init_failures == 1`), healthy windowed GDI
    //     (`client_needs_gdi == true`), and recovered DXGI (`watchdog_resets == 2` with fresh frame)
    //     must NOT false-warn HiddenCaptureIssue!
    let mut rt_tr = make_rt();
    rt_tr.dbd_running = true;
    rt_tr.dbd_foreground = true;
    rt_tr.using_dxgi = false;
    rt_tr.diag_capture.dxgi_init_failures = 1;
    rt_tr.diag_capture.client_needs_gdi = true;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt_tr, now),
        TpOverlayLiveState::HiddenNoHudYet
    );
    rt_tr.using_dxgi = true;
    rt_tr.diag_capture.dxgi_init_failures = 0;
    rt_tr.diag_capture.client_needs_gdi = false;
    rt_tr.diag_capture.watchdog_resets = 2;
    rt_tr.diag_capture.consecutive_timeouts = 0;
    rt_tr.diag_capture.last_live_frame_age_ms = Some(16);
    // 17. Dual-monitor / OBS mode (`only_when_dbd_active=false`) + brief HUD dip + Alt-Tab >= 1.5s:
    //     `build_teammate_perks_overlay` hides perks via wall-clock `hud_absent_for(1.5s)`, so
    //     preview MUST show Idle `HiddenHudAbsent { prolonged: false }`, NOT false WARN `ZeroRenderedLayers`!
    let mut rt_obs = make_rt();
    rt_obs.cfg.only_when_dbd_active = false;
    rt_obs.dbd_running = true;
    rt_obs.dbd_foreground = false;
    assert!(rt_obs.tp.apply_swf_perks(&swf_wire, "Alice"));
    assert!(rt_obs.tp.apply_lazy_name_slots([Some(1), None, None, None]));
    rt_obs.match_state.phase = MatchPhase::HudAbsent {
        absent_since: now,
        last_hud_entered_at: now,
    };
    rt_obs.match_state.on_focus_change(false, now + Duration::from_millis(500));
    rt_obs.diag_host_telemetry.visible_gameplay_count = 0;
    rt_obs.diag_host_telemetry.tp_layer_visible = false;
    assert_eq!(
        evaluate_tp_overlay_live_state(&rt_obs, now + Duration::from_millis(2500)),
        TpOverlayLiveState::HiddenHudAbsent { prolonged: false }
    );
}

#[test]
fn teammate_perks_preview_indicator_renders_cleanly_across_all_4_themes_and_both_languages() {
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut app = make_test_app(cfg, Tab::TeammatePerks);
    {
        let mut s = app.shared.write_or_recover();
        s.dbd_running = true;
        s.dbd_foreground = true;
        s.tab_hides_perks = true;
    }
    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
        UiTheme::OverlayTools,
    ] {
        let ru = render_teammate_perks_page(&mut app, theme, UiLang::Ru).join(" ");
        assert!(
            ru.contains("Оверлей:") && ru.contains("Скрыто · открыта таблица Tab"),
            "missing RU preview live indicator for {theme:?}: {ru}"
        );
        let en = render_teammate_perks_page(&mut app, theme, UiLang::En).join(" ");
        assert!(
            en.contains("Overlay:") && en.contains("Hidden · Tab scoreboard open"),
            "missing EN preview live indicator for {theme:?}: {en}"
        );
    }

    // Switch to Demo active with host reporting rendered perks layer -> indicator flips to Shown over game in both languages
    {
        let mut s = app.shared.write_or_recover();
        s.tab_hides_perks = false;
        s.tp.toggle_demo();
        s.diag_host_telemetry.visible_gameplay_count = 1;
        s.diag_host_telemetry.tp_layer_visible = true;
    }
    let ru_vis = render_teammate_perks_page(&mut app, UiTheme::QuietGraphite, UiLang::Ru).join(" ");
    assert!(ru_vis.contains("Поверх игры · демо-режим"), "RU visible demo indicator missing: {ru_vis}");
    let en_vis = render_teammate_perks_page(&mut app, UiTheme::OverlayTools, UiLang::En).join(" ");
    assert!(en_vis.contains("Shown over game · demo active"), "EN visible demo indicator missing: {en_vis}");
}
