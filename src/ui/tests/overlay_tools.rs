use super::super::*;
use super::quiet_graphite::{
    composite_pixmap_over_rgba, make_midwich_scene, make_test_app, EguiSoftwareRaster,
};
use crate::config::{
    builtin_world_record, is_individual_killer, ObsCaptureMode, StreakCycleMode, StreakMode,
    ALL_KILLERS_ROSTER_LEN, COPYCAT_WORLD_RECORD, KILLER_WORLD_RECORDS,
    SURVIVOR_ESCAPE_WORLD_RECORD,
};
use crate::input::{format_key_combo, vk_to_name, HotkeyPoller, KeyCombo};
use crate::map_overlay::render_map_overlay;
use crate::onevone::{ChaseRound, OneVOneLogic, PALETTE};
use crate::overlay::OverlayId;
use crate::small_overlays::{
    decode_crosshair_preset, encode_crosshair_preset, render_streak_overlay, OT_STREAK_THEMES,
    POPULAR_CHARACTERS,
};
use crate::ui::ot_shell::{is_ot_help_modal_open, set_ot_help_modal_open};
use crate::ui::pages::{capture_hotkey_input, resolve_dbd_config_folder};

#[test]
fn overlay_tools_config_serde_and_legacy_compatibility() {
    // 1. Roundtrip OverlayTools theme + all Wave 1 config fields
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        obs_capture_mode: ObsCaptureMode::WindowCapture,
        map_transparent_style: true,
        map_custom_dir: r"C:\Callouts\Custom".into(),
        ot_timer_theme: 4,
        timer_name_bg: 2,
        timer_sub60_compact: true,
        timer_show_history: true,
        ot_streak_theme: 5,
        streak_mode: StreakMode::AllKillers,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        all_killers_completed: vec![
            "The Nurse (Медсестра)".into(),
            "The Blight (Мор)".into(),
        ],
        all_killers_best: 19,
        all_killers_runs: 4,
        cross_hold_mode: true,
        accent_index: 22,
        ..Config::default()
    };
    cfg.fix();

    let json = serde_json::to_string(&cfg).expect("serialize OverlayTools config");
    assert!(
        json.contains("\"overlay_tools\""),
        "UiTheme::OverlayTools must serialize as overlay_tools"
    );
    assert!(
        json.contains("\"window_capture\""),
        "ObsCaptureMode::WindowCapture must serialize as window_capture"
    );
    assert!(
        json.contains("\"all_killers\""),
        "StreakMode::AllKillers must serialize as all_killers"
    );
    assert!(
        json.contains("\"highest_first\""),
        "StreakCycleMode::HighestFirst must serialize as highest_first"
    );

    let mut back: Config = serde_json::from_str(&json).expect("deserialize OverlayTools config");
    back.fix();
    assert_eq!(back.ui_theme, UiTheme::OverlayTools);
    assert_eq!(back.obs_capture_mode, ObsCaptureMode::WindowCapture);
    assert!(back.map_transparent_style);
    assert_eq!(back.map_custom_dir, r"C:\Callouts\Custom");
    assert_eq!(back.ot_timer_theme, 4);
    assert_eq!(back.timer_name_bg, 2);
    assert!(back.timer_sub60_compact);
    assert!(back.timer_show_history);
    assert_eq!(back.ot_streak_theme, 5);
    assert_eq!(back.streak_mode, StreakMode::AllKillers);
    assert_eq!(back.streak_cycle_mode, StreakCycleMode::HighestFirst);
    assert_eq!(back.all_killers_completed.len(), 2);
    assert_eq!(back.all_killers_best, 19);
    assert_eq!(back.all_killers_runs, 4);
    assert!(back.cross_hold_mode);
    assert_eq!(back.accent_index, 22);

    // 2. Unknown enum strings & legacy JSON without Wave 1 fields must degrade safely
    let legacy = r#"{
        "ui_theme": "unknown_future_theme",
        "obs_capture_mode": "future_mode",
        "streak_mode": "future_streak",
        "streak_cycle_mode": "future_cycle",
        "ot_timer_theme": 999,
        "ot_streak_theme": -4,
        "timer_name_bg": 12,
        "accent_index": 999
    }"#;
    let mut parsed: Config = serde_json::from_str(legacy).expect("legacy config deserialize");
    parsed.fix();
    assert_eq!(parsed.ui_theme, UiTheme::Graphite);
    assert_eq!(parsed.obs_capture_mode, ObsCaptureMode::Standard);
    assert_eq!(parsed.streak_mode, StreakMode::Standard);
    assert_eq!(parsed.streak_cycle_mode, StreakCycleMode::Off);
    assert_eq!(parsed.ot_timer_theme, (OT_TIMER_THEMES.len() - 1) as i32);
    assert_eq!(parsed.ot_streak_theme, 0);
    assert_eq!(parsed.timer_name_bg, 2);
    assert_eq!(
        parsed.accent_index,
        PALETTE.len() - 1,
        "out-of-range accent_index clamps cleanly to last swatch"
    );
    assert!(
        parsed.hotkeys.contains_key("s_screenshot"),
        "s_screenshot default hotkey must auto-populate"
    );
}

#[test]
fn onevone_manual_score_offset_sub60_format_and_28_swatch_palette() {
    // 1. 2x14 (28-swatch) palette invariants & i18n coverage
    assert_eq!(
        PALETTE.len(),
        28,
        "OverlayTools glossy palette must have exactly 2x14 = 28 swatches"
    );
    assert!(PALETTE[22].rainbow, "Row 2 Col 9 (index 22) must be Pride Rainbow");
    assert_eq!(crate::i18n::accent_name(22, UiLang::En), "Pride Rainbow");
    for i in 0..PALETTE.len() {
        let ru = crate::i18n::accent_name(i, UiLang::Ru);
        let en = crate::i18n::accent_name(i, UiLang::En);
        assert!(!ru.is_empty() && !en.is_empty(), "swatch {i} must have non-empty RU/EN names");
    }

    // 2. <60s SS.CC compact formatting & edge cases
    assert_eq!(OneVOneLogic::format_time_compact(0.0, true, true), "00.00");
    assert_eq!(OneVOneLogic::format_time_compact(4.05, true, true), "04.05");
    assert_eq!(OneVOneLogic::format_time_compact(45.12, true, true), "45.12");
    assert_eq!(OneVOneLogic::format_time_compact(59.99, true, true), "59.99");
    assert_eq!(OneVOneLogic::format_time_compact(60.0, true, true), "1:00.00");
    assert_eq!(OneVOneLogic::format_time_compact(72.45, true, true), "1:12.45");
    assert_eq!(OneVOneLogic::format_time_compact(45.12, true, false), "0:45.12");
    assert_eq!(OneVOneLogic::format_time_compact(45.12, false, true), "45");
    assert_eq!(OneVOneLogic::format_time_compact(45.12, false, false), "0:45");
    assert_eq!(OneVOneLogic::format_time_compact(-3.5, true, true), "00.00");
    assert_eq!(OneVOneLogic::format_time_compact(f64::NAN, true, true), "00.00");
    assert_eq!(OneVOneLogic::format_time_compact(f64::INFINITY, true, true), "00.00");

    // 3. Manual score offset preserved across rescore() and floored at 0
    let mut logic = OneVOneLogic::new();
    logic.adjust_score(0, 1);
    logic.adjust_score(0, 1);
    assert_eq!(logic.score, [2, 0]);
    logic.adjust_score(1, -5);
    assert_eq!(logic.score, [2, 0], "score must never go negative");
    logic.adjust_score(1, 1);
    assert_eq!(logic.score, [2, 1]);

    // Completing a round where P1 outlasts P2 adds +1 on top of manual offset [2, 1] -> [3, 1]
    logic.rounds.push(ChaseRound {
        survivor: 0,
        seconds: 35.0,
    });
    logic.rounds.push(ChaseRound {
        survivor: 1,
        seconds: 20.0,
    });
    logic.rescore(10);
    assert_eq!(logic.score, [3, 1], "rescore() must preserve manual score offsets");

    logic.reset_scores();
    assert_eq!(logic.score, [0, 0]);
    assert!(logic.rounds.is_empty());
}

#[test]
fn streaks_world_records_per_killer_all_killers_copycat_and_cycle() {
    // 1. All 45 individual Killers in POPULAR_CHARACTERS must exist in KILLER_WORLD_RECORDS
    let roster_killers: Vec<&str> = POPULAR_CHARACTERS
        .iter()
        .copied()
        .filter(|name| is_individual_killer(name))
        .collect();
    assert_eq!(roster_killers.len(), ALL_KILLERS_ROSTER_LEN);
    assert_eq!(KILLER_WORLD_RECORDS.len(), ALL_KILLERS_ROSTER_LEN);
    let mut positive_wrs = 0usize;
    for &killer in &roster_killers {
        let wr = builtin_world_record(killer, StreakMode::Standard);
        assert!(wr >= 0, "killer {killer:?} must not have a negative world record");
        if wr > 0 {
            positive_wrs += 1;
        }
    }
    assert!(
        positive_wrs >= 42,
        "all 42+ released DBD Killers must have positive built-in world records (got {positive_wrs})"
    );
    assert!(SURVIVOR_ESCAPE_WORLD_RECORD > 0);
    assert!(COPYCAT_WORLD_RECORD > 0);
    assert_eq!(
        builtin_world_record("Surv: Meg Thomas (Мэг)", StreakMode::Standard),
        SURVIVOR_ESCAPE_WORLD_RECORD
    );
    assert_eq!(
        builtin_world_record("The Nurse (Медсестра)", StreakMode::Copycat),
        COPYCAT_WORLD_RECORD
    );

    // 2. Per-killer saved streak & PB restoration in OverlayTools theme
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };
    cfg.select_streak_character("The Nurse (Медсестра)");
    cfg.streak_current = 7;
    cfg.streak_best = 12;
    cfg.sync_active_character_record();

    cfg.select_streak_character("The Blight (Мор)");
    assert_eq!(cfg.streak_current, 0, "fresh killer starts at 0");
    assert_eq!(
        cfg.streak_world_record,
        builtin_world_record("The Blight (Мор)", StreakMode::Standard)
    );
    cfg.streak_current = 3;
    cfg.streak_best = 5;

    cfg.select_streak_character("The Nurse (Медсестра)");
    assert_eq!(cfg.streak_current, 7, "returning to Nurse must restore saved current streak");
    assert_eq!(cfg.streak_best, 12, "returning to Nurse must restore saved PB");

    // 3. Cycle after +1: HighestFirst picks Blight (highest saved other killer)
    cfg.streak_cycle_mode = StreakCycleMode::HighestFirst;
    let cycled = cfg.streak_win_and_cycle();
    assert!(cycled, "HighestFirst must rotate after +1 Win");
    assert_eq!(cfg.streak_character, "The Blight (Мор)");
    assert_eq!(
        cfg.streak_by_character.get("The Nurse (Медсестра)").unwrap().current,
        8
    );

    // 4. Cycle after +1: RosterOrder advances cleanly through the 45-killer roster and wraps
    let last_killer = *roster_killers.last().unwrap();
    cfg.select_streak_character(last_killer);
    cfg.streak_cycle_mode = StreakCycleMode::RosterOrder;
    assert!(cfg.streak_win_and_cycle());
    assert_eq!(
        cfg.streak_character, roster_killers[0],
        "RosterOrder must wrap from last killer to first"
    );

    // 5. All-Killers mode (X/45, %, runs) + loss resets progress while keeping best
    cfg.set_streak_mode(StreakMode::AllKillers);
    assert_eq!(cfg.streak_mode, StreakMode::AllKillers);
    assert_eq!(cfg.streak_world_record, ALL_KILLERS_ROSTER_LEN as i32);
    assert_eq!(cfg.all_killers_percent(), 0);
    for _ in 0..12 {
        cfg.streak_win_and_cycle();
    }
    assert_eq!(cfg.all_killers_completed.len(), 12);
    assert_eq!(cfg.all_killers_best, 12);
    assert_eq!(cfg.all_killers_percent(), 27);
    let prev_runs = cfg.all_killers_runs;
    cfg.streak_loss();
    assert!(cfg.all_killers_completed.is_empty());
    assert_eq!(cfg.all_killers_best, 12);
    assert_eq!(cfg.all_killers_runs, prev_runs + 1);

    // 6. Copycat mode loads COPYCAT_WORLD_RECORD
    cfg.set_streak_mode(StreakMode::Copycat);
    assert_eq!(cfg.streak_world_record, COPYCAT_WORLD_RECORD);

    // 7. Reset All Killers clears per-killer records & progress
    cfg.reset_all_killer_streaks();
    assert!(cfg.streak_by_character.is_empty());
    assert!(cfg.all_killers_completed.is_empty());
}

#[test]
fn crosshair_preset_codes_mouse_hotkeys_obs_titles_and_dbd_folder() {
    // 1. Crosshair preset encode/decode roundtrip across all styles (0..=5)
    for style in 0..=5 {
        let mut src = Config::default();
        src.cross_style = style;
        src.cross_size = 18;
        src.cross_thickness = 3;
        src.cross_gap = 5;
        src.cross_color = [255, 64, 168, 220];
        src.cross_outline = style % 2 == 0;
        src.cross_center_dot = style % 3 == 0;

        let code = encode_crosshair_preset(&src);
        assert!(
            code.starts_with("DBDCH1-"),
            "preset code must carry version prefix: {code}"
        );

        let mut dst = Config::default();
        decode_crosshair_preset(&code, &mut dst).expect("valid preset code must decode");
        assert_eq!(dst.cross_style, src.cross_style);
        assert_eq!(dst.cross_size, src.cross_size);
        assert_eq!(dst.cross_thickness, src.cross_thickness);
        assert_eq!(dst.cross_gap, src.cross_gap);
        assert_eq!(dst.cross_color, src.cross_color);
        assert_eq!(dst.cross_outline, src.cross_outline);
        assert_eq!(dst.cross_center_dot, src.cross_center_dot);
    }

    // Malformed codes must fail cleanly without mutating config
    let mut untouched = Config::default();
    let orig_size = untouched.cross_size;
    for bad in [
        "",
        "INVALID",
        "DBDCH2-0-10-2-3-1-0-FFFFFFFF",
        "DBDCH1-99-10-2-3-1-0-FFFFFFFF",
        "DBDCH1-0-10-2-3-1-0-ZZZZZZZZ",
        "DBDCH1-0-10-2",
    ] {
        assert!(
            decode_crosshair_preset(bad, &mut untouched).is_err(),
            "malformed crosshair preset {bad:?} must return Err"
        );
    }
    assert_eq!(untouched.cross_size, orig_size);

    // 2. Mouse hotkeys (MButton / Mouse4 / Mouse5) & click-to-record egui capture
    assert_eq!(KeyCombo::parse("MButton").unwrap().vk, 0x04);
    assert_eq!(KeyCombo::parse("Mouse3").unwrap().vk, 0x04);
    assert_eq!(KeyCombo::parse("Mouse4").unwrap().vk, 0x05);
    assert_eq!(KeyCombo::parse("XButton1").unwrap().vk, 0x05);
    assert_eq!(KeyCombo::parse("Mouse5").unwrap().vk, 0x06);
    assert!(KeyCombo::parse("Ctrl+Mouse4").unwrap().ctrl);
    assert!(KeyCombo::parse("Alt+Shift+MButton").unwrap().alt);
    assert_eq!(vk_to_name(0x04), Some("MButton".to_string()));
    assert_eq!(vk_to_name(0x05), Some("Mouse4".to_string()));
    assert_eq!(vk_to_name(0x06), Some("Mouse5".to_string()));
    assert_eq!(
        format_key_combo(true, false, false, 0x05),
        Some("Ctrl+Mouse4".to_string())
    );

    let ctx = egui::Context::default();
    let mut captured_mouse = None;
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(10.0, 10.0),
                button: egui::PointerButton::Extra1,
                pressed: true,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        },
        |ctx| {
            captured_mouse = capture_hotkey_input(ctx);
        },
    );
    assert_eq!(captured_mouse.as_deref(), Some("Ctrl+Mouse4"));

    let mut captured_key = None;
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F8,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
            ..Default::default()
        },
        |ctx| {
            captured_key = capture_hotkey_input(ctx);
        },
    );
    assert_eq!(captured_key.as_deref(), Some("Alt+F8"));

    let poller = HotkeyPoller::new();
    assert!(!poller.is_binding_held("nonexistent_binding"));

    // 3. 3-way OBS per-overlay HWND window titles must all be unique & branded DBDOverlaySuite
    let mut titles = std::collections::HashSet::new();
    for id in [
        OverlayId::Timer,
        OverlayId::ChaseTimer,
        OverlayId::HexTracker,
        OverlayId::Map,
        OverlayId::Ds,
        OverlayId::TeammatePerks,
        OverlayId::Streak,
        OverlayId::Crosshair,
        OverlayId::BloodwebPreview,
        OverlayId::SwfParty,
    ] {
        let t = id.window_title();
        assert!(
            t.starts_with("DBDOverlaySuite - "),
            "unexpected OBS window title: {t}"
        );
        assert!(titles.insert(t), "duplicate OBS window title: {t}");
    }

    // 4. DBD config folder helper resolves WindowsClient/WindowsNoEditor/Config when LOCALAPPDATA exists
    if std::env::var_os("LOCALAPPDATA").is_some() {
        let dir = resolve_dbd_config_folder().expect("LOCALAPPDATA should resolve DBD config folder");
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        assert!(
            matches!(name, "WindowsClient" | "EGS" | "WinGDK" | "WindowsNoEditor" | "Config"),
            "unexpected DBD config folder leaf: {name}"
        );
    }
}

#[test]
fn map_transparent_cutout_and_local_custom_folder_import() {
    // 1. Original vs Transparent cutout must strip outer backdrop while keeping interior callouts
    let picture = crate::map_overlay::decode_map(include_bytes!(
        "../../../tests/fixtures/map-ocr/hens-midwich.webp"
    ))
    .expect("decode Midwich fixture");
    let loaded_midwich = LoadedMapImage {
        file_path: "hens/midwich.webp".into(),
        md5: Some("fixture".into()),
        creator: "Hens333".into(),
        title: "Midwich Elementary School".into(),
        picture,
    };
    let mut cfg_orig = Config {
        ui_theme: UiTheme::OverlayTools,
        map_transparent_style: false,
        ..Config::default()
    };
    cfg_orig.map.scale = 100;
    let mut cfg_trans = cfg_orig.clone();
    cfg_trans.map_transparent_style = true;

    let (orig_pm, _, _) = render_map_overlay(&cfg_orig, Some(&loaded_midwich), None, 0);
    let (trans_pm, _, _) = render_map_overlay(&cfg_trans, Some(&loaded_midwich), None, 0);

    let count_transparent = |pm: &tiny_skia::Pixmap| -> usize {
        pm.data().chunks_exact(4).filter(|px| px[3] < 24).count()
    };
    let count_opaque = |pm: &tiny_skia::Pixmap| -> usize {
        pm.data().chunks_exact(4).filter(|px| px[3] > 200).count()
    };
    let orig_clear = count_transparent(&orig_pm);
    let trans_clear = count_transparent(&trans_pm);
    let trans_solid = count_opaque(&trans_pm);
    assert!(
        trans_clear > orig_clear + 2000,
        "Transparent cutout must remove outer map backdrop (orig_clear={orig_clear}, trans_clear={trans_clear})"
    );
    assert!(
        trans_solid > 4000,
        "Transparent cutout must keep opaque interior callout tiles/text (trans_solid={trans_solid})"
    );

    // Save side-by-side comparison PNG for visual inspection
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/overlay-tools");
    let _ = std::fs::create_dir_all(&qa_dir);
    let comp_w = orig_pm.width() + trans_pm.width() + 48;
    let comp_h = orig_pm.height().max(trans_pm.height()) + 32;
    let mut scene = make_midwich_scene(comp_w, comp_h);
    composite_pixmap_over_rgba(&mut scene, &orig_pm, 16, 16);
    composite_pixmap_over_rgba(&mut scene, &trans_pm, orig_pm.width() as i32 + 32, 16);
    scene
        .save(qa_dir.join("map_original_vs_transparent.png"))
        .expect("save map comparison PNG");

    // 2. Local custom callout folder import + offline load + index preservation + clear
    let tmp = tempfile::tempdir().expect("temp dir");
    let img_a = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 210, 255]));
    let img_b = image::RgbaImage::from_pixel(48, 48, image::Rgba([180, 60, 140, 255]));
    img_a
        .save(tmp.path().join("My_Shack_Callout.png"))
        .expect("save png a");
    img_b
        .save(tmp.path().join("Main_Building.png"))
        .expect("save png b");
    std::fs::write(tmp.path().join("readme.txt"), "ignore me").expect("write txt");

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut catalog = MapCatalog::load(&root);
    let added = catalog.load_custom_folder(tmp.path());
    assert_eq!(
        added,
        Ok(2),
        "must import exactly the 2 valid image files and ignore readme.txt"
    );
    let custom_entries: Vec<_> = catalog
        .entries
        .iter()
        .filter(|m| m.creator == "Custom")
        .cloned()
        .collect();
    assert_eq!(custom_entries.len(), 2);

    // Must load directly from local disk without network
    let (loaded, _md5) = MapCatalog::download_or_cached_map(&custom_entries[0])
        .expect("custom local map must decode directly from disk");
    let frame0 = loaded.frame(0);
    assert!(frame0.width() >= 48 && frame0.height() >= 48);

    // Must survive remote index refresh
    let _ = catalog.apply_images_index_json("[]");
    assert_eq!(
        catalog.entries.iter().filter(|m| m.creator == "Custom").count(),
        2,
        "remote index refresh must preserve local custom callouts"
    );

    catalog.clear_custom_folder();
    assert_eq!(catalog.entries.iter().filter(|m| m.creator == "Custom").count(), 0);
}

#[test]
fn overlay_tools_desktop_ui_and_all_overlays_pixel_qa() {
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/overlay-tools");
    let _ = std::fs::create_dir_all(&qa_dir);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // ── Part A: Render ALL 7 OverlayTools 1v1 Timer themes (+ Pride Rainbow w/ Round History) ──
    let sample_duel = OneVOneLogic::sample_preview_duel(45.12, 30.46, [2, 1]);
    let mut timer_pms: Vec<(String, tiny_skia::Pixmap)> = Vec::new();
    for (idx, &(_ru, en)) in OT_TIMER_THEMES.iter().enumerate() {
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ot_timer_theme: idx as i32,
            timer_sub60_compact: true,
            timer_show_history: idx == 0,
            accent_index: 6, // Glossy violet/pink accent
            ..Config::default()
        };
        cfg.timer.scale = 100;
        let pm = render_timer_overlay(&cfg, &sample_duel);
        assert!(
            pm.width() > 60 && pm.height() > 24,
            "timer theme {en} must render non-empty"
        );
        timer_pms.push((en.to_string(), pm));
    }
    // 8th tile: Pride Rainbow (Row 2 Col 9 = index 22) + White Name Background + Round History
    {
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ot_timer_theme: 0,
            timer_name_bg: 2,
            timer_sub60_compact: true,
            timer_show_history: true,
            accent_index: 22,
            ..Config::default()
        };
        cfg.timer.scale = 100;
        let pm = render_timer_overlay(&cfg, &sample_duel);
        timer_pms.push(("Pride + History".into(), pm));
    }
    // Composite all 8 timer renders into a clean 2x4 Amethyst (#160D24) QA sheet
    {
        let cell_w = 560u32;
        let cell_h = 220u32;
        let mut sheet =
            image::RgbaImage::from_pixel(cell_w * 2, cell_h * 4, image::Rgba([22, 13, 36, 255]));
        for (i, (_, pm)) in timer_pms.iter().enumerate() {
            let col = (i % 2) as i32;
            let row = (i / 2) as i32;
            let ox = col * cell_w as i32 + ((cell_w as i32 - pm.width() as i32) / 2).max(8);
            let oy = row * cell_h as i32 + ((cell_h as i32 - pm.height() as i32) / 2).max(8);
            composite_pixmap_over_rgba(&mut sheet, pm, ox, oy);
        }
        sheet
            .save(qa_dir.join("all_7_timers_sheet.png"))
            .expect("save all_7_timers_sheet.png");
    }

    // ── Part B: Render ALL 7 OverlayTools Streak themes (+ All-Killers Split Monolith) ──
    let mut streak_cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        streak_character: "The Nurse (Медсестра)".into(),
        streak_current: 42,
        streak_best: 57,
        streak_world_record: 1947,
        accent_index: 1, // Warm crimson/coral
        ..Config::default()
    };
    streak_cfg.streak.scale = 100;
    let portrait = crate::small_overlays::resolve_portrait_path(&root, &streak_cfg)
        .and_then(|p| image::open(p).ok())
        .map(|im| StreakPortrait::new(im.into_rgba8()));
    let mut streak_pms: Vec<tiny_skia::Pixmap> = Vec::new();
    for idx in 0..OT_STREAK_THEMES.len() {
        let mut c = streak_cfg.clone();
        c.ot_streak_theme = idx as i32;
        let (pm, _, _) = render_streak_overlay(&c, portrait.as_ref(), None);
        assert!(
            pm.width() > 60 && pm.height() > 24,
            "streak theme {idx} must render non-empty"
        );
        streak_pms.push(pm);
    }
    // 8th tile: All-Killers 12/45 (27%) in Split Monolith with Pride Rainbow accent
    {
        let mut c = streak_cfg.clone();
        c.ot_streak_theme = 5;
        c.streak_mode = StreakMode::AllKillers;
        c.all_killers_completed = POPULAR_CHARACTERS
            .iter()
            .copied()
            .filter(|n| is_individual_killer(n))
            .take(12)
            .map(str::to_owned)
            .collect();
        c.all_killers_best = 19;
        c.all_killers_runs = 4;
        c.accent_index = 22;
        let (pm, _, _) = render_streak_overlay(&c, portrait.as_ref(), None);
        streak_pms.push(pm);
    }
    {
        let cell_w = 520u32;
        let cell_h = 180u32;
        let mut sheet =
            image::RgbaImage::from_pixel(cell_w * 2, cell_h * 4, image::Rgba([22, 13, 36, 255]));
        for (i, pm) in streak_pms.iter().enumerate() {
            let col = (i % 2) as i32;
            let row = (i / 2) as i32;
            let ox = col * cell_w as i32 + ((cell_w as i32 - pm.width() as i32) / 2).max(8);
            let oy = row * cell_h as i32 + ((cell_h as i32 - pm.height() as i32) / 2).max(8);
            composite_pixmap_over_rgba(&mut sheet, pm, ox, oy);
        }
        sheet
            .save(qa_dir.join("all_7_streaks_sheet.png"))
            .expect("save all_7_streaks_sheet.png");
    }

    // ── Part C: Headless EguiSoftwareRaster desktop UI screenshots (860px & 1200px, EN & RU) ──
    let ctx = egui::Context::default();
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        ot_timer_theme: 0,
        timer_sub60_compact: true,
        timer_show_history: true,
        ot_streak_theme: 0,
        streak_character: "The Nurse (Медсестра)".into(),
        streak_current: 42,
        streak_best: 57,
        streak_world_record: 1947,
        map_transparent_style: true,
        obs_capture_mode: ObsCaptureMode::WindowCapture,
        accent_index: 6,
        ..Config::default()
    };
    cfg.timer.enabled = true;
    cfg.streak.enabled = true;
    cfg.map.enabled = true;
    cfg.ds.enabled = true;
    cfg.fix();

    let mut app = make_test_app(cfg, Tab::Timer1v1);
    let mut frame = eframe::Frame::_new_kittest();
    let mut raster = EguiSoftwareRaster::new();
    let mut sim_time = 0.0_f64;

    let mut render_shot = |app: &mut DbdSuiteApp,
                           raster: &mut EguiSoftwareRaster,
                           size: egui::Vec2,
                           save_name: &str|
     -> (egui::FullOutput, image::RgbaImage) {
        let mut out = egui::FullOutput::default();
        for _ in 0..8 {
            sim_time += 0.04;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(sim_time),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            out = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
            raster.apply_textures(&out.textures_delta);
        }
        let prims = ctx.tessellate(out.shapes.clone(), 1.0);
        let img = raster.render_primitives(size.x as u32, size.y as u32, [6, 6, 6], &prims);
        img.save(qa_dir.join(save_name))
            .expect("save OverlayTools UI PNG");
        (out, img)
    };

    // 1. 1200x780 EN — 1v1 Timer (main screen matching v2 reference!)
    app.tab = Tab::Timer1v1;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    let (out_1200_timer, img_1200_timer) = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 780.0),
        "ui_1200_en_timer.png",
    );
    assert_eq!(current_theme(&ctx), UiTheme::OverlayTools);

    // Pixel assertions: #121212 topbar, #34C759 green switches, #7C4DDB/#AB8DFF AUTO violet badges, #FB7AB8->#5FADFF gradient
    let mut topbar_12 = 0usize;
    let mut green_switches = 0usize;
    let mut violet_auto = 0usize;
    let mut pink_grad = 0usize;
    let mut blue_grad = 0usize;
    for (x, y, px) in img_1200_timer.enumerate_pixels() {
        let [r, g, b, _] = px.0;
        if y < 48 && r.abs_diff(18) <= 3 && g.abs_diff(18) <= 3 && b.abs_diff(18) <= 3 {
            topbar_12 += 1;
        }
        if x < 245 && g > 175 && r < 90 && b < 120 {
            green_switches += 1;
        }
        if b > 190 && r > 110 && r < 185 && g < 160 && b > r {
            violet_auto += 1;
        }
        if y < 140 && r > 215 && b > 145 && g < 145 {
            pink_grad += 1;
        }
        if y < 140 && b > 215 && g > 145 && r < 140 {
            blue_grad += 1;
        }
    }
    assert!(
        topbar_12 > 5000,
        "OverlayTools topbar must render #121212 (got {topbar_12})"
    );
    assert!(
        green_switches > 150,
        "Sidebar live toggles must render #34C759 green switches (got {green_switches})"
    );
    assert!(
        violet_auto > 30,
        "CV-automated modules must render violet AUTO badges (got {violet_auto})"
    );
    assert!(
        pink_grad > 20 && blue_grad > 20,
        "Header/Hero gradient must span pink->blue (pink={pink_grad}, blue={blue_grad})"
    );

    let labels_timer: Vec<&str> = out_1200_timer
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels_timer.iter().any(|l| l.contains("PLAYERS & SCORE")));
    assert!(labels_timer.iter().any(|l| l.contains("Overlay not showing?")));

    // 1b. Tall 1200x1180 EN — 1v1 Timer full Appearance card + 2x14 Glossy Swatch Grid
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 1180.0),
        "ui_1200_en_timer_full.png",
    );

    // 2. 1200x780 RU — 1v1 Timer with CONFIGURE expanded (immediately visible below Hero!)
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ot_1v1_configure_open"), true));
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 780.0),
        "ui_1200_ru_timer_cfg.png",
    );
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ot_1v1_configure_open"), false));

    // 3. 860x620 EN — 1v1 Timer (narrow viewport check)
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(860.0, 620.0),
        "ui_860_en_timer.png",
    );

    // 4. 1200x1380 EN — Streaks & Crosshair (full page: 7 themes, All-Killers, Cycle, Screenshot, Crosshair Hold + Preset Code)
    app.tab = Tab::StreakCrosshair;
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 1380.0),
        "ui_1200_en_streak.png",
    );

    // 5. 1200x780 EN — Map & Callouts
    app.tab = Tab::Map;
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 780.0),
        "ui_1200_en_map.png",
    );

    // 6. 860x620 EN & RU — Settings (verify 4-option theme selector fits at 860px cleanly!)
    app.tab = Tab::Settings;
    let (out_860_en, _) = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(860.0, 620.0),
        "ui_860_en_settings.png",
    );
    let settings_texts_en: Vec<(&str, egui::Rect)> = out_860_en
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((
                t.galley.job.text.as_str(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            _ => None,
        })
        .collect();
    for theme_lbl in ["Google UI", "Liquid Glass", "Quiet Graphite (Beta)", "OverlayTools (Beta)"] {
        let found = settings_texts_en.iter().find(|(t, _)| *t == theme_lbl);
        assert!(
            found.is_some(),
            "4-option theme selector missing {theme_lbl:?} at 860px EN"
        );
        let rect = found.unwrap().1;
        assert!(
            rect.max.x <= 858.0,
            "Theme option {theme_lbl:?} overflowed 860px viewport: max.x={}",
            rect.max.x
        );
    }

    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    let (out_860_ru, _) = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(860.0, 620.0),
        "ui_860_ru_settings.png",
    );
    let settings_texts_ru: Vec<(&str, egui::Rect)> = out_860_ru
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((
                t.galley.job.text.as_str(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            _ => None,
        })
        .collect();
    for theme_lbl in ["Google UI", "Liquid Glass", "Тихий Графит (Beta)", "OverlayTools (Beta)"] {
        let found = settings_texts_ru.iter().find(|(t, _)| *t == theme_lbl);
        assert!(
            found.is_some(),
            "4-option theme selector missing {theme_lbl:?} at 860px RU"
        );
        let rect = found.unwrap().1;
        assert!(
            rect.max.x <= 858.0,
            "Theme option {theme_lbl:?} overflowed 860px RU viewport: max.x={}",
            rect.max.x
        );
    }

    // 7. 1200x780 EN — "Overlay not showing?" troubleshooting modal
    app.tab = Tab::Timer1v1;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    set_ot_help_modal_open(&ctx, true);
    assert!(is_ot_help_modal_open(&ctx));
    let _ = render_shot(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 780.0),
        "ui_1200_en_help_modal.png",
    );
    set_ot_help_modal_open(&ctx, false);

    // 8. Verify all 3 pre-existing themes stay 100% distinct and intact
    for (th, expect_glass, expect_quiet, expect_ot) in [
        (UiTheme::Graphite, false, false, false),
        (UiTheme::LiquidGlass, true, false, false),
        (UiTheme::QuietGraphite, false, true, false),
        (UiTheme::OverlayTools, false, false, true),
    ] {
        let p = theme_palette(th);
        assert_eq!(p.glass, expect_glass, "{th:?} glass mismatch");
        assert_eq!(p.quiet, expect_quiet, "{th:?} quiet mismatch");
        assert_eq!(p.overlay_tools, expect_ot, "{th:?} overlay_tools mismatch");
    }

    app.dirty_cfg = false;
}

#[test]
fn overlay_tools_adversarial_interaction_and_state_regressions() {
    // ── 1. Sidebar inline toggle switch must actually toggle the overlay (not be stolen by card interact!) ──
    let ctx = egui::Context::default();
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        ..Config::default()
    };
    cfg.timer.enabled = true;
    cfg.streak.enabled = false;
    cfg.pablo_hex_tracker = true;
    cfg.chase_timer.enabled = false;
    cfg.fix();

    let mut app = make_test_app(cfg, Tab::Timer1v1);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1200.0, 780.0);
    let mut sim_time = 0.0_f64;

    let mut run_frame = |app: &mut DbdSuiteApp,
                     events: Vec<egui::Event>,
                     sim_time: &mut f64|
     -> egui::FullOutput {
        *sim_time += 0.04;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(*sim_time),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
    };

    // Warm up layout
    let mut last_out = egui::FullOutput::default();
    for _ in 0..4 {
        last_out = run_frame(&mut app, Vec::new(), &mut sim_time);
    }

    // Locate the first sidebar card's "1v1 TIMER" title and click its compact inline switch on the right!
    let timer_title_rect = last_out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "1v1 TIMER" && t.pos.x < 220.0 => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("find 1v1 Timer sidebar title");
    // The 38x21 switch sits right-aligned on the same header row (~x = 186, y = timer_title_rect.center().y)
    let switch_pos = egui::pos2(186.0, timer_title_rect.center().y);
    let _ = run_frame(&mut app, vec![egui::Event::PointerMoved(switch_pos)], &mut sim_time);
    let _ = run_frame(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: switch_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut sim_time,
    );
    let _ = run_frame(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: switch_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut sim_time,
    );
    assert!(
        !app.shared.read_or_recover().cfg.timer.enabled,
        "Clicking the inline #34C759 toggle switch in the OverlayTools sidebar MUST turn 1v1 Timer OFF!"
    );

    // Clicking the WINSTREAK card title (outside its switch) MUST navigate to Tab::StreakCrosshair!
    let streak_title_rect = last_out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "WINSTREAK" && t.pos.x < 220.0 => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find WINSTREAK sidebar card title");
    let card_click = streak_title_rect.center();
    let _ = run_frame(&mut app, vec![egui::Event::PointerMoved(card_click)], &mut sim_time);
    let _ = run_frame(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: card_click,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut sim_time,
    );
    let _ = run_frame(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: card_click,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut sim_time,
    );
    assert_eq!(
        app.tab,
        Tab::StreakCrosshair,
        "Clicking a sidebar module card outside its toggle must switch to that module's tab"
    );

    // ── 2. HighestFirst cycle in Standard mode must visit >2 killers (no Blight<->Nurse ping-pong!) ──
    let mut cyc = Config {
        ui_theme: UiTheme::OverlayTools,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        ..Config::default()
    };
    cyc.select_streak_character("The Blight (Мор)");
    let mut visited = std::collections::HashSet::new();
    visited.insert(cyc.streak_character.clone());
    for _ in 0..5 {
        assert!(cyc.streak_win_and_cycle());
        visited.insert(cyc.streak_character.clone());
    }
    assert!(
        visited.len() >= 5,
        "HighestFirst in Standard mode must advance through distinct killers without 2-killer ping-pong (visited: {visited:?})"
    );

    // ── 3. Per-killer restore when switching Survivor -> Killer or All Killers -> Killer ──
    let mut pk = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };
    pk.select_streak_character("The Nurse (Медсестра)");
    pk.streak_current = 9;
    pk.streak_best = 14;
    pk.sync_active_character_record();
    pk.select_streak_character("The Blight (Мор)");
    pk.streak_current = 4;
    pk.streak_best = 6;
    pk.sync_active_character_record();
    pk.select_streak_character("Surv: Meg Thomas (Мэг)");
    // Directly pick Nurse from Survivor: must restore Nurse (9/14), NOT Blight (4/6)!
    pk.select_streak_character("The Nurse (Медсестра)");
    assert_eq!(
        (pk.streak_current, pk.streak_best),
        (9, 14),
        "switching from Survivor to Nurse must restore Nurse's saved streak record"
    );
    // Switch to Copycat and back: Copycat must NOT inherit Nurse's 9/14!
    pk.set_streak_mode(StreakMode::Copycat);
    assert_eq!(
        pk.streak_current, 0,
        "switching Standard -> Copycat must not pollute Copycat with Nurse's streak"
    );
    pk.streak_win();
    pk.streak_win();
    assert_eq!(pk.streak_current, 2);
    pk.set_streak_mode(StreakMode::Standard);
    assert_eq!(
        (pk.streak_current, pk.streak_best),
        (9, 14),
        "returning Copycat -> Standard must restore Nurse's 9/14"
    );
    pk.set_streak_mode(StreakMode::Copycat);
    assert_eq!(
        pk.streak_current, 2,
        "returning to Copycat must preserve Copycat's own streak"
    );

    // ── 4. Status localization for scoreboard screenshots and DBD config folder errors ──
    for ru in [
        "Скриншот сохранён: scoreboard_TheNurse_42_12345.png",
        "Не удалось захватить кадр для скриншота",
        "Папка не найдена: C:\\Users\\Test\\WindowsClient",
        "Переменная LOCALAPPDATA не определена",
    ] {
        let en = crate::i18n::localize_status(ru, UiLang::En);
        assert!(
            !en.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
            "Cyrillic leaked into EN status for {ru:?} -> {en:?}"
        );
    }

    // ── 5. Sidebar PABLO & HEX inline switch turns OFF both Chase Timer AND Hex Tracker ──
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.chase_timer.enabled = false;
        s.cfg.pablo_hex_tracker = true;
    }
    let mut pablo_out = egui::FullOutput::default();
    for _ in 0..3 {
        pablo_out = run_frame(&mut app, Vec::new(), &mut sim_time);
    }
    // Find the PABLO & HEX card title, then click its compact inline toggle switch on the same row
    let pablo_title_rect = pablo_out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "PABLO & HEX" && t.pos.x < 220.0 => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next();
    if let Some(pr) = pablo_title_rect {
        {
            let sw = egui::pos2(186.0, pr.center().y);
            let _ = run_frame(&mut app, vec![egui::Event::PointerMoved(sw)], &mut sim_time);
            let _ = run_frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: sw,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut sim_time,
            );
            let _ = run_frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: sw,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                &mut sim_time,
            );
            let s = app.shared.read_or_recover();
            assert!(
                !s.cfg.chase_timer.enabled && !s.cfg.pablo_hex_tracker,
                "Toggling PABLO & HEX OFF from sidebar must disable BOTH chase_timer and pablo_hex_tracker"
            );
        }
    }

    // ── 6. OneVOneLogic::clear_auto_score preserves manual offsets & rounds; rounds_signature detects mutations ──
    let mut tlogic = OneVOneLogic::new();
    tlogic.adjust_score(0, 2);
    tlogic.rounds.push(ChaseRound { survivor: 0, seconds: 42.10 });
    tlogic.rounds.push(ChaseRound { survivor: 1, seconds: 31.05 });
    tlogic.rescore(10);
    assert_eq!(tlogic.score, [3, 0]);
    let sig_a = tlogic.rounds_signature();
    tlogic.clear_auto_score();
    assert_eq!(tlogic.score, [2, 0], "clear_auto_score must keep manual +2 offset");
    assert_eq!(tlogic.rounds.len(), 2, "clear_auto_score must preserve round history");
    tlogic.rounds[1].seconds = 55.80;
    assert_ne!(
        tlogic.rounds_signature(),
        sig_a,
        "rounds_signature must change when same-length round contents change"
    );

    // ── 7. Settings click-to-record hotkey: frame 1 schedules repaint AND 'Type' keeps hotkey_just_opened ──
    app.tab = Tab::Settings;
    app.editing_hotkey = Some("edit".into());
    app.hotkey_buf = "Ctrl+Shift+E".into();
    app.hotkey_just_opened = true;
    // Tall viewport so Settings + Hotkeys section all render without scrolling
    let tall_size = egui::vec2(1200.0, 2800.0);
    let mut run_tall = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| -> egui::FullOutput {
        sim_time += 0.04;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, tall_size)),
            time: Some(sim_time),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
    };
    let rec_out = run_tall(&mut app, Vec::new());
    let repaint_delay = rec_out
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map(|v| v.repaint_delay)
        .unwrap_or(Duration::MAX);
    assert!(
        repaint_delay <= Duration::from_millis(50),
        "Click-to-record hotkey frame 1 must keep polling alive for stationary Mouse4/Mouse5 presses (got {repaint_delay:?})"
    );
    // Click "Type" button -> must switch to manual mode AND keep `hotkey_just_opened == true` for focus!
    let type_rect = rec_out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Type" => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find 'Type' manual fallback button in Settings hotkeys");
    let tp = type_rect.center();
    let _ = run_tall(&mut app, vec![egui::Event::PointerMoved(tp)]);
    let _ = run_tall(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: tp,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let _ = run_tall(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: tp,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        app.hotkey_just_opened,
        "Clicking 'Type' must preserve hotkey_just_opened=true so TextEdit receives focus on the next frame"
    );

    // ── 8. Switching Crosshair mode to Hold auto-enables crosshair.enabled ──
    app.editing_hotkey = None;
    app.tab = Tab::StreakCrosshair;
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.crosshair.enabled = false;
        s.cfg.cross_hold_mode = false;
    }
    let mut ch_out = egui::FullOutput::default();
    for _ in 0..3 {
        ch_out = run_tall(&mut app, Vec::new());
    }
    let hold_rect = ch_out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Hold" => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find Crosshair 'Hold' segment");
    let hp = hold_rect.center();
    let _ = run_tall(&mut app, vec![egui::Event::PointerMoved(hp)]);
    let _ = run_tall(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: hp,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let _ = run_tall(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: hp,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    {
        let s = app.shared.read_or_recover();
        assert!(s.cfg.cross_hold_mode, "Hold segment click must enable cross_hold_mode");
        assert!(
            s.cfg.crosshair.enabled,
            "Switching to Crosshair Hold Mode must auto-enable crosshair overlay so holding the key works immediately"
        );
    }

    app.dirty_cfg = false;
}

#[test]
fn wave2_config_serde_event_timers_oni_addons_and_custom_countdowns() {
    use crate::overlay_tools::{
        effective_builtin_duration, format_countdown_digits, render_event_timers_overlay,
        render_single_builtin_preview, BuiltinEventTimerId, EventTimersRuntime,
    };

    // 1. Legacy JSON without `ot_suite` deserializes cleanly to valid defaults
    let mut legacy: Config = serde_json::from_str(r#"{"ui_theme":"overlay_tools"}"#).unwrap();
    legacy.fix();
    assert_eq!(legacy.ui_theme, UiTheme::OverlayTools);
    assert_eq!(legacy.ot_suite.event_timers.oni_down_deduct_sec, 5);
    assert_eq!(legacy.ot_suite.ladder.theme, 3);
    assert_eq!(legacy.ot_suite.spin_wheel.killer_1v1_preset.len(), 12);

    // 2. All 14 built-in Event Timers invariants (11 diamonds, 2 bars, 1 medallion)
    assert_eq!(BuiltinEventTimerId::ALL.len(), 14);
    let mut keys = std::collections::HashSet::new();
    let mut diamonds = 0usize;
    let mut bars = 0usize;
    let mut medallions = 0usize;
    for id in BuiltinEventTimerId::ALL {
        assert!(keys.insert(id.key()), "duplicate builtin key: {}", id.key());
        assert_eq!(BuiltinEventTimerId::from_key(id.key()), Some(id));
        assert!(!id.name_en().is_empty() && !id.name_ru().is_empty());
        assert!(id.default_duration_sec() >= 10);
        if id.is_bar() {
            bars += 1;
        } else if id.is_medallion() {
            medallions += 1;
        } else {
            diamonds += 1;
        }
    }
    assert_eq!((diamonds, bars, medallions), (11, 2, 1));

    // 3. Oni Blood Fury add-on ticks (+6s / +8s / +10s) + live -5s down deduction
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };
    cfg.ot_suite.event_timers.oni_addon_bonus_sec = 0;
    assert_eq!(effective_builtin_duration(&cfg, BuiltinEventTimerId::OniBloodFury), 45);
    cfg.ot_suite.event_timers.oni_addon_bonus_sec = 6;
    assert_eq!(effective_builtin_duration(&cfg, BuiltinEventTimerId::OniBloodFury), 51);
    cfg.ot_suite.event_timers.oni_addon_bonus_sec = 8;
    assert_eq!(effective_builtin_duration(&cfg, BuiltinEventTimerId::OniBloodFury), 53);
    cfg.ot_suite.event_timers.oni_addon_bonus_sec = 10;
    assert_eq!(effective_builtin_duration(&cfg, BuiltinEventTimerId::OniBloodFury), 55);

    let t0 = Instant::now();
    let mut rt = EventTimersRuntime::new();
    assert!(!rt.any_active(t0));
    assert!(
        render_event_timers_overlay(&cfg, &rt, t0, false).is_none(),
        "idle Event Timers must stay hidden when preview=false"
    );
    assert!(
        render_event_timers_overlay(&cfg, &rt, t0, true).is_some(),
        "Event Timers preview must render sample archetypes"
    );

    let oni_dur = effective_builtin_duration(&cfg, BuiltinEventTimerId::OniBloodFury);
    rt.start_builtin(BuiltinEventTimerId::OniBloodFury, oni_dur, t0);
    assert!(rt.deduct_oni_down(5, t0));
    let (rem, tot, _) = rt.remaining_builtin(BuiltinEventTimerId::OniBloodFury, t0).unwrap();
    assert!((tot - 55.0).abs() < 0.01);
    assert!((rem - 50.0).abs() < 0.05, "Oni down deduct must subtract 5s cleanly (got {rem})");

    // 4. Custom countdowns (1s..=3600s), clamping, 40-char end text, and end banner transition
    let long_end = "A".repeat(80);
    let cid = cfg
        .ot_suite
        .event_timers
        .add_custom("Gate Timer".into(), 9999, [95, 173, 255], long_end);
    cfg.fix();
    let c = cfg.ot_suite.event_timers.custom.iter().find(|c| c.id == cid).unwrap().clone();
    assert_eq!(c.duration_sec, 3600, "custom duration must clamp at 3600s (1h)");
    assert_eq!(c.end_text.chars().count(), 40, "end_text must clamp at 40 chars");

    let cid_short = cfg
        .ot_suite
        .event_timers
        .add_custom("Short".into(), 0, [250, 204, 52], "GO NOW!".into());
    let c_short = cfg.ot_suite.event_timers.custom.iter().find(|c| c.id == cid_short).unwrap().clone();
    assert_eq!(c_short.duration_sec, 1, "custom duration must clamp minimum to 1s");

    rt.start_custom(cid_short, c_short.duration_sec, true, t0);
    assert!(rt.custom_state(cid_short, t0).is_some_and(|(_, _, _, done)| !done));
    assert!(
        rt.custom_state(cid_short, t0 + Duration::from_secs(2))
            .is_some_and(|(_, _, _, done)| done),
        "custom countdown must display end_text banner right after reaching 0"
    );
    assert!(
        rt.custom_state(cid_short, t0 + Duration::from_secs(6)).is_none(),
        "custom countdown end_text banner must clear after 4s"
    );

    assert_eq!(format_countdown_digits(3600.0, true), "1:00:00");
    assert_eq!(format_countdown_digits(70.0, true), "1:10");
    assert_eq!(format_countdown_digits(20.0, true), "20");
    assert_eq!(format_countdown_digits(4.3, true), "4.3");

    // 5. Render all 14 single built-in previews cleanly with non-empty opaque pixels
    for id in BuiltinEventTimerId::ALL {
        let pm = render_single_builtin_preview(&cfg, id, 0.62);
        let solid = pm.data().chunks_exact(4).filter(|p| p[3] > 180).count();
        assert!(solid > 500, "builtin timer {id:?} rendered too few opaque pixels ({solid})");
    }

    // 6. Full Wave 2 serde roundtrip
    cfg.ot_suite.win_loss.wins = 22;
    cfg.ot_suite.scoreboard.player1 = "ALPHA".into();
    cfg.ot_suite.tournament.best_of = 7;
    cfg.ot_suite.broadcast.gens_a = 3;
    cfg.ot_suite.ladder.elo = 1842;
    let json = serde_json::to_string(&cfg).unwrap();
    let mut parsed: Config = serde_json::from_str(&json).unwrap();
    parsed.fix();
    assert_eq!(parsed.ot_suite.win_loss.wins, 22);
    assert_eq!(parsed.ot_suite.scoreboard.player1, "ALPHA");
    assert_eq!(parsed.ot_suite.tournament.best_of, 7);
    assert_eq!(parsed.ot_suite.broadcast.gens_a, 3);
    assert_eq!(parsed.ot_suite.ladder.elo, 1842);
    assert_eq!(parsed.ot_suite.event_timers.custom.len(), 2);
}

#[test]
fn wave2_spin_wheels_45_killers_55_survivors_presets_exclusions_and_shared_pool() {
    use crate::overlay_tools::{
        all_killer_roster, all_survivor_roster, compute_eligible_pool, render_spin_wheel,
        winner_index_at_angle, KillerWheelMode, SpinWheelRuntime, WheelKind,
        DEFAULT_1V1_WHEEL_KILLERS,
    };

    let killers = all_killer_roster();
    let survivors = all_survivor_roster();
    assert_eq!(killers.len(), 45, "Killer Spin Wheel must cover all 45 Killers");
    assert_eq!(survivors.len(), 55, "Survivor Spin Wheel must cover all 55 Survivors");
    assert_eq!(DEFAULT_1V1_WHEEL_KILLERS.len(), 12);
    for &k in DEFAULT_1V1_WHEEL_KILLERS {
        assert!(killers.contains(&k), "1v1 preset killer {k:?} must exist in 45-killer roster");
    }

    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };

    // 1v1 Preset mode (12) vs Full Roster (45) vs Survivor (55)
    cfg.ot_suite.spin_wheel.killer_mode = KillerWheelMode::OneVOnePreset;
    assert_eq!(compute_eligible_pool(&cfg, WheelKind::Killer).len(), 12);
    cfg.ot_suite.spin_wheel.killer_mode = KillerWheelMode::FullRoster;
    assert_eq!(compute_eligible_pool(&cfg, WheelKind::Killer).len(), 45);
    assert_eq!(compute_eligible_pool(&cfg, WheelKind::Survivor).len(), 55);

    // Exclusions + No Repeats + Shared All-Killers Streak Pool
    cfg.ot_suite.spin_wheel.killer_excluded.push(killers[0].to_owned());
    cfg.ot_suite.spin_wheel.killer_rolled.push(killers[1].to_owned());
    cfg.ot_suite.spin_wheel.killer_no_repeats = true;
    assert_eq!(compute_eligible_pool(&cfg, WheelKind::Killer).len(), 43);

    cfg.ot_suite.spin_wheel.killer_no_repeats = false;
    assert_eq!(compute_eligible_pool(&cfg, WheelKind::Killer).len(), 44);
    cfg.ot_suite.spin_wheel.killer_no_repeats = true;

    for &k in &killers[2..7] {
        cfg.all_killers_completed.push(k.to_owned());
    }
    cfg.ot_suite.spin_wheel.killer_share_all_killers_pool = true;
    assert_eq!(
        compute_eligible_pool(&cfg, WheelKind::Killer).len(),
        38,
        "Share All-Killers pool must exclude completed All-Killers streak killers (45 - 1 excl - 1 rolled - 5 done = 38)"
    );

    // Deterministic ease-out spin lands squarely on the exact chosen winner index across pool sizes!
    let t0 = Instant::now();
    for pool_sz in [1usize, 12, 45, 55] {
        let pool: Vec<String> = (0..pool_sz).map(|i| format!("Char_{i}")).collect();
        for seed in 1u64..=6 {
            let mut rt = SpinWheelRuntime::new();
            let winner = rt.trigger_spin_seeded(WheelKind::Killer, &pool, seed * 7919, t0).unwrap();
            assert!(rt.is_spinning(t0));
            let a_mid = rt.current_angle(t0 + Duration::from_millis(1200));
            let a_end = rt.current_angle(t0 + Duration::from_secs(4));
            assert!(a_end > a_mid, "wheel angle must advance monotonically during spin");
            assert!(!rt.is_spinning(t0 + Duration::from_secs(4)));
            let landed_idx = winner_index_at_angle(pool.len(), a_end).unwrap();
            assert_eq!(
                pool[landed_idx], winner,
                "landed pointer index must exactly match chosen winner for pool_sz={pool_sz}, seed={seed}"
            );
            let fin = rt.tick_finish(t0 + Duration::from_secs(4));
            assert_eq!(fin, Some((WheelKind::Killer, winner)));
            assert!(rt.tick_finish(t0 + Duration::from_secs(5)).is_none(), "tick_finish must fire only once");
        }
    }

    // Empty pool edge case must not panic on spin or render
    cfg.ot_suite.spin_wheel.killer_excluded = killers.iter().map(|s| (*s).to_owned()).collect();
    assert!(compute_eligible_pool(&cfg, WheelKind::Killer).is_empty());
    let mut empty_rt = SpinWheelRuntime::new();
    assert!(empty_rt.trigger_spin_seeded(WheelKind::Killer, &[], 42, t0).is_none());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let empty_pm = render_spin_wheel(&root, &cfg, &empty_rt, t0, true);
    assert!(empty_pm.width() > 200 && empty_pm.height() > 200);
}

#[test]
fn wave2_competitive_35_themes_ladder_sync_obs_and_theme_isolation() {
    use crate::overlay_tools::{
        render_broadcast_overlay, render_countdown_overlay, render_ladder_overlay,
        render_scoreboard_overlay, render_scrims_overlay, render_tournament_overlay,
        render_win_loss_overlay, OT_BROADCAST_THEMES, OT_COUNTDOWN_THEMES, OT_LADDER_THEMES,
        OT_SCOREBOARD_STYLES, OT_SCRIM_THEMES, OT_TOURNAMENT_THEMES, OT_WINLOSS_STYLES,
    };
    use crate::ui::ot_shell::{is_ot_family_expanded, OtOverlayFamily};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        ..Config::default()
    };

    // 1. All 20 OverlayIds (19 gameplay/module overlays + DiagTest) have unique branded OBS titles & exact 9 Wave 2 exclusive overlays
    assert_eq!(OverlayId::ALL.len(), 20);
    let mut titles = std::collections::HashSet::new();
    let mut exclusive_count = 0usize;
    for id in OverlayId::ALL {
        let t = id.window_title();
        assert!(t.starts_with("DBDOverlaySuite - "), "bad OBS title: {t}");
        assert!(titles.insert(t), "duplicate OBS title: {t}");
        if id.is_overlay_tools_exclusive() {
            exclusive_count += 1;
        }
    }
    assert_eq!(exclusive_count, 9);

    // 2. Render every single theme across all 7 Competitive & Broadcast overlays (4+3+5+7+7+3+6 = 35 themes!)
    assert_eq!(OT_WINLOSS_STYLES.len(), 4);
    assert_eq!(OT_SCOREBOARD_STYLES.len(), 3);
    assert_eq!(OT_SCRIM_THEMES.len(), 5);
    assert_eq!(OT_TOURNAMENT_THEMES.len(), 7);
    assert_eq!(OT_BROADCAST_THEMES.len(), 7);
    assert_eq!(OT_COUNTDOWN_THEMES.len(), 3);
    assert_eq!(OT_LADDER_THEMES.len(), 6);

    for i in 0..4 {
        cfg.ot_suite.win_loss.style = i;
        let pm = render_win_loss_overlay(&cfg);
        assert!(pm.width() > 150 && pm.height() > 36);
    }
    for i in 0..3 {
        cfg.ot_suite.scoreboard.style = i;
        let pm = render_scoreboard_overlay(&cfg);
        assert!(pm.width() > 300 && pm.height() > 48);
    }
    for i in 0..5 {
        cfg.ot_suite.scrims.theme = i;
        let pm = render_scrims_overlay(&root, &cfg);
        assert!(pm.width() > 260 && pm.height() > 70);
    }
    for i in 0..7 {
        cfg.ot_suite.tournament.theme = i;
        let pm = render_tournament_overlay(&root, &cfg);
        assert!(pm.width() > 360 && pm.height() > 64);
    }
    for i in 0..7 {
        cfg.ot_suite.broadcast.theme = i;
        let pm = render_broadcast_overlay(&cfg);
        assert!(pm.width() > 360 && pm.height() > 40);
    }
    let now_u = crate::overlay_tools::now_unix_sec();
    for i in 0..3 {
        cfg.ot_suite.countdown.theme = i;
        let pm = render_countdown_overlay(&cfg, now_u);
        assert!(pm.width() > 260 && pm.height() > 48);
        // Also verify LIVE NOW state when remaining == 0
        let pm_live = render_countdown_overlay(&cfg, cfg.ot_suite.countdown.target_epoch_sec + 10);
        assert!(pm_live.width() > 260 && pm_live.height() > 48);
    }
    for i in 0..6 {
        cfg.ot_suite.ladder.theme = i;
        let pm = render_ladder_overlay(&cfg);
        assert!(pm.width() > 240 && pm.height() > 32);
    }

    // 3. DBDLeague Ladder 1-click sync to 1v1 Timer
    cfg.ot_suite.ladder.player_name = "PedroHz".into();
    cfg.ot_suite.ladder.opponent_name = "Ehh".into();
    cfg.ot_suite.ladder.opponent_rank = 29;
    cfg.sync_ladder_to_1v1();
    assert_eq!(cfg.player1, "PedroHz");
    assert_eq!(cfg.player2, "Ehh (#29)");
    cfg.ot_suite.ladder.record_match(true);
    assert_eq!(cfg.ot_suite.ladder.recent_results.len(), 10);
    assert_eq!(*cfg.ot_suite.ladder.recent_results.last().unwrap(), true);

    // 4. OverlayPosSlot theme awareness (8 under non-OT, 17 under OverlayTools)
    assert_eq!(OverlayPosSlot::slots_for_theme(UiTheme::Graphite).len(), 8);
    assert_eq!(OverlayPosSlot::slots_for_theme(UiTheme::LiquidGlass).len(), 8);
    assert_eq!(OverlayPosSlot::slots_for_theme(UiTheme::QuietGraphite).len(), 8);
    assert_eq!(OverlayPosSlot::slots_for_theme(UiTheme::OverlayTools).len(), 17);
    cfg.ot_suite.ladder.pos.x = 320;
    cfg.ot_suite.ladder.pos.y = 540;
    assert_eq!(cfg.custom_overlay_position_count(), 1);
    cfg.ui_theme = UiTheme::Graphite;
    assert_eq!(
        cfg.custom_overlay_position_count(),
        0,
        "non-OverlayTools theme must not count OverlayTools-exclusive positions"
    );
    cfg.ui_theme = UiTheme::OverlayTools;
    assert!(cfg.reset_overlay_position(OverlayPosSlot::Ladder));
    assert_eq!(cfg.custom_overlay_position_count(), 0);

    // 5. FEATURE_CATALOG bilingual hits & clean theme isolation in search_features_for_theme
    for q in [
        "event timers",
        "таймеры событий",
        "spin wheel",
        "колесо",
        "win loss",
        "scoreboard",
        "scrims",
        "tournament",
        "broadcast",
        "countdown",
        "ladder",
        "ладдер",
    ] {
        assert!(
            !search_features(q, UiLang::En).is_empty(),
            "FEATURE_CATALOG must match Wave 2 query {q:?}"
        );
    }
    assert!(
        search_features_for_theme("spin wheel", UiLang::En, UiTheme::Graphite).is_empty(),
        "OverlayTools-exclusive features must be hidden from search under Graphite"
    );
    assert!(
        search_features_for_theme("spin wheel", UiLang::En, UiTheme::OverlayTools)
            .iter()
            .any(|e| e.id == "ot_spin_wheels"),
        "OverlayTools search must surface Spin Wheels"
    );

    // 6. Clean Theme Isolation of Overlay Output (even when ALL 9 enabled AND HUD Editor ON!)
    let mut cfg_all = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };
    cfg_all.ot_suite.event_timers.pos.enabled = true;
    cfg_all.ot_suite.spin_wheel.pos.enabled = true;
    cfg_all.ot_suite.win_loss.pos.enabled = true;
    cfg_all.ot_suite.scoreboard.pos.enabled = true;
    cfg_all.ot_suite.scrims.pos.enabled = true;
    cfg_all.ot_suite.tournament.pos.enabled = true;
    cfg_all.ot_suite.broadcast.pos.enabled = true;
    cfg_all.ot_suite.countdown.pos.enabled = true;
    cfg_all.ot_suite.ladder.pos.enabled = true;

    let mut s = SharedRuntime::new(cfg_all, &root, MapCatalog::load(&root), None);
    s.layout_studio_mode = true;
    s.cfg.edit_mode = true;
    let mut caches = OverlayRenderCaches::default();
    let now = Instant::now();

    let ot_updates = build_ot_suite_overlay_updates(&s, &mut caches, true, None, now, now_u);
    assert_eq!(ot_updates.len(), 9);
    assert!(
        ot_updates.iter().all(|u| u.visible && u.pixmap.is_some()),
        "All 9 Wave 2 overlays must render under UiTheme::OverlayTools"
    );

    for non_ot in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
        s.cfg.ui_theme = non_ot;
        let hidden = build_ot_suite_overlay_updates(&s, &mut caches, true, None, now, now_u);
        assert_eq!(hidden.len(), 9);
        assert!(
            hidden.iter().all(|u| !u.visible && u.pixmap.is_none()),
            "ALL 9 Wave 2 overlays MUST auto-hide under {non_ot:?} even in HUD Editor / Move HUD!"
        );
    }

    // 7. Collapsible Overlay Families sidebar interaction & auto-redirect when switching theme off OT
    let ctx = egui::Context::default();
    let mut app_cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        ..Config::default()
    };
    app_cfg.fix();
    let mut app = make_test_app(app_cfg, Tab::SpinWheels);
    let mut frame = eframe::Frame::_new_kittest();
    let mut sim_time = 0.0_f64;
    let mut step = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| -> egui::FullOutput {
        sim_time += 0.04;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 780.0))),
            time: Some(sim_time),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
    };

    let mut out = egui::FullOutput::default();
    for _ in 0..4 {
        out = step(&mut app, Vec::new());
    }
    assert!(is_ot_family_expanded(&ctx, OtOverlayFamily::TimersWheels));
    // Click the "TIMERS & WHEELS" collapsible family header to collapse it
    let tw_hdr = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text.contains("TIMERS & WHEELS") && t.pos.x < 220.0 => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find TIMERS & WHEELS collapsible family header");
    let hc = tw_hdr.center();
    let _ = step(&mut app, vec![egui::Event::PointerMoved(hc)]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos: hc, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos: hc, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
    assert!(
        !is_ot_family_expanded(&ctx, OtOverlayFamily::TimersWheels),
        "Clicking a sidebar Overlay Family header must collapse that family"
    );

    // Switching theme away from OverlayTools while on Tab::SpinWheels must auto-redirect cleanly!
    app.shared.write_or_recover().cfg.ui_theme = UiTheme::Graphite;
    let _ = step(&mut app, Vec::new());
    assert!(
        !app.tab.is_overlay_tools_exclusive(),
        "Leaving OverlayTools theme must redirect off exclusive tabs (got {:?})",
        app.tab
    );
    app.dirty_cfg = false;
}

#[test]
fn wave2_visual_qa_sheets_and_desktop_ui_renders() {
    use crate::overlay_tools::{
        compute_eligible_pool, effective_builtin_duration, now_unix_sec, render_broadcast_overlay,
        render_countdown_overlay, render_event_timers_overlay, render_ladder_overlay,
        render_scoreboard_overlay, render_scrims_overlay, render_single_builtin_preview,
        render_spin_wheel, render_tournament_overlay, render_win_loss_overlay,
        BuiltinEventTimerId, EventTimersRuntime, KillerWheelMode, SpinWheelRuntime,
        TournamentRoundEntry, WheelKind,
    };

    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/overlay-tools");
    let _ = std::fs::create_dir_all(&qa_dir);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // ── Sheet 1: All 14 Built-in Event Timers + Combined Live Overlay w/ Custom Countdown ──
    {
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ui_lang: UiLang::En,
            ..Config::default()
        };
        cfg.ot_suite.event_timers.oni_addon_bonus_sec = 8;
        let cid = cfg
            .ot_suite
            .event_timers
            .add_custom("Gate 99% Timer".into(), 90, [95, 173, 255], "OPEN GATE".into());

        let mut sheet = image::RgbaImage::from_pixel(1140, 660, image::Rgba([22, 13, 36, 255]));
        // 11 Perk/Power Diamonds + Wiggle medallion in 2 rows of 6
        let icons = [
            BuiltinEventTimerId::BorrowedTime,
            BuiltinEventTimerId::DecisiveStrike,
            BuiltinEventTimerId::OffTheRecord,
            BuiltinEventTimerId::MadeForThis,
            BuiltinEventTimerId::Wglf,
            BuiltinEventTimerId::CorruptIntervention,
            BuiltinEventTimerId::DragonsGrip,
            BuiltinEventTimerId::DeadMansSwitch,
            BuiltinEventTimerId::Bamboozle,
            BuiltinEventTimerId::Reassurance,
            BuiltinEventTimerId::Victor,
            BuiltinEventTimerId::Wiggle,
        ];
        for (i, id) in icons.into_iter().enumerate() {
            let pm = render_single_builtin_preview(&cfg, id, 0.35 + (i % 4) as f32 * 0.16);
            let ox = 24 + (i % 6) as i32 * 184;
            let oy = 18 + (i / 6) as i32 * 138;
            composite_pixmap_over_rgba(&mut sheet, &pm, ox, oy);
        }
        // Hook Stage & Oni Blood Fury bars side-by-side
        let hook_pm = render_single_builtin_preview(&cfg, BuiltinEventTimerId::HookStage, 0.64);
        let oni_pm = render_single_builtin_preview(&cfg, BuiltinEventTimerId::OniBloodFury, 0.72);
        composite_pixmap_over_rgba(&mut sheet, &hook_pm, 24, 306);
        composite_pixmap_over_rgba(&mut sheet, &oni_pm, 384, 306);

        // Combined live HUD overlay with active custom countdown
        let now = Instant::now();
        let mut rt = EventTimersRuntime::new();
        for id in [
            BuiltinEventTimerId::BorrowedTime,
            BuiltinEventTimerId::DecisiveStrike,
            BuiltinEventTimerId::Wiggle,
            BuiltinEventTimerId::HookStage,
            BuiltinEventTimerId::OniBloodFury,
        ] {
            rt.start_builtin(id, effective_builtin_duration(&cfg, id), now);
        }
        rt.start_custom(cid, 90, true, now);
        let live_pm = render_event_timers_overlay(&cfg, &rt, now, false).unwrap();
        composite_pixmap_over_rgba(&mut sheet, &live_pm, 748, 306);
        sheet
            .save(qa_dir.join("wave2_event_timers_sheet.png"))
            .expect("save wave2_event_timers_sheet.png");
    }

    // ── Sheet 2: Spin Wheels (Killer 1v1 12-Preset | Killer Full 45 | Survivor Full 55) ──
    {
        let mut sheet = image::RgbaImage::from_pixel(1350, 520, image::Rgba([22, 13, 36, 255]));
        let now = Instant::now();
        let cases = [
            (WheelKind::Killer, KillerWheelMode::OneVOnePreset, 11_u64),
            (WheelKind::Killer, KillerWheelMode::FullRoster, 29_u64),
            (WheelKind::Survivor, KillerWheelMode::FullRoster, 47_u64),
        ];
        for (idx, (kind, mode, seed)) in cases.into_iter().enumerate() {
            let mut cfg = Config {
                ui_theme: UiTheme::OverlayTools,
                ui_lang: UiLang::En,
                ..Config::default()
            };
            cfg.ot_suite.spin_wheel.active_kind = kind;
            cfg.ot_suite.spin_wheel.killer_mode = mode;
            let pool = compute_eligible_pool(&cfg, kind);
            let mut rt = SpinWheelRuntime::new();
            let _ = rt.trigger_spin_seeded(kind, &pool, seed, now);
            let _ = rt.tick_finish(now + Duration::from_secs(4));
            let pm = render_spin_wheel(&root, &cfg, &rt, now + Duration::from_secs(4), true);
            composite_pixmap_over_rgba(&mut sheet, &pm, 16 + idx as i32 * 442, 12);
        }
        sheet
            .save(qa_dir.join("wave2_spin_wheels_sheet.png"))
            .expect("save wave2_spin_wheels_sheet.png");
    }

    // ── Sheet 3: Win/Loss (4) + Scoreboard (3) + Scrims (5) + Countdown (3) ──
    {
        let mut sheet = image::RgbaImage::from_pixel(1300, 880, image::Rgba([22, 13, 36, 255]));
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ui_lang: UiLang::En,
            ..Config::default()
        };
        cfg.ot_suite.scrims.show_ruleset = true;
        for i in 0..4 {
            cfg.ot_suite.win_loss.style = i;
            let pm = render_win_loss_overlay(&cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 16 + (i % 2) * 336, 16 + (i / 2) * 96);
        }
        for i in 0..3 {
            cfg.ot_suite.scoreboard.style = i;
            let pm = render_scoreboard_overlay(&cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 686, 16 + i * 80);
        }
        for i in 0..5 {
            cfg.ot_suite.scrims.theme = i;
            let pm = render_scrims_overlay(&root, &cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 16 + (i % 3) * 392, 272 + (i / 3) * 116);
        }
        let now_u = now_unix_sec();
        let mut cd_x = 16_i32;
        for i in 0..3 {
            cfg.ot_suite.countdown.theme = i;
            let pm = render_countdown_overlay(&cfg, now_u);
            composite_pixmap_over_rgba(&mut sheet, &pm, cd_x, 530);
            cd_x += pm.width() as i32 + 16;
        }
        // Plus LIVE NOW transition preview
        cfg.ot_suite.countdown.theme = 0;
        let live_cd = render_countdown_overlay(&cfg, cfg.ot_suite.countdown.target_epoch_sec + 5);
        composite_pixmap_over_rgba(&mut sheet, &live_cd, 16, 680);
        sheet
            .save(qa_dir.join("wave2_competitive_sheet.png"))
            .expect("save wave2_competitive_sheet.png");
    }

    // ── Sheet 4: Tournament (7) + Broadcast Match (7) + DBDLeague Ladder (6) ──
    {
        let mut sheet = image::RgbaImage::from_pixel(1320, 1460, image::Rgba([22, 13, 36, 255]));
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ui_lang: UiLang::En,
            ..Config::default()
        };
        cfg.ot_suite.tournament.best_of = 5;
        cfg.ot_suite.tournament.current_set = 2;
        cfg.ot_suite.tournament.score_a = 2;
        cfg.ot_suite.tournament.score_b = 1;
        cfg.ot_suite.tournament.rounds = vec![
            TournamentRoundEntry {
                killer: "The Nurse (Медсестра)".into(),
                player: "Steaxs".into(),
                map: "Coal Tower".into(),
                result: "4K · 2G".into(),
            },
            TournamentRoundEntry {
                killer: "The Blight (Мор)".into(),
                player: "Pedro".into(),
                map: "Wreckers' Yard".into(),
                result: "LIVE".into(),
            },
            TournamentRoundEntry {
                killer: "The Plague (Чума)".into(),
                player: "Doc".into(),
                map: "Suffocation Pit".into(),
                result: String::new(),
            },
        ];
        // Left column: 7 Tournament themes (non-bracket first, bracket at bottom)
        let mut ty = 14_i32;
        for theme in [0, 1, 3, 4, 5, 6, 2] {
            cfg.ot_suite.tournament.theme = theme;
            let pm = render_tournament_overlay(&root, &cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 14, ty);
            ty += pm.height() as i32 + 12;
        }
        // Right column: 7 Broadcast themes + 6 Ladder themes
        let mut ry = 14_i32;
        for theme in 0..7 {
            cfg.ot_suite.broadcast.theme = theme;
            let pm = render_broadcast_overlay(&cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 668, ry);
            ry += pm.height() as i32 + 10;
        }
        for theme in 0..6 {
            cfg.ot_suite.ladder.theme = theme;
            let pm = render_ladder_overlay(&cfg);
            composite_pixmap_over_rgba(&mut sheet, &pm, 668, ry);
            ry += pm.height() as i32 + 10;
        }
        sheet
            .save(qa_dir.join("wave2_broadcast_tournament_ladder_sheet.png"))
            .expect("save wave2_broadcast_tournament_ladder_sheet.png");
    }

    // ── Desktop UI Headless Visual QA at 1200px & 860px (EN & RU) ──
    let ctx = egui::Context::default();
    let mut cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ui_lang: UiLang::En,
        streak_character: "The Nurse (Медсестра)".into(),
        streak_current: 42,
        streak_best: 57,
        streak_world_record: 1947, // differs from built-in WR 500 so `↺ WR 500` button shows!
        ..Config::default()
    };
    cfg.timer.enabled = true;
    cfg.streak.enabled = true;
    cfg.ot_suite.event_timers.pos.enabled = true;
    cfg.ot_suite.spin_wheel.pos.enabled = true;
    cfg.ot_suite.ladder.pos.enabled = true;
    cfg.ot_suite.broadcast.pos.enabled = true;
    cfg.fix();

    let mut app = make_test_app(cfg, Tab::StreakCrosshair);
    let mut frame = eframe::Frame::_new_kittest();
    let mut raster = EguiSoftwareRaster::new();
    let mut sim_time = 0.0_f64;

    let mut render_shot = |app: &mut DbdSuiteApp,
                           raster: &mut EguiSoftwareRaster,
                           size: egui::Vec2,
                           save_name: &str| {
        let mut out = egui::FullOutput::default();
        for _ in 0..6 {
            sim_time += 0.04;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(sim_time),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            out = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
            raster.apply_textures(&out.textures_delta);
        }
        let prims = ctx.tessellate(out.shapes.clone(), 1.0);
        let img = raster.render_primitives(size.x as u32, size.y as u32, [6, 6, 6], &prims);
        img.save(qa_dir.join(save_name)).expect("save Wave 2 UI PNG");
    };

    // 1. Wave 1 polish check: Streak page showing `↺ WR 500` + Collapsible Overlay Families sidebar
    app.tab = Tab::StreakCrosshair;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 900.0), "wave2_ui_1200_en_streak_wr.png");

    // 2. Event Timers at 1200px & 860px (EN & RU)
    app.tab = Tab::EventTimers;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_en_event_timers.png");
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 620.0), "wave2_ui_860_en_event_timers.png");
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_ru_event_timers.png");
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 620.0), "wave2_ui_860_ru_event_timers.png");

    // 3. Spin Wheels at 1200px EN & 860px RU
    app.tab = Tab::SpinWheels;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_en_spin_wheels.png");
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 620.0), "wave2_ui_860_ru_spin_wheels.png");

    // 4. DBDLeague Ladder at 1200px EN & 860px EN + Broadcast RU + Tournament 860px EN/RU
    app.tab = Tab::Ladder;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_en_ladder.png");
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 620.0), "wave2_ui_860_en_ladder.png");
    app.tab = Tab::Broadcast;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_ru_broadcast.png");
    app.tab = Tab::Tournament;
    app.shared.write_or_recover().cfg.ot_suite.tournament.theme = 2; // Bracket view
    app.shared.write_or_recover().cfg.ot_suite.tournament.best_of = 7;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 680.0), "wave2_ui_860_en_tournament.png");
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_ru_tournament.png");

    // 5. OverlayTools Pablo & Hex + Settings (RU & 860px) visual QA
    app.tab = Tab::Pablo;
    app.shared.write_or_recover().cfg.pablo_hex_tracker = true;
    app.shared.write_or_recover().cfg.ui_lang = UiLang::Ru;
    render_shot(&mut app, &mut raster, egui::vec2(1200.0, 860.0), "wave2_ui_1200_ru_pablo_hex.png");
    app.tab = Tab::Settings;
    render_shot(&mut app, &mut raster, egui::vec2(860.0, 640.0), "wave2_ui_860_ru_settings.png");

    app.dirty_cfg = false;
}

#[test]
fn wave2_review_adversarial_regressions_timers_wheels_bracket_ladder_and_hud_layout() {
    use crate::overlay_tools::{
        all_killer_roster, all_survivor_roster, cached_character_portrait, clean_character_display,
        compact_character_label, compute_eligible_pool, format_countdown_digits,
        render_event_timers_overlay, render_ladder_overlay, render_spin_wheel,
        render_tournament_overlay, winner_index_at_angle, BuiltinEventTimerId, KillerWheelMode,
        SpinWheelRuntime, TournamentRoundEntry, WheelKind,
    };

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // 1. Sub-0.05s countdown must NEVER jump back up to "1" right before expiring!
    assert_eq!(format_countdown_digits(0.04, true), "0.0");
    assert_eq!(format_countdown_digits(0.025, true), "0.0");
    assert_eq!(format_countdown_digits(0.0, true), "0");
    assert_eq!(format_countdown_digits(0.1, true), "0.1");
    assert_eq!(format_countdown_digits(9.94, true), "9.9");
    assert_eq!(format_countdown_digits(9.96, true), "10");

    // 2. Firing hotkey on default-disabled built-in (CorruptIntervention) or disabled custom timer
    //    MUST auto-enable its slot so it visibly renders on the Event Timers overlay!
    let mut hk_cfg = Config {
        ui_theme: UiTheme::OverlayTools,
        ..Config::default()
    };
    assert!(!hk_cfg.ot_suite.event_timers.slot(BuiltinEventTimerId::CorruptIntervention).enabled);
    let custom_id = hk_cfg.ot_suite.event_timers.add_custom(
        "Long End".into(),
        10,
        [251, 122, 184],
        "CORRUPT ENDED - APPLY FULL GEN PRESSURE!".into(),
    );
    hk_cfg.ot_suite.event_timers.custom[0].enabled = false;
    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        hk_cfg,
        &root,
        MapCatalog::load(&root),
        None,
    )));
    let bw_cat = Arc::new(IconCatalog::load(&root));
    let bw_det = Arc::new(BloodwebDetector::load(&root));
    let bw_ctrl = Arc::new(Mutex::new(BloodwebController::new()));

    handle_hotkey("ot_et_b:corrupt_intervention", &shared, &bw_cat, &bw_det, &bw_ctrl);
    {
        let s = shared.read_or_recover();
        assert!(
            s.cfg.ot_suite.event_timers.slot(BuiltinEventTimerId::CorruptIntervention).enabled,
            "ot_et_b hotkey must enable the target built-in slot"
        );
        assert!(s.cfg.ot_suite.event_timers.pos.enabled);
        let pm = render_event_timers_overlay(&s.cfg, &s.event_timers, Instant::now(), false);
        assert!(pm.is_some(), "hotkey-started CorruptIntervention must visibly render");
    }

    handle_hotkey(&format!("ot_et_c:{custom_id}"), &shared, &bw_cat, &bw_det, &bw_ctrl);
    {
        let s = shared.read_or_recover();
        assert!(s.cfg.ot_suite.event_timers.custom[0].enabled);
        // Verify full 40-char completion banner renders cleanly after expiry!
        let end_pm = render_event_timers_overlay(
            &s.cfg,
            &s.event_timers,
            Instant::now() + Duration::from_secs(11),
            false,
        );
        assert!(end_pm.is_some(), "custom timer 40-char end_text banner must render after 0s");
    }

    // 3. Spin Wheel: post-spin no_repeats MUST keep resting on the landed winner (even last 1/1!),
    //    has_uncommitted_finish avoids idle write locks, and switching WheelKind NEVER mixes pools!
    {
        let mut sw_cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ..Config::default()
        };
        sw_cfg.ot_suite.spin_wheel.killer_mode = KillerWheelMode::OneVOnePreset;
        sw_cfg.ot_suite.spin_wheel.killer_no_repeats = true;
        // FullRoster exclusion must NOT silently hide a killer in 1v1 Preset mode!
        sw_cfg.ot_suite.spin_wheel.killer_excluded.push("The Nurse (Медсестра)".into());
        assert_eq!(
            compute_eligible_pool(&sw_cfg, WheelKind::Killer).len(),
            12,
            "1v1 Preset roster must not be secretly filtered by FullRoster killer_excluded"
        );

        let mut rt = SpinWheelRuntime::new();
        let t0 = Instant::now();
        assert!(!rt.has_uncommitted_finish(t0));
        // Idle angle for n=12 must land cleanly inside wedge 0 (NOT straddling a spoke seam!)
        let idle_a = rt.display_angle(WheelKind::Killer, 12, t0);
        assert_eq!(winner_index_at_angle(12, idle_a), Some(0));

        // Spin a 1-killer remaining pool with no_repeats=true!
        let single_pool = vec!["The Nurse (Медсестра)".to_owned()];
        let winner = rt.trigger_spin_seeded(WheelKind::Killer, &single_pool, 123, t0).unwrap();
        assert_eq!(winner, "The Nurse (Медсестра)");
        assert!(!rt.has_uncommitted_finish(t0 + Duration::from_secs(1)));
        assert!(rt.has_uncommitted_finish(t0 + Duration::from_secs(4)));
        let fin = rt.tick_finish(t0 + Duration::from_secs(4));
        assert_eq!(fin, Some((WheelKind::Killer, winner.clone())));
        assert!(!rt.has_uncommitted_finish(t0 + Duration::from_secs(4)));

        // Live pool is now empty after committing winner with no_repeats=true!
        let empty_live: Vec<String> = Vec::new();
        let shown = rt.display_pool(WheelKind::Killer, &empty_live, t0 + Duration::from_secs(5));
        assert_eq!(
            shown,
            single_pool.as_slice(),
            "after landing with no_repeats, display_pool must keep resting on the landed winner instead of jumping away"
        );
        // Switching to Survivor wheel MUST NOT inherit Killer's spin pool!
        let surv_live = compute_eligible_pool(&sw_cfg, WheelKind::Survivor);
        let shown_surv = rt.display_pool(WheelKind::Survivor, &surv_live, t0 + Duration::from_secs(5));
        assert_eq!(
            shown_surv.len(),
            55,
            "Survivor wheel must never display Killer active_spin pool"
        );
        // Clearing active spin exposes the updated live pool cleanly
        rt.clear_active_spin();
        assert!(rt.display_pool(WheelKind::Killer, &empty_live, t0 + Duration::from_secs(6)).is_empty());
        let _ = render_spin_wheel(&root, &sw_cfg, &rt, t0 + Duration::from_secs(6), true);
    }

    // 4. All 45 Killers & all 55 Survivors (100/100) resolve to actual portrait files!
    for &k in &all_killer_roster() {
        assert!(
            cached_character_portrait(&root, k).is_some(),
            "Missing portrait asset for Killer: {k}"
        );
    }
    for &sv in &all_survivor_roster() {
        assert!(
            cached_character_portrait(&root, sv).is_some(),
            "Missing portrait asset for Survivor: {sv}"
        );
    }

    // 5. Russian clean display & compact wedge labels never leak English+parentheses!
    assert_eq!(clean_character_display("The Artist (Художница)", UiLang::Ru), "Художница");
    assert_eq!(clean_character_display("The Artist (Художница)", UiLang::En), "The Artist");
    assert_eq!(clean_character_display("Surv: Laurie Strode (Лори Строуд)", UiLang::Ru), "Лори Строуд");
    assert_eq!(compact_character_label("The Nightmare (Кошмар / Фредди)", UiLang::Ru), "Кошмар");
    assert_eq!(compact_character_label("The Blight (Мор)", UiLang::En), "Blight");

    // 6. Tournament Bo9 Bracket renders all 9 sets (height grows well beyond 5 sets!)
    {
        let mut tcfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ..Config::default()
        };
        tcfg.ot_suite.tournament.theme = 2;
        tcfg.ot_suite.tournament.best_of = 9;
        tcfg.ot_suite.tournament.current_set = 9;
        tcfg.ot_suite.tournament.rounds = (0..5).map(|_| TournamentRoundEntry::default()).collect();
        let h5 = render_tournament_overlay(&root, &tcfg).height();
        tcfg.ot_suite.tournament.rounds = (0..9).map(|_| TournamentRoundEntry::default()).collect();
        let h9 = render_tournament_overlay(&root, &tcfg).height();
        assert!(h9 > h5 + 60, "Bo9 Bracket must render all 9 sets (h5={h5}, h9={h9})");
    }

    // 7. Ladder Inline clamps long names cleanly & keeps all 10 form dots inside right edge!
    {
        let mut lcfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ..Config::default()
        };
        lcfg.ot_suite.ladder.theme = 4;
        lcfg.ot_suite.ladder.player_name = "SuperUltraMegaLongCompetitivePlayerName".into();
        lcfg.ot_suite.ladder.opponent_name = "EquallyLongTournamentOpponentName".into();
        lcfg.ot_suite.ladder.recent_results = vec![true; 10];
        let pm = render_ladder_overlay(&lcfg);
        assert!(pm.width() <= 680);
        // Verify green form-dot pixels appear inside the rightmost 110px of the pill!
        let mut green_dot_px = 0usize;
        let w = pm.width() as usize;
        let h = pm.height() as usize;
        for y in (h / 4)..(h * 3 / 4) {
            for x in (w.saturating_sub(110))..(w.saturating_sub(8)) {
                let off = (y * w + x) * 4;
                let px = &pm.data()[off..off + 4];
                if px[1] > 180 && px[0] < 110 && px[3] > 200 {
                    green_dot_px += 1;
                }
            }
        }
        assert!(
            green_dot_px >= 40,
            "Ladder Inline must keep all 10 form dots inside canvas for long names (found {green_dot_px} green px)"
        );
    }

    // 8. HUD Editor default layout for all 9 Wave 2 overlays has ZERO pairwise overlap on 1920x1080!
    {
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ..Config::default()
        };
        cfg.ot_suite.event_timers.pos.enabled = true;
        cfg.ot_suite.spin_wheel.pos.enabled = true;
        cfg.ot_suite.win_loss.pos.enabled = true;
        cfg.ot_suite.scoreboard.pos.enabled = true;
        cfg.ot_suite.scrims.pos.enabled = true;
        cfg.ot_suite.tournament.pos.enabled = true;
        cfg.ot_suite.broadcast.pos.enabled = true;
        cfg.ot_suite.countdown.pos.enabled = true;
        cfg.ot_suite.ladder.pos.enabled = true;
        let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        s.layout_studio_mode = true;
        let mut caches = OverlayRenderCaches::default();
        let game = Some(WindowRect {
            hwnd: 0,
            pid: 0,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        });
        let updates = crate::ui::overlays::build_ot_suite_overlay_updates_with_desktop(
            &s,
            &mut caches,
            true,
            game,
            (0, 0, 1920, 1080),
            Instant::now(),
            crate::overlay_tools::now_unix_sec(),
        );
        let rects: Vec<(OverlayId, i32, i32, i32, i32)> = updates
            .iter()
            .map(|u| {
                let pm = u.pixmap.as_ref().expect("studio overlay must render");
                (u.id, u.x, u.y, u.x + pm.width() as i32, u.y + pm.height() as i32)
            })
            .collect();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (id_a, ax0, ay0, ax1, ay1) = rects[i];
                let (id_b, bx0, by0, bx1, by1) = rects[j];
                let overlaps = ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1;
                assert!(
                    !overlaps,
                    "HUD Editor default positions overlap on 1920x1080: {id_a:?} ({ax0},{ay0}..{ax1},{ay1}) vs {id_b:?} ({bx0},{by0}..{bx1},{by1})"
                );
            }
        }
    }

    // 9. Headless UI interaction: Event Timers click-to-record hotkey suppresses global hotkeys
    //    and records F7 cleanly; clicking ▶ on disabled CorruptIntervention auto-enables & starts it!
    {
        let ctx = egui::Context::default();
        let mut cfg = Config {
            ui_theme: UiTheme::OverlayTools,
            ui_lang: UiLang::En,
            ..Config::default()
        };
        cfg.fix();
        let mut app = make_test_app(cfg, Tab::EventTimers);
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1200.0, 1800.0);
        let mut sim_time = 0.0_f64;
        let mut step = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| -> egui::FullOutput {
            sim_time += 0.04;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(sim_time),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
        };
        let mut out = egui::FullOutput::default();
        for _ in 0..4 {
            out = step(&mut app, Vec::new());
        }
        // Click first "Bind…" button (Hook Stage) -> hotkey_editing becomes true, pressing F7 records "F7"!
        // Also assert EVERY "Bind…" column across all 14 built-in timer rows is strictly vertically aligned (zero zigzag)!
        let bind_rects: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Bind…" => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .collect();
        assert!(bind_rects.len() >= 10, "expected >=10 Event Timer 'Bind…' rows, got {}", bind_rects.len());
        let first_bind_cx = bind_rects[0].center().x;
        for (i, r) in bind_rects.iter().enumerate() {
            assert!(
                (r.center().x - first_bind_cx).abs() <= 1.5,
                "Event Timer row {i} 'Bind…' button misaligned (x={:.1} vs {:.1}) — zigzag regression!",
                r.center().x,
                first_bind_cx
            );
        }
        let bind_rect = *bind_rects
            .iter()
            .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
            .expect("find Event Timers 'Bind…' button");
        let bp = bind_rect.center();
        let _ = step(&mut app, vec![egui::Event::PointerMoved(bp)]);
        let _ = step(&mut app, vec![egui::Event::PointerButton { pos: bp, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        let _ = step(&mut app, vec![egui::Event::PointerButton { pos: bp, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        assert!(app.shared.read_or_recover().hotkey_editing, "recording Event Timer bind must set hotkey_editing=true");
        let _ = step(&mut app, Vec::new()); // clear hotkey_just_opened
        let _ = step(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::F7,
                physical_key: Some(egui::Key::F7),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        {
            let s = app.shared.read_or_recover();
            assert!(!s.hotkey_editing, "completing bind must clear hotkey_editing");
            assert_eq!(s.cfg.ot_suite.event_timers.slot(BuiltinEventTimerId::HookStage).hotkey, "F7");
        }

        // Click "▶ 120s" on default-disabled Corrupt Intervention -> must enable slot & start timer!
        let corrupt_btn = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "▶ 120s" => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .next()
            .expect("find Corrupt Intervention '▶ 120s' button");
        let cp = corrupt_btn.center();
        let _ = step(&mut app, vec![egui::Event::PointerMoved(cp)]);
        let _ = step(&mut app, vec![egui::Event::PointerButton { pos: cp, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        let _ = step(&mut app, vec![egui::Event::PointerButton { pos: cp, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        {
            let s = app.shared.read_or_recover();
            assert!(
                s.cfg.ot_suite.event_timers.slot(BuiltinEventTimerId::CorruptIntervention).enabled,
                "Clicking ▶ 120s on disabled Corrupt Intervention must enable its slot"
            );
            assert!(
                s.event_timers.remaining_builtin(BuiltinEventTimerId::CorruptIntervention, Instant::now()).is_some(),
                "Clicking ▶ 120s must start Corrupt Intervention countdown"
            );
        }
        app.dirty_cfg = false;
    }
}

#[test]
fn bloodweb_elevation_error_detector_and_uac_banner_states() {
    use super::super::pages::{draw_bloodweb_elevation_strip, is_bloodweb_elevation_error};

    // Pure detector catches real UIPI / missing-admin errors and ignores normal status messages
    assert!(!is_bloodweb_elevation_error("Готов — откройте паутину крови в DBD"));
    assert!(!is_bloodweb_elevation_error("Остановлено: обнаружено движение мыши пользователя"));
    assert!(!is_bloodweb_elevation_error("Остановлено: недостаточно Bloodpoints"));
    assert!(is_bloodweb_elevation_error("Ошибка клика: SendInput failed (запустите приложение от имени администратора)"));
    assert!(is_bloodweb_elevation_error("Ошибка клика: SetPhysicalCursorPos failed (нужны права администратора для клика в DBD)"));
    assert!(is_bloodweb_elevation_error("Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)"));
    assert!(is_bloodweb_elevation_error("Input blocked: run via run-admin.bat"));

    let collect_texts = |elevated: bool, blocked: bool, lang: UiLang| -> Vec<String> {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let palette = theme_palette(UiTheme::Graphite);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 260.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = draw_bloodweb_elevation_strip(ui, palette, lang, elevated, blocked, None);
            });
        });
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    };

    // Elevated process shows zero UAC banner clutter
    assert!(collect_texts(true, false, UiLang::Ru).is_empty());
    assert!(collect_texts(true, true, UiLang::En).is_empty());

    // Non-elevated idle shows compact subtle strip with secondary button
    let idle_ru = collect_texts(false, false, UiLang::Ru).join(" | ");
    assert!(idle_ru.contains("Запустить от администратора"), "missing idle RU UAC button: {idle_ru}");
    assert!(!idle_ru.contains("Клики заблокированы"), "idle state must not show alarm: {idle_ru}");

    // Non-elevated after UIPI click block escalates to clear warning + primary button
    let blocked_ru = collect_texts(false, true, UiLang::Ru).join(" | ");
    assert!(blocked_ru.contains("Клики заблокированы Windows"), "missing RU UIPI warning: {blocked_ru}");
    assert!(blocked_ru.contains("Перезапустить от администратора"), "missing RU primary relaunch button: {blocked_ru}");

    let blocked_en = collect_texts(false, true, UiLang::En).join(" | ");
    assert!(blocked_en.contains("Clicks blocked by Windows"), "missing EN UIPI warning: {blocked_en}");
    assert!(blocked_en.contains("Relaunch as Admin"), "missing EN primary relaunch button: {blocked_en}");
}

#[test]
fn settings_auto_calibrate_from_dbd_ini_button_syncs_and_updates_ui() {
    struct EnvRestore(Option<std::ffi::OsString>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.0 {
                Some(v) => std::env::set_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA", v),
                None => std::env::remove_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA"),
            }
        }
    }

    let temp_local = tempfile::tempdir().unwrap();
    let ini_dir = temp_local
        .path()
        .join("DeadByDaylight")
        .join("Saved")
        .join("Config")
        .join("WindowsClient");
    std::fs::create_dir_all(&ini_dir).unwrap();
    std::fs::write(
        ini_dir.join("GameUserSettings.ini"),
        "[/Script/DeadByDaylight.DBDGameUserSettings]\n\
         HUDScaleFactor=86\n\
         MenuScaleFactor=94\n\
         ResolutionSizeX=1920\n\
         ResolutionSizeY=1080\n\
         FullscreenMode=0\n",
    )
    .unwrap();
    let _restore = EnvRestore(std::env::var_os("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA"));
    std::env::set_var("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA", temp_local.path());

    let mut cfg = Config {
        ui_theme: UiTheme::Graphite,
        ui_lang: UiLang::Ru,
        hud_scale_pct: 100,
        ui_scale_pct: 100,
        ..Config::default()
    };
    cfg.fix();
    let mut app = make_test_app(cfg, Tab::Settings);
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(1200.0, 1400.0);
    let mut sim_time = 0.0_f64;

    let mut step = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| -> egui::FullOutput {
        sim_time += 0.04;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(sim_time),
            events,
            ..Default::default()
        };
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
        ctx.run(input, |ctx| {
            eframe::App::update(app, ctx, &mut frame);
        })
    };

    let _ = step(&mut app, Vec::new());
    let out = step(&mut app, Vec::new());
    let sync_btn = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Синхронизировать" => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .next()
        .expect("find 'Синхронизировать' Auto-Calibrate button in Settings");
    let pos = sync_btn.center();
    let _ = step(&mut app, vec![egui::Event::PointerMoved(pos)]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    let _ = step(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
    let after = step(&mut app, Vec::new());

    {
        let s = app.shared.read_or_recover();
        assert_eq!(s.cfg.hud_scale_pct, 86);
        assert_eq!(s.cfg.ui_scale_pct, 94);
        assert_eq!(s.cfg.game_render_width, 1920);
        assert_eq!(s.cfg.game_render_height, 1080);
    }
    let rendered = after
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        rendered.contains("Синхронизировано: HUD 86% · UI 94% · 1920×1080 · Fullscreen (WindowsClient)"),
        "expected synced summary readout in Settings UI, got: {rendered}"
    );
    app.dirty_cfg = false;
}
