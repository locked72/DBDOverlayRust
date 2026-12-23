use super::*;
use super::controller::{
    should_abort_purchase_wait, BloodwebPhase, ClickErrorAction, ControllerSession, LevelTransition,
};
use std::sync::mpsc::channel;

#[test]
fn cursor_rests_at_the_right_edge_of_the_game_client() {
    for (x, y, width, height) in [(0, 0, 1920, 1080), (-2560, 120, 2560, 1440), (100, 50, 800, 600)] {
        let window = WindowRect { hwnd: 0, pid: 0, x, y, width, height };
        let (rest_x, rest_y) = bloodweb_cursor_rest(window);
        assert!((3..=12).contains(&(x + width - rest_x)));
        assert_eq!(rest_y, y + height / 2);
    }
}

#[test]
fn center_confirmation_rejects_a_changed_priority_even_if_node_count_is_unchanged() {
    let mut cfg = Config::default();
    cfg.bw_role = "survivor".into();
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["marked".into()]);
    let target = BwNode {
        id: 1, x: 180, y: 160, radius: 28, ring: 1, state: BwNodeState::Available,
        icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: "blue".into(),
        is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
    };
    let first = BwScanSummary {
        center: Some((100, 120, 40)), nodes: vec![target], edges: vec![],
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut second = first.clone();
    second.nodes[0].x += 3;
    assert!(same_bloodweb_nodes(&first, &second));
    assert!(!is_preferred_target(&second.nodes[0], &cfg));
    second.nodes[0].icon_id = Some("marked".into());
    assert!(is_preferred_target(&second.nodes[0], &cfg));
    assert!(!same_bloodweb_nodes(&first, &second));
}

#[test]
fn restart_waits_for_stopping_worker_and_keeps_its_cancel_flag_set() {
    let mut controller = BloodwebController::new();
    let old_stop = Arc::clone(&controller.stop_flag);
    let old_status = Arc::clone(&controller.status);
    let (finish, wait) = channel();
    controller.worker = Some(std::thread::spawn(move || {
        wait.recv().unwrap();
        assert!(old_stop.load(Ordering::Acquire));
        old_status.lock_or_recover().status_text = "old worker finished".into();
    }));
    controller.stop("first stop");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    controller.start(Arc::new(Config::default), Arc::new(IconCatalog::load(root)), Arc::new(BloodwebDetector::load(root)));
    assert!(controller.is_running());
    controller.stop("second stop");
    finish.send(()).unwrap();
    controller.worker.take().unwrap().join().unwrap();
    assert_eq!(controller.status.lock_or_recover().status_text, "second stop");
}

#[test]
fn purchase_requires_a_visible_purchased_ring() {
    let target = BwNode {
        id: 1, x: 32, y: 32, radius: 10, ring: 1, state: BwNodeState::Available,
        icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: String::new(),
        is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
    };
    assert!(!BloodwebDetector::purchase_confirmed(&Frame::empty(), &target));
    let mut frame = Frame::from_bgra(64, 64, vec![0; 64 * 64 * 4]);
    assert!(!BloodwebDetector::purchase_confirmed(&frame, &target));
    let raw = frame.bgra_mut();
    for y in 0..64_i32 {
        for x in 0..64_i32 {
            let d = ((x - target.x).pow(2) + (y - target.y).pow(2)) as f32;
            if (81.0..=121.0).contains(&d) {
                raw[((y * 64 + x) * 4 + 2) as usize] = 220;
            }
        }
    }
    assert!(BloodwebDetector::purchase_confirmed(&frame, &target));
}

#[test]
fn reshade_vibrant_gold_ring_and_4k_ridge_support() {
    // Test BOTH small 720p/70%-scale radius (r=22) and large 4K radius (r=76) with high-saturation ReShade gold!
    for r in [22i32, 36, 76] {
        let side = (r * 4) as u32;
        let cx = (side / 2) as i32;
        let cy = (side / 2) as i32;
        let mut bgra = vec![24u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dist = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
                let band = (r as f32 * 0.045).max(1.5);
                if (dist - r as f32).abs() <= band {
                    // Vibrant ReShade gold: BGR=(20, 185, 228) -> HSV S≈233 (> old 180 cap!), H≈23, V=228
                    let idx = ((y as u32 * side + x as u32) * 4) as usize;
                    bgra[idx] = 20;
                    bgra[idx + 1] = 185;
                    bgra[idx + 2] = 228;
                    bgra[idx + 3] = 255;
                }
            }
        }
        let frame = Frame::from_bgra(side, side, bgra);
        let (red, gold) = BloodwebDetector::ring_fractions(&frame, cx, cy, r);
        assert_eq!(
            node_ring_state(red, gold),
            BwNodeState::Available,
            "ReShade vibrant gold ring must confirm as Available at r={r} (red={red:.2}, gold={gold:.2})"
        );
    }
}

#[test]
fn yellow_rarity_is_compatible_with_green_and_brown_catalog_and_near_cursor_tolerates_dpi() {
    assert!(rarities_compatible("yellow", "green"));
    assert!(rarities_compatible("yellow", "brown"));
    assert!(rarities_compatible("purple", "purple"));
    assert!(!rarities_compatible("purple", "green"));

    assert!(near_cursor(Some((102, 198)), (100, 200), 6));
    assert!(!near_cursor(Some((112, 200)), (100, 200), 6));
    assert!(!near_cursor(None, (100, 200), 6));
}

#[test]
fn purchase_ring_complete_rejects_partial_hold_arc_and_accepts_full_ring() {
    let side = 160u32;
    let cx = 80i32;
    let cy = 80i32;
    let r = 34i32;

    // 1. Simulate DBD's 62.5% clockwise hold-progress arc (225 deg crimson + 135 deg remaining gold).
    let mut bgra = vec![22u8; (side * side * 4) as usize];
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            let dx = (x - cx) as f32;
            let dy = (y - cy) as f32;
            let dist = (dx * dx + dy * dy).sqrt();
            if (dist - r as f32).abs() <= 2.2 {
                let ang = dy.atan2(dx).rem_euclid(std::f32::consts::TAU);
                let idx = ((y as u32 * side + x as u32) * 4) as usize;
                if ang <= std::f32::consts::TAU * 0.625 {
                    // Crimson progress arc
                    bgra[idx] = 16;
                    bgra[idx + 1] = 20;
                    bgra[idx + 2] = 220;
                } else {
                    // Remaining unpurchased gold arc
                    bgra[idx] = 25;
                    bgra[idx + 1] = 185;
                    bgra[idx + 2] = 228;
                }
                bgra[idx + 3] = 255;
            }
        }
    }
    let partial = Frame::from_bgra(side, side, bgra);
    assert!(
        !BloodwebDetector::purchase_ring_complete_roi(&partial, cx, cy, r),
        "62.5% red hold-progress arc must NEVER trigger mid-hold early LMB release"
    );

    // 2. Complete 360-degree crimson ring -> MUST confirm immediately!
    let mut full_bgra = vec![22u8; (side * side * 4) as usize];
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            let dist = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            if (dist - r as f32).abs() <= 2.2 {
                let idx = ((y as u32 * side + x as u32) * 4) as usize;
                full_bgra[idx] = 16;
                full_bgra[idx + 1] = 20;
                full_bgra[idx + 2] = 220;
                full_bgra[idx + 3] = 255;
            }
        }
    }
    let complete = Frame::from_bgra(side, side, full_bgra);
    assert!(
        BloodwebDetector::purchase_ring_complete_roi(&complete, cx, cy, r),
        "complete 360-degree crimson ring must confirm"
    );
}

#[test]
fn outlined_badge_detects_tier1_perk_addon_and_rejects_bright_background() {
    let side = 180u32;
    let cx = 90i32;
    let cy = 90i32;
    let base_r = 40i32;
    let paint_px = |buf: &mut [u8], col: i32, row: i32, bgr: (u8, u8, u8)| {
        let px = (cx + col + 6) as u32;
        let py = (cy + row - 35) as u32;
        let idx = ((py * side + px) * 4) as usize;
        buf[idx] = bgr.0;
        buf[idx + 1] = bgr.1;
        buf[idx + 2] = bgr.2;
        buf[idx + 3] = 255;
    };

    // Case A: Tier-I single vertical tick on dark backing -> NodeBadge::PerkTier
    let mut tier1 = vec![16u8; (side * side * 4) as usize];
    for r in 9..=18 {
        for c in 11..=13 {
            paint_px(&mut tier1, c, r, (240, 240, 240));
        }
    }
    assert_eq!(
        outlined_node_badge(&Frame::from_bgra(side, side, tier1), cx, cy, base_r),
        NodeBadge::PerkTier,
        "Tier-I single vertical tick must be detected as PerkTier"
    );

    // Case B: Tier-II two vertical ticks -> NodeBadge::PerkTier
    let mut tier2 = vec![16u8; (side * side * 4) as usize];
    for r in 9..=18 {
        for c in [8, 9, 10, 14, 15, 16] {
            paint_px(&mut tier2, c, r, (240, 240, 240));
        }
    }
    assert_eq!(
        outlined_node_badge(&Frame::from_bgra(side, side, tier2), cx, cy, base_r),
        NodeBadge::PerkTier
    );

    // Case C: Bright lobby background behind an Offering -> MUST be NodeBadge::None
    let bright = vec![215u8; (side * side * 4) as usize];
    assert_eq!(
        outlined_node_badge(&Frame::from_bgra(side, side, bright), cx, cy, base_r),
        NodeBadge::None,
        "bright lobby background must never falsely trigger AddOn badge"
    );

    // Case D: Valid Add-on '+' badge on dark backing -> NodeBadge::AddOn
    let mut addon = vec![16u8; (side * side * 4) as usize];
    for r in 9..=20 {
        for c in 11..=14 {
            paint_px(&mut addon, c, r, (240, 240, 240));
        }
    }
    for r in 13..=16 {
        for c in 7..=18 {
            paint_px(&mut addon, c, r, (240, 240, 240));
        }
    }
    assert_eq!(
        outlined_node_badge(&Frame::from_bgra(side, side, addon), cx, cy, base_r),
        NodeBadge::AddOn
    );
}

#[test]
fn reshade_dark_brown_tile_is_not_classified_as_event() {
    let make_node = |bg_bgr: (u8, u8, u8)| -> Frame {
        let side = 120u32;
        let cx = 60i32;
        let cy = 60i32;
        let mut bgra = vec![0u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let idx = ((y as u32 * side + x as u32) * 4) as usize;
                let on_cross = ((x - cx).abs() <= 3 && (y - cy).abs() <= 14)
                    || ((y - cy).abs() <= 3 && (x - cx).abs() <= 14);
                let (b, g, r) = if on_cross { (245, 245, 245) } else { bg_bgr };
                bgra[idx] = b;
                bgra[idx + 1] = g;
                bgra[idx + 2] = r;
                bgra[idx + 3] = 255;
            }
        }
        Frame::from_bgra(side, side, bgra)
    };

    // ReShade-saturated dark brown common tile (H≈16, S≈201, V=85 < 105 floor)
    let dark_brown = make_node((18, 52, 85));
    let (_, _, _, _, rar_b, ev_b) = extract_node_glyph(&dark_brown, 60, 60, 34, 0.74)
        .expect("extracts brown glyph");
    assert!(!ev_b, "dark brown tile under ReShade must NOT classify as is_event");
    assert_eq!(rar_b, "brown");

    // Bright orange-gold Event tile (H≈17, S≈229, V=195 >= 105)
    let bright_event = make_node((20, 118, 195));
    let (_, _, _, _, rar_e, ev_e) = extract_node_glyph(&bright_event, 60, 60, 34, 0.74)
        .expect("extracts event glyph");
    assert!(ev_e, "bright orange event tile must classify as is_event");
    assert_eq!(rar_e, "event");
}

#[test]
fn weighted_dijkstra_prefers_cheap_equal_hop_path_unlinked_and_perk_rarity_order() {
    let mk_node = |id, x, y, state, rarity: &str, icon: Option<&str>, is_perk, is_event| BwNode {
        id, x, y, radius: 34, ring: 1, state,
        icon_id: icon.map(str::to_string),
        icon_name: icon.unwrap_or("").to_string(),
        icon_score: if icon.is_some() { 0.95 } else { 0.0 },
        rarity: rarity.to_string(),
        is_perk, is_event,
        gold_score: if state == BwNodeState::Available { 1.0 } else { 0.0 },
        red_score: if matches!(state, BwNodeState::Center | BwNodeState::Purchased) { 1.0 } else { 0.0 },
    };

    // 1. Equal 2-hop diamond: Center(0) -> Pink(1) -> Priority(3) vs Center(0) -> Brown(2) -> Priority(3)
    let scan_diamond = BwScanSummary {
        center: Some((500, 500, 40)),
        nodes: vec![
            mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
            mk_node(1, 400, 400, BwNodeState::Available, "pink", None, false, false),
            mk_node(2, 600, 400, BwNodeState::Available, "brown", None, false, false),
            mk_node(3, 500, 280, BwNodeState::Locked, "purple", Some("target_item"), false, false),
        ],
        edges: vec![(0, 1), (0, 2), (1, 3), (2, 3)],
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut cfg = Config::default();
    cfg.bw_role = "survivor".into();
    cfg.bw_priority_mode = 0;
    cfg.bw_use_center_node = false;
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["target_item".into()]);
    let (step, route, _) = choose_next_node(&scan_diamond, &cfg, &HashSet::new()).unwrap();
    assert_eq!(step, 2, "weighted Dijkstra must prefer cheaper Brown intermediate over Pink on equal hops");
    assert_eq!(route, vec![0, 2, 3]);

    // 2. Unlinked Available event node (no edge to 0) must beat a 2-hop Locked event node!
    let scan_unlinked = BwScanSummary {
        center: Some((500, 500, 40)),
        nodes: vec![
            mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
            mk_node(1, 400, 400, BwNodeState::Available, "brown", None, false, false),
            mk_node(2, 320, 300, BwNodeState::Locked, "event", None, false, true),
            mk_node(3, 620, 400, BwNodeState::Available, "event", None, false, true),
        ],
        edges: vec![(0, 1), (1, 2)], // node 3 is directly Available but its edge to 0 was occluded
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut cfg_ev = Config::default();
    cfg_ev.bw_role = "survivor".into();
    cfg_ev.bw_prefer_events = true;
    cfg_ev.bw_prefer_any_perk = false;
    cfg_ev.bw_use_center_node = false;
    let (ev_step, _, _) = choose_next_node(&scan_unlinked, &cfg_ev, &HashSet::new()).unwrap();
    assert_eq!(ev_step, 3, "directly Available unlinked event node must beat a 2-hop Locked event node");

    // 3. Fallback `bw_rarity_order` with "perk" first must select an Available perk node!
    let scan_perk_fb = BwScanSummary {
        center: Some((500, 500, 40)),
        nodes: vec![
            mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
            mk_node(1, 400, 400, BwNodeState::Available, "brown", None, false, false),
            mk_node(2, 600, 400, BwNodeState::Available, "purple", None, true, false),
        ],
        edges: vec![(0, 1), (0, 2)],
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut cfg_fb = Config::default();
    cfg_fb.bw_role = "survivor".into();
    cfg_fb.bw_priority_mode = 0;
    cfg_fb.bw_use_center_node = false;
    cfg_fb.bw_prefer_any_perk = false;
    cfg_fb.bw_prefer_events = false;
    cfg_fb.bw_rarity_order = vec!["perk".into(), "brown".into(), "purple".into()];
    let (fb_step, _, _) = choose_next_node(&scan_perk_fb, &cfg_fb, &HashSet::new()).unwrap();
    assert_eq!(fb_step, 2, "bw_rarity_order containing 'perk' must select the Available perk node");
}

#[test]
fn center_autobuy_safe_match_ignores_filler_flicker_and_unidentified_nodes_but_rejects_priority_change() {
    let mut cfg = Config::default();
    cfg.bw_role = "survivor".into();
    cfg.bw_prefer_events = true;
    cfg.bw_prefer_any_perk = false;
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["marked".into()]);

    let filler = BwNode {
        id: 1, x: 180, y: 160, radius: 28, ring: 1, state: BwNodeState::Available,
        icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: "brown".into(),
        is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
    };
    let mut first = BwScanSummary {
        center: Some((100, 120, 40)), nodes: vec![filler], edges: vec![],
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut center = first.nodes[0].clone();
    center.id = 0;
    center.x = 100;
    center.y = 120;
    center.state = BwNodeState::Center;
    first.nodes.push(center);

    // Unidentified non-priority items (e.g. Mystery Box / dark Ring-3 item) and filler icon flicker
    // across the 0.72 threshold MUST NOT stall or stop AutoBloodWeb Center Auto-Buy!
    assert!(center_autobuy_safe_match(&first, &first, &cfg));
    let mut flicker = first.clone();
    flicker.nodes[0].icon_id = Some("bandages".into());
    assert!(center_autobuy_safe_match(&first, &flicker, &cfg));
    let mut other = flicker.clone();
    other.nodes[0].icon_id = Some("toolbox".into());
    assert!(center_autobuy_safe_match(&other, &flicker, &cfg));
    let first = flicker;
    assert!(center_autobuy_safe_match(&first, &first, &cfg));

    // Priority item appearing on second scan MUST block Center Auto-Buy
    let mut prio = first.clone();
    prio.nodes[0].icon_id = Some("marked".into());
    assert!(!center_autobuy_safe_match(&first, &prio, &cfg));
    assert!(!center_autobuy_safe_match(&prio, &first, &cfg));

    // Event flag appearing when bw_prefer_events=true MUST block Center Auto-Buy
    let mut ev = first.clone();
    ev.nodes[0].is_event = true;
    assert!(!center_autobuy_safe_match(&first, &ev, &cfg));

    // Node state change MUST block Center Auto-Buy
    let mut st = first.clone();
    st.nodes[0].state = BwNodeState::Locked;
    assert!(!center_autobuy_safe_match(&first, &st, &cfg));
}

#[test]
fn refresh_cached_web_states_updates_purchases_and_prunes_entity_nodes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
    let mut img = image::open(path).unwrap().into_rgba8();
    let (w, h) = img.dimensions();
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    let mut frame = Frame::from_bgra(w, h, img.into_raw());
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);

    let (initial, layout) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, 100);
    assert!(initial.center.is_some());
    let avail_node = initial.nodes.iter().find(|n| n.state == BwNodeState::Available).unwrap().clone();
    let locked_node = initial.nodes.iter().find(|n| n.state == BwNodeState::Locked).unwrap().clone();

    // 1. Paint one Available node as Purchased (crimson ring) and one Locked node as Entity-consumed (thick pitch-black rim)
    {
        let raw = frame.bgra_mut();
        for y in (avail_node.y - 46).max(0)..=(avail_node.y + 46).min(h as i32 - 1) {
            for x in (avail_node.x - 46).max(0)..=(avail_node.x + 46).min(w as i32 - 1) {
                let d = (((x - avail_node.x).pow(2) + (y - avail_node.y).pow(2)) as f32).sqrt();
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                if (d - avail_node.radius as f32).abs() <= 4.0 {
                    raw[idx] = 16;
                    raw[idx + 1] = 18;
                    raw[idx + 2] = 220;
                }
            }
        }
        for y in (locked_node.y - 48).max(0)..=(locked_node.y + 48).min(h as i32 - 1) {
            for x in (locked_node.x - 48).max(0)..=(locked_node.x + 48).min(w as i32 - 1) {
                let d = (((x - locked_node.x).pow(2) + (y - locked_node.y).pow(2)) as f32).sqrt();
                if d >= locked_node.radius as f32 * 0.78 && d <= locked_node.radius as f32 * 1.15 {
                    let idx = ((y as u32 * w + x as u32) * 4) as usize;
                    raw[idx] = 6;
                    raw[idx + 1] = 6;
                    raw[idx + 2] = 6;
                }
            }
        }
    }

    let refreshed = detector
        .refresh_cached_web_states(&frame, &initial, layout, 100)
        .expect("cached level refresh succeeds while center & available nodes remain");
    let after_avail = refreshed.nodes.iter().find(|n| (n.x - avail_node.x).abs() <= 4 && (n.y - avail_node.y).abs() <= 4)
        .expect("purchased node stays in graph");
    assert_eq!(after_avail.state, BwNodeState::Purchased, "newly purchased node must transition to Purchased");
    assert!(
        !refreshed.nodes.iter().any(|n| (n.x - locked_node.x).abs() <= 4 && (n.y - locked_node.y).abs() <= 4),
        "Entity-consumed thick-black-rim node must be pruned from cached web"
    );
    assert_eq!(refreshed.nodes.len(), initial.nodes.len() - 1);

    // 2. Wiping center emblem forces full rescan (returns None)
    let (cx, cy, cr) = initial.center.unwrap();
    {
        let raw = frame.bgra_mut();
        for y in (cy - cr).max(0)..=(cy + cr).min(h as i32 - 1) {
            for x in (cx - cr).max(0)..=(cx + cr).min(w as i32 - 1) {
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                raw[idx] = 10;
                raw[idx + 1] = 10;
                raw[idx + 2] = 10;
            }
        }
    }
    assert!(
        detector.refresh_cached_web_states(&frame, &initial, layout, 100).is_none(),
        "missing center must invalidate level cache and trigger full rescan"
    );
}

#[test]
fn non_100_ui_scale_killer_catalog_and_4k_prestige_confirm() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);

    // 1. 80% UI scale Bloodweb inside a 1920x1080 frame
    let path14 = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
    let mut img14 = image::open(path14).unwrap().into_rgba8();
    let (w14, h14) = img14.dimensions();
    for p in img14.pixels_mut() {
        p.0.swap(0, 2);
    }
    let f1080 = Frame::from_bgra(w14, h14, img14.into_raw());
    let sw = (w14 as f32 * 0.80).round() as u32;
    let sh = (h14 as f32 * 0.80).round() as u32;
    let shrunk = resize_bgra(&f1080, sw, sh);
    let mut canvas = vec![14u8; (w14 * h14 * 4) as usize];
    // Anchor scaled Bloodweb around the normal 1080p pane center (680, 530)
    let ox = 680 - (680.0 * 0.80f32).round() as i32;
    let oy = 530 - (530.0 * 0.80f32).round() as i32;
    for y in 0..sh {
        let dy = y as i32 + oy;
        if dy < 0 || dy >= h14 as i32 { continue; }
        for x in 0..sw {
            let dx = x as i32 + ox;
            if dx < 0 || dx >= w14 as i32 { continue; }
            let (b, g, r) = shrunk.pixel_bgr(x, y);
            let idx = ((dy as u32 * w14 + dx as u32) * 4) as usize;
            canvas[idx] = b;
            canvas[idx + 1] = g;
            canvas[idx + 2] = r;
            canvas[idx + 3] = 255;
        }
    }
    let frame_80 = Frame::from_bgra(w14, h14, canvas);
    let scan_80 = detector.scan_with_ui_scale(&frame_80, &catalog, "survivor", "", None, 80);
    let (cx80, cy80, r80) = scan_80.center.expect("must detect Bloodweb center at 80% UI scale");
    assert!((cx80 - 680).abs() <= 10 && (cy80 - 530).abs() <= 10, "80% center ({cx80},{cy80})");
    assert!((28..=36).contains(&r80), "80% center radius should be ~32, got {r80}");
    assert!(scan_80.nodes.len() >= 9, "80% UI scale scan should detect nodes, got {}", scan_80.nodes.len());
    assert!(scan_80.nodes.iter().any(|n| n.state == BwNodeState::Available), "80% UI scale must detect Available nodes");

    // 2. Killer Bloodweb catalog + scan path (verifies Killer add-ons & offerings pipeline)
    assert!(!catalog.killers.is_empty());
    let killer = catalog.killers.iter()
        .find(|k| k.to_lowercase().contains("blight"))
        .cloned()
        .unwrap_or_else(|| catalog.killers[0].clone());
    let killer_feats = catalog.prepare_features("killer", &killer);
    assert!(killer_feats.len() >= 25, "killer catalog for {killer} should have add-ons + offerings, got {}", killer_feats.len());
    let killer_scan = detector.scan(&f1080, &catalog, "killer", &killer, None);
    assert!(killer_scan.center.is_some() && killer_scan.nodes.len() >= 10);

    // 3. 4K (3840x2160) Prestige confirmation via confirm_prestige_normalized
    let path_p = root.join("tests/fixtures/bloodweb/native_ready.png");
    let mut img_p = image::open(path_p).unwrap().into_rgba8();
    let (wp, hp) = img_p.dimensions();
    for p in img_p.pixels_mut() {
        p.0.swap(0, 2);
    }
    let frame_p_1080 = Frame::from_bgra(wp, hp, img_p.into_raw());
    let frame_p_4k = resize_bgra(&frame_p_1080, 3840, 2160);
    let scan_4k = detector.scan(&frame_p_4k, &catalog, "survivor", "", None);
    let c4k = scan_4k.center.expect("must detect 4K Prestige center");
    assert_eq!(scan_4k.nodes.first().map(|n| n.state), Some(BwNodeState::Prestige));
    assert!(
        detector.confirm_prestige_normalized(&frame_p_4k, c4k),
        "confirm_prestige_normalized must confirm 4K Prestige center"
    );
    let blank_4k = Frame::from_bgra(3840, 2160, vec![12u8; 3840 * 2160 * 4]);
    assert!(!detector.confirm_prestige_normalized(&blank_4k, c4k));
}

#[test]
fn pyramid_missing_center_scan_is_fast_and_settle_ignores_filler_flicker() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);

    // 1. Missing-center 1080p frame (level-up animation / non-Bloodweb lobby):
    //    With 2x coarse-to-fine pyramid + integral image + 8-lane NCC, scanning ALL 34 templates
    //    must take milliseconds instead of 8-10 seconds!
    let mut raw = vec![0u8; 1920 * 1080 * 4];
    for (i, px) in raw.chunks_exact_mut(4).enumerate() {
        let v = ((i * 37) % 180) as u8;
        px[0] = v;
        px[1] = v.wrapping_add(11);
        px[2] = v.wrapping_add(23);
        px[3] = 255;
    }
    let noisy_1080 = Frame::from_bgra(1920, 1080, raw);
    let t0 = Instant::now();
    let miss = detector.scan(&noisy_1080, &catalog, "survivor", "", None);
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(miss.center.is_none());
    let max_ms = if cfg!(debug_assertions) { 3000 } else { 1200 };
    assert!(
        elapsed_ms <= max_ms,
        "missing-center 1080p scan took {elapsed_ms}ms (limit {max_ms}ms)"
    );

    // 2. `new_level_settled_match` ignores irrelevant filler flicker while rejecting priority changes!
    let mut cfg = Config::default();
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["prio_cake".into()]);
    let mk_node = |id, x, y, icon_id: Option<&str>| BwNode {
        id,
        x,
        y,
        radius: 34,
        ring: 1,
        state: BwNodeState::Available,
        icon_id: icon_id.map(str::to_string),
        icon_name: String::new(),
        icon_score: 0.8,
        rarity: "brown".into(),
        is_event: false,
        is_perk: false,
        gold_score: 1.0,
        red_score: 0.0,
    };
    let a = BwScanSummary {
        center: Some((680, 530, 40)),
        nodes: vec![mk_node(0, 680, 530, None), mk_node(1, 780, 530, Some("filler_a"))],
        edges: vec![(0, 1)],
        chosen_id: None,
        route: Vec::new(),
        reason: String::new(),
    };
    let mut b_filler_flicker = a.clone();
    b_filler_flicker.nodes[1].icon_id = None;
    assert!(
        new_level_settled_match(&a, &b_filler_flicker, &cfg),
        "irrelevant filler icon flicker must not stall new-level settlement"
    );
    let mut b_prio_changed = a.clone();
    b_prio_changed.nodes[1].icon_id = Some("prio_cake".into());
    assert!(
        !new_level_settled_match(&a, &b_prio_changed, &cfg),
        "priority item appearing must require another settle frame"
    );
}

#[test]
fn catalog_glyph_extraction_covers_all_items_and_level45_chroma_suppressed_nodes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = IconCatalog::load(root);
    let detector = BloodwebDetector::load(root);

    // 1. Every single catalog icon (including low-contrast transparent icons like Cracked Turtle Egg,
    //    Bloody Party Streamers, Gel Dressings) MUST extract a valid glyph feature!
    let mut missing = Vec::new();
    for item in &catalog.items {
        let p = root.join(&item.image);
        if let Ok(img) = image::open(&p) {
            if extract_glyph_from_rgba(&img.to_rgba8()).is_none() {
                missing.push(item.name.clone());
            }
        }
    }
    assert!(
        missing.is_empty(),
        "All catalog icons must extract valid glyph features; missing: {:?}",
        missing
    );

    // 2. Real 10.3.0 Level 45 screenshot: previously missed green/blue/pink gradient nodes
    //    Focus Lens (841, 386) and Braided Bauble (846, 685) MUST now be recognized!
    let path45 = root.join("tests/fixtures/bloodweb/10_3_0_level45.png");
    let mut img45 = image::open(path45).unwrap().into_rgba8();
    let (w45, h45) = img45.dimensions();
    for p in img45.pixels_mut() {
        p.0.swap(0, 2);
    }
    let f45 = Frame::from_bgra(w45, h45, img45.into_raw());
    let scan45 = detector.scan(&f45, &catalog, "survivor", "", None);
    let focus = scan45
        .nodes
        .iter()
        .find(|n| (n.x - 841).abs() <= 10 && (n.y - 386).abs() <= 10)
        .expect("Focus Lens node at (841, 386)");
    assert!(
        focus.icon_id.is_some() && focus.icon_name.to_lowercase().contains("focus lens"),
        "Focus Lens at (841, 386) must be recognized after chroma suppression, got {:?} ({})",
        focus.icon_id,
        focus.icon_name
    );
    let bauble = scan45
        .nodes
        .iter()
        .find(|n| (n.x - 846).abs() <= 10 && (n.y - 685).abs() <= 10)
        .expect("Braided Bauble node at (846, 685)");
    assert!(
        bauble.icon_id.is_some() && bauble.icon_name.to_lowercase().contains("braided bauble"),
        "Braided Bauble at (846, 685) must be recognized after chroma suppression, got {:?} ({})",
        bauble.icon_id,
        bauble.icon_name
    );
    let mut cfg = Config { bw_role: "survivor".into(), ..Config::default() };
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["not_on_this_web".into()]);
    assert!(center_autobuy_safe_match(&scan45, &scan45, &cfg));
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec![focus.icon_id.clone().unwrap()]);
    assert!(!center_autobuy_safe_match(&scan45, &scan45, &cfg));
}

#[test]
fn outlined_badge_never_falsely_marks_offerings_or_medkits_as_addon() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = IconCatalog::load(root);
    let side = 140u32;
    let cx = 70i32;
    let cy = 70i32;
    let base_r = 40i32;

    // Composite real catalog offerings/items onto a dark Bloodweb tile + bright gold Available ring
    // and confirm outlined_node_badge NEVER falsely returns AddOn!
    let targets = [
        "Survivor Pudding",
        "Memento Mori",
        "Bloody Party Streamers",
        "Ranger Med-Kit",
        "Escape! Cake",
        "Jigsaw Piece",
    ];
    let mut tested = 0usize;
    for item in &catalog.items {
        if !targets.iter().any(|t| item.name.contains(t)) {
            continue;
        }
        let p = root.join(&item.image);
        let Ok(img) = image::open(&p) else { continue };
        let resized = image::imageops::resize(&img.to_rgba8(), 68, 68, image::imageops::FilterType::Triangle);
        let mut buf = vec![18u8; (side * side * 4) as usize];
        // Draw gold Available ring around r = 34..39
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let r = (dx * dx + dy * dy).sqrt();
                let off = ((y as u32 * side + x as u32) * 4) as usize;
                if (34.0..=39.0).contains(&r) {
                    buf[off] = 65;
                    buf[off + 1] = 195;
                    buf[off + 2] = 242;
                    buf[off + 3] = 255;
                }
            }
        }
        // Alpha-composite the offering/item icon centered at (cx, cy)
        for (ix, iy, px) in resized.enumerate_pixels() {
            let a = px[3] as f32 / 255.0;
            if a <= 0.05 { continue; }
            let x = (cx - 34 + ix as i32) as u32;
            let y = (cy - 34 + iy as i32) as u32;
            let off = ((y * side + x) * 4) as usize;
            buf[off] = (buf[off] as f32 * (1.0 - a) + px[2] as f32 * a) as u8;
            buf[off + 1] = (buf[off + 1] as f32 * (1.0 - a) + px[1] as f32 * a) as u8;
            buf[off + 2] = (buf[off + 2] as f32 * (1.0 - a) + px[0] as f32 * a) as u8;
            buf[off + 3] = 255;
        }
        let badge = outlined_node_badge(&Frame::from_bgra(side, side, buf), cx, cy, base_r);
        assert_ne!(
            badge,
            NodeBadge::AddOn,
            "Offering/item '{}' must NEVER falsely trigger NodeBadge::AddOn!",
            item.name
        );
        tested += 1;
    }
    assert!(tested >= 5, "expected to test at least 5 offerings/medkits, tested {tested}");
}

#[test]
fn prestige_watchdog_and_russian_reward_modal_tokens_never_stop_prematurely() {
    // 1. Russian + English reward modal title & noisy "OK |" OCR tokens
    for title in [
        "РАЗБЛОКИРОВАНО",
        "ОБЩИЕ НАВЫКИ РАЗБЛОКИРОВАНЫ",
        "АМУЛЕТ РАЗБЛОКИРОВАН",
        "НАГРАДА РАЗБЛОКИРОВАНА",
        "ОТКРЫТО: ОКРОВАВЛЕННАЯ ОДЕЖДА",
        "ПРЕСТИЖ 1",
        "PERKS UNLOCKED",
        "CHARM UNLOCKED",
        "BLOOD-SOAKED OUTFIT",
    ] {
        assert!(is_reward_modal_title(title), "title '{title}' must be recognized as Prestige reward modal");
    }
    for tok in ["OK", "ОК", "OK |", "OK I", "OK 1", "OK l", "0K", "ПРОДОЛЖИТЬ", "ПРИНЯТЬ", "CONTINUE"] {
        assert!(is_reward_ok_token(tok), "button token '{tok}' must be recognized as reward OK button");
    }
    assert!(!is_reward_ok_token("BLOODWEB"));
    assert!(!is_reward_modal_title("МАГАЗИН"));

    // 2. Post-Prestige watchdog sequence:
    //    Level 50 -> 20 missing frames -> Prestige click -> 40 missing frames (12s) ->
    //    Reward modal OK click -> 30 missing frames (8s) -> Level 1 fade-in with 3 avail=0 frames ->
    //    Level 1 ready: MUST NEVER trip any stall limit!
    let mut wd = BwLoopWatchdog::default();
    let t0 = Instant::now();
    for _ in 0..20 {
        wd.missing_center_stalls += 1;
        assert!(!wd.missing_center_exceeded(t0 + Duration::from_secs(2)));
    }
    wd.on_prestige_clicked(t0 + Duration::from_secs(3));
    assert_eq!(wd.missing_center_stalls, 0);
    for i in 0..60 {
        wd.missing_center_stalls += 1;
        // Even past 55 missing frames, within 24s post-Prestige window it must keep waiting!
        assert!(
            !wd.missing_center_exceeded(t0 + Duration::from_secs(3) + Duration::from_millis(i * 200)),
            "post-Prestige animation wait must not stop at frame {i}"
        );
    }
    // First reward modal OK clicked -> resets counters and refreshes wait budget for possible 2nd modal!
    wd.on_reward_ok_clicked(t0 + Duration::from_secs(16));
    assert_eq!(wd.missing_center_stalls, 0);
    // Level 1 center fades in with 3 frames of avail_cnt == 0 before gold rings brighten:
    for _ in 0..3 {
        wd.on_center_seen(false, 0);
        wd.no_avail_stalls += 1;
        assert!(wd.no_avail_stalls < 40, "fresh Level 1 fade-in must not inherit prior missing-center count!");
    }
    // Level 1 ready!
    wd.on_center_seen(false, 5);
    wd.on_level_ready();
    assert_eq!(wd.no_avail_stalls, 0);
    assert!(wd.prestige_wait_since.is_none());
}

#[test]
fn refresh_cached_web_rematches_locked_node_when_it_becomes_available() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);
    let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
    let mut img = image::open(path).unwrap().into_rgba8();
    let (w, h) = img.dimensions();
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    let frame = Frame::from_bgra(w, h, img.into_raw());
    let (mut cached, layout) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, 100);
    // Simulate the purple Flashlight at (680, 643) starting as dimmed Locked with icon_id = None,
    // then transitioning to Available on the live frame!
    let fl_idx = cached
        .nodes
        .iter()
        .position(|n| (n.x - 680).abs() <= 8 && (n.y - 643).abs() <= 8)
        .expect("flashlight node");
    let expected_id = cached.nodes[fl_idx].icon_id.clone().expect("flashlight id");
    cached.nodes[fl_idx].state = BwNodeState::Locked;
    cached.nodes[fl_idx].icon_id = None;
    cached.nodes[fl_idx].icon_name.clear();
    cached.nodes[fl_idx].icon_score = 0.0;

    let refreshed = detector
        .refresh_cached_web_states_with_rematch(&frame, &cached, layout, 100, Some((&catalog, "survivor", "")))
        .expect("cached refresh should succeed");
    let updated = refreshed
        .nodes
        .iter()
        .find(|n| (n.x - 680).abs() <= 8 && (n.y - 643).abs() <= 8)
        .expect("updated flashlight node");
    assert_eq!(updated.state, BwNodeState::Available);
    assert_eq!(
        updated.icon_id.as_deref(),
        Some(expected_id.as_str()),
        "Locked -> Available transition must re-match previously unrecognized node!"
    );
}

#[test]
fn prestige_hover_zoom_and_centered_medallion_stay_detected_without_early_release() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let path_p = root.join("tests/fixtures/bloodweb/native_ready.png");
    let mut img_p = image::open(path_p).unwrap().into_rgba8();
    let (wp, hp) = img_p.dimensions();
    for p in img_p.pixels_mut() {
        p.0.swap(0, 2);
    }
    let frame = Frame::from_bgra(wp, hp, img_p.into_raw());
    let (cx, cy, r) = detector
        .find_prestige_center_with_hint(&frame, None)
        .expect("must detect 1080p prestige center");
    let half = ((r as f32 * 3.0).round() as i32).max(110);
    let roi_1x = frame.crop(cx - half, cy - half, half * 2, half * 2);
    assert!(
        detector.prestige_present_in_roi(&roi_1x, half, half, r),
        "1.0x unhovered prestige medallion must be detected in hold ROI"
    );

    // Simulate DBD's 1.60x Prestige hover-zoom animation around center (cx, cy)
    let zoomed_src = frame.crop(cx - 72, cy - 72, 144, 144);
    let zoomed = resize_bgra(&zoomed_src, 230, 230);
    let mut roi_zoom = vec![14u8; ((half * 2) * (half * 2) * 4) as usize];
    let side = half * 2;
    let ox = (side - 230) / 2;
    let oy = (side - 230) / 2;
    for y in 0..230i32 {
        let dy = y + oy;
        if dy < 0 || dy >= side { continue; }
        for x in 0..230i32 {
            let dx = x + ox;
            if dx < 0 || dx >= side { continue; }
            let (b, g, r_c) = zoomed.pixel_bgr(x as u32, y as u32);
            let idx = ((dy * side + dx) * 4) as usize;
            roi_zoom[idx] = b;
            roi_zoom[idx + 1] = g;
            roi_zoom[idx + 2] = r_c;
            roi_zoom[idx + 3] = 255;
        }
    }
    let roi_16x = Frame::from_bgra(side as u32, side as u32, roi_zoom);
    assert!(
        detector.prestige_present_in_roi(&roi_16x, half, half, r),
        "1.60x hovered prestige medallion MUST stay detected so reactive hold never releases early!"
    );

    let blank_roi = Frame::from_bgra(side as u32, side as u32, vec![16u8; (side * side * 4) as usize]);
    assert!(
        !detector.prestige_present_in_roi(&blank_roi, half, half, r),
        "blank post-prestige backdrop must NOT falsely report prestige medallion present"
    );

    // Verify mathematically exact dilated-block Cauchy-Schwarz prefilter never rejects a
    // 1-px stroke shifted by ±1 px across a 4-px block boundary (x=15 -> x=16, y=15 -> y=16)!
    let mut a = [0.0f32; 1024];
    let mut b_x = [0.0f32; 1024];
    let mut b_y = [0.0f32; 1024];
    for i in 6..26 {
        a[i * 32 + 15] = 1.0;
        b_x[i * 32 + 16] = 1.0;
        a[15 * 32 + i] = 1.0;
        b_y[16 * 32 + i] = 1.0;
    }
    let na: f32 = a.iter().map(|v| v * v).sum();
    let nbx: f32 = b_x.iter().map(|v| v * v).sum();
    let nby: f32 = b_y.iter().map(|v| v * v).sum();
    let abn = compute_block_norms_8x8(&a);
    let bdx = compute_dilated_block_norms_8x8(&b_x);
    let bdy = compute_dilated_block_norms_8x8(&b_y);
    let mut bx_only = [0.0f32; 1024];
    let mut ax_only = [0.0f32; 1024];
    for i in 6..26 {
        ax_only[i * 32 + 15] = 1.0;
        bx_only[i * 32 + 16] = 1.0;
    }
    let nax: f32 = ax_only.iter().map(|v| v * v).sum();
    let s_exact = best_dice_score(
        &ax_only,
        &compute_block_norms_8x8(&ax_only),
        nax,
        &bx_only,
        &compute_dilated_block_norms_8x8(&bx_only),
        nax,
        0.95,
    );
    assert!(
        s_exact >= 0.999,
        "dilated-block Cauchy-Schwarz prefilter must NEVER reject shifted 1px cross-boundary stroke (got {s_exact})"
    );
    // Also verify upper bound >= true best_dice_score on mixed cross strokes
    let sx = best_dice_score(&a, &abn, na, &b_x, &bdx, nbx, 0.0);
    let sy = best_dice_score(&a, &abn, na, &b_y, &bdy, nby, 0.0);
    assert!(sx > 0.5 && sy > 0.5);
}

#[test]
fn winter_lobby_pale_cream_available_ring_and_locked_node_distinction() {
    let side = 160u32;
    let cx = 80i32;
    let cy = 80i32;
    let r = 28i32;
    // Bright icy-blue winter snow lobby backdrop (BGR ~(140, 128, 118))
    let mut avail_bgra = vec![0u8; (side * side * 4) as usize];
    let mut locked_bgra = vec![0u8; (side * side * 4) as usize];
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            let d = (((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32).sqrt();
            let idx = ((y as u32 * side + x as u32) * 4) as usize;
            // Available node: dark icon interior + pale parchment-cream ring (S~24, V~168) + cool snow outside
            let av = if d < r as f32 - 3.0 {
                (52u8, 66u8, 48u8)
            } else if (d - r as f32).abs() <= 2.2 {
                (144u8, 165u8, 168u8) // pale cream gold over cool winter fog: S~26, H~28, V~168
            } else {
                (136u8, 126u8, 118u8) // bright icy snow fog
            };
            avail_bgra[idx..idx + 4].copy_from_slice(&[av.0, av.1, av.2, 255]);

            // Locked node: dark interior + dark rim + same bright icy snow fog outside
            let lk = if d < r as f32 - 2.5 {
                (58u8, 70u8, 56u8)
            } else if (d - r as f32).abs() <= 2.5 {
                (28u8, 28u8, 30u8)
            } else {
                (136u8, 126u8, 118u8)
            };
            locked_bgra[idx..idx + 4].copy_from_slice(&[lk.0, lk.1, lk.2, 255]);
        }
    }
    let f_avail = Frame::from_bgra(side, side, avail_bgra);
    let f_locked = Frame::from_bgra(side, side, locked_bgra);
    let (r_av, g_av) = BloodwebDetector::ring_fractions(&f_avail, cx, cy, r);
    let (r_lk, g_lk) = BloodwebDetector::ring_fractions(&f_locked, cx, cy, r);
    assert_eq!(
        node_ring_state(r_av, g_av),
        BwNodeState::Available,
        "pale cream Available ring over bright winter snow fog must classify as Available (r={r_av}, g={g_av})"
    );
    assert_eq!(
        node_ring_state(r_lk, g_lk),
        BwNodeState::Locked,
        "dark-rimmed Locked node over bright winter snow fog must stay Locked (r={r_lk}, g={g_lk})"
    );
}

#[test]
#[ignore = "profiling helper: run with --release --ignored --nocapture"]
fn profile_bloodweb_pipeline_stages() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);
    let t_prep = Instant::now();
    let feats = catalog.prepare_features("survivor", "");
    println!("prepare_features(survivor, {} items): {:.2}ms", feats.len(), t_prep.elapsed().as_secs_f64() * 1000.0);

    for fname in [
        "10_3_0_level14.png",
        "10_3_0_level45.png",
        "bloodweb_level43_start.png",
        "bloodweb_level44_start.png",
        "bloodweb_level50_start.png",
        "bottom-ring.jpg",
    ] {
        let path = root.join("tests/fixtures/bloodweb").join(fname);
        let mut rgba = image::open(&path).unwrap().into_rgba8();
        let (w, h) = rgba.dimensions();
        for p in rgba.pixels_mut() {
            p.0.swap(0, 2);
        }
        let frame = Frame::from_bgra(w, h, rgba.into_raw());

        let t0 = Instant::now();
        let gray = GrayImage::from_bgra(&frame);
        let ms_gray = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let hit_cold = detector.detect_center(&frame, &gray, None, None, 100);
        let ms_center_cold = t1.elapsed().as_secs_f64() * 1000.0;

        let (hint_c, hint_l) = hit_cold.map(|(c, l)| (Some(c), Some(l))).unwrap_or((None, None));
        let t2 = Instant::now();
        let _ = detector.detect_center(&frame, &gray, hint_c, hint_l, 100);
        let ms_center_warm = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = Instant::now();
        let (mut scan_geom, lay) = detector.scan_with_layout_hint_ex(&frame, &catalog, "survivor", "", hint_c, hint_l, 100, false);
        let ms_geom_warm = t3.elapsed().as_secs_f64() * 1000.0;

        let t4 = Instant::now();
        BloodwebDetector::match_icons_on_scan(&frame, &mut scan_geom, lay, &catalog, "survivor", "");
        let ms_icons = t4.elapsed().as_secs_f64() * 1000.0;

        let t5 = Instant::now();
        let (scan_cold, _) = detector.scan_with_layout_hint_ex(&frame, &catalog, "survivor", "", None, None, 100, true);
        let ms_total_cold = t5.elapsed().as_secs_f64() * 1000.0;

        let t6 = Instant::now();
        let _ = detector.refresh_cached_web_states_with_rematch(&frame, &scan_cold, lay, 100, Some((&catalog, "survivor", "")));
        let ms_refresh = t6.elapsed().as_secs_f64() * 1000.0;

        let matched = scan_geom.nodes.iter().filter(|n| n.icon_id.is_some()).count();
        let perks = scan_geom.nodes.iter().filter(|n| n.is_perk).count();
        let unmatched = scan_geom.nodes.iter().skip(1).filter(|n| n.state != BwNodeState::Purchased && n.icon_id.is_none() && !n.is_perk).count();
        println!(
            "{fname:<28} {w}x{h} nodes={:2} matched={:2} perks={:2} unm={:2} | gray={:5.2}ms center_cold={:5.2}ms center_warm={:5.2}ms geom_warm={:5.2}ms icons={:5.2}ms total_cold={:6.2}ms refresh={:4.2}ms",
            scan_geom.nodes.len(), matched, perks, unmatched, ms_gray, ms_center_cold, ms_center_warm, ms_geom_warm, ms_icons, ms_total_cold, ms_refresh
        );
    }
}

#[test]
fn opaque_colored_tile_catalog_icons_extract_artwork_and_match_real_screenshots() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = IconCatalog::load(root);
    let detector = BloodwebDetector::load(root);

    // 1. Every opaque colored-tile catalog PNG (non-wiki_normalized) must extract real icon artwork,
    //    NEVER a solid filled square/hexagon rarity tile blob!
    let mut opaque_tiled_checked = 0usize;
    for item in &catalog.items {
        if item.image.contains("wiki_normalized") {
            continue;
        }
        let rgba = image::open(root.join(&item.image))
            .unwrap_or_else(|e| panic!("open {}: {e}", item.image))
            .into_rgba8();
        let (vec, norm_sq, _shade, _has_shade) = extract_glyph_from_rgba(&rgba)
            .unwrap_or_else(|| panic!("extract_glyph_from_rgba returned None for {}", item.id));
        let lit_cells = vec.iter().filter(|&&v| v > 0.35).count();
        assert!(
            norm_sq > 12.0 && lit_cells >= 30 && lit_cells < 780,
            "opaque tiled icon {} ({}) collapsed or flooded into solid tile blob: lit_cells={lit_cells}, norm_sq={norm_sq:.1}",
            item.id,
            item.name
        );
        opaque_tiled_checked += 1;
    }
    assert!(
        opaque_tiled_checked >= 100,
        "expected >= 100 opaque colored-tile catalog icons, checked {opaque_tiled_checked}"
    );

    let load_bgra = |name: &str| -> Frame {
        let mut img = image::open(root.join("tests/fixtures/bloodweb").join(name))
            .unwrap()
            .into_rgba8();
        let (w, h) = img.dimensions();
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        Frame::from_bgra(w, h, img.into_raw())
    };

    // 2. bottom-ring.jpg: blue Sport Flashlight must NOT misclassify as pink Crimson Stamp
    let bottom_scan = detector.scan(&load_bgra("bottom-ring.jpg"), &catalog, "survivor", "", None);
    let sport_fl = bottom_scan
        .nodes
        .iter()
        .find(|n| (n.x - 544).abs() <= 10 && (n.y - 248).abs() <= 10)
        .expect("Sport Flashlight node on bottom-ring.jpg");
    assert_eq!(sport_fl.icon_id.as_deref(), Some("survivor_item_010"));
    assert_eq!(sport_fl.rarity, "blue");

    // 3. bloodweb_level44_start.png: zero phantom center-spoke nodes (22 nodes, not 24) + Hacksaw matched
    let l44 = detector.scan(&load_bgra("bloodweb_level44_start.png"), &catalog, "survivor", "", None);
    assert_eq!(l44.nodes.len(), 22, "level44 must have 0 phantom center-spoke nodes");
    assert!(
        l44.nodes.iter().any(|n| n.icon_name == "Hacksaw"),
        "level44 must recognize opaque-tiled Hacksaw"
    );

    // 4. bloodweb_level43_start.png: opaque-tiled Cutting Wire matched
    let l43 = detector.scan(&load_bgra("bloodweb_level43_start.png"), &catalog, "survivor", "", None);
    assert!(
        l43.nodes.iter().any(|n| n.icon_name == "Cutting Wire"),
        "level43 must recognize opaque-tiled Cutting Wire"
    );

    // 5. bloodweb_level50_start.png: all 26/26 non-center nodes matched including Spring Clamp, Socket Swivels, Ichorous Loam
    let l50 = detector.scan(&load_bgra("bloodweb_level50_start.png"), &catalog, "survivor", "", None);
    assert_eq!(l50.nodes.len(), 27);
    for expected in ["Spring Clamp", "Socket Swivels", "Ichorous Loam", "Braided Bauble"] {
        assert!(
            l50.nodes.iter().any(|n| n.icon_name == expected),
            "level50 must recognize {expected}"
        );
    }
}

#[test]
fn controller_session_fsm_transitions_level_prestige_p0_and_input_errors() {
    let t0 = Instant::now();
    let mut sess = ControllerSession::new(t0);
    let mut cfg = Config::default();
    cfg.bw_use_center_node = true;
    cfg.bw_priority_mode = 0;

    // 1. Character switch atomically resets all stale session & level counters
    sess.level.center_confirm_misses = 19;
    sess.level.blacklisted.insert((100, 200));
    sess.level.preferred_retry_node = Some((300, 400));
    sess.center_autobuy_permanently_unavailable = true;
    assert!(sess.on_character_changed("survivor:all"));
    assert!(!sess.on_character_changed("survivor:all"));
    assert_eq!(sess.phase, BloodwebPhase::WaitingForWeb);
    assert_eq!(sess.level.center_confirm_misses, 0);
    assert!(sess.level.blacklisted.is_empty());
    assert!(sess.level.preferred_retry_node.is_none());
    assert!(!sess.center_autobuy_permanently_unavailable);

    // 2. P0 Center Auto-Buy fails twice -> permanently disabled until Prestige or character switch
    assert!(sess.can_use_center_autobuy(&cfg, 4));
    sess.record_center_autobuy_outcome(false, false);
    assert!(sess.level.center_autobuy_unavailable);
    assert!(!sess.center_autobuy_permanently_unavailable);
    assert!(!sess.can_use_center_autobuy(&cfg, 4));

    // Simulate normal fast level-up (1st level done, `pending_final_purchase` counted)
    sess.level.had_purchases = true;
    sess.level.pending_final_purchase = true;
    sess.level.center_confirm_misses = 7;
    assert_eq!(
        sess.on_normal_center_ready((680, 530, 40), 0, 0),
        LevelTransition::Continue
    );
    assert_eq!(sess.webs_completed, 1);
    assert_eq!(sess.nodes_bought, 1);
    assert_eq!(sess.level.center_confirm_misses, 0);
    assert!(!sess.level.center_autobuy_unavailable);
    assert_eq!(sess.phase, BloodwebPhase::SettlingNewLevel);

    // Second level Center Auto-Buy failure locks P0 permanent flag across subsequent levels
    sess.record_center_autobuy_outcome(false, false);
    assert!(sess.center_autobuy_permanently_unavailable);
    sess.level.had_purchases = true;
    assert_eq!(
        sess.on_normal_center_ready((680, 530, 40), 0, 0),
        LevelTransition::Continue
    );
    assert_eq!(sess.webs_completed, 2);
    assert!(!sess.can_use_center_autobuy(&cfg, 4));

    // 3. Prestige commit unlocks P0 Center Auto-Buy & keeps PostPrestigeWait across multi-modal OKs
    sess.on_prestige_committed(t0 + Duration::from_secs(1));
    assert_eq!(sess.phase, BloodwebPhase::PostPrestigeWait);
    assert!(!sess.center_autobuy_permanently_unavailable);
    assert!(sess.should_probe_reward_modal(true, t0 + Duration::from_secs(2)));
    assert!(sess.allow_titleless_reward_ok(t0 + Duration::from_secs(5)));
    assert!(!sess.on_missing_center(t0 + Duration::from_secs(6)));
    assert_eq!(sess.phase, BloodwebPhase::PostPrestigeWait);
    sess.on_reward_ok_clicked(t0 + Duration::from_secs(7));
    assert_eq!(sess.phase, BloodwebPhase::PostPrestigeWait);
    assert_eq!(sess.prestige_retries, 0);

    // Level 1 center appears -> increments webs_completed and honors bw_stop_after_levels
    assert_eq!(
        sess.on_normal_center_ready((680, 530, 40), 0, 3),
        LevelTransition::StopGoalReached(3)
    );
    assert_eq!(sess.webs_completed, 3);
    assert!(sess.can_use_center_autobuy(&cfg, 5));

    // 4. Unified click-error classification (user mouse move -> immediate stop; cancelled -> retry; 4x error -> stop)
    assert_eq!(
        sess.record_click_error("cancelled"),
        ClickErrorAction::Retry
    );
    assert_eq!(sess.consecutive_input_errors, 0);
    assert!(matches!(
        sess.record_click_error("user moved mouse"),
        ClickErrorAction::Stop(_)
    ));
    for i in 1..=3 {
        assert!(
            matches!(sess.record_click_error("SendInput failed"), ClickErrorAction::StatusAndRetry(_)),
            "error #{i} should retry"
        );
    }
    assert!(matches!(
        sess.record_click_error("SendInput failed"),
        ClickErrorAction::Stop(_)
    ));
    sess.reset_input_errors();
    assert_eq!(sess.consecutive_input_errors, 0);
}

#[test]
fn ui_scale_70_to_90_level45_detects_all_nodes_and_edges() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);
    let path = root.join("tests/fixtures/bloodweb/10_3_0_level45.png");
    let mut img = image::open(&path).unwrap().into_rgba8();
    let (w, h) = img.dimensions();
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    let f1080 = Frame::from_bgra(w, h, img.into_raw());
    for ui_pct in [70i32, 75, 80, 85, 90] {
        let sc = ui_pct as f32 / 100.0;
        let sw = (w as f32 * sc).round() as u32;
        let sh = (h as f32 * sc).round() as u32;
        let shrunk = resize_bgra(&f1080, sw, sh);
        let mut canvas = vec![14u8; (w * h * 4) as usize];
        let ox = 680 - (680.0 * sc).round() as i32;
        let oy = 530 - (530.0 * sc).round() as i32;
        for y in 0..sh {
            let dy = y as i32 + oy;
            if dy < 0 || dy >= h as i32 {
                continue;
            }
            for x in 0..sw {
                let dx = x as i32 + ox;
                if dx < 0 || dx >= w as i32 {
                    continue;
                }
                let (b, g, r) = shrunk.pixel_bgr(x, y);
                let idx = ((dy as u32 * w + dx as u32) * 4) as usize;
                canvas[idx..idx + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        let frame = Frame::from_bgra(w, h, canvas);
        let (s, lay) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, ui_pct);
        assert_eq!(lay, Some(WebLayout::Outlined), "ui={ui_pct}% must keep Outlined layout");
        assert_eq!(s.nodes.len(), 25, "ui={ui_pct}% must detect all 25 nodes on level45");
        assert!(s.edges.len() >= 33, "ui={ui_pct}% must detect full connector graph (got {})", s.edges.len());
    }
}

#[test]
fn purchase_confirmation_waits_through_mid_level_flash_and_accepts_shrunk_ring() {
    // 1. Mid-level purchase flash: gold ring disappears (`Locked`) while Bloodweb center is STILL visible ->
    //    MUST NOT abort confirmation wait early!
    let mut streak = 0u8;
    for probe_i in 0..6 {
        assert!(
            !should_abort_purchase_wait(BwNodeState::Locked, Some(true), probe_i, &mut streak),
            "mid-level purchase flash must never early-abort confirmation while center is visible (probe {probe_i})"
        );
        assert_eq!(streak, 0);
    }

    // 2. Level-up transition: BOTH gold ring AND Bloodweb center vanish for 2 consecutive probes (probe_i >= 1) ->
    //    MUST early-exit cleanly!
    assert!(!should_abort_purchase_wait(BwNodeState::Locked, Some(false), 0, &mut streak));
    assert!(!should_abort_purchase_wait(BwNodeState::Locked, Some(false), 1, &mut streak));
    assert_eq!(streak, 1);
    assert!(should_abort_purchase_wait(BwNodeState::Locked, Some(false), 2, &mut streak));

    // 3. Extra-shrunk purchased crimson ring (~0.66 * pre-purchase radius) must confirm cleanly!
    let side = 128u32;
    let cx = 64i32;
    let cy = 64i32;
    let orig_r = 30i32;
    let shrunk_r = 20.0f32; // 0.667 * orig_r
    let mut bgra = vec![20u8; (side * side * 4) as usize];
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            let d = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            if (d - shrunk_r).abs() <= 2.0 {
                let idx = ((y as u32 * side + x as u32) * 4) as usize;
                bgra[idx..idx + 4].copy_from_slice(&[14, 18, 225, 255]);
            }
        }
    }
    let roi = Frame::from_bgra(side, side, bgra);
    assert!(
        BloodwebDetector::purchase_confirmed_roi(&roi, cx, cy, orig_r),
        "purchase_confirmed_roi must confirm 0.66x shrunk crimson purchased ring"
    );
}

#[test]
fn center_autobuy_waits_for_outer_nodes_and_remembers_late_priorities() {
    let mut cfg = Config::default();
    cfg.bw_role = "survivor".into();
    cfg.bw_prefer_events = true;
    cfg.bw_prefer_any_perk = true;
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["marked".into()]);

    let mk = |id, x, y, ring, state, icon: Option<&str>, is_perk, is_event| BwNode {
        id, x, y, radius: 24, ring, state,
        icon_id: icon.map(str::to_string),
        icon_name: String::new(),
        icon_score: 0.9,
        rarity: "brown".into(),
        is_perk,
        is_event,
        gold_score: if state == BwNodeState::Available { 1.0 } else { 0.0 },
        red_score: if matches!(state, BwNodeState::Center | BwNodeState::Purchased) { 1.0 } else { 0.0 },
    };
    let base = BwScanSummary {
        center: Some((680, 530, 30)),
        nodes: vec![
            mk(0, 680, 530, 0, BwNodeState::Center, None, false, false),
            mk(1, 680, 440, 1, BwNodeState::Available, Some("filler_a"), false, false),
            mk(2, 560, 640, 2, BwNodeState::Locked, Some("filler_b"), false, false),
        ],
        edges: vec![(0, 1), (1, 2)],
        chosen_id: None,
        route: vec![],
        reason: String::new(),
    };

    assert!(center_autobuy_safe_match(&base, &base, &cfg));
    // 1 flickering Ring-3 Locked non-priority filler appearing on scan #2 -> SAFE (70-80% UI scale)!
    let mut plus_one_filler = base.clone();
    plus_one_filler.nodes.push(mk(3, 460, 720, 3, BwNodeState::Locked, Some("filler_c"), false, false));
    assert!(center_autobuy_safe_match(&base, &plus_one_filler, &cfg));
    assert!(center_autobuy_safe_match(&plus_one_filler, &base, &cfg));

    // 2 flickering Ring-3 Locked fillers (web still fading in!) -> REJECT!
    let mut plus_two_fillers = plus_one_filler.clone();
    plus_two_fillers.nodes.push(mk(4, 520, 790, 3, BwNodeState::Locked, Some("filler_d"), false, false));
    assert!(!center_autobuy_safe_match(&base, &plus_two_fillers, &cfg));

    // 1 new Ring-3 Locked node that IS a priority item, perk, or event -> REJECT!
    let mut plus_prio = base.clone();
    plus_prio.nodes.push(mk(3, 460, 720, 3, BwNodeState::Locked, Some("marked"), false, false));
    assert!(!center_autobuy_safe_match(&base, &plus_prio, &cfg));

    let mut session = ControllerSession::new(std::time::Instant::now());
    let level = &mut session.level;
    // Fast-cache refresh dropping a live priority must stay unresolved until confirmed by purchase or full scan.
    level.observe_priorities(&plus_prio, &cfg);
    level.observe_priorities(&base, &cfg);
    assert!(!level.priorities_resolved());
    // Entity consuming the priority (absent on confirmed fresh full scan!) MUST resolve so bot never self-stops!
    level.reconcile_priorities_on_full_scan(&base, &cfg);
    assert!(level.priorities_resolved());

    // Priority re-matched as non-priority filler on full scan MUST also resolve cleanly!
    level.observe_priorities(&plus_prio, &cfg);
    assert!(!level.priorities_resolved());
    level.reconcile_priorities_on_full_scan(&plus_one_filler, &cfg);
    assert!(level.priorities_resolved());

    // Normal purchase resolves tracked priority immediately on `observe_priorities`.
    level.observe_priorities(&plus_prio, &cfg);
    let mut purchased = plus_prio.clone();
    purchased.nodes.last_mut().unwrap().state = BwNodeState::Purchased;
    level.observe_priorities(&purchased, &cfg);
    assert!(level.priorities_resolved());

    // Delayed purchase of `preferred_retry_node` (already Purchased or Entity-consumed on next scan) MUST clear!
    level.preferred_retry_node = Some((460, 720));
    assert!(!level.priorities_resolved());
    level.observe_priorities(&purchased, &cfg);
    assert!(level.priorities_resolved());
    level.preferred_retry_node = Some((460, 720));
    level.observe_priorities(&base, &cfg);
    assert!(level.priorities_resolved());

    // Still-unbought `preferred_retry_node` remains unresolved until purchased or gone!
    level.preferred_retry_node = Some((460, 720));
    level.observe_priorities(&plus_prio, &cfg);
    assert!(!level.priorities_resolved());
    level.reset_for_new_level(false);
    assert!(level.priorities_resolved());

    let mut plus_perk = base.clone();
    plus_perk.nodes.push(mk(3, 460, 720, 3, BwNodeState::Locked, None, true, false));
    assert!(!center_autobuy_safe_match(&base, &plus_perk, &cfg));

    let mut plus_event = base.clone();
    plus_event.nodes.push(mk(3, 460, 720, 3, BwNodeState::Locked, None, false, true));
    assert!(!center_autobuy_safe_match(&base, &plus_event, &cfg));

    // Extra Available node or Ring-1 Locked node -> REJECT!
    let mut plus_avail = base.clone();
    plus_avail.nodes.push(mk(3, 760, 500, 1, BwNodeState::Available, Some("filler_c"), false, false));
    assert!(!center_autobuy_safe_match(&base, &plus_avail, &cfg));
}

#[test]
fn outlined_shrunk_purchased_bridge_nodes_preserve_ring3_available_reachability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = IconCatalog::load(root);
    let detector = BloodwebDetector::load(root);

    // Load the real 10.3.0 Outlined center medallion from `10_3_0_level45.png` so `find_center`
    // detects `WebLayout::Outlined` organically, then paint a clean web with shrunk r = 24px
    // (0.60 * base_r) Ring-1 & Ring-2 Purchased nodes bridging to a lone Ring-3 Available gold node.
    let mut ref_img = image::open(root.join("tests/fixtures/bloodweb/10_3_0_level45.png"))
        .unwrap()
        .into_rgba8();
    let (w, h) = ref_img.dimensions();
    for px in ref_img.pixels_mut() {
        px.0.swap(0, 2);
    }
    let ref_frame = Frame::from_bgra(w, h, ref_img.into_raw());
    let (ref_scan, ref_layout) =
        detector.scan_with_layout_hint(&ref_frame, &catalog, "survivor", "blight", None, None, 100);
    let (cx, cy, base_r) = ref_scan
        .center
        .expect("reference 10.3.0 fixture must have a valid center");
    assert_eq!(ref_layout, Some(WebLayout::Outlined));
    assert!(base_r >= 36, "expected 1080p base_r ~40, got {base_r}");

    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px[0] = 32;
        px[1] = 28;
        px[2] = 26;
        px[3] = 255;
    }
    let set_px = |buf: &mut [u8], x: i32, y: i32, b: u8, g: u8, r: u8| {
        if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            buf[i] = b;
            buf[i + 1] = g;
            buf[i + 2] = r;
            buf[i + 3] = 255;
        }
    };
    let draw_line = |buf: &mut [u8], (x0, y0): (i32, i32), (x1, y1): (i32, i32), b: u8, g: u8, r: u8| {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()) * 2).max(1);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let x = (x0 as f32 + (x1 - x0) as f32 * t).round() as i32;
            let y = (y0 as f32 + (y1 - y0) as f32 * t).round() as i32;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    set_px(buf, x + dx, y + dy, b, g, r);
                }
            }
        }
    };
    let draw_circle = |buf: &mut [u8], px_cx: i32, px_cy: i32, rad: i32, fill: (u8, u8, u8), rim: (u8, u8, u8)| {
        for dy in -(rad + 4)..=(rad + 4) {
            for dx in -(rad + 4)..=(rad + 4) {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if (d - rad as f32).abs() <= 2.4 {
                    set_px(buf, px_cx + dx, px_cy + dy, rim.0, rim.1, rim.2);
                } else if d < rad as f32 - 2.4 {
                    let glyph = (dx.abs() < 6 && dy.abs() < rad / 2) || (dy.abs() < 6 && dx.abs() < rad / 2);
                    if glyph {
                        set_px(buf, px_cx + dx, px_cy + dy, 235, 235, 235);
                    } else {
                        set_px(buf, px_cx + dx, px_cy + dy, fill.0, fill.1, fill.2);
                    }
                }
            }
        }
    };

    let center = (cx, cy);
    let r1 = (cx - (base_r as f32 * 2.25).round() as i32, cy + (base_r as f32 * 1.30).round() as i32);
    let r2 = (cx - (base_r as f32 * 4.00).round() as i32, cy + (base_r as f32 * 3.95).round() as i32);
    let r3 = (cx - (base_r as f32 * 7.25).round() as i32, cy + (base_r as f32 * 4.95).round() as i32);
    let shrunk_r = (base_r as f32 * 0.60).round() as i32;
    let avail_r = (base_r as f32 * 0.78).round() as i32;
    // Red purchased branches & gold available branch
    draw_line(&mut bgra, center, r1, 20, 22, 195);
    draw_line(&mut bgra, r1, r2, 20, 22, 195);
    draw_line(&mut bgra, r2, r3, 120, 200, 235);
    // Copy exact Outlined center medallion from reference frame
    let copy_r = base_r + 14;
    for dy in -copy_r..=copy_r {
        for dx in -copy_r..=copy_r {
            if dx * dx + dy * dy <= copy_r * copy_r {
                let (x, y) = (cx + dx, cy + dy);
                if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
                    let (b, g, r) = ref_frame.pixel_bgr(x as u32, y as u32);
                    set_px(&mut bgra, x, y, b, g, r);
                }
            }
        }
    }
    // Shrunk Ring-1 & Ring-2 Purchased nodes (r = 0.60 * base_r)
    draw_circle(&mut bgra, r1.0, r1.1, shrunk_r, (24, 22, 48), (18, 22, 215));
    draw_circle(&mut bgra, r2.0, r2.1, shrunk_r, (24, 22, 48), (18, 22, 215));
    // Ring-3 Available gold node
    draw_circle(&mut bgra, r3.0, r3.1, avail_r, (82, 44, 118), (160, 225, 248));

    let frame = Frame::from_bgra(w, h, bgra);
    let (scan, layout) = detector.scan_with_layout_hint(
        &frame,
        &catalog,
        "survivor",
        "blight",
        None,
        None,
        100,
    );
    assert_eq!(layout, Some(WebLayout::Outlined));
    let has_r2_bridge = scan.nodes.iter().any(|n| {
        n.state == BwNodeState::Purchased && (n.x - r2.0).abs() <= 10 && (n.y - r2.1).abs() <= 10
    });
    assert!(
        has_r2_bridge,
        "shrunk r=24px Ring-2 Purchased bridge node must be detected on Outlined webs; got {:?}",
        scan.nodes.iter().map(|n| (n.x, n.y, n.radius, n.state)).collect::<Vec<_>>()
    );
    let avail = scan.nodes.iter().find(|n| {
        n.state == BwNodeState::Available && (n.x - r3.0).abs() <= 10 && (n.y - r3.1).abs() <= 10
    });
    assert!(
        avail.is_some(),
        "Ring-3 Available node behind shrunk Ring-2 Purchased bridge must be detected and kept!"
    );
    let cfg = Config::default();
    let pick = choose_next_node_ex(&scan, &cfg, &HashSet::new(), false);
    assert_eq!(
        pick.map(|(id, _, _)| id),
        avail.map(|n| n.id),
        "planner must pick the Ring-3 Available node instead of stalling with avail_cnt=0"
    );
}

#[test]
fn prestige_detector_rejects_levelup_white_swirl_and_accepts_all_real_medallions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);

    let load_bgra = |name: &str| -> Frame {
        let mut img = image::open(root.join("tests/fixtures/bloodweb").join(name))
            .unwrap()
            .into_rgba8();
        let (w, h) = img.dimensions();
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        Frame::from_bgra(w, h, img.into_raw())
    };

    // 1. All real Level 50 Prestige fixtures MUST remain reliably detected & confirmed!
    for fixture in ["native_ready.png", "bloodweb_prestige_node.png", "prestige_node_example.png"] {
        let f = load_bgra(fixture);
        let c = detector
            .find_prestige_center_with_hint(&f, None)
            .unwrap_or_else(|| panic!("real Prestige fixture {fixture} must still be detected"));
        assert!(
            detector.confirm_prestige_normalized(&f, c),
            "confirm_prestige_normalized must confirm real Prestige fixture {fixture}"
        );
    }

    // 2. Synthesize DBD 10.3.x level-up white swirl ring around a normal red Bloodweb center on
    //    grey fog (the exact animation that previously scored 0.45..0.54 on PrestigeWreathTemplate
    //    at sc=1.50 and triggered a fake 1.4s Prestige hold or false stop on every level-up!).
    let ref_frame = load_bgra("10_3_0_level14.png");
    let (ref_scan, _) = detector.scan_with_layout_hint(&ref_frame, &catalog, "survivor", "", None, None, 100);
    let (cx, cy, base_r) = ref_scan.center.expect("level14 center");
    let (w, h) = (ref_frame.width, ref_frame.height);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px.copy_from_slice(&[86, 82, 78, 255]); // neutral grey Bloodweb fog
    }
    // Copy ONLY the normal red center emblem (r <= 34) and surround it with a bright white swirl ring (r = 32..41).
    for y in (cy - 52).max(0)..=(cy + 52).min(h as i32 - 1) {
        for x in (cx - 52).max(0)..=(cx + 52).min(w as i32 - 1) {
            let d = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            let idx = ((y as u32 * w + x as u32) * 4) as usize;
            if (32.0..=41.0).contains(&d) {
                bgra[idx..idx + 4].copy_from_slice(&[245, 245, 245, 255]);
            } else if d < 32.0 {
                let (b, g, r) = ref_frame.pixel_bgr(x as u32, y as u32);
                bgra[idx..idx + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
    }
    let swirl_frame = Frame::from_bgra(w, h, bgra);
    assert!(
        detector
            .find_prestige_center_with_hint(&swirl_frame, Some((cx, cy, base_r)))
            .is_none(),
        "level-up white swirl around normal Bloodweb center must NEVER false-trigger Prestige!"
    );
    assert!(
        !detector.confirm_prestige_normalized(&swirl_frame, (cx, cy, base_r)),
        "confirm_prestige_normalized must reject level-up white swirl!"
    );
    let scan = detector.scan(&swirl_frame, &catalog, "killer", "mastermind", Some((cx, cy, base_r)));
    assert_ne!(
        scan.nodes.first().map(|n| n.state),
        Some(BwNodeState::Prestige),
        "full scan on level-up white swirl must NEVER return BwNodeState::Prestige!"
    );
}

#[test]
fn refresh_cached_web_tracks_shrunk_purchased_and_locked_sweep_nodes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);
    let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
    let mut img = image::open(path).unwrap().into_rgba8();
    let (w, h) = img.dimensions();
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    let mut frame = Frame::from_bgra(w, h, img.into_raw());
    let (mut cached, layout) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, 100);
    let (_, _, base_r) = cached.center.expect("center");
    let shrunk_r = ((base_r as f32 * 0.60).round() as i32).max(12);

    // Pick one Available node (simulating already-Purchased at full radius about to shrink) and one Locked node
    // (simulating Center Auto-Buy buying it and shrinking it within a single 100ms sweep poll!).
    let purch_idx = cached
        .nodes
        .iter()
        .position(|n| n.state == BwNodeState::Available)
        .expect("available node");
    let locked_idx = cached
        .nodes
        .iter()
        .position(|n| n.state == BwNodeState::Locked)
        .expect("locked node");
    let full_r = ((base_r as f32 * 0.90).round() as i32).max(shrunk_r + 10);
    cached.nodes[purch_idx].state = BwNodeState::Purchased;
    cached.nodes[purch_idx].radius = full_r;
    cached.nodes[locked_idx].radius = full_r;
    let p_node = cached.nodes[purch_idx].clone();
    let l_node = cached.nodes[locked_idx].clone();

    let paint_shrunk_purchased = |buf: &mut [u8], nx: i32, ny: i32, old_r: i32, new_r: i32| {
        let lim = old_r + 12;
        for y in (ny - lim).max(0)..=(ny + lim).min(h as i32 - 1) {
            for x in (nx - lim).max(0)..=(nx + lim).min(w as i32 - 1) {
                let d = (((x - nx).pow(2) + (y - ny).pow(2)) as f32).sqrt();
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                if (d - new_r as f32).abs() <= 2.6 {
                    buf[idx..idx + 4].copy_from_slice(&[14, 18, 222, 255]); // vivid shrunk crimson ring
                } else if d > new_r as f32 + 2.6 && d <= (old_r + 10) as f32 {
                    buf[idx..idx + 4].copy_from_slice(&[72, 70, 68, 255]); // fog outside shrunk ring
                }
            }
        }
    };
    {
        let raw = frame.bgra_mut();
        paint_shrunk_purchased(raw, p_node.x, p_node.y, p_node.radius, shrunk_r);
        paint_shrunk_purchased(raw, l_node.x, l_node.y, l_node.radius, shrunk_r);
    }

    let refreshed = detector
        .refresh_cached_web_states(&frame, &cached, layout, 100)
        .expect("shrinking a Purchased node to 0.60*base_r must NOT invalidate cached sweep state!");
    let after_p = refreshed
        .nodes
        .iter()
        .find(|n| (n.x - p_node.x).abs() <= 4 && (n.y - p_node.y).abs() <= 4)
        .expect("shrunk Purchased node");
    assert_eq!(after_p.state, BwNodeState::Purchased);
    assert!(
        after_p.radius < p_node.radius,
        "shrunk Purchased node must update its cached radius ({} -> {})",
        p_node.radius,
        after_p.radius
    );
    let after_l = refreshed
        .nodes
        .iter()
        .find(|n| (n.x - l_node.x).abs() <= 4 && (n.y - l_node.y).abs() <= 4)
        .expect("Locked -> shrunk Purchased sweep node");
    assert_eq!(
        after_l.state,
        BwNodeState::Purchased,
        "Locked node bought & shrunk during rapid Center Auto-Buy sweep must transition to Purchased!"
    );
}

#[test]
fn reward_ok_clicks_are_bounded_and_planner_prefers_available_priority_over_locked_copy() {
    // 1. ControllerSession PostPrestigeWait OK click cap prevents infinite OK-click loops
    let t0 = Instant::now();
    let mut session = ControllerSession::new(t0);
    session.on_prestige_committed(t0);
    assert!(session.allow_titleless_reward_ok(t0 + Duration::from_secs(2)));
    for i in 1..=7 {
        let should_stop = session.on_reward_ok_clicked(t0 + Duration::from_secs(2 + i));
        assert!(!should_stop, "click #{i} should continue while dismissing multi-modal Prestige rewards");
        if i >= 4 {
            assert!(
                !session.allow_titleless_reward_ok(t0 + Duration::from_secs(2 + i)),
                "titleless OK fallback must disable after 4 clicks"
            );
        }
    }
    assert!(
        session.on_reward_ok_clicked(t0 + Duration::from_secs(12)),
        "8th reward OK click without seeing Bloodweb must abort infinite OK loop"
    );

    // 2. Planner must choose an immediately Available priority item even if its spoke was missed,
    //    instead of routing through a multi-hop Locked copy!
    let mk = |id, x, y, state, rarity: &str, icon_id: Option<&str>| BwNode {
        id, x, y, radius: 28, ring: 1, state,
        icon_id: icon_id.map(str::to_string), icon_name: icon_id.unwrap_or("").into(),
        icon_score: if icon_id.is_some() { 0.9 } else { 0.0 },
        rarity: rarity.into(), is_perk: false, is_event: false,
        gold_score: if state == BwNodeState::Available { 1.0 } else { 0.0 },
        red_score: 0.0,
    };
    let scan = BwScanSummary {
        center: Some((500, 500, 40)),
        nodes: vec![
            mk(0, 500, 500, BwNodeState::Center, "center", None),
            mk(1, 420, 420, BwNodeState::Available, "brown", None),
            mk(2, 340, 340, BwNodeState::Locked, "purple", Some("prio_item")),
            mk(3, 620, 420, BwNodeState::Available, "purple", Some("prio_item")), // spoke to 0 missed!
        ],
        edges: vec![(0, 1), (1, 2)],
        chosen_id: None, route: vec![], reason: String::new(),
    };
    let mut cfg = Config::default();
    cfg.bw_role = "survivor".into();
    cfg.bw_priority_mode = 0;
    cfg.bw_use_center_node = false;
    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["prio_item".into()]);
    let (step, _, _) = choose_next_node(&scan, &cfg, &HashSet::new()).unwrap();
    assert_eq!(
        step, 3,
        "immediately Available unlinked priority copy must beat 2-hop Locked copy!"
    );
}

#[test]
fn bloodweb_center_detects_at_4x3_5x4_and_1920x1200_resolutions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
    let mut img = image::open(path).unwrap().into_rgba8();
    let (sw, sh) = img.dimensions();
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    let src_1080 = Frame::from_bgra(sw, sh, img.into_raw());
    let detector = BloodwebDetector::load(root);
    let catalog = IconCatalog::load(root);

    // 1. Native <16:9 resolutions (UE5 scales Bloodweb by ui_ref_scale = min(w/1920, h/1080) with centered content)
    for (tw, th, label) in [
        (1440u32, 1080u32, "1440x1080 (4:3)"),
        (1024u32, 768u32, "1024x768 (4:3)"),
        (1280u32, 1024u32, "1280x1024 (5:4)"),
    ] {
        let k = crate::cv_util::ui_ref_scale(tw as f32, th as f32);
        let scaled_w = ((sw as f32 * k).round() as u32).min(tw);
        let scaled_h = ((sh as f32 * k).round() as u32).min(th);
        let scaled = resize_bgra(&src_1080, scaled_w, scaled_h);
        let mut canvas = Frame::from_bgra(tw, th, vec![18u8; (tw * th * 4) as usize]);
        let ox = (tw - scaled_w) / 2;
        let oy = (th - scaled_h) / 2;
        {
            let dst = canvas.bgra_mut();
            for y in 0..scaled_h {
                let srow = scaled.row_bytes(y);
                let doff = (((oy + y) * tw + ox) * 4) as usize;
                dst[doff..doff + (scaled_w as usize) * 4].copy_from_slice(srow);
            }
        }
        canvas.viewport_size = Some((tw, th));
        let (scan, _) = detector.scan_with_layout_hint_ex(&canvas, &catalog, "survivor", "", None, None, 100, false);
        assert!(
            scan.center.is_some(),
            "Bloodweb center must detect cleanly at {label} (got nodes={})",
            scan.nodes.len()
        );
    }

    // 2. Letterboxed 1920x1200 (60px top/bottom black bars around 1920x1080)
    let mut f1200 = Frame::from_bgra(1920, 1200, vec![0u8; 1920 * 1200 * 4]);
    {
        let dst = f1200.bgra_mut();
        for y in 0..1080u32 {
            let srow = src_1080.row_bytes(y);
            let doff = ((y + 60) as usize) * 1920 * 4;
            dst[doff..doff + 1920 * 4].copy_from_slice(srow);
        }
    }
    let (scan_1200, _) = detector.scan_with_layout_hint_ex(&f1200, &catalog, "survivor", "", None, None, 100, false);
    assert!(scan_1200.center.is_some(), "1920x1200 letterboxed Bloodweb must detect center");
}
