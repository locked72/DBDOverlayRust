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
            let (diameter, x, y) = perk_layout_metrics(size, scale);
            assert!(2.0 * y - diameter >= 3.0 * scale);
            assert!((88.5 * scale) - 2.0 * y - diameter >= 3.0 * scale);
            assert!(x + y - diameter >= 3.0 * scale);
            assert!(2.0 * x - diameter >= 3.0 * scale);
        }
    }
}

#[test]
fn diamond_cluster_fits_clear_of_the_hud_on_both_sides() {
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
    for size in 0..3 {
        let cfg_right = Config { tp_enabled: true, tp_size_mode: size, tp_position_mode: 1, ..Config::default() };
        let (img_r, xr, _) = render_teammate_perks_overlay(&cfg_right, &tp, Some(game)).unwrap();
        assert_eq!(xr - vx, 330);
        assert!(img_r.width() >= 70 && img_r.width() <= 110, "size={size} right 2x2 width={}", img_r.width());

        let cfg_left = Config { tp_enabled: true, tp_size_mode: size, tp_position_mode: 0, ..Config::default() };
        let (img_l, xl, _) = render_teammate_perks_overlay(&cfg_left, &tp, Some(game)).unwrap();
        assert!(xl - vx >= 0 && (xl - vx + img_l.width() as i32) <= 98, "size={size} left 2x2 must stay clear of portraits");
    }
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
    for pos_mode in [0, 1] {
        cfg.tp_position_mode = pos_mode;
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

#[test]
fn gold_row_bottom_perk_never_drifts_off_center_across_ui_scales_and_backdrops() {
    fn place(png: &[u8], x: i64, y: i64) -> Frame {
        let img = image::load_from_memory(png).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut canvas, &img, x, y);
        let mut bgra = canvas.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(1920, 1080, bgra)
    }
    fn frame_to_rgba(f: &Frame) -> image::RgbaImage {
        let mut raw = f.contiguous_bgra().into_owned();
        for px in raw.chunks_exact_mut(4) { px.swap(0, 2); }
        image::RgbaImage::from_raw(f.width, f.height, raw).unwrap()
    }
    fn rgba_to_frame(img: &image::RgbaImage) -> Frame {
        let (w, h) = img.dimensions();
        let mut raw = img.as_raw().clone();
        for px in raw.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(w, h, raw)
    }
    fn scale_ui(base: &image::RgbaImage, ui_s: f32) -> image::RgbaImage {
        let sw = (1920.0 * ui_s).round() as u32;
        let sh = (1080.0 * ui_s).round() as u32;
        let scaled = image::imageops::resize(base, sw, sh, image::imageops::FilterType::Triangle);
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([38, 40, 46, 255]));
        let ox = ((1920 - sw as i32) / 2) as i64;
        let oy = ((1080 - sh as i32) / 2) as i64;
        image::imageops::replace(&mut canvas, &scaled, ox, oy);
        canvas
    }

    let wreckers = place(include_bytes!("../../tests/fixtures/teammate-perks/wreckers-tab.png"), 583, 178);
    let eyrie = place(include_bytes!("../../tests/fixtures/teammate-perks/eyrie-bright-tab.png"), 565, 165);
    let ormond = place(include_bytes!("../../tests/fixtures/teammate-perks/ormond-tab.png"), 565, 165);
    let coal = place(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"), 583, 178);

    // 1. UI scales that previously lost Row 0 Perk 0 (bottom perk) due to gold-banner symmetry drift
    for (name, frame, scales) in [
        ("wreckers", &wreckers, &[70i32, 80, 85, 88, 92, 95, 98, 100, 103][..]),
        ("eyrie", &eyrie, &[70, 85, 92, 95, 100][..]),
        ("ormond", &ormond, &[72, 85, 88, 95, 100][..]),
    ] {
        let base = frame_to_rgba(frame);
        for &pct in scales {
            let f = rgba_to_frame(&scale_ui(&base, pct as f32 / 100.0));
            let res = analyze_tab_for_overlay(&f, 100);
            let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
            assert_eq!(
                (res.read_perks, own_n),
                (12, 4),
                "{name} @ {pct}% must resolve all 12 teammate + 4 own perks (fitted={:?})",
                res.fitted_scale
            );
            if name == "wreckers" {
                assert_eq!(
                    res.own_row.as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
                    Some("perk_survivor_balanced_landing"),
                    "wreckers @ {pct}% own bottom perk (tiles[0]) must resolve to Balanced Landing"
                );
            }
        }
    }

    // 2. Bright snow blend, dark fade-in, and lifted gamma ReShade must preserve all 16 perks
    for (label, tf) in [
        ("Bright-Snow-70%", Box::new(|v: u8| ((u32::from(v) * 70 + 215 * 30) / 100) as u8) as Box<dyn Fn(u8) -> u8>),
        ("Dark-Fade-55%", Box::new(|v: u8| ((u32::from(v) * 55 + 20 * 45) / 100) as u8)),
        ("Lifted-Gamma-1.45", Box::new(|v: u8| ((v as f32 / 255.0).powf(1.0 / 1.45) * 255.0).clamp(0.0, 255.0) as u8)),
    ] {
        let mut f = coal.clone();
        for px in f.bgra_mut().chunks_exact_mut(4) {
            px[0] = tf(px[0]);
            px[1] = tf(px[1]);
            px[2] = tf(px[2]);
        }
        let res = analyze_tab_for_overlay(&f, 100);
        let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
        assert_eq!(
            (res.read_perks, own_n),
            (12, 4),
            "coal under {label} must resolve all 12 teammate + 4 own perks"
        );
        assert_eq!(
            res.own_row.as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
            Some("perk_survivor_balanced_landing"),
            "coal under {label} own bottom perk must be Balanced Landing"
        );
    }
}

#[test]
fn colorblind_deuteranopia_and_tritanopia_scoreboards_resolve_all_sixteen_perks() {
    fn place(png: &[u8], x: i64, y: i64) -> Frame {
        let img = image::load_from_memory(png).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut canvas, &img, x, y);
        let mut bgra = canvas.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(1920, 1080, bgra)
    }
    let coal = place(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"), 583, 178);
    let ormond = place(include_bytes!("../../tests/fixtures/teammate-perks/ormond-tab.png"), 565, 165);
    let apply_cb = |src: &Frame, mode: &str| -> Frame {
        let mut f = src.clone();
        for px in f.bgra_mut().chunks_exact_mut(4) {
            let (bf, gf, rf) = (px[0] as f32, px[1] as f32, px[2] as f32);
            let (nr, ng, nb) = match mode {
                "Tritanopia" => (0.95 * rf + 0.05 * gf, 0.433 * gf + 0.567 * bf, 0.475 * gf + 0.525 * bf),
                "Deuteranopia" => (0.625 * rf + 0.375 * gf, 0.70 * rf + 0.30 * gf, 0.30 * gf + 0.70 * bf),
                _ => (0.567 * rf + 0.433 * gf, 0.558 * rf + 0.442 * gf, 0.242 * gf + 0.758 * bf),
            };
            px[0] = nb.clamp(0.0, 255.0) as u8;
            px[1] = ng.clamp(0.0, 255.0) as u8;
            px[2] = nr.clamp(0.0, 255.0) as u8;
        }
        f
    };

    for mode in ["Protanopia", "Deuteranopia", "Tritanopia"] {
        for (fname, src) in [("coal", &coal), ("ormond", &ormond)] {
            let f = apply_cb(src, mode);
            let res = analyze_tab_for_overlay(&f, 100);
            let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
            assert_eq!(
                (res.read_perks, own_n),
                (12, 4),
                "{fname} under {mode} must resolve all 12 teammate + 4 own perks (fail={:?})",
                res.failure
            );
        }
    }
}

#[test]
fn stretched_aspect_ratio_scoreboards_recover_all_perks_including_bottom_slot() {
    fn place(png: &[u8], x: i64, y: i64) -> image::RgbaImage {
        let img = image::load_from_memory(png).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut canvas, &img, x, y);
        canvas
    }
    let coal = place(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"), 583, 178);
    let eyrie = place(include_bytes!("../../tests/fixtures/teammate-perks/eyrie-bright-tab.png"), 565, 165);

    for (fname, base) in [("coal", &coal), ("eyrie", &eyrie)] {
        for (label, src_w, src_h, dst_w, dst_h) in [
            ("1440x1080->1920x1080", 1440u32, 1080u32, 1920u32, 1080u32),
            ("1600x1080->1920x1080", 1600, 1080, 1920, 1080),
            ("1728x1080->1920x1080", 1728, 1080, 1920, 1080),
            ("1680x1050->1920x1080", 1680, 1050, 1920, 1080),
            ("1920x1080->1920x1200", 1920, 1080, 1920, 1200),
        ] {
            let aspect = src_w as f32 / src_h as f32;
            let rendered = if aspect < 16.0 / 9.0 - 0.01 {
                let ch = (src_w as f32 * 9.0 / 16.0).round() as u32;
                let scaled = image::imageops::resize(base, src_w, ch, image::imageops::FilterType::Triangle);
                let mut canvas = image::RgbaImage::from_pixel(src_w, src_h, image::Rgba([38, 40, 46, 255]));
                image::imageops::replace(&mut canvas, &scaled, 0, ((src_h - ch) / 2) as i64);
                canvas
            } else {
                image::imageops::resize(base, src_w, src_h, image::imageops::FilterType::Triangle)
            };
            let stretched = image::imageops::resize(&rendered, dst_w, dst_h, image::imageops::FilterType::Triangle);
            let (w, h) = stretched.dimensions();
            let mut raw = stretched.into_raw();
            for px in raw.chunks_exact_mut(4) { px.swap(0, 2); }
            let frame = Frame::from_bgra(w, h, raw);
            let res = analyze_tab_for_overlay(&frame, 100);
            let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
            assert_eq!(
                (res.read_perks, own_n),
                (12, 4),
                "{fname} stretched {label} must resolve all 12 teammate + 4 own perks (scale={:?}, fail={:?})",
                res.fitted_scale,
                res.failure
            );
        }
    }
}

#[test]
fn four_row_fallback_and_own_row_merge_and_swf_own_anchor_work_end_to_end() {
    let frame = sample("pair02");
    let full = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(full.rows.len(), 3);
    assert!(full.own_row.is_some());

    // 1. `own_row` must MERGE partial reads instead of overwriting & losing tiles!
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    let mut part1 = full.clone();
    part1.own_row.as_mut().unwrap().tiles[0] = None; // missing bottom perk on own_row
    tp.apply_tab_analysis(part1);
    assert!(tp.has_all_twelve_perks());
    assert!(!tp.has_complete_own_perks(), "own_row missing tiles[0] must not report complete");

    let mut part2 = full.clone();
    part2.own_row.as_mut().unwrap().tiles[3] = None; // has tiles[0], missing tiles[3]
    tp.apply_tab_analysis(part2);
    assert!(
        tp.has_complete_own_perks(),
        "own_row must merge tiles[0] from read 2 with tiles[3] from read 1 to reach 4/4!"
    );

    // 2. 4-row `TabReadAnalysis` (e.g. `own_highlighted == false`) must support OCR masking,
    //    follow-up perk upgrades, and completion!
    let mut four_row = full.clone();
    let own = four_row.own_row.take().unwrap();
    four_row.rows.insert(0, own);
    four_row.rows[1].tiles[0] = None; // 11/12 teammate perks initially
    four_row.read_perks = 15;
    let mut tp4 = TeammatePerksState::new();
    tp4.update_hud_portraits(&frame, 100, [false; 4]);
    let mut ambig4 = four_row.clone();
    ambig4.rows[0].portrait_ambiguous = true;
    ambig4.rows[1].portrait_ambiguous = true;
    let (mask4, _) = tp4.unresolved_row_mask_and_taken(&ambig4);
    assert!(mask4[0] && mask4[1], "4-row analysis must report unresolved duplicate rows for OCR: {mask4:?}");

    tp4.apply_tab_analysis(four_row);
    assert_eq!(tp4.hud_summary().0, 11);
    let mut four_row_full = full.clone();
    let own_full = four_row_full.own_row.take().unwrap();
    four_row_full.rows.insert(0, own_full);
    four_row_full.read_perks = 16;
    tp4.apply_tab_analysis(four_row_full);
    assert_eq!(
        tp4.hud_summary().0,
        12,
        "4-row follow-up Tab read must upgrade missing teammate perk from 11 -> 12"
    );
    assert!(tp4.has_all_twelve_perks());

    // 3. `same_tab_player` must distinguish duplicate-portrait players with identical builds using `tab_names`!
    let mut dup_a = full.rows[0].clone();
    dup_a.portrait_ambiguous = true;
    dup_a.tab_names = vec!["alice".into()];
    let mut dup_b = dup_a.clone();
    dup_b.tab_names = vec!["bob".into()];
    assert!(same_tab_player(&dup_a, &dup_a), "same tab_name must match");
    assert!(!same_tab_player(&dup_a, &dup_b), "disjoint tab_names must not match even with identical perks");

    // 4. `apply_swf_perks` anchors local `own_row` to HUD slot 0 so local-player-duplicate characters
    //    resolve in 0ms without OCR!
    let mut tp_local = TeammatePerksState::new();
    tp_local.update_hud_portraits(&frame, 100, [false; 4]);
    let mut local_ana = full.clone();
    // Make local player (own_row) and teammate 0 share the exact same portrait!
    local_ana.own_row.as_mut().unwrap().portrait = local_ana.rows[0].portrait.clone();
    tp_local.hud_portraits[0] = tp_local.hud_portraits[2].clone();
    // Local Tab only captured 3/4 perks on teammate 0, while own_row is known to be slot 0!
    local_ana.rows[0].tiles[0] = None;
    tp_local.apply_tab_analysis(local_ana.clone());
    // Incoming 4-row SWF payload from a friend has all 4 perks for teammate 0 (and duplicate portrait with local)
    let mut friend_state = TeammatePerksState::new();
    let mut friend_ana = full.clone();
    friend_ana.own_row.as_mut().unwrap().portrait = friend_ana.rows[0].portrait.clone();
    friend_state.pending_rows = friend_ana.rows;
    friend_state.own_row = friend_ana.own_row;
    let (_, swf_wire) = friend_state.export_swf_perks().unwrap();
    assert!(tp_local.apply_swf_perks(&swf_wire, "Friend"));
    assert_eq!(
        tp_local.hud_summary().0,
        12,
        "local own_row anchored to slot 0 must disambiguate duplicate portrait during SWF merge"
    );

    // 5. `render_signature()` must change when a resolved tile's rarity background RGB changes.
    let sig_purple = tp_local.render_signature();
    if let Some(slot) = tp_local.slots[1].as_mut() {
        let id = slot.tiles[0].as_ref().unwrap().catalog_id.unwrap();
        slot.tiles[0] = crate::perk_artwork::build_tile_from_id(id, [52, 94, 49]); // Tier-2 green
    }
    assert_ne!(
        sig_purple,
        tp_local.render_signature(),
        "render_signature must invalidate when a perk's rarity background changes"
    );
}

#[test]
fn resolve_strict_never_hallucinates_on_empty_slots_red_notifications_or_colorblind_killer() {
    // 1. `pair03` has a genuine empty perk slot: `analyze_tab_for_overlay` (with `resolve_strict`)
    //    must keep that slot empty and stay locked at ~1.00 without false anisotropic stretching.
    let pair03 = sample("pair03");
    let p3 = analyze_tab_for_overlay(&pair03, 100);
    assert_eq!(p3.rows.len(), 3);
    assert_eq!(p3.read_perks, 11, "pair03 empty slot must never be hallucinated by resolve_strict");
    assert!(
        p3.fitted_scale.is_some_and(|s| (s - 1.0).abs() <= 0.02),
        "pair03 with 11 perks must stay unstretched at ~1.00, got {:?}",
        p3.fitted_scale
    );

    // 2. Red notification popup (`terrifier-invalid-perk.png`) must still be rejected through
    //    `analyze_tab_for_overlay` (not just `analyze_tab_scoreboard`).
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/teammate-perks");
    let scoreboard = image::open(root.join("terrifier-scoreboard-perks.png")).unwrap().into_rgba8();
    let notification = image::open(root.join("terrifier-invalid-perk.png")).unwrap().into_rgba8();
    let mut obscured = Frame::from_bgra(1920, 1080, vec![48; 1920 * 1080 * 4]);
    for (x, y, pixel) in scoreboard.enumerate_pixels() {
        let offset = (((178 + y) * 1920 + 583 + x) * 4) as usize;
        obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    for dy in -18i32..=18 {
        for dx in -18i32..=18 {
            if dx.abs() + dy.abs() <= 18 {
                let pixel = notification.get_pixel((21 + dx) as u32, (23 + dy) as u32);
                let offset = (((484 + dy) * 1920 + 798 + dx) * 4) as usize;
                obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
    }
    let ov_obs = analyze_tab_for_overlay(&obscured, 100);
    assert_eq!(ov_obs.read_perks, 11, "overlay resolver must still reject red notification text");
    assert!(ov_obs.rows[1].tiles[1].is_none());

    // 3. Killer scoreboard (4 blue survivor rows with 0 survivor perks + crimson row 4 with Killer perk)
    //    must NEVER produce survivor perks even under Protanopia / Deuteranopia / Tritanopia!
    let pair_img = image::open(root.join("pair02.png")).unwrap().into_rgba8();
    let mut raw = vec![28u8; 1920 * 1080 * 4];
    for &ry in &[255i32, 368, 482, 596] {
        for y in (ry - 45)..(ry + 25) {
            for x in 595..715 {
                let off = (y as usize * 1920 + x as usize) * 4;
                raw[off..off + 4].copy_from_slice(&[118, 84, 52, 255]);
            }
        }
    }
    for y in (710 - 45)..(710 + 25) {
        for x in 595..715 {
            let off = (y as usize * 1920 + x as usize) * 4;
            raw[off..off + 4].copy_from_slice(&[22, 22, 155, 255]);
        }
    }
    for dy in -26i32..26 {
        for dx in -26i32..26 {
            let p = pair_img.get_pixel((744 + dx) as u32, (255 + dy) as u32).0;
            let off = ((710 + dy) as usize * 1920 + (744 + dx) as usize) * 4;
            raw[off..off + 4].copy_from_slice(&[p[2], p[1], p[0], 255]);
        }
    }
    let killer_base = Frame::from_bgra(1920, 1080, raw);
    for mode in ["Normal", "Protanopia", "Deuteranopia", "Tritanopia"] {
        let mut f = killer_base.clone();
        if mode != "Normal" {
            for px in f.bgra_mut().chunks_exact_mut(4) {
                let (bf, gf, rf) = (px[0] as f32, px[1] as f32, px[2] as f32);
                let (nr, ng, nb) = match mode {
                    "Tritanopia" => (0.95 * rf + 0.05 * gf, 0.433 * gf + 0.567 * bf, 0.475 * gf + 0.525 * bf),
                    "Deuteranopia" => (0.625 * rf + 0.375 * gf, 0.70 * rf + 0.30 * gf, 0.30 * gf + 0.70 * bf),
                    _ => (0.567 * rf + 0.433 * gf, 0.558 * rf + 0.442 * gf, 0.242 * gf + 0.758 * bf),
                };
                px[0] = nb.clamp(0.0, 255.0) as u8;
                px[1] = ng.clamp(0.0, 255.0) as u8;
                px[2] = nr.clamp(0.0, 255.0) as u8;
            }
        }
        let res = analyze_tab_for_overlay(&f, 100);
        assert_eq!(res.read_perks, 0, "Killer scoreboard under {mode} must never return perks");
        assert!(res.own_row.is_none(), "Killer scoreboard under {mode} must never set own_row");
        assert!(res.failure.is_some(), "Killer scoreboard under {mode} must fail cleanly");
    }
}

#[test]
fn xl_2x2_cluster_at_low_hud_scale_stays_clear_of_portrait_occlusion_box() {
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let cfg = Config {
        tp_enabled: true,
        tp_size_mode: 2,
        tp_position_mode: 0,
        ..Config::default()
    };
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
    for hud_scale in [70, 75, 85, 100] {
        let vp = crate::capture::GameViewport::unstretched(game);
        let (x, _y, w, _h) = teammate_perks_bounds_vp(&cfg, &tp, Some(vp), hud_scale, true, false).unwrap();
        let h_scale = hud_scale as f32 / 100.0;
        let portrait_left = (128.0 * h_scale).round() as i32 - (28.0 * h_scale).round() as i32;
        let tp_right = (x - vx) + w as i32;
        assert!(
            tp_right + 2 <= portrait_left,
            "XL 2x2 cluster at {hud_scale}% HUD scale (right={tp_right}) must stay clear of portrait occlusion box (left={portrait_left})"
        );
    }
}

#[test]
fn all_180_bundled_perks_detect_and_resolve_across_rarities() {
    #[derive(serde::Deserialize)]
    struct M { tile_size: u32, columns: u32, records: Vec<R> }
    #[derive(serde::Deserialize)]
    struct R { id: String }
    let manifest: M = serde_json::from_str(
        include_str!("../../assets/data/teammate_perks.json").trim_start_matches('\u{feff}')
    ).unwrap();
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png")).unwrap().into_rgba8();

    for (rname, bg) in [
        ("T3-purple", [88u8, 48, 118]),
        ("T2-green",  [44, 108, 52]),
        ("T1-amber",  [148, 108, 36]),
        ("Blue",      [44, 82, 126]),
    ] {
        for (idx, rec) in manifest.records.iter().enumerate() {
            let ax = idx as u32 % manifest.columns * manifest.tile_size;
            let ay = idx as u32 / manifest.columns * manifest.tile_size;
            let art = image::imageops::crop_imm(&atlas, ax, ay, manifest.tile_size, manifest.tile_size).to_image();
            let side = 120u32;
            let (cx, cy, half) = (60i32, 60i32, 26i32);
            let mut canvas = vec![0u8; (side * side * 4) as usize];
            for px in canvas.chunks_exact_mut(4) {
                px.copy_from_slice(&[54, 52, 46, 255]);
            }
            let art_sz = 44u32;
            let art_r = image::imageops::resize(&art, art_sz, art_sz, image::imageops::FilterType::Lanczos3);
            let art_off = cx - (art_sz as i32 / 2);
            for y in 0..side as i32 {
                for x in 0..side as i32 {
                    let dx = (x - cx) as f32;
                    let dy = (y - cy) as f32;
                    let d = dx.abs() + dy.abs();
                    let off = ((y as u32 * side + x as u32) * 4) as usize;
                    if d <= 25.0 {
                        let mut rgb = if d >= 23.0 { [26u8, 22, 24] } else { bg };
                        let (lx, ly) = (x - art_off, y - art_off);
                        if lx >= 0 && ly >= 0 && lx < art_sz as i32 && ly < art_sz as i32 {
                            let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                            if aa > 0 {
                                for c in 0..3 {
                                    let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                    rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                                }
                            }
                        }
                        canvas[off] = rgb[2];
                        canvas[off + 1] = rgb[1];
                        canvas[off + 2] = rgb[0];
                        canvas[off + 3] = 255;
                    }
                    if dx > 2.0 && dy < -2.0 && d >= 25.5 && d <= 29.5 && ((x + y) % 4 == 0) {
                        canvas[off..off + 4].copy_from_slice(&[240, 240, 240, 255]);
                    }
                }
            }
            let frame = Frame::from_bgra(side, side, canvas);
            assert!(perk_diamond_score(&frame, cx, cy, half) > 0.0, "{rname} failed perk_diamond_score: {}", rec.id);
            let tile = capture_diamond_tile(&frame, cx, cy, half).unwrap();
            let resolved = crate::perk_artwork::resolve(&tile)
                .unwrap_or_else(|| panic!("{rname} failed resolve: {} ({:?})", rec.id, crate::perk_artwork::match_details(&tile)));
            assert_eq!(resolved.catalog_id, Some(rec.id.as_str()), "{rname} misclassified {}", rec.id);
        }
    }
}

#[test]
fn bright_snow_backdrop_does_not_cause_symmetry_neg_inf_or_drop_perks() {
    fn place(png: &[u8], x: i64, y: i64) -> Frame {
        let img = image::load_from_memory(png).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([235, 240, 245, 255]));
        image::imageops::replace(&mut canvas, &img, x, y);
        let mut bgra = canvas.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(1920, 1080, bgra)
    }

    // 1. Realistic translucent Tab (65% opacity) over bright Ormond snow / Eyrie sky (`RGB = 240`).
    let mut snow_coal = place(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"), 583, 178);
    for px in snow_coal.bgra_mut().chunks_exact_mut(4) {
        px[0] = ((u32::from(px[0]) * 65 + 242 * 35) / 100) as u8;
        px[1] = ((u32::from(px[1]) * 65 + 240 * 35) / 100) as u8;
        px[2] = ((u32::from(px[2]) * 65 + 238 * 35) / 100) as u8;
    }
    let res_snow = analyze_tab_for_overlay(&snow_coal, 100);
    let own_snow = res_snow.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
    assert_eq!(
        (res_snow.read_perks, own_snow),
        (12, 4),
        "65% translucent Tab over bright snow must resolve all 12 teammate + 4 own perks (scale={:?}, fail={:?})",
        res_snow.fitted_scale,
        res_snow.failure
    );

    // 2. Direct white snow backdrop (`V = 215, S = 0`) behind the entire upper exterior (`d >= 25, dy < 0`)
    //    of perk (744, 255): `perk_center_symmetry_score_aniso` MUST stay finite and never drop the perk!
    let mut white_top = place(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"), 583, 178);
    for dy in -34i32..0 {
        for dx in -34i32..=34 {
            if dx.abs() + dy.abs() >= 26 {
                let off = (((255 + dy) as usize * 1920) + (744 + dx) as usize) * 4;
                white_top.bgra_mut()[off..off + 4].copy_from_slice(&[215, 215, 215, 255]);
            }
        }
    }
    let sym = perk_center_symmetry_score_aniso(&white_top, 744, 255, 26, 26);
    assert!(
        sym.is_finite(),
        "bright white snow above perk 0 must NEVER return NEG_INFINITY from symmetry score (got {sym})"
    );
    let res_wt = analyze_tab_for_overlay(&white_top, 100);
    let own_wt = res_wt.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
    assert_eq!((res_wt.read_perks, own_wt), (12, 4), "white snow above row 0 perk 0 must keep all 16 perks");
}

#[test]
fn all_180_perks_resolve_at_70pct_ui_shifted_and_two_empty_slots_fast_lock() {
    // 1. All 180 bundled perks at 70% UI scale (`half = 18`, `art_sz = 31`) with a `(+2, -1)`
    //    crop offset must resolve cleanly through `resolve_in_frame` with zero failures!
    #[derive(serde::Deserialize)]
    struct M { tile_size: u32, columns: u32, records: Vec<R> }
    #[derive(serde::Deserialize)]
    struct R { id: String }
    let manifest: M = serde_json::from_str(
        include_str!("../../assets/data/teammate_perks.json").trim_start_matches('\u{feff}')
    ).unwrap();
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png")).unwrap().into_rgba8();
    for (idx, rec) in manifest.records.iter().enumerate() {
        let ax = idx as u32 % manifest.columns * manifest.tile_size;
        let ay = idx as u32 / manifest.columns * manifest.tile_size;
        let art = image::imageops::crop_imm(&atlas, ax, ay, manifest.tile_size, manifest.tile_size).to_image();
        let side = 80u32;
        let (cx, cy, half) = (40i32, 40i32, 18i32);
        let mut canvas = vec![0u8; (side * side * 4) as usize];
        for px in canvas.chunks_exact_mut(4) { px.copy_from_slice(&[54, 52, 46, 255]); }
        let art_sz = 31u32;
        let art_r = image::imageops::resize(&art, art_sz, art_sz, image::imageops::FilterType::Lanczos3);
        let art_off = cx - (art_sz as i32 / 2);
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let d = dx.abs() + dy.abs();
                let off = ((y as u32 * side + x as u32) * 4) as usize;
                if d <= 16.5 {
                    let mut rgb = if d >= 14.5 { [24u8, 22, 24] } else { [88u8, 48, 118] };
                    let (lx, ly) = (x - art_off, y - art_off);
                    if lx >= 0 && ly >= 0 && lx < art_sz as i32 && ly < art_sz as i32 {
                        let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                        if aa > 0 {
                            for c in 0..3 {
                                let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                            }
                        }
                    }
                    canvas[off] = rgb[2];
                    canvas[off + 1] = rgb[1];
                    canvas[off + 2] = rgb[0];
                    canvas[off + 3] = 255;
                }
            }
        }
        let frame = Frame::from_bgra(side, side, canvas);
        let tile = capture_diamond_tile(&frame, cx + 2, cy - 1, half).unwrap();
        let res = crate::perk_artwork::resolve_in_frame(&tile, |dx, dy| {
            capture_diamond_tile(&frame, cx + 2 + dx, cy - 1 + dy, half)
        });
        assert_eq!(
            res.as_ref().and_then(|t| t.catalog_id),
            Some(rec.id.as_str()),
            "70% shifted (+2,-1) perk failed resolve_in_frame: {} ({:?})",
            rec.id,
            crate::perk_artwork::match_details(&tile)
        );
    }

    // 2. Partial normal scoreboard with 2 empty slots (14/16 perks) must stay exact at 1.00
    //    without hallucinating either empty slot or falling into slow stretched search!
    let mut p3_two_empty = sample("pair03");
    for dy in -24i32..=24 {
        for dx in -24i32..=24 {
            let off = (((483 + dy) as usize * 1920) + (744 + dx) as usize) * 4;
            p3_two_empty.bgra_mut()[off..off + 4].copy_from_slice(&[48, 48, 48, 255]);
        }
    }
    let res = analyze_tab_for_overlay(&p3_two_empty, 100);
    let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
    assert_eq!((res.read_perks, own_n), (10, 4), "two empty slots must stay empty (10 teammate + 4 own)");
    assert!(
        res.fitted_scale.is_some_and(|s| (s - 1.0).abs() <= 0.01),
        "14-perk unstretched scoreboard must fast-lock at 1.00, got {:?}",
        res.fitted_scale
    );
}

#[test]
fn tritanopia_tier1_amber_and_dark_backdrop_colorblind_perks_resolve_and_killer_rejects() {
    // 1. Tier-1 amber/yellow perk (`[148, 108, 36]` and `[120, 92, 40]`) under 100% Tritanopia
    //    must NOT be misclassified as a red notification popup!
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png")).unwrap().into_rgba8();
    let art = image::imageops::crop_imm(&atlas, 0, 0, 96, 96).to_image(); // A Place For Us
    let art_r = image::imageops::resize(&art, 44, 44, image::imageops::FilterType::Lanczos3);
    for raw_bg in [[148u8, 108, 36], [120u8, 92, 40]] {
        let side = 120u32;
        let (cx, cy, half) = (60i32, 60i32, 26i32);
        let mut canvas = vec![0u8; (side * side * 4) as usize];
        for px in canvas.chunks_exact_mut(4) {
            px.copy_from_slice(&[54, 52, 46, 255]);
        }
        let art_off = cx - 22;
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let d = dx.abs() + dy.abs();
                let off = ((y as u32 * side + x as u32) * 4) as usize;
                if d <= 24.0 {
                    let mut rgb = if d >= 21.0 { [24u8, 22, 24] } else { raw_bg };
                    let (lx, ly) = (x - art_off, y - art_off);
                    if lx >= 0 && ly >= 0 && lx < 44 && ly < 44 {
                        let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                        if aa > 0 {
                            for c in 0..3 {
                                let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                            }
                        }
                    }
                    canvas[off] = rgb[2];
                    canvas[off + 1] = rgb[1];
                    canvas[off + 2] = rgb[0];
                    canvas[off + 3] = 255;
                }
            }
        }
        // Apply 100% Tritanopia transform
        for px in canvas.chunks_exact_mut(4) {
            let (bf, gf, rf) = (px[0] as f32, px[1] as f32, px[2] as f32);
            px[2] = (0.95 * rf + 0.05 * gf).clamp(0.0, 255.0) as u8;
            px[1] = (0.433 * gf + 0.567 * bf).clamp(0.0, 255.0) as u8;
            px[0] = (0.475 * gf + 0.525 * bf).clamp(0.0, 255.0) as u8;
        }
        let frame = Frame::from_bgra(side, side, canvas);
        assert!(
            perk_diamond_score(&frame, cx, cy, half) > 0.0,
            "Tier-1 amber {raw_bg:?} under 100% Tritanopia must pass perk_diamond_score"
        );
        assert!(
            !slot_is_empty_or_red_notification(&frame, cx, cy, half, half),
            "Tier-1 amber {raw_bg:?} under 100% Tritanopia must NOT be flagged as red notification"
        );
    }

    // 2. Dark indoor map backdrop (`RGB = 22..28`) under Deuteranopia/Tritanopia must still detect
    //    achromatic dark-framed perks (no failure from `corner_mean_v - border_mean_v < 8.0`).
    let mut dark_pair = sample("pair02");
    for px in dark_pair.bgra_mut().chunks_exact_mut(4) {
        let (bf, gf, rf) = (px[0] as f32 * 0.72, px[1] as f32 * 0.72, px[2] as f32 * 0.72);
        // Deuteranopia
        px[2] = (0.625 * rf + 0.375 * gf).clamp(0.0, 255.0) as u8;
        px[1] = (0.70 * rf + 0.30 * gf).clamp(0.0, 255.0) as u8;
        px[0] = (0.30 * gf + 0.70 * bf).clamp(0.0, 255.0) as u8;
    }
    let res_dark_cb = analyze_tab_for_overlay(&dark_pair, 100);
    let own_dark_cb = res_dark_cb.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
    assert_eq!(
        (res_dark_cb.read_perks, own_dark_cb),
        (12, 4),
        "dark indoor backdrop under Deuteranopia must still resolve all 16 perks (fail={:?})",
        res_dark_cb.failure
    );

    // 3. Protanopia & Deuteranopia Killer scoreboards must specifically return `KillerBandRejected`
    //    (not `NoScoreboardFit`) so TabWorker latches `perks_done` immediately!
    let pair = sample("pair02");
    let mut raw = vec![28u8; 1920 * 1080 * 4];
    for &ry in &[255i32, 369, 483, 597] {
        for y in (ry - 45)..(ry + 25) {
            for x in 595..715 {
                let off = (y as usize * 1920 + x as usize) * 4;
                raw[off..off + 4].copy_from_slice(&[118, 84, 52, 255]);
            }
        }
    }
    for y in (710 - 45)..(710 + 25) {
        for x in 595..715 {
            let off = (y as usize * 1920 + x as usize) * 4;
            raw[off..off + 4].copy_from_slice(&[22, 22, 155, 255]);
        }
    }
    for dy in -26i32..26 {
        for dx in -26i32..26 {
            let (b, g, r) = pair.pixel_bgr((744 + dx) as u32, (255 + dy) as u32);
            let off = ((710 + dy) as usize * 1920 + (744 + dx) as usize) * 4;
            raw[off..off + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    for mode in ["Protanopia", "Deuteranopia", "Tritanopia"] {
        let mut f = Frame::from_bgra(1920, 1080, raw.clone());
        for px in f.bgra_mut().chunks_exact_mut(4) {
            let (bf, gf, rf) = (px[0] as f32, px[1] as f32, px[2] as f32);
            let (nr, ng, nb) = match mode {
                "Tritanopia" => (0.95 * rf + 0.05 * gf, 0.433 * gf + 0.567 * bf, 0.475 * gf + 0.525 * bf),
                "Deuteranopia" => (0.625 * rf + 0.375 * gf, 0.70 * rf + 0.30 * gf, 0.30 * gf + 0.70 * bf),
                _ => (0.567 * rf + 0.433 * gf, 0.558 * rf + 0.442 * gf, 0.242 * gf + 0.758 * bf),
            };
            px[0] = nb.clamp(0.0, 255.0) as u8;
            px[1] = ng.clamp(0.0, 255.0) as u8;
            px[2] = nr.clamp(0.0, 255.0) as u8;
        }
        let res = analyze_tab_for_overlay(&f, 100);
        assert!(
            res.is_killer_scoreboard(),
            "Killer scoreboard under {mode} must return KillerBandRejected, got {:?}",
            res.failure
        );
    }
}

#[test]
fn stretched_4x3_and_5x4_at_low_ui_scales_resolve_all_sixteen_perks() {
    let img = image::load_from_memory(include_bytes!("../../tests/fixtures/teammate-perks/dec1-coal-tab.png"))
        .unwrap()
        .into_rgba8();
    let mut base = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
    image::imageops::replace(&mut base, &img, 583, 178);

    for (label, src_w, src_h, ui_pct) in [
        ("1440x1080@70%", 1440u32, 1080u32, 70i32),
        ("1440x1080@75%", 1440, 1080, 75),
        ("1440x1080@80%", 1440, 1080, 80),
        ("1280x1024@75%", 1280, 1024, 75),
        ("1280x1024@80%", 1280, 1024, 80),
    ] {
        let ui_s = ui_pct as f32 / 100.0;
        let sw = (1920.0 * ui_s).round() as u32;
        let sh = (1080.0 * ui_s).round() as u32;
        let ui_scaled = image::imageops::resize(&base, sw, sh, image::imageops::FilterType::Triangle);
        let mut ui_canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([38, 40, 46, 255]));
        image::imageops::replace(&mut ui_canvas, &ui_scaled, ((1920 - sw as i32) / 2) as i64, ((1080 - sh as i32) / 2) as i64);

        let ch = (src_w as f32 * 9.0 / 16.0).round() as u32;
        let res_scaled = image::imageops::resize(&ui_canvas, src_w, ch, image::imageops::FilterType::Triangle);
        let mut rendered = image::RgbaImage::from_pixel(src_w, src_h, image::Rgba([38, 40, 46, 255]));
        image::imageops::replace(&mut rendered, &res_scaled, 0, ((src_h - ch) / 2) as i64);
        let stretched = image::imageops::resize(&rendered, 1920, 1080, image::imageops::FilterType::Triangle);
        let mut raw = stretched.into_raw();
        for px in raw.chunks_exact_mut(4) { px.swap(0, 2); }
        let frame = Frame::from_bgra(1920, 1080, raw);

        // Test BOTH with configured ui_scale_pct=ui_pct AND default ui_scale_pct=100!
        for cfg_pct in [ui_pct, 100] {
            let res = analyze_tab_for_overlay(&frame, cfg_pct);
            let own_n = res.own_row.as_ref().map_or(0, |r| r.tiles.iter().flatten().count());
            assert_eq!(
                (res.read_perks, own_n),
                (12, 4),
                "stretched {label} (cfg={cfg_pct}%) must resolve all 16 perks (scale={:?}, fail={:?})",
                res.fitted_scale,
                res.failure
            );
        }
    }
}

#[test]
fn symmetric_tab_names_stale_own_row_and_swf_mutual_uniqueness() {
    let frame = sample("pair02");
    let full = analyze_tab_for_overlay(&frame, 100);

    // 1. `same_tab_player` must match symmetrically whether the shorter or longer OCR name is `a` or `b`!
    let mut short_name = full.rows[0].clone();
    short_name.tab_names = vec!["miranorth".into()];
    let mut long_name = full.rows[0].clone();
    long_name.tab_names = vec!["siennashawmiranorth".into()];
    assert!(
        same_tab_player(&long_name, &short_name),
        "long -> short tab_names must match"
    );
    assert!(
        same_tab_player(&short_name, &long_name),
        "short -> long tab_names must ALSO match symmetrically!"
    );

    // 2. Transitioning from 3 rows + `own_row` (4/4) to a 4-row fallback where 1 row is missing a perk
    //    must clear stale `self.own_row` so `has_complete_own_perks()` doesn't falsely stay true!
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    let mut first = full.clone();
    first.rows[0].tiles[0] = None;
    first.read_perks = 11;
    tp.apply_tab_analysis(first);
    assert!(tp.has_complete_own_perks());

    let mut four_row = full.clone();
    let mut own = four_row.own_row.take().unwrap();
    own.tiles[0] = None; // own row in 4-row fallback only has 3/4 perks
    four_row.rows.insert(0, own);
    four_row.read_perks = 15; // 12 teammate perks (upgrades 11 -> 12!) + 3 own perks
    tp.apply_tab_analysis(four_row);
    assert!(
        tp.own_row.is_none(),
        "stale own_row must be cleared when pending_rows transitions to 4-row fallback"
    );
    assert!(
        !tp.has_complete_own_perks(),
        "4-row fallback with a 3/4 row must not report complete own perks via stale own_row"
    );

    // 3. `apply_swf_perks` partial-subset merge must require MUTUAL uniqueness (must NOT greedily
    //    bind the first of two duplicate-portrait incoming rows onto a single compatible existing row!).
    let mut tp_swf = TeammatePerksState::new();
    let mut base = full.clone();
    // Make rows 0 and 1 share identical portraits AND share 3 perks (`tiles[0..3]`), differing only on `tiles[3]`!
    let shared_portrait = base.rows[0].portrait.clone();
    base.rows[1].portrait = shared_portrait.clone();
    base.rows[1].tiles[0] = base.rows[0].tiles[0].clone();
    base.rows[1].tiles[1] = base.rows[0].tiles[1].clone();
    base.rows[1].tiles[2] = base.rows[0].tiles[2].clone();
    // Local state only has 1 of those two rows so far, missing `tiles[3]` (so BOTH incoming rows match it!)
    let mut partial_existing = base.rows[0].clone();
    partial_existing.tiles[3] = None;
    partial_existing.bound_slot = Some(2);
    tp_swf.pending_rows = vec![partial_existing, base.rows[2].clone()];

    // Incoming SWF wire has BOTH duplicate-portrait rows (with different `tiles[3]`), where row 0 is NOT slot 2!
    let mut peer = TeammatePerksState::new();
    peer.pending_rows = vec![base.rows[1].clone(), base.rows[0].clone(), base.rows[2].clone()];
    peer.own_row = base.own_row.clone();
    let (_, wire) = peer.export_swf_perks().unwrap();
    let _ = tp_swf.apply_swf_perks(&wire, "Peer");
    assert!(
        tp_swf.pending_rows[0].bound_slot.is_none(),
        "ambiguous partial-subset merge must NOT greedily assign bound_slot=Some(2) to the first matching duplicate row!"
    );
}

#[test]
fn xl_2x2_cluster_on_16x10_vertical_stretch_stays_clear_of_portraits_and_aligned() {
    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let cfg = Config {
        tp_enabled: true,
        tp_size_mode: 2,
        tp_position_mode: 0,
        ..Config::default()
    };
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    for (label, phys_w, phys_h, log_w, log_h) in [
        ("16:10-vstretch-1920x1200", 1920, 1200, 1920, 1080),
        ("4:3-hsquish-1440x1080", 1440, 1080, 1920, 1080),
        ("720p-unstretched", 1280, 720, 1280, 720),
    ] {
        let vp = crate::capture::GameViewport {
            phys: crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: phys_w, height: phys_h },
            logical_w: log_w,
            logical_h: log_h,
        };
        for hud_scale in [65, 70, 85, 100, 115] {
            let layout = render::teammate_perks_layout_vp(&cfg, &tp, Some(vp), hud_scale, true, false)
                .expect("layout must exist");
            let sx = phys_w as f32 / log_w as f32;
            let sy = phys_h as f32 / log_h as f32;
            let res_k = crate::cv_util::ui_ref_scale(log_w as f32, log_h as f32);
            let hud_s = (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
            let kx = res_k * hud_s * sx;
            let k = res_k * hud_s * sy;
            let portrait_clear_right = ((HUD_PORTRAIT_X - 28.0) * kx).floor() as i32 - 2;
            let rel_x = layout.x - vx;
            let tp_right = rel_x + layout.width as i32;
            assert!(
                rel_x >= 0 && tp_right <= portrait_clear_right,
                "{label} @ {hud_scale}%: XL 2x2 [x={rel_x}..{tp_right}] overlaps portrait_clear_right={portrait_clear_right}"
            );
            assert!(
                (layout.pitch - 88.5 * k).abs() < 0.01,
                "{label} @ {hud_scale}%: pitch {} must stay aligned to HUD portrait pitch {}",
                layout.pitch,
                88.5 * k
            );
            assert!(2.0 * layout.step_y > layout.diamond, "{label} @ {hud_scale}%: top/bottom overlap");
            assert!(layout.pitch - 2.0 * layout.step_y > layout.diamond, "{label} @ {hud_scale}%: inter-row overlap");
            assert!(2.0 * layout.step_x > layout.diamond, "{label} @ {hud_scale}%: left/right overlap");
            assert!(layout.step_x + layout.step_y > layout.diamond, "{label} @ {hud_scale}%: diagonal overlap");
        }
    }
}

#[test]
fn per_slot_monotonic_preservation_and_own_row_upgrade_on_early_return() {
    let frame = sample("pair02");
    let full = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(full.rows.len(), 3);
    assert!(full.own_row.is_some());

    // 1. Per-slot merge when total perks stay equal (Slot 1: 4 -> 3, Slot 2: 3 -> 4)
    //    and `previous_tab_player` misses Slot 1's row (e.g. 3 -> 4 row switch with duplicate portrait).
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&frame, 100, [false; 4]);
    let mut initial = full.clone();
    // In pair02: rows[0] -> slot 2, rows[1] -> slot 3, rows[2] -> slot 1
    initial.rows[0].tiles[0] = None; // slot 2 starts with 3/4 perks
    initial.read_perks = 11;
    tp.apply_tab_analysis(initial);
    assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    assert_eq!(tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 3);
    assert_eq!(tp.slots[3].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    let slot1_perk0_id = tp.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().catalog_id;

    // Follow-up read drops perk 0 on Slot 1 (rows[2]) while upgrading perk 0 on Slot 2 (rows[0]).
    // Make `dup_own` share BOTH portrait AND the remaining 3 perks with `rows[2]` so
    // `previous_tab_player` genuinely returns None for `rows[2]` (two candidates match!).
    let mut followup = full.clone();
    followup.rows[2].tiles[0] = None; // Slot 1 drops 4 -> 3
    followup.rows[2].portrait_ambiguous = true;
    let mut dup_own = followup.own_row.take().unwrap();
    dup_own.portrait = followup.rows[2].portrait.clone();
    dup_own.tiles = followup.rows[2].tiles.clone();
    dup_own.portrait_ambiguous = true;
    dup_own.name_slot = Some(0);
    followup.rows[2].name_slot = Some(1); // still binds to Slot 1 during assign_pending_rows
    followup.rows.insert(0, dup_own);
    followup.read_perks = 14;
    tp.apply_tab_analysis(followup);
    assert_eq!(
        tp.slots[1].as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
        slot1_perk0_id,
        "compatible Slot 1 must NOT lose its confirmed 4th perk when total perks stayed equal"
    );
    assert_eq!(
        tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(),
        4,
        "Slot 2 must simultaneously keep its newly gained 4th perk"
    );
    assert_eq!(tp.hud_summary().0, 12, "per-slot monotonic merge must yield 12/12 perks");
    let bound_row1 = tp.pending_rows.iter().find(|r| r.bound_slot == Some(1)).unwrap();
    assert_eq!(
        bound_row1.tiles[0].as_ref().and_then(|t| t.catalog_id),
        slot1_perk0_id,
        "merged tile must also be preserved inside pending_rows"
    );

    // 2. Incompatible slot drop without `confirmed_remap` (Slot 1 drops 4 -> 3 with conflicting perk IDs
    //    while Slot 2 gains 3 -> 4 so total stays 11 == 11) must roll back instead of losing Slot 1's perk!
    let mut tp_incompat = TeammatePerksState::new();
    tp_incompat.update_hud_portraits(&frame, 100, [false; 4]);
    let mut init2 = full.clone();
    init2.rows[0].tiles[0] = None; // Slot 2 starts at 3/4
    init2.read_perks = 11;
    tp_incompat.apply_tab_analysis(init2);
    let orig_slot1_ids: Vec<_> = tp_incompat.slots[1].as_ref().unwrap().tiles.iter()
        .map(|t| t.as_ref().and_then(|x| x.catalog_id)).collect();
    let mut bad_followup = full.clone();
    // Corrupt Slot 1's row (rows[2]) with a conflicting perk ID at tiles[1] and drop tiles[0]
    bad_followup.rows[2].tiles[0] = None;
    bad_followup.rows[2].tiles[1] = bad_followup.rows[0].tiles[1].clone();
    bad_followup.rows[2].portrait = None;
    bad_followup.rows[2].name_slot = Some(1);
    bad_followup.read_perks = 11; // total stays 11 == 11!
    let bad_sum = tp_incompat.apply_tab_analysis(bad_followup);
    assert!(!bad_sum.changed, "incompatible per-slot perk drop without confirmed_remap must roll back");
    let after_slot1_ids: Vec<_> = tp_incompat.slots[1].as_ref().unwrap().tiles.iter()
        .map(|t| t.as_ref().and_then(|x| x.catalog_id)).collect();
    assert_eq!(after_slot1_ids, orig_slot1_ids, "Slot 1 must keep all 4 original perks on rollback");

    // 3. Early-return (`new_total_tiles < prev_assigned_perks`) must still merge `own_row` upgrades
    //    (e.g. 3/4 -> 4/4 for SWF sync) and bump `swf_revision()`, while rejecting wrong-portrait `own_row`!
    let mut tp_own = TeammatePerksState::new();
    tp_own.update_hud_portraits(&frame, 100, [false; 4]);
    let mut first_own = full.clone();
    first_own.own_row.as_mut().unwrap().tiles[0] = None; // own_row starts at 3/4
    tp_own.apply_tab_analysis(first_own);
    assert!(tp_own.has_all_twelve_perks());
    assert!(!tp_own.has_complete_own_perks());
    let rev_before = tp_own.swf_revision();

    // First send a weak follow-up whose `own_row` has a DIFFERENT survivor portrait -> must NOT corrupt own_row!
    let mut bogus_own = full.clone();
    for r in &mut bogus_own.rows {
        r.tiles[1..].fill(None);
        r.portrait = None;
    }
    bogus_own.read_perks = 3;
    bogus_own.own_row.as_mut().unwrap().portrait = full.rows[0].portrait.clone();
    tp_own.apply_tab_analysis(bogus_own);
    assert!(!tp_own.has_complete_own_perks(), "mismatched-portrait own_row on early return must be ignored");
    assert_eq!(tp_own.swf_revision(), rev_before);

    // Now send a weak follow-up (`new_total_tiles = 3 < 12`) whose `own_row` IS the true local player with 4/4!
    let mut weak_with_good_own = full.clone();
    for r in &mut weak_with_good_own.rows {
        r.tiles[1..].fill(None);
        r.portrait = None;
    }
    weak_with_good_own.read_perks = 3;
    let sum_early = tp_own.apply_tab_analysis(weak_with_good_own);
    assert!(!sum_early.changed, "teammate overlay slots did not change");
    assert!(
        tp_own.has_complete_own_perks(),
        "own_row must upgrade from 3/4 -> 4/4 even when teammate rows take the early return"
    );
    assert_ne!(
        tp_own.swf_revision(),
        rev_before,
        "upgrading own_row on early return must bump swf_revision for SWF re-export"
    );
    assert_eq!(tp_own.hud_summary().0, 12, "all 12 teammate perks must stay intact");
}

#[test]
fn perk_diamond_score_excludes_top_left_white_silhouette_without_false_positives() {
    // Build a synthetic perk at both 1080p (half=26) and tiny 70%@720p (half=12, min_step=2)
    // with bright white survivor silhouette over top-left AND white snow over both upper corners!
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png"))
        .unwrap()
        .into_rgba8();
    let art = image::imageops::crop_imm(&atlas, 0, 0, 96, 96).to_image();
    let make_perk = |half: i32, white_top_left_border: bool, snow_upper_corners: bool| -> Frame {
        let side = (half * 4).max(64) as u32;
        let cx = side as i32 / 2;
        let cy = side as i32 / 2;
        let mut canvas = vec![0u8; (side * side * 4) as usize];
        for px in canvas.chunks_exact_mut(4) {
            px.copy_from_slice(&[54, 52, 46, 255]);
        }
        let art_sz = ((half as f32 * 1.65).round() as u32).max(16);
        let art_r = image::imageops::resize(&art, art_sz, art_sz, image::imageops::FilterType::Lanczos3);
        let art_off = cx - (art_sz as i32 / 2);
        let rad = half as f32 * 0.92;
        let inner_rad = half as f32 * 0.78;
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let nd = (dx.abs() + dy.abs()) / half as f32;
                let off = ((y as u32 * side + x as u32) * 4) as usize;
                if dx.abs() + dy.abs() <= rad {
                    let mut rgb = if dx.abs() + dy.abs() >= inner_rad { [24u8, 22, 24] } else { [88u8, 48, 118] };
                    let (lx, ly) = (x - art_off, y - art_off);
                    if lx >= 0 && ly >= 0 && lx < art_sz as i32 && ly < art_sz as i32 {
                        let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                        if aa > 0 {
                            for c in 0..3 {
                                let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                            }
                        }
                    }
                    canvas[off] = rgb[2];
                    canvas[off + 1] = rgb[1];
                    canvas[off + 2] = rgb[0];
                    canvas[off + 3] = 255;
                }
                // Paint bright white survivor silhouette on top-left corner + grazing top-left border
                if white_top_left_border && dx < 0.0 && dy < 0.0 && nd >= 0.80 {
                    canvas[off..off + 4].copy_from_slice(&[230, 230, 230, 255]);
                }
                // Paint bright white snow across BOTH upper corner quadrants
                if snow_upper_corners && dy < 0.0 && nd >= 1.02 {
                    canvas[off..off + 4].copy_from_slice(&[225, 225, 225, 255]);
                }
            }
        }
        Frame::from_bgra(side, side, canvas)
    };

    // 1. Slot 0 with realistic translucent bright snow/gold backdrop (border V=92, bottom corners V=150)
    //    plus white survivor silhouette over top-left (`dx < 0 && dy < 0 && nd >= 0.80`):
    //    without top-left white exclusion, border_mean_v=(230+92+92+92)/4=126.5 > 118 breaks
    //    `has_dark_frame` and corner_mean_v=(230+150+150)/3=176.7 > 148 falsely rejects slot 0!
    let mut f_1080 = make_perk(26, true, true);
    for y in 0..f_1080.height as i32 {
        for x in 0..f_1080.width as i32 {
            let dx = (x - 52) as f32;
            let dy = (y - 52) as f32;
            let nd = (dx.abs() + dy.abs()) / 26.0;
            let off = ((y as u32 * f_1080.width + x as u32) * 4) as usize;
            if (0.80..=0.91).contains(&nd) && !(dx < 0.0 && dy < 0.0) {
                f_1080.bgra_mut()[off..off + 4].copy_from_slice(&[92, 92, 92, 255]);
            } else if dy >= 0.0 && nd >= 1.02 {
                f_1080.bgra_mut()[off..off + 4].copy_from_slice(&[150, 150, 150, 255]);
            }
        }
    }
    assert!(
        perk_diamond_score_aniso(&f_1080, 52, 52, 26, 26, 1) > 0.0,
        "perk with top-left white silhouette + translucent snow backdrop must pass perk_diamond_score_aniso"
    );

    // 2. Tiny UI scale (70% @ 720p, half=10..12, min_step=2) with snow covering BOTH upper corners:
    //    must NOT drop corner_cnt < 10 and reject a valid perk!
    let f_tiny = make_perk(10, false, true);
    assert!(
        perk_diamond_score_aniso(&f_tiny, 32, 32, 10, 10, 2) > 0.0,
        "tiny 70%@720p perk with bright snow on both upper quadrants must not fail corner_cnt < 10"
    );

    // 3. False-positive guards: bright/white non-perk regions must NEVER pass!
    let make_split = |top_bgra: [u8; 4], bot_bgra: [u8; 4]| -> Frame {
        let mut raw = vec![0u8; 104 * 104 * 4];
        for y in 0..104usize {
            let px = if y < 52 { top_bgra } else { bot_bgra };
            for x in 0..104usize {
                let off = (y * 104 + x) * 4;
                raw[off..off + 4].copy_from_slice(&px);
            }
        }
        Frame::from_bgra(104, 104, raw)
    };
    let solid_white = make_split([235, 235, 235, 255], [235, 235, 235, 255]);
    let white_over_dark = make_split([230, 230, 230, 255], [40, 40, 40, 255]);
    let white_over_purple = make_split([230, 230, 230, 255], [130, 48, 110, 255]);
    assert_eq!(perk_diamond_score(&solid_white, 52, 52, 26), 0.0, "solid white must be rejected");
    assert_eq!(perk_diamond_score(&white_over_dark, 52, 52, 26), 0.0, "white-over-dark edge must be rejected");
    assert_eq!(perk_diamond_score(&white_over_purple, 52, 52, 26), 0.0, "white-over-purple edge must be rejected");
}

#[test]
fn resolve_strict_recovers_decisive_bypassed_and_diagonal_shifted_perks_with_zero_fp() {
    // 1. Construct a real degraded perk tile whose match scores in 0.73..0.779 with
    //    `margin >= 0.14 && agreeing_scales >= 2 && accepted()`: `resolve_strict` must accept it!
    let pair = sample("pair02");
    let base_tile = capture_diamond_tile(&pair, 744, 368, 26).unwrap();
    let expected_id = crate::perk_artwork::resolve(&base_tile).unwrap().catalog_id.unwrap();
    let mut mid_band_tile: Option<CapturedTile> = None;
    for alpha in (15..=90).step_by(3) {
        let mut noisy = base_tile.clone();
        for (i, px) in noisy.rgba.chunks_exact_mut(4).enumerate() {
            let x = (i as u32) % noisy.width;
            let y = (i as u32) / noisy.width;
            let noise = if ((x * 7 + y * 13) % 5) == 0 { 195u32 } else { 55u32 };
            for c in 0..3 {
                px[c] = ((u32::from(px[c]) * alpha + noise * (100 - alpha)) / 100) as u8;
            }
        }
        if let Some((id, score, margin, agreeing, accepted)) = crate::perk_artwork::match_full_details(&noisy) {
            if id == expected_id && accepted && (0.73..0.779).contains(&score) && margin >= 0.14 && agreeing >= 2 {
                mid_band_tile = Some(noisy);
                break;
            }
        }
    }
    let mid_tile = mid_band_tile.expect("expected to construct a degraded real perk tile in 0.73..0.779 with margin >= 0.14 & agreeing >= 2");
    let strict_hit = crate::perk_artwork::resolve_strict(&mid_tile);
    assert_eq!(
        strict_hit.as_ref().and_then(|t| t.catalog_id),
        Some(expected_id),
        "resolve_strict must recover decisive perk scoring 0.73..0.779 ({:?})",
        crate::perk_artwork::match_full_details(&mid_tile)
    );

    // 2. Diagonal-shifted locked-grid fallback: on a 1920x1080 scoreboard, bypass `perk_diamond_score`
    //    on one slot (row 1, slot 0 = bottom perk at (744, 368)) by washing its outer border/corners,
    //    and shift its inner diamond diagonally by (+1, +1) with mild contrast noise so center +
    //    cardinal ±1px miss `resolve_strict` while diagonal (+1, +1) resolves cleanly inside
    //    `analyze_tab_for_overlay`!
    let mut orig_patch = vec![[0u8; 4]; 53 * 53];
    for dy in -26i32..=26 {
        for dx in -26i32..=26 {
            let (b, g, r) = pair.pixel_bgr((744 + dx) as u32, (368 + dy) as u32);
            orig_patch[((dy + 26) * 53 + (dx + 26)) as usize] = [b, g, r, 255];
        }
    }
    let mut diag_only_frame: Option<Frame> = None;
    'search_diag: for shift in [1i32, 2] {
        for alpha in (28u32..=100).step_by(3) {
            let mut cand_frame = pair.clone();
            for dy in -26i32..=26 {
                for dx in -26i32..=26 {
                    let sdx = dx - shift;
                    let sdy = dy - shift;
                    let nd_shifted = (sdx.abs() + sdy.abs()) as f32 / 26.0;
                    let off = (((368 + dy) as usize) * 1920 + (744 + dx) as usize) * 4;
                    if nd_shifted <= 0.78 && (-26..=26).contains(&sdx) && (-26..=26).contains(&sdy) {
                        let src = orig_patch[((sdy + 26) * 53 + (sdx + 26)) as usize];
                        let noise = if (((dx + 26) * 7 + (dy + 26) * 13) % 5) == 0 { 195u32 } else { 55u32 };
                        cand_frame.bgra_mut()[off] = ((u32::from(src[0]) * alpha + noise * (100 - alpha)) / 100) as u8;
                        cand_frame.bgra_mut()[off + 1] = ((u32::from(src[1]) * alpha + noise * (100 - alpha)) / 100) as u8;
                        cand_frame.bgra_mut()[off + 2] = ((u32::from(src[2]) * alpha + noise * (100 - alpha)) / 100) as u8;
                        cand_frame.bgra_mut()[off + 3] = 255;
                    } else {
                        cand_frame.bgra_mut()[off..off + 4].copy_from_slice(&[195, 195, 195, 255]);
                    }
                }
            }
            if perk_diamond_score(&cand_frame, 744, 368, 26) > 0.0
                || slot_is_empty_or_red_notification(&cand_frame, 744, 368, 26, 26)
            {
                continue;
            }
            let center_miss = capture_diamond_tile(&cand_frame, 744, 368, 26)
                .and_then(|t| crate::perk_artwork::resolve_strict(&t))
                .is_none();
            let card_miss = [(0, -1), (0, 1), (-1, 0), (1, 0)].into_iter().all(|(dx, dy)| {
                capture_diamond_tile(&cand_frame, 744 + dx, 368 + dy, 26)
                    .and_then(|t| crate::perk_artwork::resolve_strict(&t))
                    .is_none()
            });
            let diag_hit = capture_diamond_tile(&cand_frame, 745, 369, 26)
                .and_then(|t| crate::perk_artwork::resolve_strict(&t))
                .is_some_and(|t| t.catalog_id == Some(expected_id));
            if center_miss && card_miss && diag_hit {
                diag_only_frame = Some(cand_frame);
                break 'search_diag;
            }
        }
    }
    let shifted_frame = diag_only_frame.expect("expected a diagonal-only shifted bypassed perk frame");
    let diag_res = analyze_tab_for_overlay(&shifted_frame, 100);
    assert_eq!(
        diag_res.read_perks, 12,
        "locked-grid diagonal fallback must recover diagonally shifted bypassed perk"
    );
    assert_eq!(
        diag_res.rows[0].tiles[0].as_ref().and_then(|t| t.catalog_id),
        Some(expected_id),
        "recovered diagonally shifted perk must match exact catalog_id"
    );

    // 3. Zero false positives on `wreckers-text.png` and `terrifier-invalid-perk.png` directly through `resolve_strict`!
    let text_img = image::load_from_memory(include_bytes!("../../tests/fixtures/teammate-perks/wreckers-text.png"))
        .unwrap()
        .into_rgba8();
    let (tw, th) = text_img.dimensions();
    let mut tbgra = text_img.into_raw();
    for p in tbgra.chunks_exact_mut(4) { p.swap(0, 2); }
    let tframe = Frame::from_bgra(tw, th, tbgra);
    for (x, y) in [(39, 20), (17, 42)] {
        let tile = capture_diamond_tile(&tframe, x, y, 17).unwrap();
        assert!(
            crate::perk_artwork::resolve_strict(&tile).is_none(),
            "resolve_strict must reject wreckers-text fragment at ({x},{y}): {:?}",
            crate::perk_artwork::match_full_details(&tile)
        );
    }
    let notif_img = image::load_from_memory(include_bytes!("../../tests/fixtures/teammate-perks/terrifier-invalid-perk.png"))
        .unwrap()
        .into_rgba8();
    let (nw, nh) = notif_img.dimensions();
    let mut nbgra = notif_img.into_raw();
    for p in nbgra.chunks_exact_mut(4) { p.swap(0, 2); }
    let nframe = Frame::from_bgra(nw, nh, nbgra);
    let ntile = capture_diamond_tile(&nframe, (nw / 2) as i32, (nh / 2) as i32, 18).unwrap();
    assert!(
        crate::perk_artwork::resolve_strict(&ntile).is_none(),
        "resolve_strict must reject terrifier-invalid-perk notification: {:?}",
        crate::perk_artwork::match_full_details(&ntile)
    );
}

#[test]
fn recenter_includes_grid_center_on_odd_search_r_and_scales_on_4k() {
    // 1. Odd search_r == 3 (1080p @ 100% UI): true diamond at (0, 0) with a decoy diamond
    //    at (-3, -3) that beats (±1, ±1) in coarse search, while (0, 0) decisively beats (-3, -3).
    let side = 120u32;
    let cx = 60i32;
    let cy = 60i32;
    let half = 26i32;
    let mut bgra = vec![0u8; (side * side * 4) as usize];
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            // Match exact pixel-center convention `(x + 0.5 - cx)` used by `perk_center_symmetry_score_aniso`.
            // Use saturated purple background (`S > 52`) so the white-tick filter never biases `q == 1`.
            let dc = ((x as f32 + 0.5 - cx as f32).abs() + (y as f32 + 0.5 - cy as f32).abs()).round() as i32;
            let dd = ((x as f32 + 0.5 - (cx - 3) as f32).abs() + (y as f32 + 0.5 - (cy - 3) as f32).abs()).round() as i32;
            let px: [u8; 4] = if (21..=23).contains(&dc) {
                [0, 0, 0, 255] // crisp 3px true border centered at (0, 0)
            } else if (21..=23).contains(&dd) {
                [18, 18, 18, 255] // slightly softer decoy border centered at (-3, -3)
            } else {
                [140, 80, 160, 255] // saturated purple interior/exterior (BGR)
            };
            let off = ((y as u32 * side + x as u32) * 4) as usize;
            bgra[off..off + 4].copy_from_slice(&px);
        }
    }
    let frame = Frame::from_bgra(side, side, bgra);
    let score_at = |dx: i32, dy: i32| {
        perk_center_symmetry_score_aniso(&frame, cx + dx, cy + dy, half, half)
            - 2.5 * (dx.abs() + dy.abs()) as f32
    };
    let s0 = score_at(0, 0);
    let sd = score_at(-3, -3);
    let max_pm1 = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
        .into_iter()
        .map(|(dx, dy)| score_at(dx, dy))
        .fold(f32::NEG_INFINITY, f32::max);
    let best_other = (-3i32..=3)
        .flat_map(|dy| (-3i32..=3).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| dx != 0 || dy != 0)
        .map(|(dx, dy)| score_at(dx, dy))
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        s0 > best_other && sd > max_pm1,
        "test setup invariant failed: s(0,0)={s0:.1}, best_other={best_other:.1}, s(-3,-3)={sd:.1}, max(±1,±1)={max_pm1:.1}"
    );
    let peak = scoreboard::recenter_perk_slot(&frame, cx, cy, half, half, 3, 1.0);
    assert_eq!(
        peak,
        (0, 0),
        "coarse-to-fine recentering on odd search_r=3 must evaluate (0, 0) instead of drifting to {peak:?}"
    );

    // 2. search_r stays tight at 1080p and scales proportionally at 1440p / 4K (not hard-clamped at 4).
    assert_eq!(scoreboard::recenter_search_radius(26, 26, 1.0), 3);
    assert_eq!(scoreboard::recenter_search_radius(35, 35, 1440.0 / 1080.0), 4);
    let r_4k = scoreboard::recenter_search_radius(52, 52, 2.0);
    assert!(r_4k >= 5, "4K search_r must scale beyond 4px (got {r_4k})");

    // 3. Verify a 4K diamond offset by (+5, 0) recenters accurately to (+5, 0).
    let side4 = 220u32;
    let c4 = 110i32;
    let half4 = 52i32;
    let mut bgra4 = vec![0u8; (side4 * side4 * 4) as usize];
    for y in 0..side4 as i32 {
        for x in 0..side4 as i32 {
            let d = ((x as f32 + 0.5 - (c4 + 5) as f32).abs() + (y as f32 + 0.5 - c4 as f32).abs()) / half4 as f32;
            let v: u8 = if (0.80..=0.91).contains(&d) {
                10
            } else if d <= 0.78 {
                195
            } else {
                135
            };
            let off = ((y as u32 * side4 + x as u32) * 4) as usize;
            bgra4[off..off + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    let f4k = Frame::from_bgra(side4, side4, bgra4);
    let peak4 = scoreboard::recenter_perk_slot(&f4k, c4, c4, half4, half4, r_4k, 2.0);
    assert_eq!(peak4, (5, 0), "4K recentering must reach +5px offset (got {peak4:?})");
}

#[test]
fn flat_white_over_purple_offset_split_never_false_positives_in_perk_diamond_score() {
    // Regression: a flat horizontal white-over-purple or white-over-dark boundary (NO dark diamond
    // border groove!) shifted slightly above center leaves >= 25% of upper border pixels non-white,
    // so trusting upper white exclusion without verifying a dark diamond border groove caused a
    // false positive!
    for split_dy in [-16i32, -12, -8, -4, 0, 4] {
        for bottom_bgra in [
            [115u8, 42, 96, 255],
            [130, 48, 110, 255],
            [90, 30, 75, 255],
            [40, 40, 40, 255],
        ] {
            let mut raw = vec![0u8; 104 * 104 * 4];
            let split_y = 52 + split_dy;
            for y in 0..104i32 {
                let px = if y < split_y { [230, 230, 230, 255] } else { bottom_bgra };
                for x in 0..104i32 {
                    let off = ((y * 104 + x) * 4) as usize;
                    raw[off..off + 4].copy_from_slice(&px);
                }
            }
            let frame = Frame::from_bgra(104, 104, raw);
            let sc = perk_diamond_score(&frame, 52, 52, 26);
            assert_eq!(
                sc, 0.0,
                "flat white-over-color split at dy={split_dy} ({bottom_bgra:?}) must NOT false-positive (got {sc})"
            );
        }
    }
}

#[test]
fn bypassed_4k_perk_shifted_past_step_recovers_via_recentered_peak_in_resolve_strict() {
    // 1. Direct locked-grid `resolve_row_tiles_in_frame` contract: when `perk_diamond_score_aniso`
    //    bypassed a slot (`tiles[0] == None`) and the nominal grid center + ±step cardinal/diagonal
    //    probes are too far off to resolve (or hit empty slate), probing the preserved recentered
    //    peak `(slot.best_x, slot.best_y)` with `resolve_strict` must recover the perk without
    //    false-positiving on empty slots.
    let pair = sample("pair02");
    let base_tile = capture_diamond_tile(&pair, 744, 368, 26).unwrap();
    let expected_id = crate::perk_artwork::resolve(&base_tile).unwrap().catalog_id.unwrap();
    let mut tiles: [Option<CapturedTile>; 4] = [None, None, None, None];
    let slots = [
        scoreboard::SlotCenter {
            grid_x: 744 - 12, // off-center enough that grid + ±1px shifts miss resolve_strict
            grid_y: 368,
            best_x: 744,      // preserved recentered peak
            best_y: 368,
        },
        // Empty dark canvas slot: must remain None even with best != grid!
        scoreboard::SlotCenter {
            grid_x: 100,
            grid_y: 100,
            best_x: 103,
            best_y: 103,
        },
        scoreboard::SlotCenter { grid_x: 100, grid_y: 200, best_x: 100, best_y: 200 },
        scoreboard::SlotCenter { grid_x: 100, grid_y: 300, best_x: 100, best_y: 300 },
    ];
    for (dx, dy) in [(0, 0), (0, -1), (0, 1), (-1, 0), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
        assert!(
            capture_diamond_tile(&pair, slots[0].grid_x + dx, slots[0].grid_y + dy, 26)
                .and_then(|t| crate::perk_artwork::resolve_strict(&t))
                .is_none(),
            "setup invariant: grid + ±1px must not resolve on its own"
        );
    }
    scoreboard::resolve_row_tiles_in_frame(&pair, &mut tiles, &slots, 26, 26);
    assert_eq!(
        tiles[0].as_ref().and_then(|t| t.catalog_id),
        Some(expected_id),
        "locked-grid resolve_strict fallback must recover bypassed perk at recentered peak"
    );
    assert!(tiles[1].is_none() && tiles[2].is_none() && tiles[3].is_none(), "empty slots must stay None");

    // 2. End-to-end 4K (3840x2160, half=52, search_r=6): shift Row 1 Slot 0 by (-6, +6) over a
    //    bright warm backdrop (`V = 225 > max_corner_v = 196, S = 73 > 52`) so `perk_diamond_score`
    //    returns 0.0 at BOTH grid and peak while `recenter_perk_slot` locks onto (-6, +6) and
    //    `analyze_tab_for_overlay` recovers all 12 teammate perks cleanly!
    let mut rgba_1080 = pair.contiguous_bgra().into_owned();
    for px in rgba_1080.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let img_1080 = image::RgbaImage::from_raw(1920, 1080, rgba_1080).unwrap();
    let img_4k = image::imageops::resize(&img_1080, 3840, 2160, image::imageops::FilterType::Triangle);
    let mut raw_4k = img_4k.into_raw();
    for px in raw_4k.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let mut pair_4k = Frame::from_bgra(3840, 2160, raw_4k);
    let (gx, gy, half) = (1488i32, 736i32, 52i32);
    let mut orig_patch = vec![[0u8; 4]; 111 * 111];
    for dy in -55i32..=55 {
        for dx in -55i32..=55 {
            let (b, g, r) = pair_4k.pixel_bgr((gx + dx) as u32, (gy + dy) as u32);
            orig_patch[((dy + 55) * 111 + (dx + 55)) as usize] = [b, g, r, 255];
        }
    }
    let shift = (-6i32, 6i32);
    for dy in -62i32..=68 {
        for dx in -68i32..=53 {
            let sdx = dx - shift.0;
            let sdy = dy - shift.1;
            let nd_s = ((sdx as f32 + 0.5).abs() + (sdy as f32 + 0.5).abs()) / half as f32;
            let off = (((gy + dy) as usize) * 3840 + (gx + dx) as usize) * 4;
            if nd_s < 0.80 && (-55..=55).contains(&sdx) && (-55..=55).contains(&sdy) {
                let src = orig_patch[((sdy + 55) * 111 + (sdx + 55)) as usize];
                pair_4k.bgra_mut()[off..off + 4].copy_from_slice(&src);
            } else if (0.80..=0.91).contains(&nd_s) {
                pair_4k.bgra_mut()[off..off + 4].copy_from_slice(&[15, 15, 15, 255]);
            } else {
                pair_4k.bgra_mut()[off..off + 4].copy_from_slice(&[160, 200, 225, 255]);
            }
        }
    }
    let peak = scoreboard::recenter_perk_slot(&pair_4k, gx, gy, half, half, 6, 2.0);
    assert_eq!(peak, shift, "4K recentering must lock onto (-6, +6)");
    assert_eq!(perk_diamond_score(&pair_4k, gx, gy, half), 0.0);
    assert_eq!(perk_diamond_score(&pair_4k, gx + peak.0, gy + peak.1, half), 0.0);
    let res = analyze_tab_for_overlay(&pair_4k, 100);
    assert_eq!(res.read_perks, 12, "4K bypassed shifted perk must resolve end-to-end");
    assert_eq!(
        res.rows[0].tiles[0].as_ref().and_then(|t| t.catalog_id),
        Some(expected_id)
    );
}

#[test]
fn state_machine_guards_own_row_metadata_partial_slot_upgrades_and_swf_per_slot_monotonicity() {
    let frame = sample("pair02");
    let full = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(full.rows.len(), 3);
    assert!(full.own_row.is_some());

    // 1. No-op fading `own_row` (0 incoming tiles, `is_obsession = false`) on early return MUST NOT
    //    wipe `prev_own.is_obsession = true`!
    let mut tp_obs = TeammatePerksState::new();
    tp_obs.update_hud_portraits(&frame, 100, [false; 4]);
    let mut init_obs = full.clone();
    init_obs.own_row.as_mut().unwrap().is_obsession = true;
    tp_obs.apply_tab_analysis(init_obs);
    assert!(tp_obs.own_row.as_ref().unwrap().is_obsession);

    let mut fading_noop = full.clone();
    for r in &mut fading_noop.rows {
        r.tiles[1..].fill(None);
        r.portrait = None;
    }
    fading_noop.read_perks = 3;
    fading_noop.own_row.as_mut().unwrap().tiles = [None, None, None, None];
    fading_noop.own_row.as_mut().unwrap().portrait = None;
    fading_noop.own_row.as_mut().unwrap().is_obsession = false;
    tp_obs.apply_tab_analysis(fading_noop);
    assert!(
        tp_obs.own_row.as_ref().unwrap().is_obsession,
        "no-op fading own_row on rejected frame must NOT wipe existing own_row.is_obsession"
    );

    // 2. Mid-match Obsession swap must clear stale `is_obsession` on `own_row` too!
    tp_obs.hud_obsession = Some(0);
    let _ = tp_obs.update_hud_obsession(Some(2));
    assert!(
        !tp_obs.own_row.as_ref().unwrap().is_obsession,
        "mid-match Obsession swap must clear stale is_obsession on own_row"
    );

    // 3. When `self.own_row` is `None`, a rejected fading frame whose `own_row` is a misclassified
    //    teammate row MUST NOT install that teammate into `self.own_row`!
    let mut tp_none_own = TeammatePerksState::new();
    tp_none_own.update_hud_portraits(&frame, 100, [false; 4]);
    let mut no_own_init = full.clone();
    no_own_init.own_row = None;
    tp_none_own.apply_tab_analysis(no_own_init);
    assert!(tp_none_own.own_row.is_none());

    let mut bogus_fading = full.clone();
    for r in &mut bogus_fading.rows {
        r.tiles[1..].fill(None);
        r.portrait = None;
    }
    bogus_fading.read_perks = 3;
    // Misclassify teammate row 0 as `own_row` on a rejected fading frame!
    bogus_fading.own_row = Some(full.rows[0].clone());
    let rev_before = tp_none_own.swf_revision();
    tp_none_own.apply_tab_analysis(bogus_fading);
    assert!(
        tp_none_own.own_row.is_none(),
        "rejected fading frame must NOT install a misclassified teammate row into empty self.own_row"
    );
    assert_eq!(tp_none_own.swf_revision(), rev_before);

    // 4. Premature early-return & metadata preservation:
    //    Slot 1 starts at 4/4 (with portrait + tab_names), Slot 2 starts at 3/4 (missing tiles[0]),
    //    Slot 3 starts at 4/4 (`prev_assigned_perks = 11`).
    //    Follow-up read recovers Slot 2's bottom perk (4/4), while Slot 1 temporarily drops to 2/4
    //    with `portrait = None` and empty `tab_names` (so `previous_tab_player` misses Slot 1 and
    //    `new_total_tiles = 2 + 4 + 4 = 10 < 11`!).
    //    Must STILL upgrade Slot 2 to 4/4, keep Slot 1 at 4/4 (12/12 total), AND preserve Slot 1's
    //    portrait and tab_names in `pending_rows`!
    let mut tp_upgrade = TeammatePerksState::new();
    tp_upgrade.update_hud_portraits(&frame, 100, [false; 4]);
    let mut init_11 = full.clone();
    init_11.rows[0].tiles[0] = None; // Slot 2 starts at 3/4
    init_11.rows[2].tab_names = vec!["slotonealice".into()]; // Slot 1 cached nickname
    init_11.read_perks = 11;
    tp_upgrade.apply_tab_analysis(init_11);
    assert_eq!(tp_upgrade.hud_summary().0, 11);

    let mut mixed_10 = full.clone();
    // Slot 2 (rows[0]) now has all 4/4 perks!
    // Slot 1 (rows[2]) temporarily missed 2 perks + portrait + tab_names, bound via name_slot = Some(1)
    mixed_10.rows[2].tiles[0] = None;
    mixed_10.rows[2].tiles[1] = None;
    mixed_10.rows[2].portrait = None;
    mixed_10.rows[2].tab_names.clear();
    mixed_10.rows[2].name_slot = Some(1);
    mixed_10.read_perks = 10;
    let mixed_sum = tp_upgrade.apply_tab_analysis(mixed_10);
    assert!(mixed_sum.changed, "recovering Slot 2's bottom perk must succeed even when Slot 1 temporarily dropped 4->2");
    assert_eq!(tp_upgrade.hud_summary().0, 12, "per-slot merge must produce 12/12 perks");
    let row_slot1 = tp_upgrade.pending_rows.iter().find(|r| r.bound_slot == Some(1)).unwrap();
    assert!(row_slot1.portrait.is_some(), "per-slot merge must preserve Slot 1's portrait in pending_rows");
    assert!(
        row_slot1.tab_names.iter().any(|n| n == "slotonealice"),
        "per-slot merge must preserve Slot 1's tab_names in pending_rows"
    );

    // 5. `apply_swf_perks` per-slot monotonic merge:
    //    Local has Slot 1 = 4/4, Slot 2 = 3/4, Slot 3 = 4/4 (11 perks), and Slot 1 shares portrait
    //    with Own (blocking pre-assignment unique portrait merge).
    //    Peer sends 4-row SWF payload (15 tiles) where Slot 1 = 3/4 (missing tiles[0]) and Slot 2 = 4/4.
    //    `apply_swf_perks` MUST preserve Slot 1's 4th perk and adopt Slot 2's 4th perk -> 12/12!
    let mut tp_swf = TeammatePerksState::new();
    tp_swf.update_hud_portraits(&frame, 100, [false; 4]);
    tp_swf.hud_obsession = Some(1);
    let mut local_swf = full.clone();
    local_swf.rows[0].tiles[0] = None; // Slot 2 starts at 3/4
    local_swf.rows[2].portrait = local_swf.own_row.as_ref().unwrap().portrait.clone(); // Slot 1 duplicates Own
    tp_swf.hud_portraits[0] = tp_swf.hud_portraits[1].clone(); // local HUD slot 0 & slot 1 same character
    local_swf.rows[2].name_slot = Some(1);
    local_swf.rows[2].is_obsession = true;
    local_swf.read_perks = 11;
    tp_swf.apply_tab_analysis(local_swf);
    assert_eq!(tp_swf.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
    assert_eq!(tp_swf.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 3);
    let slot1_p0 = tp_swf.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().catalog_id;

    let mut peer = TeammatePerksState::new();
    let mut peer_ana = full.clone();
    peer_ana.rows[2].portrait = peer_ana.own_row.as_ref().unwrap().portrait.clone();
    peer_ana.rows[2].tiles[0] = None; // Peer missed Slot 1's bottom perk!
    peer_ana.rows[2].is_obsession = true;
    // Peer HAS Slot 2's bottom perk (rows[0] is 4/4)!
    // Give Own and Slot 1 the same 3 remaining perks so pre-assignment partial-subset merge cannot
    // match Slot 1 uniquely!
    peer_ana.own_row.as_mut().unwrap().tiles[1] = peer_ana.rows[2].tiles[1].clone();
    peer_ana.own_row.as_mut().unwrap().tiles[2] = peer_ana.rows[2].tiles[2].clone();
    peer_ana.own_row.as_mut().unwrap().tiles[3] = peer_ana.rows[2].tiles[3].clone();
    peer.pending_rows = peer_ana.rows;
    peer.own_row = peer_ana.own_row;
    let (_, wire) = peer.export_swf_perks().unwrap();
    let _ = tp_swf.apply_swf_perks(&wire, "Peer");
    assert_eq!(
        tp_swf.slots[1].as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
        slot1_p0,
        "apply_swf_perks must NEVER erase Slot 1's confirmed 4th perk when peer missed it"
    );
    assert_eq!(
        tp_swf.slots[2].as_ref().unwrap().tiles.iter().flatten().count(),
        4,
        "apply_swf_perks must simultaneously accept Slot 2's newly gained 4th perk"
    );
    assert_eq!(tp_swf.hud_summary().0, 12);

    // 6. Rendered Liquid Glass overlay at 1920x1080->1920x1200 and 1280x720@65% must produce valid
    //    pixmaps with non-overlapping per-slot glass plates and clear right boundary!
    let mut glass_cfg = Config {
        tp_enabled: true,
        tp_size_mode: 2,
        tp_position_mode: 0,
        ui_theme: crate::config::UiTheme::LiquidGlass,
        ..Config::default()
    };
    let mut demo = TeammatePerksState::new();
    demo.toggle_demo();
    let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
    for (pw, ph, lw, lh, hscale) in [(1920, 1200, 1920, 1080, 100), (1280, 720, 1280, 720, 65)] {
        glass_cfg.hud_scale_pct = hscale;
        let vp = crate::capture::GameViewport {
            phys: crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: pw, height: ph },
            logical_w: lw,
            logical_h: lh,
        };
        let (pm, ox, _oy) = render_teammate_perks_overlay_vp(&glass_cfg, &demo, Some(vp), hscale, true, false)
            .expect("Liquid Glass XL 2x2 overlay must render");
        let layout = render::teammate_perks_layout_vp(&glass_cfg, &demo, Some(vp), hscale, true, false).unwrap();
        assert_eq!((pm.width(), pm.height()), (layout.width, layout.height));
        let plate_half = layout.diamond * 0.5 + (2.0 * layout.scale).clamp(0.8, 2.0);
        assert!(
            layout.pitch - 2.0 * layout.step_y - 2.0 * plate_half > 0.0,
            "{pw}x{ph}@{hscale}%: adjacent Liquid Glass plates must not overlap"
        );
        let kx = crate::cv_util::ui_ref_scale(lw as f32, lh as f32)
            * (hscale as f32 / 100.0).clamp(0.65, 1.15)
            * (pw as f32 / lw as f32);
        let clear_right = ((HUD_PORTRAIT_X - 28.0) * kx).floor() as i32 - 2;
        assert!((ox - vx) + pm.width() as i32 <= clear_right);
    }
}

#[test]
fn swf_partial_three_row_payload_excludes_own_slot0_and_never_misbinds_pigeonhole() {
    // Player A reads a real 4-survivor DBD Tab scoreboard (`pair02`).
    let frame = sample("pair02");
    let analysis = analyze_tab_for_overlay(&frame, 100);
    assert_eq!(analysis.rows.len(), 3);
    assert!(analysis.own_row.is_some());

    let mut tp_a = TeammatePerksState::new();
    tp_a.update_hud_portraits(&frame, 100, [false; 4]);
    let _ = tp_a.apply_tab_analysis(analysis);
    let (_sig, full_wire) = tp_a.export_swf_perks().expect("export 4-row SWF perks");
    assert_eq!(full_wire.rows.len(), 4);

    // Simulate Player A failing to extract `own_row` (gold band occluded/dimmed), so SWF wire only
    // contains the 3 teammate rows: [A.slot1 (=B), A.slot2 (=C), A.slot3 (=D)] — MISSING A itself!
    let partial_3_wire = crate::swf::SwfPerksWire {
        rows: full_wire.rows[..3].to_vec(),
        sent_ms: full_wire.sent_ms,
    };
    assert_eq!(partial_3_wire.rows.len(), 3);

    // Player B's HUD has:
    //   slot 0 = Player B (self — MUST match row 0 and be excluded, NEVER pigeonholed onto slot 1!)
    //   slot 1 = Player A (missing from 3-row payload — MUST remain empty!)
    //   slot 2 = Teammate C
    //   slot 3 = Teammate D
    let mut tp_b = TeammatePerksState::new();
    tp_b.hud_portraits[0] = tp_a.hud_portraits[1].clone();
    tp_b.hud_portraits[1] = tp_a.hud_portraits[0].clone();
    tp_b.hud_portraits[2] = tp_a.hud_portraits[2].clone();
    tp_b.hud_portraits[3] = tp_a.hud_portraits[3].clone();

    assert!(tp_b.apply_swf_perks(&partial_3_wire, "PlayerA"));
    assert!(tp_b.slots[0].is_none(), "Player B's own slot 0 must stay empty");
    assert!(
        tp_b.slots[1].is_none(),
        "Missing sender row (slot 1) must stay empty instead of misbinding Player B's own perks via 2-of-3 pigeonhole!"
    );
    assert!(tp_b.slots[2].is_some(), "Teammate C (slot 2) must bind");
    assert!(tp_b.slots[3].is_some(), "Teammate D (slot 3) must bind");
    let (b_perks, b_teammates, _) = tp_b.hud_summary();
    assert_eq!(b_teammates, 2, "only the 2 non-self teammates in the 3-row payload may bind");
    assert!(b_perks >= 7, "expected >= 7 perks across 2 teammates, got {b_perks}");
    assert!(
        !tp_b.scoreboard_read_complete(),
        "partial 3-row SWF payload (2/3 teammates) must NOT mark local Tab read complete"
    );

    // Verify the lazy-name OCR path on a 3-row SWF payload ALSO includes slot 0 so receiver's own
    // nickname excludes their own row instead of pigeonholing onto the missing sender slot!
    let mut named_wire = partial_3_wire.clone();
    // Strip portraits so matching MUST go through lazy-name OCR!
    for row in &mut named_wire.rows {
        row.portrait_q = None;
        row.tab_names.clear();
    }
    named_wire.rows[0].tab_names = vec!["playerb".into()];
    named_wire.rows[1].tab_names = vec!["teammatec".into()];
    named_wire.rows[2].tab_names = vec!["teammated".into()];

    let mut tp_lazy = TeammatePerksState::new();
    tp_lazy.hud_portraits[0] = tp_a.hud_portraits[1].clone();
    tp_lazy.hud_portraits[1] = tp_a.hud_portraits[0].clone();
    tp_lazy.hud_portraits[2] = tp_a.hud_portraits[2].clone();
    tp_lazy.hud_portraits[3] = tp_a.hud_portraits[3].clone();
    let _ = tp_lazy.apply_swf_perks(&named_wire, "PlayerA");
    let (tab_names, row_mask, _taken, allow_slot0) = tp_lazy
        .pending_lazy_name_ocr_spec()
        .expect("3-row SWF payload without portraits must request lazy name OCR");
    assert_eq!(tab_names.len(), 3);
    assert!(allow_slot0, "3-row SWF lazy name OCR MUST set allow_slot0 = true");
    assert_eq!(row_mask, [true, true, true, false]);

    // Simulated HUD nickname OCR results: row 0 -> slot 0 (self), row 1 -> slot 2, row 2 -> slot 3.
    let _ = tp_lazy.apply_lazy_name_slots([Some(0), Some(2), Some(3), None]);
    assert!(tp_lazy.slots[0].is_none(), "slot 0 must stay empty");
    assert!(
        tp_lazy.slots[1].is_none(),
        "missing sender slot 1 must stay empty after lazy name OCR (never pigeonhole own row!)"
    );
    assert!(tp_lazy.slots[2].is_some(), "slot 2 must bind by lazy name OCR");
    assert!(tp_lazy.slots[3].is_some(), "slot 3 must bind by lazy name OCR");
    assert!(!tp_lazy.scoreboard_read_complete());
}

#[test]
fn red_tinted_translucent_perk_recovers_on_locked_scoreboard_while_rejecting_red_notification() {
    // Reproduces the reported missing-perk empty diamond when a translucent Tab perk slot sits
    // over a red hook aura / generator aura / Borgo fire backdrop (`RGB = [220, 35, 35]`):
    // `perk_diamond_score` skips the red-tinted slot (`0.0`), yet locked-grid `resolve_strict`
    // must still recover all 12 teammate perks with exact catalog IDs while rejecting real red
    // notification banners (`terrifier-invalid-perk.png`).
    let pair = sample("pair02");
    let baseline = analyze_tab_for_overlay(&pair, 100);
    assert_eq!(baseline.read_perks, 12);
    let expected_row2_slot2 = baseline.rows[2].tiles[2]
        .as_ref()
        .and_then(|t| t.catalog_id)
        .expect("baseline slot 2 must have catalog_id");

    // Blend Row 3 Perk 2 (`x = 852, y = 596`, the left diamond in 2x2 HUD layout) with bright
    // crimson aura/fire (`70% perk + 30% [220, 35, 35]`) so `perk_diamond_score` returns 0.0!
    let mut red_tinted = pair.clone();
    for dy in -28i32..=28 {
        for dx in -28i32..=28 {
            let x = (852 + dx) as u32;
            let y = (596 + dy) as u32;
            let (b, g, r) = red_tinted.pixel_bgr(x, y);
            let nb = ((u32::from(b) * 70 + 35 * 30) / 100) as u8;
            let ng = ((u32::from(g) * 70 + 35 * 30) / 100) as u8;
            let nr = ((u32::from(r) * 70 + 220 * 30) / 100) as u8;
            let off = ((y as usize) * 1920 + (x as usize)) * 4;
            red_tinted.bgra_mut()[off..off + 4].copy_from_slice(&[nb, ng, nr, 255]);
        }
    }
    assert_eq!(
        perk_diamond_score(&red_tinted, 852, 596, 26),
        0.0,
        "setup invariant: 70% translucent perk over crimson aura bypasses perk_diamond_score"
    );

    let recovered = analyze_tab_for_overlay(&red_tinted, 100);
    assert_eq!(
        recovered.read_perks, 12,
        "locked-grid resolve_strict must recover red-tinted translucent perk instead of rendering an empty diamond"
    );
    assert_eq!(
        recovered.rows[2].tiles[2].as_ref().and_then(|t| t.catalog_id),
        Some(expected_row2_slot2),
        "recovered red-tinted perk must match the exact catalog_id"
    );

    // Ensure genuine red notification overlay (`terrifier-invalid-perk.png`) is STILL rejected!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/teammate-perks");
    let scoreboard = image::open(root.join("terrifier-scoreboard-perks.png")).unwrap().into_rgba8();
    let notification = image::open(root.join("terrifier-invalid-perk.png")).unwrap().into_rgba8();
    let mut obscured = Frame::from_bgra(1920, 1080, vec![48; 1920 * 1080 * 4]);
    for (x, y, pixel) in scoreboard.enumerate_pixels() {
        let offset = (((178 + y) * 1920 + 583 + x) * 4) as usize;
        obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    for dy in -18i32..=18 {
        for dx in -18i32..=18 {
            if dx.abs() + dy.abs() <= 18 {
                let pixel = notification.get_pixel((21 + dx) as u32, (23 + dy) as u32);
                let offset = (((484 + dy) * 1920 + 798 + dx) * 4) as usize;
                obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
    }
    let notif_res = analyze_tab_for_overlay(&obscured, 100);
    assert_eq!(notif_res.read_perks, 11, "red notification text must remain rejected");
    assert!(notif_res.rows[1].tiles[1].is_none());

    // Ensure textured non-flat empty slots (e.g. Borgo bricks/noise with best != grid) produce
    // zero false positives and short-circuit shift loops cleanly without 18x wasted scans.
    let mut noisy_bg = vec![0u8; 1920 * 1080 * 4];
    for y in 0..1080usize {
        for x in 0..1920usize {
            let v = (((x * 17 ^ y * 31) + ((x / 5) * 23)) % 180) as u8;
            let off = (y * 1920 + x) * 4;
            noisy_bg[off..off + 4].copy_from_slice(&[v / 3, v / 2, v.saturating_add(60), 255]);
        }
    }
    let nf = Frame::from_bgra(1920, 1080, noisy_bg);
    let empty_slots = [
        scoreboard::SlotCenter { grid_x: 744, grid_y: 368, best_x: 745, best_y: 369 },
        scoreboard::SlotCenter { grid_x: 798, grid_y: 368, best_x: 799, best_y: 367 },
        scoreboard::SlotCenter { grid_x: 852, grid_y: 368, best_x: 851, best_y: 369 },
        scoreboard::SlotCenter { grid_x: 906, grid_y: 368, best_x: 907, best_y: 368 },
    ];
    let mut empty_tiles = [None, None, None, None];
    scoreboard::resolve_row_tiles_in_frame(&nf, &mut empty_tiles, &empty_slots, 26, 26);
    assert!(
        empty_tiles.iter().all(Option::is_none),
        "textured non-flat empty slots must never false-positive in resolve_strict"
    );
}

#[test]
fn russian_ping_variants_portrait_eviction_and_damaged_obsession_anchor() {
    // 1. Russian DBD `"42 мс"` misread by EN/mixed OCR as `"mc"` / `"mс"` / `"мc"` / trailing period,
    //    spaced units (`"м с"`, `"m s"`, `"m c"`), and Cyrillic `'о'`/`'с'` misread as `'0'`:
    assert_eq!(strip_tab_ping_suffix("alfamanser 42 mc"), Some("alfamanser"));
    assert_eq!(strip_tab_ping_suffix("alfamanser42mc"), Some("alfamanser"));
    assert_eq!(strip_tab_ping_suffix("alfamanser 44 м с"), Some("alfamanser"));
    assert_eq!(strip_tab_ping_suffix("mr. lambert 44 мс."), Some("mr. lambert"));
    assert_eq!(strip_tab_ping_suffix("mr. lambert 4о мс"), Some("mr. lambert"));
    assert_eq!(strip_tab_ping_suffix("ярославчикс 52 мc"), Some("ярославчикс"));
    assert_eq!(strip_tab_ping_suffix("ярославчикс 5с мс"), Some("ярославчикс"));
    assert_eq!(strip_tab_ping_suffix("dimon 38 mс"), Some("dimon"));
    assert_eq!(strip_tab_ping_suffix("alex 8 mc"), Some("alex"));
    assert_eq!(strip_tab_ping_suffix("alex 42 m s"), Some("alex"));
    assert_eq!(strip_tab_ping_suffix("alex 42 m c"), Some("alex"));
    assert_eq!(strip_tab_ping_suffix("senshirro44ms"), Some("senshirro"));
    // Guard: legitimate single-digit-prefix nickname ending in `"mc"` without whitespace must not strip.
    assert_eq!(strip_tab_ping_suffix("r2mc"), None);

    // 2. Portrait cache eviction: when 4 cached looks contain 2 clean looks and 2 damaged looks,
    //    pushing a 5th look must evict a damaged look rather than deleting the 2nd clean look!
    let make_portrait = |seed: u8, red_band: Option<std::ops::Range<u32>>| -> PortraitFeature {
        let mut bgra = vec![0u8; 72 * 72 * 4];
        for y in 0..72u32 {
            for x in 0..72u32 {
                let off = ((y * 72 + x) * 4) as usize;
                let base = ((x.wrapping_mul(3).wrapping_add(y.wrapping_mul(5)).wrapping_add(u32::from(seed))) % 150) as u8 + 40;
                if red_band.as_ref().is_some_and(|r| r.contains(&y)) {
                    bgra[off..off + 4].copy_from_slice(&[20, 20, 220, 255]);
                } else {
                    bgra[off..off + 4].copy_from_slice(&[base, base.saturating_sub(15), base.saturating_sub(25), 255]);
                }
            }
        }
        let f = Frame::from_bgra(72, 72, bgra);
        PortraitFeature::extract_portrait(&f, 36, 36, 36, true).unwrap()
    };
    let clean_a = make_portrait(10, None);
    let clean_b = make_portrait(95, None);
    let damaged_c = make_portrait(40, Some(16..56));
    let damaged_d = make_portrait(70, Some(20..52));
    let clean_e = make_portrait(130, None);
    assert!(clean_a.clean_pixel_count() > damaged_c.clean_pixel_count());
    assert!(clean_b.clean_pixel_count() > damaged_c.clean_pixel_count());

    let mut tp_evict = TeammatePerksState::new();
    for feat in [&clean_a, &clean_b, &damaged_c, &damaged_d, &clean_e] {
        tp_evict.apply_extracted_hud_portraits([None, Some(feat.clone()), None, None], [false; 4]);
    }
    let retained_clean_b = tp_evict.hud_portraits[1]
        .iter()
        .any(|p| p.similarity(&clean_b) >= 0.99);
    assert!(
        retained_clean_b,
        "evicting when 4 looks are full must drop a damaged look instead of deleting a clean look (clean counts: {:?})",
        tp_evict.hud_portraits[1].iter().map(PortraitFeature::clean_pixel_count).collect::<Vec<_>>()
    );

    // 3. Injured/damaged Obsession duplicate: even when heavy red wound strokes push unmasked
    //    `similarity < 0.35`, wound-masked `compare(look, true)` must still allow `obsession_anchor`
    //    to bind the Obsession duplicate and unlock the second duplicate teammate!
    let pair = sample("pair02");
    let mut dup_ana = analyze_tab_for_overlay(&pair, 100);
    assert_eq!(dup_ana.rows.len(), 3);
    // Make rows[0] and rows[1] share an identical portrait (like two Nicolas Cages) with rows[0] = Obsession
    let shared_p = dup_ana.rows[0].portrait.clone().unwrap();
    let row1_orig_p = dup_ana.rows[1].portrait.clone().unwrap();
    dup_ana.rows[1].portrait = Some(shared_p.clone());
    dup_ana.rows[0].portrait_ambiguous = true;
    dup_ana.rows[1].portrait_ambiguous = true;
    dup_ana.rows[0].is_obsession = true;
    dup_ana.rows[1].is_obsession = false;
    dup_ana.rows[2].is_obsession = false;

    // Build a heavily wound-splattered HUD crop of rows[0]'s matching character (with a clean
    // duplicate on rows[1]'s slot, leaving rows[2]'s slot untouched) so unmasked similarity drops
    // < 0.35 while wound-masked similarity stays high (>= 0.50).
    let cx = HUD_PORTRAIT_X.round() as i32;
    let best_slot_for = |target: &PortraitFeature| {
        (1..=3usize)
            .max_by(|&a, &b| {
                let fa = PortraitFeature::extract_portrait(&pair, cx, HUD_PORTRAIT_Y[a].round() as i32, HUD_PORTRAIT_R as i32, true).unwrap();
                let fb = PortraitFeature::extract_portrait(&pair, cx, HUD_PORTRAIT_Y[b].round() as i32, HUD_PORTRAIT_R as i32, true).unwrap();
                target.similarity(&fa).total_cmp(&target.similarity(&fb))
            })
            .unwrap()
    };
    let src_slot = best_slot_for(&shared_p);
    let other_slot = best_slot_for(&row1_orig_p);
    assert_ne!(src_slot, other_slot);
    let mut wounded_hud = pair.clone();
    let src_cy = HUD_PORTRAIT_Y[src_slot].round() as i32;
    let cy_obs = HUD_PORTRAIT_Y[src_slot].round() as i32;
    let cy_dup = HUD_PORTRAIT_Y[other_slot].round() as i32;
    for dy in -36i32..=36 {
        for dx in -36i32..=36 {
            let (b, g, r) = pair.pixel_bgr((cx + dx) as u32, (src_cy + dy) as u32);
            let off_dup = (((cy_dup + dy) as usize) * 1920 + (cx + dx) as usize) * 4;
            wounded_hud.bgra_mut()[off_dup..off_dup + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    // Paint a bright white+crimson blood-splatter region over the right half of the Obsession's
    // portrait (interleaved 2px stripes so 3x3 red dilation masks both white and red pixels) so
    // unmasked similarity drops < 0.35 while wound-masked compare stays >= 0.45.
    for dy in -26i32..=26 {
        for dx in 2i32..=26 {
            let off = (((cy_obs + dy) as usize) * 1920 + (cx + dx) as usize) * 4;
            if (dx + dy).rem_euclid(4) < 2 {
                wounded_hud.bgra_mut()[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
            } else {
                wounded_hud.bgra_mut()[off..off + 4].copy_from_slice(&[18, 18, 245, 255]);
            }
        }
    }
    let wounded_feat = PortraitFeature::extract_portrait(&wounded_hud, cx, cy_obs, HUD_PORTRAIT_R as i32, true).unwrap();
    let raw_sim = shared_p.similarity(&wounded_feat);
    let masked_sim = shared_p.compare(&wounded_feat, true);
    assert!(
        raw_sim < 0.35 && masked_sim >= 0.45,
        "setup invariant: wounded Obsession must drop raw_sim ({raw_sim:.3}) < 0.35 while keeping masked_sim ({masked_sim:.3}) >= 0.45 (clean={})",
        wounded_feat.clean_pixel_count()
    );

    let mut tp_obs = TeammatePerksState::new();
    tp_obs.update_hud_portraits(&wounded_hud, 100, [false; 4]);
    tp_obs.hud_obsession = Some(src_slot);
    let sum = tp_obs.apply_tab_analysis(dup_ana);
    assert_eq!(
        sum.assigned_teammates, 3,
        "injured Obsession duplicate must anchor via wound-masked similarity and unlock both duplicate teammates"
    );
    assert_eq!(sum.assigned_perks, 12);
}

#[test]
fn hooked_hud_nickname_shifts_above_red_bar_and_resolves_teammate() {
    let tab = sample("10_3_duplicate_portraits_tab");
    let orig_hud = sample("10_3_duplicate_portraits_hud");
    let hw = orig_hud.width as usize;
    let y3 = HUD_PORTRAIT_Y[3].round() as i32; // 719 at 1080p
    let rx0 = 184;

    assert!(
        !hud_slot_has_status_bar(&orig_hud, rx0, y3 as f32, 1.0),
        "normal survivor slot without hook/mending bar must NOT trigger status-bar detector"
    );

    let make_hooked_hud = |bar: Option<([u8; 4], std::ops::Range<usize>)>| -> Frame {
        let mut hud = orig_hud.clone();
        // Copy normal nickname strip (y + 3..y + 26) up by 16px to hooked position (y - 13..y + 10)
        // and replace the old band (y + 10..y + 27) with dark background + optional status bar.
        let mut saved = vec![[0u8; 4]; 23 * 220];
        for dy in 0..23usize {
            for dx in 0..220usize {
                let sx = 182 + dx;
                let sy = (y3 + 3) as usize + dy;
                let (b, g, r) = orig_hud.pixel_bgr(sx as u32, sy as u32);
                saved[dy * 220 + dx] = [b, g, r, 255];
            }
        }
        let raw = hud.bgra_mut();
        for dy in -16i32..32 {
            for dx in 0..220usize {
                let off = (((y3 + dy) as usize) * hw + (182 + dx)) * 4;
                raw[off..off + 4].copy_from_slice(&[34, 34, 34, 255]);
            }
        }
        for dy in 0..23usize {
            for dx in 0..220usize {
                let off = ((((y3 - 13) as usize) + dy) * hw + (182 + dx)) * 4;
                raw[off..off + 4].copy_from_slice(&saved[dy * 220 + dx]);
            }
        }
        if let Some((color, bar_rows)) = bar {
            for dy in bar_rows {
                for dx in 2..132usize {
                    let off = (((y3 as usize) + dy) * hw + (182 + dx)) * 4;
                    raw[off..off + 4].copy_from_slice(&color);
                }
            }
        }
        hud
    };

    // Bounded thin bars (both realistic `y + 12..y + 19` and lower `y + 16..y + 24`, red or amber)
    // MUST trigger; empty bar, solid red/amber Borgo wall/aura, and 1px scratch marks MUST NOT!
    let red_hook_hud = make_hooked_hud(Some(([24, 24, 212, 255], 12..19)));
    let red_hook_low_hud = make_hooked_hud(Some(([24, 24, 212, 255], 16..24)));
    let amber_mend_hud = make_hooked_hud(Some(([30, 165, 220, 255], 13..20)));
    let empty_bar_hud = make_hooked_hud(None);
    let red_wall_hud = make_hooked_hud(Some(([24, 24, 212, 255], 8..31)));
    let amber_wall_hud = make_hooked_hud(Some(([30, 165, 220, 255], 8..31)));
    let scratch_1px_hud = make_hooked_hud(Some(([24, 24, 212, 255], 18..19)));
    assert!(hud_slot_has_status_bar(&red_hook_hud, rx0, y3 as f32, 1.0));
    assert!(hud_slot_has_status_bar(&red_hook_low_hud, rx0, y3 as f32, 1.0));
    assert!(hud_slot_has_status_bar(&amber_mend_hud, rx0, y3 as f32, 1.0));
    assert!(!hud_slot_has_status_bar(&empty_bar_hud, rx0, y3 as f32, 1.0));
    assert!(
        !hud_slot_has_status_bar(&red_wall_hud, rx0, y3 as f32, 1.0),
        "solid crimson Borgo wall/fire must NOT trigger status-bar detector"
    );
    assert!(
        !hud_slot_has_status_bar(&amber_wall_hud, rx0, y3 as f32, 1.0),
        "solid amber generator aura/wall must NOT trigger status-bar detector"
    );
    assert!(
        !hud_slot_has_status_bar(&scratch_1px_hud, rx0, y3 as f32, 1.0),
        "1px red scratch mark must NOT trigger status-bar detector"
    );

    // Deterministic band-selection + garbled-primary fallback tests (always execute without WinRT!):
    // A. Hooked red bar at `y + 12..y + 19`: `shifted_band` crop must contain ZERO red bar pixels,
    //    run first, match target Tab name, and NOT invoke a 2nd OCR call on `normal_band`.
    let t_alfa = normalize_ocr_nick("Николас Кейдж Alfamanser");
    let t_lamb = normalize_ocr_nick("Николас Кейдж Mr. lambert");
    let t_mily = normalize_ocr_nick("Николас Кейдж Милый ублюдок");
    let target_rows = [vec![t_alfa], vec![t_lamb], vec![t_mily]];
    let target_mask = [true, true, true, false];
    let calls_a = std::cell::Cell::new(0usize);
    let out_a = read_hud_slot_names_range_with_reader(
        &red_hook_hud,
        100,
        (1 << 1) | (1 << 2),
        &[],
        1,
        (&target_rows, target_mask),
        |region| {
            calls_a.set(calls_a.get() + 1);
            // Verify shifted crop (`height == 25`) stays strictly above the red hook bar at `y + 12`!
            assert_eq!(region.height, 25, "red hook bar must probe shifted band first");
            let red_px = region
                .rows()
                .flat_map(|row| row.chunks_exact(4))
                .filter(|px| px[2] >= 165 && px[2].saturating_sub(px[1]) >= 100 && px[2].saturating_sub(px[0]) >= 100)
                .count();
            assert_eq!(red_px, 0, "shifted_band must NOT pull bright red hook bar pixels into OCR crop");
            vec!["Милый ублюдок".to_string()]
        },
    );
    assert_eq!(calls_a.get(), 1, "matched primary shifted band must skip normal band");
    assert_eq!(out_a[2][0].0, normalize_ocr_nick("Милый ублюдок"));

    // B. Near-empty dark hook bar (`!hud_slot_has_status_bar`): even if `normal_band` returns
    //    garbled 3-char OCR (`"ууд"`), must detect non-match against `target_rows`, fall back to
    //    `shifted_band`, and recover `"Милый ублюдок"`.
    let calls_b = std::cell::Cell::new(0usize);
    let out_b = read_hud_slot_names_range_with_reader(
        &empty_bar_hud,
        100,
        (1 << 1) | (1 << 2),
        &[],
        1,
        (&target_rows, target_mask),
        |region| {
            calls_b.set(calls_b.get() + 1);
            if region.height == 23 {
                vec!["ууд".to_string()]
            } else {
                vec!["Милый ублюдок".to_string()]
            }
        },
    );
    assert_eq!(calls_b.get(), 2, "garbled non-matching normal_band must fall back to shifted_band");
    assert!(out_b[2].iter().any(|(n, _)| n == &normalize_ocr_nick("Милый ублюдок")));

    // C. Normal survivor with a decoy thin red bar in `y + 12..y + 19`: even if `shifted_band`
    //    slices the nickname and returns garbled 3-char text (`"llf"`), must fall back to
    //    `normal_band` and recover `"Alfamanser"`.
    let calls_c = std::cell::Cell::new(0usize);
    let out_c = read_hud_slot_names_range_with_reader(
        &red_hook_hud,
        100,
        (1 << 1) | (1 << 2),
        &[],
        1,
        (&target_rows, target_mask),
        |region| {
            calls_c.set(calls_c.get() + 1);
            if region.height == 25 {
                vec!["llf".to_string()]
            } else {
                vec!["Alfamanser".to_string()]
            }
        },
    );
    assert_eq!(calls_c.get(), 2, "garbled non-matching shifted_band must fall back to normal_band");
    assert!(out_c[2].iter().any(|(n, _)| n == "alfamanser"));

    let ocr = WinOcr::new();
    if ocr.installed_languages().is_empty() {
        return;
    }
    for (label, hooked_hud) in [
        ("red_hook_bar", &red_hook_hud),
        ("amber_mend_bar", &amber_mend_hud),
        ("empty_bar_fallback", &empty_bar_hud),
    ] {
        let mut analysis = analyze_tab_scoreboard(&tab, 100);
        analysis.resolve_names_for_rows_masked(hooked_hud, 100, &ocr, [true, false, true, false], 1 << 2, &[]);
        assert_eq!(
            analysis.rows.iter().map(|r| r.name_slot).collect::<Vec<_>>(),
            [Some(1), None, Some(3)],
            "hooked teammate nickname shifted above bar ({label}) must still resolve"
        );
    }
}

#[test]
fn shifted_720p_residual_manifest_recovers_below_old_055_shift_gate() {
    // Regression (Bug 1): on real `pair02.png` scaled to 720p (`half = 17..18`) with a `(3, -2)`
    // grid offset from Row 3 Slot 0 (`Residual Manifest` at (496, 397)), both grid center and
    // recentered peak score `< 0.55` (even `0.448` at `half = 18`) while a 1px diagonal shift
    // scores `0.81..0.88`. Both `resolve_in_frame` and locked-grid fallback must recover it!
    let pair = sample("pair02");
    let f720 = resize_bgra(&pair, 1280, 720);
    let mut f720_red = f720.clone();
    for px in f720_red.bgra_mut().chunks_exact_mut(4) {
        px[0] = ((u32::from(px[0]) * 70) / 100) as u8;
        px[1] = ((u32::from(px[1]) * 70) / 100) as u8;
        px[2] = ((u32::from(px[2]) * 70 + 255 * 30) / 100) as u8;
    }

    let (gx, gy) = (496 + 3, 397 - 2);
    let dummy = scoreboard::SlotCenter { grid_x: 100, grid_y: 100, best_x: 100, best_y: 100 };

    // 1. Normal 720p (`half = 17`): grid center scores ~0.513 (< 0.55 and < 0.60), yet BOTH
    //    `resolve_in_frame` and locked-grid unconditional shifts recover `Residual Manifest`!
    let norm_tile = capture_diamond_tile(&f720, gx, gy, 17).unwrap();
    let (norm_g_hit, norm_g_sc) = crate::perk_artwork::resolve_strict_with_score(&norm_tile, false);
    assert!(
        norm_g_hit.is_none() && (0.45..0.55).contains(&norm_g_sc),
        "setup invariant: normal 720p shifted grid center must score in 0.45..0.55 (got {norm_g_sc:.3})"
    );
    let direct_hit = crate::perk_artwork::resolve_in_frame(&norm_tile, |dx, dy| {
        capture_diamond_tile(&f720, gx + dx, gy + dy, 17)
    });
    assert_eq!(
        direct_hit.as_ref().and_then(|t| t.catalog_id),
        Some("perk_survivor_residual_manifest"),
        "resolve_in_frame must recover shifted 720p perk scoring {norm_g_sc:.3} (< old 0.60 gate)"
    );
    let mut norm_tiles = [None, None, None, None];
    let norm_slots = [
        scoreboard::SlotCenter { grid_x: gx, grid_y: gy, best_x: gx, best_y: gy },
        dummy,
        dummy,
        dummy,
    ];
    scoreboard::resolve_row_tiles_in_frame(&f720, &mut norm_tiles, &norm_slots, 17, 17);
    assert_eq!(
        norm_tiles[0].as_ref().and_then(|t| t.catalog_id),
        Some("perk_survivor_residual_manifest"),
        "locked-grid unconditional shift must recover normal 720p perk scoring {norm_g_sc:.3} (< old 0.55 gate)"
    );

    // 2. Red-tinted 720p (`half = 17` and `half = 18`): BOTH grid center and real `recenter_perk_slot`
    //    peak score `< 0.55` (down to `0.448` at `half = 18`), yet unconditional grid shifts +
    //    diamond-border verification recover `Residual Manifest` cleanly!
    for half in [17i32, 18] {
        let g_tile = capture_diamond_tile(&f720_red, gx, gy, half).unwrap();
        let (g_hit, g_sc) = crate::perk_artwork::resolve_strict_with_score(&g_tile, true);
        let pk = scoreboard::recenter_perk_slot(&f720_red, gx, gy, half, half, 2, 2.0 / 3.0);
        let (px, py) = (gx + pk.0, gy + pk.1);
        let p_tile = capture_diamond_tile(&f720_red, px, py, half).unwrap();
        let (p_hit, p_sc) = crate::perk_artwork::resolve_strict_with_score(&p_tile, true);
        assert!(
            g_hit.is_none() && p_hit.is_none() && g_sc < 0.55 && p_sc < 0.55,
            "setup invariant (half={half}): red-tinted 720p grid ({g_sc:.3}) and peak ({p_sc:.3}) must both sit < 0.55"
        );
        let mut red_tiles = [None, None, None, None];
        let red_slots = [
            scoreboard::SlotCenter { grid_x: gx, grid_y: gy, best_x: px, best_y: py },
            dummy,
            dummy,
            dummy,
        ];
        scoreboard::resolve_row_tiles_in_frame(&f720_red, &mut red_tiles, &red_slots, half, half);
        assert_eq!(
            red_tiles[0].as_ref().and_then(|t| t.catalog_id),
            Some("perk_survivor_residual_manifest"),
            "locked-grid unconditional shift must recover red-tinted 720p Residual Manifest (half={half}, g_sc={g_sc:.3}, p_sc={p_sc:.3})"
        );
    }
}

#[test]
fn red_tinted_borgo_scenery_is_rejected_while_all_180_red_tinted_perks_recover() {
    // Regression (Bug 2):
    // 1. Real Borgo redmap (`patch2026-pentimento-redmap.jpg`) blended with 30% `[255, 0, 0]` has
    //    textured tiles that pass `std_dev >= 13` and raw `resolve_strict` (e.g. score ~0.80..0.87,
    //    margin ~0.06..0.13). Locked-grid resolution MUST reject ALL of them (0 false positives)!
    let borgo_img = image::open(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pablo/patch2026-pentimento-redmap.jpg"),
    )
    .unwrap()
    .into_rgba8();
    let (bw, bh) = borgo_img.dimensions();
    let mut borgo_bgra = borgo_img.into_raw();
    for px in borgo_bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[0] = ((u32::from(px[0]) * 70) / 100) as u8;
        px[1] = ((u32::from(px[1]) * 70) / 100) as u8;
        px[2] = ((u32::from(px[2]) * 70 + 255 * 30) / 100) as u8;
    }
    let borgo = Frame::from_bgra(bw, bh, borgo_bgra);
    let mut raw_fp_checked = 0usize;
    let dummy = scoreboard::SlotCenter { grid_x: 32, grid_y: 32, best_x: 32, best_y: 32 };
    for (x, y) in [
        (440, 88),
        (456, 88),
        (232, 232),
        (40, 264),
        (88, 280),
        (408, 824),
        (440, 872),
        (408, 952),
        (312, 984),
    ] {
        let raw_tile = capture_diamond_tile(&borgo, x, y, 26).unwrap();
        if crate::perk_artwork::resolve_strict(&raw_tile).is_some() {
            raw_fp_checked += 1;
        }
        assert_eq!(
            classify_locked_slot(&borgo, x, y, 26, 26),
            LockedSlotKind::RedContaminated,
            "Borgo red-blended scenery ({x},{y}) must classify as RedContaminated"
        );
        let mut tiles = [None, None, None, None];
        let slots = [
            scoreboard::SlotCenter { grid_x: x, grid_y: y, best_x: x + 1, best_y: y - 1 },
            dummy,
            dummy,
            dummy,
        ];
        scoreboard::resolve_row_tiles_in_frame(&borgo, &mut tiles, &slots, 26, 26);
        assert!(
            tiles[0].is_none(),
            "Borgo red-blended scenery at ({x},{y}) must NOT become a fake perk (got {:?})",
            tiles[0].as_ref().and_then(|t| t.catalog_id)
        );
    }
    assert!(
        raw_fp_checked >= 5,
        "setup invariant: Borgo red-blended scenery must contain raw resolve_strict false positives to guard against (found {raw_fp_checked})"
    );

    // 2. Real `pair02.png` with ALL 12 teammate perks (including twin-family `Déjà Vu` whose
    //    runner-up margin is ~0.03) blended with 30% `[255, 0, 0]` must still recover 12/12!
    let pair = sample("pair02");
    let baseline = analyze_tab_for_overlay(&pair, 100);
    assert_eq!(baseline.read_perks, 12);
    let mut red_pair = pair.clone();
    for &ry in &TAB_ROWS_Y {
        for &px in &TAB_PERK_X {
            for dy in -28i32..=28 {
                for dx in -28i32..=28 {
                    let x = (px as i32 + dx) as u32;
                    let y = (ry as i32 + dy) as u32;
                    let (b, g, r) = red_pair.pixel_bgr(x, y);
                    let off = ((y as usize) * 1920 + (x as usize)) * 4;
                    red_pair.bgra_mut()[off..off + 4].copy_from_slice(&[
                        ((u32::from(b) * 70) / 100) as u8,
                        ((u32::from(g) * 70) / 100) as u8,
                        ((u32::from(r) * 70 + 255 * 30) / 100) as u8,
                        255,
                    ]);
                }
            }
        }
    }
    // Keep one row's first 2 perks clean so scoreboard scale lock still anchors cleanly, while all
    // other teammate perks (10 red-tinted including twin-family Déjà Vu) go through the red path.
    for &px in &[744i32, 798] {
        for dy in -28i32..=28 {
            for dx in -28i32..=28 {
                let x = (px + dx) as u32;
                let y = (368 + dy) as u32;
                let (b, g, r) = pair.pixel_bgr(x, y);
                let off = ((y as usize) * 1920 + (x as usize)) * 4;
                red_pair.bgra_mut()[off..off + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
    }
    let rec = analyze_tab_for_overlay(&red_pair, 100);
    assert_eq!(rec.read_perks, 12, "all red-tinted teammate perks (including Déjà Vu) must recover");
    for ri in 0..3 {
        for pi in 0..4 {
            assert_eq!(
                rec.rows[ri].tiles[pi].as_ref().and_then(|t| t.catalog_id),
                baseline.rows[ri].tiles[pi].as_ref().and_then(|t| t.catalog_id),
                "red-tinted pair02 perk mismatch at row {ri} slot {pi}"
            );
        }
    }

    // 3. Full 180/180 catalog verification under 30% `[255, 0, 0]` red translucency!
    let manifest: serde_json::Value = serde_json::from_str(
        include_str!("../../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
    )
    .unwrap();
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png"))
        .unwrap()
        .into_rgba8();
    let cols = manifest["columns"].as_u64().unwrap() as u32;
    let tsz = manifest["tile_size"].as_u64().unwrap() as u32;
    let recs = manifest["records"].as_array().unwrap();
    let mut recovered_count = 0usize;
    for (idx, rec) in recs.iter().enumerate() {
        let expected_id = rec["id"].as_str().unwrap();
        let ax = (idx as u32 % cols) * tsz;
        let ay = (idx as u32 / cols) * tsz;
        let art = image::imageops::crop_imm(&atlas, ax, ay, tsz, tsz).to_image();
        let side = 104u32;
        let half = 26i32;
        let art_sz = 43u32;
        let art_r = image::imageops::resize(&art, art_sz, art_sz, image::imageops::FilterType::Lanczos3);
        let mut raw = vec![0u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let d = ((x - 52) as f32).abs() + ((y - 52) as f32).abs();
                let mut rgb = if d <= half as f32 * 0.92 {
                    if d >= half as f32 * 0.78 { [22u8, 20, 22] } else { [82u8, 52, 100] }
                } else {
                    [50u8, 50, 50]
                };
                if d <= half as f32 * 0.78 {
                    let lx = x - (52 - art_sz as i32 / 2);
                    let ly = y - (52 - art_sz as i32 / 2);
                    if lx >= 0 && ly >= 0 && lx < art_sz as i32 && ly < art_sz as i32 {
                        let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                        if aa > 0 {
                            for c in 0..3 {
                                let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                            }
                        }
                    }
                }
                let nr = ((u32::from(rgb[0]) * 70 + 255 * 30) / 100) as u8;
                let ng = ((u32::from(rgb[1]) * 70) / 100) as u8;
                let nb = ((u32::from(rgb[2]) * 70) / 100) as u8;
                let off = ((y as u32 * side + x as u32) * 4) as usize;
                raw[off..off + 4].copy_from_slice(&[nb, ng, nr, 255]);
            }
        }
        let f = Frame::from_bgra(side, side, raw);
        assert_eq!(classify_locked_slot(&f, 52, 52, 26, 26), LockedSlotKind::RedContaminated);
        assert!(
            red_slot_has_diamond_border(&f, 52, 52, 26, 26),
            "red-tinted catalog perk {expected_id} must pass diamond-border geometry check"
        );
        let tile = capture_diamond_tile(&f, 52, 52, 26).unwrap();
        let (hit, _) = crate::perk_artwork::resolve_strict_with_score(&tile, true);
        assert_eq!(
            hit.as_ref().and_then(|t| t.catalog_id),
            Some(expected_id),
            "red-tinted catalog perk {expected_id} must recover with exact ID"
        );
        recovered_count += 1;
    }
    assert_eq!(recovered_count, recs.len());
}

#[test]
fn ambiguous_primary_hud_ocr_probes_alternate_band_and_disambiguates_duplicates() {
    // Regression (Bug 3): two duplicate survivors named `Player01` and `Player02`. Primary band
    // reads `"Player"` (matches both rows at 0.75 >= 0.65, separation 0.0 < 0.15!). Must NOT
    // short-circuit early: must probe the alternate band where `"Player01"` / `"Player02"` sit,
    // merge candidates, and resolve BOTH rows cleanly.
    let hud = Frame::from_bgra(1920, 1080, vec![32u8; 1920 * 1080 * 4]);
    let tab_names = vec![
        vec!["player01".to_string()],
        vec!["player02".to_string()],
        vec!["other".to_string()],
    ];
    let row_mask = [true, true, false, false];
    let taken_hud_slots = 1u8 << 2; // slot 2 already bound to row 2

    let calls = std::cell::Cell::new(0usize);
    let hud_names = read_hud_slot_names_range_with_reader(
        &hud,
        100,
        taken_hud_slots,
        &[],
        1,
        (&tab_names, row_mask),
        |region| {
            calls.set(calls.get() + 1);
            let is_slot1 = region.origin_y < 600;
            if region.height == 23 {
                // Primary normal band reads ambiguous prefix `"Player"` for BOTH duplicate slots!
                vec!["Player".to_string()]
            } else if is_slot1 {
                vec!["Player01".to_string()]
            } else {
                vec!["Player02".to_string()]
            }
        },
    );
    assert_eq!(
        calls.get(),
        4,
        "ambiguous primary band must NOT short-circuit; both duplicate slots must also read alternate band"
    );
    let matched = match_tab_names_to_hud_slots_n(&tab_names, &hud_names, row_mask, 1);
    assert_eq!(
        matched,
        [Some(1), Some(3), None, None],
        "merging alternate band after ambiguous primary must uniquely bind Player01 and Player02"
    );

    // Control: when primary band ALREADY uniquely matches with >= 0.15 separation, short-circuit!
    let unique_calls = std::cell::Cell::new(0usize);
    let unique_names = read_hud_slot_names_range_with_reader(
        &hud,
        100,
        taken_hud_slots,
        &[],
        1,
        (&tab_names, row_mask),
        |region| {
            unique_calls.set(unique_calls.get() + 1);
            if region.origin_y < 600 {
                vec!["Player01".to_string()]
            } else {
                vec!["Player02".to_string()]
            }
        },
    );
    assert_eq!(unique_calls.get(), 2, "unambiguous primary band must still skip alternate band");
    assert_eq!(
        match_tab_names_to_hud_slots_n(&tab_names, &unique_names, row_mask, 1),
        [Some(1), Some(3), None, None]
    );

    // Long shared prefix (`"longplayername01"` vs `"longplayername02"`): primary reads
    // `"longplayername"` (0.875 on BOTH rows!). If kept alongside secondary `"longplayername01"`,
    // runner-up score would stay 0.875 (separation 0.125 < 0.15!). Returning the unique secondary
    // band cleanly resolves both rows with full separation.
    let long_tab_names = vec![
        vec!["longplayername01".to_string()],
        vec!["longplayername02".to_string()],
        vec!["other".to_string()],
    ];
    let long_hud_names = read_hud_slot_names_range_with_reader(
        &hud,
        100,
        taken_hud_slots,
        &[],
        1,
        (&long_tab_names, row_mask),
        |region| {
            let is_slot1 = region.origin_y < 600;
            if region.height == 23 {
                vec!["longplayername".to_string()]
            } else if is_slot1 {
                vec!["longplayername01".to_string()]
            } else {
                vec!["longplayername02".to_string()]
            }
        },
    );
    assert_eq!(
        match_tab_names_to_hud_slots_n(&long_tab_names, &long_hud_names, row_mask, 1),
        [Some(1), Some(3), None, None],
        "unique alternate band must not be poisoned by a high-scoring ambiguous primary prefix"
    );
}

#[test]
fn ambiguous_ping_units_keep_both_stripped_and_original_nickname_candidates() {
    // Regression (Bug 7): stripping ambiguous ping units (`mc`, `m c`, `m5`, `м5`, `rn5`, `тв`,
    // `тs`, `год`) must preserve BOTH the stripped nickname AND the full original normalized
    // nickname so players named `"Alex 12 mc"` / `"Alex12mc"` still match their HUD nickname!
    let cases = [
        ("Alex 12 mc", "alex", "alex12mc"),
        ("Alex12mc", "alex", "alex12mc"),
        ("Alex 12 m c", "alex", "alex12mc"),
        ("Player 44 m5", "player", "player44m5"),
        ("Игрок 44 м5", "uгpok", "uгpok44m5"),
        ("User 44 rn5", "user", "user44rn5"),
        ("User 44 тв", "user", "user44tb"),
        ("User 44 тs", "user", "user44ts"),
        ("Player 99 год", "player", "player99гoд"),
    ];
    for (raw, expected_stripped, expected_full) in cases {
        let got = extract_tab_names_from_lines(&[raw.to_string()]);
        assert!(
            got.iter().any(|n| n == expected_stripped),
            "{raw:?}: expected stripped candidate {expected_stripped:?} in {got:?}"
        );
        assert!(
            got.iter().any(|n| n == expected_full),
            "{raw:?}: expected original candidate {expected_full:?} in {got:?}"
        );
    }

    // Unambiguous ping units (`ms`, `мс`) must NOT retain the ping suffix, and real ping after
    // `"Alex 12 mc"` strips only the real `"44 ms"` ping!
    assert_eq!(
        extract_tab_names_from_lines(&["Alfamanser 42 ms".to_string()]),
        vec!["alfamanser".to_string()]
    );
    assert_eq!(
        extract_tab_names_from_lines(&["Alfamanser 42 мс".to_string()]),
        vec!["alfamanser".to_string()]
    );
    assert_eq!(
        extract_tab_names_from_lines(&["Alex 12 mc 44 ms".to_string()]),
        vec!["alex12mc".to_string()]
    );

    // End-to-end matcher check: `"Alex 12 mc"` without captured ping matches HUD `"Alex 12 mc"`,
    // while Russian `"Alfamanser 42 mc"` (misread `"42 мс"`) still matches HUD `"Alfamanser"`.
    let tab_names = vec![
        extract_tab_names_from_lines(&["Alex 12 mc".to_string()]),
        extract_tab_names_from_lines(&["Alfamanser 42 mc".to_string()]),
        vec!["other".to_string()],
    ];
    let hud_names = vec![
        vec![("alex12mc".to_string(), false)],
        vec![],
        vec![("alfamanser".to_string(), false)],
    ];
    assert_eq!(
        match_tab_names_to_hud_slots_n(&tab_names, &hud_names, [true, true, false, false], 1),
        [Some(1), Some(3), None, None]
    );
}

#[test]
fn rescue_tab_names_and_swf_rev_guard_prevent_lost_names_and_swapped_duplicates() {
    let pair = sample("pair02");
    let base = analyze_tab_for_overlay(&pair, 100);
    assert_eq!(base.rows.len(), 3);

    // 1. Regression (Bug 4): Frame A (sharp) and Frame B (equal perks, empty/fading names) with
    //    duplicate portraits on rows 0 and 1. Rescuing from Frame A populates Frame B's empty
    //    `tab_names` in exact duplicate order without swapping!
    let mut frame_a = base.clone();
    let shared_p = frame_a.rows[0].portrait.clone().unwrap();
    frame_a.rows[1].portrait = Some(shared_p.clone());
    frame_a.rows[0].portrait_ambiguous = true;
    frame_a.rows[1].portrait_ambiguous = true;
    // Tag distinct synthetic name_region widths so mock reader distinguishes row 0 vs row 1.
    frame_a.rows[0].name_region = Frame::from_bgra(100, 20, vec![255; 100 * 20 * 4]);
    frame_a.rows[1].name_region = Frame::from_bgra(120, 20, vec![255; 120 * 20 * 4]);

    let mut frame_b = frame_a.clone();
    frame_b.rows[0].name_region = Frame::empty();
    frame_b.rows[1].name_region = Frame::empty();
    frame_b.rows[0].tab_names.clear();
    frame_b.rows[1].tab_names.clear();

    let gained = frame_b.rescue_tab_names_from_with_reader(
        &frame_a,
        [true, true, false, false],
        false,
        |region| {
            if region.width == 100 {
                vec!["AlphaDup 35 ms".to_string()]
            } else {
                vec!["BetaDup 48 ms".to_string()]
            }
        },
    );
    assert!(gained, "rescue must recover missing names from earlier equal-perk Frame A");
    assert_eq!(frame_b.rows[0].tab_names, vec!["alphadup".to_string()]);
    assert_eq!(frame_b.rows[1].tab_names, vec!["betadup".to_string()]);

    // 2. Regression (Bug 5): concurrent SWF update reorders unbound duplicate rows `[A, B]` -> `[B, A]`
    //    while lazy HUD OCR is in flight. `apply_lazy_name_slots_checked` MUST reject the stale
    //    mapping computed for the old `swf_rev` / row order so owners are never swapped!
    let mut tp = TeammatePerksState::new();
    tp.update_hud_portraits(&pair, 100, [false; 4]);
    // Duplicate HUD slots 1 and 3 with the same portrait so only nicknames can disambiguate.
    tp.hud_portraits[3] = tp.hud_portraits[1].clone();

    let mut wire_ab = {
        let mut src = TeammatePerksState::new();
        let mut a = frame_b.clone();
        a.rows[0].portrait = Some(tp.hud_portraits[1][0].clone());
        a.rows[1].portrait = Some(tp.hud_portraits[1][0].clone());
        a.rows[0].portrait_ambiguous = true;
        a.rows[1].portrait_ambiguous = true;
        src.pending_rows = a.rows;
        src.own_row = a.own_row;
        src.export_swf_perks().unwrap().1
    };
    assert!(tp.apply_swf_perks(&wire_ab, "Peer"));
    let (names_ab, _mask_ab, _taken_ab, _) = tp
        .pending_lazy_name_ocr_spec()
        .expect("duplicate rows must request lazy HUD name OCR");
    let stale_swf_rev = tp.swf_revision();
    let idx_a = names_ab.iter().position(|n| n.iter().any(|s| s == "alphadup")).unwrap();
    let idx_b = names_ab.iter().position(|n| n.iter().any(|s| s == "betadup")).unwrap();
    let mut stale_matched = [None; 4];
    stale_matched[idx_a] = Some(1);
    stale_matched[idx_b] = Some(3);

    // Concurrent SWF update arrives in reversed duplicate order `[B, A]` before lazy OCR finishes!
    wire_ab.rows.swap(idx_a, idx_b);
    assert!(tp.apply_swf_perks(&wire_ab, "Peer"));
    assert_ne!(tp.swf_revision(), stale_swf_rev, "reordered SWF update must bump swf_rev");
    assert!(
        !tp.apply_lazy_name_slots_checked(stale_matched, stale_swf_rev, &names_ab),
        "stale lazy HUD OCR result must be rejected after SWF reorder instead of swapping owners!"
    );
    assert!(tp.slots[1].is_none() && tp.slots[3].is_none(), "stale lazy result must not bind swapped slots");

    // A fresh lazy job with the updated `swf_rev` and reordered `names_ba` applies cleanly!
    let (names_ba, _, _, _) = tp.pending_lazy_name_ocr_spec().unwrap();
    let fresh_swf_rev = tp.swf_revision();
    let new_idx_a = names_ba.iter().position(|n| n.iter().any(|s| s == "alphadup")).unwrap();
    let new_idx_b = names_ba.iter().position(|n| n.iter().any(|s| s == "betadup")).unwrap();
    assert_ne!(new_idx_a, idx_a);
    let mut fresh_matched = [None; 4];
    fresh_matched[new_idx_a] = Some(1);
    fresh_matched[new_idx_b] = Some(3);
    assert!(tp.apply_lazy_name_slots_checked(fresh_matched, fresh_swf_rev, &names_ba));
    assert_eq!(
        tp.slots[1].as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
        frame_b.rows[0].tiles[0].as_ref().and_then(|t| t.catalog_id),
        "fresh lazy OCR must assign AlphaDup's exact perks to slot 1"
    );
    assert_eq!(
        tp.slots[3].as_ref().unwrap().tiles[0].as_ref().and_then(|t| t.catalog_id),
        frame_b.rows[1].tiles[0].as_ref().and_then(|t| t.catalog_id),
        "fresh lazy OCR must assign BetaDup's exact perks to slot 3"
    );
}

#[test]
fn review_regressions_red_dark_exterior_faded_zero_fp_ambiguous_empty_row_and_rescue_edges() {
    let blend_red = |src: &Frame, pct: u32, r_col: [u8; 3]| -> Frame {
        let mut f = src.clone();
        let keep = 100 - pct;
        for px in f.bgra_mut().chunks_exact_mut(4) {
            px[0] = ((u32::from(px[0]) * keep + u32::from(r_col[2]) * pct) / 100) as u8;
            px[1] = ((u32::from(px[1]) * keep + u32::from(r_col[1]) * pct) / 100) as u8;
            px[2] = ((u32::from(px[2]) * keep + u32::from(r_col[0]) * pct) / 100) as u8;
        }
        f
    };

    // 1. Bug 2 (FN): 180/180 catalog perks over realistic dark DBD exterior (`[24,24,24]` &
    //    `[15,15,18]`, dark purple `[70,35,95]` & `[82,52,100]`) under 30%–40% red tint must ALL
    //    pass `red_slot_has_diamond_border` and `resolve_strict_with_score(..., true)`.
    let manifest: serde_json::Value = serde_json::from_str(
        include_str!("../../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
    )
    .unwrap();
    let atlas = image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png"))
        .unwrap()
        .into_rgba8();
    let cols = manifest["columns"].as_u64().unwrap() as u32;
    let tsz = manifest["tile_size"].as_u64().unwrap() as u32;
    let recs = manifest["records"].as_array().unwrap();
    for (cfg_name, ext_rgb, bg_rgb, pct) in [
        ("dark_ext_24_purple_70_red30", [24u8, 24, 24], [70u8, 35, 95], 30u32),
        ("dark_ext_15_purple_82_red40", [15u8, 15, 18], [82u8, 52, 100], 40u32),
    ] {
        for (idx, rec) in recs.iter().enumerate() {
            let expected_id = rec["id"].as_str().unwrap();
            let ax = (idx as u32 % cols) * tsz;
            let ay = (idx as u32 / cols) * tsz;
            let art = image::imageops::crop_imm(&atlas, ax, ay, tsz, tsz).to_image();
            let side = 104u32;
            let half = 26i32;
            let art_sz = 43u32;
            let art_r = image::imageops::resize(&art, art_sz, art_sz, image::imageops::FilterType::Lanczos3);
            let mut raw = vec![0u8; (side * side * 4) as usize];
            let keep = 100 - pct;
            for y in 0..side as i32 {
                for x in 0..side as i32 {
                    let d = ((x - 52) as f32).abs() + ((y - 52) as f32).abs();
                    let mut rgb = if d <= half as f32 * 0.92 {
                        if d >= half as f32 * 0.78 { [22u8, 20, 22] } else { bg_rgb }
                    } else {
                        ext_rgb
                    };
                    if d <= half as f32 * 0.78 {
                        let lx = x - (52 - art_sz as i32 / 2);
                        let ly = y - (52 - art_sz as i32 / 2);
                        if lx >= 0 && ly >= 0 && lx < art_sz as i32 && ly < art_sz as i32 {
                            let [ar, ag, ab, aa] = art_r.get_pixel(lx as u32, ly as u32).0;
                            if aa > 0 {
                                for c in 0..3 {
                                    let fg = (u16::from([ar, ag, ab][c]) * 8 / 5).min(255);
                                    rgb[c] = ((fg * u16::from(aa) + u16::from(rgb[c]) * (255 - u16::from(aa))) / 255) as u8;
                                }
                            }
                        }
                    }
                    let nr = ((u32::from(rgb[0]) * keep + 255 * pct) / 100) as u8;
                    let ng = ((u32::from(rgb[1]) * keep) / 100) as u8;
                    let nb = ((u32::from(rgb[2]) * keep) / 100) as u8;
                    let off = ((y as u32 * side + x as u32) * 4) as usize;
                    raw[off..off + 4].copy_from_slice(&[nb, ng, nr, 255]);
                }
            }
            let f = Frame::from_bgra(side, side, raw);
            assert!(
                red_slot_has_diamond_border(&f, 52, 52, 26, 26),
                "{cfg_name}: real dark-exterior red perk {expected_id} must pass diamond-border check"
            );
            let tile = capture_diamond_tile(&f, 52, 52, 26).unwrap();
            let (hit, _) = crate::perk_artwork::resolve_strict_with_score(&tile, true);
            assert_eq!(
                hit.as_ref().and_then(|t| t.catalog_id),
                Some(expected_id),
                "{cfg_name}: real dark-exterior red perk {expected_id} must resolve with exact ID"
            );
        }
    }

    // 2. Bug 2 (FN): Real Tab fixtures under mid-fade + red aura (`fade65_red30`, `fade55_red35`)
    //    must recover all 112/112 real perks (including Bardic Inspiration, Fogwise, Déjà Vu, Kindred).
    let fix_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/teammate-perks");
    let place_png = |path: &std::path::Path, x: i64, y: i64| -> Frame {
        let img = image::open(path).unwrap().into_rgba8();
        let (w, h) = img.dimensions();
        if w == 1920 && h == 1080 {
            let mut bgra = img.into_raw();
            for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
            return Frame::from_bgra(w, h, bgra);
        }
        let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([22, 22, 24, 255]));
        image::imageops::replace(&mut canvas, &img, x, y);
        let mut bgra = canvas.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(1920, 1080, bgra)
    };
    let tab_fixtures = [
        ("pair02", place_png(&fix_root.join("pair02.png"), 0, 0)),
        ("dec1-coal", place_png(&fix_root.join("dec1-coal-tab.png"), 583, 178)),
        ("dec1-midwich", place_png(&fix_root.join("dec1-midwich-tab.png"), 583, 178)),
        ("eyrie-bright", place_png(&fix_root.join("eyrie-bright-tab.png"), 565, 165)),
        ("ormond", place_png(&fix_root.join("ormond-tab.png"), 565, 165)),
        ("wreckers", place_png(&fix_root.join("wreckers-tab.png"), 583, 178)),
        ("dup10_3", place_png(&fix_root.join("10_3_duplicate_portraits_tab.png"), 0, 0)),
    ];
    for (tag, pct, fade_pct) in [("fade65_red30", 30u32, 65u32), ("fade55_red35", 35, 55)] {
        for (name, frame) in &tab_fixtures {
            let mut rf = frame.clone();
            for px in rf.bgra_mut().chunks_exact_mut(4) {
                px[0] = ((u32::from(px[0]) * fade_pct + 20 * (100 - fade_pct)) / 100) as u8;
                px[1] = ((u32::from(px[1]) * fade_pct + 20 * (100 - fade_pct)) / 100) as u8;
                px[2] = ((u32::from(px[2]) * fade_pct + 20 * (100 - fade_pct)) / 100) as u8;
            }
            let rf = blend_red(&rf, pct, [255, 0, 0]);
            for ri in 0..4usize {
                for pi in 0..4usize {
                    let gx = TAB_PERK_X[pi] as i32;
                    let gy = TAB_ROWS_Y[ri] as i32;
                    let clean_t = capture_diamond_tile(frame, gx, gy, 26).unwrap();
                    let Some(exp_id) = crate::perk_artwork::resolve(&clean_t).and_then(|t| t.catalog_id) else {
                        continue;
                    };
                    assert!(
                        red_slot_has_diamond_border(&rf, gx, gy, 26, 26),
                        "{tag} {name} r{ri}p{pi} ({exp_id}) must pass diamond border"
                    );
                    let rt = capture_diamond_tile(&rf, gx, gy, 26).unwrap();
                    let (hit, _) = crate::perk_artwork::resolve_strict_with_score(&rt, true);
                    assert_eq!(
                        hit.as_ref().and_then(|t| t.catalog_id),
                        Some(exp_id),
                        "{tag} {name} r{ri}p{pi} ({exp_id}) must pass red strict resolve ({:?})",
                        crate::perk_artwork::match_full_details(&rt)
                    );
                }
            }
        }
    }

    // 3. Bug 2 (FP): Dense scan of Borgo & non-scoreboard fixtures under red30 must have ZERO FPs!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (rel, stride) in [
        ("pablo/patch2026-pentimento-redmap.jpg", 24i32),
        ("pablo/patch103-cursed-and-broken.jpg", 32),
        ("pablo/cursed-and-other-statuses.png", 32),
        ("1v1/killer-idle.png", 32),
        ("teammate-perks/judgment-hud-exits.png", 32),
        ("teammate-perks/10_3_duplicate_portraits_hud.png", 32),
    ] {
        let im = image::open(root.join(rel)).unwrap().into_rgba8();
        let (w, h) = im.dimensions();
        let mut bgra = im.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        let f = blend_red(&Frame::from_bgra(w, h, bgra), 30, [255, 0, 0]);
        for half in [26i32, 17] {
            let mut y = 34i32;
            while y + 34 < h as i32 {
                let mut x = 34i32;
                while x + 34 < w as i32 {
                    if classify_locked_slot(&f, x, y, half, half) == LockedSlotKind::RedContaminated
                        && red_slot_has_diamond_border(&f, x, y, half, half)
                    {
                        if let Some(tile) = capture_diamond_tile(&f, x, y, half) {
                            let (hit, _) = crate::perk_artwork::resolve_strict_with_score(&tile, true);
                            assert!(
                                hit.is_none(),
                                "red30 scenery FP on {rel} half={half} at ({x},{y}): {:?} ({:?})",
                                hit.as_ref().and_then(|t| t.catalog_id),
                                crate::perk_artwork::match_full_details(&tile)
                            );
                        }
                    }
                    x += stride;
                }
                y += stride;
            }
        }
    }

    // 4. Bug 3: When another masked row has empty `tab_names`, a partial prefix `"Player"` (0.75)
    //    must NOT short-circuit the primary HUD band; probing alternate band resolves row 0!
    {
        let hud = Frame::from_bgra(1920, 1080, vec![32u8; 1920 * 1080 * 4]);
        let tab_names = vec![
            vec!["player01".to_string()],
            vec![],
            vec!["other".to_string()],
        ];
        let row_mask = [true, true, false, false];
        let calls = std::cell::Cell::new(0usize);
        let hud_names = read_hud_slot_names_range_with_reader(
            &hud, 100, 1u8 << 2, &[], 1, (&tab_names, row_mask),
            |region| {
                calls.set(calls.get() + 1);
                let is_slot1 = region.origin_y < 600;
                if region.height == 23 {
                    vec!["Player".to_string()]
                } else if is_slot1 {
                    vec!["Player01".to_string()]
                } else {
                    vec!["Player02".to_string()]
                }
            },
        );
        assert_eq!(calls.get(), 4, "partial primary match with an unnamed masked row must probe alternate band");
        assert_eq!(
            match_tab_names_to_hud_slots_n(&tab_names, &hud_names, row_mask, 1),
            [Some(1), None, None, None],
            "alternate band must resolve Player01 to slot 1 even when row 1 had empty Tab OCR"
        );
    }

    // 5. Bug 4 edge cases: garbled Frame B, poisoned fading prefix, unrelated degraded row 2.
    let pair = sample("pair02");
    let base = analyze_tab_for_overlay(&pair, 100);
    let shared_p = base.rows[0].portrait.clone().unwrap();
    // 5a: Garbled non-empty Frame B with retry_unbound=true (used unconditionally by rescue_missing_names_from)
    {
        let mut fa = base.clone();
        fa.rows[1].portrait = Some(shared_p.clone());
        fa.rows[0].portrait_ambiguous = true;
        fa.rows[1].portrait_ambiguous = true;
        fa.rows[0].tab_names = vec!["alphadup".into()];
        fa.rows[1].tab_names = vec!["betadup".into()];
        let mut fb = fa.clone();
        fb.rows[0].tab_names = vec!["alxx".into()];
        fb.rows[1].tab_names = vec!["bexx".into()];
        assert!(fb.rescue_tab_names_from_with_reader(&fa, [true, true, false, false], true, |_| vec![]));
        assert!(fb.rows[0].tab_names.contains(&"alphadup".to_string()));
        assert!(fb.rows[1].tab_names.contains(&"betadup".to_string()));
    }
    // 5b: Poisoned fading prefix `"longplayername"` is replaced when Frame A provides `"longplayername01"`
    {
        let mut fa = base.clone();
        fa.rows[1].portrait = Some(shared_p.clone());
        fa.rows[0].portrait_ambiguous = true;
        fa.rows[1].portrait_ambiguous = true;
        fa.rows[0].tab_names = vec!["longplayername01".into()];
        fa.rows[1].tab_names = vec!["longplayername02".into()];
        let mut fb = fa.clone();
        fb.rows[0].tab_names = vec!["longplayername".into()];
        fb.rows[1].tab_names.clear();
        assert!(fb.rescue_tab_names_from_with_reader(&fa, [true, true, false, false], true, |_| vec![]));
        assert_eq!(fb.rows[0].tab_names, vec!["longplayername01".to_string()]);
        assert_eq!(fb.rows[1].tab_names, vec!["longplayername02".to_string()]);
        let tab_names: Vec<Vec<String>> = fb.rows.iter().map(|r| r.tab_names.clone()).collect();
        let hud_names = vec![
            vec![("longplayername01".to_string(), false)],
            vec![],
            vec![("longplayername02".to_string(), false)],
        ];
        assert_eq!(
            match_tab_names_to_hud_slots_n(&tab_names, &hud_names, [true, true, false, false], 1),
            [Some(1), Some(3), None, None]
        );
    }
    // 5c: Unrelated degraded row 2 must NOT block per-row rescue of identical-build duplicate rows 0 & 1
    {
        let mut fa = base.clone();
        fa.rows[1].portrait = Some(shared_p.clone());
        fa.rows[1].tiles = fa.rows[0].tiles.clone();
        fa.rows[0].portrait_ambiguous = true;
        fa.rows[1].portrait_ambiguous = true;
        fa.rows[0].tab_names = vec!["alphadup".into()];
        fa.rows[1].tab_names = vec!["betadup".into()];
        let mut fb = fa.clone();
        fb.rows[0].tab_names.clear();
        fb.rows[1].tab_names.clear();
        fb.rows[2].portrait = Some(shared_p);
        assert!(fb.rescue_tab_names_from_with_reader(&fa, [true, true, false, false], true, |_| vec![]));
        assert_eq!(fb.rows[0].tab_names, vec!["alphadup".to_string()]);
        assert_eq!(fb.rows[1].tab_names, vec!["betadup".to_string()]);
    }

    // 6. Bug 7 multi-pass OCR: when an unambiguous ping line is present (`Alex 12 mc 44 ms`),
    //    do not retain a speculative `"alex"` strip from an earlier pingless `"Alex 12 mc"` line,
    //    while `["Alex 12 mc", "44 ms"]` (separate ping line) still keeps both candidates!
    assert_eq!(
        extract_tab_names_from_lines(&["Alex 12 mc".to_string(), "Alex 12 mc 44 ms".to_string()]),
        vec!["alex12mc".to_string()]
    );
    let split_ping = extract_tab_names_from_lines(&["Alex 12 mc".to_string(), "44 ms".to_string()]);
    assert!(split_ping.contains(&"alex".to_string()) && split_ping.contains(&"alex12mc".to_string()));

    // 7. Bug 5: flipping `pending_rows_allow_slot0` via an identical-metadata 3-row SWF payload
    //    must bump `swf_revision()` so any in-flight 3-row local lazy HUD job invalidates cleanly.
    let mut tp_s0 = TeammatePerksState::new();
    let mut ana3 = base;
    ana3.own_row = None;
    tp_s0.apply_tab_analysis(ana3);
    let (_, wire3) = tp_s0.export_swf_perks().unwrap();
    assert_eq!(wire3.rows.len(), 3);
    assert!(!tp_s0.pending_rows_allow_slot0);
    let rev_before = tp_s0.swf_revision();
    assert!(tp_s0.apply_swf_perks(&wire3, "Peer"));
    assert!(tp_s0.pending_rows_allow_slot0);
    assert_ne!(
        tp_s0.swf_revision(),
        rev_before,
        "flipping pending_rows_allow_slot0 must bump swf_revision"
    );
}
