use std::path::Path;
use std::time::{Duration, Instant};

use crate::capture::Frame;
use crate::config::Config;
use crate::cv_util::hud_y_px;
use crate::diag_log::PabloOutcome;
use crate::ds_tracker::{SurvivorHudStatus, REF_HEIGHT, REF_PORTRAIT_X, REF_PORTRAIT_Y};
use crate::vision::resize_bgra;

use super::detector::{local_survivor_health, ChaseDetector, LocalHealth};
use super::render::render_chase_timer_overlay;
use super::timer::{ChaseBreakdown, ChaseEvent, ChaseResult, ChaseTimerState};


    #[test]
    fn animated_hud_horns_start_and_stop_the_pablo_timer() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });
        let mut idle = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        // Give the HUD detector realistic survivor nickname patches across slots 1 & 2.
        for &slot_y in &[553usize, 640usize] {
            for y in slot_y..(slot_y + 8) {
                for x in 190..220 {
                    let offset = (y * 1920 + x) * 4;
                    idle.bgra_mut()[offset..offset + 4].fill(255);
                }
            }
        }
        let frame_with_horns = |slots: &[usize], shift: u32| {
            let mut frame = idle.clone();
            let raw = frame.bgra_mut();
            for &slot in slots {
                let y0 = REF_PORTRAIT_Y[slot] as u32 - 72 + ChaseDetector::HORN_Y as u32;
                for ((i, template), x0) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                    let x0 = (56 + x0 + if i == 0 { -(shift as i32) } else { shift as i32 }) as u32;
                    for (x, y, pixel) in template.enumerate_pixels() {
                        let offset = (((y0 + y) * 1920 + x0 + x) * 4) as usize;
                        raw[offset..offset + 4].fill(112 + pixel[0] / 7);
                    }
                }
            }
            frame
        };

        let mut detector = ChaseDetector::load(root);
        for shift in [0, 4, 0, 4] {
            let frame = frame_with_horns(&[1], shift);
            let (_, _, hud_visible) = glyphs.scan_frame(&frame, 100);
            assert!(hud_visible);
            assert_eq!(detector.update(&frame, 100, hud_visible), ChaseEvent::None);
        }
        for slots in [&[0][..], &[0, 1][..]] {
            detector.reset();

            let mut timer = ChaseTimerState::new();
            let start = Instant::now() - Duration::from_secs(1);
            for (sample, shift) in [0, 4, 0].into_iter().enumerate() {
                let frame = frame_with_horns(slots, shift);
                let (_, _, hud_visible) = glyphs.scan_frame(&frame, 100);
                let (left, right, aligned, _, _, _) = detector.sample_own_horns(&frame, 100, 1.0).unwrap();
                let event = detector.update_with_health(
                    &frame, 100, hud_visible, SurvivorHudStatus::Other, start + Duration::from_millis(sample as u64 * 80),
                ).0;
                let evidence = (left, right, aligned, detector.moving_hits.len());
                if sample < 2 {
                    assert_eq!(event, ChaseEvent::None);
                } else {
                    assert_eq!(event, ChaseEvent::Started, "{evidence:?}");
                    assert!(timer.on_chase_started());
                }
            }

            // Brief loss of the horns must leave the timer running.
            assert_eq!(detector.update(&idle, 100, true), ChaseEvent::None);
            assert!(timer.running);
            detector.last_chase_evidence = Some(Instant::now() - (ChaseDetector::HORN_LOSS_TIMEOUT + Duration::from_millis(100)));
            timer.started_at = Some(Instant::now() - Duration::from_secs(6));
            assert!(matches!(detector.update(&idle, 100, true), ChaseEvent::Ended(_)));
            assert!(timer.on_chase_ended());
            assert!(!timer.running);
            assert_eq!(timer.history.len(), 1);
        }
    }

    #[test]
    fn strong_horns_start_pablo_when_hud_names_are_unreadable_or_animation_is_static() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut idle = hud_fixture(root, "live-hudslice.png");
        for row in idle.bgra_mut().chunks_exact_mut(4) {
            row[..3].fill(95);
        }
        let mut static_horns = idle.clone();
        let template_y = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as u32;
        for (side, template_x) in ["left", "right"].into_iter().zip(ChaseDetector::HORN_X) {
            let tpl = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap().to_luma8();
            let bgra = tpl.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            let patch = Frame::from_bgra(tpl.width(), tpl.height(), bgra);
            paste_hud_patch(&mut static_horns, &patch, (56 + template_x) as usize, template_y as usize);
        }
        let now = Instant::now();
        let mut probe = ChaseDetector::load(root);
        let (left, right, aligned, _, _, _) = probe.sample_own_horns(&static_horns, 100, 1.0).unwrap();
        assert!(aligned && left.min(right) >= 0.58, "test frame {left:.2} {right:.2}, aligned={aligned} {}x{}", idle.width, idle.height);
        for hud_visible in [false, true] {
            let mut detector = ChaseDetector::load(root);
            for ms in [0, 160, 320, 480] {
                let (event, _) = detector.update_with_health(
                    &idle, 100, hud_visible, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
                );
                assert_eq!(event, ChaseEvent::None);
            }
            for (ms, expected) in [(640, ChaseEvent::None), (800, ChaseEvent::Started), (960, ChaseEvent::None)] {
                let (event, sample) = detector.update_with_health(
                    &static_horns, 100, hud_visible, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
                );
                assert_eq!(event, expected, "{sample:?}");
            }
            assert_eq!(detector.chase_started_at, Some(now + Duration::from_millis(640)));
        }
        let obsession_hud = hud_fixture(root, "10_3_duplicate_portraits_hud.png");
        let mut detector = ChaseDetector::load(root);
        for ms in [0, 160, 320, 480] {
            assert_eq!(detector.update_with_health(
                &obsession_hud, 100, true, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
            ).0, ChaseEvent::None, "the permanent white obsession ring is not a chase");
        }
    }

    #[test]
    fn detector_events_leave_manual_timing_alone() {
        let mut timer = ChaseTimerState::new();
        timer.toggle_manual();
        assert!(!timer.on_chase_started());
        assert!(!timer.on_chase_ended());
        assert!(!timer.on_chase_ended_after(ChaseResult {
            total_sec: 55.0,
            breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 38.0, after_sec: 17.0 }),
        }));
        timer.clear_history();
        assert!(timer.running);
        assert!(timer.finish());
        assert_eq!(timer.last_breakdown_label(false), None);
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended());
        assert!(!timer.running);
    }

    #[test]
    fn saves_only_the_three_latest_completed_chases() {
        let mut timer = ChaseTimerState::new();
        for seconds in 5..9 {
            assert!(timer.on_chase_started());
            timer.started_at = Some(Instant::now() - Duration::from_secs(seconds));
            assert!(timer.on_chase_ended());
        }
        let seconds: Vec<_> = timer.history.iter().map(|t| t.total_sec.round() as u64).collect();
        assert_eq!(seconds, [8, 7, 6]);
        assert!(timer.on_chase_started_at(Instant::now() - ChaseDetector::HORN_LOSS_TIMEOUT));
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(0.0)));
        assert_eq!(timer.current_sec(), 0.0);
        assert_eq!(timer.history[0].total_sec.round(), 8.0);
    }

    #[test]
    fn muted_hud_idle_to_chase_starts_within_130ms_at_fast_poll_rate() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        // Build realistic indoor HUD (`bg = 96`) with muted semi-transparent gray nicknames (`RGB = 136`)
        // that previously failed `hud_visible` (`< 145`) and stalled Pablo startup!
        let mut idle = Frame::from_bgra(500, 1080, vec![96u8; 500 * 1080 * 4]);
        for &py in &REF_PORTRAIT_Y[1..4] {
            let y_text = py as usize + 13;
            for x in (188..252).step_by(3) {
                for dy in 0..2usize {
                    let off = ((y_text + dy) * 500 + x) * 4;
                    idle.bgra_mut()[off..off + 3].fill(136);
                    idle.bgra_mut()[off + 3] = 255;
                }
            }
        }
        let make_chase = |shift: i32| -> Frame {
            let mut f = idle.clone();
            let raw = f.bgra_mut();
            let y0 = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as usize;
            for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                let x0 = (56 + base_x + if i == 0 { -shift } else { shift }) as usize;
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    let off = ((y0 + ty as usize) * 500 + (x0 + tx as usize)) * 4;
                    let v = 98 + (px[0] / 7); // modest horn score (~0.44 < 0.54) so motion path is exercised!
                    raw[off..off + 3].fill(v);
                    raw[off + 3] = 255;
                }
            }
            f
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        // Feed 4 idle frames first (`prev_horn_white` populated with zeros in horn area)
        for step in 0..4u64 {
            let (_, _, vis) = glyphs.scan_frame(&idle, 100);
            assert!(vis, "muted indoor nicknames must report HUD visible");
            let (ev, _) = det.update_with_health(&idle, 100, vis, SurvivorHudStatus::Other, t0 + Duration::from_millis(step * 65));
            assert_eq!(ev, ChaseEvent::None);
        }

        // Chase begins at +260ms: t=+260ms (appear), t=+325ms (+65ms), t=+390ms (+130ms -> Started!)
        let chase_t0 = t0 + Duration::from_millis(260);
        assert_eq!(det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, chase_t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&make_chase(4), 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(65)).0, ChaseEvent::None);
        let (ev, diag) = det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(130));
        assert_eq!(ev, ChaseEvent::Started, "Pablo must start within 130ms of chase onset: {diag:?}");
    }

    fn hud_fixture(root: &Path, name: &str) -> Frame {
        let mut rgba = image::open(root.join("tests/fixtures/teammate-perks").join(name))
            .unwrap().to_rgba8();
        let (w, h) = rgba.dimensions();
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Frame::from_bgra(w, h, rgba.into_raw())
    }

    fn paste_hud_patch(frame: &mut Frame, patch: &Frame, x: usize, y: usize) {
        let stride = frame.width as usize * 4;
        let bgra = frame.bgra_mut();
        for (dy, row) in patch.rows().enumerate() {
            let start = (y + dy) * stride + x * 4;
            bgra[start..start + row.len()].copy_from_slice(row);
        }
    }

    #[test]
    fn reads_wound_only_on_own_hud_slot_and_at_different_hud_scales() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let injured_teammates = hud_fixture(root, "live-hudslice-injured.png");
        assert_eq!(
            local_survivor_health(&injured_teammates, 100, SurvivorHudStatus::Other),
            Some(LocalHealth::Healthy)
        );
        for slot_y in [REF_PORTRAIT_Y[1], REF_PORTRAIT_Y[2]] {
            let portrait = injured_teammates.crop(100, slot_y as i32 - 28, 56, 56);
            for (height, hud_pct) in [(1080, 100), (1080, 90), (1080, 80), (1080, 70), (1440, 100)] {
                let k = height as f32 / REF_HEIGHT * (hud_pct as f32 / 100.0);
                let half = (28.0 * k).round() as usize;
                let cx = (REF_PORTRAIT_X * k).round() as usize;
                let cy = hud_y_px(REF_PORTRAIT_Y[0], height as f32, hud_pct).round() as usize;
                let mut frame = Frame::from_bgra(300, height, vec![85; 300 * height as usize * 4]);
                let patch = resize_bgra(&portrait, (2 * half) as u32, (2 * half) as u32);
                paste_hud_patch(&mut frame, &patch, cx - half, cy - half);
                assert_eq!(local_survivor_health(&frame, hud_pct, SurvivorHudStatus::Other),
                    Some(LocalHealth::Injured), "height={height}, HUD={hud_pct}, source slot y={slot_y}");
            }
        }
        let flat_flash = Frame::from_bgra(300, 1080, [10, 20, 250, 255].repeat(300 * 1080));
        assert_eq!(local_survivor_health(&flat_flash, 100, SurvivorHudStatus::Other), None);
    }

    #[test]
    fn tracks_first_hit_across_horn_loss_and_records_down_at_first_confirmed_sample() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let mut down = healthy.clone();
        let glyph = image::open(root.join("assets/ui/killer_hud/dying.png")).unwrap().to_luma8();
        let data = glyph.pixels().flat_map(|p| [p[0], p[0], p[0], 255]).collect();
        let glyph = Frame::from_bgra(glyph.width(), glyph.height(), data);
        let empty = Frame::from_bgra(88, 88, vec![0; 88 * 88 * 4]);
        paste_hud_patch(&mut down, &empty, 84, 410);
        paste_hud_patch(&mut down, &glyph, 103, 444);

        let glyphs = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));
        let (statuses, _, visible) = glyphs.scan_frame(&down, 100);
        assert!(visible);
        assert_eq!(statuses[0], SurvivorHudStatus::Dying);

        // Teammate going down on slot 1 while local player stays healthy on slot 0:
        let mut teammate_down = healthy.clone();
        paste_hud_patch(&mut teammate_down, &empty, 84, 499);
        paste_hud_patch(&mut teammate_down, &glyph, 103, 533);
        let (tm_statuses, _, tm_vis) = glyphs.scan_frame(&teammate_down, 100);
        assert!(tm_vis);
        assert_eq!(tm_statuses[0], SurvivorHudStatus::Other);
        assert_eq!(tm_statuses[1], SurvivorHudStatus::Dying);

        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap().to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        for (initial, start_health) in [
            (&healthy, Some(LocalHealth::Healthy)),
            (&injured, Some(LocalHealth::Injured)),
        ] {
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            assert_eq!(get(&mut detector, &with_horns(initial, 0), 0, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(initial, 4), 80, SurvivorHudStatus::Other).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &with_horns(initial, 0), 160, SurvivorHudStatus::Other);
            assert_eq!(event, ChaseEvent::Started, "start_health={start_health:?}, {diag:?}");
            assert_eq!(detector.start_health, start_health);

            // Teammate hit & teammate down on slot 1..2 must neither end own chase nor record a hit.
            detector.last_chase_evidence = Some(start + Duration::from_millis(12_000));
            assert_eq!(get(&mut detector, &teammate_down, 12_160, tm_statuses[0]).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &teammate_down, 12_320, tm_statuses[0]).0, ChaseEvent::None);
            assert!(detector.in_chase && detector.first_hit_at.is_none());

            detector.last_chase_evidence = Some(start + Duration::from_millis(37_500));
            // A single red sample, a single bright red flash, or a brief missing HUD is insufficient to register a hit.
            let red_flash = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
            get(&mut detector, &red_flash, 37_580, SurvivorHudStatus::Other);
            get(&mut detector, &injured, 37_660, SurvivorHudStatus::Other);
            assert_eq!(detector.first_hit_at, None);
            detector.update_with_health(&healthy, 100, false, SurvivorHudStatus::Other,
                start + Duration::from_millis(37_820));
            get(&mut detector, &injured, 38_160, SurvivorHudStatus::Other);
            get(&mut detector, &injured, 38_320, SurvivorHudStatus::Other);
            assert!(detector.in_chase);
            assert_eq!(
                detector.first_hit_at,
                (start_health == Some(LocalHealth::Healthy)).then_some(start + Duration::from_millis(38_160))
            );

            detector.last_chase_evidence = Some(start + Duration::from_millis(54_900));
            assert_eq!(get(&mut detector, &down, 55_160, statuses[0]).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &down, 55_320, statuses[0]);
            let expected = ChaseResult {
                total_sec: 55.16,
                breakdown: Some(if start_health == Some(LocalHealth::Healthy) {
                    ChaseBreakdown::FirstHit { before_sec: 38.16, after_sec: 55.16 - 38.16 }
                } else { ChaseBreakdown::Down }),
            };
            assert_eq!(event, ChaseEvent::Ended(expected));
            assert_eq!(diag.outcome, PabloOutcome::EndedDown);
            assert!(!detector.in_chase);
            assert_eq!(get(&mut detector, &down, 55_480, statuses[0]).0, ChaseEvent::None);
            let mut timer = ChaseTimerState::new();
            assert!(timer.on_chase_started_at(start));
            assert!(timer.on_chase_ended_after(expected));
            assert_eq!(timer.history, [expected]);
            assert_eq!(timer.last_breakdown_label(false).as_deref(), if start_health == Some(LocalHealth::Healthy) {
                Some("До удара 0:38 · После удара 0:17")
            } else {
                Some("До падения 0:55")
            });
            for show_ms in [false, true] {
                let mut cfg = Config::default();
                cfg.timer_show_ms = show_ms;
                let mut check_timer = ChaseTimerState::new();
                assert!(check_timer.on_chase_started_at(start));
                assert!(check_timer.on_chase_ended_after(expected));
                let result_layer = render_chase_timer_overlay(&cfg, &check_timer);
                check_timer.last_result.breakdown = None;
                let total_only = render_chase_timer_overlay(&cfg, &check_timer);
                let (w, h) = (result_layer.width(), result_layer.height());
                assert!((82..96).any(|y| (20..249).any(|x| {
                    x < w && y < h && result_layer.pixel(x, y) != total_only.pixel(x, y)
                })), "the in-game result must render the breakdown below the total (show_ms={show_ms})");
            }
        }

        // Uncertain initial state (ambiguous dark portrait where `local_survivor_health` is `None`):
        // even if confirmed `Dying` ends the chase, breakdown must stay `None` (keep total duration only!).
        {
            let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 0), 0, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 4), 80, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 0), 160, SurvivorHudStatus::Other).0, ChaseEvent::Started);
            assert_eq!(detector.start_health, None);

            detector.last_chase_evidence = Some(start + Duration::from_millis(29_900));
            assert_eq!(get(&mut detector, &down, 30_160, statuses[0]).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &down, 30_320, statuses[0]);
            assert_eq!(event, ChaseEvent::Ended(ChaseResult { total_sec: 30.16, breakdown: None }));
            assert_eq!(diag.outcome, PabloOutcome::EndedDown);
        }

        // Hit-and-run: killer lands first hit at 38.0s and immediately breaks chase (horns vanish right on hit).
        // After 10s horn-loss timeout, total_sec excludes the 10s wait and preserves the FirstHit breakdown!
        {
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            let _ = get(&mut detector, &with_horns(&healthy, 0), 0, SurvivorHudStatus::Other);
            let _ = get(&mut detector, &with_horns(&healthy, 4), 80, SurvivorHudStatus::Other);
            assert_eq!(get(&mut detector, &with_horns(&healthy, 0), 160, SurvivorHudStatus::Other).0, ChaseEvent::Started);
            detector.last_chase_evidence = Some(start + Duration::from_millis(38_000));
            let _ = get(&mut detector, &injured, 38_160, SurvivorHudStatus::Other);
            let _ = get(&mut detector, &injured, 38_320, SurvivorHudStatus::Other);
            assert_eq!(detector.first_hit_at, Some(start + Duration::from_millis(38_160)));
            // At +8.0s (46_160ms), chase must still stay alive inside the 10s window!
            assert_eq!(get(&mut detector, &injured, 46_160, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert!(detector.in_chase);
            // 10s+ after 38_160ms -> ends at 48_300ms with total_sec == 38.16s (not 48.3s!) and FirstHit { 38.16, 0.0 }
            let (ev, _) = get(&mut detector, &injured, 48_300, SurvivorHudStatus::Other);
            assert_eq!(
                ev,
                ChaseEvent::Ended(ChaseResult {
                    total_sec: 38.16,
                    breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 38.16, after_sec: 0.0 }),
                })
            );
        }
    }

    #[test]
    fn hud_gaps_do_not_guess_first_hit_or_erase_confirmed_time_to_down() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut injured = hud_fixture(root, "live-hudslice-injured.png");
        let wound = injured.crop(100, 515, 56, 56);
        paste_hud_patch(&mut injured, &wound, 100, 426);
        let obscured = Frame::from_bgra(300, 1080, [10, 20, 250, 255].repeat(300 * 1080));
        assert_eq!(local_survivor_health(&obscured, 100, SurvivorHudStatus::Other), None);
        assert_eq!(
            local_survivor_health(&injured, 100, SurvivorHudStatus::Other),
            Some(LocalHealth::Injured),
        );

        for hud_visible_during_gap in [true, false] {
            for (initial_health, expected_breakdown) in [
                (LocalHealth::Healthy, None),
                (LocalHealth::Injured, Some(ChaseBreakdown::Down)),
            ] {
                let start = Instant::now();
                let mut detector = ChaseDetector::load(root);
                detector.in_chase = true;
                detector.chase_started_at = Some(start);
                detector.start_health = Some(initial_health);
                detector.last_chase_evidence = Some(start + Duration::from_secs(4));

                let mut observe = |frame: &Frame, millis, glyph, hud_visible| {
                    detector.update_with_health(
                        frame, 100, hud_visible, glyph, start + Duration::from_millis(millis),
                    ).0
                };
                for millis in (4160..=5280).step_by(160) {
                    assert_eq!(
                        observe(&obscured, millis, SurvivorHudStatus::Other, hud_visible_during_gap),
                        ChaseEvent::None,
                    );
                }
                for millis in [5440, 5600] {
                    assert_eq!(observe(&injured, millis, SurvivorHudStatus::Other, true), ChaseEvent::None);
                }
                assert_eq!(observe(&obscured, 5800, SurvivorHudStatus::Dying, true), ChaseEvent::None);
                assert_eq!(
                    observe(&obscured, 5960, SurvivorHudStatus::Dying, true),
                    ChaseEvent::Ended(ChaseResult { total_sec: 5.8, breakdown: expected_breakdown }),
                    "initial health={initial_health:?}, HUD visible during gap={hud_visible_during_gap}",
                );
            }
        }
    }

    #[test]
    fn pablo_full_chase_and_breakdown_work_across_all_hud_scales_and_1440p() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let ref_frame = hud_fixture(root, "live-hudslice-injured.png");
        let healthy_portrait = ref_frame.crop(100, 426, 56, 56);
        let injured_portrait = ref_frame.crop(100, 515, 56, 56);
        let dying_png = image::open(root.join("assets/ui/killer_hud/dying.png")).unwrap().to_luma8();
        let dying_bgra: Vec<u8> = dying_png.pixels().flat_map(|p| [p[0], p[0], p[0], 255]).collect();
        let dying_tpl = Frame::from_bgra(dying_png.width(), dying_png.height(), dying_bgra);
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });

        for (width, height, hud_pct) in [(1920u32, 1080u32, 100), (1920, 1080, 90), (1920, 1080, 80), (1920, 1080, 70), (2560, 1440, 85)] {
            let res_k = height as f32 / REF_HEIGHT;
            let hud_s = hud_pct as f32 / 100.0;
            let k = res_k * hud_s;
            let cx = (REF_PORTRAIT_X * k).round() as i32;
            let cy = hud_y_px(REF_PORTRAIT_Y[0], height as f32, hud_pct).round() as i32;
            let half_p = (28.0 * k).round() as u32;

            let stamp_nick = |frame: &mut Frame| {
                let nx0 = (195.0 * k).round() as usize;
                let nx1 = (230.0 * k).round() as usize;
                let raw = frame.bgra_mut();
                for &ref_y in &REF_PORTRAIT_Y[1..=2] {
                    let ny = hud_y_px(ref_y, height as f32, hud_pct) + 13.0 * k;
                    let ny0 = (ny - 4.0 * k).round().max(1.0) as usize;
                    let ny1 = (ny + 4.0 * k).round().max((ny0 + 2) as f32) as usize;
                    for y in ny0..ny1 {
                        for x in nx0..nx1 {
                            let off = (y * width as usize + x) * 4;
                            raw[off..off + 3].fill(250);
                            raw[off + 3] = 255;
                        }
                    }
                }
            };

            let build = |portrait: &Frame, shift_1080: Option<i32>| -> Frame {
                let mut frame = Frame::from_bgra(width, height, vec![95; (width * height * 4) as usize]);
                stamp_nick(&mut frame);
                let scaled_p = resize_bgra(portrait, half_p * 2, half_p * 2);
                paste_hud_patch(&mut frame, &scaled_p, (cx - half_p as i32) as usize, (cy - half_p as i32) as usize);
                if let Some(shift) = shift_1080 {
                    let reach = (72.0 * k).round();
                    let top_y = cy as f32 - reach;
                    let left_x = cx as f32 - reach;
                    for ((i, tpl), hx) in horn_pngs.iter().enumerate().zip(ChaseDetector::HORN_X) {
                        let s_x = hx + if i == 0 { -shift } else { shift };
                        let dst_x = (left_x + (s_x as f32 / 144.0) * (2.0 * reach)).round() as usize;
                        let dst_y = (top_y + (ChaseDetector::HORN_Y as f32 / 144.0) * (2.0 * reach)).round() as usize;
                        let tw = ((tpl.width as f32 * k).round() as u32).max(8);
                        let th = ((tpl.height as f32 * k).round() as u32).max(8);
                        let scaled_h = resize_bgra(tpl, tw, th);
                        paste_hud_patch(&mut frame, &scaled_h, dst_x, dst_y);
                    }
                }
                frame
            };

            let build_down = || -> Frame {
                let mut frame = Frame::from_bgra(width, height, vec![95; (width * height * 4) as usize]);
                stamp_nick(&mut frame);
                let half_patch = (44.0 * k).round() as i32;
                let patch_sz = (half_patch * 2) as u32;
                let empty = Frame::from_bgra(patch_sz, patch_sz, vec![0; (patch_sz * patch_sz * 4) as usize]);
                paste_hud_patch(&mut frame, &empty, (cx - half_patch) as usize, (cy - half_patch) as usize);
                let gw = ((dying_tpl.width as f32 * k).round() as u32).max(8);
                let gh = ((dying_tpl.height as f32 * k).round() as u32).max(8);
                let scaled_g = resize_bgra(&dying_tpl, gw, gh);
                let gx = (cx as f32 - (25.0 * k)).round() as usize;
                let gy = (cy as f32 - (10.0 * k)).round() as usize;
                paste_hud_patch(&mut frame, &scaled_g, gx, gy);
                frame
            };

            let down_frame = build_down();
            let (down_statuses, _, down_vis) = glyphs.scan_frame(&down_frame, hud_pct);
            assert!(down_vis, "HUD must be visible on down frame at scale={hud_pct}% {width}x{height}");
            assert_eq!(down_statuses[0], SurvivorHudStatus::Dying, "dying glyph must match at scale={hud_pct}% {width}x{height}");

            // Case A: Started Healthy -> Hit -> Down ("До удара 0:20 · После удара 0:15")
            let mut det = ChaseDetector::load(root);
            let start = Instant::now();
            let f_h0 = build(&healthy_portrait, Some(0));
            let (_, _, vis_h0) = glyphs.scan_frame(&f_h0, hud_pct);
            assert!(vis_h0, "HUD must be visible at scale={hud_pct}% {width}x{height}");
            let _ = det.update_with_health(&f_h0, hud_pct, vis_h0, SurvivorHudStatus::Other, start);
            let _ = det.update_with_health(&build(&healthy_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(120));
            let (ev_start, diag) = det.update_with_health(&f_h0, hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(240));
            assert_eq!(ev_start, ChaseEvent::Started, "scale={hud_pct}% {width}x{height}: {diag:?}");
            assert_eq!(det.start_health, Some(LocalHealth::Healthy), "scale={hud_pct}% {width}x{height}");
            let detected_at = det.chase_started_at.unwrap();

            det.last_chase_evidence = Some(start + Duration::from_millis(20_000));
            let _ = det.update_with_health(&build(&injured_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(20_240));
            let _ = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(20_400));
            assert_eq!(det.first_hit_at, Some(start + Duration::from_millis(20_240)), "scale={hud_pct}% {width}x{height}");

            det.last_chase_evidence = Some(start + Duration::from_millis(35_000));
            let _ = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(35_240));
            let (ev_end, _) = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(35_400));
            let total_sec = (start + Duration::from_millis(35_240)).duration_since(detected_at).as_secs_f64();
            let before_sec = (start + Duration::from_millis(20_240)).duration_since(detected_at).as_secs_f64();
            assert_eq!(
                ev_end,
                ChaseEvent::Ended(ChaseResult {
                    total_sec,
                    breakdown: Some(ChaseBreakdown::FirstHit { before_sec, after_sec: total_sec - before_sec }),
                }),
                "healthy chase breakdown failed at scale={hud_pct}% {width}x{height}"
            );

            // Case B: Started Injured -> Down ("До падения 0:18")
            det.reset();
            let _ = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start);
            let _ = det.update_with_health(&build(&injured_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(120));
            let (ev_inj_start, _) = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(240));
            assert_eq!(ev_inj_start, ChaseEvent::Started, "injured start failed at scale={hud_pct}% {width}x{height}");
            assert_eq!(det.start_health, Some(LocalHealth::Injured), "scale={hud_pct}% {width}x{height}");
            let detected_at = det.chase_started_at.unwrap();

            det.last_chase_evidence = Some(start + Duration::from_millis(18_000));
            let _ = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(18_240));
            let (ev_inj_end, _) = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(18_400));
            assert_eq!(
                ev_inj_end,
                ChaseEvent::Ended(ChaseResult {
                    total_sec: (start + Duration::from_millis(18_240)).duration_since(detected_at).as_secs_f64(),
                    breakdown: Some(ChaseBreakdown::Down),
                }),
                "injured chase breakdown failed at scale={hud_pct}% {width}x{height}"
            );
        }
    }

    #[test]
    fn active_chase_survives_bright_snow_backdrop_and_hit_flash_without_resetting() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        let make_scene = |bg_val: u8, shift: i32, draw_horns: bool| -> Frame {
            let mut frame = Frame::from_bgra(1920, 1080, vec![bg_val; 1920 * 1080 * 4]);
            let raw = frame.bgra_mut();
            // Survivor nicknames on slots 1 & 2 with realistic 1px dark drop-shadow so they're readable on both dark & snow maps
            for &y_base in &[552usize, 639usize] {
                for y in y_base..(y_base + 10) {
                    for x in 189..221 {
                        let off = (y * 1920 + x) * 4;
                        let is_text = (y_base + 1..y_base + 9).contains(&y) && (190..220).contains(&x);
                        let v = if is_text { 252 } else { 32 };
                        raw[off..off + 3].fill(v);
                        raw[off + 3] = 255;
                    }
                }
            }
            if draw_horns {
                let y0 = REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y;
                for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                    let x0 = 56 + base_x + if i == 0 { -shift } else { shift };
                    // First pass: dark HUD drop-shadow around horn stroke
                    for (tx, ty, px) in tpl.enumerate_pixels() {
                        if px[0] >= 90 {
                            for dy in -1i32..=1 {
                                for dx in -1i32..=1 {
                                    let sx = (x0 + tx as i32 + dx) as usize;
                                    let sy = (y0 + ty as i32 + dy) as usize;
                                    let off = (sy * 1920 + sx) * 4;
                                    raw[off..off + 3].fill(38);
                                }
                            }
                        }
                    }
                    // Second pass: bright white horn stroke
                    for (tx, ty, px) in tpl.enumerate_pixels() {
                        if px[0] >= 75 {
                            let sx = (x0 + tx as i32) as usize;
                            let sy = (y0 + ty as i32) as usize;
                            let off = (sy * 1920 + sx) * 4;
                            let v = 185 + (px[0] / 4);
                            raw[off..off + 3].fill(v);
                        }
                    }
                }
            }
            frame
        };

        let mut det = ChaseDetector::load(root);
        let mut timer = ChaseTimerState::new();

        // 1. Start chase on normal map (`bg = 95`)
        let start = Instant::now() - Duration::from_secs(1);
        for (idx, shift) in [0, 4, 0].into_iter().enumerate() {
            let f = make_scene(95, shift, true);
            let (_, _, hud_vis) = glyphs.scan_frame(&f, 100);
            assert!(hud_vis);
            let ev = det.update_with_health(
                &f, 100, hud_vis, SurvivorHudStatus::Other, start + Duration::from_millis(idx as u64 * 80),
            ).0;
            if idx == 2 {
                assert_eq!(ev, ChaseEvent::Started);
                assert!(timer.on_chase_started());
            }
        }

        // 2. Player turns camera into bright Ormond snow (`bg = 240`) for > 3.5 seconds while still in chase!
        det.last_chase_evidence = Some(Instant::now() - Duration::from_millis(1700));
        det.hud_hidden_since = Some(Instant::now() - Duration::from_millis(3200));
        for shift in [4, 0, 4, 0] {
            let snow = make_scene(240, shift, true);
            let (_, _, hud_vis) = glyphs.scan_frame(&snow, 100);
            assert!(hud_vis, "HUD must remain detected on bright snow maps!");
            let ev = det.update(&snow, 100, hud_vis);
            assert_eq!(ev, ChaseEvent::None, "chase must NOT stop or reset on bright snow!");
            assert!(det.in_chase && timer.running);
        }

        // 3. Hit-flash / 8.5s horn occlusion behind high walls/rocks must NOT drop the active chase!
        let flash = make_scene(120, 0, false);
        det.last_chase_evidence = Some(Instant::now() - Duration::from_millis(8500));
        assert_eq!(det.update(&flash, 100, true), ChaseEvent::None, "8.5s LoS break must not prematurely kill chase!");
        assert!(det.in_chase && timer.running);

        // 4. Pure uniform white flashbang screen (zero dark outline) still reports hud_vis == false.
        let whiteout = Frame::from_bgra(1920, 1080, vec![250; 1920 * 1080 * 4]);
        let (_, _, whiteout_hud) = glyphs.scan_frame(&whiteout, 100);
        assert!(!whiteout_hud, "pure flat white screen without HUD shadows must not report HUD visible");

        // 5. When chase genuinely ends after 10s HORN_LOSS_TIMEOUT, recorded history duration excludes the 10s wait!
        let base_now = Instant::now();
        det.chase_started_at = Some(base_now - Duration::from_millis(18_100));
        det.last_chase_evidence = Some(base_now - Duration::from_millis(10_200)); // real chase lasted ~7.9s
        let ChaseEvent::Ended(result) = det.update(&flash, 100, true) else {
            panic!("chase must end once HORN_LOSS_TIMEOUT elapses");
        };
        assert!((7.7..=8.2).contains(&result.total_sec), "expected ~7.9s real duration without timeout inflation, got {result:?}");
        assert!(timer.on_chase_ended_after(result));
        assert!(!timer.running);
        assert!((7.7..=8.2).contains(&timer.history[0].total_sec));

        // Resume in the same match after the first chase, without resetting the detector.
        let next = Instant::now();
        let scene = make_scene(95, 0, true);
        assert_eq!(det.update_with_health(
            &scene, 100, true, SurvivorHudStatus::Dying, next,
        ).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(
            &Frame::empty(), 100, false, SurvivorHudStatus::Other, next + Duration::from_millis(160),
        ).0, ChaseEvent::None);
        let (event, sample) = det.update_with_health(
            &scene, 100, true, SurvivorHudStatus::Other, next + Duration::from_millis(320),
        );
        assert_eq!(event, ChaseEvent::Started, "{sample:?}");
        assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
        let (event, _) = det.update_with_health(
            &Frame::empty(), 100, false, SurvivorHudStatus::Other, next + Duration::from_millis(10_400),
        );
        assert!(matches!(event, ChaseEvent::Ended(_)), "{event:?}");
    }

    #[test]
    fn real_video_chases_obsession_stalk_ring_and_endgame_regression() {
        use crate::ds_tracker::HudGlyphDetector;
        use crate::map_overlay::is_endgame_ocr;
        use crate::vision::WinOcr;

        assert_eq!(ChaseDetector::HORN_LOSS_TIMEOUT, Duration::from_secs(10));

        // Verify synthetic Ghost Face stalk / inner hexagon ring at r=35px around slot 0
        // NEVER hijacks or blocks outer chase claws!
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [108 + p[0] / 3; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let make_stalk_ring_frame = |with_chase_shift: Option<i32>| -> Frame {
            let mut f = Frame::from_bgra(1920, 1080, vec![90; 1920 * 1080 * 4]);
            paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
            // Draw bright white static stalk/obsession ring at radius 34..37px around (128, 454)
            let raw = f.bgra_mut();
            for y in (454 - 38)..=(454 + 38) {
                for x in (128 - 38)..=(128 + 38) {
                    let dx = x - 128;
                    let dy = y - 454;
                    let r2 = dx * dx + dy * dy;
                    if (34 * 34..=36 * 36).contains(&r2) {
                        let off = (y as usize * 1920 + x as usize) * 4;
                        raw[off..off + 3].fill(238);
                        raw[off + 3] = 255;
                    }
                }
            }
            if let Some(shift) = with_chase_shift {
                paste_hud_patch(&mut f, &horn_pngs[0], (69 - shift) as usize, 448);
                paste_hud_patch(&mut f, &horn_pngs[1], (158 + shift) as usize, 448);
            }
            f
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        // Idle survivor with white stalk ring must NEVER false-start even if background moves
        for i in 0..8u64 {
            let idle_ring = make_stalk_ring_frame(None);
            let (ev, _) = det.update_with_health(&idle_ring, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(i * 160));
            assert_eq!(ev, ChaseEvent::None, "static stalk/obsession ring must never start chase");
        }
        // Entering chase WITH the white stalk ring present must start promptly on 2nd moving hit!
        let _ = det.update_with_health(&make_stalk_ring_frame(Some(0)), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1500));
        let (ev_start, diag) = det.update_with_health(&make_stalk_ring_frame(Some(4)), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1660));
        assert_eq!(ev_start, ChaseEvent::Started, "chase with stalk ring must start promptly: {diag:?}");

        // If extracted frames from the user's real gameplay videos are present locally, verify full end-to-end timelines!
        let scratch = Path::new(r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\scratch\video_frames");
        // An explicitly supplied dataset must be complete. Older local caches
        // can contain zero-byte overview thumbnails from interrupted exports.
        let supplied = std::env::var_os("DBD_VIDEO_FRAMES_DIR").map(std::path::PathBuf::from);
        let scratch = supplied.as_deref().unwrap_or(scratch);
        if supplied.is_none() && !scratch.exists() {
            return;
        }
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let load_png = |p: &Path| -> Frame {
            let mut rgba = image::open(p)
                .unwrap_or_else(|e| panic!("Could not decode gameplay frame {}: {e}", p.display()))
                .to_rgba8();
            let (w, h) = rgba.dimensions();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            Frame::from_bgra(w, h, rgba.into_raw())
        };

        let ex_dir = scratch.join("v1_exact");
        let mut ex_files: Vec<_> = std::fs::read_dir(&ex_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        ex_files.sort();

        // 1. Real Video Chase 1 (354.0s .. 380.0s): starts at 355.2s..355.6s, survives 7.8s rock LoS break (366.4s..374.2s),
        //    and ends as ONE continuous ~20.6s chase on confirmed Dying at 376.0s!
        det.reset();
        let mut c1_started_at = None;
        let mut c1_ended: Vec<(u64, ChaseResult)> = Vec::new();
        for p in &ex_files {
            let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
            let in_c1 = if cfg!(debug_assertions) {
                (354_800..=356_200).contains(&ms)
                    || (365_000..=366_800).contains(&ms)
                    || (374_000..=376_400).contains(&ms)
            } else {
                (354_000..=380_000).contains(&ms)
            };
            if !in_c1 { continue; }
            let f = load_png(p);
            let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
            let (ev, _) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
            match ev {
                ChaseEvent::Started => {
                    assert!(c1_started_at.is_none(), "Chase 1 must not split and restart at {ms}ms!");
                    c1_started_at = Some(det.chase_started_at.unwrap().duration_since(t0).as_millis() as u64);
                }
                ChaseEvent::Ended(res) => c1_ended.push((ms, res)),
                ChaseEvent::None => {}
            }
        }
        assert_eq!(c1_started_at, Some(355_200), "Chase 1 should backdate start to 355.2s");
        assert_eq!(c1_ended.len(), 1, "10s timeout must keep Chase 1 as a single unbroken chase: {c1_ended:?}");
        assert!((20.4..=20.8).contains(&c1_ended[0].1.total_sec), "unexpected Chase 1 total: {:?}", c1_ended[0]);
        assert_eq!(c1_ended[0].1.breakdown, Some(ChaseBreakdown::Down));

        // 2. Real Video Chase 2 (486.0s .. 512.0s, Obsession bone brackets -> outer chase horns -> hit -> escape!):
        //    Must stay idle on 486..492.2s, start right at 492.4s..492.6s,
        //    confirm Healthy -> Injured hit at 494.8s, and end after 10s timeout with false wait subtracted!
        det.reset();
        let mut c2_started_at = None;
        let mut c2_ended: Vec<(u64, ChaseResult)> = Vec::new();
        for p in &ex_files {
            let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
            let in_c2 = if cfg!(debug_assertions) {
                (491_800..=495_400).contains(&ms)
                    || (500_000..=500_800).contains(&ms)
                    || (510_400..=511_200).contains(&ms)
            } else {
                (486_000..=512_000).contains(&ms)
            };
            if !in_c2 { continue; }
            let f = load_png(p);
            let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
            let (ev, _) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
            match ev {
                ChaseEvent::Started => {
                    assert!(ms >= 492_400, "must not false-start before chase at {ms}ms");
                    assert!(c2_started_at.is_none(), "must not false-restart on static Obsession claws at {ms}ms");
                    c2_started_at = Some(det.chase_started_at.unwrap().duration_since(t0).as_millis() as u64);
                }
                ChaseEvent::Ended(res) => c2_ended.push((ms, res)),
                ChaseEvent::None => {}
            }
        }
        assert!(
            matches!(c2_started_at, Some(492_400 | 492_600)),
            "Obsession Chase 2 must start promptly at 492.4s..492.6s, got {c2_started_at:?}"
        );
        assert_eq!(c2_ended.len(), 1, "Chase 2 must end cleanly via 10s timeout: {c2_ended:?}");
        let res2 = c2_ended[0].1;
        assert!((7.6..=8.2).contains(&res2.total_sec), "10s wait must be excluded from Chase 2 duration: {res2:?}");
        assert!(
            matches!(res2.breakdown, Some(ChaseBreakdown::FirstHit { before_sec, after_sec }) if (2.0..=2.6).contains(&before_sec) && (5.3..=6.0).contains(&after_sec)),
            "expected FirstHit breakdown ~2.2..2.4s / ~5.6s on Chase 2, got {res2:?}"
        );

        // 3. Verify ZERO false chases across all non-chase gameplay windows (`v1_exact` continuous 200ms running + `overview5s/v1`)!
        for &(w_start, w_end) in &[
            (354_000u64, 355_000u64),
            (486_000, 492_200),
            (500_800, 512_000),
            (544_000, 552_000),
            (579_000, 602_000),
        ] {
            if cfg!(debug_assertions) && w_start == 579_000 {
                continue;
            }
            det.reset();
            for p in &ex_files {
                let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
                if !(w_start..=w_end).contains(&ms) { continue; }
                if cfg!(debug_assertions) && (ms / 200) % 4 != 0 && w_start != 500_800 {
                    continue;
                }
                let f = load_png(p);
                let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
                let (ev, sample) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
                assert_eq!(ev, ChaseEvent::None, "false chase on real non-chase frame {ms}ms: {sample:?}");
            }
        }
        det.reset();
        let ov_dir = scratch.join("overview5s").join("v1");
        if ov_dir.exists() {
            let mut ov_files: Vec<_> = std::fs::read_dir(&ov_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
            ov_files.sort();
            let mut checked = 0;
            for p in &ov_files {
                if supplied.is_none() && p.metadata().unwrap().len() == 0 {
                    eprintln!("Incomplete optional overview frame, skipped {}", p.display());
                    continue;
                }
                let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
                if (355_000..=377_000).contains(&ms) || (490_000..=502_000).contains(&ms) {
                    continue;
                }
                if cfg!(debug_assertions) && ms % 15_000 != 0 {
                    continue;
                }
                let f = load_png(p);
                checked += 1;
                let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
                let _ = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
                let (ev, sample) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms + 120));
                assert_eq!(ev, ChaseEvent::None, "false chase on non-chase overview frame {ms}ms: {sample:?}");
            }
            assert!(checked > 0, "No usable overview frames in {}", ov_dir.display());
        } else if supplied.is_some() {
            panic!("Missing overview directory {}", ov_dir.display());
        }

        // 4. Verify real endgame scoreboard OCR triggers match-end detection cleanly!
        let end_frame = load_png(&ex_dir.join("t_0595000ms.png"));
        let end_roi = end_frame.crop(
            (end_frame.width as f32 * 0.70) as i32,
            (end_frame.height as f32 * 0.82) as i32,
            (end_frame.width as f32 * 0.30) as i32,
            (end_frame.height as f32 * 0.18) as i32,
        );
        let ocr = WinOcr::new();
        if !ocr.installed_languages().is_empty() {
            let lines = ocr.recognize_frame_with_mode(&end_roi, 0);
            assert!(is_endgame_ocr(&lines), "real post-match scoreboard must trigger endgame cleanup, got {lines:?}");
        }
    }

    #[test]
    fn obsession_chase_starts_fast_continues_over_bright_walls_and_rejects_moving_planks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let obsession_idle = hud_fixture(root, "10_3_duplicate_portraits_hud.png");
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [108 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();

        // 1. Panning camera across high-contrast wood planks / vertical fence slats behind an Obsession portrait
        //    must NEVER trigger a false chase!
        for step in 0..30u64 {
            let mut moving_bg = obsession_idle.clone();
            let w = moving_bg.width as usize;
            let raw = moving_bg.bgra_mut();
            let phase = (step * 7) as usize;
            for y in 390..520usize {
                for x in 56..200usize {
                    let dx = x as i32 - 128;
                    let dy = y as i32 - 454;
                    let r2 = dx * dx + dy * dy;
                    if r2 > 68 * 68 || r2 < 36 * 36 {
                        continue;
                    }
                    let (b, g, r) = obsession_idle.pixel_bgr(x as u32, y as u32);
                    if r.max(g).max(b) >= 105 {
                        continue; // keep static Obsession bone bracket
                    }
                    let plank = if ((y + phase) / 9 + (x + phase) / 23) % 2 == 0 { 165u8 } else { 62u8 };
                    let off = (y * w + x) * 4;
                    raw[off..off + 3].fill(plank);
                }
            }
            let (ev, sample) = det.update_with_health(
                &moving_bg, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "moving planks behind Obsession idle portrait false-started at step {step}: {sample:?}");
        }

        // 2. When the Obsession enters a real chase (outer chase horns oscillate outside the Obsession brackets),
        //    Pablo must start within 130ms WITHOUT any Obsession-peeling stencil!
        let make_obsession_chase = |outward_shift: usize, dim_right_wall: bool| -> Frame {
            let mut f = obsession_idle.clone();
            let left_horn = &horn_pngs[0];
            let right_horn = if dim_right_wall {
                let png = image::open(root.join("assets/ui/hud/chase_horn_right.png")).unwrap().to_luma8();
                let data = png.pixels().flat_map(|p| [102 + p[0] / 6; 4]).collect();
                Frame::from_bgra(png.width(), png.height(), data)
            } else {
                horn_pngs[1].clone()
            };
            let blend_horn = |dst: &mut Frame, patch: &Frame, px: usize, py: usize| {
                let stride = dst.width as usize * 4;
                let bgra = dst.bgra_mut();
                for (dy, row) in patch.rows().enumerate() {
                    for (dx, src) in row.as_chunks::<4>().0.iter().enumerate() {
                        if src[0] <= 112 {
                            continue;
                        }
                        let off = (py + dy) * stride + (px + dx) * 4;
                        for c in 0..3 {
                            bgra[off + c] = bgra[off + c].max(src[c]);
                        }
                    }
                }
            };
            blend_horn(&mut f, left_horn, 69 - outward_shift, 448);
            blend_horn(&mut f, &right_horn, 158 + outward_shift, 448);
            f
        };

        let chase_t0 = t0 + Duration::from_millis(2500);
        let f_in = make_obsession_chase(5, false);
        let f_out = make_obsession_chase(9, false);
        let (ls_obs, rs_obs, aligned_obs, _, _, _) = det.sample_own_horns(&f_in, 100, 1.0).unwrap();
        assert!(aligned_obs && ls_obs.min(rs_obs) >= 0.42, "outer Obsession horns must match cleanly without peeling: L={ls_obs:.2} R={rs_obs:.2}");

        assert_eq!(det.update_with_health(&f_in, 100, true, SurvivorHudStatus::Other, chase_t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&f_out, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(65)).0, ChaseEvent::None);
        let (ev_start, diag_start) = det.update_with_health(&f_in, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(130));
        assert_eq!(ev_start, ChaseEvent::Started, "Obsession chase must start within 130ms: {diag_start:?}");

        // 3. Looping next to a bright wall for 12 seconds (well past 10s HORN_LOSS_TIMEOUT and 900ms WEAK_HORNS_GRACE)
        //    where one horn stays dimmed must KEEP refreshing `last_chase_evidence` and NEVER drop the chase!
        for step in 3..=190u64 {
            let shift = if step % 2 == 0 { 5 } else { 9 };
            let f_wall = make_obsession_chase(shift, true);
            let (ev, sample) = det.update_with_health(
                &f_wall, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "active chase must not drop over bright wall at step {step}: {sample:?}");
            assert!(det.in_chase);
        }
    }

    #[test]
    fn real_asymmetric_claws_start_promptly_without_discarding_the_first_evidence() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for (first, last, onset) in [(36_700u64, 37_500u64, 36_900u64), (93_000, 93_800, 93_200)] {
            let mut detector = ChaseDetector::load(root);
            let base = Instant::now();
            let mut detected_at = None;
            for ms in (first..=last).step_by(100) {
                let path = root.join(format!("tests/fixtures/pablo/2026-11-28/t_{ms:07}ms.png"));
                let image = image::open(path).unwrap().to_rgba8();
                let (w, h) = image.dimensions();
                let mut pixels = image.into_raw();
                for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2); }
                let patch = Frame::from_bgra(w, h, pixels);
                let mut frame = Frame::from_bgra(460, 1080, vec![0; 460 * 1080 * 4]);
                paste_hud_patch(&mut frame, &patch, 56, 382);
                let (event, _) = detector.update_with_health(
                    &frame, 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(ms),
                );
                if event == ChaseEvent::Started {
                    assert!(detected_at.is_none(), "one chase must produce a single start");
                    detected_at = Some(ms);
                    assert_eq!(detector.chase_started_at, Some(base + Duration::from_millis(onset)));
                }
                assert!(ms >= onset || !detector.in_chase, "idle portrait must not start a chase");
            }
            let detected_at = detected_at.expect("visible asymmetric claws must start Pablo");
            assert!(detected_at <= onset + 300, "late detection at {detected_at} after onset {onset}");
        }
    }

    #[test]
    fn bright_dead_sands_reshade_horns_and_smooth_65ms_motion_detect_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        // Build a sunlit Dead Sands + lifted-gamma warm ReShade frame:
        // - Sunlit sand background BGR=(178, 222, 245)
        // - Dark survivor portrait circle (r < 34, V=62) right next to the horns!
        // - Lifted ReShade drop-shadow around horns BGR=(120, 145, 160)
        // - Warm-tinted white chase claws BGR=(218, 238, 252)
        let make_dead_sands_frame = |shift: i32| -> Frame {
            let mut raw = vec![0u8; 460 * 1080 * 4];
            for px in raw.chunks_exact_mut(4) {
                px[0] = 178;
                px[1] = 222;
                px[2] = 245;
                px[3] = 255;
            }
            let cx = REF_PORTRAIT_X as i32;
            let cy = REF_PORTRAIT_Y[0] as i32;
            for dy in -34..=34 {
                for dx in -34..=34 {
                    if dx * dx + dy * dy <= 34 * 34 {
                        let off = ((cy + dy) as usize * 460 + (cx + dx) as usize) * 4;
                        raw[off] = 58;
                        raw[off + 1] = 62;
                        raw[off + 2] = 68;
                    }
                }
            }
            let y0 = cy - 72 + ChaseDetector::HORN_Y;
            for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                let x0 = 56 + base_x + if i == 0 { -shift } else { shift };
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if px[0] >= 85 {
                        for dy in -2i32..=2 {
                            for dx in -2i32..=2 {
                                let sx = (x0 + tx as i32 + dx) as usize;
                                let sy = (y0 + ty as i32 + dy) as usize;
                                let off = (sy * 460 + sx) * 4;
                                raw[off] = 120;
                                raw[off + 1] = 145;
                                raw[off + 2] = 160;
                            }
                        }
                    }
                }
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if px[0] >= 75 {
                        let sx = (x0 + tx as i32) as usize;
                        let sy = (y0 + ty as i32) as usize;
                        let off = (sy * 460 + sx) * 4;
                        raw[off] = 218;
                        raw[off + 1] = 238;
                        raw[off + 2] = 252;
                    }
                }
            }
            Frame::from_bgra(460, 1080, raw)
        };

        let mut det = ChaseDetector::load(root);
        let f0 = make_dead_sands_frame(0);
        let (ls, rs, aligned, _, _, _) = det.sample_own_horns(&f0, 100, 1.0).unwrap();
        assert!(
            aligned && ls >= 0.45 && rs >= 0.45,
            "sunlit Dead Sands + ReShade horns must stay aligned with positive NCC (got L={ls:.2} R={rs:.2} aligned={aligned})"
        );

        // Smooth 1px-per-65ms sinusoidal sweep: lagged 120..360ms motion buffer must confirm chase cleanly!
        let t0 = Instant::now();
        let mut started = false;
        for (idx, shift) in [0, 1, 2, 3, 2, 1, 0, 1].into_iter().enumerate() {
            let f = make_dead_sands_frame(shift);
            let (ev, _) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(idx as u64 * 65),
            );
            if ev == ChaseEvent::Started {
                started = true;
                break;
            }
        }
        assert!(started, "smooth 65ms chase sweep on sunlit Dead Sands must trigger ChaseEvent::Started");
    }

    #[test]
    fn ormond_snow_gameplay_never_false_starts_chase_and_micro_chase_never_shows_044() {
        // 1. Rejected <1.5s false start must NEVER display `0:00.44` or pollute history!
        let mut timer = ChaseTimerState::new();
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(66.88)));
        assert_eq!(timer.history.len(), 1);
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(0.44)));
        assert_eq!(timer.current_sec(), 0.0, "micro-chase 0.44s must reset readout to 0.00, not 0:00.44");
        assert_eq!(timer.history.len(), 1, "micro-chase must not enter history");

        // 2. Real Ormond snow gameplay screenshot (Dwight repairing gen on snow) must NEVER false-start chase!
        let up_dir = Path::new(
            r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
        );
        let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
        if !hud_path.exists() {
            return;
        }
        let mut img = image::open(&hud_path).unwrap().to_rgba8();
        if (img.width(), img.height()) != (1920, 1080) {
            img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
        }
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let base = Frame::from_bgra(w, h, bgra);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        for step in 0..20u64 {
            let mut f = base.clone();
            // Simulate subtle snow particle / camera lighting shimmer across frames
            let delta = ((step % 3) as i16 - 1) * 6;
            if delta != 0 {
                for px in f.bgra_mut().chunks_exact_mut(4) {
                    for c in 0..3 {
                        px[c] = (px[c] as i16 + delta).clamp(0, 255) as u8;
                    }
                }
            }
            let (ev, diag) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "Ormond snow gen-repair must NOT false-start chase at step {step}: {diag:?}");
        }
    }

    #[test]
    fn pablo_65ms_unreadable_blink_preserves_first_hit_and_grab_ends_chase_immediately() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        let _ = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0);
        let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
        let (ev, _) = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
        assert_eq!(ev, ChaseEvent::Started);
        assert_eq!(det.start_health, Some(LocalHealth::Healthy));

        // 1. 4 frames (195ms) of unreadable portrait at 65ms cadence MUST NOT poison FirstHit tracking!
        let flash = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        for i in 0..4u64 {
            let _ = det.update_with_health(&flash, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2000 + i * 65));
        }
        // Recovering Healthy + later taking hit -> records FirstHit cleanly!
        for i in 0..3u64 {
            let _ = det.update_with_health(&with_horns(&healthy, (i as usize % 2) * 3), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2400 + i * 100));
        }
        for i in 0..3u64 {
            let _ = det.update_with_health(&with_horns(&injured, (i as usize % 2) * 3), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(4000 + i * 100));
        }
        assert!(det.first_hit_at.is_some(), "brief 65ms unreadable blink must not lose FirstHit split");

        // 2. Pallet/window/locker grab where chase claws linger for >=2 frames (~195ms)
        //    MUST NOT swallow the Unavailable transition — once claws fade, chase ends immediately!
        for i in 0..3u64 {
            let (ev_linger, _) = det.update_with_health(
                &with_horns(&injured, (i as usize % 2) * 2),
                100,
                true,
                SurvivorHudStatus::Carried,
                t0 + Duration::from_millis(5500 + i * 65),
            );
            assert_eq!(ev_linger, ChaseEvent::None, "must not end while strong claws are still active");
        }
        let no_horns = healthy.clone();
        let _ = det.update_with_health(&no_horns, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(6000));
        let (ev_grab, _) = det.update_with_health(&no_horns, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(6160));
        assert!(matches!(ev_grab, ChaseEvent::Ended(_)), "grabbed off vault/locker (Carried) after lingering claws must end chase immediately");
        assert!(!det.in_chase);
    }

    #[test]
    fn pablo_backdrop_split_matches_full_render_and_needs_reset_clears() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut det = ChaseDetector::load(root);
        assert!(!det.needs_reset());
        let blank = Frame::from_bgra(1920, 1080, vec![60; 1920 * 1080 * 4]);
        let _ = det.update_with_health(&blank, 100, true, SurvivorHudStatus::Other, Instant::now());
        assert!(det.needs_reset());
        let _ = det.reset();
        assert!(!det.needs_reset());

        for &(glass, running) in &[(false, false), (false, true), (true, false), (true, true)] {
            let mut cfg = Config::default();
            cfg.timer_show_ms = false;
            cfg.ui_theme = if glass {
                crate::config::UiTheme::LiquidGlass
            } else {
                crate::config::UiTheme::Graphite
            };
            let mut ct = ChaseTimerState::new();
            ct.history.push(ChaseResult::elapsed(18.42));
            if running {
                // Anchor 250ms past an integer second so `format_time(..., false)` stays `"0:07"`
                // identically across `full` and `split` renders!
                ct.on_chase_started_at(Instant::now() - Duration::from_millis(7_250));
            }
            let t_str = crate::onevone::OneVOneLogic::format_time(ct.current_sec(), cfg.timer_show_ms);
            let full = render_chase_timer_overlay(&cfg, &ct);
            let mut split = super::render::render_chase_timer_backdrop(&cfg, &ct);
            let has_bd = ct.last_breakdown_label_lang(cfg.timer_show_ms, cfg.ui_lang).is_some();
            super::render::draw_chase_timer_digits(&mut split, &cfg, ct.running, has_bd, &t_str);
            assert_eq!(full.width(), split.width());
            assert_eq!(full.height(), split.height());
            assert_eq!(
                full.data(),
                split.data(),
                "split backdrop + digits must be pixel-identical to full render (glass={glass}, running={running})"
            );
        }
    }

    #[test]
    fn post_match_no_hud_mid_score_artifacts_never_false_start_and_early_hint_accelerates_poll() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });
        let make_claws = |div: u8, shift: i32, partial_rows: Option<u32>| -> Frame {
            let mut frame = Frame::from_bgra(500, 1080, vec![96u8; 500 * 1080 * 4]);
            let raw = frame.bgra_mut();
            let y0 = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as usize;
            for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                let x0 = (56 + base_x + if i == 0 { -shift } else { shift }) as usize;
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if partial_rows.is_some_and(|max_y| ty >= max_y) {
                        continue;
                    }
                    let off = ((y0 + ty as usize) * 500 + (x0 + tx as usize)) * 4;
                    let v = 98u8.saturating_add(px[0] / div);
                    raw[off..off + 3].fill(v);
                    raw[off + 3] = 255;
                }
            }
            frame
        };

        // 1. Mid-score white UI/post-match clutter (`~0.44..0.52` NCC) with `hud_visible == false`
        //    MUST NEVER spoof `own_hud_visible` to start a fake post-match chase!
        let mut probe = ChaseDetector::load(root);
        let mid_frame_a = make_claws(7, 0, Some(30));
        let mid_frame_b = make_claws(7, 4, Some(30));
        let (ls, rs, aligned, _, _, _) = probe.sample_own_horns(&mid_frame_a, 100, 1.0).unwrap();
        assert!(
            aligned && ls.min(rs) >= 0.40 && ls.min(rs) < 0.56,
            "expected mid-score artifact in [0.40, 0.56), got L={ls:.2} R={rs:.2} aligned={aligned}"
        );
        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        for step in 0..8u64 {
            let f = if step % 2 == 0 { &mid_frame_a } else { &mid_frame_b };
            let (ev, diag) = det.update_with_health(
                f,
                100,
                false,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "post-match no-HUD artifact false-started chase: {diag:?}");
        }
        assert!(!det.in_chase);

        // 2. Early fade-in hint triggers `wants_fast_poll()` BEFORE full claws arrive, AND
        //    `clear_pending_start()` wipes pending buildup cleanly without disturbing idle state.
        let mut fade_in = Frame::from_bgra(500, 1080, vec![96u8; 500 * 1080 * 4]);
        {
            let raw = fade_in.bgra_mut();
            let y0 = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as usize;
            for (tpl, base_x) in templates.iter().zip(ChaseDetector::HORN_X) {
                let x0 = (56 + base_x) as usize;
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if (tx * 7 + ty * 13) % 9 >= 2 {
                        continue;
                    }
                    let off = ((y0 + ty as usize) * 500 + (x0 + tx as usize)) * 4;
                    let v = 98u8.saturating_add(px[0] / 7);
                    raw[off..off + 3].fill(v);
                    raw[off + 3] = 255;
                }
            }
        }
        let (fl, fr, f_aligned, _, _, _) = probe.sample_own_horns(&fade_in, 100, 1.0).unwrap();
        assert!(
            f_aligned && fl.min(fr) >= 0.24 && fl.max(fr) >= 0.36 && fl.min(fr) < 0.41,
            "expected fade-in score in [0.24, 0.41) with max>=0.36, got L={fl:.2} R={fr:.2} aligned={f_aligned}"
        );
        let mut fast_det = ChaseDetector::load(root);
        assert!(!fast_det.wants_fast_poll());
        let (ev, _) = fast_det.update_with_health(&fade_in, 100, true, SurvivorHudStatus::Other, t0);
        assert_eq!(ev, ChaseEvent::None);
        assert!(
            fast_det.wants_fast_poll(),
            "early fade-in claws must immediately accelerate polling from calm to 60ms"
        );
        fast_det.clear_pending_start();
        assert!(!fast_det.wants_fast_poll());
        assert!(!fast_det.needs_reset(), "clear_pending_start must clear last_horn_frame so needs_reset is false");

        // 3. Smooth 60ms onset with moderate-NCC claws (< 0.66 so `steady_start` CANNOT fire!):
        //    proves the lagged 95..380ms motion window triggers ChaseEvent::Started cleanly!
        let mod_a = make_claws(7, 0, Some(30));
        let mod_b = make_claws(7, 2, Some(30));
        let mod_c = make_claws(7, 4, Some(30));
        let (ml, mr, m_al, _, _, _) = probe.sample_own_horns(&mod_a, 100, 1.0).unwrap();
        assert!(
            m_al && ml.min(mr) >= 0.45 && ml.min(mr) < 0.66,
            "expected moderate NCC in [0.45, 0.66) so steady_start cannot bypass motion test, got L={ml:.2} R={mr:.2}"
        );
        assert_eq!(
            fast_det.update_with_health(&mod_a, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(100)).0,
            ChaseEvent::None
        );
        assert_eq!(
            fast_det.update_with_health(&mod_b, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0,
            ChaseEvent::None
        );
        let (ev_start, diag_start) = fast_det.update_with_health(
            &mod_c,
            100,
            true,
            SurvivorHudStatus::Other,
            t0 + Duration::from_millis(220),
        );
        assert_eq!(ev_start, ChaseEvent::Started, "smooth 60ms chase onset must start at 120ms via motion: {diag_start:?}");
        // `clear_pending_start()` must NOT stop an already-active chase.
        fast_det.clear_pending_start();
        assert!(fast_det.in_chase);

        // 4. `observe_hud_hidden` advances the 5s HUD_HIDDEN_STOP_TIMEOUT on menu/lobby/post-match frames!
        let (ev_45, _) = fast_det.observe_hud_hidden(t0 + Duration::from_millis(300));
        assert_eq!(ev_45, ChaseEvent::None);
        let (ev_49, _) = fast_det.observe_hud_hidden(t0 + Duration::from_millis(4_800));
        assert_eq!(ev_49, ChaseEvent::None, "must not stop before 5s HUD hidden timeout");
        let (ev_50, diag_50) = fast_det.observe_hud_hidden(t0 + Duration::from_millis(5_350));
        assert!(matches!(ev_50, ChaseEvent::Ended(_)), "observe_hud_hidden must stop chase at 5s: {diag_50:?}");
        assert_eq!(diag_50.outcome, crate::diag_log::PabloOutcome::EndedHudHidden);

        // 5. Static Obsession-like claws accelerate polling initially, then relax back to calm after 6 static frames!
        let mut obs_det = ChaseDetector::load(root);
        let t_obs = Instant::now();
        for step in 0..8u64 {
            let (ev, _) = obs_det.update_with_health(
                &fade_in,
                100,
                true,
                SurvivorHudStatus::Other,
                t_obs + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None);
            if step == 0 {
                assert!(obs_det.wants_fast_poll(), "initial fade-in accelerates polling");
            }
        }
        assert!(
            !obs_det.wants_fast_poll(),
            "6+ static non-moving frames must relax wants_fast_poll back to calm 80ms"
        );
    }

    #[test]
    fn accidental_short_auto_chases_without_hit_or_down_are_filtered_from_history() {
        let mut timer = ChaseTimerState::new();
        // Establish an earlier legitimate chase in history.
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(24.5)));
        assert_eq!(timer.history.len(), 1);

        // Accidental 3–4s drive-by chases without hit/down must NOT enter history.
        for bogus_sec in [2.0, 3.5, 4.0, 4.95] {
            assert!(timer.on_chase_started());
            assert!(timer.on_chase_ended_after(ChaseResult::elapsed(bogus_sec)));
            assert_eq!(timer.current_sec(), 0.0, "rejected {bogus_sec}s chase must reset readout to 0.0");
            assert_eq!(timer.history.len(), 1, "rejected {bogus_sec}s chase must not enter history");
            assert_eq!(timer.history[0].total_sec, 24.5);
        }

        // Exact 5.0s+ automatic chase without hit/down IS preserved.
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(5.0)));
        assert_eq!(timer.history.len(), 2);
        assert_eq!(timer.history[0].total_sec, 5.0);

        // Short real chases WITH a FirstHit or Down breakdown ARE preserved.
        let short_hit = ChaseResult {
            total_sec: 3.2,
            breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 2.1, after_sec: 1.1 }),
        };
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(short_hit));
        assert_eq!(timer.history[0], short_hit);

        let short_down = ChaseResult {
            total_sec: 2.8,
            breakdown: Some(ChaseBreakdown::Down),
        };
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(short_down));
        assert_eq!(timer.history[0], short_down);

        // Manual timing still allows short >= 1.5s runs (anti-double-click only).
        timer.toggle_manual();
        timer.started_at = Some(Instant::now() - Duration::from_secs(3));
        timer.toggle_manual();
        assert!(!timer.running);
        assert!((2.9..=3.5).contains(&timer.history[0].total_sec));
    }

    #[test]
    fn quiet_graphite_keeps_prior_history_visible_after_rejected_short_chase() {
        let cfg = Config {
            ui_theme: crate::config::UiTheme::QuietGraphite,
            timer_show_ms: false,
            pablo_dim_idle: true,
            ..Config::default()
        };

        let mut ct = ChaseTimerState::new();
        assert!(ct.on_chase_started());
        assert!(ct.on_chase_ended_after(ChaseResult::elapsed(44.0)));
        assert_eq!(ct.history.len(), 1);

        // Reject a 3.5s false chase: readout returns to 0:00 while history keeps 0:44.
        assert!(ct.on_chase_started());
        assert!(ct.on_chase_ended_after(ChaseResult::elapsed(3.5)));
        assert_eq!(ct.current_sec(), 0.0);
        assert_eq!(ct.history.len(), 1);

        // Quiet Graphite subline must still surface `пред. 0:44` (subline height = 66px, not compact 46px)!
        let pm = render_chase_timer_overlay(&cfg, &ct);
        assert!(
            pm.height() >= 64,
            "Quiet Graphite must keep subline visible (`пред. 0:44`) after rejected chase, got {}x{}",
            pm.width(),
            pm.height()
        );
    }

    #[test]
    fn end_to_end_pablo_filters_driveby_chases_while_preserving_short_hits_downs_and_grabs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let obscure = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        let start_chase = |det: &mut ChaseDetector, timer: &mut ChaseTimerState, portrait: &Frame, base: Instant| {
            assert_eq!(det.update_with_health(&with_horns(portrait, 0), 100, true, SurvivorHudStatus::Other, base).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(portrait, 4), 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev, diag) = det.update_with_health(&with_horns(portrait, 0), 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(160));
            assert_eq!(ev, ChaseEvent::Started, "{diag:?}");
            assert_eq!(det.chase_started_at, Some(base), "chase must backdate to very beginning without delay");
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
        };

        // 1. Accidental 3.5s drive-by chase (Healthy, no hit, no down) -> rejected from history.
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500)).0, ChaseEvent::None);
            let (ev, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended after 10s horn loss") };
            assert!((3.4..=3.6).contains(&res.total_sec), "got {res:?}");
            assert!(!det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty(), "3.5s accidental chase must not be saved");
            assert_eq!(timer.current_sec(), 0.0);
        }

        // 2. Accidental 3.5s chase starting ALREADY Injured + 600ms occlusion gap where Injured reconfirms -> STILL rejected!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &injured, t0);
            assert_eq!(det.start_health, Some(LocalHealth::Injured));
            for ms in (1_000..=1_640).step_by(160) {
                let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(ms));
            }
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_000));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_160));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!(!det.last_ended_had_hit_or_down(), "reconfirming already-injured state must not count as a hit");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }

        // 3. Killer switches onto player (real 6.2s escape, no hit) -> counted from t=0 with full 6.2s duration!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(6_200));
            let (ev, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(16_300));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!((6.15..=6.25).contains(&res.total_sec), "must preserve full 6.2s from t=0, got {res:?}");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((6.15..=6.25).contains(&timer.history[0].total_sec));
        }

        // 4. Short 3.0s chase starting Healthy -> >=450ms hit-splash gap -> Injured confirmed (`breakdown == None`) -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            assert_eq!(det.start_health, Some(LocalHealth::Healthy));
            for ms in (1_500..=2_140).step_by(160) {
                let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(ms));
            }
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_840));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_000));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_100));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert_eq!(res.breakdown, None, "must not fabricate hit split after >=450ms gap");
            assert!(det.last_ended_had_hit_or_down(), "confirmed Healthy->Injured after gap must preserve short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((2.9..=3.1).contains(&timer.history[0].total_sec));
        }

        // 5. Short 3.0s chase with unknown start health -> confirmed Dying (`breakdown == None`) -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &uncertain, t0);
            assert_eq!(det.start_health, None);
            let _ = det.update_with_health(&uncertain, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_000));
            let (ev, _) = det.update_with_health(&uncertain, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_160));
            let ChaseEvent::Ended(res) = ev else { panic!("expected EndedDown") };
            assert_eq!(res.breakdown, None);
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((2.95..=3.05).contains(&timer.history[0].total_sec));
        }

        // 6. Short 2.8s chase ending in pallet/window/locker grab (`Carried` -> `Unavailable`, `breakdown == None`) -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_800));
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(2_900));
            let (ev, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(3_060));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended on grab") };
            assert_eq!(res.breakdown, None);
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((2.75..=2.85).contains(&timer.history[0].total_sec));
        }

        // 7. Short 3.0s chase with unknown start health -> confirmed Healthy mid-chase -> Injured (`breakdown == None`) -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &uncertain, t0);
            assert_eq!(det.start_health, None);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(500));
            let _ = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(660));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_840));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_000));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_100));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // 8. Negative case: unknown start health + already-injured survivor confirms Injured (never Healthy) -> REJECTED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &uncertain, t0);
            assert_eq!(det.start_health, None);
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(500));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(660));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!(!det.last_ended_had_hit_or_down(), "observing Injured without prior Healthy must not count as a hit");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }

        // 9. Ambush hit during the 130ms horn-onset buildup (Healthy right before horns -> Injured confirms during onset) -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            // Confirmed Healthy immediately prior to chase onset.
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            // Chase starts at +200ms while killer lands an ambush hit on onset frames!
            let onset = t0 + Duration::from_millis(200);
            assert_eq!(det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_start, _) = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_start, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_000));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_100));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "ambush hit during onset buildup must preserve short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((2.95..=3.05).contains(&timer.history[0].total_sec));
        }

        // 10. Ambush hit whose first Injured sample lands on the exact Started frame -> confirms on next frame -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_start, _) = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(ev_start, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            // Second Injured sample confirms on the frame right after Started!
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(240));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_800));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(12_900));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "hit starting on Started frame must preserve short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // 11. Short 3.5s accidental chase ended via 5s HUD_HIDDEN_STOP_TIMEOUT without hit -> REJECTED;
        //     short 3.0s chase with hit ended via 5s HUD_HIDDEN_STOP_TIMEOUT -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            assert_eq!(det.observe_hud_hidden(t0 + Duration::from_millis(3_600)).0, ChaseEvent::None);
            let (ev_end, _) = det.observe_hud_hidden(t0 + Duration::from_millis(8_700));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected EndedHudHidden") };
            assert!(!det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty(), "3.5s accidental chase ended by HUD hidden must be rejected");

            let t1 = t0 + Duration::from_secs(20);
            start_chase(&mut det, &mut timer, &healthy, t1);
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(2_000));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(2_160));
            assert_eq!(det.observe_hud_hidden(t1 + Duration::from_millis(2_300)).0, ChaseEvent::None);
            let (ev_hit_end, _) = det.observe_hud_hidden(t1 + Duration::from_millis(7_400));
            let ChaseEvent::Ended(res_hit) = ev_hit_end else { panic!("expected EndedHudHidden with hit") };
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res_hit, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1, "short chase with hit ended by HUD hidden must be saved");
        }

        // 12. Negative case: glyph_suppressed white overlay during strong claws (both AT onset and mid-chase,
        //     and even if followed by one noisy unsuppressed Healthy frame) must NOT forge start_health=Healthy,
        //     FirstHit breakdown, or a phantom Healthy->Injured hit!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            // Onset with suppressed Dying glyph over Healthy-looking pixels: start_health must remain None!
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Dying, t0).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert_eq!(det.start_health, None, "suppressed onset glyphs + 1 unsuppressed Healthy frame must not confirm Healthy");
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            // Subsequent Injured samples for already-injured survivor must NOT forge FirstHit or had_hit_or_down!
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_000));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_160));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert_eq!(res.breakdown, None, "suppressed onset must not forge FirstHit breakdown");
            assert!(!det.last_ended_had_hit_or_down(), "suppressed onset must not forge a Healthy->Injured transition");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }

        // 13. Negative case (stale pre-chase Healthy + interrupted pre-chase Injured):
        //     Healthy at -1.1s, interrupted Injured at -400ms, then accidental 3.5s chase as Injured -> REJECTED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            // Confirmed Healthy at t=0..80ms (1.1s before chase onset).
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            // Single pre-chase Injured sample at +700ms (-400ms before onset), then unreadable frame clears pending.
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(700));
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(780));
            // Accidental 3.5s chase starts at +1100ms while already Injured.
            let onset = t0 + Duration::from_millis(1_100);
            start_chase(&mut det, &mut timer, &injured, onset);
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!(!det.last_ended_had_hit_or_down(), "stale pre-chase Healthy must not forge a hit on an already-injured survivor");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }

        // 14. Genuine short hit when Healthy confirmed at 0/80ms, portrait unreadable on Started (160ms),
        //     and Injured confirmed at 2.1s -> MUST BE SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80)).0, ChaseEvent::None);
            // Portrait unreadable on the exact Started frame (+160ms) while horns still trigger Started!
            let mut unreadable_started = with_horns(&uncertain, 0);
            paste_hud_patch(&mut unreadable_started, &obscure.crop(100, 426, 56, 56), 100, 426);
            let (ev_s, _) = det.update_with_health(&unreadable_started, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert_eq!(det.start_health, None);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            // Injured confirmed at 2.04s / 2.12s (>2s after 80ms), horns stop at 3.5s -> SAVED!
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_040));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_120));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "Healthy confirmed during onset before unreadable Started frame must preserve 3.5s hit chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            assert!((3.4..=3.6).contains(&timer.history[0].total_sec));
        }

        // 15. Hit during horn-loss grace on an unknown-start chase extends last_chase_evidence to the hit timestamp
        //     (matching start_health == Healthy behavior instead of saving a stale 3.5s duration!).
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &uncertain, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(500));
            let _ = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(660));
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            // Hit arrives at 11.0s (inside 10s LoS window) -> extends last_chase_evidence to 11.0s!
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(11_000));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(11_160));
            let (ev_mid, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(15_000));
            assert_eq!(ev_mid, ChaseEvent::None, "hit at 11.0s refreshes 10s horn-loss grace");
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(21_100));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended after refreshed grace") };
            assert!((10.9..=11.1).contains(&res.total_sec), "hit inside grace must record full 11.0s duration, got {res:?}");
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }
    }

    #[test]
    fn pablo_regression_lingering_claw_instadown_preserves_down_breakdown() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80)).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0, ChaseEvent::Started);
        assert_eq!(det.start_health, Some(LocalHealth::Healthy));
        // 600ms of lingering strong claws while Dying glyph is rendered (white-on-dark looks Healthy to patch classifier).
        for ms in (3_000..=3_600).step_by(100) {
            let shift = if (ms / 100) % 2 == 0 { 0 } else { 4 };
            let (ev, _) = det.update_with_health(
                &with_horns(&healthy, shift),
                100,
                true,
                SurvivorHudStatus::Dying,
                t0 + Duration::from_millis(ms),
            );
            assert_eq!(ev, ChaseEvent::None);
        }
        let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_700));
        let (ev_end, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_820));
        let ChaseEvent::Ended(res) = ev_end else { panic!("expected EndedDown") };
        assert_eq!(
            res.breakdown,
            Some(ChaseBreakdown::Down),
            "lingering-claw Healthy->Dying insta-down must preserve ChaseBreakdown::Down, got {res:?}"
        );
        assert!(det.last_ended_had_hit_or_down());

        // Strong claws causing >=450ms false Dying glyph overlap while actually Healthy must NOT
        // wipe FirstHit breakdown either!
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let mut det2 = ChaseDetector::load(root);
        let t1 = t0 + Duration::from_secs(20);
        assert_eq!(det2.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t1).0, ChaseEvent::None);
        assert_eq!(det2.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(80)).0, ChaseEvent::None);
        assert_eq!(det2.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(160)).0, ChaseEvent::Started);
        for ms in (1_000..=1_600).step_by(100) {
            let shift = if (ms / 100) % 2 == 0 { 0 } else { 4 };
            let _ = det2.update_with_health(&with_horns(&healthy, shift), 100, true, SurvivorHudStatus::Dying, t1 + Duration::from_millis(ms));
        }
        let _ = det2.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(2_000));
        let _ = det2.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t1 + Duration::from_millis(2_100));
        assert_eq!(
            det2.first_hit_at,
            Some(t1 + Duration::from_millis(2_000)),
            "strong-claw false glyph overlap while Healthy must not lose FirstHit breakdown"
        );
    }

    #[test]
    fn pablo_regression_already_injured_blink_during_grace_does_not_inflate_chase() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let obscure = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80)).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0, ChaseEvent::Started);
        // Hit at 2.0s; killer leaves immediately (no more horns after 2.0s).
        let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_000));
        let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_160));
        assert_eq!(det.first_hit_at, Some(t0 + Duration::from_millis(2_000)));
        // At 10.0s (inside 10s grace), portrait blinks unreadable for 500ms, then Injured reconfirms at 10.6s!
        let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(10_000));
        let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(10_500));
        let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(10_600));
        let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(10_760));
        let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(12_100));
        let ChaseEvent::Ended(res) = ev_end else {
            panic!("already-injured portrait blink at 10.6s must NOT reset 10s horn-loss grace")
        };
        assert!(
            (1.9..=2.1).contains(&res.total_sec),
            "reconfirming already-injured state must NOT inflate 2.0s hit-and-run chase to {res:?}"
        );
        assert!(det.last_ended_had_hit_or_down());
    }

    #[test]
    fn pablo_regression_ambush_onset_splash_stealth_hit_and_interrupted_pending_save_short_chases() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let obscure = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };
        let with_horns_obscure = |shift: usize| {
            let mut frame = with_horns(&uncertain, shift);
            paste_hud_patch(&mut frame, &obscure.crop(100, 426, 56, 56), 100, 426);
            frame
        };

        // 3a. Confirmed Healthy immediately before chase -> >=450ms hit-splash right on onset -> Injured -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let onset = t0 + Duration::from_millis(160);
            assert_eq!(det.update_with_health(&with_horns_obscure(0), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns_obscure(4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns_obscure(0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns_obscure(4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(450));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(540));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(620));
            let _ = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "ambush hit with >=450ms onset splash must preserve short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // 3b. Stealth ambush hit lands 80ms BEFORE chase horns appear -> 3.5s chase MUST be saved!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            let onset = t0 + Duration::from_millis(240);
            assert_eq!(det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "stealth ambush hit immediately before horns must preserve short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // 3c. Ambush hit with a single hit-splash frame interrupting pending Injured right before horns MUST still be saved!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(140));
            // Single hit-splash frame clears pending Injured right before horns start.
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(200));
            let onset = t0 + Duration::from_millis(260);
            assert_eq!(det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "single hit-splash frame during onset must not wipe confirmed Healthy");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // 3d. Negative check: a hit taken >450ms BEFORE accidental chase onset must NOT preserve a drive-by!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            // Hit confirmed at +160ms, then 2 seconds pass before accidental 3.5s drive-by chase!
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(240));
            let onset = t0 + Duration::from_millis(2_200);
            assert_eq!(det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(!det.last_ended_had_hit_or_down(), "old hit 2s before accidental drive-by must not count");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }
    }

    #[test]
    fn pablo_regression_unknown_start_gap_and_rapid_consecutive_chases() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let obscure = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };
        let start_chase = |det: &mut ChaseDetector, timer: &mut ChaseTimerState, portrait: &Frame, base: Instant| {
            assert_eq!(det.update_with_health(&with_horns(portrait, 0), 100, true, SurvivorHudStatus::Other, base).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(portrait, 4), 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev, diag) = det.update_with_health(&with_horns(portrait, 0), 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(160));
            assert_eq!(ev, ChaseEvent::Started, "{diag:?}");
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
        };

        // Bug 4: Unknown-start chase confirming Healthy -> >=450ms unreadable gap -> Injured at 11.0s
        // must STILL save the short hit chase, WITHOUT falsely extending last_chase_evidence to 11.0s!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &uncertain, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(500));
            let _ = det.update_with_health(&with_horns(&healthy, 0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(660));
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(4_000));
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(5_000));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(11_000));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(11_160));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else {
                panic!("uncertain 7s gap must NOT extend last_chase_evidence to 11.0s")
            };
            assert!((3.4..=3.6).contains(&res.total_sec), "got {res:?}");
            assert!(det.last_ended_had_hit_or_down(), "hit after gap must still save short chase");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // Bug 5: Rapid consecutive chases (<450ms apart) must NEVER leak Chase #1's hit into accidental Chase #2!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            start_chase(&mut det, &mut timer, &healthy, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_000));
            // Hit at 2.1s, then Chase #1 stops via HUD hidden 100ms later (e.g. menu/end boundary).
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_100));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_180));
            let _ = det.observe_hud_hidden(t0 + Duration::from_millis(2_200));
            let (ev_end1, _) = det.observe_hud_hidden(t0 + Duration::from_millis(7_250));
            let ChaseEvent::Ended(res1) = ev_end1 else { panic!("expected Chase #1 EndedHudHidden") };
            assert!(det.last_ended_had_hit_or_down());
            assert!(timer.on_chase_ended_with_contact(res1, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);

            // Also test <450ms gap with strictly monotonic timestamps (hit at 5.0s, Chase #1 ends at 5.2s, Chase #2 starts at 5.35s).
            let mut det2 = ChaseDetector::load(root);
            let mut timer2 = ChaseTimerState::new();
            start_chase(&mut det2, &mut timer2, &healthy, t0);
            let _ = det2.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(4_800));
            let _ = det2.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(5_000));
            let _ = det2.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(5_080));
            det2.hud_hidden_since = Some(t0 + Duration::from_millis(100));
            let (ev_c1, _) = det2.observe_hud_hidden(t0 + Duration::from_millis(5_200));
            let ChaseEvent::Ended(res1) = ev_c1 else { panic!("expected Chase #1 EndedHudHidden") };
            assert!(timer2.on_chase_ended_with_contact(res1, det2.last_ended_had_hit_or_down()));
            assert_eq!(timer2.history.len(), 1);
            // Accidental 3.5s Chase #2 starts 350ms after the 5.0s hit while ALREADY Injured -> MUST be rejected!
            let t2 = t0 + Duration::from_millis(5_350);
            start_chase(&mut det2, &mut timer2, &injured, t2);
            let _ = det2.update_with_health(&with_horns(&injured, 4), 100, true, SurvivorHudStatus::Other, t2 + Duration::from_millis(3_500));
            let (ev_c2, _) = det2.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t2 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res2) = ev_c2 else { panic!("expected Chase #2 Ended") };
            assert!(!det2.last_ended_had_hit_or_down(), "Chase #1's hit must NEVER leak into Chase #2");
            assert!(timer2.on_chase_ended_with_contact(res2, det2.last_ended_had_hit_or_down()));
            assert_eq!(timer2.history.len(), 1);

            // Also verify observe_hud_hidden (>=450ms Esc pause) marks uncertain_mid_chase consistently with hud_visible=false!
            let mut det3 = ChaseDetector::load(root);
            let mut timer3 = ChaseTimerState::new();
            start_chase(&mut det3, &mut timer3, &healthy, t0);
            let _ = det3.update_with_health(&with_horns(&healthy, 4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let _ = det3.observe_hud_hidden(t0 + Duration::from_millis(4_000));
            let _ = det3.observe_hud_hidden(t0 + Duration::from_millis(4_600));
            let _ = det3.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(7_000));
            let _ = det3.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(7_160));
            assert_eq!(det3.first_hit_at, None, "hit after >=450ms Esc HUD-hidden gap must not fabricate FirstHit");
            let (ev_c3, _) = det3.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res3) = ev_c3 else { panic!("expected Chase #3 Ended at 13.6s without extending to 7.0s") };
            assert!((3.4..=3.6).contains(&res3.total_sec), "got {res3:?}");
            assert!(det3.last_ended_had_hit_or_down());
        }
    }

    #[test]
    fn pablo_astra_audit_regressions_onset_scale_grab_boundaries_tab_and_seq() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let obscure = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
        let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        let horns_strong = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let horns_mod = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let mut data = Vec::with_capacity((png.width() * png.height() * 4) as usize);
            for (y, row) in png.rows().enumerate() {
                for p in row {
                    let v = if y < 30 { 112 + p[0] / 7 } else { 110 };
                    data.extend_from_slice(&[v, v, v, 255]);
                }
            }
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize, strong: bool| {
            let h = if strong { &horns_strong } else { &horns_mod };
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &h[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &h[1], 158 + shift, 448);
            frame
        };
        let with_horns_obscure = |shift: usize, strong: bool| {
            let mut frame = with_horns(&uncertain, shift, strong);
            paste_hud_patch(&mut frame, &obscure.crop(100, 426, 56, 56), 100, 426);
            frame
        };

        // Astra #1: Healthy at 0/80ms -> moderate static horns + occlusion 160..560ms -> moving horns + Injured at 640/720ms -> SAVED!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            for ms in (160..=560).step_by(80) {
                assert_eq!(
                    det.update_with_health(&with_horns_obscure(0, false), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(ms)).0,
                    ChaseEvent::None
                );
            }
            let _ = det.update_with_health(&with_horns(&injured, 4, false), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(640));
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0, false), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(720));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4, false), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert_eq!(res.breakdown, None, "occluded onset hit must not fabricate FirstHit timestamp");
            assert!(det.last_ended_had_hit_or_down(), "Healthy confirmed at onset must preserve hit after occlusion");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // Astra #2: HUD scale correction (95% -> 100%) on an already-injured survivor must NOT fabricate a hit!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let load_pablo_patch = |ms: u64| {
                let path = root.join(format!("tests/fixtures/pablo/2026-11-28/t_{ms:07}ms.png"));
                let img = image::open(path).unwrap().to_rgba8();
                let (w, h) = img.dimensions();
                let mut px = img.into_raw();
                for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2); }
                let patch = Frame::from_bgra(w, h, px);
                let mut frame = Frame::from_bgra(460, 1080, vec![0; 460 * 1080 * 4]);
                paste_hud_patch(&mut frame, &patch, 56, 382);
                frame
            };
            let f0 = load_pablo_patch(93_000);
            let f1 = load_pablo_patch(93_100);
            let f2 = load_pablo_patch(93_200);
            let f3 = load_pablo_patch(93_300);
            let f4 = load_pablo_patch(93_400);
            let f5 = load_pablo_patch(93_500);
            let _ = det.update_with_health(&f0, 95, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&f1, 95, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(100));
            let mut started = false;
            for (ms, f) in [(200u64, &f2), (300, &f3), (400, &f4), (500, &f5)] {
                let (ev, _) = det.update_with_health(f, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(ms));
                if ev == ChaseEvent::Started {
                    started = true;
                    assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
                }
            }
            assert!(started, "expected chase start on 93.2..93.5s fixture");
            let _ = det.update_with_health(&f4, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&f0, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(!det.last_ended_had_hit_or_down(), "HUD scale change 95%->100% must never forge a hit");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty());
        }

        // Astra #3: One grab (`Carried`) followed by >450ms HUD blink + lingering strong claws must NOT create a 2nd 0.16s chase!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let (ev_s, _) = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_800));
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(2_900));
            let (ev_grab, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(2_980));
            let ChaseEvent::Ended(res1) = ev_grab else { panic!("expected Ended on grab") };
            assert!(timer.on_chase_ended_with_contact(res1, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
            // 560ms HUD hide (>450ms FRESHNESS), then returning Carried + strong lingering claws!
            let _ = det.observe_hud_hidden(t0 + Duration::from_millis(3_100));
            for (ms, shift) in [(3_540u64, 0usize), (3_620, 4), (3_700, 0)] {
                let (ev, _) = det.update_with_health(&with_horns(&healthy, shift, true), 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(ms));
                assert_eq!(ev, ChaseEvent::None, "returning Carried + lingering claws must NOT start a phantom 2nd chase at {ms}ms");
            }
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(3_780));
            let (ev_after, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Carried, t0 + Duration::from_millis(3_860));
            assert_eq!(ev_after, ChaseEvent::None);
            assert_eq!(timer.history.len(), 1, "one grab must produce exactly one history entry");
        }

        // Astra #4: Moderate horns at 0ms + strong horns at 160ms + shifted strong horns at 320ms must backdate to 0ms (5.10s saved)!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            // Frame 0: moderate partial horns (`0.49..0.55` NCC, bright enough to overlap Frame 1 with motion_frac < 0.985).
            let horns_mod_bright = ["left", "right"].map(|side| {
                let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                    .unwrap()
                    .to_luma8();
                let mut data = Vec::with_capacity((png.width() * png.height() * 4) as usize);
                for (y, row) in png.rows().enumerate() {
                    for (x, p) in row.enumerate() {
                        let v = if (x + y) % 3 == 0 { 112 + p[0] / 2 } else { 110 };
                        data.extend_from_slice(&[v, v, v, 255]);
                    }
                }
                Frame::from_bgra(png.width(), png.height(), data)
            });
            let mut f0 = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut f0, &healthy.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut f0, &horns_mod_bright[0], 69, 448);
            paste_hud_patch(&mut f0, &horns_mod_bright[1], 158, 448);
            let (e0, d0) = det.update_with_health(&f0, 100, true, SurvivorHudStatus::Other, t0);
            assert_eq!(e0, ChaseEvent::None, "d0={d0:?}");
            let (e1, d1) = det.update_with_health(&with_horns(&healthy, 2, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(e1, ChaseEvent::None, "d1={d1:?}");
            let (ev_s, d2) = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(320));
            assert_eq!(ev_s, ChaseEvent::Started, "d2={d2:?}");
            assert_eq!(det.chase_started_at, Some(t0), "motion+steady start on same frame must backdate to earliest first_horns_at: d0={d0:?} d1={d1:?} d2={d2:?}");
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(5_100));
            let (ev_end, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(15_200));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(res.total_sec >= 5.05, "expected full ~5.10s chase, got {res:?}");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // Astra #5: Single pre-onset Esc-hidden frame (-80ms) must NOT destroy a 160ms-old confirmed Healthy baseline!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let _ = det.observe_hud_hidden(t0 + Duration::from_millis(160));
            let onset = t0 + Duration::from_millis(240);
            assert_eq!(det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, onset).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(80)).0, ChaseEvent::None);
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, onset + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(det.last_ended_had_hit_or_down(), "single Esc tap before ambush must not wipe fresh Healthy baseline");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert_eq!(timer.history.len(), 1);
        }

        // Astra #7: False overlapping Dying glyph on the exact Started frame after clean Healthy must preserve FirstHit breakdown!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let (ev_s, _) = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert_eq!(det.start_health, Some(LocalHealth::Healthy), "already-confirmed Healthy must survive suppressed glyph on Started");
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(240));
            let _ = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_000));
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(2_080));
            let _ = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended") };
            assert!(
                matches!(res.breakdown, Some(ChaseBreakdown::FirstHit { before_sec, after_sec }) if (1.9..=2.1).contains(&before_sec) && (1.4..=1.6).contains(&after_sec)),
                "expected FirstHit 2.0/1.5, got {res:?}"
            );
        }

        // Astra #8: Two brief unreadable blinks separated by suppressed_healthy frames must NOT merge into >=450ms gap!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0, ChaseEvent::Started);
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_000));
            for ms in (1_080..=1_560).step_by(80) {
                let shift = if (ms / 80) % 2 == 0 { 0 } else { 4 };
                let _ = det.update_with_health(&with_horns(&healthy, shift, true), 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(ms));
            }
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_640));
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(1_720));
            let (ev_end, _) = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(1_800));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected EndedDown") };
            assert_eq!(res.breakdown, Some(ChaseBreakdown::Down), "two 80ms blinks separated by suppressed_healthy must preserve Down, got {res:?}");
        }

        // Astra #9: 480ms Esc-hidden gap (4.00..4.48s) polled every 60ms (last hidden at 4.42s) must STILL trigger >=450ms uncertainty!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0, ChaseEvent::Started);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            for ms in (4_000..=4_420).step_by(60) {
                let _ = det.observe_hud_hidden(t0 + Duration::from_millis(ms));
            }
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(4_480));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(4_540));
            assert_eq!(det.first_hit_at, None, "480ms hidden gap ending at 4.48s must mark uncertain regardless of 60ms poll phase");
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(13_600));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected Ended at 13.6s without extending to 4.48s") };
            assert!((3.4..=3.6).contains(&res.total_sec), "got {res:?}");
            assert!(det.last_ended_had_hit_or_down());
        }

        // Astra #10: Second injury after mid-chase heal must NOT be reported as FirstHit when the first injury was obscured!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            assert_eq!(det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160)).0, ChaseEvent::Started);
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_000));
            let _ = det.update_with_health(&obscure, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_560));
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_640));
            let _ = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1_720));
            // Keep chase alive and heal to Healthy at 19s, then take a 2nd injury at 21s and go Down at 22s.
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(10_000));
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(18_920));
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(19_000));
            let _ = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(21_000));
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(21_080));
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(22_000));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(22_080));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected EndedDown") };
            assert!(
                !matches!(res.breakdown, Some(ChaseBreakdown::FirstHit { .. })),
                "second injury at 21s must NOT be misreported as FirstHit: {res:?}"
            );
            assert!(det.last_ended_had_hit_or_down());
        }

        // Astra #11: Direct onset hit strictly after start_at (Healthy at 0ms, horns at 0ms, Injured at 80/160ms) preserves FirstHit!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let _ = det.update_with_health(&healthy, 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let _ = det.update_with_health(&with_horns(&injured, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            let (ev_s, _) = det.update_with_health(&with_horns(&injured, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(240));
            assert_eq!(ev_s, ChaseEvent::Started);
            let _ = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_080));
            let (ev_end, _) = det.update_with_health(&injured, 100, true, SurvivorHudStatus::Dying, t0 + Duration::from_millis(3_160));
            let ChaseEvent::Ended(res) = ev_end else { panic!("expected EndedDown") };
            assert!(
                matches!(res.breakdown, Some(ChaseBreakdown::FirstHit { before_sec, after_sec }) if (0.05..=0.12).contains(&before_sec) && (2.88..=2.96).contains(&after_sec)),
                "direct onset hit at +80ms must preserve FirstHit breakdown, got {res:?}"
            );
        }

        // Astra #12: Holding Tab for >10s after a 3.5s drive-by must expire Chase #1 instead of merging it with fresh horns at 14s!
        {
            let mut det = ChaseDetector::load(root);
            let mut timer = ChaseTimerState::new();
            let t0 = Instant::now();
            let _ = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0);
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
            let (ev_s, _) = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
            assert_eq!(ev_s, ChaseEvent::Started);
            assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
            let _ = det.update_with_health(&with_horns(&healthy, 4, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
            // Simulate holding Tab from 3.7s through 13.9s (no scans), then fresh horns at 14.0s!
            let (ev_exp, _) = det.update_with_health(&with_horns(&healthy, 0, true), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(14_000));
            let ChaseEvent::Ended(res) = ev_exp else {
                panic!("resuming after >10s Tab gap with fresh horns must end expired 3.5s chase first")
            };
            assert!((3.4..=3.6).contains(&res.total_sec), "got {res:?}");
            assert!(timer.on_chase_ended_with_contact(res, det.last_ended_had_hit_or_down()));
            assert!(timer.history.is_empty(), "expired 3.5s drive-by must be discarded instead of merged into 17.5s");
        }

        // Astra #14: ChaseTimerState::session_seq increments across rejected chases so SWF distinguishes consecutive chases!
        {
            let mut timer = ChaseTimerState::new();
            assert!(timer.on_chase_started());
            let seq1 = timer.session_seq();
            assert!(timer.on_chase_ended_after(ChaseResult::elapsed(3.5)));
            assert!(timer.on_chase_started());
            let seq2 = timer.session_seq();
            assert_ne!(seq1, seq2, "consecutive chase after rejection must carry a distinct session_seq");
        }
    }

    #[test]
    fn pablo_generator_repair_and_obsession_camera_pan_never_false_start_or_stick_in_chase() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let load_cropped_hud = |name: &str, canvas_w: u32, ox: usize, oy: usize| -> Frame {
            let png = image::open(root.join("tests/fixtures/teammate-perks").join(name))
                .unwrap()
                .to_rgba8();
            let (pw, ph) = png.dimensions();
            let mut bgra = vec![0u8; canvas_w as usize * 1080 * 4];
            for y in 0..ph as usize {
                for x in 0..pw as usize {
                    let p = png.get_pixel(x as u32, y as u32).0;
                    let dx = ox + x;
                    let dy = oy + y;
                    if dx < canvas_w as usize && dy < 1080 {
                        let off = (dy * canvas_w as usize + dx) * 4;
                        bgra[off] = p[2];
                        bgra[off + 1] = p[1];
                        bgra[off + 2] = p[0];
                        bgra[off + 3] = 255;
                    }
                }
            }
            Frame::from_bgra(canvas_w, 1080, bgra)
        };

        let mut det = ChaseDetector::load(root);
        // 1. Real static Obsession HUD fixtures must never produce aligned strong chase scores.
        for (name, cw, ox) in [
            ("judgment-hud-exits.png", 1920u32, 0usize),
            ("judgment-hud-cheryl-frame.png", 1920, 0),
            ("judgment-hud-lara-frame.png", 1920, 0),
        ] {
            let f = load_cropped_hud(name, cw, ox, 395);
            let (ls, rs, aligned, _, _, _) = det.sample_own_horns(&f, 100, 1.0).unwrap();
            assert!(
                !aligned || ls.min(rs) < 0.35,
                "static Obsession on {name} must stay well below chase threshold (L={ls:.3} R={rs:.3})"
            );
        }
        // Aligned real active-chase frame (`judgment-hud-nea-frame.png`, cropped 9px from left edge)
        // must remain strongly matched after masking the upper-right Activity Circle!
        let nea_aligned = load_cropped_hud("judgment-hud-nea-frame.png", 1920, 9, 395);
        let (nls, nrs, n_aligned, n_cont, _, _) = det.sample_own_horns(&nea_aligned, 100, 1.0).unwrap();
        assert!(
            (n_aligned || n_cont) && nls.min(nrs) >= 0.45,
            "real chase claws on judgment-hud-nea-frame must remain strongly matched (L={nls:.3} R={nrs:.3} aligned={n_aligned} cont={n_cont})"
        );

        // 2. Real static Obsession HUD (`judgment-hud-exits.png`) with camera lighting shift
        //    (dark -> bright -> dark while sitting on a generator looking around!)
        //    MUST NEVER start a false chase!
        det.reset();
        let t0 = Instant::now();
        let obs_exits = load_cropped_hud("judgment-hud-exits.png", 1920, 0, 395);
        for step in 0..30u64 {
            let mut f = obs_exits.clone();
            // Simulate panning camera on a gen between dark wall and sunlit area/sparks
            let phase = ((step as f32 * 0.45).sin() * 48.0) as i16;
            let raw = f.bgra_mut();
            for y in 382..526usize {
                for x in 56..200usize {
                    let dx = x as i32 - 128;
                    let dy = y as i32 - 454;
                    if dx * dx + dy * dy < 36 * 36 {
                        continue;
                    }
                    let off = (y * 1920 + x) * 4;
                    let mx = raw[off].max(raw[off + 1]).max(raw[off + 2]);
                    if mx >= 150 {
                        continue; // preserve Obsession brackets
                    }
                    for c in 0..3 {
                        raw[off + c] = (raw[off + c] as i16 + phase).clamp(15, 220) as u8;
                    }
                }
            }
            let (ev, diag) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(
                ev,
                ChaseEvent::None,
                "static Obsession panning camera on gen false-started at step {step}: {diag:?}"
            );
        }

        // 3. Real active chase on Obsession ends -> static Obsession claws remain while sitting on gen:
        //    chase MUST end cleanly after HORN_LOSS_TIMEOUT instead of staying stuck in chase forever!
        det.reset();
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [108 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let make_obs_chase = |shift: usize| -> Frame {
            let mut f = obs_exits.clone();
            let stride = f.width as usize * 4;
            let bgra = f.bgra_mut();
            for (patch, px) in [(&horn_pngs[0], 69 - shift), (&horn_pngs[1], 158 + shift)] {
                for (dy, row) in patch.rows().enumerate() {
                    for (dx, src) in row.as_chunks::<4>().0.iter().enumerate() {
                        if src[0] <= 112 { continue; }
                        let off = (448 + dy) * stride + (px + dx) * 4;
                        for c in 0..3 {
                            bgra[off + c] = bgra[off + c].max(src[c]);
                        }
                    }
                }
            }
            f
        };
        assert_eq!(det.update_with_health(&make_obs_chase(5), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&make_obs_chase(9), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(65)).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&make_obs_chase(5), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(130)).0, ChaseEvent::Started);
        // Now chase claws vanish; player sits on gen with static Obsession claws for 12s
        let mut ended = false;
        for step in 1..=200u64 {
            let (ev, _) = det.update_with_health(
                &obs_exits,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(130 + step * 65),
            );
            if matches!(ev, ChaseEvent::Ended(_)) {
                ended = true;
                break;
            }
        }
        assert!(ended, "Obsession chase must end once chase claws disappear (static Obsession claws must not keep chase alive forever!)");

        // 4. Repairing a generator: active Activity Circle (white generator icon + filling progress ring
        //    at dx=+76, dy=-14, r=19..21) + moving high-contrast background behind portrait MUST NOT false-start!
        det.reset();
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let cheryl = load_cropped_hud("judgment-hud-cheryl-frame.png", 1920, 0, 395);
        // Extract real DBD activity circle badge from cheryl slot 3 (centered at 204, 705)
        let real_activity_badge = cheryl.crop(204 - 23, 705 - 23, 46, 46);
        let t_gen = Instant::now();
        for step in 0..40u64 {
            let mut f = Frame::from_bgra(460, 1080, vec![75; 460 * 1080 * 4]);
            paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
            // Paste real DBD Activity Circle right next to slot 0 at (204-23, 440-23) = (181, 417)
            paste_hud_patch(&mut f, &real_activity_badge, 181, 417);
            // Draw advancing circular yellow/white progress arc around (204, 440) r=17..20
            let progress_deg = (step as f32 / 40.0) * 360.0;
            let raw = f.bgra_mut();
            for dy in -21i32..=21 {
                for dx in -21i32..=21 {
                    let r2 = dx * dx + dy * dy;
                    if (16 * 16..=20 * 20).contains(&r2) {
                        let ang = (dx as f32).atan2(-dy as f32).to_degrees().rem_euclid(360.0);
                        if ang <= progress_deg {
                            let off = ((440 + dy) as usize * 460 + (204 + dx) as usize) * 4;
                            raw[off] = 240;
                            raw[off + 1] = 245;
                            raw[off + 2] = 250;
                            raw[off + 3] = 255;
                        }
                    }
                }
            }
            // Add moving bright/dark clutter (like snow/generator pipes) on left side of portrait
            let shift = (step % 5) as usize;
            paste_hud_patch(&mut f, &horn_pngs[0], 69 - shift, 448);
            // Also weak noisy shape on right side while gen icon is active
            let mut weak_right = horn_pngs[1].clone();
            for px in weak_right.bgra_mut().as_chunks_mut::<4>().0 {
                for ch in &mut px[..3] {
                    *ch = 75 + (ch.saturating_sub(108)) / 2;
                }
            }
            paste_hud_patch(&mut f, &weak_right, 158 + shift, 448);
            let (ev, diag) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t_gen + Duration::from_millis(step * 65),
            );
            assert_eq!(
                ev,
                ChaseEvent::None,
                "active generator repair Activity Icon must prevent false chase start at step {step}: {diag:?}"
            );
        }

        // 5. Direct Activity Icon verification across ALL real DBD HUD fixtures:
        //    - Active healing (cheryl slot 3) and active recovery (nea slot 3) MUST detect Some(...)
        //    - Empty circles (cheryl/lara/exits slots 0..2, exits slot 3 over BRIGHT SNOW, nea slot 0 in REAL CHASE!) MUST return None!
        {
            let exits = load_cropped_hud("judgment-hud-exits.png", 1920, 0, 395);
            let lara = load_cropped_hud("judgment-hud-lara-frame.png", 1920, 0, 395);
            let nea = load_cropped_hud("judgment-hud-nea-frame.png", 1920, 9, 395);
            for slot in 0..4 {
                assert!(
                    det.detect_local_activity_icon(&exits, slot, 100, 1.0).is_none(),
                    "empty activity circle on exits slot {slot} (including bright snow!) must not false-trigger"
                );
                assert!(
                    det.detect_local_activity_icon(&lara, slot, 100, 1.0).is_none(),
                    "empty activity circle on lara slot {slot} must not false-trigger"
                );
            }
            for slot in 0..3 {
                assert!(
                    det.detect_local_activity_icon(&cheryl, slot, 100, 1.0).is_none(),
                    "empty activity circle on cheryl slot {slot} must not false-trigger"
                );
                assert!(
                    det.detect_local_activity_icon(&nea, slot, 100, 1.0).is_none(),
                    "nea slot {slot} (slot 0 = real live chase!) must not false-trigger activity icon"
                );
            }
            assert!(
                det.detect_local_activity_icon(&cheryl, 3, 100, 1.0).is_some(),
                "real active DBD healing icon on cheryl slot 3 must be detected"
            );
            assert!(
                det.detect_local_activity_icon(&nea, 3, 100, 1.0).is_some(),
                "real active DBD recovery icon on nea slot 3 must be detected"
            );
        }

        // 6. Instant 0ms recovery when letting go of a generator to sprint into a chase
        //    (preserving Healthy -> ambush Injured tracking across the gen-to-chase transition!).
        {
            det.reset();
            let mut gen_frame = Frame::from_bgra(460, 1080, vec![75; 460 * 1080 * 4]);
            paste_hud_patch(&mut gen_frame, &healthy.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut gen_frame, &real_activity_badge, 181, 417);
            let t1 = Instant::now();
            // Sitting on gen for 10 frames: confirmed Healthy AND activity_active == true
            for step in 0..10u64 {
                assert_eq!(
                    det.update_with_health(
                        &gen_frame,
                        100,
                        true,
                        SurvivorHudStatus::Other,
                        t1 + Duration::from_millis(step * 65),
                    )
                    .0,
                    ChaseEvent::None
                );
            }
            // Player lets go of gen (activity circle disappears!) and real chase starts immediately!
            let make_clean_chase = |shift: usize| -> Frame {
                let mut f = Frame::from_bgra(460, 1080, vec![75; 460 * 1080 * 4]);
                paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
                paste_hud_patch(&mut f, &horn_pngs[0], 69 - shift, 448);
                paste_hud_patch(&mut f, &horn_pngs[1], 158 + shift, 448);
                f
            };
            let leave_at = t1 + Duration::from_millis(700);
            assert_eq!(det.update_with_health(&make_clean_chase(0), 100, true, SurvivorHudStatus::Other, leave_at).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&make_clean_chase(4), 100, true, SurvivorHudStatus::Other, leave_at + Duration::from_millis(65)).0, ChaseEvent::None);
            let (ev_s, diag_s) = det.update_with_health(&make_clean_chase(0), 100, true, SurvivorHudStatus::Other, leave_at + Duration::from_millis(130));
            assert_eq!(ev_s, ChaseEvent::Started, "leaving gen into real chase must start in 130ms with 0ms lag: {diag_s:?}");
            assert_eq!(det.chase_started_at, Some(leave_at));

            // 7. After escaping the chase at +6.0s and sitting down on a generator (activity icon active,
            //    no chase claws), the chase ends promptly after ~1.5s on the gen (NOT 10s!) and records
            //    exact 6.0s chase duration (NOT inflated by the 1.5s gen repair time!).
            assert_eq!(
                det.update_with_health(&make_clean_chase(4), 100, true, SurvivorHudStatus::Other, leave_at + Duration::from_millis(6_000)).0,
                ChaseEvent::None
            );
            let mut ended_res = None;
            for step in 0..35u64 {
                let ts = leave_at + Duration::from_millis(6_100 + step * 65);
                let (ev, _) = det.update_with_health(&gen_frame, 100, true, SurvivorHudStatus::Other, ts);
                if let ChaseEvent::Ended(res) = ev {
                    ended_res = Some((ts.duration_since(leave_at).as_millis(), res));
                    break;
                }
            }
            let (ended_ms, res) = ended_res.expect("sitting on gen with no chase claws must end chase promptly (~1.5s)");
            assert!(
                ended_ms < 8_500,
                "chase must end promptly on gen (~7.6s) rather than waiting 10s HORN_LOSS_TIMEOUT, got {ended_ms}ms"
            );
            assert!(
                (5.9..=6.1).contains(&res.total_sec),
                "chase duration must reflect exact last_chase_evidence (6.0s), not gen time, got {res:?}"
            );
        }

        // 8. Moving speckled snow/foliage behind empty Activity Circle during a real chase
        //    must NEVER lock `activity_active` (static IoU rejects moving background) or block chase!
        {
            det.reset();
            let t2 = Instant::now();
            let mut started = false;
            for step in 0..10u64 {
                let shift = (step % 2 * 4) as usize;
                let mut f = Frame::from_bgra(460, 1080, vec![75; 460 * 1080 * 4]);
                paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
                paste_hud_patch(&mut f, &horn_pngs[0], 69 - shift, 448);
                paste_hud_patch(&mut f, &horn_pngs[1], 158 + shift, 448);
                // Moving high-contrast snow+grass stripes scrolling rapidly across (204, 440)
                let raw = f.bgra_mut();
                let scroll = (step * 9) as i32;
                for dy in -21i32..=21 {
                    for dx in -21i32..=21 {
                        let pat = ((dx + scroll).rem_euclid(7) < 2) ^ ((dy + scroll).rem_euclid(7) < 2);
                        let v = if pat { 225u8 } else { 42u8 };
                        let off = ((440 + dy) as usize * 460 + (204 + dx) as usize) * 4;
                        raw[off..off + 3].fill(v);
                    }
                }
                let (ev, _) = det.update_with_health(
                    &f,
                    100,
                    true,
                    SurvivorHudStatus::Other,
                    t2 + Duration::from_millis(step * 65),
                );
                if ev == ChaseEvent::Started {
                    started = true;
                    break;
                }
            }
            assert!(started, "moving high-contrast foliage behind empty Activity Circle must not block a real chase");
        }
    }

    #[test]
    fn pablo_activity_icon_works_on_bright_snow_reshade_low_hud_scale_720p_and_camera_pan() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let load_cropped_hud = |name: &str, canvas_w: u32, ox: usize, oy: usize| -> Frame {
            let png = image::open(root.join("tests/fixtures/teammate-perks").join(name))
                .unwrap()
                .to_rgba8();
            let (pw, ph) = png.dimensions();
            let mut bgra = vec![0u8; canvas_w as usize * 1080 * 4];
            for y in 0..ph as usize {
                for x in 0..pw as usize {
                    let p = png.get_pixel(x as u32, y as u32).0;
                    let dx = ox + x;
                    let dy = oy + y;
                    if dx < canvas_w as usize && dy < 1080 {
                        let off = (dy * canvas_w as usize + dx) * 4;
                        bgra[off] = p[2];
                        bgra[off + 1] = p[1];
                        bgra[off + 2] = p[0];
                        bgra[off + 3] = 255;
                    }
                }
            }
            Frame::from_bgra(canvas_w, 1080, bgra)
        };

        // Helper: draws a realistic DBD Generator Activity Circle at (acx, acy) over arbitrary background:
        // - Semi-transparent dark circle backing (alpha = 0.35 over background -> on bright snow v=220, backing v=143!)
        // - Crisp white (or ReShade-tinted) generator silhouette inside r <= 11
        // - Optional progress arc (white / yellow toolbox / red debuff) at r = 16..20
        let draw_gen_activity = |f: &mut Frame,
                                 acx: i32,
                                 acy: i32,
                                 scale: f32,
                                 icon_bgr: [u8; 3],
                                 ring_bgr: [u8; 3],
                                 progress_deg: f32| {
            let w = f.width as i32;
            let h = f.height as i32;
            let raw = f.bgra_mut();
            let rad = (22.0 * scale).ceil() as i32;
            for dy in -rad..=rad {
                let y = acy + dy;
                if !(0..h).contains(&y) {
                    continue;
                }
                for dx in -rad..=rad {
                    let x = acx + dx;
                    if !(0..w).contains(&x) {
                        continue;
                    }
                    let nx = dx as f32 / scale;
                    let ny = dy as f32 / scale;
                    let r = (nx * nx + ny * ny).sqrt();
                    let off = (y as usize * w as usize + x as usize) * 4;
                    if r <= 20.5 {
                        // Semi-transparent dark backing (40% dark overlay, like real DBD HUD)
                        for c in 0..3 {
                            raw[off + c] = ((raw[off + c] as f32) * 0.62 + 8.0).round() as u8;
                        }
                    }
                    if (16.5..=20.2).contains(&r) {
                        let ang = nx.atan2(-ny).to_degrees().rem_euclid(360.0);
                        if ang <= progress_deg {
                            raw[off] = ring_bgr[0];
                            raw[off + 1] = ring_bgr[1];
                            raw[off + 2] = ring_bgr[2];
                            raw[off + 3] = 255;
                        } else {
                            // Subtle dark rim around unfilled track
                            for c in 0..3 {
                                raw[off + c] = ((raw[off + c] as f32) * 0.72).round() as u8;
                            }
                        }
                    }
                    // Realistic compact DBD Generator icon (base chassis + 3 vertical pistons + side lever)
                    let in_base = (-8.5..=8.5).contains(&nx) && (1.0..=7.5).contains(&ny);
                    let in_left_piston = (-7.0..=-4.0).contains(&nx) && (-7.5..=1.5).contains(&ny);
                    let in_mid_piston = (-1.5..=1.5).contains(&nx) && (-8.5..=1.5).contains(&ny);
                    let in_right_piston = (4.0..=7.0).contains(&nx) && (-6.5..=1.5).contains(&ny);
                    let in_top_bar = (-7.5..=7.5).contains(&nx) && (-5.5..=-3.5).contains(&ny);
                    if in_base || in_left_piston || in_mid_piston || in_right_piston || in_top_bar {
                        raw[off] = icon_bgr[0];
                        raw[off + 1] = icon_bgr[1];
                        raw[off + 2] = icon_bgr[2];
                        raw[off + 3] = 255;
                    }
                }
            }
        };

        let mut det = ChaseDetector::load(root);
        let mut failures: Vec<String> = Vec::new();

        // 1. Bright snow background (Ormond / Eyrie, bg=225 -> translucent backing v=148 > 125!)
        //    with fresh 5% progress generator icon MUST be detected!
        {
            let mut f = Frame::from_bgra(460, 1080, vec![225u8; 460 * 1080 * 4]);
            draw_gen_activity(&mut f, 204, 440, 1.0, [248, 248, 250], [248, 248, 250], 18.0);
            if det.detect_local_activity_icon(&f, 0, 100, 1.0).is_none() {
                failures.push("case1: bright snow (backing v~148 > 125) at 5% progress missed".into());
            }
        }

        // 2. Warm ReShade LUT (sat=135 on white icon, matching sample_own_horns_internal's sat<148!)
        //    with yellow Toolbox progress bar MUST be detected!
        {
            let mut f = Frame::from_bgra(460, 1080, vec![65u8; 460 * 1080 * 4]);
            draw_gen_activity(&mut f, 204, 440, 1.0, [115, 195, 245], [50, 210, 245], 120.0);
            if det.detect_local_activity_icon(&f, 0, 100, 1.0).is_none() {
                failures.push("case2: warm ReShade LUT (sat=135) missed".into());
            }
        }

        // 3. 75% HUD scale at 720p (1280x720, k = 0.6667 * 0.75 = 0.50 -> 2x bilinear upscale to 48x48!)
        //    even over a mid-bright background (bg=165 -> lower icon-to-backing contrast!)
        {
            let mut f = Frame::from_bgra(320, 720, vec![165u8; 320 * 720 * 4]);
            let k = f.ui_ref_scale() * 0.75;
            let acx = ((128.0 + 75.5) * k).round() as i32;
            let acy = (f.hud_y_px(454.0, 75) - 14.0 * k).round() as i32;
            draw_gen_activity(&mut f, acx, acy, k, [226, 228, 232], [226, 228, 232], 35.0);
            if det.detect_local_activity_icon(&f, 0, 75, k).is_none() {
                failures.push("case3: 720p + 75% HUD scale (k=0.50, mid-bright bg) missed".into());
            }
        }

        // 3b. Native 16:10 (1920x1200, matching live diag log!) generator repair MUST be detected!
        {
            let mut f = Frame::from_bgra(460, 1200, vec![190u8; 460 * 1200 * 4]);
            let k = f.ui_ref_scale();
            let acx = ((128.0 + 75.5) * k).round() as i32;
            let acy = (f.hud_y_px(454.0, 100) - 14.0 * k).round() as i32;
            draw_gen_activity(&mut f, acx, acy, k, [244, 246, 250], [50, 200, 245], 60.0);
            if det.detect_local_activity_icon(&f, 0, 100, k).is_none() {
                failures.push("case3b: 1920x1200 (16:10) generator icon missed".into());
            }
        }

        // 4. Real `judgment-hud-exits.png` (empty circle over bright snow!) and `judgment-hud-nea-frame.png`
        {
            let exits = load_cropped_hud("judgment-hud-exits.png", 1920, 0, 395);
            let nea = load_cropped_hud("judgment-hud-nea-frame.png", 1920, 9, 395);
            for slot in 0..4 {
                if det.detect_local_activity_icon(&exits, slot, 100, 1.0).is_some() {
                    failures.push(format!("case4: exits slot {slot} false-triggered"));
                }
            }
            if det.detect_local_activity_icon(&nea, 0, 100, 1.0).is_some() {
                failures.push("case4: nea slot 0 chase false-triggered".into());
            }
            if det.detect_local_activity_icon(&nea, 3, 100, 1.0).is_none() {
                failures.push("case4: nea slot 3 recovery missed".into());
            }
            // Static diagonal bright-snow / dark-rock 3D wall edge cutting across an EMPTY Activity Circle
            // MUST NOT falsely look like a centered HUD icon!
            let mut wall_edge = Frame::from_bgra(460, 1080, vec![42u8; 460 * 1080 * 4]);
            {
                let raw = wall_edge.bgra_mut();
                for dy in -28i32..=28 {
                    for dx in -28i32..=28 {
                        if dx + dy >= 1 {
                            let off = ((440 + dy) as usize * 460 + (204 + dx) as usize) * 4;
                            raw[off..off + 3].fill(218);
                        }
                    }
                }
            }
            if det.detect_local_activity_icon(&wall_edge, 0, 100, 1.0).is_some() {
                failures.push("case4b: static diagonal snow/rock wall edge falsely triggered activity icon!".into());
            }
        }

        // 5. Post-chase gen settle with dark<->snow camera pan + 1-frame spark dip
        {
            det.reset();
            let healthy = hud_fixture(root, "live-hudslice-injured.png");
            let horn_pngs = ["left", "right"].map(|side| {
                let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                    .unwrap()
                    .to_luma8();
                let data = png.pixels().flat_map(|p| [108 + p[0] / 2; 4]).collect();
                Frame::from_bgra(png.width(), png.height(), data)
            });
            let make_chase = |shift: usize| -> Frame {
                let mut f = Frame::from_bgra(460, 1080, vec![75; 460 * 1080 * 4]);
                paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
                paste_hud_patch(&mut f, &horn_pngs[0], 69 - shift, 448);
                paste_hud_patch(&mut f, &horn_pngs[1], 158 + shift, 448);
                f
            };
            let t0 = Instant::now();
            assert_eq!(det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, t0).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&make_chase(4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(65)).0, ChaseEvent::None);
            assert_eq!(det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(130)).0, ChaseEvent::Started);
            assert_eq!(det.update_with_health(&make_chase(4), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(6_000)).0, ChaseEvent::None);

            let mut ended_at_ms = None;
            for step in 0..35u64 {
                let ts = t0 + Duration::from_millis(6_100 + step * 65);
                let bg_v = if step % 6 < 3 { 220u8 } else { 55u8 };
                let mut f = Frame::from_bgra(460, 1080, vec![bg_v; 460 * 1080 * 4]);
                paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
                if step != 15 {
                    draw_gen_activity(&mut f, 204, 440, 1.0, [245, 246, 250], [245, 246, 250], (step as f32) * 8.0);
                }
                let (ev, _) = det.update_with_health(&f, 100, true, SurvivorHudStatus::Other, ts);
                if matches!(ev, ChaseEvent::Ended(_)) {
                    ended_at_ms = Some(ts.duration_since(t0).as_millis());
                    break;
                }
            }
            if !ended_at_ms.is_some_and(|ms| ms < 8_200) {
                failures.push(format!("case5: dark<->snow pan + 1-frame spark dip ended_at_ms={ended_at_ms:?}"));
            }
        }
        assert!(failures.is_empty(), "Pablo activity failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn obsession_expanding_oscillating_brackets_start_continue_and_end_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));

        // Helper: renders a 460x1080 portrait patch at `slot` with realistic curved white DBD
        // Obsession brackets (`y = 46..92` in normalized 144x144 coords) flanking the portrait
        // with tight dark drop-shadow outlines, centered around `x = 72` at exact `span = rx - lx`.
        let make_obsession_frame = |slot: usize, span: Option<i32>, bg_luma: u8| -> Frame {
            let (w, h) = (460usize, 1080usize);
            let mut f = Frame::from_bgra(w as u32, h as u32, [bg_luma, bg_luma, bg_luma, 255].repeat(w * h));
            let cx = REF_PORTRAIT_X as i32;
            let cy = REF_PORTRAIT_Y[slot] as i32;
            let raw = f.bgra_mut();
            // Dark circular survivor portrait (`r <= 28`)
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let off = ((cy + dy) as usize * w + (cx + dx) as usize) * 4;
                        let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 150 } else { 72 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            if let Some(sp) = span {
                let half_sp = sp / 2;
                let left_peak = cx - half_sp;
                let right_peak = cx + (sp - half_sp);
                // Curved Obsession brackets spanning y_rel = -26..=+20 (normalized y = 46..92)
                for dy in -26i32..=20 {
                    // Gently curves inward at top & bottom like real DBD Obsession bone claws
                    let curve = ((dy + 3).abs() * (dy + 3).abs()) / 150;
                    for &(base_x, sign) in &[(left_peak + curve, 1i32), (right_peak - curve, -1i32)] {
                        // 2px dark drop shadow flanking both sides of the 4px white claw stroke
                        for ox in -4i32..=4 {
                            let x = base_x + ox * sign;
                            let y = cy + dy;
                            if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                                let off = (y as usize * w + x as usize) * 4;
                                let v = if ox.abs() <= 1 { 238u8 } else { 32u8 };
                                raw[off..off + 3].fill(v);
                            }
                        }
                    }
                }
            }
            f
        };

        for slot in [0usize, 3usize] {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();

            // 1. Static idle Obsession brackets (`span = 83`) over dark & bright snow background:
            //    MUST NEVER false-start!
            for step in 0..15u64 {
                let bg = if step % 4 < 2 { 195u8 } else { 52u8 };
                let f = make_obsession_frame(slot, Some(83), bg);
                let (ev, diag) = det.update_with_health_slot(
                    &f,
                    slot,
                    100,
                    true,
                    SurvivorHudStatus::Other,
                    t0 + Duration::from_millis(step * 100),
                );
                assert_eq!(ev, ChaseEvent::None, "slot {slot} idle Obsession false-started at step {step}: {diag:?}");
            }

            // 2. Real Obsession chase (brackets expand outward and oscillate `83 -> 89 -> 94 -> 98 -> 96 -> 102 -> 93 -> 104`):
            //    MUST start cleanly and stay in chase!
            let chase_spans = [89, 94, 98, 96, 102, 100, 93, 92, 104, 98];
            let mut started_at = None;
            for (i, &sp) in chase_spans.iter().enumerate() {
                let ts = t0 + Duration::from_millis(1_500 + i as u64 * 100);
                let bg = if i % 3 == 0 { 195u8 } else { 68u8 };
                let f = make_obsession_frame(slot, Some(sp), bg);
                let (ev, _) = det.update_with_health_slot(&f, slot, 100, true, SurvivorHudStatus::Other, ts);
                if ev == ChaseEvent::Started {
                    started_at = Some(i);
                }
            }
            assert!(
                started_at.is_some() && det.in_chase,
                "slot {slot}: real expanding/oscillating Obsession chase brackets must start Pablo cleanly!"
            );

            // 3. Escape: brackets snap back to static idle `span = 83` -> chase MUST end after 10s timeout!
            let mut ended = false;
            for step in 1..=120u64 {
                let ts = t0 + Duration::from_millis(2_500 + step * 100);
                let f = make_obsession_frame(slot, Some(83), 185);
                let (ev, _) = det.update_with_health_slot(&f, slot, 100, true, SurvivorHudStatus::Other, ts);
                if matches!(ev, ChaseEvent::Ended(_)) {
                    ended = true;
                    break;
                }
            }
            assert!(ended, "slot {slot}: static idle Obsession brackets (span=83) must NOT keep ended chase alive forever");
        }

        // 4. Non-Obsession portrait over bright shifting snow wall (NO brackets at all):
        //    MUST NEVER false-start!
        let mut det_snow = ChaseDetector::load(root);
        let t_s = Instant::now();
        for step in 0..20u64 {
            let bg = if step % 2 == 0 { 222u8 } else { 188u8 };
            let f = make_obsession_frame(0, None, bg);
            let (ev, diag) = det_snow.update_with_health_slot(
                &f,
                0,
                100,
                true,
                SurvivorHudStatus::Other,
                t_s + Duration::from_millis(step * 100),
            );
            assert_eq!(ev, ChaseEvent::None, "bright snow wall without brackets false-started at step {step}: {diag:?}");
        }

        // 5. Tall vertical railings/tree trunks (y=20..120) on non-Obsession AND one-sided
        //    vertical pole sliding past an idle Obsession MUST NEVER false-start!
        let make_bar_frame = |with_idle_obs: bool, left_bar_x: Option<i32>, right_bar_x: Option<i32>| -> Frame {
            let (w, h) = (460usize, 1080usize);
            let mut f = Frame::from_bgra(w as u32, h as u32, [60u8, 60, 60, 255].repeat(w * h));
            let cx = REF_PORTRAIT_X as i32;
            let cy = REF_PORTRAIT_Y[0] as i32;
            let raw = f.bgra_mut();
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let off = ((cy + dy) as usize * w + (cx + dx) as usize) * 4;
                        let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 160 } else { 80 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            if with_idle_obs {
                for y in 46..=92i32 {
                    let dy = y - 72;
                    for (side_x, dir) in [(30i32, -1i32), (114i32, 1i32)] {
                        let curve = ((dy * dy) as f32 / 240.0).round() as i32;
                        let bx = cx - 72 + side_x - dir * curve;
                        for ddx in -1..=1 {
                            let off = ((cy - 72 + y) as usize * w + (bx + ddx) as usize) * 4;
                            let v = if ddx == 0 { 225 } else { 22 };
                            raw[off..off + 3].fill(v);
                        }
                    }
                }
            }
            for bar_x in [left_bar_x, right_bar_x].into_iter().flatten() {
                for y in 20..=120i32 {
                    let gx = cx - 72 + bar_x;
                    for ddx in -2..=2 {
                        let off = ((cy - 72 + y) as usize * w + (gx + ddx) as usize) * 4;
                        let v = if ddx.abs() <= 1 { 245 } else { 15 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            f
        };
        let mut det_bars = ChaseDetector::load(root);
        let t_b = Instant::now();
        for (i, &(lx, rx)) in [(25, 118), (22, 116), (19, 114), (24, 120), (20, 116), (17, 113), (23, 121), (18, 117)]
            .iter()
            .enumerate()
        {
            let f = make_bar_frame(false, Some(lx), Some(rx));
            let (ev, diag) = det_bars.update_with_health_slot(
                &f,
                0,
                100,
                true,
                SurvivorHudStatus::Other,
                t_b + Duration::from_millis(i as u64 * 100),
            );
            assert_eq!(ev, ChaseEvent::None, "non-Obsession vertical railings false-started at step {i}: {diag:?}");
        }
        let mut det_one_side = ChaseDetector::load(root);
        for (i, &bar_x) in [22, 18, 24, 17, 21, 16, 23, 18].iter().enumerate() {
            let f = make_bar_frame(true, Some(bar_x), None);
            let (ev, diag) = det_one_side.update_with_health_slot(
                &f,
                0,
                100,
                true,
                SurvivorHudStatus::Other,
                t_b + Duration::from_millis(i as u64 * 100),
            );
            assert_eq!(ev, ChaseEvent::None, "idle Obsession + one-sided vertical pole false-started at step {i}: {diag:?}");
        }

        // 6. Warm/orange ReShade-tinted Obsession chase brackets (`sat ~ 132`) MUST still detect cleanly!
        let mut det_rs = ChaseDetector::load(root);
        let t_rs = Instant::now();
        let mut rs_started = false;
        for (i, &sp) in [83, 83, 89, 94, 98, 96, 102, 95].iter().enumerate() {
            let mut f = make_obsession_frame(0, Some(sp), 64);
            for px in f.bgra_mut().chunks_exact_mut(4) {
                // Apply warm orange ReShade tint to bright bracket strokes (`sat ~ 130`)
                if px[0] >= 200 && px[1] >= 200 && px[2] >= 200 {
                    px[0] = 114; // B
                    px[1] = 186; // G
                    px[2] = 236; // R
                }
            }
            let (ev, _) = det_rs.update_with_health_slot(
                &f,
                0,
                100,
                true,
                SurvivorHudStatus::Other,
                t_rs + Duration::from_millis(i as u64 * 100),
            );
            if ev == ChaseEvent::Started {
                rs_started = true;
            }
        }
        assert!(rs_started && det_rs.in_chase, "warm ReShade-tinted Obsession brackets must still start Pablo chase");
    }

    #[test]
    fn astra_audit_obsession_stationary_clutter_backdating_and_three_miss_onset() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));

        // Helper: renders curved white brackets at explicit `(lx, rx)` in normalized 144x144 coords.
        let make_obs_lr = |slot: usize, lr: Option<(i32, i32)>, bg_luma: u8| -> Frame {
            let (w, h) = (460usize, 1080usize);
            let mut f = Frame::from_bgra(w as u32, h as u32, [bg_luma, bg_luma, bg_luma, 255].repeat(w * h));
            let cx = REF_PORTRAIT_X as i32;
            let cy = REF_PORTRAIT_Y[slot] as i32;
            let raw = f.bgra_mut();
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let off = ((cy + dy) as usize * w + (cx + dx) as usize) * 4;
                        let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 150 } else { 72 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            if let Some((lx, rx)) = lr {
                let left_peak = cx - 72 + lx;
                let right_peak = cx - 72 + rx;
                for dy in -26i32..=20 {
                    let curve = ((dy + 3).abs() * (dy + 3).abs()) / 150;
                    for &(base_x, sign) in &[(left_peak + curve, 1i32), (right_peak - curve, -1i32)] {
                        for ox in -4i32..=4 {
                            let x = base_x + ox * sign;
                            let y = cy + dy;
                            if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                                let off = (y as usize * w + x as usize) * 4;
                                let v = if ox.abs() <= 1 { 238u8 } else { 32u8 };
                                raw[off..off + 3].fill(v);
                            }
                        }
                    }
                }
            }
            f
        };

        // Bug 3: Stationary background clutter producing `(lx, rx, span) = (21, 122, 101)` must NOT
        // keep an active chase alive indefinitely (both after an Obsession chase AND after a normal
        // non-Obsession chase)!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            // Start an Obsession chase via oscillating brackets.
            let onset = [(28, 117), (25, 119), (22, 121), (24, 120), (20, 122), (25, 118)];
            for (i, &lr) in onset.iter().enumerate() {
                let _ = det.update_with_health_slot(
                    &make_obs_lr(0, Some(lr), 68),
                    0,
                    100,
                    true,
                    SurvivorHudStatus::Other,
                    t0 + Duration::from_millis(i as u64 * 100),
                );
            }
            assert!(det.in_chase, "precondition: oscillating Obsession brackets must start chase");

            // Hold stationary `(21, 122)` (span=101, zero motion) for 15 seconds -> chase MUST end!
            let static_clutter = make_obs_lr(0, Some((21, 122)), 68);
            let mut ended = false;
            for step in 1..=150u64 {
                let ts = t0 + Duration::from_millis(600 + step * 100);
                let (ev, _) = det.update_with_health_slot(
                    &static_clutter,
                    0,
                    100,
                    true,
                    SurvivorHudStatus::Other,
                    ts,
                );
                if matches!(ev, ChaseEvent::Ended(_)) {
                    ended = true;
                    break;
                }
            }
            assert!(
                ended && !det.in_chase,
                "Bug 3: stationary (21, 122, span=101) background clutter must NOT keep chase alive indefinitely"
            );
        }

        // Bug 10: One-sided alternation `(24, 118)` / `(24, 123)` every 100ms for 5s followed by
        // bilateral `(20, 123)` must NEVER backdate `chase_started_at` beyond the 850ms window!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let f_a = make_obs_lr(0, Some((24, 118)), 68);
            let f_b = make_obs_lr(0, Some((24, 123)), 68);
            for step in 0..50u64 {
                let ts = t0 + Duration::from_millis(step * 100);
                let f = if step % 2 == 0 { &f_a } else { &f_b };
                let (ev, _) = det.update_with_health_slot(f, 0, 100, true, SurvivorHudStatus::Other, ts);
                assert_eq!(ev, ChaseEvent::None, "one-sided alternation must not start chase at step {step}");
            }
            let trigger_at = t0 + Duration::from_millis(5_000);
            let f_c = make_obs_lr(0, Some((20, 123)), 68);
            let (ev, _) = det.update_with_health_slot(&f_c, 0, 100, true, SurvivorHudStatus::Other, trigger_at);
            if ev == ChaseEvent::Started {
                let started = det.chase_started_at.expect("chase_started_at must be set");
                let backdate = trigger_at.saturating_duration_since(started);
                assert!(
                    backdate <= Duration::from_millis(850),
                    "Bug 10: Obsession chase onset backdated by {backdate:?} (> 850ms window!)"
                );
            }
        }

        // Bug 11: Two missed bracket samples right after 2 wide onset samples (as at 90% HUD scale
        // around 67.600s-68.000s) must NOT erase onset history before the 3rd valid sample lands!
        {
            let mut det = ChaseDetector::load(root);
            let t0 = Instant::now();
            let f_miss = make_obs_lr(0, None, 190);
            let seq: [(u64, Option<(i32, i32)>); 6] = [
                (0, Some((24, 117))),   // span 93
                (100, Some((21, 120))), // span 99 (wide moving #1)
                (200, None),            // miss #1
                (300, None),            // miss #2
                (400, Some((26, 118))), // span 92 (oscillates back -> wide moving #2!)
                (500, Some((20, 122))), // span 102
            ];
            let mut started = false;
            for (ms, lr) in seq {
                let f = match lr {
                    Some(pair) => make_obs_lr(0, Some(pair), 68),
                    None => f_miss.clone(),
                };
                let (ev, _) = det.update_with_health_slot(
                    &f,
                    0,
                    100,
                    true,
                    SurvivorHudStatus::Other,
                    t0 + Duration::from_millis(ms),
                );
                if ev == ChaseEvent::Started {
                    started = true;
                }
            }
            assert!(
                started && det.in_chase,
                "Bug 11: 2 consecutive missed bracket samples within 850ms must NOT erase valid Obsession chase onset"
            );
        }
    }

    #[test]
    fn match_chases_keeps_all_accepted_chases_beyond_three_and_filters_false_chases() {
        let mut timer = ChaseTimerState::new();
        let accepted = [
            ChaseResult {
                total_sec: 28.4,
                breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 16.2, after_sec: 12.2 }),
            },
            ChaseResult { total_sec: 14.0, breakdown: Some(ChaseBreakdown::Down) },
            ChaseResult { total_sec: 52.7, breakdown: None },
            ChaseResult {
                total_sec: 3.1,
                breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 1.9, after_sec: 1.2 }),
            },
            ChaseResult { total_sec: 19.5, breakdown: None },
        ];

        for (idx, &res) in accepted.iter().enumerate() {
            // Interleave false short automatic chases (<5.0s, no hit/down) that MUST be filtered.
            assert!(timer.on_chase_started());
            assert!(timer.on_chase_ended_after(ChaseResult::elapsed(2.1 + idx as f64 * 0.5)));

            assert!(timer.on_chase_started());
            assert!(timer.on_chase_ended_after(res));
        }
        // Manual double-click (<1.5s) MUST also be filtered.
        timer.toggle_manual();
        timer.started_at = Some(Instant::now() - Duration::from_millis(400));
        timer.toggle_manual();

        // Live overlay history remains capped at 3 newest-first, while match_chases keeps all 5 chronologically.
        assert_eq!(timer.history.len(), 3);
        assert_eq!(timer.history[0].total_sec, 19.5);
        assert_eq!(timer.match_chases().len(), 5);
        assert_eq!(timer.match_chases(), &accepted);
        assert!(timer.has_unfinalized_match_chases());

        let taken = timer.take_match_chases();
        assert_eq!(taken, accepted);
        assert!(!timer.has_unfinalized_match_chases());
        // Taking match_chases leaves the live overlay history intact for the post-match readout window.
        assert_eq!(timer.history.len(), 3);
    }
