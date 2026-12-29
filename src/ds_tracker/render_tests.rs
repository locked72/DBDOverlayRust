use super::*;
use crate::config::{UiLang, UiTheme};

#[test]
fn redesigned_ds_renders_all_states_in_both_styles_and_themes() {
    let slots = [
        DsSlotDisplay { active: true, remaining_sec: 47.4, progress_fraction: 0.21, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        DsSlotDisplay { active: true, remaining_sec: 11.2, progress_fraction: 0.81, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Hooked, last_score: 0.9 },
        DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
    ];
    for style in [0, 1] {
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            for lang in [UiLang::Ru, UiLang::En] {
                let mut cfg = Config::default();
                cfg.ds_style = style;
                cfg.ds_always_show_slots = true;
                cfg.ui_theme = theme;
                cfg.ui_lang = lang;
                let (pm, _, _) = render_ds_overlay(&cfg, &slots, None).expect("DS overlay renders");
                assert!(pm.width() >= 56 && pm.height() >= 200);
                assert!(pm.data().chunks_exact(4).any(|px| px[3] > 180));
            }
        }
    }
}

#[test]
#[ignore]
fn export_ds_design_previews() {
    let out_dir = std::path::PathBuf::from("target/qa/ds-redesign");
    std::fs::create_dir_all(&out_dir).unwrap();
    let slots = [
        DsSlotDisplay { active: true, remaining_sec: 47.4, progress_fraction: 0.21, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        DsSlotDisplay { active: true, remaining_sec: 11.2, progress_fraction: 0.81, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Hooked, last_score: 0.9 },
        DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
    ];
    for (sname, style) in [("diamond", 0), ("capsule", 1)] {
        for (tname, theme) in [("graphite", UiTheme::Graphite), ("glass", UiTheme::LiquidGlass)] {
            let mut cfg = Config::default();
            cfg.ds_style = style;
            cfg.ds_always_show_slots = true;
            cfg.ui_theme = theme;
            cfg.ui_lang = UiLang::Ru;
            let (pm, _, _) = render_ds_overlay(&cfg, &slots, None).unwrap();
            pm.save_png(out_dir.join(format!("ds-{sname}-{tname}.png"))).unwrap();
        }
    }
}

#[test]
fn obsession_detector_finds_obsession_claws_on_real_hud_screenshot() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .into_rgba8();
    let (w, h) = img.dimensions();
    let mut bgra = img.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = Frame::from_bgra(w, h, bgra);
    let det = HudGlyphDetector::load(&root.join("assets"));
    assert_eq!(
        det.detect_obsession_slot(&frame, 100),
        Some(1),
        "slot 1 (Steve) wears the white Obsession claws in pair02.png"
    );
}

#[test]
fn ds_countdown_stops_on_proc_drop_or_save_and_locks_second_hook_after_proc() {
    use std::time::Duration;
    use SurvivorHudStatus::*;

    let step = |tr: &mut DsTracker, t: Instant, st: [SurvivorHudStatus; 4], obs: Option<usize>| {
        // Three reads spanning 360ms satisfy STABLE_READS == 2 AND HOOKED_TO_OTHER_MIN_MS (320ms)
        tr.update_at(t, st, [0.9; 4], true, true, obs);
        tr.update_at(t + Duration::from_millis(180), st, [0.9; 4], true, true, obs);
        tr.update_at(t + Duration::from_millis(360), st, [0.9; 4], true, true, obs);
    };

    let t0 = Instant::now();

    // 1. DS procced on 1st hook -> stops immediately, marks ds_used, AND does NOT start on 2nd hook!
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
    assert!(tr.display_readonly(60)[2].active, "1st unhook starts DS");
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Dying, Other], Some(0));
    assert!(tr.display_readonly(60)[2].active, "downing keeps DS running");
    step(&mut tr, t0 + Duration::from_secs(14), [Other, Other, Carried, Other], Some(0));
    assert!(tr.display_readonly(60)[2].active, "carrying keeps DS running");
    step(&mut tr, t0 + Duration::from_secs(17), [Other, Other, Other, Other], Some(2));
    let d = tr.display_readonly(60)[2];
    assert!(!d.active && d.ds_used, "DS stun stops countdown immediately and marks ds_used");
    // Second hook + unhook on the SAME survivor in the SAME match -> DS must NOT activate!
    step(&mut tr, t0 + Duration::from_secs(30), [Other, Other, Hooked, Other], Some(2));
    step(&mut tr, t0 + Duration::from_secs(40), [Other, Other, Other, Other], Some(2));
    assert!(!tr.display_readonly(60)[2].active, "2nd unhook must NOT restart DS after survivor already procced DS");
    assert!(tr.display_readonly(60)[2].ds_used, "ds_used remains set for the match");
    // Next match resets ds_used cleanly!
    tr.clear();
    step(&mut tr, t0 + Duration::from_secs(50), [Other, Other, Hooked, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(52), [Other, Other, Other, Other], Some(0));
    assert!(tr.display_readonly(60)[2].active && !tr.display_readonly(60)[2].ds_used);

    // 2. Locker grab DS (no Dying phase): Other -> Carried -> Other + becomes Obsession -> stops + locks 2nd hook
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Hooked, Other, Other, Other], Some(3));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(3));
    step(&mut tr, t0 + Duration::from_secs(8), [Carried, Other, Other, Other], Some(3));
    step(&mut tr, t0 + Duration::from_secs(11), [Other, Other, Other, Other], Some(0));
    assert!(!tr.display_readonly(60)[0].active && tr.display_readonly(60)[0].ds_used);
    step(&mut tr, t0 + Duration::from_secs(20), [Hooked, Other, Other, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(0));
    assert!(!tr.display_readonly(60)[0].active, "2nd hook stays locked after locker-grab DS");

    // 3. Delayed Obsession claw animation (+0.5s after Carried -> Other): timer stops immediately AND locks ds_used once claws appear
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Carried, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(13), [Other, Other, Other, Other], Some(0));
    assert!(!tr.display_readonly(60)[2].active, "timer stops immediately on Carried->Other");
    step(&mut tr, t0 + Duration::from_millis(13_500), [Other, Other, Other, Other], Some(2));
    assert!(tr.display_readonly(60)[2].ds_used, "delayed Obsession switch marks DS as used");

    // 4. Flashlight / pallet save (Obsession stays on slot 0): timer stops immediately, ds_used stays false so 2nd hook still works!
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Carried, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(12), [Other, Other, Other, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(15), [Other, Other, Other, Other], Some(0));
    assert!(!tr.display_readonly(60)[2].active, "teammate flashlight/pallet save stops active DS timer immediately");
    assert!(!tr.display_readonly(60)[2].ds_used, "teammate save does NOT consume survivor's DS for 2nd hook");
    step(&mut tr, t0 + Duration::from_secs(20), [Other, Other, Hooked, Other], Some(0));
    step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(0));
    assert!(tr.display_readonly(60)[2].active, "2nd hook still tracks DS since DS did not proc on 1st hook");

    // 5. Killer drops survivor back to ground (Carried -> Dying): timer stops immediately, ds_used stays false!
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Hooked, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Carried, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(13), [Other, Dying, Other, Other], Some(1));
    assert!(!tr.display_readonly(60)[1].active, "killer dropping survivor stops active DS timer immediately");
    assert!(!tr.display_readonly(60)[1].ds_used, "drop without DS proc does NOT lock 2nd hook");

    // 6. Full 15s wiggle escape on existing Obsession: timer stops immediately, ds_used stays false (wiggle != DS)
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Hooked, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Carried, Other, Other], Some(1));
    step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(1));
    assert!(!tr.display_readonly(60)[1].active, "escape from shoulder stops DS timer");
    assert!(!tr.display_readonly(60)[1].ds_used, "15s wiggle does not mark DS as used");

    // 7. Fallback when Obsession claws are occluded (obs = None): 3.5s Carried->Other stops DS immediately
    //    and locks 2nd hook once survivor stays Other >= 1.2s (not a hooking crossfade!)
    let mut tr = DsTracker::new();
    step(&mut tr, t0, [Other, Other, Other, Hooked], None);
    step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], None);
    step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Other, Carried], None);
    step(&mut tr, t0 + Duration::from_millis(13_500), [Other, Other, Other, Other], None);
    assert!(!tr.display_readonly(60)[3].active, "Carried->Other stops DS immediately even when obs is None");
    step(&mut tr, t0 + Duration::from_millis(14_900), [Other, Other, Other, Other], None);
    assert!(tr.display_readonly(60)[3].ds_used, "sustained Other after Carried locks ds_used");
}

#[test]
fn ds_left_diamond_and_capsules_never_self_occlude_hook_or_unhook() {
    use std::time::Duration;
    use SurvivorHudStatus::*;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let det = HudGlyphDetector::load(&root.join("assets"));
    let hooked_glyph = image::open(root.join("assets/ui/killer_hud/hooked.png")).unwrap().to_luma8();

    let make_hud_frame = |slot2_hooked: bool| -> Frame {
        let mut frame = Frame::from_bgra(460, 1080, vec![28u8; 460 * 1080 * 4]);
        let raw = frame.bgra_mut();
        for (slot, &py) in REF_PORTRAIT_Y.iter().enumerate() {
            let py = py as i32;
            for dy in -30..=30 {
                for dx in -30..=30 {
                    if dx * dx + dy * dy <= 30 * 30 {
                        let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                        let y = (py + dy) as usize;
                        let off = (y * 460 + x) * 4;
                        let v = if dx * dx + dy * dy >= 25 * 25 { 34 } else if dx > 0 { 132 } else { 74 };
                        raw[off..off + 3].fill(v);
                        raw[off + 3] = 255;
                    }
                }
            }
            if slot2_hooked && slot == 2 {
                let left = REF_PORTRAIT_X as i32 - hooked_glyph.width() as i32 / 2;
                let top = py - hooked_glyph.height() as i32 / 2;
                for (gx, gy, p) in hooked_glyph.enumerate_pixels() {
                    if p[0] > 128 {
                        let off = ((top + gy as i32) as usize * 460 + (left + gx as i32) as usize) * 4;
                        raw[off..off + 3].fill(248);
                    }
                }
            }
            let ny = py + 13;
            for x in (188..264).step_by(3) {
                for dy in -2i32..=2 {
                    let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                    let v = if dy == 0 { 242 } else { 32 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        frame
    };

    let hooked_frame = make_hud_frame(true);
    let unhooked_frame = make_hud_frame(false);
    let game = Some(crate::capture::WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1920, height: 1080 });

    for &(style, scale) in &[(0, 70), (0, 100), (0, 140), (1, 100)] {
        let mut cfg = Config::default();
        cfg.ds_style = style;
        cfg.ds_position_mode = 0;
        cfg.ds.scale = scale;
        cfg.exclude_from_capture = false;

        let mut tr = DsTracker::new();
        let t0 = Instant::now();
        // Step 1: Hooked detected cleanly -> DS overlay stays hidden while hooked (no КРЮК badge)
        for step_i in 0..3 {
            let (st, sc, occ, vis, _) =
                det.scan_frame_with_strength_masked_ex(&hooked_frame, 100, &[], tr.hooked_slots());
            assert!(vis && st[2] == Hooked && !occ[2], "style={style} scale={scale}: initial hook must detect");
            tr.update_at_ex(t0 + Duration::from_millis(step_i * 180), st, sc, occ, vis, true, None);
        }
        let disp_hooked = tr.display_readonly(60);
        assert!(!disp_hooked[2].active, "style={style} scale={scale}: DS must NOT start while still hooked");
        assert_eq!(disp_hooked[2].last_status, Hooked);
        assert!(
            render_ds_overlay(&cfg, &disp_hooked, game).is_none(),
            "style={style} scale={scale}: DS must stay hidden while hooked when always_show_slots is false"
        );

        // Step 2: Even when DS overlay IS visible (e.g. always_show_slots enabled or another slot counting down),
        // feeding its padded rect back as excluded_rects must never occlude Hooked!
        cfg.ds_always_show_slots = true;
        let (pm, ox, oy) = render_ds_overlay(&cfg, &disp_hooked, game).expect("DS renders when always_show_slots=true");
        let own_rects = [(ox - 2, oy - 2, pm.width() as i32 + 4, pm.height() as i32 + 4)];

        // Stay hooked for 10 frames WITH our own overlay rect active -> MUST remain Hooked and NEVER start DS!
        for step_i in 0..10 {
            let (st, sc, occ, vis, _) =
                det.scan_frame_with_strength_masked_ex(&hooked_frame, 100, &own_rects, tr.hooked_slots());
            assert!(vis, "style={style} scale={scale}: HUD must stay visible while hooked");
            assert_eq!(st[2], Hooked, "style={style} scale={scale}: own DS overlay must NEVER mask Hooked on hook!");
            tr.update_at_ex(t0 + Duration::from_millis(1000 + step_i * 140), st, sc, occ, vis, true, None);
            assert!(!tr.display_readonly(60)[2].active, "style={style} scale={scale}: DS must NEVER start on hook!");
        }

        // Step 3: Survivor unhooks WITH our own overlay rect still active -> DS MUST start!
        for step_i in 0..4 {
            let (st, sc, occ, vis, _) =
                det.scan_frame_with_strength_masked_ex(&unhooked_frame, 100, &own_rects, tr.hooked_slots());
            assert!(vis, "style={style} scale={scale}: HUD must remain visible on unhook!");
            assert_eq!(st[2], Other, "style={style} scale={scale}: unhook must read as Other");
            tr.update_at_ex(t0 + Duration::from_millis(3000 + step_i * 140), st, sc, occ, vis, true, None);
        }
        assert!(
            tr.display_readonly(60)[2].active,
            "style={style} scale={scale}: unhook MUST start DS 60s countdown!"
        );
    }
}

#[test]
fn ds_fast_65ms_scan_rejects_hook_flicker_and_carried_hook_crossfade_and_occluded_slot() {
    use std::time::Duration;
    use SurvivorHudStatus::*;

    let t0 = Instant::now();
    let mut tr = DsTracker::new();

    // Enter Hooked on slot 1
    tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(65), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));

    // 1. 4 consecutive 65ms frames (195ms) of Stage-2 Entity claw flicker (Other) -> back to Hooked:
    //    MUST NOT start DS on the hook!
    for i in 0..4 {
        tr.update_at_ex(
            t0 + Duration::from_millis(500 + i * 65),
            [Other, Other, Other, Other],
            [0.2; 4],
            [false; 4],
            true,
            true,
            Some(0),
        );
    }
    tr.update_at_ex(t0 + Duration::from_millis(800), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    assert!(!tr.display_readonly(60)[1].active, "200ms Stage-2 claw flicker must NOT start DS on hook");

    // 2. Occluded slot while hooked (even for 2 full seconds!) -> holds Hooked, NEVER starts DS!
    for i in 0..10 {
        tr.update_at_ex(
            t0 + Duration::from_millis(1200 + i * 200),
            [Other, Other, Other, Other],
            [0.0; 4],
            [false, true, false, false],
            true,
            true,
            Some(0),
        );
    }
    assert!(!tr.display_readonly(60)[1].active, "occluded portrait must hold Hooked and never trigger DS");
    assert_eq!(tr.display_readonly(60)[1].last_status, Hooked);

    // 3. Genuine unhook (>= 320ms continuous Other) starts DS cleanly
    for i in 0..6 {
        tr.update_at_ex(
            t0 + Duration::from_millis(4000 + i * 80),
            [Other, Other, Other, Other],
            [0.1; 4],
            [false; 4],
            true,
            true,
            Some(0),
        );
    }
    assert!(tr.display_readonly(60)[1].active, "real unhook must start DS");

    // 4. Killer picks up survivor (Carried), walks to hook, and hooking animation crossfades
    //    Carried -> Other (260ms) -> Hooked while obs is None: MUST NOT falsely lock ds_used = true!
    for i in 0..3 {
        tr.update_at_ex(
            t0 + Duration::from_millis(10_000 + i * 80),
            [Other, Carried, Other, Other],
            [0.9; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    // 260ms icon crossfade as Other right before Hooked icon fades in
    for i in 0..4 {
        tr.update_at_ex(
            t0 + Duration::from_millis(13_000 + i * 65),
            [Other, Other, Other, Other],
            [0.1; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    // Hooked icon appears 350ms later -> cancels pending ds_used confirmation!
    for i in 0..3 {
        tr.update_at_ex(
            t0 + Duration::from_millis(13_350 + i * 65),
            [Other, Hooked, Other, Other],
            [0.9; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    assert!(!tr.display_readonly(60)[1].ds_used, "Carried->Other->Hooked crossfade must NOT lock ds_used!");

    // Second unhook must still work!
    for i in 0..6 {
        tr.update_at_ex(
            t0 + Duration::from_millis(18_000 + i * 80),
            [Other, Other, Other, Other],
            [0.1; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    assert!(tr.display_readonly(60)[1].active, "2nd unhook must still trigger DS when 1st hook had no DS proc");
}

#[test]
fn ds_suppresses_post_gap_fake_unhook_ignores_expired_fade_and_tracks_hidden_duration() {
    use std::time::Duration;
    use SurvivorHudStatus::*;

    let t0 = Instant::now();
    let mut tr = DsTracker::new();
    tr.set_duration_sec(60);

    // 1. Survivor is Hooked, then match ends / HUD disappears for 700ms, then returns as Other:
    //    post-gap 1.2s unhook suppression must prevent fake DS activation!
    tr.update_at_ex(t0, [Hooked, Other, Other, Other], [0.9; 4], [false; 4], true, true, None);
    tr.update_at_ex(t0 + Duration::from_millis(120), [Hooked, Other, Other, Other], [0.9; 4], [false; 4], true, true, None);
    assert!(!tr.has_visible_state());
    assert!(tr.has_any_match_state());
    // HUD disappears for 700ms
    tr.update_at_ex(t0 + Duration::from_millis(400), [Other; 4], [0.0; 4], [false; 4], false, true, None);
    tr.update_at_ex(t0 + Duration::from_millis(1100), [Other; 4], [0.0; 4], [false; 4], false, true, None);
    // HUD returns with Other for 600ms (still inside 1.2s suppression window)
    for i in 0..5 {
        tr.update_at_ex(
            t0 + Duration::from_millis(1200 + i * 120),
            [Other; 4],
            [0.1; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    assert!(!tr.display_readonly(60)[0].active, "post-HUD-gap Hooked->Other must NOT start fake DS");

    // 2. Carried -> Other during expired fade window (seconds 60.5..62.0 — inside the old +3s grace!)
    //    must NOT lock ds_used when pickup started AFTER DS expired!
    tr.clear();
    tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(120), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    for i in 0..5 {
        tr.update_at_ex(t0 + Duration::from_millis(1000 + i * 100), [Other; 4], [0.1; 4], [false; 4], true, true, Some(0));
    }
    assert!(tr.display_readonly(60)[1].active);
    // Pickup starts at 60.6s after unhook (DS expired at 60s!): must NOT lock ds_used!
    tr.update_at_ex(t0 + Duration::from_millis(61_900), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(62_050), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(62_400), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
    tr.update_at_ex(t0 + Duration::from_millis(62_600), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
    assert!(!tr.display_readonly(60)[1].ds_used, "Carried->Other starting at 60.6s after DS expiry must NOT mark ds_used!");

    // 3. Pickup starting BEFORE expiry (59.0s) and finishing at 61.5s DOES count as DS stun!
    tr.clear();
    tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(120), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    for i in 0..5 {
        tr.update_at_ex(t0 + Duration::from_millis(1000 + i * 100), [Other; 4], [0.1; 4], [false; 4], true, true, Some(0));
    }
    tr.update_at_ex(t0 + Duration::from_millis(60_100), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(60_250), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
    tr.update_at_ex(t0 + Duration::from_millis(62_200), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
    tr.update_at_ex(t0 + Duration::from_millis(62_400), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
    assert!(tr.display_readonly(60)[1].ds_used, "Carried started at 59s and escaping as Obsession at 61s MUST mark ds_used!");
}

#[test]
fn single_survivor_1v1_hud_detects_slot0_and_gen_counter_but_rejects_lobby() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let det = HudGlyphDetector::load(&root.join("assets"));
    // 1. Dark flat Lobby frame -> rejected
    let lobby = Frame::from_bgra(1920, 1080, vec![22u8; 1920 * 1080 * 4]);
    assert!(!det.has_single_survivor_hud(&lobby, 100, &[]));

    // 2. Synthetic 1v1 Survivor HUD (slot 0 portrait + slot 0 nickname + bottom-left gen digit, slots 1..3 empty!)
    let mut bgra = vec![24u8; 1920 * 1080 * 4];
    let set_px = |buf: &mut [u8], x: usize, y: usize, b: u8, g: u8, r: u8| {
        let i = (y * 1920 + x) * 4;
        buf[i] = b;
        buf[i + 1] = g;
        buf[i + 2] = r;
        buf[i + 3] = 255;
    };
    // Slot 0 portrait centered at (REF_PORTRAIT_X=128, REF_PORTRAIT_Y[0]=454)
    for dy in -26i32..=26 {
        for dx in -26i32..=26 {
            let d2 = dx * dx + dy * dy;
            if d2 <= 24 * 24 {
                let v = if ((dx + dy) & 4) == 0 { 165 } else { 55 };
                set_px(&mut bgra, (128 + dx) as usize, (454 + dy) as usize, v, v, v);
            }
        }
    }
    // Slot 0 nickname strokes centered at y = 454 + 13 = 467 (`x = 186..255`)
    for x in (186..255).step_by(5) {
        for y in 465..470 {
            set_px(&mut bgra, x, y, 225, 225, 225);
            set_px(&mut bgra, x + 1, y, 225, 225, 225);
        }
    }
    // Bottom-left generator digit strokes at x=85..145, y=812..844
    for y in (814..842).step_by(6) {
        for x in 90..135 {
            set_px(&mut bgra, x, y, 235, 235, 235);
            set_px(&mut bgra, x, y + 1, 235, 235, 235);
        }
    }
    let surv_1v1 = Frame::from_bgra(1920, 1080, bgra);
    let (_, _, generic_hud, strong_hud) = det.scan_frame_with_strength_masked(&surv_1v1, 100, &[]);
    assert!(!strong_hud, "1-slot HUD must not satisfy 3-slot strong_in_match_hud");
    let _ = generic_hud;
    assert!(
        det.has_single_survivor_hud(&surv_1v1, 100, &[]),
        "1v1 Survivor HUD (slot 0 + gen counter) MUST pass has_single_survivor_hud!"
    );
}

#[test]
fn winter_killer_lobby_sidebar_icons_and_snow_never_trigger_strong_hud() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let det = HudGlyphDetector::load(&root.join("assets"));

    // Reproduce the Winter Bone Chill Killer Lobby layout (1920x1080):
    // - 4 vertical colored sidebar icons at x=55..112 clipping ONLY the left quarter of
    //   the survivor portrait patches (x=84..172), while the right half (x=128..172) is dark lobby bg.
    // - Patchy snow + mud + campfire glow in the name strips (x=178..286) WITHOUT sharp letter strokes.
    let mut bgra = vec![24u8; 1920 * 1080 * 4];
    let set_px = |buf: &mut [u8], x: usize, y: usize, b: u8, g: u8, r: u8| {
        let i = (y * 1920 + x) * 4;
        buf[i] = b;
        buf[i + 1] = g;
        buf[i + 2] = r;
        buf[i + 3] = 255;
    };
    // Off-center left sidebar icons at x=55..112, y centered near each portrait row
    for &cy in &[454usize, 543, 630, 719] {
        for y in (cy - 28)..(cy + 28) {
            for x in 55..112 {
                let bright = ((x + y) & 8) == 0;
                let (b, g, r) = if bright { (215, 195, 175) } else { (45, 55, 70) };
                set_px(&mut bgra, x, y, b, g, r);
            }
        }
        // Smooth broad snow patch + dark mud in x=178..286 (triggers gray/bright_frac, NOT crisp text edges!)
        for y in (cy + 2)..(cy + 26) {
            for x in 178..286 {
                if x < 235 {
                    set_px(&mut bgra, x, y, 200, 195, 190); // flat snow drift
                } else {
                    set_px(&mut bgra, x, y, 40, 42, 46); // dark mud
                }
            }
        }
    }
    let winter_lobby = Frame::from_bgra(1920, 1080, bgra);
    let (_, _, _hud_vis, strong_hud) = det.scan_frame_with_strength_masked(&winter_lobby, 100, &[]);
    assert!(
        !strong_hud,
        "Off-center Winter Lobby sidebar icons + flat snow MUST NOT trigger strong_in_match_hud!"
    );
    assert!(
        !det.has_single_survivor_hud(&winter_lobby, 100, &[]),
        "Off-center Winter Lobby sidebar icons MUST NOT trigger has_single_survivor_hud!"
    );

    // Dark-on-dark Post-Match Scoreboard borders (dark grass + dark divider lines, ZERO bright letters)
    // MUST NOT spoof strong HUD or bottom-left generator counter edges!
    let mut dark_scoreboard = vec![68u8; 460 * 1080 * 4];
    let set_sb = |buf: &mut [u8], x: usize, y: usize, v: u8| {
        let i = (y * 460 + x) * 4;
        buf[i] = v;
        buf[i + 1] = v;
        buf[i + 2] = v;
        buf[i + 3] = 255;
    };
    for &cy in &[454usize, 543, 630, 719] {
        // Dark crest circle centered at x=128
        for dy in -24i32..=24 {
            for dx in -24i32..=24 {
                if dx * dx + dy * dy <= 22 * 22 {
                    let v = if ((dx + dy) & 4) == 0 { 115 } else { 32 };
                    set_sb(&mut dark_scoreboard, (128 + dx) as usize, (cy as i32 + dy) as usize, v);
                }
            }
        }
        // Dark horizontal border grooves inside x=178..286 (luma 22 against luma 68 -> NOT sunlit snow!)
        for y in (cy + 4..cy + 24).step_by(5) {
            for x in 178..286 {
                set_sb(&mut dark_scoreboard, x, y, 22);
            }
        }
    }
    // Dark grass blades at bottom-left y=790..866 (luma 24 against luma 68, zero white generator strokes)
    for y in (795..860).step_by(6) {
        for x in 70..190 {
            set_sb(&mut dark_scoreboard, x, y, 24);
        }
    }
    let sb_frame = Frame::from_bgra(460, 1080, dark_scoreboard);
    let (_, _, _, sb_strong) = det.scan_frame_with_strength_masked(&sb_frame, 100, &[]);
    assert!(!sb_strong, "Dark-on-dark scoreboard divider lines must NOT spoof strong_in_match_hud");
    assert!(
        !det.has_single_survivor_hud(&sb_frame, 100, &[]),
        "Dark grass blades at bottom-left must NOT spoof 1v1 single-survivor generator counter"
    );
}

#[test]
fn ds_five_second_esc_menu_preserves_active_timer_and_spent_flag() {
    use std::time::Duration;
    let mut tracker = DsTracker::new();
    let t0 = Instant::now();
    let hooked = [SurvivorHudStatus::Hooked, SurvivorHudStatus::Other, SurvivorHudStatus::Other, SurvivorHudStatus::Other];
    let other = [SurvivorHudStatus::Other; 4];
    let scores = [0.95, 0.0, 0.0, 0.0];

    // Hook slot 0 -> Unhook slot 0 -> starts 60s DS timer; mark slot 1 DS spent
    tracker.update_at_ex(t0, hooked, scores, [false; 4], true, true, None);
    tracker.update_at_ex(t0 + Duration::from_millis(150), hooked, scores, [false; 4], true, true, None);
    for i in 0..5 {
        tracker.update_at_ex(
            t0 + Duration::from_millis(1000 + i * 100),
            other,
            [0.0; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    tracker.ds_used[1] = true;
    assert!(tracker.any_active());
    assert!(tracker.has_any_match_state());

    // 5.5s Esc menu visit (HUD absent): MUST preserve active 60s DS timer AND spent ds_used flag!
    tracker.update_at_ex(t0 + Duration::from_secs(2), other, [0.0; 4], [false; 4], false, true, None);
    tracker.update_at_ex(t0 + Duration::from_millis(7500), other, [0.0; 4], [false; 4], false, true, None);
    assert!(tracker.any_active(), "5.5s Esc menu must NOT wipe active DS timer!");
    assert!(tracker.ds_used[1], "5.5s Esc menu must NOT wipe spent ds_used flag!");

    // Orphaned >= 12s HUD absence fallback still wipes cleanly
    tracker.update_at_ex(t0 + Duration::from_secs(15), other, [0.0; 4], [false; 4], false, true, None);
    assert!(!tracker.any_active(), "12s orphaned HUD absence must still clean up");
    assert!(!tracker.has_any_match_state());
}

#[test]
fn ds_overlay_stays_hidden_while_hooked_and_appears_only_after_unhook() {
    use std::time::Duration;
    use SurvivorHudStatus::*;

    let mut tr = DsTracker::new();
    let t0 = Instant::now();
    let game = Some(crate::capture::WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1920, height: 1080 });

    // 1. Survivor is Hooked -> internal match state tracks Hooked, but DS overlay MUST stay hidden
    //    (no "КРЮК"/"HOOK" label and no neon glow before unhook).
    tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, None);
    tr.update_at_ex(t0 + Duration::from_millis(120), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, None);
    assert!(tr.has_any_match_state(), "hooked survivor must still count as live match state");
    assert!(!tr.has_visible_state(), "hooked survivor without active DS timer must not be visible");

    let disp_hooked = tr.display_readonly(60);
    assert_eq!(disp_hooked[1].last_status, Hooked);
    assert!(!disp_hooked[1].active);

    let mut disp_other = disp_hooked;
    disp_other[1].last_status = Other;

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite, UiTheme::OverlayTools] {
        for style in [0, 1] {
            for lang in [UiLang::Ru, UiLang::En] {
                let mut cfg = Config::default();
                cfg.ui_theme = theme;
                cfg.ds_style = style;
                cfg.ui_lang = lang;
                cfg.ds_always_show_slots = false;
                assert!(
                    render_ds_overlay(&cfg, &disp_hooked, game).is_none(),
                    "DS overlay must remain hidden while hooked ({theme:?}, style={style}, {lang:?})"
                );

                // Even with always_show_slots enabled (both Perk Diamond and Capsule styles),
                // Hooked must render identically to an inactive slot (no "КРЮК"/"На крюке"/"Hooked" label or neon glow).
                cfg.ds_always_show_slots = true;
                let (pm_hooked, _, _) = render_ds_overlay(&cfg, &disp_hooked, game).unwrap();
                let (pm_other, _, _) = render_ds_overlay(&cfg, &disp_other, game).unwrap();
                assert_eq!(
                    pm_hooked.data(),
                    pm_other.data(),
                    "Hooked slot must not draw КРЮК/Hooked text or neon glow ({theme:?}, style={style}, {lang:?})"
                );
            }
        }
    }

    // 2. Survivor unhooks (>= 320ms continuous Other) -> DS timer starts and overlay appears!
    for i in 0..5 {
        tr.update_at_ex(
            t0 + Duration::from_millis(1000 + i * 100),
            [Other; 4],
            [0.1; 4],
            [false; 4],
            true,
            true,
            None,
        );
    }
    assert!(tr.has_visible_state(), "unhooked survivor with active DS timer must be visible");
    let disp_unhooked = tr.display_readonly(60);
    assert!(disp_unhooked[1].active);
    for style in [0, 1] {
        let mut cfg = Config::default();
        cfg.ds_style = style;
        cfg.ds_always_show_slots = false;
        let (pm, _, _) = render_ds_overlay(&cfg, &disp_unhooked, game)
            .expect("DS overlay must appear after unhook");
        assert!(pm.data().chunks_exact(4).any(|px| px[3] > 180));
    }
}
