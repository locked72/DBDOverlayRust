use super::*;


#[test]
fn ocr_scale_clamps_4k_and_32_9_within_max_dimension_and_preserves_compact_upscale() {
    // 4K full-width frame must downscale cleanly within 2400px
    let s4k = WinOcr::clamp_ocr_scale(3840, 2160, 1.0, 2400);
    assert!((3840.0 * s4k).round() as u32 <= 2400);
    assert!((2160.0 * s4k).round() as u32 <= 2400);
    assert!((s4k - 0.625).abs() < 1e-4);

    // 32:9 ultrawide intro banner (2867x345) wanting 1.5x upscale must clamp to 2400px wide
    let suw = WinOcr::clamp_ocr_scale(2867, 345, 1.5, 2400);
    assert!((2867.0 * suw).round() as u32 <= 2400);

    // Compact 720p strip (600x80) keeps full 1.5x upscale
    let s720 = WinOcr::clamp_ocr_scale(600, 80, 1.5, 2400);
    assert!((s720 - 1.5).abs() < 1e-4);
}

#[test]
fn sequential_cross_thread_winocr_init_drop_never_invalidates_factory_cache() {
    // Regression test for P0 0xc0000005 UAF: initializing & dropping WinOcr on separate
    // OS threads used to drop the process MTA refcount to 0 and dangle `IOcrEngineStatics`!
    for _ in 0..3 {
        std::thread::spawn(|| {
            let ocr = WinOcr::new();
            let _ = ocr.installed_languages();
        })
        .join()
        .expect("WinOcr thread must not crash or panic");
    }
}

#[test]
fn merge_horizontal_lines_joins_same_row_words_and_keeps_stacked_lines_separate() {
    let lines = vec![
        OcrLine { text: "today".into(), bounds: (928.0, 52.0, 973.0, 65.0) },
        OcrLine { text: "HEX: PENTIMENTO".into(), bounds: (291.0, 77.0, 441.0, 98.0) },
        OcrLine { text: "no comp".into(), bounds: (850.0, 50.0, 925.0, 66.0) },
        OcrLine { text: "CURSED".into(), bounds: (400.0, 49.0, 476.0, 71.0) },
    ];
    let merged = builtin_ocr::merge_horizontal_lines(lines);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0].text, "CURSED");
    assert_eq!(merged[1].text, "no comp today");
    assert_eq!(merged[2].text, "HEX: PENTIMENTO");
}

#[test]
fn merge_horizontal_lines_never_panics_on_staircase_y_and_merges_unclip_overlap() {
    // 12-box diagonal staircase where adjacent pairs share vertical overlap (`|ay - by| <= 0.55*h`)
    // but distant boxes do not — previously violated strict weak ordering and panicked in driftsort!
    let mut staircase = Vec::new();
    for i in 0..12 {
        let y = 10.0 + i as f32 * 8.0;
        let x = 500.0 - i as f32 * 35.0;
        staircase.push(OcrLine {
            text: format!("W{i}"),
            bounds: (x, y, x + 30.0, y + 20.0),
        });
    }
    let out = builtin_ocr::merge_horizontal_lines(staircase);
    assert!(!out.is_empty());

    // Same-line DBNet unclip overlap (`gap = -8px` on a `20px` tall line) must merge cleanly.
    let overlapping = vec![
        OcrLine { text: "MIDWICH".into(), bounds: (100.0, 40.0, 210.0, 60.0) },
        OcrLine { text: "ELEMENTARY".into(), bounds: (202.0, 41.0, 350.0, 61.0) },
    ];
    let merged = builtin_ocr::merge_horizontal_lines(overlapping);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].text, "MIDWICH ELEMENTARY");
}

#[test]
fn builtin_ocr_reads_real_dbd_pentimento_and_midwich_when_models_cached() {
    let Some(engine) = builtin_ocr::get_or_load_cached() else {
        return;
    };
    let to_frame = |bytes: &[u8]| -> crate::capture::Frame {
        let img = image::load_from_memory(bytes).unwrap().into_rgba8();
        let (w, h) = img.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for p in img.pixels() {
            bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        crate::capture::Frame::from_bgra(w, h, bgra)
    };

    // 1. Real 2026 Patch 10.3 Pentimento toast over bright red map -> resolves HexTracker "Pentimento"!
    let pent_strip = to_frame(include_bytes!(
        "../../tests/fixtures/pablo/patch2026-pentimento-redmap.jpg"
    ));
    let notice = crate::hex_tracker::hex_notice_region(&pent_strip);
    let page = engine.recognize_positioned(&notice);
    let mut tracker = crate::hex_tracker::HexTracker::default();
    assert!(
        crate::hex_tracker::HexTracker::page_resolves_hex_name(
            crate::hex_tracker::HexSignal::Present,
            &page,
        ),
        "Built-in offline OCR must resolve CURSED + HEX: PENTIMENTO from real 2026 screenshot: {page:?}"
    );
    assert!(
        tracker.observe_positioned(
            std::time::Instant::now(),
            crate::hex_tracker::HexSignal::Present,
            Some(&[page]),
        ) && tracker.is_active()
            && !tracker.needs_name(),
        "HexTracker must record resolved Pentimento name from built-in OCR"
    );

    // 2. Real Midwich intro & Tab footer -> exact map name!
    let mid_title = to_frame(include_bytes!(
        "../../tests/fixtures/map-ocr/midwich-reported-title.png"
    ));
    let intro_lines = engine.recognize_frame(&mid_title);
    assert!(
        intro_lines
            .iter()
            .any(|l| l.to_ascii_uppercase().contains("MIDWICH")),
        "Built-in OCR failed to read Midwich intro: {intro_lines:?}"
    );

    let mid_tab = to_frame(include_bytes!(
        "../../tests/fixtures/map-ocr/midwich-tab.png"
    ));
    let tab_lines = engine.recognize_frame(&mid_tab);
    assert!(
        tab_lines
            .iter()
            .any(|l| l.to_ascii_uppercase().contains("MIDWICH")),
        "Built-in OCR failed to read Midwich Tab footer: {tab_lines:?}"
    );
}

#[test]
fn build_text_mask_preserves_real_2026_muted_silver_hex_subtitle_without_flooding_grey_walls() {
    let img = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch2026-pentimento-redmap.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let (w, h) = img.dimensions();
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let roi = crate::hex_tracker::hex_notice_region(&crate::capture::Frame::from_bgra(w, h, bgra));
    let (mask, scale) = WinOcr::build_text_mask_with_scale(&roi, true, 2400)
        .expect("Hex notice mask must not be empty");

    // Pure text band of `HEX: PENTIMENTO` (excluding perk icon at x >= 440):
    // ROI y = 81..91 (screen y = 113..123), x = 290..438.
    let x0 = (290.0 * scale).floor() as u32;
    let x1 = ((438.0 * scale).ceil() as u32).min(mask.width);
    let y0 = (81.0 * scale).floor() as u32;
    let y1 = ((91.0 * scale).ceil() as u32).min(mask.height);
    let mut ink = 0u32;
    for y in y0..y1 {
        let row = mask.row_bytes(y);
        for x in x0..x1 {
            if row[x as usize * 4] == 0 {
                ink += 1;
            }
        }
    }
    let eq_1x_ink = (ink as f32 / (scale * scale)).round() as u32;
    assert!(
        eq_1x_ink >= 400,
        "Pass 1 text mask shredded real 2026 muted silver-grey `HEX: PENTIMENTO` subtitle (1x-equiv ink={eq_1x_ink}, expected >= 400)"
    );

    // Flat medium-grey wall (RGB 125,125,125) must NOT flood the mask with black pixels!
    let grey_wall = crate::capture::Frame::from_bgra(
        580,
        496,
        [125u8, 125, 125, 255].repeat(580 * 496),
    );
    assert!(
        WinOcr::build_text_mask_with_scale(&grey_wall, true, 2400).is_none(),
        "flat medium-grey wall must produce None (0% false black ink)"
    );
}

#[test]
fn winocr_wants_builtin_supplement_when_missing_en_or_ru() {
    // Russian-only Windows (no en-US pack, no cached builtin) -> must request RU+EN supplement.
    assert!(WinOcr::wants_builtin_supplement_for(true, false, false));
    // English-only Windows -> must request RU+EN supplement.
    assert!(WinOcr::wants_builtin_supplement_for(false, true, false));
    // Zero native packs -> must request RU+EN supplement.
    assert!(WinOcr::wants_builtin_supplement_for(false, false, false));
    // Both RU and EN native packs present -> no download needed.
    assert!(!WinOcr::wants_builtin_supplement_for(true, true, false));
    // Already cached builtin -> no download needed regardless of native packs.
    assert!(!WinOcr::wants_builtin_supplement_for(true, false, true));
    assert!(!WinOcr::wants_builtin_supplement_for(false, false, true));
}

#[test]
fn builtin_ocr_end_to_end_english_noed_dark_red_and_mixed_dark_snow_when_models_cached() {
    let Some(engine) = builtin_ocr::get_or_load_cached() else {
        return;
    };
    let fb = crate::overlay::fonts();

    // Render a pixel-accurate 1080p DBD notice_roi (583x496) with `EXPOSED` + muted silver-grey
    // `HEX: NO ONE ESCAPES DEATH` + right-side crimson ring over:
    //   (a) dark red map background (like Borgo / Toba), and
    //   (b) split dark-barn-left + bright-Ormond-snow-right background!
    let make_noed_roi = |mixed_dark_snow: bool| -> crate::capture::Frame {
        let (w, h) = (583u32, 496u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let px = if mixed_dark_snow {
                    if x < 160 {
                        [34, 34, 36, 255]
                    } else {
                        [194, 198, 204, 255]
                    }
                } else {
                    [44, 24, 24, 255]
                };
                pm.data_mut()[off..off + 4].copy_from_slice(&px);
            }
        }
        let header_col = if mixed_dark_snow {
            [248, 248, 250, 255]
        } else {
            [236, 236, 240, 255]
        };
        let sub_col = if mixed_dark_snow {
            [244, 244, 246, 255]
        } else {
            [156, 154, 158, 255] // muted silver-grey like real 2026 DBD
        };
        crate::overlay::draw_text(
            &mut pm,
            &fb.ui_bold,
            "EXPOSED",
            200.0,
            52.0,
            271.0,
            15.0,
            header_col,
            crate::overlay::TextAlign::Right,
            false,
        );
        crate::overlay::draw_text(
            &mut pm,
            &fb.ui_regular,
            "HEX: NO ONE ESCAPES DEATH",
            80.0,
            78.0,
            354.0,
            13.0,
            sub_col,
            crate::overlay::TextAlign::Right,
            false,
        );
        // Right-column crimson status ring (x=488..524, y=54..90)
        for y in 54..90u32 {
            for x in 488..524u32 {
                let dx = x as i32 - 506;
                let dy = y as i32 - 72;
                let d2 = dx * dx + dy * dy;
                if (12 * 12..=17 * 17).contains(&d2) {
                    let off = ((y * w + x) * 4) as usize;
                    pm.data_mut()[off..off + 4].copy_from_slice(&[205, 32, 34, 255]);
                }
            }
        }
        let mut bgra = pm.data().to_vec();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        let mut f = crate::capture::Frame::from_bgra(w, h, bgra);
        f.viewport_size = Some((1920, 1080));
        f
    };

    for (label, mixed) in [("dark_red_map", false), ("mixed_dark_barn_bright_snow", true)] {
        let roi = make_noed_roi(mixed);
        assert_eq!(
            crate::hex_tracker::hex_notice_toast_profile(&roi),
            (true, true),
            "{label}: hex_notice_toast_profile must flag (true, true) on 1080p English NOED toast"
        );
        let mut pages = vec![engine.recognize_positioned(&roi)];
        if !pages.iter().any(|p| {
            crate::hex_tracker::HexTracker::page_resolves_hex_name(
                crate::hex_tracker::HexSignal::AbsentWithHud,
                p,
            )
        }) {
            if let Some((mask, scale)) = WinOcr::build_text_mask_with_scale(&roi, true, 2400) {
                let inv = 1.0 / scale.max(0.01);
                let mp: Vec<OcrLine> = engine
                    .recognize_positioned(&mask)
                    .into_iter()
                    .map(|mut l| {
                        l.bounds = (l.bounds.0 * inv, l.bounds.1 * inv, l.bounds.2 * inv, l.bounds.3 * inv);
                        l
                    })
                    .collect();
                pages.push(mp);
            }
        }
        let mut tr = crate::hex_tracker::HexTracker::default();
        tr.observe_positioned(
            std::time::Instant::now(),
            crate::hex_tracker::HexSignal::AbsentWithHud,
            Some(&pages),
        );
        if tr.names_snapshot().is_empty() {
            let crops = crate::hex_tracker::hex_toast_fallback_crops_for_engine(&roi, &pages, true, true);
            for crop in crops {
                let cp = engine.recognize_positioned(&crop);
                tr.merge_fallback_ocr_lines(crate::hex_tracker::HexSignal::AbsentWithHud, &[cp]);
            }
        }
        assert_eq!(
            tr.names_snapshot(),
            vec!["No One Escapes Death".to_string()],
            "{label}: full Stage 1 + Stage 2 Built-in OCR pipeline must resolve English NOED (stage1 pages={pages:?})"
        );
    }
}

#[test]
fn winocr_mask_only_builtin_supplement_resolves_white_gold_noed_and_skips_bloodpoints() {
    let mk = |text: &str, y: f32| OcrLine {
        text: text.to_string(),
        bounds: (260.0, y, 440.0, y + 14.0),
    };

    // 1. Decision matrix for `should_run_builtin_supplement_on_mask_only`:
    //    - Pure Bloodpoint popup (`CLOSE ONE` + `+10`, or 2 stacked BP popups) -> false!
    assert!(!WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![mk("CLOSE ONE", 50.0), mk("+10", 70.0)]],
    ));
    assert!(!WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![
            mk("CLOSE ONE", 50.0),
            mk("+10", 70.0),
            mk("DISTRACTION", 110.0),
            mk("+250", 130.0),
        ]],
    ));
    //    - Empty Pass 1 or mangled Cyrillic reading of English EXPOSED -> true!
    assert!(WinOcr::should_run_builtin_supplement_on_mask_only(true, true, &[]));
    assert!(WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![mk("ЕХРОЗЕD", 50.0)]],
    ));
    //    - Stacked BP popup + EXPOSED/NOED -> true (non-score lines outnumber score lines)!
    assert!(WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![
            mk("CLOSE ONE", 50.0),
            mk("+10", 70.0),
            mk("ЕХРОЗЕD", 110.0),
            mk("НЕХ: NO ONE", 132.0),
        ]],
    ));
    //    - Inline `DISTRACTION +250` BP popup -> false!
    assert!(!WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![mk("DISTRACTION +250", 50.0)]],
    ));
    //    - Unpaired `+10` (y=70) + mangled `ЕХРОЗЕD` (y=198) or explicit `EXPOSED` -> MUST return true!
    assert!(WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![mk("+10", 70.0), mk("ЕХРОЗЕD", 198.0)]],
    ));
    assert!(WinOcr::should_run_builtin_supplement_on_mask_only(
        true,
        true,
        &[vec![mk("EXPOSED", 50.0), mk("+10", 70.0)]],
    ));
    //    - Both native RU & EN present, or Built-in absent -> false!
    assert!(!WinOcr::should_run_builtin_supplement_on_mask_only(false, true, &[]));
    assert!(!WinOcr::should_run_builtin_supplement_on_mask_only(true, false, &[]));

    // 2. Real end-to-end check when Built-in PaddleOCR models are cached:
    //    White/gold `EXPOSED` + muted silver `HEX: NO ONE ESCAPES DEATH` (ZERO crimson pixels!)
    //    must set `has_status_toast_geometry=true` AND resolve NOED even under `mask_only=true`
    //    on a Russian-only WinRT + Built-in supplement `WinOcr`!
    let Some(_builtin) = builtin_ocr::get_or_load_cached() else {
        return;
    };
    let fb = crate::overlay::fonts();
    let (w, h) = (583u32, 496u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    for px in pm.data_mut().chunks_exact_mut(4) {
        px.copy_from_slice(&[28, 30, 34, 255]);
    }
    crate::overlay::draw_text(
        &mut pm,
        &fb.ui_bold,
        "EXPOSED",
        200.0,
        52.0,
        271.0,
        15.0,
        [238, 238, 242, 255],
        crate::overlay::TextAlign::Right,
        false,
    );
    crate::overlay::draw_text(
        &mut pm,
        &fb.ui_regular,
        "HEX: NO ONE ESCAPES DEATH",
        80.0,
        78.0,
        354.0,
        13.0,
        [146, 146, 148, 255],
        crate::overlay::TextAlign::Right,
        false,
    );
    // Gold/amber status ring (ZERO crimson pixels!)
    for y in 54..90u32 {
        for x in 488..524u32 {
            let dx = x as i32 - 506;
            let dy = y as i32 - 72;
            let d2 = dx * dx + dy * dy;
            if (12 * 12..=17 * 17).contains(&d2) {
                let off = ((y * w + x) * 4) as usize;
                pm.data_mut()[off..off + 4].copy_from_slice(&[228, 178, 36, 255]);
            }
        }
    }
    let mut bgra = pm.data().to_vec();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    let mut roi = crate::capture::Frame::from_bgra(w, h, bgra);
    roi.viewport_size = Some((1920, 1080));

    let profile = crate::hex_tracker::hex_notice_toast_profile_ex(&roi);
    assert!(profile.has_toast_text);
    assert!(!profile.has_crimson_accent, "gold ring must have zero crimson accent");
    assert!(
        profile.has_status_toast_geometry,
        "white/gold EXPOSED + silver NOED must set has_status_toast_geometry=true"
    );

    let mut ocr = WinOcr::new();
    ocr.retain_native_prefix("ru");
    // Whether this host has native `ru-RU` WinRT (hybrid mode) or zero `ru` packs (pure built-in),
    // `mask_only = true` MUST resolve English NOED via the Built-in RU+EN engine!
    let pages = ocr.recognize_positioned_until_opt(&roi, false, false, true, |page| {
        crate::hex_tracker::HexTracker::page_resolves_new_hex_name(
            crate::hex_tracker::HexSignal::AbsentWithHud,
            page,
            &["Погибель (Ruin)"],
        )
    });
    let mut tr = crate::hex_tracker::HexTracker::default();
    let t0 = std::time::Instant::now();
    tr.observe_positioned(
        t0,
        crate::hex_tracker::HexSignal::Present,
        Some(&[vec![
            OcrLine { text: "CURSED".into(), bounds: (405.0, 86.0, 471.0, 97.0) },
            OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 114.0, 433.0, 123.0) },
        ]]),
    );
    tr.apply_ocr_lines(crate::hex_tracker::HexSignal::Present, &pages);
    assert_eq!(
        tr.names_snapshot(),
        vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()],
        "Russian-only WinRT + Built-in supplement must resolve white/gold NOED even under mask_only=true (pages={pages:?})"
    );
}
