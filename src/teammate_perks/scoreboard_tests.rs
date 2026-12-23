use super::*;
fn sample(name: &str) -> Frame {
    let image = image::open(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/teammate-perks/{name}.png"))).unwrap().to_rgba8();
    let mut bgra = image.into_raw();
    for p in bgra.chunks_exact_mut(4) { p.swap(0, 2); }
    Frame::from_bgra(1920, 1080, bgra)
}

fn eyrie_scoreboard(png: &[u8]) -> Frame {
    let image = image::load_from_memory(png).unwrap().into_rgba8();
    let mut frame = Frame::from_bgra(1920, 1080, vec![65; 1920 * 1080 * 4]);
    for (x, y, pixel) in image.enumerate_pixels() {
        let offset = (((165 + y) * 1920 + 565 + x) * 4) as usize;
        frame.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    frame
}

fn assert_full_eyrie_read(frame: &Frame) {
    let analysis = analyze_tab_scoreboard(frame, 100);
    let counts: Vec<_> = analysis.rows.iter().map(|row| row.tiles.iter().flatten().count()).collect();
    assert_eq!(analysis.fitted_scale, Some(1.0));
    assert_eq!(counts, [4, 4, 4]);
}

#[test]
fn ormond_meg_keeps_all_four_scoreboard_perks() {
    let frame = eyrie_scoreboard(include_bytes!("../../tests/fixtures/teammate-perks/ormond-tab.png"));
    let result = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(result.read_perks, 12);
    assert_eq!(result.rows[0].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_d_j_vu"));
    assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
}

#[test]
fn bright_eyrie_scoreboard_reads_all_four_perks_per_teammate() {
    let frame = eyrie_scoreboard(include_bytes!("../../tests/fixtures/teammate-perks/eyrie-bright-tab.png"));
    assert_full_eyrie_read(&frame);
}

#[test]
fn eyrie_scoreboard_over_bright_backdrop_does_not_fit_the_wrong_scale() {
    // The same screen blended with the matching gameplay crop to simulate the Tab transition.
    let frame = eyrie_scoreboard(include_bytes!("../../tests/fixtures/teammate-perks/eyrie-tab-transition.png"));
    assert_full_eyrie_read(&frame);
}

#[test]
fn reported_scoreboard_resolves_to_builtin_perk_artwork() {
    let fixture = image::load_from_memory(include_bytes!("../../tests/fixtures/teammate-perks/wreckers-tab.png"))
        .unwrap().into_rgba8();
    let mut screen = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
    image::imageops::replace(&mut screen, &fixture, 583, 178);
    let mut bgra = screen.into_raw();
    for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let frame = Frame::from_bgra(1920, 1080, bgra);
    let raw = analyze_tab_scoreboard(&frame, 100);
    let scores: Vec<_> = raw.rows.iter().flat_map(|row| row.tiles.iter())
        .map(|tile| tile.as_ref().and_then(crate::perk_artwork::match_details)).collect();
    let processed = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(processed.read_perks, 12, "{scores:?}");
    let ids: Vec<_> = processed.rows.iter().flat_map(|row| row.tiles.iter().flatten())
        .map(|tile| tile.catalog_id.unwrap()).collect();
    assert_eq!(ids, [
        "perk_survivor_plot_twist", "perk_survivor_decisive_strike", "perk_survivor_resilience", "perk_survivor_dead_hard",
        "perk_survivor_lithe", "perk_survivor_d_j_vu", "perk_survivor_resilience", "perk_survivor_decisive_strike",
        "perk_survivor_smash_hit", "perk_survivor_sole_survivor", "perk_survivor_any_means_necessary",
        "perk_survivor_cross_examination",
    ]);
}

#[test]
fn reported_letter_fragments_cannot_be_promoted_to_perk_icons() {
    let fixture = image::load_from_memory(include_bytes!("../../tests/fixtures/teammate-perks/wreckers-text.png"))
        .unwrap().into_rgba8();
    let (w, h) = fixture.dimensions();
    let mut bgra = fixture.into_raw();
    for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let frame = Frame::from_bgra(w, h, bgra);
    for (x, y) in [(39, 20), (17, 42)] {
        let tile = capture_diamond_tile(&frame, x, y, 17).unwrap();
        assert!(crate::perk_artwork::resolve(&tile).is_none(),
            "letter fragment looked like {:?}", crate::perk_artwork::match_details(&tile));
    }
    let tile = capture_diamond_tile(&frame, 39, 20, 17).unwrap();
    let mut state = TeammatePerksState::new();
    state.slots[1] = Some(TeammateSlotPerks { tiles: [Some(tile), None, None, None] });
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let (rendered, ..) = render_teammate_perks_overlay(&cfg, &state, None).unwrap();
    state.slots[1].as_mut().unwrap().tiles[0] = None;
    let (empty, ..) = render_teammate_perks_overlay(&cfg, &state, None).unwrap();
    assert_eq!(rendered.data(), empty.data(), "raw text must render exactly like an unknown slot");
}

#[test]
fn a_corrected_owner_cannot_inherit_a_missing_perk_from_a_conflicting_owner() {
    let frame = sample("pair02");
    let mut state = TeammatePerksState::new();
    let mut first = analyze_tab_scoreboard(&frame, 100);
    for (row, slot) in first.rows.iter_mut().zip([1, 2, 3]) {
        row.name_slot = Some(slot);
    }
    state.apply_tab_analysis(first);

    let mut correction = analyze_tab_scoreboard(&frame, 100);
    for (row, slot) in correction.rows.iter_mut().zip([2, 1, 3]) {
        row.name_slot = Some(slot);
    }
    correction.rows[0].tiles[0] = None;
    state.apply_tab_analysis(correction);
    assert!(state.slots[2].as_ref().unwrap().tiles[0].is_none());
}

#[test]
fn scoreboard_rejects_red_notification_text_and_recovers_the_true_perk() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/teammate-perks");
    let scoreboard = image::open(root.join("terrifier-scoreboard-perks.png")).unwrap().into_rgba8();
    let notification = image::open(root.join("terrifier-invalid-perk.png")).unwrap().into_rgba8();
    let mut clean = Frame::from_bgra(1920, 1080, vec![48; 1920 * 1080 * 4]);
    for (x, y, pixel) in scoreboard.enumerate_pixels() {
        let offset = (((178 + y) * 1920 + 583 + x) * 4) as usize;
        clean.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    let clean_read = analyze_tab_scoreboard(&clean, 100);
    assert_eq!(clean_read.rows.len(), 3);
    assert_eq!(clean_read.read_perks, 12);
    let expected_perk = clean_read.rows[1].tiles[1].as_ref().unwrap().rgba.clone();

    let mut obscured = clean;
    for dy in -18i32..=18 {
        for dx in -18i32..=18 {
            if dx.abs() + dy.abs() <= 18 {
                let pixel = notification.get_pixel((21 + dx) as u32, (23 + dy) as u32);
                let offset = (((484 + dy) * 1920 + 798 + dx) * 4) as usize;
                obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
    }
    let read = analyze_tab_scoreboard(&obscured, 100);
    assert_eq!(read.rows.len(), 3);
    assert_eq!(read.read_perks, 11);
    assert!(read.rows[1].tiles[1].is_none(), "notification text cannot replace a perk");
    for (before, after) in clean_read.rows.iter().zip(&read.rows) {
        for (expected, captured) in before.tiles.iter().zip(&after.tiles) {
            if let Some(captured) = captured {
                assert_eq!(expected.as_ref().unwrap().rgba, captured.rgba, "other perks must stay aligned");
            }
        }
    }
    let mut state = TeammatePerksState::new();
    state.apply_tab_analysis(read);
    state.apply_tab_analysis(clean_read);
    assert_eq!(state.pending_rows[1].tiles[1].as_ref().unwrap().rgba, expected_perk);
}

#[test]
fn cluster_separates_diamonds_within_and_between_hud_rows() {
    for size in 0..3 {
        for scale in [0.65, 1.0, 1.15, 1.5] {
            let (diameter, x, y) = perk_layout_metrics(false, size, scale);
            assert!(2.0 * y - diameter >= 3.0 * scale);
            assert!((88.5 * scale) - 2.0 * y - diameter >= 3.0 * scale);
            assert!(x + y - diameter >= 3.0 * scale);
            assert!(2.0 * x - diameter >= 3.0 * scale);
        }
    }
}

#[test]
fn large_row_fits_four_sixty_pixel_icons_clear_of_the_hud() {
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let cfg = Config { tp_enabled: true, tp_layout_mode: 0, tp_size_mode: 1,
                       tp_position_mode: 1, ..Config::default() };
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
    let (image, x, _) = render_teammate_perks_overlay(&cfg, &tp, Some(game)).unwrap();
    assert_eq!(x - vx, 330);
    assert_eq!(image.width(), 60 * 4 + 4 * 3 + 14);
}

#[test]
fn live_match_recovers_late_portrait_and_keeps_perks_already_assigned() {
    let hud = sample("live-hudslice");
    let tab = sample("live-tabslice");
    let mut tp = TeammatePerksState::new();

    // Ash's HUD portrait is covered by a hook icon in this frame, and
    // Geralt was occluded just before the read. Only Eleven is available.
    tp.update_hud_portraits(&hud, 100, [false, true, true, false]);
    assert!(tp.try_read_tab_scoreboard(&tab, 100));
    assert!(tp.slots[1].is_none() && tp.slots[2].is_none());
    assert_eq!(tp.slots[3].as_ref().unwrap().tiles.iter().flatten().count(), 4);

    assert!(tp.has_full_scoreboard_read());
    // An OCR job started on an older frame may return after Eleven was assigned.
    let mut stale = [None; 4];
    let row = tp.pending_rows.iter().position(|row| row.bound_slot.is_none()).unwrap();
    stale[row] = Some(3);
    assert!(!tp.apply_lazy_name_slots(stale));
    assert!(tp.pending_rows[row].name_slot.is_none());
    assert!(tp.update_hud_portraits(&hud, 100, [false, false, true, false]));
    assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    assert_eq!(tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    assert!(tp.scoreboard_read_complete());
    assert!(tp.clear_if_match_ended());
    assert!(tp.pending_rows.is_empty() && !tp.any_assigned());
}

#[test]
fn injured_live_portrait_recovers_the_correct_loadout() {
    let mut tp = TeammatePerksState::new();
    let hud = sample("live-hudslice-injured");
    let tab = sample("live-tabslice");
    tp.update_hud_portraits(&hud, 100, [false; 4]);
    assert!(tp.try_read_tab_scoreboard(&tab, 100));
    assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    // First perk in Geralt's row: mirrored white figure over a low horizontal stripe.
    let tile = tp.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap();
    let original = capture_diamond_tile(&tab, 744, 597, 26).unwrap();
    let mut original_match = false;
    for dy in -4..=4 {
        for dx in -4..=4 {
            let candidate = capture_diamond_tile(&tab, 744 + dx, 597 + dy, 26).unwrap();
            original_match |= candidate.rgba == tile.rgba;
        }
    }
    assert!(original_match || original.rgba == tile.rgba, "the injured slot got the wrong Tab row");
}

#[test]
fn game_exit_forgets_cached_portraits_before_next_scoreboard() {
    let frame = sample("pair02");
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(tp.clear_if_match_ended());
    assert!(!tp.try_read_tab_scoreboard(&frame, 100));
    assert!(!tp.any_assigned());
    tp.clear();
    tp.toggle_demo();
    assert!(!tp.clear_if_match_ended() && tp.any_assigned());
}

#[test]
fn delayed_hud_resolves_only_visible_portraits() {
    let frame = sample("pair02");
    let mut tp = TeammatePerksState::new();
    assert!(!tp.try_read_tab_scoreboard(&frame, 100));
    assert!(!tp.any_assigned());
    assert!(tp.update_hud_portraits(&frame, 100, [false, true, false, false]));
    assert!(tp.slots[1].is_some(), "the two known teammates determine the only occluded owner");
    assert!(tp.slots[2].is_some() && tp.slots[3].is_some());
    assert!(!tp.update_hud_portraits(&frame, 100, [false; 4]));
    assert!(tp.slots[1].is_some());
    assert!(!tp.unresolved_rows);
}

#[test]
fn real_duplicate_portraits_get_their_own_perks_by_name() {
    let tab = sample("10_3_duplicate_portraits_tab");
    let hud = sample("10_3_duplicate_portraits_hud");
    let mut state = TeammatePerksState::new();
    state.update_hud_portraits(&hud, 100, [false; 4]);
    let mut analysis = analyze_tab_scoreboard(&tab, 100);
    let old = state.apply_tab_analysis(analyze_tab_scoreboard(&tab, 100));
    assert_eq!((old.read_perks, old.assigned_perks), (12, 4));
    let ocr = WinOcr::new();
    if !ocr.installed_languages().iter().any(|tag| tag.starts_with("en")) {
        return;
    }
    analysis.resolve_duplicate_names(&hud, 100, &ocr);
    assert_eq!(analysis.rows.iter().map(|r| r.name_slot).collect::<Vec<_>>(), [Some(1), None, Some(3)]);
    let first_perk = analysis.rows[0].tiles[0].as_ref().unwrap().rgba.clone();
    let last_perk = analysis.rows[2].tiles[0].as_ref().unwrap().rgba.clone();
    assert_ne!(first_perk, last_perk);
    state.apply_tab_analysis(analysis);
    assert_eq!(state.hud_summary(), (12, 3, 4));
    assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, first_perk);
    assert_eq!(state.slots[3].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, last_perk);
}

#[test]
fn identical_portraits_do_not_swap_loadouts() {
    let frame = sample("pair02");
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    tp.hud_portraits[1] = tp.hud_portraits[2].clone();
    assert!(tp.try_read_tab_scoreboard(&frame, 100));
    assert!(tp.slots[1].is_none() && tp.slots[2].is_none());
    assert!(tp.slots[3].is_some());
    assert!(tp.clear_if_match_ended());
    assert!(!tp.update_hud_portraits(&frame, 100, [false; 4]));
    assert!(!tp.any_assigned());
}

#[test]
fn a_single_visible_perk_maps_to_its_owner() {
    let mut frame = sample("pair02");
    let mut previous = TeammatePerksState::new();
    previous.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(previous.try_read_tab_scoreboard(&frame, 100));
    let previous_tile = previous.slots[2].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba.clone();
    for (row, &cy) in TAB_ROWS_Y.iter().enumerate() {
        for (perk, &cx) in TAB_PERK_X.iter().enumerate() {
            if row == 1 && perk == 2 { continue; }
            let w = frame.width as usize;
            for y in cy as usize - 27..=cy as usize + 27 {
                let start = (y * w + cx as usize - 27) * 4;
                for pixel in frame.bgra_mut()[start..start + 54 * 4].chunks_exact_mut(4) {
                    pixel.copy_from_slice(&[28, 23, 20, 255]);
                }
            }
        }
    }
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(tp.try_read_tab_scoreboard(&frame, 100));
    assert!(tp.slots[1].is_none() && tp.slots[3].is_none());
    let tiles = &tp.slots[2].as_ref().unwrap().tiles;
    assert!(tiles[2].is_some());
    assert_eq!(tiles.iter().flatten().count(), 1);
    assert!(!tp.has_full_scoreboard_read());
    assert!(!previous.try_read_tab_scoreboard(&frame, 100));
    let retained = previous.slots[2].as_ref().unwrap().tiles[0].as_ref().unwrap();
    assert_eq!(retained.rgba, previous_tile);
}

#[test]
fn game_window_controls_automatic_perk_position() {
    use crate::capture::WindowRect;
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    let window = WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 800, height: 450 };
    for mode in [0, 1] {
        cfg.tp_layout_mode = mode;
        let (pix, x, y) = render_teammate_perks_overlay(&cfg, &tp, Some(window)).unwrap();
        let moved = WindowRect { x: vx + 51, y: vy + 64, ..window };
        let (same, mx, my) = render_teammate_perks_overlay(&cfg, &tp, Some(moved)).unwrap();
        assert_eq!((mx - x, my - y), (51, 64));
        assert_eq!(same.data(), pix.data());
        let larger_16x9 = WindowRect { width: 1067, height: 600, ..window };
        let (large, _, _) = render_teammate_perks_overlay(&cfg, &tp, Some(larger_16x9)).unwrap();
        assert!(large.height() > pix.height());
        // Native 4:3 (800x600) preserves width-limited UE5 scale while shifting bottom-anchored Y downward
        let taller_4x3 = WindowRect { height: 600, ..window };
        let (same_4x3, _, y_4x3) = render_teammate_perks_overlay(&cfg, &tp, Some(taller_4x3)).unwrap();
        assert_eq!(same_4x3.height(), pix.height());
        assert!(y_4x3 > y + 100);
    }
    cfg.teammate_perks.x = vx + 35;
    cfg.teammate_perks.y = vy + 41;
    let (_, x, y) = render_teammate_perks_overlay(&cfg, &tp, Some(window)).unwrap();
    assert_eq!((x, y), (vx + 35, vy + 41));
}

#[test]
fn centered_scoreboard_and_hud_map_all_teammates_in_a_tall_window() {
    let source = sample("pair02");
    let mut tp = TeammatePerksState::new();
    let rgb = image::RgbaImage::from_raw(source.width, source.height, source.contiguous_bgra().into_owned()).unwrap();
    let scaled = image::imageops::resize(&rgb, 1440, 810, image::imageops::FilterType::Triangle);
    let mut canvas = image::RgbaImage::new(1440, 1080);
    image::imageops::replace(&mut canvas, &scaled, 0, 135);
    let frame = Frame::from_bgra(1440, 1080, canvas.into_raw());
    let strip = frame.crop(0, 0, 518, 1080).into_hud_view(1440);
    assert_eq!((strip.origin_y, strip.height), (135, 810));
    tp.update_hud_portraits(&strip, 100, [false; 4]);
    assert!(tp.try_read_tab_scoreboard(&frame, 100));
    for slot in &tp.slots[1..] {
        assert_eq!(slot.as_ref().unwrap().tiles.iter().flatten().count(), 4);
    }
}

#[test]
fn real_perks_follow_portraits_from_tab_to_hud() {
    for pair in ["pair02", "pair03"] {
        let frame = sample(pair);
        let mut tp = TeammatePerksState::new();
        tp.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(tp.try_read_tab_scoreboard(&frame, 100), "{pair}");
        // Annotated order from the AutoBloodWeb screenshot pairs: Tab rows 4, 2, 3.
        for (slot, row) in [(1, 3), (2, 1), (3, 2)] {
            let captured = &tp.slots[slot].as_ref().expect("mapped portrait").tiles;
            for (i, tile) in captured.iter().enumerate() {
                if pair == "pair03" && row == 1 && i == 3 {
                    assert!(tile.is_none(), "empty slot read as a perk");
                    continue;
                }
                let tile = tile.as_ref().unwrap_or_else(|| panic!("missing {pair} slot {slot} perk {i}"));
                // Compare central artwork with the original row, allowing recentering.
                let mut best = f32::MAX;
                for dy in -6..=6 {
                    for dx in -6..=6 {
                        let mut error = 0;
                        for y in -9..=9 {
                            for x in -9..=9 {
                                let k = (((tile.height as i32 / 2 + y) * tile.width as i32 + tile.width as i32 / 2 + x) * 4) as usize;
                                let (b,g,r) = frame.pixel_bgr((TAB_PERK_X[i] as i32 + x + dx) as u32, (TAB_ROWS_Y[row] as i32 + y + dy) as u32);
                                error += tile.rgba[k].abs_diff(r) as u32 + tile.rgba[k+1].abs_diff(g) as u32 + tile.rgba[k+2].abs_diff(b) as u32;
                            }
                        }
                        best = best.min(error as f32 / (19.0 * 19.0 * 3.0));
                    }
                }
                assert!(best < 8.0, "{pair} slot {slot} perk {i}, artwork mismatch {best}");
            }
        }
    }
}

#[test]
fn reported_matches_assign_each_of_the_four_icons_to_the_right_hud_slot() {
    fn place(crop: &[u8], x: i64, y: i64) -> Frame {
        let crop = image::load_from_memory(crop).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut canvas, &crop, x, y);
        let mut pixels = canvas.into_raw();
        for pix in pixels.chunks_exact_mut(4) { pix.swap(0, 2); }
        Frame::from_bgra(1920, 1080, pixels)
    }
    let mut state = TeammatePerksState::new();
    for (tab_bytes, hud_bytes, order, occluded, expected) in [
        (
            include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png").as_slice(),
            include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-hud.png").as_slice(),
            [2, 0, 1], [false; 4],
            [
                ["dead_hard", "five_moves_ahead", "iron_will", "resurgence"],
                ["dead_hard", "dramaturgy", "plot_twist", "decisive_strike"],
                ["lithe", "kindred", "d_j_vu", "we_ll_make_it"],
            ],
        ),
        (
            include_bytes!("../../tests/fixtures/teammate-perks/dec1-midwich-tab.png").as_slice(),
            include_bytes!("../../tests/fixtures/teammate-perks/dec1-midwich-hud.png").as_slice(),
            [2, 0, 1], [false, true, false, false],
            [
                ["dead_hard", "dramaturgy", "plot_twist", "decisive_strike"],
                ["left_behind", "sole_survivor", "diversion", "d_j_vu"],
                ["urban_evasion", "kindred", "bond", "iron_will"],
            ],
        ),
    ] {
        state.clear_if_match_ended();
        assert!(!state.any_assigned());
        let tab = place(tab_bytes, 583, 178);
        let hud = place(hud_bytes, 88, 407);
        state.update_hud_portraits(&hud, 100, occluded);
        let raw = analyze_tab_scoreboard(&tab, 100);
        let diagnostics: Vec<_> = raw.rows.iter().map(|row| row.tiles.iter()
            .map(|tile| tile.as_ref().and_then(crate::perk_artwork::match_details)).collect::<Vec<_>>()).collect();
        let resolved = analyze_tab_for_overlay(&tab, 100);
        assert_eq!(resolved.read_perks, 12, "{diagnostics:?}");
        state.apply_tab_analysis(resolved);
        assert_eq!(state.hud_summary().0, 12, "{diagnostics:?}");
        for (slot, expected_ids) in expected.into_iter().enumerate() {
            let tiles = &state.slots[slot + 1].as_ref().unwrap().tiles;
            let ids = |tiles: &[Option<CapturedTile>; 4]| tiles.each_ref().map(|tile| {
                tile.as_ref().unwrap().catalog_id.unwrap().strip_prefix("perk_survivor_").unwrap()
            });
            assert_eq!(ids(tiles), expected_ids);
            assert_eq!(ids(&state.pending_rows[order[slot]].tiles), expected_ids);
        }
    }
}

#[test]
fn a_new_owner_mapping_replaces_a_wrong_slot_and_survives_reordered_tab_rows() {
    let frame = sample("pair02");
    let mut state = TeammatePerksState::new();
    let mut first = analyze_tab_scoreboard(&frame, 100);
    for (row, slot) in first.rows.iter_mut().zip([1, 2, 3]) {
        row.name_slot = Some(slot);
    }
    let wrong = first.rows[0].tiles[0].as_ref().unwrap().rgba.clone();
    state.apply_tab_analysis(first);
    assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, wrong);

    let mut confirmed = analyze_tab_scoreboard(&frame, 100);
    for (row, slot) in confirmed.rows.iter_mut().zip([2, 3, 1]) {
        row.name_slot = Some(slot);
    }
    let correct = confirmed.rows[2].tiles[0].as_ref().unwrap().rgba.clone();
    assert_ne!(wrong, correct);
    state.apply_tab_analysis(confirmed);
    assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, correct);

    let mut partial = analyze_tab_scoreboard(&frame, 100);
    for (row, slot) in partial.rows.iter_mut().zip([2, 3, 1]) {
        row.name_slot = Some(slot);
    }
    partial.rows[2].tiles[0] = None;
    partial.rows.rotate_left(2);
    assert!(!state.apply_tab_analysis(partial).changed);
    assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, correct);
}

#[test]
fn muted_hud_names_caged_slot_elodie_and_crisp_2x2_perks_regression() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let glyph_det = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));

    // 1. Muted gray survivor HUD nicknames (`RGB ~ 118` over `35` dark indoor wood) must report `hud_visible == true`
    //    without falsely raising `strong_in_match_hud` on endgame scoreboards.
    let mut dark_indoor = Frame::from_bgra(500, 1080, vec![34u8; 500 * 1080 * 4]);
    for &py in &HUD_PORTRAIT_Y[1..4] {
        let y_text = py as usize + 13;
        for x in (188..252).step_by(3) {
            for dy in 0..2usize {
                let off = ((y_text + dy) * 500 + x) * 4;
                dark_indoor.bgra_mut()[off..off + 3].fill(118);
                dark_indoor.bgra_mut()[off + 3] = 255;
            }
        }
    }
    let (_, _, muted_vis, _) = glyph_det.scan_frame_with_strength(&dark_indoor, 100);
    assert!(muted_vis, "muted semi-transparent HUD nicknames over dark walls must keep HUD visible");

    // 2. Verify crisp Lanczos3 2x2 left-of-portraits rendering centers perk diamonds without gray border slabs.
    let hud_fix = sample("live-hudslice");
    let tab_fix = sample("live-tabslice");
    let mut tp_fix = TeammatePerksState::new();
    tp_fix.update_hud_portraits(&hud_fix, 100, [false; 4]);
    let ana_fix = analyze_tab_for_overlay(&tab_fix, 100);
    for (idx, r) in ana_fix.rows.into_iter().take(3).enumerate() {
        tp_fix.slots[idx + 1] = Some(TeammateSlotPerks { tiles: r.tiles });
    }
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.tp_layout_mode = 1;
    cfg.tp_size_mode = 1;
    cfg.tp_position_mode = 0;
    let (pm, ox, _) = render_teammate_perks_overlay(&cfg, &tp_fix, Some(game)).expect("rendered 2x2 overlay");
    assert!(ox - vx >= 2 && (ox - vx + pm.width() as i32) <= 96, "2x2 cluster must fit cleanly left of HUD portraits");

    // 3. If the saved Yamaoka screenshots (with Élodie Rakoto, dense-white perk, and Pyramid Head cage) are present,
    //    verify 100% assignment of all 3 teammates and all 11 perks at both native and 1080p scales!
    let up_dir = std::path::Path::new(r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded");
    let tab1_path = up_dir.join("media_1795774866508_3f600224.jpg");
    if !tab1_path.exists() {
        return;
    }
    let hud1_path = up_dir.join("media_1795774878304_1044a173.jpg");
    let tab2_path = up_dir.join("media_1795774889582_fab51f84.jpg");
    let hud2_path = up_dir.join("media_1795774896701_259e3d4f.jpg");
    let load_frame = |p: &std::path::Path, target_w: u32, target_h: u32| -> Frame {
        let mut img = image::open(p).unwrap().to_rgba8();
        if (img.width(), img.height()) != (target_w, target_h) {
            img = image::imageops::resize(&img, target_w, target_h, image::imageops::FilterType::Lanczos3);
        }
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(w, h, bgra)
    };

    let ocr = WinOcr::new();
    for (rw, rh) in [(1920u32, 1080u32), (2560, 1440)] {
        let tab1 = load_frame(&tab1_path, rw, rh);
        let hud1 = load_frame(&hud1_path, rw, rh);
        let tab2 = load_frame(&tab2_path, rw, rh);
        let hud2 = load_frame(&hud2_path, rw, rh);

        for (tname, tframe) in [("tab1", &tab1), ("tab2", &tab2)] {
            for (hname, hframe) in [("hud1", &hud1), ("hud2", &hud2)] {
                let (sts, _, vis, _) = glyph_det.scan_frame_with_strength(hframe, 100);
                assert!(vis, "HUD must be visible on {hname} ({rw}x{rh})");
                let mut occ = [false; 4];
                for i in 0..4 { occ[i] = sts[i] != crate::ds_tracker::SurvivorHudStatus::Other; }

                let mut tp = TeammatePerksState::new();
                tp.update_hud_portraits(hframe, 100, occ);
                let mut analysis = analyze_tab_scoreboard(tframe, 100);
                assert_eq!(analysis.read_perks, 11, "{tname} must read all 11 teammate perks (3+4+4) at {rw}x{rh}");
                let mask = tp.unresolved_row_mask(&analysis);
                if mask.iter().any(|&b| b) {
                    analysis.resolve_names_for_rows(hframe, 100, &ocr, mask);
                }
                let summary = tp.apply_tab_analysis(analysis);
                assert_eq!(summary.assigned_teammates, 3, "all 3 teammates must be assigned on {tname}+{hname} at {rw}x{rh}");
                assert_eq!(summary.assigned_perks, 11, "all 11 perks must be assigned on {tname}+{hname} at {rw}x{rh}");
                assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
                assert_eq!(tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 3);
                assert_eq!(tp.slots[3].as_ref().unwrap().tiles.iter().flatten().count(), 4);
            }
        }
    }

    // Verify playing AS Élodie (Élodie's dark portrait on the gold-highlighted local survivor row).
    let mut elodie_own_tab = load_frame(&tab1_path, 1920, 1080);
    let elodie_face = elodie_own_tab.crop(649 - 35, 482 - 22 - 35, 70, 70);
    for dy in 0..70 {
        for dx in 0..70 {
            let (b, g, r) = elodie_face.pixel_bgr(dx, dy);
            let idx = (((255 - 22 - 35 + dy as usize) * 1920) + (649 - 35 + dx as usize)) * 4;
            let raw = elodie_own_tab.bgra_mut();
            raw[idx] = b;
            raw[idx + 1] = g;
            raw[idx + 2] = r;
        }
    }
    let elodie_own_ana = analyze_tab_scoreboard(&elodie_own_tab, 100);
    assert_eq!(elodie_own_ana.rows.len(), 3);
    assert_eq!(elodie_own_ana.read_perks, 11);
}
fn judgment_frame(png: &[u8], width: u32, x: i64, y: i64) -> Frame {
    let part = image::load_from_memory(png).unwrap().into_rgba8();
    let mut canvas = image::RgbaImage::from_pixel(width, 1080, image::Rgba([48, 48, 48, 255]));
    image::imageops::replace(&mut canvas, &part, x, y);
    let mut pixels = canvas.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Frame::from_bgra(width, 1080, pixels)
}

#[test]
fn judgment_tab_and_status_frames_keep_all_teammate_perks() {
    let tab = judgment_frame(
        include_bytes!("../../tests/fixtures/teammate-perks/judgment-tab.png"), 1920, 530, 165,
    );
    let expected = [
        ["d_j_vu", "one_two_three_four", "built_to_last", "resurgence"], // Nea
        ["finesse", "decisive_strike", "lithe", "wicked"], // Lara
        ["dead_hard", "botany_knowledge", "plot_twist", "d_j_vu"], // Cheryl
    ];
    let assert_slots = |state: &TeammatePerksState| {
        assert!(state.slots[0].is_none());
        for (slot, expected_ids) in state.slots[1..].iter().zip(expected) {
            let tiles = &slot.as_ref().unwrap().tiles;
            let actual = tiles.each_ref().map(|tile| {
                tile.as_ref().and_then(|tile| tile.catalog_id)
                    .and_then(|id| id.strip_prefix("perk_survivor_"))
            });
            assert_eq!(actual, expected_ids.map(Some));
        }
    };
    let glyphs = crate::ds_tracker::HudGlyphDetector::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
    );
    let hud_frames = [
        (include_bytes!("../../tests/fixtures/teammate-perks/judgment-hud-exits.png").as_slice(), 1920),
        (include_bytes!("../../tests/fixtures/teammate-perks/judgment-hud-lara-frame.png").as_slice(), 1920),
        (include_bytes!("../../tests/fixtures/teammate-perks/judgment-hud-nea-frame.png").as_slice(), 1910),
        (include_bytes!("../../tests/fixtures/teammate-perks/judgment-hud-cheryl-frame.png").as_slice(), 1920),
    ];
    let mut state = TeammatePerksState::new();
    for (index, (png, width)) in hud_frames.into_iter().enumerate() {
        let hud = judgment_frame(png, width, 0, 395);
        let (statuses, _, visible, _) = glyphs.scan_frame_with_strength(&hud, 100);
        assert!(visible);
        let occluded = statuses.map(|s| s != crate::ds_tracker::SurvivorHudStatus::Other);
        state.update_hud_portraits(&hud, 100, occluded);
        if index == 0 {
            let summary = state.apply_tab_analysis(analyze_tab_for_overlay(&tab, 100));
            assert_eq!((summary.read_perks, summary.assigned_perks), (12, 12));
        }
        assert_slots(&state);
    }
    // A temporary misleading look can make two HUD candidates visually identical.
    // Reopening Tab with a weaker capture must keep the known assignments and tiles.
    state.hud_portraits[1] = state.hud_portraits[2].clone();
    let mut partial = analyze_tab_for_overlay(&tab, 100);
    partial.rows[0].tiles[3] = None;
    partial.read_perks -= 1;
    partial.rows.rotate_left(1);
    assert!(!state.apply_tab_analysis(partial).changed);
    assert!(state.scoreboard_read_complete());
    assert_slots(&state);

    assert!(state.clear_if_match_ended());
    state.apply_tab_analysis(analyze_tab_for_overlay(&tab, 100));
    assert!(!state.any_assigned(), "the previous match's HUD bindings were reused");
}

#[test]
fn multi_resolution_and_ui_scale_scoreboard_resolution_stays_exact() {
    let make_frame = |rgba: &image::RgbaImage, w: u32, h: u32, ui_scale: f32| -> Frame {
        let mut base = rgba.clone();
        if (ui_scale - 1.0).abs() > 0.001 {
            let sw = (1920.0 * ui_scale).round() as u32;
            let sh = (1080.0 * ui_scale).round() as u32;
            let scaled = image::imageops::resize(&base, sw, sh, image::imageops::FilterType::Triangle);
            let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([38, 40, 46, 255]));
            let ox = ((1920 - sw as i32) / 2) as i64;
            let oy = ((1080 - sh as i32) / 2) as i64;
            image::imageops::replace(&mut canvas, &scaled, ox, oy);
            base = canvas;
        }
        let aspect = w as f32 / h as f32;
        let out = if (aspect - 16.0 / 9.0).abs() < 0.02 {
            image::imageops::resize(&base, w, h, image::imageops::FilterType::Triangle)
        } else if aspect > 16.0 / 9.0 {
            let cw = (h as f32 * 16.0 / 9.0).round() as u32;
            let resized = image::imageops::resize(&base, cw, h, image::imageops::FilterType::Triangle);
            let mut canvas = image::RgbaImage::from_pixel(w, h, image::Rgba([28, 30, 36, 255]));
            image::imageops::replace(&mut canvas, &resized, ((w - cw) / 2) as i64, 0);
            canvas
        } else {
            let ch = (w as f32 * 9.0 / 16.0).round() as u32;
            let resized = image::imageops::resize(&base, w, ch, image::imageops::FilterType::Triangle);
            let mut canvas = image::RgbaImage::from_pixel(w, h, image::Rgba([28, 30, 36, 255]));
            image::imageops::replace(&mut canvas, &resized, 0, ((h - ch) / 2) as i64);
            canvas
        };
        let mut bgra = out.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Frame::from_bgra(w, h, bgra)
    };

    let load_1080 = |png: &[u8], paste: Option<(i64, i64)>| -> image::RgbaImage {
        let img = image::load_from_memory(png).unwrap().into_rgba8();
        if let Some((x, y)) = paste {
            let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
            image::imageops::replace(&mut canvas, &img, x, y);
            canvas
        } else {
            img
        }
    };

    let ormond = load_1080(include_bytes!("../../tests/fixtures/teammate-perks/ormond-tab.png"), Some((565, 165)));
    let live = load_1080(include_bytes!("../../tests/fixtures/teammate-perks/live-tabslice.png"), None);

    // Verify all aspect ratios & resolutions (720p, 1080p, 1440p, ultrawide 21:9, 4K 2160p, 5:4)
    for (name, img) in [("ormond", &ormond), ("live", &live)] {
        for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2160), (1280, 1024)] {
            let frame = make_frame(img, w, h, 1.0);
            let result = analyze_tab_for_overlay(&frame, 100);
            assert_eq!(result.read_perks, 12, "{name} missed perks at {w}x{h} (scale={:?})", result.fitted_scale);
            if name == "ormond" {
                assert_eq!(result.rows[0].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_d_j_vu"));
                assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
            }
        }
    }
    // Verify mismatched UI scales (70%..95% including non-5% 88% & 92% when config says 100%)
    for ui_pct in [70, 80, 88, 90, 92, 95] {
        let frame = make_frame(&ormond, 1920, 1080, ui_pct as f32 / 100.0);
        let result = analyze_tab_for_overlay(&frame, 100);
        assert_eq!(result.read_perks, 12, "ormond missed perks at ui={ui_pct}% (fitted={:?})", result.fitted_scale);
        assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
    }
}

#[test]
fn monotonic_tab_guard_anonymous_digits_and_taken_slot_exclusion() {
    // 1. Anonymous-mode numeric suffixes ("meg01" vs "meg02") must NEVER fuzzy-match!
    assert_eq!(fuzzy_suffix_similarity("meg01", "meg02"), 0.0);
    assert_eq!(fuzzy_suffix_similarity("sableward03", "sableward04"), 0.0);
    assert!(fuzzy_suffix_similarity("meg01", "meg01") >= 0.99);

    // 2. Monotonic guard: a weaker follow-up Tab frame must NEVER drop already-assigned perks!
    let frame_full = sample("pair02");
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame_full, 100, [false; 4]);
    let full_analysis = analyze_tab_scoreboard(&frame_full, 100);
    let summary_full = tp.apply_tab_analysis(full_analysis.clone());
    assert_eq!(summary_full.assigned_perks, 12);
    assert!(tp.has_all_twelve_perks());

    // Simulate a partial/fading follow-up Tab analysis with only 1 perk per row and no OCR override.
    let mut weak = full_analysis.clone();
    for row in &mut weak.rows {
        row.tiles[1] = None;
        row.tiles[2] = None;
        row.tiles[3] = None;
        row.portrait = None;
        row.name_slot = None;
    }
    weak.read_perks = 3;
    let summary_weak = tp.apply_tab_analysis(weak);
    assert!(!summary_weak.changed, "weak fading Tab frame must not overwrite assigned perks");
    assert_eq!(tp.hud_summary().0, 12, "all 12 assigned perks must remain intact");

    // 3. `unresolved_row_mask_and_taken` marks confidently matched slots in `taken` so masked rows
    //    cannot steal already-bound teammate slots!
    let mut partial = full_analysis;
    partial.rows[2].portrait_ambiguous = true;
    let (mask, taken) = tp.unresolved_row_mask_and_taken(&partial);
    assert!(mask[2] && !mask[0] && !mask[1]);
    assert_eq!(taken.count_ones(), 2, "two confidently bound HUD slots must be marked taken: {taken:#b}");

    // 4. "Справа от аватара" self-occlusion regression: bright purple/white perk icons stamped at
    //    x=330..405 (inside the 184..400 HUD nickname band) must be cleanly clipped out by
    //    `resolve_names_for_rows_masked` so duplicate-portrait teammates still resolve accurately!
    let ocr = WinOcr::new();
    if ocr.installed_languages().iter().any(|tag| tag.starts_with("en")) {
        let tab = sample("10_3_duplicate_portraits_tab");
        let mut hud = sample("10_3_duplicate_portraits_hud");
        let hw = hud.width as usize;
        let hh = hud.height as usize;
        let raw = hud.bgra_mut();
        for y in 500..760usize.min(hh) {
            for x in 330..405usize.min(hw) {
                let off = (y * hw + x) * 4;
                if (x + y) % 4 == 0 {
                    raw[off..off + 3].fill(250);
                } else {
                    raw[off] = 185;
                    raw[off + 1] = 64;
                    raw[off + 2] = 140;
                }
                raw[off + 3] = 255;
            }
        }
        let mut analysis = analyze_tab_scoreboard(&tab, 100);
        let mask = [true, false, true, false];
        let own_tp_rect = [(326, 496, 84, 268)];
        analysis.resolve_names_for_rows_masked(&hud, 100, &ocr, mask, 1 << 2, &own_tp_rect);
        assert_eq!(
            analysis.rows.iter().map(|r| r.name_slot).collect::<Vec<_>>(),
            [Some(1), None, Some(3)],
            "right-of-avatar own overlay must not corrupt duplicate-portrait nickname OCR"
        );
    }
}

#[test]
fn ormond_duplicate_dwights_resolve_all_three_teammates_via_obsession_and_snow_ocr() {
    let up_dir = std::path::Path::new(
        r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
    );
    let tab_path = up_dir.join("media_1797114880950_9cd04cea.jpg");
    let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
    if !tab_path.exists() || !hud_path.exists() {
        return;
    }
    let load_1080 = |p: &std::path::Path| -> Frame {
        let mut img = image::open(p).unwrap().to_rgba8();
        if (img.width(), img.height()) != (1920, 1080) {
            img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
        }
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Frame::from_bgra(w, h, bgra)
    };
    let tab = load_1080(&tab_path);
    let hud = load_1080(&hud_path);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let glyphs = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));

    let (statuses, _, hud_vis, strong_hud) = glyphs.scan_frame_with_strength(&hud, 100);
    assert!(hud_vis && strong_hud, "Ormond live snow HUD must be detected cleanly");
    let obs = glyphs.detect_obsession_slot(&hud, 100);
    assert_eq!(obs, Some(3), "HUD Slot 3 (Dancer) must be detected as Obsession over Ormond snow");
    let analysis = analyze_tab_for_overlay(&tab, 100);
    assert_eq!(analysis.rows.len(), 3);
    assert_eq!(analysis.read_perks, 12, "all 12 teammate perks must be read from Ormond Tab");
    assert!(
        analysis.rows[0].portrait_ambiguous && analysis.rows[1].portrait_ambiguous && !analysis.rows[2].portrait_ambiguous,
        "the two teammate Dwights must be marked portrait_ambiguous while Lara is unique"
    );
    assert!(
        !analysis.rows[0].is_obsession && analysis.rows[1].is_obsession && !analysis.rows[2].is_obsession,
        "Tab Row 2 (teammate index 1 = Dancer) must be detected as Obsession"
    );

    // Path A: Obsession + fixed pigeonhole resolves ALL 3 teammates in 0ms with ZERO WinRT OCR!
    let mut tp_obs = TeammatePerksState::new();
    let occ = statuses.map(|s| s != crate::ds_tracker::SurvivorHudStatus::Other);
    tp_obs.update_hud_portraits(&hud, 100, occ);
    tp_obs.update_hud_obsession(obs);
    let (mask_obs, _) = tp_obs.unresolved_row_mask_and_taken(&analysis);
    assert!(
        !mask_obs.iter().any(|&b| b),
        "Obsession + pigeonhole must skip WinRT OCR completely on Ormond: {mask_obs:?}"
    );
    let summary_obs = tp_obs.apply_tab_analysis(analysis.clone());
    assert_eq!(summary_obs.assigned_teammates, 3, "all 3 teammates must be assigned via Obsession + pigeonhole");
    assert_eq!(summary_obs.assigned_perks, 12, "all 12 perks must be assigned");
    // Verify exact row -> slot mapping: Row 2 (Lara) -> Slot 1, Row 0 (Senshirro) -> Slot 2, Row 1 (Dancer) -> Slot 3
    let slot_ids = |tp: &TeammatePerksState, slot: usize| -> Vec<Option<&'static str>> {
        tp.slots[slot]
            .as_ref()
            .unwrap()
            .tiles
            .iter()
            .map(|t| t.as_ref().and_then(|x| x.catalog_id))
            .collect()
    };
    let row_ids = |ri: usize| -> Vec<Option<&'static str>> {
        analysis.rows[ri]
            .tiles
            .iter()
            .map(|t| t.as_ref().and_then(|x| x.catalog_id))
            .collect()
    };
    assert_eq!(slot_ids(&tp_obs, 1), row_ids(2), "Slot 1 must receive Lara's perks");
    assert_eq!(slot_ids(&tp_obs, 2), row_ids(0), "Slot 2 must receive Senshirro's perks");
    assert_eq!(slot_ids(&tp_obs, 3), row_ids(1), "Slot 3 must receive Dancer's perks");

    // Path B: Even WITHOUT Obsession, muted-gray Tab OCR reads "Senshirro" and matching JUST ONE
    // duplicate Dwight triggers fixed 2-of-3 pigeonhole to resolve the 2nd Dwight (Dancer)!
    let ocr = WinOcr::new();
    if ocr.installed_languages().iter().any(|tag| tag.to_ascii_lowercase().starts_with("en")) {
        let tab_lines_0 = read_tab_nick_lines(&analysis.rows[0].name_region, &ocr);
        let tab_ext_0 = extract_tab_names_from_lines(&tab_lines_0);
        assert!(
            tab_ext_0.iter().any(|n| fuzzy_suffix_similarity(n, "senshirro") >= 0.85),
            "muted gray Tab nickname 'Senshirro' must be extracted cleanly: {tab_ext_0:?}"
        );
        let mut tp_pigeon = TeammatePerksState::new();
        tp_pigeon.update_hud_portraits(&hud, 100, occ);
        let mut ana_pigeon = analysis.clone();
        for r in &mut ana_pigeon.rows {
            r.is_obsession = false;
        }
        // Only Senshirro (Row 0 -> Slot 2) resolved by name; Dancer (Row 1) has NO name_slot & NO Obsession!
        ana_pigeon.rows[0].name_slot = Some(2);
        let summary_pigeon = tp_pigeon.apply_tab_analysis(ana_pigeon);
        assert_eq!(
            summary_pigeon.assigned_teammates, 3,
            "fixed pigeonhole must resolve the remaining ambiguous Dwight once 2 of 3 are bound"
        );
        assert_eq!(slot_ids(&tp_pigeon, 1), row_ids(2));
        assert_eq!(slot_ids(&tp_pigeon, 2), row_ids(0));
        assert_eq!(slot_ids(&tp_pigeon, 3), row_ids(1));
    }
}

#[test]
fn strip_tab_ping_suffix_preserves_trailing_letters_and_handles_obsession_swap() {
    assert_eq!(strip_tab_ping_suffix("senshirro44ms"), Some("senshirro"));
    assert_eq!(strip_tab_ping_suffix("senshirro 44 ms"), Some("senshirro"));
    assert_eq!(strip_tab_ping_suffix("dancer 4oms"), Some("dancer"));
    assert_eq!(strip_tab_ping_suffix("tonic 4cms"), Some("tonic"));

    // Obsession swap invalidates stale `is_obsession` on previously captured Tab rows
    let mut tp = TeammatePerksState::new();
    tp.hud_obsession = Some(2);
    tp.pending_rows.push(TabRow {
        portrait: None,
        tiles: [None, None, None, None],
        name_region: Frame::empty(),
        name_slot: None,
        tab_names: Vec::new(),
        portrait_ambiguous: true,
        is_obsession: true,
        bound_slot: None,
    });
    // Live HUD Obsession switches from slot 2 -> slot 3 (e.g. DS / Nemesis)
    let _ = tp.update_hud_obsession(Some(3));
    assert!(
        !tp.pending_rows[0].is_obsession,
        "mid-match Obsession swap must clear stale Tab `is_obsession` to prevent misbinding"
    );
}

#[test]
fn fuzzy_suffix_similarity_never_panics_on_multibyte_utf8_and_blocks_digit_mismatch() {
    // Multi-byte Cyrillic, CJK, and accented UTF-8 characters before optional trailing digits
    let a = normalize_ocr_nick("Ваня01");
    let b = normalize_ocr_nick("Ваня02");
    assert_eq!(fuzzy_suffix_similarity(&a, &b), 0.0);
    let c = normalize_ocr_nick("Dancer帝");
    let d = normalize_ocr_nick("Dancer帝01");
    let _ = fuzzy_suffix_similarity(&c, &d);
    let _ = fuzzy_suffix_similarity("игрокя", "игрокю");
    let _ = fuzzy_suffix_similarity("игрокя12", "игрокю12");
    let _ = fuzzy_suffix_similarity("é01", "è02");
}

#[test]
fn distinct_teammates_with_occluded_dying_slot_skip_ocr_and_preserve_red_nick_ink() {
    // 1. Bright crimson Dying/Hooked HUD nickname strokes (`R=230, G=45, B=45`) over dark
    //    background MUST survive `enhance_hud_name_for_ocr` as crisp black ink!
    let (w, h) = (140u32, 24u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px.copy_from_slice(&[26, 26, 28, 255]);
    }
    for y in 7..17u32 {
        for x in 20..90u32 {
            if (x / 6) % 2 == 0 {
                let off = ((y * w + x) * 4) as usize;
                bgra[off] = 45;      // B
                bgra[off + 1] = 45;  // G
                bgra[off + 2] = 230; // R (bright crimson dying nickname)
                bgra[off + 3] = 255;
            }
        }
    }
    let strip = Frame::from_bgra(w, h, bgra);
    let enhanced = enhance_hud_name_for_ocr(&strip, 16);
    assert!(enhanced.is_valid());
    let ink_px = enhanced
        .rows()
        .flat_map(|r| r.chunks_exact(4))
        .filter(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
        .count();
    assert!(
        ink_px >= 200,
        "bright crimson Dying/Hooked HUD nickname strokes must be extracted as black ink (got {ink_px})"
    );

    // 2. Non-ambiguous 2-of-3 pigeonhole: when all 3 teammates have distinct portraits, 2 match
    //    cleanly by portrait, and the 3rd HUD slot is occluded (Dying/Hooked), `unresolved_row_mask_and_taken`
    //    MUST return all-false so TabWorker skips 2-3s of WinRT nickname OCR completely!
    let pair = sample("pair02");
    let analysis = analyze_tab_for_overlay(&pair, 100);
    assert_eq!(analysis.rows.len(), 3);
    assert!(analysis.rows.iter().all(|r| !r.portrait_ambiguous));
    let mut tp = TeammatePerksState::new();
    // Simulate Slot 3 being Dying/occluded (never cached a portrait for Slot 3, only Slots 1 & 2!)
    tp.update_hud_portraits(&pair, 100, [false, false, false, true]);
    let (mask, taken) = tp.unresolved_row_mask_and_taken(&analysis);
    assert!(
        !mask.iter().any(|&b| b),
        "3 distinct teammates with 1 occluded Dying slot must resolve via 0ms pigeonhole without OCR: mask={mask:?}, taken={taken:#b}"
    );
    let summary = tp.apply_tab_analysis(analysis);
    assert_eq!(summary.assigned_teammates, 3, "all 3 teammates must be bound immediately");
    assert_eq!(summary.assigned_perks, 12, "all 12 perks must be bound immediately");

    // 3. Real video regression (`2026-12-15_19-41-55.mp4`, Dying Laurie `x_killa` in Slot 3):
    let tab_dir = std::path::Path::new(
        r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\scratch\vid_audit\frames_tab",
    );
    let hud_vid = tab_dir.join("tab_1200ms.jpg");
    let tab_vid = tab_dir.join("tab_2500ms.jpg");
    if hud_vid.exists() && tab_vid.exists() {
        let load_frame = |p: &std::path::Path| -> Frame {
            let img = image::open(p).unwrap().to_rgba8();
            let (iw, ih) = img.dimensions();
            let mut raw = img.into_raw();
            for px in raw.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Frame::from_bgra(iw, ih, raw)
        };
        let hframe = load_frame(&hud_vid);
        let tframe = load_frame(&tab_vid);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));
        let (statuses, _, hud_vis, strong_hud) = glyphs.scan_frame_with_strength(&hframe, 100);
        assert!(hud_vis && strong_hud, "live Borgo HUD in tab_1200ms must detect cleanly");
        let occ = statuses.map(|s| s != crate::ds_tracker::SurvivorHudStatus::Other);
        let mut tp_vid = TeammatePerksState::new();
        tp_vid.update_hud_portraits(&hframe, 100, occ);
        let ana_vid = analyze_tab_for_overlay(&tframe, 100);
        assert_eq!(ana_vid.rows.len(), 3);
        let (mask_vid, taken_vid) = tp_vid.unresolved_row_mask_and_taken(&ana_vid);
        assert!(
            !mask_vid.iter().any(|&b| b),
            "2026-12-15 Borgo Dying-Laurie Tab must skip slow nickname OCR via 0ms pigeonhole: mask={mask_vid:?} taken={taken_vid:#b} statuses={statuses:?} occ={occ:?} ambig={:?} hud_occ={:?} hud_len={:?}",
            ana_vid.rows.iter().map(|r| r.portrait_ambiguous).collect::<Vec<_>>(),
            tp_vid.hud_occluded,
            tp_vid.hud_portraits.iter().map(|v| v.len()).collect::<Vec<_>>(),
        );
        let sum_vid = tp_vid.apply_tab_analysis(ana_vid);
        assert_eq!(sum_vid.assigned_teammates, 3);
        assert!(sum_vid.assigned_perks >= 11, "expected >=11 perks assigned, got {}", sum_vid.assigned_perks);
    }
}

#[test]
fn dimmed_first_tab_fade_in_resolves_all_perks_without_false_positives() {
    // Simulate a 68%-opacity first-Tab fade-in over a dark indoor backdrop (e.g. Gideon Meat Plant).
    let mut dimmed = sample("pair02");
    for px in dimmed.bgra_mut().chunks_exact_mut(4) {
        px[0] = ((u32::from(px[0]) * 68 + 22 * 32) / 100) as u8;
        px[1] = ((u32::from(px[1]) * 68 + 22 * 32) / 100) as u8;
        px[2] = ((u32::from(px[2]) * 68 + 22 * 32) / 100) as u8;
    }
    let ana = analyze_tab_for_overlay(&dimmed, 100);
    assert_eq!(ana.rows.len(), 3);
    assert_eq!(
        ana.read_perks, 12,
        "68%-opacity mid-fade first-Tab frame over dark map must still resolve all 12 teammate perks"
    );

    // Ensure `dimmed_perk` never creates false positives on real empty perk slots (`pair03`).
    let empty_slot = sample("pair03");
    let ana_empty = analyze_tab_for_overlay(&empty_slot, 100);
    assert_eq!(ana_empty.rows.len(), 3);
    assert_eq!(
        ana_empty.read_perks, 11,
        "empty perk slot in pair03 must remain empty (11 real perks, zero false positives)"
    );
}

#[test]
fn demo_mode_exits_cleanly_on_real_tab_read_and_preserves_demo_on_failed_tab() {
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    assert!(tp.is_demo());
    assert!(tp.any_assigned());

    // 1. Failed Tab read (non-scoreboard blank frame) while in Demo Mode must roll back and keep Demo Mode!
    let blank = Frame::from_bgra(1920, 1080, vec![20; 1920 * 1080 * 4]);
    let failed_ana = analyze_tab_for_overlay(&blank, 100);
    let _ = tp.apply_tab_analysis(failed_ana);
    assert!(tp.is_demo(), "failed Tab read in Demo Mode must preserve Demo Mode on rollback");
    assert!(tp.any_assigned());

    // 2. Real Tab read while in Demo Mode must exit Demo Mode and bind all real teammate perks
    //    (even if fewer than 12 perks are assigned — Demo tiles must NOT outvote real Tab reads!).
    let real = sample("pair03");
    tp.update_hud_portraits(&real, 100, [false; 4]);
    let real_ana = analyze_tab_for_overlay(&real, 100);
    let sum = tp.apply_tab_analysis(real_ana);
    assert!(!tp.is_demo(), "real Tab read must exit Demo Mode");
    assert_eq!(sum.assigned_teammates, 3);
    assert_eq!(sum.assigned_perks, 11);
    assert!(
        tp.slots[1..].iter().flatten().all(|s| s.tiles.iter().flatten().all(|t| !t.demo)),
        "no fake Demo tiles may remain after a real Tab read"
    );
}

#[test]
fn real_killer_scoreboard_with_four_blue_rows_and_red_row4_is_rejected_as_killer() {
    let pair = sample("pair02");
    let mut killer_tab = Frame::from_bgra(1920, 1080, vec![28u8; 1920 * 1080 * 4]);
    let raw = killer_tab.bgra_mut();
    // Paint 4 blue survivor banners (rows 0..3, no own gold row, no survivor perks).
    for &ry in &TAB_ROWS_Y {
        let y0 = (ry + TAB_BAND_DY[0]).round() as usize;
        let y1 = (ry + TAB_BAND_DY[1]).round() as usize;
        for y in y0..y1 {
            for x in (TAB_BAND_X[0] as usize)..(TAB_BAND_X[1] as usize) {
                let off = (y * 1920 + x) * 4;
                raw[off] = 118;     // B
                raw[off + 1] = 84;  // G
                raw[off + 2] = 52;  // R (DBD survivor slate-blue)
                raw[off + 3] = 255;
            }
        }
    }
    // Paint Killer row 4 (`y = 710`) crimson red + copy 1 real perk diamond from `pair02` onto slot 0!
    let kry = TAB_KILLER_ROWS_Y[0];
    let ky0 = (kry + TAB_BAND_DY[0]).round() as usize;
    let ky1 = (kry + TAB_BAND_DY[1]).round() as usize;
    for y in ky0..ky1 {
        for x in (TAB_BAND_X[0] as usize)..(TAB_BAND_X[1] as usize) {
            let off = (y * 1920 + x) * 4;
            raw[off] = 22;      // B
            raw[off + 1] = 22;  // G
            raw[off + 2] = 155; // R (DBD killer crimson)
            raw[off + 3] = 255;
        }
    }
    let src_cx = TAB_PERK_X[0].round() as i32;
    let src_cy = TAB_ROWS_Y[0].round() as i32;
    let dst_cy = kry.round() as i32;
    let half = TAB_PERK_HALF.round() as i32;
    for dy in -half..half {
        for dx in -half..half {
            let (b, g, r) = pair.pixel_bgr((src_cx + dx) as u32, (src_cy + dy) as u32);
            let off = (((dst_cy + dy) as usize) * 1920 + (src_cx + dx) as usize) * 4;
            raw[off] = b;
            raw[off + 1] = g;
            raw[off + 2] = r;
            raw[off + 3] = 255;
        }
    }
    let analysis = analyze_tab_scoreboard(&killer_tab, 100);
    assert!(
        analysis.is_killer_scoreboard(),
        "real Killer scoreboard (4 blue rows + red row 4 with killer perk) must return KillerBandRejected, got {:?}",
        analysis.failure
    );
}

#[test]
fn right_clipped_and_truncated_long_nickname_matching_preserves_digit_guard() {
    // Clipped/ellipsis HUD nickname matches interior/prefix of full Tab nickname
    assert!(
        fuzzy_suffix_similarity_opt("superlongsurvivorname", "superlongsurv", true) >= 0.90,
        "right-clipped HUD nickname must match prefix of Tab nickname"
    );
    // Unclipped >=6-char DBD-truncated HUD nickname (no digit conflict) also matches
    assert!(
        fuzzy_suffix_similarity_opt("verylongplayertagxyz", "verylongplay", false) >= 0.90,
        "DBD-truncated long HUD nickname must match Tab nickname"
    );
    // Anonymous-mode trailing digit mismatch MUST still return 0.0 when unclipped!
    assert_eq!(fuzzy_suffix_similarity_opt("sableward01", "sableward02", false), 0.0);
}

#[test]
fn swf_four_row_export_remaps_own_row_and_teammates_onto_peer_hud_slots() {
    // Player A reads a real 4-survivor DBD Tab scoreboard (`pair02`):
    // 3 teammate rows + Player A's own gold row (`own_row`) = 4 rows total.
    let frame = sample("pair02");
    let analysis = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(analysis.rows.len(), 3);
    assert!(analysis.own_row.is_some(), "own gold survivor row must be extracted for SWF sync");

    let mut tp_a = TeammatePerksState::new();
    tp_a.update_hud_portraits(&frame, 100, [false; 4]);
    let summary_a = tp_a.apply_tab_analysis(analysis);
    assert_eq!(summary_a.assigned_teammates, 3);
    assert_eq!(summary_a.assigned_perks, 12);

    let (_sig, wire) = tp_a.export_swf_perks().expect("Player A exports SWF perks");
    assert_eq!(wire.rows.len(), 4, "SWF export must include all 4 survivors (3 teammates + own)");

    // Player B is the survivor that appeared in Player A's HUD slot 1!
    // So on Player B's screen:
    //   B.hud_portraits[0] == A.hud_portraits[1]  (Player B themselves — must be excluded!)
    //   B.hud_portraits[1] == A.hud_portraits[0]  (Player A — must receive A's `own_row` perks!)
    //   B.hud_portraits[2] == A.hud_portraits[2]  (Teammate 2)
    //   B.hud_portraits[3] == A.hud_portraits[3]  (Teammate 3)
    let mut tp_b = TeammatePerksState::new();
    tp_b.hud_portraits[0] = tp_a.hud_portraits[1].clone();
    tp_b.hud_portraits[1] = tp_a.hud_portraits[0].clone();
    tp_b.hud_portraits[2] = tp_a.hud_portraits[2].clone();
    tp_b.hud_portraits[3] = tp_a.hud_portraits[3].clone();

    assert!(tp_b.apply_swf_perks(&wire, "PlayerA"));
    assert!(tp_b.slots[0].is_none(), "Player B's own slot 0 must stay empty");
    let (b_perks, b_teammates, _) = tp_b.hud_summary();
    assert_eq!(b_teammates, 3, "Player B must auto-bind all 3 teammates without pressing Tab");
    assert!(b_perks >= 11, "Player B must receive teammate + Player A perks (got {b_perks})");
    assert!(tp_b.scoreboard_read_complete(), "Player B marks Tab complete after full SWF bind");

    // Verify Player B's slot 1 received Player A's own perks (NOT Player B's own perks!).
    let own_ids: Vec<_> = tp_a
        .own_row
        .as_ref()
        .unwrap()
        .tiles
        .iter()
        .map(|t| t.as_ref().and_then(|x| x.catalog_id))
        .collect();
    let b_slot1_ids: Vec<_> = tp_b.slots[1]
        .as_ref()
        .unwrap()
        .tiles
        .iter()
        .map(|t| t.as_ref().and_then(|x| x.catalog_id))
        .collect();
    assert_eq!(b_slot1_ids, own_ids, "Player B's HUD slot 1 must receive Player A's own_row perks");
}

#[test]
fn swf_perks_export_sig_includes_names_partial_merge_and_slot0_guards() {
    // 1. Anonymous trailing-digit guard holds even when `allow_interior == true` (clipped HUD strip),
    //    while genuine truncated numeric prefixes ("player123" -> "player1") still match!
    assert_eq!(
        fuzzy_suffix_similarity_opt("megthomas01", "megthomas02", true),
        0.0,
        "anonymous mode megthomas01 vs megthomas02 must never fuzzy-match even when clipped"
    );
    assert!(
        fuzzy_suffix_similarity_opt("player123", "player1", true) >= 0.90,
        "genuine clipped numeric prefix must still match"
    );

    let frame = sample("pair02");
    let mut tp = TeammatePerksState::new();
    let _ = tp.update_hud_portraits(&frame, 100, [false; 4]);
    let mut analysis = analyze_tab_for_overlay(&frame, 100);
    let _ = tp.apply_tab_analysis(analysis.clone());

    // 2. Adding `tab_names` to a row MUST change `export_swf_perks` signature so OCR'd names re-broadcast!
    let (sig_before, _) = tp.export_swf_perks().expect("export before names");
    analysis.rows[0].tab_names = vec!["alice".into()];
    let _ = tp.apply_tab_analysis(analysis);
    let (sig_after, wire_full) = tp.export_swf_perks().expect("export after names");
    assert_ne!(sig_before, sig_after, "export_swf_perks signature must include tab_names");

    // 3. `apply_swf_perks` merges partial 2-row payload without wiping existing 4-row pending state,
    //    and returns `false` on identical repeat payloads (no echo/status churn!).
    let mut guest = TeammatePerksState::new();
    assert!(guest.apply_swf_perks(&wire_full, "Alice"));
    assert!(!guest.apply_swf_perks(&wire_full, "Alice"), "identical repeat SWF perks must be a no-op");
    let partial = crate::swf::SwfPerksWire {
        rows: wire_full.rows[..2].to_vec(),
        sent_ms: wire_full.sent_ms + 1,
    };
    let _ = guest.apply_swf_perks(&partial, "Bob");
    assert_eq!(guest.pending_rows.len(), 4, "partial SWF perks must merge rather than wipe existing rows");

    // 4. Slot-0 Obsession anchors cleanly on 4-row SWF payload (never skipped by `(1..=3)` filter!),
    //    and slot 0 NEVER leaks into 3-row local Tab assignment!
    let mut obs_state = TeammatePerksState::new();
    obs_state.hud_portraits = tp.hud_portraits.clone();
    obs_state.hud_obsession = Some(0);
    let mut obs_wire = wire_full.clone();
    // Make rows 0 and 1 share identical portraits (dup pair) where row 0 is the Obsession at HUD slot 0!
    obs_wire.rows[0].portrait_q = obs_wire.rows[3].portrait_q.clone();
    obs_wire.rows[1].portrait_q = obs_wire.rows[3].portrait_q.clone();
    obs_wire.rows[0].is_obsession = true;
    obs_wire.rows[1].is_obsession = false;
    obs_wire.rows[2].is_obsession = false;
    obs_wire.rows[3].is_obsession = false;
    let _ = obs_state.apply_swf_perks(&obs_wire, "Alice");
    assert_eq!(
        obs_state.pending_rows[0].bound_slot,
        Some(0),
        "4-row SWF payload must anchor slot-0 Obsession to disambiguate duplicate portraits"
    );
    assert!(obs_state.slots[0].is_none(), "own slot 0 must never display perks");
}

#[test]
fn effect_ring_keeps_each_loadout_on_the_right_survivor() {
    let tab = sample("pair02");
    // pair02 contains portraits and the scoreboard but no HUD names. Use
    // a real name strip so the live HUD visibility check runs as well.
    let mut hud = judgment_frame(
        include_bytes!("../../tests/fixtures/teammate-perks/judgment-hud-exits.png"),
        1920, 0, 395,
    );
    for y in 410..765 {
        let start = (y * 1920 + 88) * 4;
        hud.bgra_mut()[start..start + 80*4].copy_from_slice(&tab.row_bytes(y as u32)[88*4..168*4]);
    }
    for cy in HUD_PORTRAIT_Y.into_iter().skip(1) {
        for dy in -34i32..=34 {
            for dx in -34i32..=34 {
                if (20*20..=34*34).contains(&(dx*dx + dy*dy)) {
                    let i = (((cy as i32 + dy) * 1920 + HUD_PORTRAIT_X as i32 + dx) * 4) as usize;
                    hud.bgra_mut()[i..i+4].copy_from_slice(&[230, 45, 115, 255]);
                }
            }
        }
    }
    let mut expected = TeammatePerksState::new();
    expected.update_hud_portraits(&tab, 100, [false; 4]);
    expected.try_read_tab_scoreboard(&tab, 100);
    assert!(expected.has_all_twelve_perks());
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));
    let (statuses, scores, _, visible, _, _) =
        detector.scan_frame_with_portraits_masked_ex(&hud, 100, &[], [false; 4]);
    assert!(visible);
    let mut ds = crate::ds_tracker::DsTracker::new();
    ds.update(statuses, scores, visible, true);
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&hud, 100, ds.occluded_slots());
    tp.try_read_tab_scoreboard(&tab, 100);
    assert!(tp.has_all_twelve_perks(), "{statuses:?}");
    for j in 1..4 {
        for k in 0..4 {
            let tile = |state: &TeammatePerksState| {
                state.slots[j].as_ref().unwrap().tiles[k].as_ref().unwrap().rgba.clone()
            };
            assert!(tile(&expected) == tile(&tp), "slot {j} perk {k}");
        }
    }
}

#[test]
fn partial_tab_with_one_nickname_cannot_erase_confirmed_perks() {
    let tab = sample("pair02");
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&tab, 100, [false; 4]);
    tp.try_read_tab_scoreboard(&tab, 100);
    assert!(tp.has_all_twelve_perks());
    let mut weak = analyze_tab_scoreboard(&tab, 100);
    for row in &mut weak.rows {
        row.tiles[1..].fill(None);
        row.portrait = None;
        row.name_slot = None;
        row.tab_names.clear();
    }
    weak.rows[0].name_slot = Some(2);
    weak.read_perks = 3;
    tp.apply_tab_analysis(weak);
    assert!(tp.has_all_twelve_perks());
}
