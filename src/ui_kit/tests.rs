mod rendering_tests {
    use eframe::egui;
    use egui::emath::GuiRounding;
    use egui::{Color32, Pos2, Rect, Vec2};

    use super::super::controls::{
        clean_slider, glass_switch_colors, parse_slider_input, quiet_switch_colors,
        reset_value_button, secondary_button, segmented, setting_row, setting_row_recommended,
        setting_toggle_row_recommended, setting_toggle_row_reset, toggle_switch,
    };
    use super::super::nav_icons::{
        sidebar_nav_grouped, sidebar_nav_grouped_with_gl_lens, NavIcon, SidebarNavItem,
    };
    use super::super::surfaces::{
        disclosure_row, glass_surface, lerp_color, list_item_row, recommended_badge,
        recommended_badge_colors, search_input, settings_group, styled_text_input,
    };
    use super::super::theme::{
        cached_ui_fonts, configure_theme, font_medium, font_semibold, set_lang,
        set_show_recommendations, sync_frame_font_weights, theme_palette,
    };
    use crate::config::{UiLang, UiTheme};


    #[test]
    fn translucent_colors_do_not_apply_alpha_twice() {
        let color = Color32::from_rgba_unmultiplied(210, 170, 140, 80);
        assert_eq!(lerp_color(Color32::TRANSPARENT, color, 1.0), color);
        let half = lerp_color(Color32::TRANSPARENT, color, 0.5);
        assert!((half.r() as i16 * 2 - color.r() as i16).abs() <= 1);
        assert_eq!(half.a(), 40);
    }

    #[test]
    fn glass_bevel_is_feathered_at_each_supported_scale() {
        let mut previous_vertices = 0;
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let context = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
            let output = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(Pos2::new(33.17, 24.44), Vec2::new(371.56, 117.12));
                    let egui::Shape::Mesh(mesh) = glass_surface(ui, rect, 14.0) else {
                        panic!("missing glass mesh at {scale}");
                    };
                    assert!(mesh.is_valid());
                    let bounds = rect.round_to_pixels(scale);
                    for ring in mesh.vertices.chunks_exact(4) {
                        assert_eq!(ring[0].color, Color32::TRANSPARENT);
                        assert_eq!(ring[3].color, Color32::TRANSPARENT);
                        assert!(ring[2].color.a() > ring[1].color.a());
                        assert!(ring.iter().all(|vertex| bounds.contains(vertex.pos)));
                    }
                    assert!(mesh.vertices.len() >= previous_vertices);
                    previous_vertices = mesh.vertices.len();
                    ui.painter().add(egui::Shape::Mesh(mesh));
                });
            });
            assert_eq!(output.pixels_per_point, scale);
            assert!(!context.tessellate(output.shapes, scale).is_empty());
        }
    }

    #[test]
    fn switch_contrast_survives_motion_and_all_pointer_states() {
        let luminance = |color: Color32| {
            let linear = |channel: u8| {
                let v = f32::from(channel) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        };
        for (enabled, hovered, pressed) in [(true, false, false), (true, true, false), (true, true, true), (false, false, false)] {
            let (off, _, _) = glass_switch_colors(enabled, hovered, pressed, 0.0);
            let (on, _, _) = glass_switch_colors(enabled, hovered, pressed, 1.0);
            assert_ne!(off, on);
            for n in 0..=10 {
                let (track, _, knob) = glass_switch_colors(enabled, hovered, pressed, n as f32 / 10.0);
                assert!((luminance(knob) + 0.05) / (luminance(track) + 0.05) >= if enabled { 3.0 } else { 2.4 });
            }
        }
    }

    #[test]
    fn search_input_stays_compact_inside_tall_dropdown_popup() {
        let context = egui::Context::default();
        let mut query = String::new();
        let mut search_rect = Rect::NOTHING;
        let mut first_row_rect = Rect::NOTHING;
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui(Vec2::new(228.0, 340.0), |ui| {
                    search_rect = search_input(ui, &mut query, "Search killer...", 228.0).rect;
                    ui.add_space(6.0);
                    first_row_rect = list_item_row(ui, true, "Мор (Blight)", None).rect;
                });
            });
        });
        assert!(
            search_rect.height() <= 34.0,
            "search_input must stay single-line compact inside tall ComboBox popups (got {:.1}px)",
            search_rect.height()
        );
        assert!(
            first_row_rect.top() - search_rect.bottom() <= 16.0,
            "first list item must sit right below search_input, not pushed down by empty space (gap={:.1}px)",
            first_row_rect.top() - search_rect.bottom()
        );
    }

    #[test]
    fn recommended_badge_keeps_wcag_contrast_and_compact_height_in_both_themes() {
        let luminance = |r: f32, g: f32, b: f32| {
            let lin = |v: f32| {
                let v = v.clamp(0.0, 1.0);
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        };
        let over = |fg: Color32, bg: [f32; 3]| -> [f32; 3] {
            let a = f32::from(fg.a()) / 255.0;
            // Color32 stores premultiplied channels: out = fg_pm + bg * (1 - a)
            [
                f32::from(fg.r()) / 255.0 + bg[0] * (1.0 - a),
                f32::from(fg.g()) / 255.0 + bg[1] * (1.0 - a),
                f32::from(fg.b()) / 255.0 + bg[2] * (1.0 - a),
            ]
        };
        // Check WCAG AA/AAA contrast directly against card surfaces (including pure-white desktop behind Liquid Glass!).
        let card_over_white = over(Color32::from_rgba_premultiplied(12, 16, 24, 176), [1.0, 1.0, 1.0]);
        let card_over_dark = over(Color32::from_rgba_premultiplied(12, 16, 24, 176), [0.05, 0.07, 0.10]);
        for (glass, backdrop, min_ratio) in [
            (false, [24.0 / 255.0, 28.0 / 255.0, 36.0 / 255.0], 7.0),
            (true, card_over_dark, 7.0),
            (true, card_over_white, 4.5),
        ] {
            let (dot, text) = recommended_badge_colors(glass);
            assert!(dot.r() <= dot.a() && dot.g() <= dot.a() && dot.b() <= dot.a());
            assert!(
                text.g() > text.r() && text.g() > text.b() && dot.g() > dot.r() && dot.g() > dot.b(),
                "recommended_badge must remain green-hued (glass={glass}, dot={dot:?}, text={text:?})"
            );
            let l_bg = luminance(backdrop[0], backdrop[1], backdrop[2]);
            let l_fg = luminance(f32::from(text.r()) / 255.0, f32::from(text.g()) / 255.0, f32::from(text.b()) / 255.0);
            let ratio = (l_fg.max(l_bg) + 0.05) / (l_fg.min(l_bg) + 0.05);
            assert!(
                ratio >= min_ratio,
                "recommended_badge contrast too low (glass={glass}, ratio={ratio:.2} < {min_ratio:.1})"
            );
        }
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut badge_rect = Rect::NOTHING;
            let mut empty_rect = Rect::NOTHING;
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    badge_rect = recommended_badge(ui, "Рекомендуется").rect;
                    empty_rect = recommended_badge(ui, "   ").rect;
                });
            });
            assert!(
                badge_rect.height() >= 14.0 && badge_rect.height() <= 20.0,
                "recommended_badge height out of compact range ({theme:?}): {badge_rect:?}"
            );
            assert_eq!(empty_rect.width(), 0.0, "empty badge must not reserve width");
            // Frameless inline metadata: must NOT paint any rectangular box/border inside the badge rect!
            let has_box_in_badge = out.shapes.iter().any(|cs| match &cs.shape {
                egui::Shape::Rect(r) => badge_rect.contains_rect(r.rect.shrink(1.0)),
                _ => false,
            });
            assert!(
                !has_box_in_badge,
                "recommended_badge must stay frameless (no button-like box) in {theme:?}"
            );

            // Check optical vertical alignment between 13.5px setting_row title and recommended_badge.
            let mut on = true;
            let row_out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    setting_toggle_row_recommended(
                        ui,
                        "Автодетект карты (WinRT OCR)",
                        "Рекомендуется",
                        Some("Описание"),
                        None,
                        &mut on,
                    );
                });
            });
            let mut title_r = None;
            let mut rec_r = None;
            for cs in &row_out.shapes {
                if let egui::Shape::Text(t) = &cs.shape {
                    if t.galley.job.text == "Автодетект карты (WinRT OCR)" {
                        title_r = Some(t.visual_bounding_rect());
                    } else if t.galley.job.text == "Рекомендуется" {
                        rec_r = Some(t.visual_bounding_rect());
                    }
                }
            }
            let (title_r, rec_r) = (title_r.expect("title text"), rec_r.expect("rec text"));
            let dy_center = (rec_r.center().y - title_r.center().y).abs();
            let dy_bottom = (rec_r.bottom() - title_r.bottom()).abs();
            assert!(
                dy_center <= 1.5 && dy_bottom <= 2.0,
                "recommended_badge vertically misaligned with row title ({theme:?}): title={title_r:?}, rec={rec_r:?} (dy_center={dy_center:.2}, dy_bottom={dy_bottom:.2})"
            );
        }
    }

    #[test]
    fn setting_row_wraps_long_hint_before_wide_right_control_and_settles_to_idle() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut choice = 0i32;
        let mut show_extra_btn = true;
        let mut slider_val = 100i32;

        let run_frame = |show_btn: bool, choice: &mut i32, slider_val: &mut i32| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(560.0, 400.0))),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    setting_row_recommended(
                        ui,
                        "Dynamic Option",
                        "Rec: First",
                        Some("Long descriptive hint that must wrap cleanly before the segmented control on narrow widths"),
                        None,
                        |ui| {
                            let _ = segmented(
                                ui,
                                choice,
                                &[("First Option", 0), ("Second Option", 1), ("Third", 2)],
                            );
                        },
                    );
                    setting_row(
                        ui,
                        "Conditional Action",
                        Some("Another long hint that should reclaim full row width once the right button disappears"),
                        None,
                        |ui| {
                            if show_btn {
                                let _ = secondary_button(ui, "Reset Profile", Vec2::new(0.0, 26.0));
                            }
                        },
                    );
                    setting_row_recommended(
                        ui,
                        "Calibration Slider",
                        "Rec: match",
                        Some("Calibration description text that must stay left of the 160px slider track"),
                        None,
                        |ui| {
                            let _ = clean_slider(ui, slider_val, 70..=100, "%", 160.0);
                        },
                    );
                });
            })
        };

        let collect_text = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            let mut out = Vec::new();
            for cs in shapes {
                if let egui::Shape::Text(t) = &cs.shape {
                    if !t.galley.job.text.trim().is_empty() {
                        out.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                    }
                }
            }
            out
        };

        // Frame 0 measures right controls; Frame 1 wraps left column cleanly; Frame 2+ must be 0 Hz idle!
        let _ = run_frame(show_extra_btn, &mut choice, &mut slider_val);
        let out1 = run_frame(show_extra_btn, &mut choice, &mut slider_val);
        let texts1 = collect_text(&out1.shapes);
        let seg_hint = texts1
            .iter()
            .find(|(t, _)| t.contains("Long descriptive hint"))
            .expect("segmented hint")
            .1;
        let seg_first = texts1
            .iter()
            .find(|(t, _)| t == "First Option")
            .expect("first segmented option")
            .1;
        assert!(
            seg_hint.right() + 14.0 < seg_first.left(),
            "hint must wrap cleanly left of segmented control frame: hint={seg_hint:?}, opt={seg_first:?}"
        );
        let dyn_hint_narrow = texts1
            .iter()
            .find(|(t, _)| t.contains("Another long hint"))
            .expect("dynamic hint with button")
            .1;
        let reset_btn = texts1
            .iter()
            .find(|(t, _)| t == "Reset Profile")
            .expect("reset button")
            .1;
        assert!(
            dyn_hint_narrow.right() + 12.0 < reset_btn.left(),
            "dynamic hint must wrap cleanly left of Reset Profile button: hint={dyn_hint_narrow:?}, btn={reset_btn:?}"
        );

        let slider_hint = texts1
            .iter()
            .find(|(t, _)| t.contains("Calibration description"))
            .expect("slider hint")
            .1;
        let slider_val_r = texts1
            .iter()
            .find(|(t, _)| t == "100%")
            .expect("slider value")
            .1;
        assert!(
            slider_hint.right() + 6.0 < slider_val_r.left() - 176.0,
            "slider hint must stay left of 160px track: hint={slider_hint:?}, val={slider_val_r:?}"
        );

        // Verify steady-state 0 Hz idle once springs & row measurements settle.
        let mut settled_idle = false;
        for _ in 0..8 {
            let out = run_frame(show_extra_btn, &mut choice, &mut slider_val);
            if out.viewport_output[&egui::ViewportId::ROOT].repaint_delay == std::time::Duration::MAX {
                settled_idle = true;
                break;
            }
        }
        assert!(settled_idle, "setting_row must settle to 0 Hz idle without repaint oscillation");

        // When the dynamic right button disappears, the hint must reclaim the full row width.
        show_extra_btn = false;
        let _ = run_frame(show_extra_btn, &mut choice, &mut slider_val);
        let out_wide = run_frame(show_extra_btn, &mut choice, &mut slider_val);
        let texts_wide = collect_text(&out_wide.shapes);
        let dyn_hint_wide = texts_wide
            .iter()
            .find(|(t, _)| t.contains("Another long hint"))
            .expect("dynamic hint without button")
            .1;
        assert!(
            dyn_hint_wide.right() > dyn_hint_narrow.right() + 40.0,
            "hint should reclaim width once right control disappears: narrow={dyn_hint_narrow:?}, wide={dyn_hint_wide:?}"
        );
    }

    #[test]
    fn sidebar_nav_grouped_renders_recommended_subtitles_and_settles_height_spring() {
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut active = 0u8;
            let mut clicked = None;

            let run = |ctx: &egui::Context, active: u8, events: Vec<egui::Event>| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(214.0, 420.0))),
                    events,
                    time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut got = None;
                let out = ctx.run(input, |ctx| {
                    egui::SidePanel::left("test_sidebar")
                        .resizable(false)
                        .exact_width(214.0)
                        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 12)))
                        .show(ctx, |ui| {
                            let items = [
                                SidebarNavItem {
                                    section_header: Some("AUTOMATION"),
                                    id: 0u8,
                                    live_dot: false,
                                    label: "Auto Bloodweb",
                                    recommended_label: Some("   "),
                                    icon: NavIcon::Network,
                                },
                                SidebarNavItem {
                                    section_header: None,
                                    id: 1u8,
                                    live_dot: true,
                                    label: "Карта и коллауты",
                                    recommended_label: Some("Рекомендуется"),
                                    icon: NavIcon::Map,
                                },
                                SidebarNavItem {
                                    section_header: None,
                                    id: 2u8,
                                    live_dot: false,
                                    label: "Винстрик и прицел",
                                    recommended_label: None,
                                    icon: NavIcon::Flame,
                                },
                            ];
                            got = sidebar_nav_grouped(ui, active, &items);
                        });
                });
                (out, got)
            };

            let (out, _) = run(&ctx, active, vec![]);
            let mut texts: Vec<(String, Rect, Color32)> = Vec::new();
            for cs in &out.shapes {
                if let egui::Shape::Text(t) = &cs.shape {
                    if !t.galley.job.text.trim().is_empty() {
                        let col = t
                            .galley
                            .job
                            .sections
                            .first()
                            .map(|s| s.format.color)
                            .unwrap_or(t.override_text_color.unwrap_or(Color32::WHITE));
                        texts.push((t.galley.job.text.clone(), t.visual_bounding_rect(), col));
                    }
                }
            }
            // Whitespace-only recommended_label must NOT render a blank subtitle or inflate row height.
            let rec_entries: Vec<_> = texts.iter().filter(|(t, _, _)| t == "Рекомендуется").collect();
            assert_eq!(rec_entries.len(), 1, "expected exactly 1 recommended subtitle ({theme:?})");
            let (_, map_r, _) = texts.iter().find(|(t, _, _)| t == "Карта и коллауты").expect("map title");
            let (_, rec_r, rec_col) = rec_entries[0];
            let (_, streak_r, _) = texts.iter().find(|(t, _, _)| t == "Винстрик и прицел").expect("streak title");

            assert!(
                (rec_r.left() - map_r.left()).abs() <= 1.0,
                "subtitle must align flush-left with title ({theme:?}): map={map_r:?}, rec={rec_r:?}"
            );
            assert!(
                rec_r.top() >= map_r.bottom() - 2.0 && rec_r.bottom() + 6.0 < streak_r.top(),
                "subtitle must group tightly beneath its title and clear next tab ({theme:?}): map={map_r:?}, rec={rec_r:?}, next={streak_r:?}"
            );
            // Live dot sits at sidebar right - 12px (214 - 12 - 12 = 190, glow radius 5 -> left ~185).
            assert!(
                rec_r.right() <= 180.0,
                "subtitle must stay cleanly left of live status dot ({theme:?}): {rec_r:?}"
            );
            assert!(
                rec_col.g() > rec_col.r() && rec_col.g() > rec_col.b(),
                "subtitle must stay green-hued ({theme:?}): {rec_col:?}"
            );

            // Click the 41px recommended item to transition active pill from 31px -> 41px and verify 0 Hz idle settlement.
            let click_pt = Pos2::new(map_r.center().x, rec_r.top());
            let _ = run(
                &ctx,
                active,
                vec![
                    egui::Event::PointerMoved(click_pt),
                    egui::Event::PointerButton {
                        pos: click_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            let (_, got) = run(
                &ctx,
                active,
                vec![egui::Event::PointerButton {
                    pos: click_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            clicked = got.or(clicked);
            assert_eq!(clicked, Some(1u8), "clicking recommended two-line row must select it ({theme:?})");
            active = 1u8;

            let mut settled = false;
            for _ in 0..90 {
                let (o, _) = run(&ctx, active, vec![]);
                if o.viewport_output[&egui::ViewportId::ROOT].repaint_delay == std::time::Duration::MAX {
                    settled = true;
                    break;
                }
            }
            assert!(
                settled,
                "sidebar active pill spring (31px -> 41px) must settle to 0 Hz idle ({theme:?})"
            );
        }
    }

    #[test]
    fn sidebar_nav_gl_lens_handles_mixed_height_edges_scrubbing_and_profile_layout_shifts() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::LiquidGlass);

        let run = |ctx: &egui::Context,
                   active: u8,
                   pablo_rec: Option<&str>,
                   use_gl: bool,
                   events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(214.0, 420.0))),
                events,
                time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            let mut got = None;
            let out = ctx.run(input, |ctx| {
                egui::SidePanel::left("test_gl_sidebar")
                    .resizable(false)
                    .exact_width(214.0)
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 12)))
                    .show(ctx, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let items = [
                            SidebarNavItem {
                                section_header: Some("AUTOMATION"),
                                id: 0u8,
                                live_dot: false,
                                label: "Auto Bloodweb",
                                recommended_label: None,
                                icon: NavIcon::Network,
                            },
                            SidebarNavItem {
                                section_header: None,
                                id: 1u8,
                                live_dot: true,
                                label: "Pablo",
                                recommended_label: pablo_rec,
                                icon: NavIcon::Activity,
                            },
                            SidebarNavItem {
                                section_header: None,
                                id: 2u8,
                                live_dot: false,
                                label: "SWF Пати",
                                recommended_label: None,
                                icon: NavIcon::Party,
                            },
                        ];
                        got = sidebar_nav_grouped_with_gl_lens(ui, active, &items, use_gl);
                    });
            });
            (out, got)
        };

        let find_pill = |out: &egui::FullOutput| -> Option<Rect> {
            fn walk(shape: &egui::Shape) -> Option<Rect> {
                match shape {
                    egui::Shape::Rect(rs) if rs.rect.width() >= 180.0 && rs.fill.a() > 0 => Some(rs.rect),
                    egui::Shape::Vec(v) => v.iter().find_map(walk),
                    _ => None,
                }
            }
            out.shapes.iter().find_map(|cs| walk(&cs.shape))
        };

        // Warm up with Pablo recommended (41px) flanked by 31px Auto Bloodweb & 31px SWF.
        let (out0, _) = run(&ctx, 1, Some("Рекомендуется"), true, vec![]);
        let pablo_rect = find_pill(&out0).expect("Pablo 41px active pill");
        assert!(
            (pablo_rect.height() - 41.0).abs() < 0.5,
            "expected 41px Pablo row, got {pablo_rect:?}"
        );

        // 1. Mixed-height edge hit-testing in GL lens mode:
        //    Previously center-distance picked the adjacent 31px neighbor inside the top/bottom 1.5px of a 41px row!
        let top_edge = Pos2::new(pablo_rect.center().x, pablo_rect.top() + 0.8);
        let bot_edge = Pos2::new(pablo_rect.center().x, pablo_rect.bottom() - 0.8);

        // Pressing top 0.8px of Pablo while on SWF (id 2) must hit Pablo (1), never Auto Bloodweb (0).
        let (_, got_top) = run(
            &ctx,
            2,
            Some("Рекомендуется"),
            true,
            vec![
                egui::Event::PointerMoved(top_edge),
                egui::Event::PointerButton {
                    pos: top_edge,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            got_top,
            Some(1u8),
            "pressing top edge of 41px Pablo row must select Pablo, not adjacent 31px Auto Bloodweb"
        );
        // Release pointer cleanly
        let _ = run(
            &ctx,
            1,
            Some("Рекомендуется"),
            true,
            vec![egui::Event::PointerButton {
                pos: top_edge,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );

        // Pressing bottom 0.8px of Pablo (right on 'Рекомендуется') while on Auto Bloodweb (id 0) must hit Pablo (1), never SWF (2).
        let (_, got_bot) = run(
            &ctx,
            0,
            Some("Рекомендуется"),
            true,
            vec![
                egui::Event::PointerMoved(bot_edge),
                egui::Event::PointerButton {
                    pos: bot_edge,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            got_bot,
            Some(1u8),
            "pressing bottom edge of 41px Pablo row must select Pablo, not adjacent 31px SWF"
        );

        // 2. Scrub vertically across Pablo (41px) -> SWF (31px), then release and settle to 0 Hz idle.
        let swf_pt = Pos2::new(pablo_rect.center().x, pablo_rect.bottom() + 18.0);
        let (_, got_scrub) = run(
            &ctx,
            1,
            Some("Рекомендуется"),
            true,
            vec![egui::Event::PointerMoved(swf_pt)],
        );
        assert_eq!(got_scrub, Some(2u8), "dragging down into SWF must scrub-select SWF");
        let _ = run(
            &ctx,
            2,
            Some("Рекомендуется"),
            true,
            vec![egui::Event::PointerButton {
                pos: swf_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let mut settled = false;
        let mut swf_pill_before = Rect::NOTHING;
        for _ in 0..120 {
            let (o, _) = run(&ctx, 2, Some("Рекомендуется"), true, vec![]);
            if o.viewport_output[&egui::ViewportId::ROOT].repaint_delay == std::time::Duration::MAX {
                settled = true;
                swf_pill_before = find_pill(&o).expect("settled SWF pill");
                break;
            }
        }
        assert!(settled, "GL-lens scrub release across 41px -> 31px must settle to 0 Hz idle");
        assert!((swf_pill_before.height() - 31.0).abs() < 0.5);

        // 3. Same-tab layout shift (template switch): Pablo shrinks 41px -> 31px above active SWF!
        //    SWF pill must shift up -10px on Frame 0 without lagging behind or popping a spurious GL droplet!
        let (out_shift, _) = run(&ctx, 2, None, true, vec![]);
        let swf_pill_after = find_pill(&out_shift).expect("SWF pill after Pablo shrinks");
        assert!(
            ((swf_pill_before.top() - 10.0) - swf_pill_after.top()).abs() < 0.5,
            "active SWF pill must shift immediately with layout: before={swf_pill_before:?}, after={swf_pill_after:?}"
        );
        assert_eq!(
            out_shift.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            std::time::Duration::MAX,
            "same-tab layout shift must not trigger spurious GL-lens lift/animation"
        );

        // 4. Active tab itself expands 31px -> 41px and shrinks 41px -> 31px on template switch:
        //    First switch active tab to Pablo (normal tab switch MUST still animate smoothly!).
        let (out_tab_switch, _) = run(&ctx, 1, None, true, vec![]);
        assert_ne!(
            out_tab_switch.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            std::time::Duration::MAX,
            "switching to a different tab must still animate smoothly"
        );
        for _ in 0..120 {
            let (o, _) = run(&ctx, 1, None, true, vec![]);
            if o.viewport_output[&egui::ViewportId::ROOT].repaint_delay == std::time::Duration::MAX {
                break;
            }
        }
        let (out_grow, _) = run(&ctx, 1, Some("Рекомендуется"), true, vec![]);
        let grown = find_pill(&out_grow).expect("Pablo pill after growing");
        assert!(
            (grown.height() - 41.0).abs() < 0.5,
            "active Pablo pill must immediately expand to 41px when gaining subtitle: {grown:?}"
        );
        let (out_shrink, _) = run(&ctx, 1, None, true, vec![]);
        let shrunk = find_pill(&out_shrink).expect("Pablo pill after shrinking");
        assert!(
            (shrunk.height() - 31.0).abs() < 0.5,
            "active Pablo pill must immediately shrink to 31px when losing subtitle: {shrunk:?}"
        );
    }

    #[test]
    fn setting_row_recommended_hides_badge_when_recommendations_disabled() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut on = true;

        // Enabled (default): badge is visible.
        let out_on = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                setting_toggle_row_recommended(
                    ui,
                    "Автодетект карты",
                    "Рекомендуется",
                    Some("Описание"),
                    Some("Ctrl+H"),
                    &mut on,
                );
            });
        });
        assert!(
            out_on.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.job.text == "Рекомендуется")),
            "expected recommended badge when show_recommendations is true"
        );

        // Disabled: badge disappears completely without leaving stale text.
        set_show_recommendations(&ctx, false);
        let out_off = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                setting_toggle_row_recommended(
                    ui,
                    "Автодетект карты",
                    "Рекомендуется",
                    Some("Описание"),
                    Some("Ctrl+H"),
                    &mut on,
                );
            });
        });
        assert!(
            !out_off.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.job.text == "Рекомендуется")),
            "recommended badge must disappear when show_recommendations is false"
        );
        assert!(
            out_off.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.job.text == "Ctrl+H")),
            "hotkey badge must remain visible when recommendations are disabled"
        );
    }

    #[test]
    fn quiet_graphite_palette_switch_sidebar_and_flat_settings_group() {
        let p = theme_palette(UiTheme::QuietGraphite);
        assert!(p.quiet && !p.glass);
        // Core neutral monochrome surfaces must have near-zero chroma (no blue-slate cast!)
        for (name, c) in [
            ("sidebar", p.sidebar),
            ("canvas", p.canvas),
            ("card", p.card),
            ("control", p.control),
            ("border", p.border),
        ] {
            let max_c = c.r().max(c.g()).max(c.b());
            let min_c = c.r().min(c.g()).min(c.b());
            assert!(
                max_c - min_c <= 10,
                "QuietGraphite {name} must stay neutral achromatic (got {c:?})"
            );
        }
        assert_eq!(p.accent, Color32::from_rgb(230, 232, 236));
        assert_eq!(p.status_ok, Color32::from_rgb(78, 196, 139));

        // Compact 32x18 switch geometry & contrast across all animation steps
        let luminance = |color: Color32| {
            let linear = |channel: u8| {
                let v = f32::from(channel) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.722 * 0.0 + 0.0722 * linear(color.b())
        };
        for (enabled, hover, pressed) in [(true, false, false), (true, true, false), (true, true, true)] {
            let (off_t, _, off_k) = quiet_switch_colors(enabled, hover, pressed, 0.0);
            let (on_t, _, on_k) = quiet_switch_colors(enabled, hover, pressed, 1.0);
            assert_ne!(off_t, on_t);
            let r_off = (luminance(off_k).max(luminance(off_t)) + 0.05) / (luminance(off_k).min(luminance(off_t)) + 0.05);
            let r_on = (luminance(on_k).max(luminance(on_t)) + 0.05) / (luminance(on_k).min(luminance(on_t)) + 0.05);
            assert!(r_off >= 4.5, "QuietGraphite OFF switch contrast {r_off:.2} < 4.5");
            assert!(r_on >= 7.0, "QuietGraphite ON switch contrast {r_on:.2} < 7.0");
        }

        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut val = true;
        let mut sw_rect = Rect::NOTHING;
        let mut group_rect = Rect::NOTHING;
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                sw_rect = toggle_switch(ui, &mut val).rect;
                let r = ui.vertical(|ui| {
                    settings_group(ui, |ui| {
                        ui.label("Flat row");
                    });
                });
                group_rect = r.response.rect;
            });
        });
        assert!((sw_rect.width() - 32.0).abs() <= 0.5 && (sw_rect.height() - 18.0).abs() <= 0.5);
        // Flat settings_group must NOT draw a card box background inside group_rect
        let has_card_box = out.shapes.iter().any(|cs| match &cs.shape {
            egui::Shape::Rect(r) => r.fill == p.card && group_rect.contains_rect(r.rect.shrink(1.0)),
            _ => false,
        });
        assert!(!has_card_box, "QuietGraphite settings_group must render flat without nested card fill");

        // Quiet Graphite sidebar keeps single-line 31px height even with recommendation label
        let nav_out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::SidePanel::left("qg_nav_test").exact_width(214.0).show(ctx, |ui| {
                let items = [
                    SidebarNavItem {
                        section_header: Some("AUTOMATION"),
                        id: 0u8,
                        live_dot: true,
                        label: "Pablo",
                        recommended_label: Some("Рекомендуется"),
                        icon: NavIcon::Activity,
                    },
                    SidebarNavItem {
                        section_header: None,
                        id: 1u8,
                        live_dot: false,
                        label: "Settings",
                        recommended_label: None,
                        icon: NavIcon::Settings,
                    },
                ];
                let _ = sidebar_nav_grouped(ui, 0u8, &items);
            });
        });
        let active_pill = nav_out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == p.active => Some(r.rect),
                _ => None,
            }),
            _ => None,
        }).expect("QuietGraphite active sidebar pill");
        assert!(
            (active_pill.height() - 31.0).abs() < 0.5,
            "QuietGraphite sidebar row must stay single-line 31px even when recommended (got {:.1}px)",
            active_pill.height()
        );
        assert!(
            !nav_out.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.job.text == "Рекомендуется")),
            "QuietGraphite sidebar must use a quiet marker instead of noisy 2nd-line text"
        );
    }

    #[test]
    fn ui_fonts_use_google_sans_everywhere_with_full_cyrillic_and_latin_no_standard_fonts() {
        let defs = cached_ui_fonts();
        for forbidden in ["segoe_ui", "consolas", "poppins_embedded", "inter", "gs_code"] {
            assert!(
                !defs.font_data.contains_key(forbidden),
                "standard/fallback font `{forbidden}` must not be registered in UI fonts"
            );
        }

        for (fam, expected_first) in [
            (egui::FontFamily::Proportional, "gs_medium_body"),
            (egui::FontFamily::Monospace, "gs_medium_body"),
            (egui::FontFamily::Name("gs_medium".into()), "gs_semibold_data"),
            (egui::FontFamily::Name("gs_semibold".into()), "gs_bold_data"),
        ] {
            let chain = defs
                .families
                .get(&fam)
                .unwrap_or_else(|| panic!("missing font family {fam:?}"));
            assert_eq!(
                chain.first().map(String::as_str),
                Some(expected_first),
                "font family {fam:?} must resolve to Google Sans `{expected_first}` first, got {chain:?}"
            );
            assert!(
                !chain.iter().any(|name| matches!(
                    name.as_str(),
                    "segoe_ui" | "consolas" | "poppins_embedded" | "inter" | "gs_code"
                )),
                "font family {fam:?} must not reference non-Google-Sans text fonts: {chain:?}"
            );
        }

        // Verify every Russian Cyrillic + Latin + digit glyph exists directly in every Google Sans weight.
        let sample_cyr = "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя";
        let sample_lat = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        for key in ["gs_medium_body", "gs_semibold_data", "gs_bold_data"] {
            let data = defs
                .font_data
                .get(key)
                .unwrap_or_else(|| panic!("missing embedded Google Sans data `{key}`"));
            let face = ab_glyph::FontRef::try_from_slice(&data.font)
                .unwrap_or_else(|e| panic!("invalid TTF bytes for `{key}`: {e}"));
            for ch in sample_cyr.chars().chain(sample_lat.chars()) {
                assert_ne!(
                    ab_glyph::Font::glyph_id(&face, ch),
                    ab_glyph::GlyphId(0),
                    "Google Sans `{key}` is missing glyph for '{ch}' (U+{:04X})",
                    ch as u32
                );
            }
        }

        // Verify egui renders Cyrillic + Latin cleanly across Proportional, Monospace, Medium, Semibold.
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            sync_frame_font_weights(ctx);
        });
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            sync_frame_font_weights(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Винстрик / Winstreak Ёё");
                ui.label(egui::RichText::new("Использован / Used 42.5 с").monospace());
                ui.label(egui::RichText::new("Нэнси Уилер").font(font_medium(13.0)));
                ui.label(egui::RichText::new("Заголовок 1v1").font(font_semibold(18.0)));
            });
        });
        assert!(
            out.shapes
                .iter()
                .filter(|cs| matches!(&cs.shape, egui::Shape::Text(_)))
                .count()
                >= 4,
            "expected all 4 Google Sans text shapes to render"
        );
    }

    #[test]
    fn windows_light_theme_never_turns_popups_comboboxes_or_search_inputs_light() {
        let luminance = |color: Color32| {
            let linear = |channel: u8| {
                let v = f32::from(channel) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        };
        let contrast = |a: Color32, b: Color32| {
            let la = luminance(a);
            let lb = luminance(b);
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        };
        let collect_shapes = |out: &egui::FullOutput| {
            fn walk<'a>(
                shape: &'a egui::Shape,
                rects: &mut Vec<(Rect, Color32)>,
                texts: &mut Vec<(String, Rect, Color32)>,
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

        for theme in [
            UiTheme::Graphite,
            UiTheme::QuietGraphite,
            UiTheme::LiquidGlass,
        ] {
            let ctx = egui::Context::default();
            let palette = theme_palette(theme);
            // Exact startup sequence of DbdSuiteApp::new: configure_theme runs BEFORE Frame 0
            // delivers `system_theme = Some(Theme::Light)` from Windows Light Mode!
            configure_theme(&ctx, theme);

            let mut search_query = "Вескер".to_owned();
            let mut title_text = "4K STREAK".to_owned();
            let mut styled_val = "Survivor1".to_owned();
            let mut counter = 12i32;

            let run_light_frame = |ctx: &egui::Context,
                                   events: Vec<egui::Event>,
                                   search_query: &mut String,
                                   title_text: &mut String,
                                   styled_val: &mut String,
                                   counter: &mut i32| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 540.0))),
                    system_theme: Some(egui::Theme::Light),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut combo_rect = Rect::NOTHING;
                let mut search_rect = Rect::NOTHING;
                let mut bare_te_rect = Rect::NOTHING;
                let mut dv_rect = Rect::NOTHING;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let combo = egui::ComboBox::from_id_salt("streak_char_light_test")
                            .selected_text("Нэнси Уилер (Nancy Wheeler)")
                            .width(240.0)
                            .height(260.0)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show_ui(ui, |ui| {
                                ui.set_min_width(248.0);
                                search_rect =
                                    search_input(ui, search_query, "Поиск (Нэнси, Вескер...)", 248.0)
                                        .rect;
                                ui.add_space(6.0);
                                let _ = list_item_row(ui, false, "Альберт Вескер (The Mastermind)", None);
                                let _ = list_item_row(ui, true, "Нэнси Уилер (Nancy Wheeler)", None);
                            });
                        combo_rect = combo.response.rect;
                        bare_te_rect = ui
                            .add(egui::TextEdit::singleline(title_text).desired_width(200.0))
                            .rect;
                        let _ = styled_text_input(ui, styled_val, "Nickname", 180.0, 28.0, false, None);
                        dv_rect = ui
                            .add_sized([74.0, 24.0], egui::DragValue::new(counter).prefix("WR "))
                            .rect;
                    });
                });
                (out, combo_rect, search_rect, bare_te_rect, dv_rect)
            };

            let (_, combo_rect, _, _, _) = run_light_frame(
                &ctx,
                vec![],
                &mut search_query,
                &mut title_text,
                &mut styled_val,
                &mut counter,
            );
            let click_pt = combo_rect.center();
            let _ = run_light_frame(
                &ctx,
                vec![
                    egui::Event::PointerMoved(click_pt),
                    egui::Event::PointerButton {
                        pos: click_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut search_query,
                &mut title_text,
                &mut styled_val,
                &mut counter,
            );
            let _ = run_light_frame(
                &ctx,
                vec![
                    egui::Event::PointerMoved(click_pt),
                    egui::Event::PointerButton {
                        pos: click_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut search_query,
                &mut title_text,
                &mut styled_val,
                &mut counter,
            );
            let (out, _, search_rect, bare_te_rect, dv_rect) = run_light_frame(
                &ctx,
                vec![],
                &mut search_query,
                &mut title_text,
                &mut styled_val,
                &mut counter,
            );

            assert_eq!(
                ctx.theme(),
                egui::Theme::Dark,
                "app must stay in Dark egui theme under Windows Light Mode ({theme:?})"
            );
            assert!(
                ctx.style().visuals.dark_mode && ctx.style_of(egui::Theme::Light).visuals.dark_mode,
                "both Dark and Light egui style slots must enforce dark visuals ({theme:?})"
            );

            let (rects, texts) = collect_shapes(&out);

            // 1. ComboBox popup background must be dark (NEVER Visuals::light() #F8F8F8!),
            //    so character list items maintain strong contrast.
            let (_, row_rect, row_col) = texts
                .iter()
                .find(|(txt, _, _)| txt == "Альберт Вескер (The Mastermind)")
                .unwrap_or_else(|| panic!("expected character row inside ComboBox popup ({theme:?})"));
            let popup_bg = rects
                .iter()
                .filter(|(r, _)| r.contains_rect(*row_rect) && r.width() >= 220.0 && r.height() >= 60.0)
                .map(|(_, c)| *c)
                .next()
                .unwrap_or_else(|| panic!("expected ComboBox popup background rect ({theme:?})"));
            assert!(
                luminance(popup_bg) < 0.08,
                "ComboBox popup fill must stay dark under Windows Light Theme ({theme:?}), got {popup_bg:?}"
            );
            assert!(
                contrast(*row_col, popup_bg) >= 4.5,
                "ComboBox item text must keep >=4.5:1 contrast on popup bg ({theme:?}): fg={row_col:?}, bg={popup_bg:?}, ratio={:.2}",
                contrast(*row_col, popup_bg)
            );

            // 2. Typed search text inside search_input must keep high contrast on palette.track
            //    (NEVER dark-gray light-theme text on dark track!).
            let (_, _, query_col) = texts
                .iter()
                .find(|(txt, _, _)| txt == "Вескер")
                .unwrap_or_else(|| panic!("expected typed search query inside search_input ({theme:?})"));
            let _ = palette;
            let search_bg = rects
                .iter()
                .filter(|(r, _)| r.contains(search_rect.center()) && r.height() <= 40.0)
                .map(|(_, c)| *c)
                .next_back()
                .unwrap_or_else(|| panic!("expected search_input background ({theme:?})"));
            assert!(
                luminance(search_bg) < 0.06,
                "search_input background must stay dark under Windows Light Theme ({theme:?}), got {search_bg:?}"
            );
            assert!(
                contrast(*query_col, search_bg) >= 7.0,
                "search_input typed text must keep >=7:1 contrast on search bg ({theme:?}): fg={query_col:?}, bg={search_bg:?}, ratio={:.2}",
                contrast(*query_col, search_bg)
            );

            // 3. Bare TextEdit::singleline must paint dark extreme_bg_color (NEVER white #FFFFFF!).
            let bare_bg = rects
                .iter()
                .filter(|(r, _)| r.contains(bare_te_rect.center()) && r.height() <= 40.0)
                .map(|(_, c)| *c)
                .next_back()
                .unwrap_or_else(|| panic!("expected bare TextEdit background ({theme:?})"));
            assert!(
                luminance(bare_bg) < 0.06,
                "TextEdit background must stay dark under Windows Light Theme ({theme:?}), got {bare_bg:?}"
            );

            // 4. DragValue must paint dark control fill (NEVER light #EFEFEF!).
            let dv_bg = rects
                .iter()
                .filter(|(r, _)| r.contains(dv_rect.center()) && r.height() <= 40.0)
                .map(|(_, c)| *c)
                .next_back()
                .unwrap_or_else(|| panic!("expected DragValue background ({theme:?})"));
            assert!(
                luminance(dv_bg) < 0.08,
                "DragValue background must stay dark under Windows Light Theme ({theme:?}), got {dv_bg:?}"
            );

            // 5. Color picker popup (used by Crosshair) must also stay dark under Windows Light Theme.
            let mut cross_col = Color32::from_rgba_unmultiplied(0, 255, 102, 220);
            let run_color = |ctx: &egui::Context, events: Vec<egui::Event>, col: &mut Color32| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 540.0))),
                    system_theme: Some(egui::Theme::Light),
                    events,
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let mut btn_r = Rect::NOTHING;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        btn_r = ui.color_edit_button_srgba(col).rect;
                    });
                });
                (out, btn_r)
            };
            let (_, color_btn_rect) = run_color(&ctx, vec![], &mut cross_col);
            let cp_pt = color_btn_rect.center();
            let _ = run_color(
                &ctx,
                vec![
                    egui::Event::PointerMoved(cp_pt),
                    egui::Event::PointerButton {
                        pos: cp_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut cross_col,
            );
            let _ = run_color(
                &ctx,
                vec![
                    egui::Event::PointerMoved(cp_pt),
                    egui::Event::PointerButton {
                        pos: cp_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut cross_col,
            );
            let (cp_out, _) = run_color(&ctx, vec![], &mut cross_col);
            let (cp_rects, _) = collect_shapes(&cp_out);
            let cp_popup_bg = cp_rects
                .iter()
                .filter(|(r, _)| r.width() >= 180.0 && r.height() >= 180.0 && r.min.x > 0.0)
                .map(|(_, c)| *c)
                .next()
                .unwrap_or_else(|| panic!("expected color picker popup fill ({theme:?})"));
            assert!(
                luminance(cp_popup_bg) < 0.08,
                "Color picker popup must stay dark under Windows Light Theme ({theme:?}), got {cp_popup_bg:?}"
            );
        }
    }

    #[test]
    fn search_input_focuses_on_icon_click_and_respects_disabled_modal_state() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let palette = theme_palette(UiTheme::Graphite);
        let mut query = String::new();

        let run = |ctx: &egui::Context, enabled: bool, events: Vec<egui::Event>, q: &mut String| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            let mut text_rect = Rect::NOTHING;
            let mut has_focus = false;
            let out = ctx.run(input, |ctx| {
                sync_frame_font_weights(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let r = search_input(ui, q, "Поиск...", 220.0);
                        text_rect = r.rect;
                        has_focus = r.has_focus();
                    });
                });
            });
            (out, text_rect, has_focus)
        };

        let (_, text_rect, _) = run(&ctx, true, vec![], &mut query);
        // Point inside the magnifying glass icon to the left of the inner TextEdit.
        let icon_pt = Pos2::new(text_rect.left() - 12.0, text_rect.center().y);

        // 1. When disabled (behind foreground modal), hovering must NOT paint strong_border and click must NOT focus.
        let (out_dis, _, focus_dis) = run(
            &ctx,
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
            &mut query,
        );
        let _ = run(
            &ctx,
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
            &mut query,
        );
        let (_, _, focus_dis_after) = run(&ctx, false, vec![], &mut query);
        assert!(!focus_dis && !focus_dis_after, "disabled search_input must not steal focus on icon click");
        fn has_stroke_recursive(shape: &egui::Shape, col: Color32, pt: Pos2) -> bool {
            match shape {
                egui::Shape::Rect(rs) => rs.stroke.color == col && rs.rect.contains(pt),
                egui::Shape::Vec(v) => v.iter().any(|s| has_stroke_recursive(s, col, pt)),
                _ => false,
            }
        }
        let has_hover_stroke = out_dis
            .shapes
            .iter()
            .any(|cs| has_stroke_recursive(&cs.shape, palette.strong_border, icon_pt));
        assert!(!has_hover_stroke, "disabled search_input must not highlight hover border behind modal");
        assert_ne!(
            out_dis.platform_output.cursor_icon,
            egui::CursorIcon::Text,
            "disabled search_input must not show Text cursor behind modal"
        );

        // 2. After modal closes (widget renders enabled), clicking the magnifying glass icon must focus TextEdit.
        let _ = run(&ctx, true, vec![], &mut query);
        let (out_en_hov, _, _) = run(&ctx, true, vec![egui::Event::PointerMoved(icon_pt)], &mut query);
        assert_eq!(
            out_en_hov.platform_output.cursor_icon,
            egui::CursorIcon::Text,
            "hovering magnifying glass area of enabled search_input must show Text cursor"
        );
        let _ = run(
            &ctx,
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
            &mut query,
        );
        let _ = run(
            &ctx,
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
            &mut query,
        );
        let (_, _, focus_en) = run(&ctx, true, vec![], &mut query);
        assert!(focus_en, "clicking magnifying glass area of enabled search_input must focus TextEdit");
    }

    #[test]
    fn liquid_glass_palette_and_window_fill_remain_unchanged() {
        let p = theme_palette(UiTheme::LiquidGlass);
        assert!(p.glass && !p.quiet);
        assert_eq!(p.sidebar, Color32::from_rgba_premultiplied(9, 12, 18, 158));
        assert_eq!(p.canvas, Color32::from_rgba_premultiplied(7, 9, 14, 128));
        assert_eq!(p.card, Color32::from_rgba_premultiplied(12, 16, 24, 176));
        assert_eq!(p.track, Color32::from_rgba_premultiplied(9, 12, 18, 188));
        assert_eq!(p.control, Color32::from_rgba_premultiplied(24, 30, 42, 188));
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::LiquidGlass);
        assert_eq!(
            ctx.style().visuals.window_fill,
            Color32::from_rgba_premultiplied(24, 28, 36, 232)
        );
    }

    #[test]
    fn search_input_preserves_exact_frame_geometry_across_glass_and_solid_themes() {
        let mut sizes = Vec::new();
        for theme in [
            UiTheme::LiquidGlass,
            UiTheme::Graphite,
            UiTheme::QuietGraphite,
        ] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut query = String::new();
            let mut outer_rect = Rect::NOTHING;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    outer_rect = ui
                        .scope(|ui| {
                            let _ = search_input(ui, &mut query, "Поиск...", 220.0);
                        })
                        .response
                        .rect;
                });
            });
            sizes.push((theme, outer_rect.size()));
        }
        let glass_size = sizes[0].1;
        assert!(
            (glass_size.x - 220.0).abs() <= 0.1 && (glass_size.y - 30.0).abs() <= 0.1,
            "expected LiquidGlass search_input outer size 220x30, got {glass_size:?}"
        );
        for (theme, sz) in &sizes[1..] {
            assert!(
                (sz.x - glass_size.x).abs() <= 0.1 && (sz.y - glass_size.y).abs() <= 0.1,
                "{theme:?} search_input outer size {sz:?} must match LiquidGlass {glass_size:?} (no 2pt shrink)"
            );
        }
    }

    #[test]
    fn search_input_and_styled_text_input_ignore_overlapping_same_layer_clicks_and_disabled_hover() {
        // 1. Overlapping same-layer control over search_input must own click and not steal focus.
        {
            let ctx = egui::Context::default();
            configure_theme(&ctx, UiTheme::Graphite);
            let mut query = String::new();

            let run = |ctx: &egui::Context, events: Vec<egui::Event>, q: &mut String| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut outer_rect = Rect::NOTHING;
                let mut search_focused = false;
                let mut overlap_clicked = false;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let scope = ui.scope(|ui| search_input(ui, q, "Поиск...", 220.0));
                        outer_rect = scope.response.rect;
                        search_focused = scope.inner.has_focus();
                        // Same-layer control overlapping the magnifying glass icon & left padding.
                        let overlap_rect = Rect::from_min_size(
                            outer_rect.min,
                            Vec2::new(44.0, outer_rect.height()),
                        );
                        if ui
                            .put(overlap_rect, egui::Button::new("Top"))
                            .clicked()
                        {
                            overlap_clicked = true;
                        }
                    });
                });
                (out, outer_rect, search_focused, overlap_clicked)
            };

            let (_, outer_rect, _, _) = run(&ctx, vec![], &mut query);
            let icon_pt = Pos2::new(outer_rect.left() + 14.0, outer_rect.center().y);
            let _ = run(
                &ctx,
                vec![
                    egui::Event::PointerMoved(icon_pt),
                    egui::Event::PointerButton {
                        pos: icon_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let (_, _, focused_on_release, overlap_clicked) = run(
                &ctx,
                vec![
                    egui::Event::PointerMoved(icon_pt),
                    egui::Event::PointerButton {
                        pos: icon_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let (_, _, focused_after, _) = run(&ctx, vec![], &mut query);
            assert!(overlap_clicked, "overlapping same-layer button must receive click");
            assert!(
                !focused_on_release && !focused_after,
                "clicking an overlapping same-layer control must not steal focus into search_input"
            );
        }

        // 2. styled_text_input: overlapping same-layer control & disabled hover/click guard.
        {
            let ctx = egui::Context::default();
            configure_theme(&ctx, UiTheme::Graphite);
            let palette = theme_palette(UiTheme::Graphite);
            let mut val = String::new();

            let run = |ctx: &egui::Context,
                       enabled: bool,
                       with_overlap: bool,
                       events: Vec<egui::Event>,
                       v: &mut String| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut outer_rect = Rect::NOTHING;
                let mut focused = false;
                let mut overlap_clicked = false;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            let scope = ui.scope(|ui| {
                                styled_text_input(ui, v, "Ник...", 200.0, 30.0, false, None)
                            });
                            outer_rect = scope.response.rect;
                            focused = scope.inner.has_focus();
                            if with_overlap {
                                let overlap_rect = Rect::from_min_size(
                                    outer_rect.min,
                                    Vec2::new(40.0, outer_rect.height()),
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
                (out, outer_rect, focused, overlap_clicked)
            };

            let (_, outer_rect, _, _) = run(&ctx, true, false, vec![], &mut val);
            let pad_pt = Pos2::new(outer_rect.left() + 5.0, outer_rect.center().y);

            let has_rect_stroke = |shapes: &[egui::epaint::ClippedShape], col: Color32, pt: Pos2| {
                fn walk(shape: &egui::Shape, col: Color32, pt: Pos2) -> bool {
                    match shape {
                        egui::Shape::Rect(rs) => rs.stroke.color == col && rs.rect.contains(pt),
                        egui::Shape::Vec(v) => v.iter().any(|s| walk(s, col, pt)),
                        _ => false,
                    }
                }
                shapes.iter().any(|cs| walk(&cs.shape, col, pt))
            };
            // Disabled state: hovering must not paint strong_border or Text cursor and clicking must not focus.
            let (out_dis_hov, _, _, _) = run(
                &ctx,
                false,
                false,
                vec![egui::Event::PointerMoved(pad_pt)],
                &mut val,
            );
            let _ = run(
                &ctx,
                false,
                false,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let _ = run(
                &ctx,
                false,
                false,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let (_, _, focused_dis, _) = run(&ctx, false, false, vec![], &mut val);
            assert!(!focused_dis, "disabled styled_text_input must not gain focus");
            assert!(
                !has_rect_stroke(&out_dis_hov.shapes, palette.strong_border, pad_pt),
                "disabled styled_text_input must not highlight strong_border on hover"
            );
            assert_ne!(
                out_dis_hov.platform_output.cursor_icon,
                egui::CursorIcon::Text,
                "disabled styled_text_input must not show Text cursor on hover"
            );

            // Overlapping same-layer button over left padding must not focus styled_text_input.
            let _ = run(&ctx, true, true, vec![], &mut val);
            let _ = run(
                &ctx,
                true,
                true,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let (_, _, focused_rel, overlap_clicked) = run(
                &ctx,
                true,
                true,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let (_, _, focused_after, _) = run(&ctx, true, true, vec![], &mut val);
            assert!(overlap_clicked, "overlapping button over styled_text_input must receive click");
            assert!(
                !focused_rel && !focused_after,
                "clicking overlapping same-layer button must not steal focus into styled_text_input"
            );

            // Without overlap, clicking left padding of enabled styled_text_input must focus it.
            let _ = run(&ctx, true, false, vec![], &mut val);
            let _ = run(
                &ctx,
                true,
                false,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let _ = run(
                &ctx,
                true,
                false,
                vec![
                    egui::Event::PointerMoved(pad_pt),
                    egui::Event::PointerButton {
                        pos: pad_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let (_, _, focused_pad, _) = run(&ctx, true, false, vec![], &mut val);
            assert!(
                focused_pad,
                "clicking left padding of enabled styled_text_input must focus TextEdit"
            );
        }
    }

    #[test]
    fn search_input_clear_button_clears_text_and_accepts_typing_next_frame() {
        for theme in [
            UiTheme::Graphite,
            UiTheme::QuietGraphite,
        ] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut query = "Вескер".to_owned();

            let run = |ctx: &egui::Context, events: Vec<egui::Event>, q: &mut String| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 260.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut focused = false;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let r = search_input(ui, q, "Поиск...", 240.0);
                        focused = r.has_focus();
                    });
                });
                (out, focused)
            };

            let find_text = |out: &egui::FullOutput, want: &str| -> Option<Rect> {
                fn walk(shape: &egui::Shape, want: &str) -> Option<Rect> {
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

            let (out0, _) = run(&ctx, vec![], &mut query);
            let x_rect = find_text(&out0, "×")
                .unwrap_or_else(|| panic!("expected × clear button ({theme:?})"));
            let x_pt = x_rect.center();

            let _ = run(
                &ctx,
                vec![
                    egui::Event::PointerMoved(x_pt),
                    egui::Event::PointerButton {
                        pos: x_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let _ = run(
                &ctx,
                vec![
                    egui::Event::PointerMoved(x_pt),
                    egui::Event::PointerButton {
                        pos: x_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            assert!(
                query.is_empty(),
                "clicking × must clear query immediately ({theme:?}), got `{query}`"
            );

            // Next frame: typing characters must land immediately in search_input without re-clicking.
            let (_, focused_next) = run(
                &ctx,
                vec![egui::Event::Text("Нэнси".into())],
                &mut query,
            );
            assert!(
                focused_next,
                "search_input must retain focus on the frame after clicking × ({theme:?})"
            );
            assert_eq!(
                query, "Нэнси",
                "search_input must immediately accept typed characters on the next frame after × ({theme:?})"
            );
        }

        // Also verify clicking × inside an open ComboBox (CloseOnClickOutside, as in Winstreak)
        // clears text without dismissing the popup and immediately accepts typing on the next frame.
        {
            let ctx = egui::Context::default();
            configure_theme(&ctx, UiTheme::Graphite);
            let mut query = "Вескер".to_owned();
            let run_combo = |ctx: &egui::Context, events: Vec<egui::Event>, q: &mut String| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 360.0))),
                    system_theme: Some(egui::Theme::Light),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut combo_rect = Rect::NOTHING;
                let mut popup_open = false;
                let out = ctx.run(input, |ctx| {
                    sync_frame_font_weights(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let combo = egui::ComboBox::from_id_salt("clear_combo_regression")
                            .selected_text("Мор (The Blight)")
                            .width(240.0)
                            .height(260.0)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show_ui(ui, |ui| {
                                popup_open = true;
                                ui.set_min_width(248.0);
                                let _ = search_input(ui, q, "Поиск...", 248.0);
                                ui.add_space(6.0);
                                let _ = list_item_row(ui, false, "Нэнси Уилер", None);
                            });
                        combo_rect = combo.response.rect;
                    });
                });
                (out, combo_rect, popup_open)
            };
            let find_text = |out: &egui::FullOutput, want: &str| -> Option<Rect> {
                fn walk(shape: &egui::Shape, want: &str) -> Option<Rect> {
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
            let (_, combo_rect, _) = run_combo(&ctx, vec![], &mut query);
            let pt = combo_rect.center();
            let _ = run_combo(
                &ctx,
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let _ = run_combo(
                &ctx,
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let (out_open, _, open0) = run_combo(&ctx, vec![], &mut query);
            assert!(open0, "ComboBox popup must be open");
            let x_pt = find_text(&out_open, "×").expect("× inside ComboBox").center();
            let _ = run_combo(
                &ctx,
                vec![
                    egui::Event::PointerMoved(x_pt),
                    egui::Event::PointerButton {
                        pos: x_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            let (_, _, open_after_clear) = run_combo(
                &ctx,
                vec![
                    egui::Event::PointerMoved(x_pt),
                    egui::Event::PointerButton {
                        pos: x_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut query,
            );
            assert!(open_after_clear, "clicking × must not dismiss ComboBox popup");
            assert!(query.is_empty(), "clicking × inside ComboBox must clear query");
            let (_, _, open_next) =
                run_combo(&ctx, vec![egui::Event::Text("Нэнси".into())], &mut query);
            assert!(open_next, "ComboBox popup must remain open while typing after ×");
            assert_eq!(query, "Нэнси");
        }
    }

    #[test]
    fn liquid_glass_search_input_preserves_original_frame_and_interaction() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::LiquidGlass);
        let palette = theme_palette(UiTheme::LiquidGlass);
        let mut query = String::new();

        let run = |ctx: &egui::Context, events: Vec<egui::Event>, q: &mut String| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                system_theme: Some(egui::Theme::Light),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            let mut outer_rect = Rect::NOTHING;
            let mut focused = false;
            let out = ctx.run(input, |ctx| {
                sync_frame_font_weights(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let scope = ui.scope(|ui| search_input(ui, q, "Поиск...", 220.0));
                    outer_rect = scope.response.rect;
                    focused = scope.inner.has_focus();
                });
            });
            (out, outer_rect, focused)
        };

        let (_, outer_rect, _) = run(&ctx, vec![], &mut query);
        let icon_pt = Pos2::new(outer_rect.left() + 14.0, outer_rect.center().y);

        // Liquid Glass must preserve its pre-existing frame border and icon interaction
        // (no non-glass hover/focus stroke or icon click-to-focus override).
        let (out_hov, _, _) = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut query,
        );
        let _ = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut query,
        );
        let (_, _, focused_after) = run(&ctx, vec![], &mut query);
        assert!(
            !focused_after,
            "Liquid Glass search_input must keep its original icon interaction untouched"
        );
        let has_glass_border = out_hov.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::Shape::Rect(rs) if rs.fill == palette.track && rs.stroke.color == palette.border)
        });
        assert!(
            has_glass_border,
            "Liquid Glass search_input must keep original palette.track fill and palette.border stroke"
        );
    }

    #[test]
    fn search_and_styled_inputs_have_no_phantom_tab_stop_and_keep_focus_on_icon_reclick() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let mut q = String::new();
        let mut nick = String::new();

        let run = |ctx: &egui::Context,
                   events: Vec<egui::Event>,
                   q: &mut String,
                   nick: &mut String| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 220.0))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            let mut search_rect = Rect::NOTHING;
            let mut search_focused = false;
            let mut nick_focused = false;
            let _ = ctx.run(input, |ctx| {
                sync_frame_font_weights(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let s = ui.scope(|ui| search_input(ui, q, "Поиск...", 220.0));
                    search_rect = s.response.rect;
                    search_focused = s.inner.has_focus();
                    ui.add_space(6.0);
                    let n = styled_text_input(ui, nick, "Ник...", 220.0, 30.0, false, None);
                    nick_focused = n.has_focus();
                });
            });
            (search_rect, search_focused, nick_focused)
        };

        let (search_rect, _, _) = run(&ctx, vec![], &mut q, &mut nick);
        let icon_pt = Pos2::new(search_rect.left() + 14.0, search_rect.center().y);

        // 1. Focus search_input via icon click.
        let _ = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut q,
            &mut nick,
        );
        let _ = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut q,
            &mut nick,
        );
        let (_, sf0, nf0) = run(&ctx, vec![], &mut q, &mut nick);
        assert!(sf0 && !nf0, "initial icon click must focus search_input");

        // 2. Re-clicking the magnifying glass icon while search_input ALREADY has focus
        //    must keep search_input focused and ready to accept Cyrillic typing.
        let _ = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut q,
            &mut nick,
        );
        let _ = run(
            &ctx,
            vec![
                egui::Event::PointerMoved(icon_pt),
                egui::Event::PointerButton {
                    pos: icon_pt,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut q,
            &mut nick,
        );
        let (_, sf1, _) = run(&ctx, vec![egui::Event::Text("Вескер".into())], &mut q, &mut nick);
        assert!(sf1, "re-clicking icon of already-focused search_input must retain focus");
        assert_eq!(q, "Вескер", "already-focused search_input must accept Cyrillic after icon re-click");

        // 3. Clear search_input so no × button is present, refocus search_input, then press Tab ONCE:
        //    focus must jump directly to styled_text_input with ZERO phantom Tab stops from bg_resp.
        q.clear();
        let _ = run(&ctx, vec![], &mut q, &mut nick);
        let _ = run(
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut q,
            &mut nick,
        );
        let (_, sf2, nf2) = run(&ctx, vec![], &mut q, &mut nick);
        assert!(
            !sf2 && nf2,
            "single Tab from empty search_input must jump directly to styled_text_input (no phantom Tab stop)"
        );
    }

    #[test]
    fn clean_slider_double_click_exact_input_enter_commits_escape_cancels_and_clamps() {
        // 1. Pure parser covers suffixes, whitespace, clamping, and invalid text.
        assert_eq!(parse_slider_input("85", "%", 70, 100), Some(85));
        assert_eq!(parse_slider_input(" 85% ", "%", 70, 100), Some(85));
        assert_eq!(parse_slider_input("999", "%", 70, 100), Some(100));
        assert_eq!(parse_slider_input("10", "%", 70, 100), Some(70));
        assert_eq!(parse_slider_input("420 ms", " ms", 180, 750), Some(420));
        assert_eq!(parse_slider_input("420 мс", " мс", 180, 750), Some(420));
        assert_eq!(parse_slider_input("16 px", " px", 4, 36), Some(16));
        assert_eq!(parse_slider_input("85.0", "%", 70, 100), Some(85));
        assert_eq!(parse_slider_input("85,5%", "%", 70, 100), Some(86));
        assert_eq!(parse_slider_input("", "%", 70, 100), None);
        assert_eq!(parse_slider_input("NaN", "%", 70, 100), None);
        assert_eq!(parse_slider_input("inf", "%", 70, 100), None);
        assert_eq!(parse_slider_input("1e2", "%", 70, 100), None);
        assert_eq!(parse_slider_input("abc", "%", 70, 100), None);
        assert_eq!(parse_slider_input("85abc", "%", 70, 100), None);

        // 2. Full egui double-click / Enter / Escape / clamp / invalid cycle across all 3 themes.
        for theme in [
            UiTheme::Graphite,
            UiTheme::LiquidGlass,
            UiTheme::QuietGraphite,
        ] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            set_lang(&ctx, UiLang::Ru);
            let mut val = 90_i32;
            let mut t = 0.0_f64;

            let run = |ctx: &egui::Context,
                       t: &mut f64,
                       events: Vec<egui::Event>,
                       val: &mut i32|
             -> (egui::FullOutput, bool) {
                *t += 0.04;
                let mut changed = false;
                let mut input = egui::RawInput {
                    time: Some(*t),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 120.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        changed = clean_slider(ui, val, 70..=100, "%", 160.0);
                    });
                });
                (out, changed)
            };

            let find_text_rect = |out: &egui::FullOutput, needle: &str| -> Option<Rect> {
                fn walk(s: &egui::Shape, needle: &str, found: &mut Option<Rect>) {
                    match s {
                        egui::Shape::Text(t) if t.galley.job.text == needle => {
                            *found = Some(t.visual_bounding_rect());
                        }
                        egui::Shape::Vec(v) => {
                            for c in v {
                                walk(c, needle, found);
                            }
                        }
                        _ => {}
                    }
                }
                let mut found = None;
                for cs in &out.shapes {
                    walk(&cs.shape, needle, &mut found);
                }
                found
            };

            let dbl_click = |ctx: &egui::Context, t: &mut f64, pt: Pos2, val: &mut i32| {
                for _ in 0..2 {
                    let _ = run(
                        ctx,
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
                        val,
                    );
                    let _ = run(
                        ctx,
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
                        val,
                    );
                }
            };

            // Initial display shows "90%"
            let (out0, _) = run(&ctx, &mut t, vec![], &mut val);
            let pill_pt = find_text_rect(&out0, "90%")
                .expect("slider readout pill must render '90%'")
                .center();

            // Single click must NOT enter edit mode (typing must not mutate val)
            let _ = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(pill_pt),
                    egui::Event::PointerButton {
                        pos: pill_pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            let _ = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(pill_pt),
                    egui::Event::PointerButton {
                        pos: pill_pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
            );
            t += 0.5; // exceed double-click window
            assert!(!ctx.wants_keyboard_input(), "single click must not open keyboard edit ({theme:?})");

            // Double-click -> frame to focus & select all -> type "85" (val stays 90 mid-typing) -> Enter commits 85!
            dbl_click(&ctx, &mut t, pill_pt, &mut val);
            let _ = run(&ctx, &mut t, vec![], &mut val);
            assert!(ctx.wants_keyboard_input(), "double-click must focus exact input ({theme:?})");
            let (_, ch_mid) = run(&ctx, &mut t, vec![egui::Event::Text("85".into())], &mut val);
            assert!(!ch_mid && val == 90, "typing must not commit before Enter ({theme:?})");
            let (_, ch_enter) = run(
                &ctx,
                &mut t,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut val,
            );
            assert!(ch_enter && val == 85, "Enter must commit exact value 85 ({theme:?}), got {val}");
            assert!(!ctx.wants_keyboard_input(), "Enter must close exact input ({theme:?})");

            // Double-click -> type "98" -> Escape cancels and preserves 85!
            t += 0.5;
            let (out_85, _) = run(&ctx, &mut t, vec![], &mut val);
            let pt_85 = find_text_rect(&out_85, "85%").expect("85% pill").center();
            dbl_click(&ctx, &mut t, pt_85, &mut val);
            let _ = run(&ctx, &mut t, vec![], &mut val);
            assert!(ctx.wants_keyboard_input(), "2nd double-click must open exact input ({theme:?})");
            let _ = run(&ctx, &mut t, vec![egui::Event::Text("98".into())], &mut val);
            let (_, ch_esc) = run(
                &ctx,
                &mut t,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut val,
            );
            assert!(!ch_esc && val == 85, "Escape must cancel exact input and preserve 85 ({theme:?}), got {val}");
            assert!(!ctx.wants_keyboard_input(), "Escape must close exact input ({theme:?})");

            // Double-click -> type "999" -> Enter clamps cleanly to 100!
            t += 0.5;
            let (out_85b, _) = run(&ctx, &mut t, vec![], &mut val);
            let pt_85b = find_text_rect(&out_85b, "85%").expect("85% pill again").center();
            dbl_click(&ctx, &mut t, pt_85b, &mut val);
            let _ = run(&ctx, &mut t, vec![], &mut val);
            assert!(ctx.wants_keyboard_input(), "3rd double-click must open exact input ({theme:?})");
            let _ = run(&ctx, &mut t, vec![egui::Event::Text("999".into())], &mut val);
            let (_, ch_clamp) = run(
                &ctx,
                &mut t,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut val,
            );
            assert!(ch_clamp && val == 100, "Enter must clamp out-of-range value to 100 ({theme:?}), got {val}");
            assert!(!ctx.wants_keyboard_input(), "Enter after clamp must close exact input ({theme:?})");

            // Double-click -> type invalid "xyz" -> Enter safely reverts to 100!
            t += 0.5;
            let (out_100, _) = run(&ctx, &mut t, vec![], &mut val);
            let pt_100 = find_text_rect(&out_100, "100%").expect("100% pill").center();
            dbl_click(&ctx, &mut t, pt_100, &mut val);
            let _ = run(&ctx, &mut t, vec![], &mut val);
            assert!(ctx.wants_keyboard_input(), "4th double-click must open exact input ({theme:?})");
            let _ = run(&ctx, &mut t, vec![egui::Event::Text("xyz".into())], &mut val);
            let (_, ch_inv) = run(
                &ctx,
                &mut t,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut val,
            );
            assert!(!ch_inv && val == 100, "invalid text on Enter must revert to 100 ({theme:?}), got {val}");
            assert!(!ctx.wants_keyboard_input(), "Enter after invalid text must close exact input ({theme:?})");
        }
    }

    #[test]
    fn reset_default_button_appears_only_when_modified_shows_default_tooltip_and_restores_value() {
        for lang in [UiLang::Ru, UiLang::En] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, UiTheme::QuietGraphite);
            set_lang(&ctx, lang);
            let mut val = 100_i32;
            let mut flag = true;
            let mut t = 0.0_f64;

            let run = |ctx: &egui::Context,
                       t: &mut f64,
                       events: Vec<egui::Event>,
                       val: &mut i32,
                       flag: &mut bool|
             -> (egui::FullOutput, bool, bool, Option<Rect>) {
                *t += 0.4;
                let mut val_changed = false;
                let mut flag_changed = false;
                let mut val_reset_rect = None;
                let mut input = egui::RawInput {
                    time: Some(*t),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 200.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        setting_row(ui, "HUD Scale", None, None, |ui| {
                            val_changed |= clean_slider(ui, val, 70..=100, "%", 160.0);
                            if *val != 100 {
                                let r = ui.scope(|ui| {
                                    if reset_value_button(ui, val, 100, "100%") {
                                        val_changed = true;
                                    }
                                });
                                val_reset_rect = Some(r.response.rect);
                            }
                        });
                        flag_changed = setting_toggle_row_reset(ui, "Auto Detect", None, None, flag, true);
                    });
                });
                (out, val_changed, flag_changed, val_reset_rect)
            };

            // At defaults: no reset button rendered!
            let (_, _, _, vr0) = run(&ctx, &mut t, vec![], &mut val, &mut flag);
            assert!(vr0.is_none(), "reset button must NOT appear when value matches default");

            // Modify both values: reset button appears, hovering shows default value in tooltip, clicking resets!
            val = 80;
            flag = false;
            let (_, _, _, vr1) = run(&ctx, &mut t, vec![], &mut val, &mut flag);
            let btn_rect = vr1.expect("reset button must appear when value differs from default");

            // Hover reset button and verify tooltip displays the default value "100%".
            let _ = run(&ctx, &mut t, vec![egui::Event::PointerMoved(btn_rect.center())], &mut val, &mut flag);
            let (out_hover, _, _, _) =
                run(&ctx, &mut t, vec![egui::Event::PointerMoved(btn_rect.center())], &mut val, &mut flag);
            let mut texts = Vec::new();
            fn collect(s: &egui::Shape, out: &mut Vec<String>) {
                match s {
                    egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                    egui::Shape::Vec(v) => v.iter().for_each(|c| collect(c, out)),
                    _ => {}
                }
            }
            for cs in &out_hover.shapes {
                collect(&cs.shape, &mut texts);
            }
            let joined = texts.join(" ");
            let expected_tip = if lang.is_en() {
                "Reset to default (100%)"
            } else {
                "Сбросить к стандартному (100%)"
            };
            assert!(
                joined.contains(expected_tip),
                "hovering ↺ must show default value tooltip {expected_tip:?}, got {joined:?}"
            );

            // Click reset button -> restores val to 100 and disappears!
            let _ = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(btn_rect.center()),
                    egui::Event::PointerButton {
                        pos: btn_rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
                &mut flag,
            );
            let (_, vc, _, _) = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(btn_rect.center()),
                    egui::Event::PointerButton {
                        pos: btn_rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut val,
                &mut flag,
            );
            assert!(vc && val == 100, "clicking ↺ must restore default 100, got {val}");
            let (_, _, _, vr_after) = run(&ctx, &mut t, vec![], &mut val, &mut flag);
            assert!(vr_after.is_none(), "reset button must vanish once restored to default");
        }
    }

    #[test]
    fn clean_slider_closes_stale_edit_after_tab_switch_and_isolates_sibling_ids() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, UiLang::Ru);
        let mut val_a = 90_i32;
        let mut val_b = 80_i32;
        let mut show_sliders = true;
        let mut t = 0.0_f64;

        let run = |ctx: &egui::Context,
                   t: &mut f64,
                   events: Vec<egui::Event>,
                   show: bool,
                   a: &mut i32,
                   b: &mut i32|
         -> egui::FullOutput {
            *t += 0.04;
            let mut input = egui::RawInput {
                time: Some(*t),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 180.0))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if show {
                        let _ = clean_slider(ui, a, 70..=100, "%", 140.0);
                        let _ = clean_slider(ui, b, 70..=100, "%", 140.0);
                    } else {
                        ui.label("Other tab");
                    }
                });
            })
        };

        let find_text = |out: &egui::FullOutput, needle: &str| -> Option<Rect> {
            fn walk(s: &egui::Shape, needle: &str, found: &mut Option<Rect>) {
                match s {
                    egui::Shape::Text(t) if t.galley.job.text == needle => {
                        *found = Some(t.visual_bounding_rect());
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, needle, found)),
                    _ => {}
                }
            }
            let mut found = None;
            for cs in &out.shapes {
                walk(&cs.shape, needle, &mut found);
            }
            found
        };

        let out0 = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        let pill_a = find_text(&out0, "90%").expect("slider A pill");
        assert!(find_text(&out0, "80%").is_some(), "slider B pill");

        // Double-click slider A -> ONLY slider A opens edit; slider B stays "80%"!
        for _ in 0..2 {
            let _ = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(pill_a.center()),
                    egui::Event::PointerButton {
                        pos: pill_a.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                show_sliders,
                &mut val_a,
                &mut val_b,
            );
            let _ = run(
                &ctx,
                &mut t,
                vec![
                    egui::Event::PointerMoved(pill_a.center()),
                    egui::Event::PointerButton {
                        pos: pill_a.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                show_sliders,
                &mut val_a,
                &mut val_b,
            );
        }
        let out_edit = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        assert!(ctx.wants_keyboard_input(), "slider A must enter text edit");
        assert!(
            find_text(&out_edit, "80%").is_some(),
            "sibling slider B must NOT open edit mode when slider A is double-clicked"
        );

        // Simulate switching tabs (sliders unmounted for 2 frames) then returning:
        show_sliders = false;
        let _ = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        let _ = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        show_sliders = true;
        let _ = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        let out_back = run(&ctx, &mut t, vec![], show_sliders, &mut val_a, &mut val_b);
        assert!(
            !ctx.wants_keyboard_input() && find_text(&out_back, "90%").is_some(),
            "returning from another tab must cleanly exit stale slider edit mode back to '90%'"
        );
        assert_eq!(val_a, 90);
    }

    #[test]
    fn disclosure_row_toggles_persists_force_open_and_fits_narrow_widths_in_all_themes() {
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            let mut t = 0.0f64;

            let run = |events: Vec<egui::Event>,
                       width: f32,
                       force_open: bool,
                       t: &mut f64,
                       body_rendered: &mut bool|
             -> (egui::FullOutput, bool) {
                *t += 0.05;
                let mut input = egui::RawInput {
                    time: Some(*t),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 320.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(1.0);
                let mut is_open = false;
                *body_rendered = false;
                let mut inner_spacing_x = 0.0_f32;
                let mut outer_spacing_x = 0.0_f32;
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        settings_group(ui, |ui| {
                            outer_spacing_x = ui.spacing().item_spacing.x;
                            is_open = disclosure_row(
                                ui,
                                "test_disclosure",
                                "Advanced OCR & Custom Options",
                                Some("Tab · Auto · 100%"),
                                false,
                                force_open,
                                |ui| {
                                    *body_rendered = true;
                                    inner_spacing_x = ui.spacing().item_spacing.x;
                                    ui.horizontal(|ui| {
                                        ui.label("Hidden inner control");
                                        ui.label("Sibling control");
                                    });
                                },
                            );
                        });
                    });
                });
                if *body_rendered {
                    assert!(
                        (inner_spacing_x - outer_spacing_x).abs() < 0.01 && inner_spacing_x >= 6.0,
                        "{theme:?}: disclosure_row must preserve parent item_spacing.x (outer={outer_spacing_x}, inner={inner_spacing_x})"
                    );
                }
                (out, is_open)
            };

            let find_txt = |out: &egui::FullOutput, needle: &str| -> Option<Rect> {
                fn walk(s: &egui::Shape, needle: &str, found: &mut Option<Rect>) {
                    match s {
                        egui::Shape::Text(t) if t.galley.job.text == needle => {
                            *found = Some(t.visual_bounding_rect());
                        }
                        egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, needle, found)),
                        _ => {}
                    }
                }
                let mut f = None;
                for cs in &out.shapes {
                    walk(&cs.shape, needle, &mut f);
                }
                f
            };

            // 1. Collapsed by default: summary visible, body NOT rendered.
            let mut body = false;
            let (out0, open0) = run(vec![], 480.0, false, &mut t, &mut body);
            assert!(!open0 && !body, "{theme:?}: should start collapsed");
            let title_r = find_txt(&out0, "Advanced OCR & Custom Options").expect("disclosure title");
            assert!(
                find_txt(&out0, "Tab · Auto · 100%").is_some(),
                "{theme:?}: summary should be visible when collapsed"
            );
            assert!(find_txt(&out0, "Hidden inner control").is_none());

            // 2. Clicking header opens disclosure and renders body.
            let pt = title_r.center();
            let _ = run(
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                480.0,
                false,
                &mut t,
                &mut body,
            );
            let _ = run(
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                480.0,
                false,
                &mut t,
                &mut body,
            );
            let (out1, open1) = run(vec![], 480.0, false, &mut t, &mut body);
            assert!(open1 && body, "{theme:?}: clicking disclosure must open body");
            assert!(find_txt(&out1, "Hidden inner control").is_some());
            assert!(
                find_txt(&out1, "Tab · Auto · 100%").is_none(),
                "{theme:?}: collapsed summary should hide when expanded"
            );

            // 3. Clicking again collapses it.
            let _ = run(
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                480.0,
                false,
                &mut t,
                &mut body,
            );
            let _ = run(
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                480.0,
                false,
                &mut t,
                &mut body,
            );
            let (_, open2) = run(vec![], 480.0, false, &mut t, &mut body);
            assert!(!open2 && !body, "{theme:?}: second click must collapse disclosure");

            // 4. force_open opens and persists on the next frame without force_open.
            let (_, open_forced) = run(vec![], 480.0, true, &mut t, &mut body);
            assert!(open_forced && body, "{theme:?}: force_open must expand immediately");
            let (_, open_persisted) = run(vec![], 480.0, false, &mut t, &mut body);
            assert!(
                open_persisted && body,
                "{theme:?}: force_open expansion must persist after jump completes"
            );

            // 5. Narrow width (240px) truncates cleanly with ellipsis and never overflows viewport.
            let (out_narrow, _) = run(vec![], 240.0, false, &mut t, &mut body);
            let mut narrow_rects = Vec::new();
            fn walk_prefix(s: &egui::Shape, out: &mut Vec<Rect>) {
                match s {
                    egui::Shape::Text(t) if t.galley.job.text.starts_with("Advanced") => {
                        out.push(t.visual_bounding_rect());
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk_prefix(c, out)),
                    _ => {}
                }
            }
            for cs in &out_narrow.shapes {
                walk_prefix(&cs.shape, &mut narrow_rects);
            }
            let r = narrow_rects.into_iter().next().expect("narrow disclosure title");
            assert!(
                r.right() <= 240.0,
                "{theme:?}: disclosure title overflowed narrow viewport: {r:?}"
            );
        }
    }

    #[test]
    fn disclosure_row_stays_open_mid_edit_auto_opens_on_rising_edge_and_persists_force_open() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        let mut t = 0.0f64;

        let run_disc = |id_salt: &str,
                        default_open: bool,
                        force_open: bool,
                        events: Vec<egui::Event>,
                        t: &mut f64|
         -> (egui::FullOutput, bool) {
            *t += 0.05;
            let mut input = egui::RawInput {
                time: Some(*t),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 260.0))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            let mut is_open = false;
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    is_open = disclosure_row(
                        ui,
                        id_salt,
                        "Custom Relay & Folder",
                        Some("Active"),
                        default_open,
                        force_open,
                        |ui| {
                            ui.label("Editable Body");
                        },
                    );
                });
            });
            (out, is_open)
        };

        let find_title = |out: &egui::FullOutput| -> Rect {
            fn walk(s: &egui::Shape, found: &mut Option<Rect>) {
                match s {
                    egui::Shape::Text(txt) if txt.galley.job.text == "Custom Relay & Folder" => {
                        *found = Some(txt.visual_bounding_rect());
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, found)),
                    _ => {}
                }
            }
            let mut found = None;
            for cs in &out.shapes {
                walk(&cs.shape, &mut found);
            }
            found.expect("disclosure title rect")
        };

        // 1. Starts open via default_open=true (e.g. non-empty custom Relay URL);
        //    clearing the field transitions default_open true -> false and MUST keep it open!
        let (out0, open0) = run_disc("mid_edit", true, false, vec![], &mut t);
        assert!(open0, "first render with default_open=true must open");
        let (_, open1) = run_disc("mid_edit", false, false, vec![], &mut t);
        assert!(
            open1,
            "clearing a field (default_open true -> false) must NOT slam disclosure shut mid-editing"
        );

        // 2. User manually collapses while default_open=false, then default_open rises false -> true:
        //    rising edge MUST auto-open it!
        let pt = find_title(&out0).center();
        for pressed in [true, false] {
            let _ = run_disc(
                "mid_edit",
                false,
                false,
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut t,
            );
        }
        let (_, collapsed) = run_disc("mid_edit", false, false, vec![], &mut t);
        assert!(!collapsed, "manual click must collapse disclosure");

        let (_, risen) = run_disc("mid_edit", true, false, vec![], &mut t);
        assert!(
            risen,
            "rising edge (default_open false -> true) must auto-open previously collapsed disclosure"
        );

        // 3. User manually collapses while default_open stays true -> true: must stay collapsed (no re-snap).
        for pressed in [true, false] {
            let _ = run_disc(
                "mid_edit",
                true,
                false,
                vec![
                    egui::Event::PointerMoved(pt),
                    egui::Event::PointerButton {
                        pos: pt,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut t,
            );
        }
        let (_, stay_closed) = run_disc("mid_edit", true, false, vec![], &mut t);
        assert!(
            !stay_closed,
            "staying default_open=true must respect user's manual collapse"
        );

        // 4. force_open persists even when initially open via default_open=true and then both drop to false.
        let (_, open_f0) = run_disc("force_with_def", true, true, vec![], &mut t);
        assert!(open_f0);
        let (_, open_f1) = run_disc("force_with_def", false, false, vec![], &mut t);
        assert!(
            open_f1,
            "force_open when default_open was already true must persist across subsequent frames"
        );
    }
}