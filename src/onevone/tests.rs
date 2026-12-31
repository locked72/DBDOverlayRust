use std::time::{Duration, Instant};

use crate::capture::Frame;

use super::hud_checks::{
    is_lobby_play_button_bar, is_menu_esc_bar, is_post_match_continue_bar, killer_match_hud_visible,
};
use super::logic::{AutoStartGate, OneVOneLogic, OneVOneState};

mod auto_start_tests {
    use super::*;

    #[test]
    fn killer_hud_from_the_recording_unblocks_the_armed_timer() {
        use crate::ds_tracker::HudGlyphDetector;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let frame_from_image = |mut rgba: image::RgbaImage| {
            for px in rgba.pixels_mut() { px.0.swap(0, 2); }
            Frame::from_bgra(rgba.width(), rgba.height(), rgba.into_raw())
        };
        let make_frame = |name, hud_pct| {
            let src = image::open(root.join(format!("tests/fixtures/1v1/{name}.png"))).unwrap().into_rgba8();
            let scale = f64::from(hud_pct) / 100.0;
            let w = (52.0 * scale).round() as u32;
            let h = (60.0 * scale).round() as u32;
            let x = (125.0 * scale).round() as i64 - i64::from(w / 2);
            let y = (1075.0 - 247.0 * scale).round() as i64 - i64::from(h / 2);
            let mut rgba = image::RgbaImage::from_pixel(460, 1080, image::Rgba([20, 20, 20, 255]));
            let patch = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut rgba, &patch, x, y);
            frame_from_image(rgba)
        };
        let names = ["killer-idle", "killer-before-attack", "killer-after-attack"];
        for hud_pct in [70, 85, 100] {
            let base = Instant::now();
            let mut gate = AutoStartGate::default();
            let mut timer = OneVOneLogic::new();
            timer.arm();
            for (index, name) in names.into_iter().enumerate() {
                let frame = make_frame(name, hud_pct);
                let (_, _, generic_hud) = glyphs.scan_frame(&frame, hud_pct);
                assert!(!generic_hud, "the hook counter cannot be treated as a portrait or nickname");
                assert!(killer_match_hud_visible(&frame, hud_pct), "HUD missed on {name} ({hud_pct}%)");
                if index == 2 {
                    gate.queue(1, base + Duration::from_millis(300));
                }
                if let Some(pressed_at) = gate.observe(
                    1,
                    base + Duration::from_millis(index as u64 * 240),
                    killer_match_hud_visible(&frame, hud_pct),
                ) {
                    assert!(timer.trigger_auto_start_at(pressed_at));
                }
            }
            assert_eq!(timer.state, OneVOneState::Running);
        }
        for name in [
            "tests/fixtures/bloodweb/10_3_0_level14.png",
            "tests/fixtures/teammate-perks/live-tabslice.png",
        ] {
            let image = image::open(root.join(name)).unwrap().into_rgba8();
            assert!(!killer_match_hud_visible(&frame_from_image(image), 100), "non-match HUD on {name}");
        }
    }

    #[test]
    fn match_input_waits_for_a_new_gameplay_frame_and_keeps_its_timestamp() {
        let mut gate = AutoStartGate::default();
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);

        gate.queue(1, at(0)); // Lobby click.
        assert_eq!(gate.observe(1, at(100), true), None);
        assert_eq!(gate.observe(1, at(100), true), None); // Cached copy of the same frame.
        assert!(!gate.can_queue(1, at(100)));
        assert_eq!(gate.observe(1, at(340), true), None);
        assert!(gate.can_queue(1, at(390)));
        gate.queue(1, at(400));
        assert_eq!(gate.observe(1, at(430), true), None);
        assert_eq!(gate.observe(1, at(640), true), Some(at(400)));
        assert_eq!(gate.observe(1, at(880), true), None);
    }

    #[test]
    fn loss_of_playable_hud_and_match_change_discard_the_click() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut gate = AutoStartGate::default();
        for epoch in 1..=2 {
            gate.observe(epoch, at(0), true);
            gate.observe(epoch, at(240), true);
            gate.queue(epoch, at(300));
            if epoch == 1 {
                assert_eq!(gate.observe(epoch, at(480), false), None); // Mori or exit.
                assert_eq!(gate.observe(epoch, at(600), true), None);
                assert_eq!(gate.observe(epoch, at(840), true), None);
            } else {
                assert_eq!(gate.observe(epoch + 1, at(480), true), None);
                assert_eq!(gate.observe(epoch + 1, at(720), true), None);
                assert!(!gate.can_queue(epoch + 1, at(1121)));
            }
        }
    }

    #[test]
    fn menu_esc_bar_and_modern_split_play_bar_block_non_match_screens_but_reject_straw() {
        // 1. Main Menu bottom-left `< QUIT [ESC]` pill on 460x1080 left strip -> detected!
        let mut menu_left = Frame::from_bgra(460, 1080, vec![28; 460 * 1080 * 4]);
        {
            let raw = menu_left.bgra_mut();
            // Crimson `<` chevron at x = 100..111, y = 992..1016
            for y in 992..1016usize {
                for x in 100..111usize {
                    let off = (y * 460 + x) * 4;
                    raw[off] = 28;
                    raw[off + 1] = 24;
                    raw[off + 2] = 175;
                }
            }
            // Bright white `QUIT [ESC]` strokes inside dark pill to the right (x = 122..230)
            for y in 996..1012usize {
                for x in (122..230usize).step_by(4) {
                    let off = (y * 460 + x) * 4;
                    raw[off] = 235;
                    raw[off + 1] = 235;
                    raw[off + 2] = 235;
                }
            }
        }
        assert!(is_menu_esc_bar(&menu_left), "bottom-left < QUIT [ESC] pill must be detected");

        // 2. Empty dark gameplay corner & solid red RPD floor -> rejected!
        let dark_gameplay = Frame::from_bgra(460, 1080, vec![22; 460 * 1080 * 4]);
        assert!(!is_menu_esc_bar(&dark_gameplay));
        let mut red_floor = Frame::from_bgra(460, 1080, vec![0; 460 * 1080 * 4]);
        for px in red_floor.bgra_mut().chunks_exact_mut(4) {
            px[0] = 25;
            px[1] = 20;
            px[2] = 165;
            px[3] = 255;
        }
        assert!(!is_menu_esc_bar(&red_floor));

        // 3. Modern Survivor Lobby split PLAY bar (dark left with white text + crimson right smear)
        let mut split_lobby = Frame::from_bgra(576, 194, vec![24; 576 * 194 * 4]);
        {
            let raw = split_lobby.bgra_mut();
            // Dark bar + white PLAY text at x = 120..220, y = 78..112 (2px letter stems)
            for y in 84..106usize {
                for x in (130..210usize).step_by(6) {
                    for dx in 0..2usize {
                        let off = (y * 576 + x + dx) * 4;
                        raw[off] = 235;
                        raw[off + 1] = 235;
                        raw[off + 2] = 235;
                    }
                }
            }
            // Crimson smear at x = 230..360, y = 78..112
            for y in 78..112usize {
                for x in 230..360usize {
                    let off = (y * 576 + x) * 4;
                    raw[off] = 22;
                    raw[off + 1] = 18;
                    raw[off + 2] = 148;
                }
            }
        }
        assert!(is_lobby_play_button_bar(&split_lobby), "modern dark-left + crimson-right PLAY bar must match");

        // 4. Rotten Fields golden-orange straw + dark bottom taskbar must NOT falsely match PLAY bar!
        let mut straw = Frame::from_bgra(576, 194, vec![0; 576 * 194 * 4]);
        {
            let raw = straw.bgra_mut();
            for y in 0..154usize {
                for x in 0..576usize {
                    let off = (y * 576 + x) * 4;
                    raw[off] = 48;
                    raw[off + 1] = 104;
                    raw[off + 2] = 152;
                    raw[off + 3] = 255;
                }
            }
            for y in 154..194usize {
                for x in 0..576usize {
                    let off = (y * 576 + x) * 4;
                    raw[off..off + 3].fill(20);
                    raw[off + 3] = 255;
                }
            }
        }
        assert!(!is_lobby_play_button_bar(&straw), "golden-orange Rotten Fields straw must NOT match PLAY bar");
    }
}


mod round_lifecycle_tests {
    use super::*;

    #[test]
    fn automatic_rounds_rearm_after_a_down_and_manual_stop() {
        let t0 = Instant::now();
        let mut timer = OneVOneLogic::new();
        assert!(timer.auto_arm_if_ready(t0));
        let started = t0 + Duration::from_secs(1);
        assert!(timer.trigger_auto_start_at(started));
        timer.arm();
        assert!(!timer.stop_on_down(true, 3, t0));
        let down = started + Duration::from_secs(5);
        assert!(timer.stop_on_down(true, 3, down));
        assert_eq!(timer.rounds[0].seconds, 5.0);
        assert!(!timer.auto_arm_if_ready(down + Duration::from_secs(1)));
        assert!(timer.auto_arm_if_ready(down + Duration::from_secs(2)));
        assert!(timer.trigger_auto_start_at(down + Duration::from_secs(3)));
        timer.stop_at(true, 3, "manual", down + Duration::from_secs(7));
        assert_eq!(timer.rounds[1].seconds, 4.0);
        assert!(timer.auto_arm_if_ready(down + Duration::from_secs(7)));
        assert!(timer.cancel_auto_round_on_match_end());
        assert_eq!(timer.state, OneVOneState::Idle);
        assert_eq!(timer.rounds.len(), 2);
    }
}


mod lobby_bar_tests {
    use super::*;

    fn fill_rect(buf: &mut [u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, b: u8, g: u8, r: u8) {
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                buf[i] = b;
                buf[i + 1] = g;
                buf[i + 2] = r;
                buf[i + 3] = 255;
            }
        }
    }

    #[test]
    fn lobby_play_button_bar_detects_crimson_button_and_rejects_gameplay_and_red_carpet() {
        let (w, h) = (576usize, 194usize);

        // 1. DBD 100% UI scale Killer/Survivor Lobby crimson PLAY bar with white letters + dark top/bottom margins
        let mut play_100 = vec![22u8; w * h * 4];
        fill_rect(&mut play_100, w, 90, 74, 510, 134, 26, 24, 165); // crimson bar
        for gx in (240..360).step_by(24) {
            fill_rect(&mut play_100, w, gx, 90, gx + 6, 118, 240, 240, 240); // white "PLAY" stems
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, play_100)),
            "100% UI scale crimson PLAY button must be detected"
        );

        // 2. DBD 70% UI scale narrower crimson READY bar (width 240px = 41.7% of crop)
        let mut play_70 = vec![20u8; w * h * 4];
        fill_rect(&mut play_70, w, 250, 96, 490, 142, 24, 22, 150);
        for gx in (320..420).step_by(20) {
            fill_rect(&mut play_70, w, gx, 108, gx + 5, 130, 235, 235, 235);
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, play_70)),
            "70% UI scale crimson READY button must be detected"
        );

        // 3. RPD red carpet extending to bottom screen edge + white perk icon -> MUST reject!
        let mut rpd_carpet = vec![28u8; w * h * 4];
        fill_rect(&mut rpd_carpet, w, 40, 82, 540, h, 24, 24, 140); // hits y = 93..100%!
        fill_rect(&mut rpd_carpet, w, 410, 100, 445, 135, 230, 230, 230); // perk white icon
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, rpd_carpet)),
            "Red floor/carpet reaching bottom screen edge must NOT falsely match Lobby PLAY bar"
        );

        // 4. Solid red wall / screen flash -> MUST reject!
        let mut red_wall = vec![0u8; w * h * 4];
        fill_rect(&mut red_wall, w, 0, 0, w, h, 20, 20, 160);
        fill_rect(&mut red_wall, w, 250, 90, 320, 110, 240, 240, 240);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, red_wall)),
            "Solid red wall/flash must NOT falsely match Lobby PLAY bar"
        );

        // 5. In-match 4-perk diamond (including pink/red perk diamond, width ~76px << 36% of 576px) -> MUST reject!
        let mut perks = vec![24u8; w * h * 4];
        fill_rect(&mut perks, w, 390, 72, 466, 136, 30, 22, 155); // single narrow perk diamond
        fill_rect(&mut perks, w, 418, 92, 438, 116, 235, 235, 235);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, perks)),
            "In-match perk diamond must NOT falsely match wide Lobby PLAY bar"
        );

        // 6. Dark blank frame -> MUST reject!
        assert!(!is_lobby_play_button_bar(&Frame::from_bgra(
            w as u32,
            h as u32,
            vec![12u8; w * h * 4]
        )));

        // 7. 32:9 ultrawide (`w = 1024, h = 194`) at 70% UI scale: button is still ~230px wide
        //    (height-scaled, only ~22% of ultrawide crop width) -> MUST still be detected!
        let uw_w = 1024usize;
        let mut uw_play_70 = vec![20u8; uw_w * h * 4];
        fill_rect(&mut uw_play_70, uw_w, 720, 96, 950, 142, 24, 22, 152);
        for gx in (780..890).step_by(20) {
            fill_rect(&mut uw_play_70, uw_w, gx, 108, gx + 5, 130, 235, 235, 235);
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(uw_w as u32, h as u32, uw_play_70)),
            "32:9 ultrawide 70% UI scale crimson PLAY bar must be detected"
        );

        // 8. Patch 10.3.2 false-positive regressions:
        //    (a) Glowing red perk diamond (~96px wide) with white icon inside and dark ground to the left
        //        (NO white PLAY text on the dark left half) -> MUST reject Path B!
        let mut red_perk_diamond = vec![20u8; w * h * 4];
        fill_rect(&mut red_perk_diamond, w, 343, 70, 439, 108, 22, 18, 155);
        fill_rect(&mut red_perk_diamond, w, 378, 82, 404, 98, 235, 235, 235);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, red_perk_diamond)),
            "Glowing crimson perk diamond with no white label to its left must NOT match Path B"
        );

        //    (b) Tall red wooden locker / crimson wall extending from y=30 down to bottom edge -> MUST reject Path A!
        let mut red_locker = vec![24u8; w * h * 4];
        fill_rect(&mut red_locker, w, 330, 30, 550, h, 26, 22, 152);
        fill_rect(&mut red_locker, w, 410, 136, 446, 158, 235, 235, 235);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, red_locker)),
            "Tall red locker wall reaching bottom edge must NOT match Path A"
        );

        // 9. Survivor Lobby READY split bar (crimson brush + white READY text on LEFT, dark tally box on RIGHT -> Path C!)
        let mut ready_split = vec![26u8; w * h * 4];
        fill_rect(&mut ready_split, w, 78, 82, 236, 124, 24, 20, 156); // 158px crimson left brush
        for gx in (96..186).step_by(10) {
            fill_rect(&mut ready_split, w, gx, 94, gx + 4, 114, 240, 240, 240); // white READY letters
        }
        fill_rect(&mut ready_split, w, 236, 82, 470, 124, 16, 16, 18); // dark tally right half
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, ready_split)),
            "Survivor Lobby READY bar (crimson left + dark tally right) must match Path C"
        );
    }

    #[test]
    fn menu_esc_bar_handles_campfire_embers_and_glowing_friends_red_brush_and_continue_vs_quit() {
        // 1. Survivor Lobby `< LEAVE PARTY [ESC]` with red campfire embers above the pill (must NOT break chevron bbox!)
        let mut surv_esc = Frame::from_bgra(460, 1080, vec![28; 460 * 1080 * 4]);
        {
            let raw = surv_esc.bgra_mut();
            // Red campfire glow/badge at y = 956..982 (above the pill)
            fill_rect(raw, 460, 62, 956, 148, 982, 24, 26, 160);
            // Compact crimson `<` chevron at x = 100..112, y = 998..1020
            fill_rect(raw, 460, 100, 998, 112, 1020, 26, 22, 172);
            // White `LEAVE PARTY [ESC]` text strokes on dark pill (x = 120..260)
            for x in (122..256).step_by(5) {
                fill_rect(raw, 460, x, 1002, x + 2, 1016, 236, 236, 236);
            }
        }
        assert!(
            is_menu_esc_bar(&surv_esc),
            "Campfire embers / red badges above bottom-left ESC pill must NOT prevent chevron detection"
        );

        // 2. Friends Panel bright glowing crimson `< BACK [ESC]` brush bar (Path B!)
        let mut friends_esc = Frame::from_bgra(460, 1080, vec![32; 460 * 1080 * 4]);
        {
            let raw = friends_esc.bgra_mut();
            fill_rect(raw, 460, 88, 986, 278, 1028, 22, 18, 178); // 190x42 bounded crimson brush bar
            for x in (106..244).step_by(6) {
                fill_rect(raw, 460, x, 998, x + 2, 1016, 242, 242, 242); // white `< BACK [ESC]` strokes
            }
        }
        assert!(
            is_menu_esc_bar(&friends_esc),
            "Friends Drawer glowing crimson `< BACK [ESC]` bar must match Path B"
        );

        // 3. Post-Match `CONTINUE |` button vs narrow mid-match `QUIT |` button
        let (w, h) = (576usize, 195usize);
        let mut cont = vec![64u8; w * h * 4];
        fill_rect(&mut cont, w, 300, 98, 474, 136, 20, 20, 22); // dark button box
        fill_rect(&mut cont, w, 466, 104, 472, 130, 20, 18, 168); // thin 6x26 crimson right bar
        for x in (348..444).step_by(6) {
            fill_rect(&mut cont, w, x, 110, x + 2, 124, 238, 238, 238); // ~96px wide `CONTINUE` label
        }
        assert!(
            is_post_match_continue_bar(&Frame::from_bgra(w as u32, h as u32, cont)),
            "Post-Match bottom-right `CONTINUE |` button must be detected"
        );

        let mut quit = vec![24u8; w * h * 4];
        fill_rect(&mut quit, w, 492, 110, 498, 136, 20, 18, 168); // thin 6x26 crimson right bar
        for x in (442..484).step_by(6) {
            fill_rect(&mut quit, w, x, 116, x + 2, 130, 238, 238, 238); // narrow ~42px `QUIT` label
        }
        assert!(
            !is_post_match_continue_bar(&Frame::from_bgra(w as u32, h as u32, quit)),
            "Narrow mid-match pause `QUIT |` button must NOT falsely match Post-Match CONTINUE bar"
        );

        // 4. Mid-match Cenobite Chain Hunt (blood-red diagonal barbed chains sweeping across dark
        //    perk diamonds with white icon detail in bottom-right corner) MUST NOT match CONTINUE!
        let mut cenobite = vec![22u8; w * h * 4];
        // Bright white perk-diamond strokes across the button box span
        for x in (348..444).step_by(6) {
            fill_rect(&mut cenobite, w, x, 110, x + 2, 124, 236, 236, 236);
        }
        // Diagonal red chain sweeping across the right side AND barbed red arcs above/below the perks
        for dy in 0..34usize {
            let cx = 458 + dy / 2;
            fill_rect(&mut cenobite, w, cx, 98 + dy, cx + 6, 100 + dy, 22, 18, 174);
        }
        fill_rect(&mut cenobite, w, 320, 94, 440, 100, 22, 18, 170);
        fill_rect(&mut cenobite, w, 330, 136, 450, 142, 22, 18, 170);
        assert!(
            !is_post_match_continue_bar(&Frame::from_bgra(w as u32, h as u32, cenobite)),
            "Diagonal red Cenobite chains wrapping around bottom-right perk diamonds must NOT falsely trigger Post-Match CONTINUE"
        );
    }

    #[test]
    fn patch_10_3_killer_hook_counter_template_matches_across_hud_scales() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let hook_tpl = image::open(root.join("assets/ui/hud/killer-hook-counter-v103.png"))
            .unwrap()
            .into_rgba8();
        for hud_pct in [70, 85, 100] {
            let scale = f64::from(hud_pct) / 100.0;
            let w = (30.0 * scale).round() as u32;
            let h = (42.0 * scale).round() as u32;
            let x = (125.0 * scale).round() as i64 - i64::from(w / 2);
            let y = (1075.0 - 247.0 * scale).round() as i64 - i64::from(h / 2);
            let mut rgba = image::RgbaImage::from_pixel(460, 1080, image::Rgba([28, 28, 28, 255]));
            let patch = image::imageops::resize(&hook_tpl, w, h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut rgba, &patch, x, y);
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            let frame = Frame::from_bgra(rgba.width(), rgba.height(), rgba.into_raw());
            assert!(
                killer_match_hud_visible(&frame, hud_pct),
                "Patch 10.3 hook-counter icon must match at {hud_pct}% HUD scale"
            );
        }
    }

    #[test]
    fn menu_esc_bar_rejects_survivor_visceral_addons_and_accepts_real_esc_fixtures() {
        // 1. Exact Bug #7 reproduction (100% HUD scale): crimson Visceral upper addon (Syringe)
        //    at x=106..144, y=932..970 where the diagonal white syringe splits the bottom-right
        //    crimson corner into a compact ~18x15px triangle protruding past y=955, immediately
        //    left of the bright white Ranger Med-Kit (x=174..258, y=924..1018) on dark shack floor.
        let mut upper_visceral = Frame::from_bgra(460, 1080, vec![24; 460 * 1080 * 4]);
        {
            let raw = upper_visceral.bgra_mut();
            fill_rect(raw, 460, 106, 932, 144, 970, 26, 22, 178);
            // Diagonal white syringe cutting from bottom-left to top-right through y=970,
            // leaving a <=26px-wide bottom-right crimson corner protruding past y=955.
            for d in 0..38usize {
                let sx0 = 106 + d.saturating_sub(4);
                let sx1 = (106 + d + 12).min(144);
                let sy = 969 - d;
                fill_rect(raw, 460, sx0, sy, sx1, sy + 1, 238, 238, 238);
            }
            // Tall white Med-Kit + charge arc strokes spanning y=924..1018
            for x in (176..256).step_by(6) {
                fill_rect(raw, 460, x, 924, x + 2, 1014, 236, 236, 236);
            }
        }
        assert!(
            !is_menu_esc_bar(&upper_visceral),
            "Upper Visceral red survivor addon + Med-Kit must NOT trigger is_menu_esc_bar"
        );

        // 2. Lower Visceral red survivor addon (Slot 2, e.g. Brand New Part / Syringe) sitting
        //    directly at y=984..1016 where a bright white icon splits left/right crimson halves
        //    (x=106..118 and x=132..144) beside a tall white item box (x=176..256, y=924..1018).
        let mut lower_visceral = Frame::from_bgra(460, 1080, vec![24; 460 * 1080 * 4]);
        {
            let raw = lower_visceral.bgra_mut();
            fill_rect(raw, 460, 106, 984, 118, 1016, 26, 22, 178);
            fill_rect(raw, 460, 132, 984, 144, 1016, 26, 22, 178);
            fill_rect(raw, 460, 118, 986, 132, 1014, 238, 238, 238);
            for x in (176..256).step_by(6) {
                fill_rect(raw, 460, x, 924, x + 2, 1018, 236, 236, 236);
            }
        }
        assert!(
            !is_menu_esc_bar(&lower_visceral),
            "Lower Slot-2 Visceral red survivor addon + item box must NOT trigger is_menu_esc_bar"
        );

        // 3. Borgo red floor/ember patch (x=106..118, y=990..1012) immediately left of a tall
        //    white survivor Med-Kit (x=176..256, y=924..1018) over dark shadow -> MUST reject!
        let mut borgo_medkit = Frame::from_bgra(460, 1080, vec![24; 460 * 1080 * 4]);
        {
            let raw = borgo_medkit.bgra_mut();
            fill_rect(raw, 460, 106, 990, 118, 1012, 26, 22, 174);
            for x in (176..256).step_by(6) {
                fill_rect(raw, 460, x, 924, x + 2, 1018, 236, 236, 236);
            }
        }
        assert!(
            !is_menu_esc_bar(&borgo_medkit),
            "Red Borgo wood/ember patch beside tall white survivor Med-Kit must NOT match < BACK [ESC]"
        );

        // 4. Real 1080p DBD screenshots containing `< BACK [ESC]` MUST still match!
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for rel in [
            "tests/fixtures/bloodweb/10_3_0_level14.png",
            "tests/fixtures/bloodweb/10_3_0_level45.png",
            "tests/fixtures/bloodweb/native_ready.png",
        ] {
            let mut rgba = image::open(root.join(rel)).unwrap().into_rgba8();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            let frame = Frame::from_bgra(rgba.width(), rgba.height(), rgba.into_raw());
            assert!(
                is_menu_esc_bar(&frame),
                "Real DBD screenshot {rel} with `< BACK [ESC]` MUST be detected"
            );
        }

        for rel in [
            "tests/fixtures/teammate-perks/10_3_duplicate_portraits_hud.png",
            "tests/fixtures/teammate-perks/live-hudslice.png",
            "tests/fixtures/teammate-perks/live-hudslice-injured.png",
        ] {
            let mut rgba = image::open(root.join(rel)).unwrap().into_rgba8();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            let frame = Frame::from_bgra(rgba.width(), rgba.height(), rgba.into_raw());
            assert!(
                !is_menu_esc_bar(&frame),
                "Real live gameplay HUD screenshot {rel} MUST NOT trigger is_menu_esc_bar"
            );
        }

        // 5. 70% and 115% UI scale `< BACK [ESC]` pills MUST still match!
        let mut esc_70 = Frame::from_bgra(460, 1080, vec![26; 460 * 1080 * 4]);
        {
            let raw = esc_70.bgra_mut();
            fill_rect(raw, 460, 82, 1020, 91, 1034, 26, 22, 176);
            for x in (98..206).step_by(5) {
                fill_rect(raw, 460, x, 1022, x + 2, 1032, 236, 236, 236);
            }
        }
        assert!(
            is_menu_esc_bar(&esc_70),
            "70% UI scale `< BACK [ESC]` pill must be detected"
        );

        let mut esc_115 = Frame::from_bgra(460, 1080, vec![26; 460 * 1080 * 4]);
        {
            let raw = esc_115.bgra_mut();
            fill_rect(raw, 460, 106, 982, 119, 1006, 26, 22, 176);
            for x in (128..264).step_by(5) {
                fill_rect(raw, 460, x, 986, x + 2, 1002, 236, 236, 236);
            }
        }
        assert!(
            is_menu_esc_bar(&esc_115),
            "115% UI scale `< BACK [ESC]` pill must be detected"
        );
    }
}