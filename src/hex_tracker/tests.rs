use std::time::{Duration, Instant};

use crate::capture::Frame;
use crate::config::{HexFontStyle, UiLang, UiTheme};
use crate::vision::resize_bgra;
use super::aliases::{canonical_stored, parse_reveal, HEX_PERKS_MULTI};
use super::*;


#[test]
fn hex_panel_stays_near_the_right_side_at_each_hud_scale() {
    let size = (304, 88);
    let fhd = (0, 0, 1920, 1080);
    assert_eq!(hex_overlay_position(fhd, size, 100), (1500, 604));
    assert!(hex_overlay_position(fhd, size, 115).0 < 1500);
    assert_eq!(hex_overlay_position((-1920, 60, 1920, 1080), size, 100), (-420, 664));
    let (x, y) = hex_overlay_position((30, 80, 640, 360), (304, 232), 100);
    assert_eq!((x, y), (322, 208));
}

use HexSignal::{AbsentWithHud, Present, Unavailable};

#[test]
fn hex_names_survive_ocr_loss_and_confirmation_requires_a_fresh_hud_sequence() {
    let start = Instant::now();
    let mut tracker = HexTracker::default();
    assert!(tracker.observe(start, Present, Some(&["HEX: RUIN".into(), "ПОРЧА: Погибель".into()])));
    assert!(tracker.observe(
        start + Duration::from_millis(250),
        Present,
        Some(&["ПОРЧА:".into(), "Игрушка".into(), "CURSED".into()])
    ));
    assert!(!tracker.observe(start + Duration::from_millis(500), AbsentWithHud, None));
    assert!(!tracker.observe(start + Duration::from_secs(12), AbsentWithHud, None));
    assert!(!tracker.observe(start + Duration::from_secs(13), Unavailable, None));
    assert!(!tracker.observe(start + Duration::from_secs(14), Present, Some(&[])));
    assert_eq!(tracker.names, ["Погибель (Ruin)", "Plaything"]);
    assert!(tracker.render(UiTheme::Graphite).is_some());
    // Twelve fresh negatives stay below the confirmation interval.
    for n in 0..12 {
        assert!(!tracker.observe(
            start + Duration::from_secs(20) + Duration::from_millis(n * 250),
            AbsentWithHud,
            None
        ));
    }
    assert!(tracker.observe(start + Duration::from_secs(23), AbsentWithHud, None));
    assert!(tracker.names.is_empty());
    assert!(tracker.render(UiTheme::LiquidGlass).is_none());
}

#[test]
fn a_reveal_can_precede_the_icon_and_does_not_expire() {
    let start = Instant::now();
    let mut tracker = HexTracker::default();
    let reveal = ["CURSED".into(), "PLAYTHING".into()];
    assert!(tracker.observe(start, AbsentWithHud, Some(&reveal)));
    for n in 1..=20 {
        assert!(!tracker.observe(
            start + Duration::from_millis(n * 250),
            AbsentWithHud,
            Some(&reveal)
        ));
    }
    assert_eq!(tracker.names, ["Plaything"]);
    assert!(tracker.clear());
    assert!(!tracker.is_active());
}

#[test]
fn duplicate_frames_and_focus_interruptions_cannot_confirm_deactivation() {
    let start = Instant::now();
    let mut tracker = HexTracker::default();
    assert!(tracker.observe(start, Present, Some(&["Проклятие — Погибель".into()])));
    for n in 1..=12 {
        let at = start + Duration::from_millis(n * 250);
        assert!(!tracker.observe(at, AbsentWithHud, None));
        assert!(!tracker.observe(at, AbsentWithHud, None));
    }
    tracker.interrupt_observation();
    assert!(!tracker.observe(start + Duration::from_millis(3250), AbsentWithHud, None));
    assert_eq!(tracker.names, ["Погибель (Ruin)"]);
}

#[test]
fn positioned_notice_requires_a_catalog_name_and_a_nearby_line() {
    use crate::vision::OcrLine;

    let line = |text: &str, x, y| OcrLine {
        text: text.into(),
        bounds: (x, y, x + 80.0, y + 20.0),
    };
    let mut tracker = HexTracker::default();
    let now = Instant::now();
    let unrelated = vec![
        line("Hex:", 20.0, 20.0),
        line("Killer Power", 20.0, 45.0),
        line("Hex:", 20.0, 120.0),
        line("Plaything", 200.0, 145.0),
    ];
    assert!(!tracker.observe_positioned(now, Unavailable, Some(&[unrelated])));
    let same_perk = vec![
        line("Hex:", 20.0, 20.0),
        line("Ruin", 20.0, 45.0),
        line("Порча: Погибель", 20.0, 110.0),
    ];
    assert!(tracker.observe_positioned(now + Duration::from_millis(250), Present, Some(&[same_perk])));
    assert_eq!(tracker.names, ["Погибель (Ruin)"]);
    assert!(tracker.clear());
    assert!(tracker.render(UiTheme::Graphite).is_none());
}

#[test]
fn standard_two_line_cursed_plus_hex_prefix_and_all_languages_resolve_names() {
    use crate::vision::OcrLine;

    let line = |text: &str, x, y| OcrLine {
        text: text.into(),
        bounds: (x, y, x + 140.0, y + 20.0),
    };
    // Regression for the #1 bug: DBD renders "CURSED" on line 0 and "HEX: RUIN" on line 1.
    assert_eq!(parse_reveal("CURSED", Some("HEX: RUIN")), Some("Погибель (Ruin)"));
    assert_eq!(parse_reveal("CURSED", Some("HEX: THE THIRD SEAL")), Some("The Third Seal"));
    assert_eq!(parse_reveal("BLINDNESS", Some("HEX: THE THIRD SEAL")), Some("The Third Seal"));
    assert_eq!(parse_reveal("BLINDED", Some("HEX: THE 3RD SEAL")), Some("The Third Seal"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: НЕ-СМЕРТЬ")), Some("Undying"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: БЛАГОВОЛЕНИЕ КРОВИ")), Some("Blood Favour"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: ЛИК МРАКА")), Some("Face the Darkness"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: КАРА")), Some("Retribution"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: ГОРЬКАЯ УЧАСТЬ")), Some("Wretched Fate"));
    // 2026 Patch 10.x Hex perks & General Perk renames
    assert_eq!(parse_reveal("CURSED", Some("HEX: SCARED TO DEATH")), Some("Scared to Death"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: СМЕРТЕЛЬНЫЙ ИСПУГ")), Some("Scared to Death"));
    assert_eq!(parse_reveal("CURSED", Some("HEX: EYE FOR AN EYE")), Some("Eye for an Eye"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: ОКО ЗА ОКО")), Some("Eye for an Eye"));
    // Wrapped 2-line titles + trailing icon artifacts + OCR typos/homoglyphs
    assert_eq!(
        parse_reveal("ПОРЧА: НИКОМУ НЕ", Some("СКРЫТЬСЯ ОТ СМЕРТИ")),
        Some("No One Escapes Death")
    );
    assert_eq!(parse_reveal("HEX: FORTUNES FOOL /", None), Some("Fortune's Fool"));
    assert_eq!(parse_reveal("НЕХ: RU1N", None), Some("Погибель (Ruin)"));
    // Multi-language DBD support (DE, FR, ES, IT, PT-BR, PL, TR, JA, KO, ZH-Hans, ZH-Hant, TH)
    assert_eq!(parse_reveal("Fluch: Blutgunst", None), Some("Blood Favour"));
    assert_eq!(parse_reveal("Sort : Mangeur d'espoir", None), Some("Devour Hope"));
    assert_eq!(parse_reveal("Maleficio: Nadie escapa de la muerte", None), Some("No One Escapes Death"));
    assert_eq!(parse_reveal("Maledizione: Rovina", None), Some("Погибель (Ruin)"));
    assert_eq!(parse_reveal("Feitiço: Imortal", None), Some("Undying"));
    assert_eq!(parse_reveal("Klątwa: Pożeracz nadziei", None), Some("Devour Hope"));
    assert_eq!(parse_reveal("Efsun: Harabe", None), Some("Погибель (Ruin)"));
    assert_eq!(parse_reveal("呪術：破滅", None), Some("Погибель (Ruin)"));
    assert_eq!(parse_reveal("주술: 불멸", None), Some("Undying"));
    assert_eq!(parse_reveal("厄咒：吞噬希望", None), Some("Devour Hope"));
    assert_eq!(parse_reveal("คำสาป: อมตะ", None), Some("Undying"));

    // Exposed/Oblivious toast + clipped prefix while Cursed icon is visible
    let mut tracker = HexTracker::default();
    let now = Instant::now();
    let toast = vec![line("EXPOSED", 40.0, 20.0), line("No One Escapes Death", 40.0, 44.0)];
    assert!(tracker.observe_positioned(now, Present, Some(&[toast])));
    assert_eq!(tracker.names, ["No One Escapes Death"]);
    assert!(tracker.render_in_lang(UiTheme::LiquidGlass, UiLang::En, 312, 232).is_some());
    assert!(tracker.render_in_lang(UiTheme::Graphite, UiLang::Ru, 312, 232).is_some());
}

#[test]
fn blank_capture_does_not_count_as_hud_evidence() {
    let blank = Frame::from_bgra(200, 720, vec![0; 200 * 720 * 4]);
    assert!(!usable_hex_strip(&blank));
    let gameplay = Frame::from_bgra(200, 720, vec![80; 200 * 720 * 4]);
    assert!(usable_hex_strip(&gameplay));
}

#[test]
fn cursed_icon_is_distinguished_from_other_red_statuses() {
    // Gameplay HUD crop from reddit.com/r/deadbydaylight/comments/1liv0h5/.
    let screenshot = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/cursed-and-other-statuses.png"
    ))
    .unwrap()
    .into_rgba8();
    let make_strip = |with_curse: bool| {
        let mut strip = image::RgbaImage::new(324, 1080);
        image::imageops::replace(&mut strip, &screenshot, 215, 296);
        if !with_curse {
            for y in 309..352 {
                for x in 260..304 {
                    strip.put_pixel(x, y, image::Rgba([9, 9, 9, 255]));
                }
            }
        }
        let mut pixels = strip.into_raw();
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Frame::from_bgra(324, 1080, pixels)
    };
    let detector = HexDetector::new();
    for height in [720, 1080, 1440, 2160] {
        for has_curse in [false, true] {
            let frame = make_strip(has_curse);
            let resized = resize_bgra(&frame, height * 3 / 10, height);
            assert_eq!(detector.visible(&resized, 100), has_curse, "fixture at {height}p");
        }
    }
}

#[test]
fn all_twenty_three_hex_perks_have_russian_aliases() {
    assert_eq!(HEX_PERKS_MULTI.len(), 23);
    for &(name, ru, aliases) in HEX_PERKS_MULTI {
        assert!(!aliases.is_empty(), "Missing aliases for Hex: {name}");
        let expected = canonical_stored(name);
        let sample_ru = format!("Порча: {ru}");
        assert_eq!(parse_reveal(&sample_ru, None), Some(expected), "Failed RU display: {sample_ru}");
        for &alias in aliases {
            let sample = format!("Порча: {alias}");
            assert_eq!(parse_reveal(&sample, None), Some(expected), "Failed alias: {sample}");
        }
    }
}

#[test]
fn patch_10_3_2026_cursed_vs_broken_and_redmap_pentimento() {
    let to_bgra_frame = |img: &image::RgbaImage| -> Frame {
        let (w, h) = img.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for p in img.pixels() {
            bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        Frame::from_bgra(w, h, bgra)
    };
    let detector = HexDetector::new();

    // 1. Real Patch 10.3 (Dec 2026) Survivor POV with translucent Cursed + Broken icons & score toasts:
    //    must detect Cursed across 720p..4K AND strictly return false once only Cursed is removed
    //    (leaving the real 2026 Broken red-ring status icon and score toasts intact).
    let patch103 = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch103-cursed-and-broken.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let mut patch103_broken_only = patch103.clone();
    for y in 488..536u32 {
        for x in 478..526u32 {
            patch103_broken_only.put_pixel(x, y, image::Rgba([34, 42, 30, 255]));
        }
    }
    // Also place that same 2026 Broken icon on a solid crimson-red background so Pass 5 (`saw_oversized_red`)
    // executes and must still strictly reject non-Cursed red statuses!
    let mut redmap_broken_only = image::RgbaImage::from_pixel(
        patch103.width(),
        patch103.height(),
        image::Rgba([132, 38, 34, 255]),
    );
    for y in 546..596u32 {
        for x in 476..528u32 {
            redmap_broken_only.put_pixel(x, y, *patch103.get_pixel(x, y));
        }
    }
    let f_pos = to_bgra_frame(&patch103);
    let f_neg = to_bgra_frame(&patch103_broken_only);
    let f_red_neg = to_bgra_frame(&redmap_broken_only);
    for height in [720u32, 1080, 1440, 2160] {
        let rw = (patch103.width() as f32 * height as f32 / patch103.height() as f32).round() as u32;
        assert!(
            detector.visible(&resize_bgra(&f_pos, rw, height), 100),
            "Patch 10.3 Cursed+Broken frame must detect Cursed at {height}p"
        );
        assert!(
            !detector.visible(&resize_bgra(&f_neg, rw, height), 100),
            "Patch 10.3 Broken-only frame must NOT falsely trigger Cursed at {height}p"
        );
        assert!(
            !detector.visible(&resize_bgra(&f_red_neg, rw, height), 100),
            "Pass 5 red-map fallback must NOT falsely trigger on Broken icon at {height}p"
        );
    }

    // 2. Real 2026 Pentimento capture on reddish map where 3D geometry merges the Cursed red ring:
    //    Pass 5 white-glyph-anchored ring recovery must detect Cursed AND toast prefilter must fire (true, true).
    let pentimento = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch2026-pentimento-redmap.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let f_pent = to_bgra_frame(&pentimento);
    for height in [720u32, 1080, 1440, 2160] {
        let rw = (pentimento.width() as f32 * height as f32 / pentimento.height() as f32).round() as u32;
        let resized = resize_bgra(&f_pent, rw, height);
        assert!(
            detector.visible(&resized, 100),
            "2026 red-map Pentimento frame must detect Cursed via Pass 5 at {height}p"
        );
        assert_eq!(
            hex_notice_toast_profile(&hex_notice_region(&resized)),
            (true, true),
            "2026 CURSED / HEX: PENTIMENTO top-right toast must trigger fast OCR at {height}p"
        );
    }
}

#[test]
fn all_hex_font_styles_render_distinct_non_empty_cards() {
    let tracker = HexTracker::default();
    let mut rendered = Vec::new();
    for style in HexFontStyle::ALL {
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            for lang in [UiLang::Ru, UiLang::En] {
                let pm = tracker
                    .render_preview_in_lang_styled(theme, lang, style, 360, 240)
                    .expect("hex preview renders");
                assert!(pm.width() >= 200 && pm.height() >= 100);
                if theme == UiTheme::Graphite && lang == UiLang::Ru {
                    rendered.push(pm.data().to_vec());
                }
            }
        }
    }
    // Verify styles actually change the rendered pixels (not all falling back identically).
    assert!(rendered[0] != rendered[1], "Gothic and Tactical should render distinct glyphs");
    assert!(rendered[0] != rendered[2], "Gothic and Modern should render distinct glyphs");
    assert!(rendered[0] != rendered[3], "Gothic and Mono should render distinct glyphs");
}

#[test]
#[ignore]
fn export_hex_font_previews() {
    let out_dir = std::path::PathBuf::from("target/qa/hex-fonts");
    std::fs::create_dir_all(&out_dir).unwrap();
    let tracker = HexTracker::default();
    for (idx, style) in HexFontStyle::ALL.into_iter().enumerate() {
        for (t_name, theme) in [("graphite", UiTheme::Graphite), ("glass", UiTheme::LiquidGlass)] {
            let pm = tracker
                .render_preview_in_lang_styled(theme, UiLang::Ru, style, 360, 240)
                .unwrap();
            let path = out_dir.join(format!("{idx}-{t_name}.png"));
            pm.save_png(&path).unwrap();
        }
    }
}

#[test]
fn ormond_snow_repairs_toast_and_false_ocr_never_trigger_hex() {
    let now = Instant::now();

    // 1. 1-frame and 2-frame (<500ms) icon-only flickers must NOT activate Hex!
    let mut tracker = HexTracker::default();
    assert!(!tracker.observe_positioned(now, HexSignal::Present, None));
    assert!(!tracker.is_active(), "1-frame Present flicker must not activate Hex");
    assert!(!tracker.observe_positioned(now + Duration::from_millis(250), HexSignal::Present, None));
    assert!(!tracker.is_active(), "2-frame / 250ms Present flicker must not activate Hex");
    assert!(tracker.observe_positioned(now + Duration::from_millis(550), HexSignal::Present, None));
    assert!(tracker.is_active(), "3-frame >=500ms sustained Present must activate Hex");

    // 2. Non-Hex status strings ("CURED", "CURSE", "CAUSED", unprefixed "EXPOSED" from Myers/Ghost Face)
    //    must NEVER activate a false Hex!
    let mut tracker2 = HexTracker::default();
    let bogus_pages = vec![vec![
        crate::vision::OcrLine { text: "CURED".into(), bounds: (10.0, 10.0, 110.0, 32.0) },
        crate::vision::OcrLine { text: "REPAIRS +407".into(), bounds: (10.0, 44.0, 180.0, 68.0) },
        crate::vision::OcrLine { text: "EXPOSED".into(), bounds: (10.0, 120.0, 140.0, 145.0) },
        crate::vision::OcrLine { text: "NO ONE ESCAPES DEATH".into(), bounds: (10.0, 260.0, 260.0, 285.0) },
    ]];
    assert!(!tracker2.observe_positioned(now, HexSignal::AbsentWithHud, Some(&bogus_pages)));
    assert!(!tracker2.is_active(), "CURED / distant EXPOSED without HEX prefix must never trigger false Hex");

    // 3. Real Ormond snow screenshot with red REPAIRS +407 / COOP ACTION +363 rings on right edge:
    //    HexDetector must report `visible == false`!
    let up_dir = std::path::Path::new(
        r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
    );
    let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
    if hud_path.exists() {
        let mut img = image::open(&hud_path).unwrap().to_rgba8();
        if (img.width(), img.height()) != (1920, 1080) {
            img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
        }
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let full = Frame::from_bgra(w, h, bgra);
        let strip_w = ((h as f32 * 0.42).round() as i32).min(w as i32);
        let right_strip = full.crop(w as i32 - strip_w, 0, strip_w, h as i32);
        let det = HexDetector::new();
        assert!(
            !det.visible(&right_strip, 100),
            "Ormond snow REPAIRS +407 / COOP ACTION +363 right strip must NOT falsely trigger Cursed icon!"
        );
    }
}

#[test]
fn apply_ocr_lines_does_not_double_increment_present_streak() {
    let mut tracker = HexTracker::default();
    let t0 = Instant::now();
    // Frame 1: icon present committed immediately before slow OCR -> streak=1, not yet active
    assert!(!tracker.observe_positioned(t0, HexSignal::Present, None));
    assert!(!tracker.is_active());
    // Applying empty OCR lines for the same frame must NOT inflate present_streak!
    assert!(!tracker.apply_ocr_lines(HexSignal::Present, &[]));
    assert!(!tracker.apply_ocr_lines(HexSignal::Present, &[]));
    assert!(!tracker.is_active(), "apply_ocr_lines must never increment present_streak");

    // Applying a real named reveal toast immediately activates and records the Hex name!
    let pages = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
        crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
    ]];
    assert!(tracker.apply_ocr_lines(HexSignal::Present, &pages));
    assert!(tracker.is_active());
    assert_eq!(tracker.names, &["Погибель (Ruin)"]);

    // After the Hex expires via >= 8 AbsentWithHud frames spanning >= 3s, `last_notice` must clear
    // so the same Hex (e.g. Pentimento / Plaything) re-triggers cleanly on a later reveal!
    for i in 0..9u64 {
        let ts = t0 + Duration::from_millis(1000 + i * 420);
        let _ = tracker.observe_positioned(ts, HexSignal::AbsentWithHud, None);
    }
    assert!(!tracker.is_active(), "Hex must clear after 8+ absent HUD frames spanning >= 3s");
    assert!(
        tracker.apply_ocr_lines(HexSignal::AbsentWithHud, &pages),
        "re-triggered Hex toast after expiry must activate immediately (last_notice cleared)"
    );
    assert!(tracker.is_active());
    assert_eq!(tracker.names, &["Погибель (Ruin)"]);
}

#[test]
fn hex_notice_signature_detects_thin_secondary_toast_anywhere_in_roi() {
    let (w, h) = (520u32, 648u32);
    let base = Frame::from_bgra(w, h, vec![28u8; (w * h * 4) as usize]);
    let base_sig = hex_notice_signature(&base);
    // Place a compact 18px-tall white secondary Hex toast at every 18px vertical offset:
    // a sparse 12x12 grid (`sy = 54px`) would miss rows between sample lines, whereas our
    // dense band fingerprint MUST change on EVERY vertical slot!
    for y0 in (0..=(h - 18)).step_by(18) {
        let mut buf = vec![28u8; (w * h * 4) as usize];
        for y in y0..(y0 + 18) {
            for x in 260..390 {
                let off = ((y * w + x) * 4) as usize;
                buf[off] = 235;
                buf[off + 1] = 235;
                buf[off + 2] = 235;
                buf[off + 3] = 255;
            }
        }
        let with_toast = Frame::from_bgra(w, h, buf);
        assert_ne!(
            hex_notice_signature(&with_toast),
            base_sig,
            "18px secondary Hex toast at y={y0} must flip hex_notice_signature"
        );
    }
}

#[test]
fn hex_detector_isolates_cursed_ring_over_warm_golden_hay_and_clears_when_unseen_toast_fades() {
    // 1. Real Cursed icon composited over Rotten Fields golden-orange hay (`RGB(150, 102, 50)`),
    //    which previously merged with `red_std` into one giant 36,000px background blob!
    let screenshot = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/cursed-and-other-statuses.png"
    ))
    .unwrap()
    .into_rgba8();
    let mut strip = image::RgbaImage::from_pixel(324, 1080, image::Rgba([150, 102, 50, 255]));
    for y in 12..58u32 {
        for x in 42..90u32 {
            let p = *screenshot.get_pixel(x, y);
            let dx = x as i32 - 66;
            let dy = y as i32 - 35;
            if dx * dx + dy * dy <= 24 * 24 {
                strip.put_pixel(215 + x, 296 + y, p);
            }
        }
    }
    let mut bgra = strip.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = Frame::from_bgra(324, 1080, bgra);
    let det = HexDetector::new();
    assert!(
        det.visible(&frame, 100),
        "Cursed ring over warm golden Rotten Fields hay must still be detected"
    );

    // 2. Occluded / noisy bright-background Hex OCR lines resolve cleanly without false positives.
    assert_eq!(parse_reveal("iCURSED", Some("HEX: RUIN")), Some("Погибель (Ruin)"));
    assert_eq!(parse_reveal("SCURSED", Some("HEX: BLOOD FAVOUR")), Some("Blood Favour"));
    assert_eq!(parse_reveal("EXPOSED", Some("ЕХ: HAUNTEDGROUNDi.")), Some("Haunted Ground"));
    assert_eq!(parse_reveal("CURSED", Some("HEX: PEN T")), Some("Pentimento"));
    assert_eq!(parse_reveal("CURSED", Some("HEX: HAUNTED $")), Some("Haunted Ground"));
    assert_eq!(parse_reveal("CURED", Some("HEX: PEN T")), None);

    // 3. Masking our own HexTracker overlay rect zeroes out only the overlapping region.
    let mut own = Frame::from_bgra(200, 200, vec![220; 200 * 200 * 4]);
    own.origin_x = 1500;
    own.origin_y = 500;
    mask_screen_rect_in_frame(&mut own, (1520, 560, 100, 60));
    assert_eq!(own.pixel_bgr(10, 10), (220, 220, 220));
    assert_eq!(own.pixel_bgr(50, 80), (0, 0, 0));

    // 4. Reveal without ever seeing the Cursed icon MUST expire cleanly once the toast fades
    //    and >= 8s (24 frames) of continuous AbsentWithHud pass (never stuck permanently!).
    let t0 = Instant::now();
    let mut tracker = HexTracker::default();
    assert!(tracker.observe(t0, AbsentWithHud, Some(&["CURSED".into(), "HEX: FORTUNES FOOL".into()])));
    assert!(tracker.is_active());
    // Toast fades (`Some(&[])`) -> after 25 AbsentWithHud frames over 8.5s it clears!
    for n in 1..=26u64 {
        let _ = tracker.observe(
            t0 + Duration::from_millis(n * 350),
            AbsentWithHud,
            Some(&[]),
        );
    }
    assert!(!tracker.is_active(), "Hex revealed without icon must clear after 8s once toast fades");

    // 5. Early-exit WinRT OCR predicate stops immediately once a concrete Hex name resolves,
    //    while returning `false` on header-only `"CURSED"` or unrelated UI text!
    let mk_line = |text: &str, y: f32| crate::vision::OcrLine {
        text: text.to_string(),
        bounds: (100.0, y, 260.0, y + 22.0),
    };
    assert!(HexTracker::page_resolves_hex_name(
        Present,
        &[mk_line("CURSED", 40.0), mk_line("HEX: RUIN", 66.0)]
    ));
    assert!(HexTracker::page_resolves_hex_name(
        AbsentWithHud,
        &[mk_line("ПРОКЛЯТИЕ", 40.0), mk_line("ПОРЧА: ПОГИБЕЛЬ", 66.0)]
    ));
    assert!(!HexTracker::page_resolves_hex_name(
        Present,
        &[mk_line("CURSED", 40.0)]
    ));
    assert!(!HexTracker::page_resolves_hex_name(
        AbsentWithHud,
        &[mk_line("REPAIRS +407", 40.0)]
    ));
}

#[test]
fn hex_notice_prefilter_rejects_sky_snow_red_auras_and_accepts_text_toasts() {
    let (w, h) = (580u32, 496u32);
    // 1. Bright sky over dark ground (single horizontal horizon edge, zero letter transitions) -> MUST reject!
    let mut sky = vec![24u8; (w * h * 4) as usize];
    for y in 0..220u32 {
        for x in 0..w {
            let off = ((y * w + x) * 4) as usize;
            sky[off] = 220;
            sky[off + 1] = 222;
            sky[off + 2] = 225;
            sky[off + 3] = 255;
        }
    }
    assert!(
        !hex_notice_has_toast_text(&Frame::from_bgra(w, h, sky)),
        "flat bright sky horizon must not trigger WinRT OCR"
    );

    // 2. Solid red generator/hook aura blob on dark map -> MUST reject!
    let mut red_blob = vec![24u8; (w * h * 4) as usize];
    for y in 140..210u32 {
        for x in 320..420u32 {
            let off = ((y * w + x) * 4) as usize;
            red_blob[off] = 20;
            red_blob[off + 1] = 22;
            red_blob[off + 2] = 210;
            red_blob[off + 3] = 255;
        }
    }
    assert!(
        !hex_notice_has_toast_text(&Frame::from_bgra(w, h, red_blob)),
        "solid red generator aura must not trigger WinRT OCR"
    );

    // 3. Simulated white uppercase HUD text row ("CURSED" / 7 discrete letters with gaps) -> MUST accept!
    let mut white_toast = vec![26u8; (w * h * 4) as usize];
    for ch in 0..7u32 {
        let lx0 = 330 + ch * 16;
        for y in 180..198u32 {
            for x in lx0..(lx0 + 10) {
                let stroke = y < 184 || y >= 194 || x < lx0 + 4 || x >= lx0 + 7;
                if stroke {
                    let off = ((y * w + x) * 4) as usize;
                    white_toast[off] = 235;
                    white_toast[off + 1] = 235;
                    white_toast[off + 2] = 238;
                    white_toast[off + 3] = 255;
                }
            }
        }
    }
    assert!(
        hex_notice_has_toast_text(&Frame::from_bgra(w, h, white_toast.clone())),
        "crisp white multi-character HUD toast must trigger WinRT OCR"
    );
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(w, h, white_toast.clone())),
        (true, false),
        "pure white score/Tome toast without crimson icon/header must not flag crimson accent"
    );
    // 3b. White toast paired with a right-side crimson status icon (`x >= 74%`) -> MUST flag crimson accent!
    let mut white_plus_icon = white_toast;
    for y in 176..204u32 {
        for x in 460..488u32 {
            let dx = x as i32 - 474;
            let dy = y as i32 - 190;
            let d2 = dx * dx + dy * dy;
            if (9 * 9..=13 * 13).contains(&d2) {
                let off = ((y * w + x) * 4) as usize;
                white_plus_icon[off] = 24;
                white_plus_icon[off + 1] = 28;
                white_plus_icon[off + 2] = 210;
                white_plus_icon[off + 3] = 255;
            }
        }
    }
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(w, h, white_plus_icon)),
        (true, true),
        "white toast accompanied by right-side crimson status ring must flag crimson accent"
    );

    // 4. Simulated crimson red "CURSED" header text (6 discrete red letters) -> MUST accept!
    let mut red_toast = vec![26u8; (w * h * 4) as usize];
    for ch in 0..6u32 {
        let lx0 = 360 + ch * 16;
        for y in 210..226u32 {
            for x in lx0..(lx0 + 10) {
                let stroke = y < 214 || y >= 222 || x < lx0 + 4;
                if stroke {
                    let off = ((y * w + x) * 4) as usize;
                    red_toast[off] = 30;
                    red_toast[off + 1] = 34;
                    red_toast[off + 2] = 215;
                    red_toast[off + 3] = 255;
                }
            }
        }
    }
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(w, h, red_toast)),
        (true, true),
        "crimson red CURSED header toast must trigger fast WinRT OCR"
    );

    // 5. Short dimmed 70%-HUD-scale Hex toast ("RUIN" = 4 compact dim letters @ min_c=166)
    //    paired with a right-side crimson icon -> MUST still trigger `(true, true)`!
    let mut dim_short = vec![28u8; (w * h * 4) as usize];
    for ch in 0..4u32 {
        let lx0 = 370 + ch * 12;
        for y in 182..194u32 {
            for x in lx0..(lx0 + 7) {
                let stroke = y < 185 || y >= 191 || x < lx0 + 3;
                if stroke {
                    let off = ((y * w + x) * 4) as usize;
                    dim_short[off] = 166;
                    dim_short[off + 1] = 168;
                    dim_short[off + 2] = 172;
                    dim_short[off + 3] = 255;
                }
            }
        }
    }
    for y in 176..204u32 {
        for x in 460..488u32 {
            let dx = x as i32 - 474;
            let dy = y as i32 - 190;
            let d2 = dx * dx + dy * dy;
            if (9 * 9..=13 * 13).contains(&d2) {
                let off = ((y * w + x) * 4) as usize;
                dim_short[off] = 24;
                dim_short[off + 1] = 28;
                dim_short[off + 2] = 205;
                dim_short[off + 3] = 255;
            }
        }
    }
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(w, h, dim_short)),
        (true, true),
        "dimmed short 70%-scale Hex toast with right-side crimson icon must trigger full OCR"
    );
}

#[test]
fn hex_notice_toast_profile_scales_across_720p_1440p_4k_and_dark_maroon_untimed_ring() {
    // 1. 720p, 1440p, and 4K scaled white toast + filled crimson badge (115% HUD scale) must all return (true, true).
    for &(label, client_h, filled) in &[
        ("720p hollow", 720u32, false),
        ("1440p filled", 1440u32, true),
        ("4K hollow", 2160u32, false),
        ("4K filled", 2160u32, true),
    ] {
        let k = client_h as f32 / 1080.0;
        let w = (580.0 * k).round() as u32;
        let h = (496.0 * k).round() as u32;
        let mut buf = vec![26u8; (w * h * 4) as usize];
        // Draw 6 scaled white uppercase letters
        for ch in 0..6u32 {
            let lx0 = ((320.0 + ch as f32 * 16.0) * k).round() as u32;
            let lw = (10.0 * k).round().max(4.0) as u32;
            let ly0 = (180.0 * k).round() as u32;
            let lh = (16.0 * k).round().max(8.0) as u32;
            let bar = (3.0 * k).round().max(1.0) as u32;
            for y in ly0..(ly0 + lh).min(h) {
                for x in lx0..(lx0 + lw).min(w) {
                    let stroke = y < ly0 + bar || y + bar >= ly0 + lh || x < lx0 + bar;
                    if stroke {
                        let off = ((y * w + x) * 4) as usize;
                        buf[off] = 232;
                        buf[off + 1] = 234;
                        buf[off + 2] = 238;
                        buf[off + 3] = 255;
                    }
                }
            }
        }
        // Draw right-side crimson icon at 115% HUD scale (r_out = 22 * 1.15 * k)
        let cx = (485.0 * k).round() as i32;
        let cy = (188.0 * k).round() as i32;
        let r_out = (22.0 * 1.15 * k).round() as i32;
        let r_in = if filled { 0 } else { (16.0 * 1.15 * k).round() as i32 };
        for y in (cy - r_out).max(0)..=(cy + r_out).min(h as i32 - 1) {
            for x in (cx - r_out).max(0)..=(cx + r_out).min(w as i32 - 1) {
                let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                if d2 <= r_out * r_out && d2 >= r_in * r_in {
                    let off = ((y as u32 * w + x as u32) * 4) as usize;
                    buf[off] = 24;
                    buf[off + 1] = 28;
                    buf[off + 2] = 205;
                    buf[off + 3] = 255;
                }
            }
        }
        assert_eq!(
            hex_notice_toast_profile(&Frame::from_bgra(w, h, buf)),
            (true, true),
            "scaled Hex toast ({label}) must detect both white text and crimson accent"
        );
    }

    // 2. Real dark-maroon untimed Cursed ring from `cursed-and-other-statuses.png` next to white text -> (true, true)!
    let screenshot = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/cursed-and-other-statuses.png"
    ))
    .unwrap()
    .into_rgba8();
    let (w, h) = (580u32, 496u32);
    let mut buf = vec![24u8; (w * h * 4) as usize];
    for ch in 0..6u32 {
        let lx0 = 330 + ch * 16;
        for y in 180..196u32 {
            for x in lx0..(lx0 + 10) {
                let stroke = y < 183 || y >= 193 || x < lx0 + 3;
                if stroke {
                    let off = ((y * w + x) * 4) as usize;
                    buf[off] = 235;
                    buf[off + 1] = 235;
                    buf[off + 2] = 238;
                    buf[off + 3] = 255;
                }
            }
        }
    }
    for y in 12..58u32 {
        for x in 42..90u32 {
            let dx = x as i32 - 66;
            let dy = y as i32 - 35;
            if dx * dx + dy * dy <= 24 * 24 {
                let p = *screenshot.get_pixel(x, y);
                let tx = 445 + (x - 42);
                let ty = 165 + (y - 12);
                let off = ((ty * w + tx) * 4) as usize;
                buf[off] = p[2];
                buf[off + 1] = p[1];
                buf[off + 2] = p[0];
                buf[off + 3] = 255;
            }
        }
    }
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(w, h, buf)),
        (true, true),
        "real dark-maroon untimed Cursed ring paired with white toast text must flag crimson accent"
    );
}

#[test]
fn toast_only_hex_clears_after_toast_fades_when_empty_notice_observed() {
    let mut tracker = HexTracker::default();
    let t0 = Instant::now();
    // Toast-only reveal (e.g. Hex: Face the Darkness / Plaything before/without Cursed icon)
    let pages = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
        crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
    ]];
    assert!(tracker.observe_positioned(t0, HexSignal::AbsentWithHud, Some(&pages)));
    assert!(tracker.is_active());

    // Once the toast fades out, passing `Some(&[])` clears `last_notice` so the 8s / 24-frame cleanse timer works!
    for i in 1..=26u64 {
        let ts = t0 + Duration::from_millis(i * 360);
        let _ = tracker.observe_positioned(ts, HexSignal::AbsentWithHud, Some(&[]));
    }
    assert!(
        !tracker.is_active(),
        "toast-only Hex (seen_icon=false) must clear after >=8s and >=24 absent HUD ticks once toast fades"
    );
}

#[test]
fn russian_occluded_hex_prefix_stage2_merge_1500ms_cleanse_and_resolved_header_skip() {
    // 1. Occluded Russian Hex names with confirmed `ПОРЧА:` prefix must resolve uniquely!
    assert_eq!(parse_reveal("ПОРЧА: БЛАГОВО", None), Some("Blood Favour"));
    assert_eq!(parse_reveal("ПОРЧА: ПОГИБ", None), Some("Погибель (Ruin)"));

    // 2. `merge_fallback_ocr_lines` must never clobber `last_notice` when a sub-crop returns empty,
    //    and must append newly resolved Hex names cleanly.
    let mut tracker = HexTracker::default();
    let t0 = Instant::now();
    let page1 = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
        crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
    ]];
    assert!(tracker.observe_positioned(t0, HexSignal::Present, Some(&page1)));
    assert!(tracker.has_names());
    assert!(!tracker.merge_fallback_ocr_lines(HexSignal::Present, &[vec![]]));
    // Re-observing the same Ruin toast must NOT be treated as fresh after an empty fallback merge.
    assert!(!tracker.apply_ocr_lines(HexSignal::Present, &page1));
    let page2 = vec![vec![
        crate::vision::OcrLine { text: "HEX: UNDYING".into(), bounds: (10.0, 70.0, 210.0, 94.0) },
    ]];
    assert!(tracker.merge_fallback_ocr_lines(HexSignal::Present, &page2));
    assert_eq!(tracker.names.len(), 2);

    // 3. Cleanse continuity survives 1000ms OCR-burst gaps (within 1500ms window).
    for i in 1..=9u64 {
        let _ = tracker.observe_positioned(
            t0 + Duration::from_millis(i * 1000),
            HexSignal::AbsentWithHud,
            Some(&[]),
        );
    }
    assert!(
        !tracker.is_active(),
        "cleansed Hex must expire even when OCR bursts space HUD ticks up to 1000ms apart"
    );

    // 4. `hex_toast_fallback_crops_for_engine` skips headers whose adjacent line already resolved!
    let dummy_roi = Frame::from_bgra(320, 240, vec![30; 320 * 240 * 4]);
    let resolved_crops = hex_toast_fallback_crops_for_engine(&dummy_roi, &page1, false, false);
    assert!(
        resolved_crops.is_empty(),
        "already-resolved CURSED + HEX: RUIN header must produce 0 Stage 2 fallback crops"
    );
    let unresolved_page = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
    ]];
    let unresolved_crops = hex_toast_fallback_crops_for_engine(&dummy_roi, &unresolved_page, false, true);
    assert_eq!(unresolved_crops.len(), 1, "unresolved CURSED header must produce 1 Stage 2 fallback crop");
}

#[test]
fn remote_hex_survives_local_absent_hud_and_clears_on_remote_cleanse() {
    let mut tracker = HexTracker::default();
    let t0 = Instant::now();
    // Teammate shares a personal Hex (e.g. Hex: Plaything) that does NOT appear on local HUD.
    assert!(tracker.apply_remote_hex_state(true, &["Hex: Plaything".into()]));
    assert!(tracker.is_active());
    assert!(!tracker.is_locally_active());

    // 40 consecutive local `AbsentWithHud` samples spanning 16 seconds MUST NOT wipe the remote Hex!
    for i in 1..=40u64 {
        assert!(!tracker.observe_positioned(
            t0 + Duration::from_millis(i * 400),
            HexSignal::AbsentWithHud,
            Some(&[]),
        ));
        assert!(tracker.is_active(), "local AbsentWithHud must never wipe remote SWF Hex at tick {i}");
    }

    // Remote teammate cleanses the totem -> clears immediately!
    assert!(tracker.apply_remote_hex_state(false, &[]));
    assert!(!tracker.is_active());
}

#[test]
fn snapshot_hex_bucket_superseded_by_named_peer_clears_cleanly_and_departed_peer_prunes() {
    let mut tracker = HexTracker::default();
    // 1. Late joiner receives icon-only welcome snapshot ("") -> then Alice resolves Ruin -> then Alice cleanses.
    assert!(tracker.apply_remote_hex_state_from("", true, &[]));
    assert!(tracker.is_active() && !tracker.has_names());
    assert!(tracker.apply_remote_hex_state_from("alice", true, &["Ruin".into()]));
    assert_eq!(tracker.names_snapshot(), vec!["Погибель (Ruin)".to_string()]);
    assert!(tracker.apply_remote_hex_state_from("alice", false, &[]));
    assert!(!tracker.is_active(), "anonymous snapshot bucket must not stay orphaned after Alice cleanses");

    // 2. Late joiner receives welcome snapshot with [Ruin, Plaything]; Bob updates [Ruin] and cleanses;
    //    Plaything stays until Carol cleanses!
    assert!(tracker.apply_remote_hex_state_from("", true, &["Ruin".into(), "Plaything".into()]));
    assert!(!tracker.apply_remote_hex_state_from("bob", true, &["Ruin".into()]));
    assert!(tracker.apply_remote_hex_state_from("bob", false, &[]));
    assert!(tracker.is_active());
    assert_eq!(tracker.names_snapshot(), vec!["Plaything".to_string()]);
    assert!(tracker.apply_remote_hex_state_from("carol", false, &[]));
    assert!(!tracker.is_active());

    // 3. Departed peer pruning clears only the departed peer while keeping surviving peers intact.
    assert!(tracker.apply_remote_hex_state_from("bob", true, &["Ruin".into()]));
    assert!(tracker.apply_remote_hex_state_from("carol", true, &["Plaything".into()]));
    assert!(tracker.remove_remote_peer("bob"));
    assert_eq!(tracker.names_snapshot(), vec!["Plaything".to_string()]);
    assert!(tracker.remove_remote_peer("carol"));
    assert!(!tracker.is_active());
}

#[test]
fn regression_patch103_translucent_cursed_and_toast_on_bright_snow_and_4x3() {
    let to_bgra = |img: &image::RgbaImage| -> Frame {
        let (w, h) = img.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for p in img.pixels() {
            bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        Frame::from_bgra(w, h, bgra)
    };
    let det = HexDetector::new();

    // B3: Simulate Patch 10.3+ translucent Cursed disc (alpha ~0.55) composited over bright
    // Ormond snow RGB(215, 222, 230) by alpha-blending the real Patch 10.3 dark-grass icon delta.
    let patch103 = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch103-cursed-and-broken.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let snow = [215.0f32, 222.0, 230.0];
    let grass = [37.0f32, 42.0, 36.0];
    let alpha = 0.55f32;
    let composite_over_snow = |y0: u32, y1: u32, x0: u32, x1: u32| -> image::RgbaImage {
        let mut img = image::RgbaImage::from_pixel(
            patch103.width(),
            patch103.height(),
            image::Rgba([215, 222, 230, 255]),
        );
        let cx = (x0 + x1) as f32 * 0.5;
        let cy = (y0 + y1) as f32 * 0.5;
        let r_max = ((x1 - x0).max(y1 - y0) as f32) * 0.5;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                if dx * dx + dy * dy > r_max * r_max {
                    continue;
                }
                let p = *patch103.get_pixel(x, y);
                // Invert `p = alpha * fg + (1 - alpha) * grass` and re-composite over bright snow!
                let mut out = [0u8; 4];
                for c in 0..3 {
                    let fg = ((p[c] as f32 - (1.0 - alpha) * grass[c]) / alpha).clamp(0.0, 255.0);
                    out[c] = (alpha * fg + (1.0 - alpha) * snow[c]).round().clamp(0.0, 255.0) as u8;
                }
                out[3] = 255;
                img.put_pixel(x, y, image::Rgba(out));
            }
        }
        img
    };
    let snow_cursed = to_bgra(&composite_over_snow(488, 536, 478, 526));
    let snow_broken = to_bgra(&composite_over_snow(546, 594, 478, 526));
    assert!(
        det.visible(&snow_cursed, 100),
        "B3: Patch 10.3 translucent Cursed icon over bright Ormond snow must be detected"
    );
    assert!(
        !det.visible(&snow_broken, 100),
        "B3: Patch 10.3 translucent Broken icon over bright Ormond snow must NOT trigger Cursed"
    );

    // B4: Hex toast with translucent crimson/maroon icon over bright Ormond snow (where snow floods
    // `is_bright` and washes out white-text gradient) must still return (true, true) AND change signature!
    let (w, h) = (580u32, 496u32);
    let pure_snow = Frame::from_bgra(w, h, [228u8, 222, 215, 255].repeat((w * h) as usize));
    assert_eq!(hex_notice_toast_profile(&pure_snow), (false, false));
    let mut snow_toast_buf = [228u8, 222, 215, 255].repeat((w * h) as usize);
    // Right-side translucent maroon Cursed ring RGB(157, 105, 118) -> BGRA(118, 105, 157, 255)
    for y in 168..212u32 {
        for x in 460..504u32 {
            let dx = x as i32 - 482;
            let dy = y as i32 - 190;
            let d2 = dx * dx + dy * dy;
            if (13 * 13..=20 * 20).contains(&d2) {
                let off = ((y * w + x) * 4) as usize;
                snow_toast_buf[off] = 118;
                snow_toast_buf[off + 1] = 105;
                snow_toast_buf[off + 2] = 157;
                snow_toast_buf[off + 3] = 255;
            }
        }
    }
    let snow_toast = Frame::from_bgra(w, h, snow_toast_buf);
    assert_eq!(
        hex_notice_toast_profile(&snow_toast),
        (true, true),
        "B4: translucent maroon status icon over bright snow must trigger Stage 1/2 OCR"
    );
    assert_ne!(
        hex_notice_signature(&snow_toast),
        hex_notice_signature(&pure_snow),
        "B4: translucent maroon status icon over bright snow must flip hex_notice_signature"
    );

    // M9.3: 4:3 (1440x1080, ui_ref_scale=0.75) compact 70%-HUD toast in a 496px-tall ROI must pass!
    let (w43, h43) = (437u32, 496u32);
    let mut buf43 = vec![24u8; (w43 * h43 * 4) as usize];
    for ch in 0..4u32 {
        let lx0 = 265 + ch * 10;
        for y in 182..192u32 {
            for x in lx0..(lx0 + 6) {
                let stroke = y < 185 || y >= 190 || x < lx0 + 2;
                if stroke {
                    let off = ((y * w43 + x) * 4) as usize;
                    buf43[off] = 210;
                    buf43[off + 1] = 212;
                    buf43[off + 2] = 216;
                    buf43[off + 3] = 255;
                }
            }
        }
    }
    for y in 176..198u32 {
        for x in 348..370u32 {
            let dx = x as i32 - 359;
            let dy = y as i32 - 187;
            let d2 = dx * dx + dy * dy;
            if (6 * 6..=10 * 10).contains(&d2) {
                let off = ((y * w43 + x) * 4) as usize;
                buf43[off] = 24;
                buf43[off + 1] = 28;
                buf43[off + 2] = 205;
                buf43[off + 3] = 255;
            }
        }
    }
    let mut frame43 = Frame::from_bgra(w43, h43, buf43);
    frame43.viewport_size = Some((1440, 1080));
    assert_eq!(
        hex_notice_toast_profile(&frame43),
        (true, true),
        "M9.3: compact 4:3 (1440x1080) Hex toast must use ui_ref_scale instead of roi.height/496"
    );
}

#[test]
fn regression_aliases_korean_pyramid_head_homoglyphs_and_ru_en_stage2_dedup() {
    use crate::vision::OcrLine;

    // M6.1: Multi-word Korean status headers must work in `parse_reveal`!
    assert_eq!(parse_reveal("약점 노출", Some("주술: 불멸")), Some("Undying"));
    assert_eq!(parse_reveal("인지 불가능", Some("장난감")), Some("Plaything"));

    // M6.2: Russian Executioner (Pyramid Head) score event `"КАРА ПРОКЛЯТЫХ +300"` under Oblivious/Exposed
    // must NEVER falsely trigger `Hex: Retribution`!
    assert_eq!(parse_reveal("ЗАБЫВЧИВОСТЬ", Some("КАРА ПРОКЛЯТЫХ +300")), None);
    assert_eq!(parse_reveal("УЯЗВИМОСТЬ", Some("КАРА +300")), None);
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: КАРА")), Some("Retribution"));
    assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("КАРА i")), Some("Retribution"));

    // M6.3b: RU WinRT reading English EXPOSED/OBLIVIOUS/BLINDNESS with Cyrillic homoglyphs.
    assert_eq!(
        parse_reveal("ЕХРОSЕD", Some("No One Escapes Death")),
        Some("No One Escapes Death")
    );
    assert_eq!(parse_reveal("ОВLIVIOUS", Some("Plaything")), Some("Plaything"));

    // M3.2: RU page sees unresolved `"CURSED"` + garbled text while EN page resolves `"HEX: RUIN"`
    // at the same vertical band -> Stage 2 MUST skip that already-resolved header (0 crops)!
    let ru_page = vec![
        OcrLine { text: "CURSED".into(), bounds: (20.0, 20.0, 140.0, 42.0) },
        OcrLine { text: "ГДЖ: ЙЦУК".into(), bounds: (20.0, 46.0, 180.0, 68.0) },
    ];
    let en_page = vec![
        OcrLine { text: "CURSED".into(), bounds: (20.0, 21.0, 140.0, 43.0) },
        OcrLine { text: "HEX: RUIN".into(), bounds: (20.0, 47.0, 180.0, 69.0) },
    ];
    let dummy_roi = Frame::from_bgra(320, 240, vec![30; 320 * 240 * 4]);
    let crops = hex_toast_fallback_crops_for_engine(&dummy_roi, &[ru_page, en_page], false, false);
    assert!(
        crops.is_empty(),
        "M3.2: header resolved by EN page must cancel unresolved duplicate from RU page"
    );

    // M1: Present streak survives 1100ms OCR burst latency gap without resetting to 1!
    let mut tracker = HexTracker::default();
    let t0 = Instant::now();
    assert!(!tracker.observe_positioned(t0, HexSignal::Present, None));
    assert!(!tracker.observe_positioned(t0 + Duration::from_millis(1100), HexSignal::Present, None));
    assert!(
        tracker.observe_positioned(t0 + Duration::from_millis(1400), HexSignal::Present, None),
        "M1: 3 consecutive Present frames with 1100ms OCR gap must confirm without resetting streak"
    );

    // M9.2: Pass 5 red-map fallback must still detect Cursed under a warm ReShade LUT (dim blue channel)!
    let pentimento = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch2026-pentimento-redmap.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let (pw, ph) = pentimento.dimensions();
    let mut warm_bgra = Vec::with_capacity((pw * ph * 4) as usize);
    for p in pentimento.pixels() {
        let b = (p[2] as f32 * 0.52).round().clamp(0.0, 255.0) as u8;
        let g = (p[1] as f32 * 0.92).round().clamp(0.0, 255.0) as u8;
        let r = p[0];
        warm_bgra.extend_from_slice(&[b, g, r, 255]);
    }
    let det = HexDetector::new();
    assert!(
        det.visible(&Frame::from_bgra(pw, ph, warm_bgra), 100),
        "M9.2: Pass 5 red-map Cursed detection must survive warm ReShade LUTs via gray_luma"
    );

    // M5 + B5.2 + M3.1: Remote teammate Hex must not mask local_needs_name / has_local_names,
    // clear_local_hex keeps remote Hex intact, and page_resolves_new_hex_name skips already-known Hexes!
    let mut tr = HexTracker::default();
    assert!(tr.apply_remote_hex_state_from("alice", true, &["Plaything".into()]));
    assert!(!tr.needs_name());
    assert!(!tr.local_needs_name());
    let t1 = Instant::now();
    assert!(!tr.observe_positioned(t1, HexSignal::Present, None));
    assert!(!tr.observe_positioned(t1 + Duration::from_millis(300), HexSignal::Present, None));
    assert!(!tr.observe_positioned(t1 + Duration::from_millis(600), HexSignal::Present, None));
    assert!(tr.is_locally_active());
    assert!(
        tr.local_needs_name(),
        "M5: remote Plaything must not suppress local_needs_name when local Cursed icon activates"
    );
    assert!(!tr.has_local_names());
    let ruin_only = vec![
        OcrLine { text: "CURSED".into(), bounds: (20.0, 20.0, 140.0, 42.0) },
        OcrLine { text: "HEX: RUIN".into(), bounds: (20.0, 46.0, 180.0, 68.0) },
    ];
    let ruin_plus_undying = vec![
        OcrLine { text: "CURSED".into(), bounds: (20.0, 20.0, 140.0, 42.0) },
        OcrLine { text: "HEX: RUIN".into(), bounds: (20.0, 46.0, 180.0, 68.0) },
        OcrLine { text: "CURSED".into(), bounds: (20.0, 90.0, 140.0, 112.0) },
        OcrLine { text: "HEX: UNDYING".into(), bounds: (20.0, 116.0, 210.0, 138.0) },
    ];
    assert!(
        !HexTracker::page_resolves_new_hex_name(HexSignal::Present, &ruin_only, &["Погибель (Ruin)"]),
        "M3.1: already-known Ruin alone must not early-exit OCR"
    );
    assert!(
        HexTracker::page_resolves_new_hex_name(
            HexSignal::Present,
            &ruin_plus_undying,
            &["Погибель (Ruin)"],
        ),
        "M3.1: newly stacked Undying alongside known Ruin must trigger early-exit"
    );
    assert!(tr.clear_local_hex() || !tr.is_locally_active());
    assert!(!tr.is_locally_active(), "B5.2: clear_local_hex must release frozen local state");
    assert!(tr.is_active(), "B5.2: clear_local_hex must preserve Alice's remote Plaything");
    assert_eq!(tr.names_snapshot(), vec!["Plaything".to_string()]);

    // B2: locate() returns accurate screen-space rect matching the Cursed icon inside the strip,
    // and B4 regression guard: solid red aura in right 26% on a DARK map still rejects (false, false)!
    let patch103 = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch103-cursed-and-broken.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let (w103, h103) = patch103.dimensions();
    let mut bgra103 = Vec::with_capacity((w103 * h103 * 4) as usize);
    for p in patch103.pixels() {
        bgra103.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let mut f103 = Frame::from_bgra(w103, h103, bgra103);
    f103.origin_x = 1340;
    f103.origin_y = 0;
    let loc = det.locate(&f103, 100).expect("B2: locate must return icon screen rect");
    assert!(
        loc.0 >= 1340 + 470 && loc.0 <= 1340 + 510 && loc.1 >= 480 && loc.1 <= 520,
        "B2: located Cursed icon rect {loc:?} should align with real icon coords"
    );
    let mut dark_right_red = vec![24u8; (580 * 496 * 4) as usize];
    for y in 168..212u32 {
        for x in 460..504u32 {
            let off = ((y * 580 + x) * 4) as usize;
            dark_right_red[off] = 20;
            dark_right_red[off + 1] = 22;
            dark_right_red[off + 2] = 205;
            dark_right_red[off + 3] = 255;
        }
    }
    assert_eq!(
        hex_notice_toast_profile(&Frame::from_bgra(580, 496, dark_right_red)),
        (false, false),
        "B4 guard: red aura in right 26% on a dark map without white text must still be rejected"
    );
}

#[test]
fn review_regressions_warm_reshade_ormond_icon_storm_eyrie_adjacent_and_cleanse() {
    use super::aliases::{is_hex_status_header, known_title};

    let to_bgra = |img: &image::RgbaImage| -> Frame {
        let (w, h) = img.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for p in img.pixels() {
            bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        Frame::from_bgra(w, h, bgra)
    };
    let det = HexDetector::new();

    // Bug #1 (Prior-attempt FATAL REGRESSION): Clean crimson Cursed icon on dark background under
    // a warm ReShade LUT (dim blue channel -> gray_min fails, gray_luma needed) where every red
    // ring pixel satisfies std_hit == is_crimson == is_strict -> Pass 2 MUST NOT skip gray_luma!
    {
        let cursed_ref = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/pablo/cursed-and-other-statuses.png"
        ))
        .unwrap()
        .into_rgba8();
        let mut strip = image::RgbaImage::from_pixel(324, 1080, image::Rgba([14, 14, 14, 255]));
        // Paste ONLY the clean Cursed icon onto dark background, clamping ring pixels to pure
        // saturated crimson (so BIT_STD == BIT_CRIMSON == BIT_STRICT) and applying warm ReShade
        // (blue channel scaled by 0.48 so white glyph min_c < 140 fails gray_min while gray_luma passes).
        for y in 12..58u32 {
            for x in 42..90u32 {
                let p = *cursed_ref.get_pixel(x, y);
                let (mut r, mut g, mut b) = (p[0], p[1], p[2]);
                let gb = g.max(b);
                if r >= 28 && r.saturating_sub(gb) >= 10 {
                    r = 165;
                    g = 22;
                    b = 22;
                } else {
                    b = (b as f32 * 0.45).round() as u8;
                    g = (g as f32 * 0.94).round() as u8;
                }
                strip.put_pixel(215 + x, 296 + y, image::Rgba([r, g, b, 255]));
            }
        }
        let warm_clean = to_bgra(&strip);
        assert!(
            det.visible(&warm_clean, 100),
            "Bug #1: clean crimson Cursed icon under warm ReShade LUT (crimson_diff_std==false) must still detect via gray_luma"
        );
    }

    // Bug #2 (Prior-attempt CPU STORM REGRESSION): Persistent Cursed status icon at y=488..536
    // (45%..50% of 1080p, inside bottom of hex_notice_region 3%..49%) over bright Ormond snow
    // with ZERO toast on screen MUST NOT return (true, true) on every frame!
    let patch103 = image::load_from_memory(include_bytes!(
        "../../tests/fixtures/pablo/patch103-cursed-and-broken.jpg"
    ))
    .unwrap()
    .into_rgba8();
    let grass = [37.0f32, 42.0, 36.0];
    let alpha = 0.55f32;
    let composite_icons = |bg: [f32; 3], boxes: &[(u32, u32, u32, u32)]| -> image::RgbaImage {
        let bg_px = image::Rgba([bg[0] as u8, bg[1] as u8, bg[2] as u8, 255]);
        let mut img = image::RgbaImage::from_pixel(patch103.width(), patch103.height(), bg_px);
        for &(y0, y1, x0, x1) in boxes {
            let cx = (x0 + x1) as f32 * 0.5;
            let cy = (y0 + y1) as f32 * 0.5;
            let r_max = ((x1 - x0).max(y1 - y0) as f32) * 0.5;
            for y in y0..y1 {
                for x in x0..x1 {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    if dx * dx + dy * dy > r_max * r_max {
                        continue;
                    }
                    let p = *patch103.get_pixel(x, y);
                    let mut out = [0u8; 4];
                    for c in 0..3 {
                        let fg = ((p[c] as f32 - (1.0 - alpha) * grass[c]) / alpha).clamp(0.0, 255.0);
                        out[c] = (alpha * fg + (1.0 - alpha) * bg[c]).round().clamp(0.0, 255.0) as u8;
                    }
                    out[3] = 255;
                    img.put_pixel(x, y, image::Rgba(out));
                }
            }
        }
        img
    };
    let snow_persistent_icon = to_bgra(&composite_icons([215.0, 222.0, 230.0], &[(488, 536, 478, 526)]));
    assert_eq!(
        hex_notice_toast_profile(&hex_notice_region(&snow_persistent_icon)),
        (false, false),
        "Bug #2: persistent Cursed icon at y=45%..49% over Ormond snow with NO toast must not spam OCR"
    );

    // Bug #3: Stacked Patch 10.3 Cursed + Broken directly adjacent (10px gap) over bright Eyrie
    // sky/fog (luma ~174) must still detect Cursed despite Broken darkening the bottom border!
    let eyrie_stacked = to_bgra(&composite_icons(
        [174.0, 174.0, 174.0],
        &[(488, 536, 478, 526), (546, 594, 478, 526)],
    ));
    assert!(
        det.visible(&eyrie_stacked, 100),
        "Bug #3: Patch 10.3 Cursed stacked right above Broken over luma-174 Eyrie sky must detect"
    );

    // Bug #7: Single 220ms Unavailable HUD jitter + remote teammate Hex update must NOT wipe
    // local cleanse `missing` progress (while sustained >1500ms Unavailable still resets it)!
    {
        let mut tr = HexTracker::default();
        let t0 = Instant::now();
        let ruin = vec![vec![
            crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
            crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
        ]];
        assert!(tr.observe_positioned(t0, HexSignal::Present, Some(&ruin)));
        for i in 1..=7u64 {
            assert!(!tr.observe_positioned(
                t0 + Duration::from_millis(i * 420),
                HexSignal::AbsentWithHud,
                Some(&[]),
            ));
        }
        // 1-frame Unavailable jitter + remote Plaything must NOT reset the 2.94s cleanse progress!
        assert!(!tr.observe_positioned(
            t0 + Duration::from_millis(3160),
            HexSignal::Unavailable,
            None,
        ));
        assert!(tr.apply_remote_hex_state_from("bob", true, &["Plaything".into()]));
        assert!(
            tr.observe_positioned(
                t0 + Duration::from_millis(3450),
                HexSignal::AbsentWithHud,
                Some(&[]),
            ),
            "Bug #7: 1-frame Unavailable jitter + remote Hex update must not wipe local cleanse countdown"
        );
        assert!(!tr.is_locally_active(), "local Ruin should have cleansed cleanly");
        assert_eq!(tr.names_snapshot(), vec!["Plaything".to_string()]);

        // Sustained >1500ms Unavailable (e.g. Esc menu) must still reset `missing` cleanly!
        let mut tr2 = HexTracker::default();
        assert!(tr2.observe_positioned(t0, HexSignal::Present, Some(&ruin)));
        for i in 1..=7u64 {
            assert!(!tr2.observe_positioned(
                t0 + Duration::from_millis(i * 420),
                HexSignal::AbsentWithHud,
                Some(&[]),
            ));
        }
        assert!(!tr2.observe_positioned(
            t0 + Duration::from_millis(4000),
            HexSignal::Unavailable,
            None,
        ));
        assert!(
            !tr2.observe_positioned(
                t0 + Duration::from_millis(4700),
                HexSignal::AbsentWithHud,
                Some(&[]),
            ),
            "Bug #7 guard: >1500ms Unavailable gap must still reset cleanse streak"
        );
        assert!(tr2.is_locally_active());
    }

    // Bug #8: 2-digit score event `"КАРА +50"`, Killer-only `"UNDETECTABLE"` / `"НЕЗАМЕТНОСТЬ"`,
    // and non-Hex `"RUINS"` (distance-1 to DE `"ruine"`) must all be rejected!
    assert_eq!(parse_reveal("ЗАБЫВЧИВОСТЬ", Some("КАРА +50")), None);
    assert!(!is_hex_status_header("UNDETECTABLE"));
    assert!(!is_hex_status_header("НЕЗАМЕТНОСТЬ"));
    assert_eq!(known_title("RUINS"), None);
}

#[test]
fn all_twenty_three_hex_perks_roundtrip_canonical_hex_name() {
    assert_eq!(HEX_PERKS_MULTI.len(), 23);
    for &(en, ru, _) in HEX_PERKS_MULTI {
        let stored = canonical_stored(en);
        assert_eq!(
            super::canonical_hex_name(stored),
            Some(stored),
            "SWF canonical_hex_name failed round-trip for stored '{stored}'"
        );
        assert_eq!(
            super::canonical_hex_name(en),
            Some(stored),
            "SWF canonical_hex_name failed EN lookup for '{en}'"
        );
        assert_eq!(
            super::canonical_hex_name(ru),
            Some(stored),
            "SWF canonical_hex_name failed RU lookup for '{ru}'"
        );
    }
}
