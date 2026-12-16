mod rendering_tests {
    use eframe::egui;
    use egui::emath::GuiRounding;
    use egui::{Color32, Pos2, Rect, Vec2};

    use super::super::controls::glass_switch_colors;
    use super::super::surfaces::{glass_surface, lerp_color, list_item_row, search_input};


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
}