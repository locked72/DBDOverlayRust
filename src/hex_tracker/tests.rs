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
