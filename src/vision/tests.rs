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
