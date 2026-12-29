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
