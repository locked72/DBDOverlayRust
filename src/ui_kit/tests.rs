mod rendering_tests {
    use eframe::egui;
    use egui::emath::GuiRounding;
    use egui::{Color32, Pos2, Rect, Vec2};

    use super::super::controls::{
        clean_slider, glass_switch_colors, quiet_switch_colors, secondary_button, segmented,
        setting_row, setting_row_recommended, setting_toggle_row_recommended, toggle_switch,
    };
    use super::super::nav_icons::{
        sidebar_nav_grouped, sidebar_nav_grouped_with_gl_lens, NavIcon, SidebarNavItem,
    };
    use super::super::surfaces::{
        glass_surface, lerp_color, list_item_row, recommended_badge, recommended_badge_colors,
        search_input, settings_group,
    };
    use super::super::theme::{configure_theme, set_show_recommendations, theme_palette};
    use crate::config::UiTheme;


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
}