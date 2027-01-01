use super::*;

use std::hint::black_box;
use std::time::Duration;

fn reference_match(detector: &HudGlyphDetector, patch: &Frame) -> (SurvivorHudStatus, f32) {
    let mut best = (SurvivorHudStatus::Other, 0.0);
    for level in GLYPH_WHITE_LEVELS {
        let mut gray = GrayImage::new(PATCH_SIZE, PATCH_SIZE);
        for (i, pixel) in gray.data.iter_mut().enumerate() {
            let (b, g, r) = patch.pixel_bgr((i % PATCH_SIDE) as u32, (i / PATCH_SIDE) as u32);
            *pixel = if detector.inside_circle[i] && b.min(g).min(r) > level { 255 } else { 0 };
        }
        if gray.data.iter().all(|&v| v == 0) {
            continue;
        }
        for (status, template) in &detector.templates {
            let Some(template) = template else { continue };
            let score = match_template_ncc(&gray, &template.ncc, 1).0;
            if score > best.1 {
                best.1 = score;
                if score >= glyph_threshold_for(*status) {
                    best.0 = *status;
                }
            }
        }
    }
    best
}

#[test]
fn binary_hud_glyphs_match_the_reference_on_real_portraits_and_each_status() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let assets = root.join("assets");
    let detector = HudGlyphDetector::load(&assets);
    assert!(detector.templates.iter().all(|(_, t)| t.as_ref().is_some_and(|t| t.binary.is_some())));

    let mut patches = Vec::new();
    for name in ["10_3_duplicate_portraits_hud.png", "live-hudslice-injured.png"] {
        let image = image::open(root.join("tests/fixtures/teammate-perks").join(name)).unwrap().to_rgba8();
        let (width, height) = image.dimensions();
        let mut bgra = image.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let frame = Frame::from_bgra(width, height, bgra);
        for y in REF_PORTRAIT_Y {
            patches.push((frame.crop(REF_PORTRAIT_X as i32 - PATCH_HALF, y as i32 - PATCH_HALF,
                PATCH_SIZE as i32, PATCH_SIZE as i32), None));
        }
    }
    for ((status, _), name) in detector.templates.iter().zip(["hooked", "dead", "dying", "carried"]) {
        let glyph = image::open(assets.join(format!("ui/killer_hud/{name}.png"))).unwrap().to_luma8();
        let mut patch = Frame::from_bgra(PATCH_SIZE, PATCH_SIZE, vec![95; PATCH_SIDE * PATCH_SIDE * 4]);
        let left = (PATCH_SIZE - glyph.width()) / 2 + 4;
        let top = (PATCH_SIZE - glyph.height()) / 2 - 5;
        for (x, y, pixel) in glyph.enumerate_pixels() {
            if pixel[0] != 0 {
                let offset = ((top + y) * PATCH_SIZE + left + x) as usize * 4;
                patch.bgra_mut()[offset..offset + 4].fill(255);
            }
        }
        patches.push((patch, Some(*status)));
    }

    let mut reference_time = Duration::ZERO;
    let mut binary_time = Duration::ZERO;
    for (patch, expected) in &patches {
        assert_eq!((patch.width, patch.height), (PATCH_SIZE, PATCH_SIZE));
        let start = Instant::now();
        let reference = black_box(reference_match(&detector, black_box(patch)));
        reference_time += start.elapsed();
        let start = Instant::now();
        let fast = black_box(detector.classify_patch(black_box(patch)));
        binary_time += start.elapsed();
        assert_eq!(fast.0, reference.0);
        assert!((fast.1 - reference.1).abs() < 0.001, "{fast:?} vs {reference:?}");
        if let Some(status) = expected {
            assert_eq!(fast.0, *status);
        }
    }
    println!("{} HUD patches: reference {reference_time:?}, packed masks {binary_time:?}", patches.len());
}

#[test]
fn grayscale_custom_glyphs_use_the_reference_matcher() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut detector = HudGlyphDetector::load(&root.join("assets"));
    let template = GlyphTemplate::from_gray(&GrayImage {
        width: 3,
        height: 3,
        data: vec![0, 102, 230, 15, 210, 235, 30, 80, 215],
    }).unwrap();
    assert!(template.binary.is_none());
    detector.templates = [
        (SurvivorHudStatus::Dying, Some(template)),
        (SurvivorHudStatus::Other, None),
        (SurvivorHudStatus::Other, None),
        (SurvivorHudStatus::Other, None),
    ];
    let mut patch = Frame::from_bgra(PATCH_SIZE, PATCH_SIZE, vec![0; PATCH_SIDE * PATCH_SIDE * 4]);
    for (i, value) in [0, 100, 180, 0, 180, 180, 0, 0, 180].into_iter().enumerate() {
        let offset = ((43 + i / 3) * PATCH_SIDE + 43 + i % 3) * 4;
        patch.bgra_mut()[offset..offset + 4].fill(value);
    }
    let matched = detector.classify_patch(&patch);
    assert_eq!(matched.0, SurvivorHudStatus::Dying);
    assert_eq!(matched, reference_match(&detector, &patch));
}

#[test]
fn bright_dead_sands_never_falsely_latches_alternate_hud_scale() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = HudGlyphDetector::load(&root.join("assets"));

    // 1. Flat sunlit Dead Sands backdrop (BGR = 175, 210, 232) must NOT report strong HUD or latch 75%!
    let mut sand = vec![0u8; 460 * 1080 * 4];
    for px in sand.chunks_exact_mut(4) {
        px[0] = 175;
        px[1] = 210;
        px[2] = 232;
        px[3] = 255;
    }
    let flat_sand = Frame::from_bgra(460, 1080, sand.clone());
    let (_, _, flat_vis, flat_strong) = detector.scan_frame_with_strength(&flat_sand, 75);
    assert!(!flat_vis && !flat_strong, "flat sunlit sand must not trigger HUD visibility or strong HUD");
    assert!(
        detector.probe_alternate_hud_scale(&flat_sand, 100).is_none(),
        "flat sunlit sand must never latch an alternate HUD scale"
    );

    // 2. Real 100% HUD nicknames (white text with dark drop shadow) + portrait contrast on bright sand:
    //    100% MUST be detected AND `probe_alternate_hud_scale(&frame, 100)` MUST return `None`!
    let mut hud_sand = Frame::from_bgra(460, 1080, sand);
    let raw = hud_sand.bgra_mut();
    for &py in &REF_PORTRAIT_Y {
        let py = py as i32;
        // Survivor portrait circle contrast
        for dy in -28..=28 {
            for dx in -28..=28 {
                let r2 = dx * dx + dy * dy;
                if r2 <= 28 * 28 {
                    let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                    let y = (py + dy) as usize;
                    let off = (y * 460 + x) * 4;
                    let v = if r2 >= 24 * 24 { 38 } else if dx > 0 { 165 } else { 78 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        // Crisp white nickname with 1px dark drop shadow at 100% scale
        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                let v = if dy == 0 { 248 } else { 65 };
                raw[off..off + 3].fill(v);
            }
        }
    }
    let (_, _, vis_100, strong_100) = detector.scan_frame_with_strength(&hud_sand, 100);
    assert!(vis_100 && strong_100, "100% HUD over sunlit Dead Sands must stay detected");
    assert!(
        detector.probe_alternate_hud_scale(&hud_sand, 100).is_none(),
        "working 100% HUD over bright sand must NEVER switch to 75%!"
    );
    // If user mistakenly configured 75% while game is at 100%, auto-calibration recovers 100%!
    let recovered = detector.probe_alternate_hud_scale(&hud_sand, 75);
    assert_eq!(recovered.map(|r| r.0), Some(100), "must recover true 100% scale when configured at 75%");

    // 2b. Real DBD lobby & Bloodweb screenshots must NEVER trigger hud_visible or strong_in_match_hud!
    for lobby_name in ["native_ready.png", "10_3_0_level14.png", "10_3_0_level45.png"] {
        let p = root.join("tests/fixtures/bloodweb").join(lobby_name);
        if p.exists() {
            let mut rgba = image::open(&p).unwrap().into_rgba8();
            let (rw, rh) = rgba.dimensions();
            for px in rgba.pixels_mut() { px.0.swap(0, 2); }
            let lf = Frame::from_bgra(rw, rh, rgba.into_raw());
            let (_, _, lvis, lstrong) = detector.scan_frame_with_strength(&lf, 100);
            assert!(
                !lvis && !lstrong,
                "Lobby/Bloodweb screen '{lobby_name}' must NOT spoof match HUD (vis={lvis}, strong={lstrong})"
            );
        }
    }

    // 3. Self-occlusion regression ("Справа от аватара" with OBS capture enabled):
    //    Our own purple/white Teammate Perks overlay drawn in lobby over x=240..320 must NOT
    //    trick `scan_frame_with_strength_masked` into reporting a live match HUD!
    let mut lobby_with_own_perks = Frame::from_bgra(460, 1080, vec![22u8; 460 * 1080 * 4]);
    let lraw = lobby_with_own_perks.bgra_mut();
    for y in 510..760usize {
        for x in 240..315usize {
            let off = (y * 460 + x) * 4;
            let bright = (x + y) % 5 == 0;
            if bright {
                lraw[off..off + 3].fill(245);
            } else {
                lraw[off] = 175;
                lraw[off + 1] = 68;
                lraw[off + 2] = 135;
            }
            lraw[off + 3] = 255;
        }
    }
    let own_rect = [(236, 506, 83, 258)];
    let (_, _, masked_vis, masked_strong) =
        detector.scan_frame_with_strength_masked(&lobby_with_own_perks, 100, &own_rect);
    assert!(
        !masked_vis && !masked_strong,
        "own right-of-avatar teammate perks overlay must never spoof live HUD in lobby"
    );

    // 4. 1v1 Custom Match Survivor HUD: lone survivor portrait sits at the BOTTOM slot (`REF_PORTRAIT_Y[3]`)
    //    right above the bottom-left generator counter (`y = 828`), with slots 0..2 empty!
    let mut solo_1v1 = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let sraw = solo_1v1.bgra_mut();
        let py = REF_PORTRAIT_Y[3] as i32;
        for dy in -28..=28 {
            for dx in -28..=28 {
                let r2 = dx * dx + dy * dy;
                if r2 <= 28 * 28 {
                    let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                    let y = (py + dy) as usize;
                    let off = (y * 460 + x) * 4;
                    let v = if r2 >= 24 * 24 { 28 } else if dx > 0 { 170 } else { 76 };
                    sraw[off..off + 3].fill(v);
                }
            }
        }
        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                let v = if dy == 0 { 238 } else { 30 };
                sraw[off..off + 3].fill(v);
            }
        }
        // Bottom-left generator objective counter strokes around y = 828, x = 80..175
        for y in (812..844usize).step_by(6) {
            for x in (80..170usize).step_by(3) {
                let off = (y * 460 + x) * 4;
                sraw[off..off + 3].fill(215);
            }
        }
    }
    assert!(
        detector.has_single_survivor_hud(&solo_1v1, 100, &[]),
        "1v1 single survivor anchored at bottom slot REF_PORTRAIT_Y[3] must be detected"
    );
}

#[test]
fn carried_threshold_guards_pale_portraits_while_preserving_other_statuses() {
    assert!(glyph_threshold_for(SurvivorHudStatus::Carried) >= 0.65);
    assert_eq!(glyph_threshold_for(SurvivorHudStatus::Hooked), GLYPH_THRESHOLD);
    assert_eq!(glyph_threshold_for(SurvivorHudStatus::Dying), GLYPH_THRESHOLD);
    assert_eq!(glyph_threshold_for(SurvivorHudStatus::Dead), GLYPH_THRESHOLD);
}

#[test]
fn ds_detects_hooked_glyph_and_aligns_overlay_at_native_and_stretched_4x3() {
    use crate::capture::{GameViewport, WindowRect};
    use crate::vision::resize_bgra;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let det = HudGlyphDetector::load(&root.join("assets"));
    let hooked_png = image::open(root.join("assets/ui/killer_hud/hooked.png"))
        .unwrap()
        .to_luma8();
    let hooked_bgra: Vec<u8> = hooked_png
        .pixels()
        .flat_map(|p| [p[0], p[0], p[0], 255])
        .collect();
    let hooked_src = Frame::from_bgra(hooked_png.width(), hooked_png.height(), hooked_bgra);

    // Build a synthetic 1440x1080 (4:3) frame where UE5 scales HUD by ui_ref_scale = 0.75
    // and bottom-anchors portraits via hud_y_px_for_size!
    let (lw, lh) = (1440u32, 1080u32);
    let res_k = crate::cv_util::ui_ref_scale(lw as f32, lh as f32);
    assert!((res_k - 0.75).abs() < 1e-4);
    let mut f43 = Frame::from_bgra(lw, lh, vec![28u8; (lw * lh * 4) as usize]);
    let px = (REF_PORTRAIT_X * res_k).round() as i32;
    let py1 = crate::cv_util::hud_y_px_for_size(REF_PORTRAIT_Y[1], lw as f32, lh as f32, 100).round() as i32;
    let gw = ((hooked_src.width as f32 * res_k).round() as u32).max(8);
    let gh = ((hooked_src.height as f32 * res_k).round() as u32).max(8);
    let glyph = resize_bgra(&hooked_src, gw, gh);
    {
        let dst = f43.bgra_mut();
        let x0 = px - gw as i32 / 2;
        let y0 = py1 - gh as i32 / 2;
        for gy in 0..gh {
            for gx in 0..gw {
                let (b, g, r) = glyph.pixel_bgr(gx, gy);
                if r > 40 {
                    let tx = (x0 + gx as i32) as u32;
                    let ty = (y0 + gy as i32) as u32;
                    let off = ((ty * lw + tx) * 4) as usize;
                    dst[off] = b;
                    dst[off + 1] = g;
                    dst[off + 2] = r;
                    dst[off + 3] = 255;
                }
            }
        }
    }

    // 1. Native 1440x1080 left HUD strip with viewport_size stamped
    let vp_native = GameViewport::unstretched(WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1440, height: 1080 });
    let strip_native = vp_native.normalize_roi_frame(f43.crop(0, 0, 345, 1080), 0, 0, 345, 1080);
    let (st_n, _, _, _) = det.scan_frame_with_strength_masked(&strip_native, 100, &[]);
    assert_eq!(st_n[1], SurvivorHudStatus::Hooked, "native 4:3 (1440x1080) must detect Hooked on slot 1");

    // 2. Stretched 1440x1080 -> 1920x1080 normalized back to logical 4:3 via GameViewport!
    let stretched_full = resize_bgra(&f43, 1920, 1080);
    let vp_st = GameViewport::new(
        WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1920, height: 1080 },
        1440,
        1080,
    );
    let (prx, pry, prw, prh) = vp_st.logical_to_phys_rect(0, 0, 345, 1080);
    let norm_st = vp_st.normalize_roi_frame(stretched_full.crop(prx, pry, prw, prh), 0, 0, 345, 1080);
    let (st_s, _, _, _) = det.scan_frame_with_strength_masked(&norm_st, 100, &[]);
    assert_eq!(st_s[1], SurvivorHudStatus::Hooked, "stretched 4:3->16:9 normalized strip must detect Hooked");

    // 3. DS overlay rendered for stretched 4:3 viewport aligns vertically with slot 0 at py0 = 610.5!
    let mut cfg = Config::default();
    cfg.ds_style = 0;
    cfg.ds_position_mode = 0;
    let mut slots = [DsSlotDisplay::default(); 4];
    slots[0].active = true;
    slots[0].remaining_sec = 45.0;
    let (_pm_43, _ox_43, oy_43) = render_ds_overlay_vp(&cfg, &slots, Some(vp_st), 100, false, false).unwrap();
    let vp_169 = GameViewport::unstretched(WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1920, height: 1080 });
    let (_pm_169, _ox_169, oy_169) = render_ds_overlay_vp(&cfg, &slots, Some(vp_169), 100, false, false).unwrap();
    assert!(
        oy_43 > oy_169 + 120,
        "4:3 bottom-anchored DS overlay Y ({oy_43}) must sit ~156px lower than 16:9 ({oy_169})"
    );
}

#[test]
fn ds_manual_demo_survives_lobby_cleanup_and_clears_when_expired() {
    let mut tr = DsTracker::new();
    // Simulate a survivor reaching Hooked/Dead in a match BEFORE user toggles Demo on.
    let t0 = Instant::now();
    let hooked = [
        SurvivorHudStatus::Hooked,
        SurvivorHudStatus::Dead,
        SurvivorHudStatus::Other,
        SurvivorHudStatus::Other,
    ];
    for step in 0..4u64 {
        tr.update_at_ex(
            t0 + Duration::from_millis(step * 120),
            hooked,
            [0.85, 0.85, 0.0, 0.0],
            [false; 4],
            true,
            true,
            None,
        );
    }
    tr.toggle_demo(60);
    assert!(tr.is_manual_or_demo_active());
    assert!(tr.has_any_match_state(), "latched match statuses before cleanup still need 1 cleanup");
    tr.clear_if_match_ended();
    assert!(tr.is_manual_or_demo_active(), "Lobby cleanup must preserve active user Demo Mode");
    assert!(
        !tr.has_any_match_state(),
        "after Lobby cleanup, Demo Mode must NOT leave latched match statuses (prevents Endgame OCR loop)"
    );

    // Expiring all slots clears manual_or_demo cleanly with zero leaked stable statuses
    tr.clear_expired_slots(0b1111);
    assert!(!tr.is_manual_or_demo_active());
    assert!(!tr.any_active());
    assert!(!tr.has_any_match_state());

    // Manual preview ("Start 60s" button in Lobby) must also leave zero match state once expired or toggled off!
    tr.trigger_manual_preview(1);
    assert!(tr.is_manual_or_demo_active());
    assert!(!tr.has_any_match_state());
    tr.clear_expired_slots(1u8 << 1);
    assert!(!tr.is_manual_or_demo_active());
    assert!(
        !tr.has_any_match_state(),
        "expired manual preview must NOT leak stable[slot] and trigger spurious Lobby cleanup"
    );
}

#[test]
fn snowy_ormond_1v1_rejects_empty_snow_slots_and_detects_slot3() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = HudGlyphDetector::load(&root.join("assets"));

    // Simulate snowy Ormond foliage/grass across the full left strip (high balanced contrast
    // left & right, std >= 25, p_min <= 70, p_max >= 210, NO circular dark portrait vignette ring!)
    // with a genuine survivor portrait + nickname ONLY at bottom 1v1 slot 3 + generator counter.
    let (w, h) = (460usize, 1080usize);
    let mut bgra = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let pat = ((x * 5 + y * 3) / 11 + (x / 17)) % 3;
            let v = match pat {
                0 => 210u8,
                1 => 155u8,
                _ => 62u8,
            };
            let off = (y * w + x) * 4;
            bgra[off] = v;
            bgra[off + 1] = v;
            bgra[off + 2] = v;
            bgra[off + 3] = 255;
        }
    }
    let mut frame = Frame::from_bgra(w as u32, h as u32, bgra);
    {
        let raw = frame.bgra_mut();
        let py = REF_PORTRAIT_Y[3] as i32;
        for dy in -28..=28 {
            for dx in -28..=28 {
                let r2 = dx * dx + dy * dy;
                if r2 <= 28 * 28 {
                    let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                    let y = (py + dy) as usize;
                    let off = (y * w + x) * 4;
                    let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 168 } else { 78 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * w + x as usize) * 4;
                let v = if dy == 0 { 242 } else { 28 };
                raw[off..off + 3].fill(v);
            }
        }
        for y in (812..844usize).step_by(8) {
            for x in (80..170usize).step_by(3) {
                for dy in -3i32..=3 {
                    let off = ((y as i32 + dy) as usize * w + x) * 4;
                    let v = if dy == 0 { 242 } else { 32 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
    }

    let (_, _, _, _hud_vis, strong_hud, portrait_slots, _) =
        detector.scan_frame_with_occlusion_masked_ex(&frame, 100, &[], [false; 4]);
    assert!(
        !strong_hud && portrait_slots <= 1,
        "empty Ormond snowy slots 0..2 must NOT count as portraits or strong_hud (strong={strong_hud}, portraits={portrait_slots})"
    );
    assert_eq!(
        detector.single_survivor_hud_slot(&frame, 100, &[]),
        Some(3),
        "1v1 Ormond frame with empty snowy slot 0 and real portrait at slot 3 must resolve Some(3)"
    );

    // Real 4v1 HUD fixtures under lifted-gamma competitive ReShade (`black floor +42, gamma 0.65`)
    // MUST preserve `portrait_slots >= 3` and `hud_vis` (preventing absolute-luma ring regressions)!
    let tp_dir = root.join("tests/fixtures/teammate-perks");
    for (name, oy, expect_strong) in [
        ("live-hudslice.png", 0usize, true),
        ("live-hudslice-injured.png", 0, false),
        ("judgment-hud-exits.png", 395, true),
        ("judgment-hud-cheryl-frame.png", 395, true),
        ("judgment-hud-lara-frame.png", 395, true),
    ] {
        let img = image::open(tp_dir.join(name)).unwrap().to_rgba8();
        let (iw, ih) = img.dimensions();
        let mut bgra = vec![0u8; 460 * 1080 * 4];
        for y in 0..ih as usize {
            for x in 0..(iw as usize).min(460) {
                if oy + y < 1080 {
                    let px = img.get_pixel(x as u32, y as u32).0;
                    let off = ((oy + y) * 460 + x) * 4;
                    bgra[off] = px[2];
                    bgra[off + 1] = px[1];
                    bgra[off + 2] = px[0];
                    bgra[off + 3] = 255;
                }
            }
        }
        for px in bgra.chunks_exact_mut(4) {
            for c in 0..3 {
                let f = (px[c] as f32 / 255.0).powf(0.65);
                px[c] = (42.0 + f * 213.0).clamp(0.0, 255.0) as u8;
            }
        }
        let lifted = Frame::from_bgra(460, 1080, bgra);
        let (_, _, _, hv, st, ps, _) =
            detector.scan_frame_with_occlusion_masked_ex(&lifted, 100, &[], [false; 4]);
        assert!(
            hv && ps >= 3 && (!expect_strong || st),
            "lifted-gamma ReShade on 4v1 fixture {name} must preserve portraits>=3 (hv={hv}, strong={st}, portraits={ps})"
        );
    }
}

#[test]
fn astra_audit_masked_outer_edge_foliage_and_injured_single_dark_pixel() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = HudGlyphDetector::load(&root.join("assets"));

    // Bug 6: High-contrast snowy foliage across all 4 empty slots with a capture-included overlay
    // intersecting ONLY the outer edge of each portrait patch (e.g. x=164..200, outer right rim
    // of x=128±44 -> core occlusion < 25%) MUST still run bilateral + radial vignette checks and
    // reject all 4 empty foliage patches!
    let (w, h) = (460usize, 1080usize);
    let mut foliage_bgra = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let pat = ((x * 5 + y * 3) / 11 + (x / 17)) % 3;
            let v = match pat {
                0 => 210u8,
                1 => 155u8,
                _ => 62u8,
            };
            let off = (y * w + x) * 4;
            foliage_bgra[off] = v;
            foliage_bgra[off + 1] = v;
            foliage_bgra[off + 2] = v;
            foliage_bgra[off + 3] = 255;
        }
    }
    let foliage = Frame::from_bgra(w as u32, h as u32, foliage_bgra);
    // Overlay rect touching only the outer right edge (`x = 162..220`) of all 4 portrait patches (`x = 84..172`)
    let outer_edge_overlay = [(162, 410, 58, 360)];
    let (_, _, _, _, _, masked_portraits, _) =
        detector.scan_frame_with_occlusion_masked_ex(&foliage, 100, &outer_edge_overlay, [false; 4]);
    assert_eq!(
        masked_portraits, 0,
        "Bug 6: overlay touching only the outer edge of empty foliage patches must NOT disable radial vignette guard (got portrait_slots={masked_portraits})"
    );

    // Bug 7: Real injured survivor portrait (`ring_mean ~ 92, out_mean ~ 75, in_mean ~ 110`) with
    // a single dark compression/hair interior pixel (`luma = 14`) MUST still pass portrait check
    // (using low percentile instead of strict single-pixel `patch_min`)!
    let mut injured_frame = Frame::from_bgra(w as u32, h as u32, vec![75u8; w * h * 4]);
    {
        let raw = injured_frame.bgra_mut();
        let py = REF_PORTRAIT_Y[3] as i32;
        let cx = REF_PORTRAIT_X as i32;
        for dy in -38..=38 {
            for dx in -38..=38 {
                let r2 = dx * dx + dy * dy;
                let x = (cx + dx) as usize;
                let y = (py + dy) as usize;
                let off = (y * w + x) * 4;
                if r2 <= 22 * 22 {
                    // Bright injured interior with balanced left/right facial texture (`mean ~ 112`, `ls, rs >= 16`)
                    let hi = (dx + dy).rem_euclid(6) < 3;
                    let v = match (dx > 0, hi) {
                        (true, true) => 166,
                        (true, false) => 112,
                        (false, true) => 116,
                        (false, false) => 62,
                    };
                    raw[off..off + 3].fill(v);
                } else if r2 <= 28 * 28 {
                    // Translucent injured portrait rim over snow (`mean ~ 92`, ~80% pixels in 86..102)
                    let v = if (dx + dy).rem_euclid(5) == 0 { 72 } else { 95 };
                    raw[off..off + 3].fill(v);
                } else if r2 <= 37 * 37 {
                    // Dark shadow halo (`mean ~ 75`)
                    raw[off..off + 3].fill(75);
                }
            }
        }
        // Plant a single dark interior pixel (`luma = 14`, exactly like recorded 78.500s!)
        let off = ((py - 4) as usize * w + (cx - 4) as usize) * 4;
        raw[off..off + 3].fill(14);

        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * w + x as usize) * 4;
                let v = if dy == 0 { 240 } else { 28 };
                raw[off..off + 3].fill(v);
            }
        }
        for y in (812..844usize).step_by(8) {
            for x in (80..170usize).step_by(3) {
                for dy in -3i32..=3 {
                    let off = ((y as i32 + dy) as usize * w + x as usize) * 4;
                    let v = if dy == 0 { 240 } else { 28 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
    }
    assert_eq!(
        detector.single_survivor_hud_slot(&injured_frame, 100, &[]),
        Some(3),
        "Bug 7: injured portrait with a single dark interior pixel (luma=14) must still pass portrait check"
    );
}

#[test]
fn review_audit_quick_hud_visible_masks_excluded_portrait_overlays() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let detector = HudGlyphDetector::load(&root.join("assets"));

    // Empty dark lobby frame where our own capture-included overlay (inside `excluded_rects`)
    // covers the portrait column x=84..172 + two nickname strips with bright portrait-like circles.
    // `quick_hud_visible_on_strip` MUST respect `excluded_rects` on portrait patches too!
    let (w, h) = (316usize, 1080usize);
    let mut frame = Frame::from_bgra(w as u32, h as u32, vec![22u8; w * h * 4]);
    {
        let raw = frame.bgra_mut();
        for &py_f in &REF_PORTRAIT_Y {
            let py = py_f as i32;
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                        let y = (py + dy) as usize;
                        let off = (y * w + x) * 4;
                        let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 172 } else { 76 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
        }
    }
    let own_overlay = [(80, 405, 220, 365)];
    assert!(
        !detector.quick_hud_visible_on_strip(&frame, 100, &own_overlay),
        "quick_hud_visible_on_strip must mask excluded_rects on portrait patches just like scan_frame_detailed"
    );
}
