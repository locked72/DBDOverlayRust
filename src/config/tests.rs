use super::*;


#[test]
fn settings_keep_the_theme_and_load_legacy_configs() {
    let legacy: Config = serde_json::from_str(r#"{"hud_scale_pct":90}"#).unwrap();
    assert_eq!(legacy.ui_theme, UiTheme::Graphite);
    let newer: Config = serde_json::from_str(r#"{"ui_theme":"other","hud_scale_pct":90}"#).unwrap();
    assert_eq!(newer.ui_theme, UiTheme::Graphite);
    let cfg = Config { ui_theme: UiTheme::LiquidGlass, ..legacy };
    let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(restored.ui_theme, UiTheme::LiquidGlass);
    assert_eq!(restored.ui_lang, UiLang::Ru);
    assert_eq!(restored.hud_scale_pct, 90);
    // Language must persist independently of theme (Graphite + EN, LiquidGlass + EN)
    let en_graphite = Config { ui_theme: UiTheme::Graphite, ui_lang: UiLang::En, ..Config::default() };
    let en_restored: Config = serde_json::from_str(&serde_json::to_string(&en_graphite).unwrap()).unwrap();
    assert_eq!(en_restored.ui_theme, UiTheme::Graphite);
    assert_eq!(en_restored.ui_lang, UiLang::En);
    let en_glass = Config { ui_theme: UiTheme::LiquidGlass, ui_lang: UiLang::En, ..Config::default() };
    let glass_restored: Config = serde_json::from_str(&serde_json::to_string(&en_glass).unwrap()).unwrap();
    assert_eq!(glass_restored.ui_theme, UiTheme::LiquidGlass);
    assert_eq!(glass_restored.ui_lang, UiLang::En);
}

#[test]
fn mode_profiles_switch_autosave_reset_and_preserve_global_settings() {
    // Legacy settings without profiles keep `active_profile = None` and preserve custom toggles.
    let mut cfg: Config = serde_json::from_str(r#"{"streak_current":12,"hud_scale_pct":85}"#).unwrap();
    cfg.fix();
    assert_eq!(cfg.active_profile, None);
    assert_eq!(cfg.streak_current, 12);
    cfg.ui_theme = UiTheme::LiquidGlass;
    cfg.ui_lang = UiLang::En;
    cfg.bw_priorities_by_char.insert("survivor:all".into(), vec!["brand_new_part".into()]);

    // 1. Public Survivor preset
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert_eq!(cfg.active_profile, Some(ModeProfileId::PublicSurvivor));
    assert!(cfg.map.enabled && cfg.tp_enabled && cfg.teammate_perks.enabled && cfg.ds.enabled);
    assert!(cfg.chase_timer.enabled && cfg.pablo_hex_tracker && !cfg.timer.enabled && !cfg.streak.enabled);

    // 2. Customize inside 1v1, switch away, and verify auto-save restores custom edits on return!
    cfg.switch_mode_profile(ModeProfileId::OneVOne);
    assert!(cfg.timer.enabled && cfg.map.enabled && !cfg.chase_timer.enabled && !cfg.tp_enabled && !cfg.ds.enabled);
    cfg.map.x = 320;
    cfg.map_corner_preset = 0;
    cfg.crosshair.enabled = true;

    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert!(cfg.map.enabled && cfg.ds.enabled && cfg.streak.enabled && cfg.crosshair.enabled);
    assert!(!cfg.tp_enabled && !cfg.chase_timer.enabled && !cfg.timer.enabled && !cfg.pablo_hex_tracker);

    // Return to 1v1 -> custom map position and crosshair toggle must survive!
    cfg.switch_mode_profile(ModeProfileId::OneVOne);
    assert_eq!(cfg.map.x, 320);
    assert_eq!(cfg.map_corner_preset, 0);
    assert!(cfg.crosshair.enabled && cfg.timer.enabled);

    // Global data never lost across switches
    assert_eq!(cfg.streak_current, 12);
    assert_eq!(cfg.ui_theme, UiTheme::LiquidGlass);
    assert_eq!(cfg.ui_lang, UiLang::En);
    assert_eq!(cfg.bw_priorities_by_char.get("survivor:all").unwrap(), &vec!["brand_new_part".to_string()]);

    // Round-trip serialization preserves customized profiles
    cfg.sync_active_profile_snapshot();
    let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(restored.active_profile, Some(ModeProfileId::OneVOne));
    assert_eq!(restored.mode_profiles.get(&ModeProfileId::OneVOne).unwrap().map.x, 320);

    // Reset restores clean preset defaults
    cfg.reset_mode_profile(ModeProfileId::OneVOne);
    assert_eq!(cfg.map.x, 0);
    assert_eq!(cfg.map_corner_preset, 1);
    assert!(!cfg.crosshair.enabled && cfg.timer.enabled && cfg.map.enabled);
}

#[test]
fn per_profile_map_auto_show_and_hidden_stay_independent_between_killer_and_survivor() {
    let mut cfg = Config::default();
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert!(cfg.map_auto_show_on_detect);
    assert!(!cfg.map_hidden);

    // Disable "Auto-show on new map" and hide map on Killer -> must NOT leak to Survivor!
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    cfg.map_auto_show_on_detect = false;
    cfg.map_hidden = true;
    cfg.ds_style = 1;

    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert!(cfg.map_auto_show_on_detect, "Survivor must keep auto-show enabled when Killer turns it off");
    assert!(!cfg.map_hidden, "Survivor must keep map visible when Killer hides it");
    assert_eq!(cfg.ds_style, 0, "DS style must stay independent per profile");

    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert!(!cfg.map_auto_show_on_detect, "Killer must remember auto-show disabled after switching back");
    assert!(cfg.map_hidden, "Killer must remember hidden map after switching back");
    assert_eq!(cfg.ds_style, 1);
}

#[test]
fn config_save_load_isolates_tests_rotates_backup_and_recovers_from_corrupt_or_bom() {
    // 1. Test runs must NEVER resolve to the real user's %APPDATA%\DBDOverlaySuite!
    let test_dir = Config::app_dir();
    if let Ok(real_appdata) = std::env::var("APPDATA") {
        let real_dir = PathBuf::from(real_appdata).join("DBDOverlaySuite");
        assert_ne!(test_dir, real_dir, "Unit tests must never touch real user APPDATA settings.json!");
    }

    // 2. Round-trip save -> second save rotates valid backup -> corrupt main file recovers from .bak!
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    let mut cfg = Config::default();
    cfg.hud_scale_pct = 85;
    cfg.streak_current = 42;
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    cfg.map_auto_show_on_detect = false;
    cfg.save_to(&path).unwrap();

    // Second save creates last-known-good settings.json.bak
    cfg.streak_current = 43;
    cfg.save_to(&path).unwrap();
    assert!(path.with_extension("json.bak").exists());

    // Truncate/corrupt settings.json -> load_from MUST recover from settings.json.bak (NOT reset to default!)
    fs::write(&path, "{truncated corrupt json").unwrap();
    let recovered = Config::load_from(&path);
    assert_eq!(recovered.hud_scale_pct, 85, "Corrupt settings.json must recover from valid .bak!");
    assert_eq!(recovered.streak_current, 42);
    assert!(!recovered.map_auto_show_on_detect);

    // 3. UTF-8 BOM + unknown profile key + legacy profile migration must parse cleanly!
    let legacy_bom = "\u{FEFF}{\"hud_scale_pct\":90,\"map_auto_show_on_detect\":false,\"active_profile\":\"public_killer\",\"mode_profiles\":{\"public_killer\":{\"map\":{\"enabled\":true}},\"future_v9_mode\":{\"map\":{\"enabled\":true}}}}";
    fs::write(&path, legacy_bom).unwrap();
    let migrated = Config::load_from(&path);
    assert_eq!(migrated.hud_scale_pct, 90);
    assert_eq!(migrated.active_profile, Some(ModeProfileId::PublicKiller));
    assert!(!migrated.map_auto_show_on_detect);
    assert!(!migrated.mode_profiles.get(&ModeProfileId::PublicKiller).unwrap().map_auto_show_on_detect);
}

#[test]
fn backup_ignores_corrupt_scalar_and_recovery_preserves_valid_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("custom.cfg");
    let bak_path = Config::sidecar_path(&cfg_path, ".bak");

    // 1. Save a valid config with custom profile settings
    let mut good = Config::default();
    good.active_profile = Some(ModeProfileId::PublicSurvivor);
    good.map_auto_show_on_detect = false;
    good.save_to(&cfg_path).unwrap();
    // Second save rotates valid first config into custom.cfg.bak
    good.hud_scale_pct = 85;
    good.save_to(&cfg_path).unwrap();
    assert!(bak_path.exists(), "sidecar .bak must append to arbitrary extension");

    // 2. Corrupt main file with JSON scalar `null` and save again: MUST NOT overwrite valid .bak!
    std::fs::write(&cfg_path, "null").unwrap();
    let mut next = Config::default();
    next.hud_scale_pct = 90;
    next.save_to(&cfg_path).unwrap();
    let bak_text = std::fs::read_to_string(&bak_path).unwrap();
    assert!(bak_text.contains("\"hud_scale_pct\""), "scalar `null` must never overwrite valid .bak!");

    // 3. Unknown active_profile + 1 broken field inside one mode_profile recovers all other profiles cleanly!
    good.sync_active_profile_snapshot();
    let mut raw = serde_json::to_value(good.clone()).unwrap();
    raw["active_profile"] = serde_json::json!("future_profile_v9");
    raw["mode_profiles"]["public_killer"] = serde_json::json!({ "map_auto_show_on_detect": "NOT_A_BOOL" });
    let parsed = Config::parse_resilient(&raw.to_string()).unwrap();
    assert!(parsed.active_profile.is_none());
    assert_eq!(
        parsed.mode_profiles.get(&ModeProfileId::PublicSurvivor).map(|p| p.map_auto_show_on_detect),
        Some(false),
        "1 corrupt field inside public_killer must NOT wipe public_survivor profile!"
    );
}

#[test]
fn streak_session_rate_handles_undo_reset_and_old_settings() {
    let mut cfg: Config = serde_json::from_str(r#"{"streak_theme":3,"streak_world_record":73}"#).unwrap();
    assert_eq!(cfg.streak_role(), StreakRole::Killer);
    assert_eq!(cfg.streak_solo_heading, "KILLER STREAK");
    assert_eq!(cfg.streak_title, "4K STREAK");
    // Switching Killer -> Survivor -> Killer keeps role-appropriate default titles & captions.
    cfg.switch_streak_role(StreakRole::Survivor);
    assert_eq!(cfg.streak_solo_heading, "SURVIVOR STREAK");
    assert_eq!(cfg.streak_title, "SOLO Q STREAK");
    cfg.switch_streak_role(StreakRole::Killer);
    assert_eq!(cfg.streak_solo_heading, "KILLER STREAK");
    assert_eq!(cfg.streak_title, "4K STREAK");
    assert_eq!(cfg.session_win_rate(), 0);
    cfg.streak_win();
    assert_eq!(cfg.session_win_rate(), 100);
    cfg.streak_loss();
    assert_eq!(cfg.session_win_rate(), 50);
    cfg.streak_win();
    assert_eq!(cfg.session_win_rate(), 67);
    assert!(cfg.undo_streak_win());
    assert_eq!(cfg.session_win_rate(), 50);
    cfg.streak_win();
    cfg.session_wins = 0;
    cfg.session_losses = 0;
    assert!(cfg.undo_streak_win());
    assert_eq!(cfg.session_wins, 0);
    assert_eq!(cfg.session_win_rate(), 0);
    cfg.streak_solo_heading = "Моя серия".into();
    cfg.session_wins = i32::MAX;
    cfg.session_losses = i32::MAX;
    let saved: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(saved.streak_solo_heading, "Моя серия");
    assert_eq!(saved.session_win_rate(), 50);
    assert_eq!(saved.streak_world_record, 73);
}

#[test]
fn streak_roles_keep_legacy_totals_once_and_round_trip_both_sides() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, r#"{
        "streak_character":"The Blight (Мор)", "streak_title":"4K",
        "streak_solo_heading":"Моя серия", "streak_current":4, "streak_best":14,
        "streak_world_record":91, "session_wins":8, "session_losses":2,
        "streak_portrait_path":"my-blight.png", "active_profile":"public_killer"
    }"#).unwrap();
    let mut cfg = Config::load_from(&file);
    assert_eq!(cfg.streak_role(), StreakRole::Killer);
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert_eq!(cfg.streak_role(), StreakRole::Survivor);
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.streak_world_record), (0, 0, 0));
    assert_eq!((cfg.session_wins, cfg.session_losses), (0, 0));
    assert!(cfg.streak_portrait_path.is_empty());
    cfg.streak_loss();
    cfg.streak_win();
    cfg.select_streak_character("Surv: Meg Thomas (Мэг)");
    cfg.streak_win();
    cfg.streak_title = "Побеги".into();
    cfg.streak_solo_heading = "Дуо".into();
    cfg.streak_world_record = 55;
    assert_eq!(cfg.session_win_rate(), 67);
    cfg.save_to(&file).unwrap();

    let mut cfg = Config::load_from(&file);
    assert_eq!(cfg.streak_character, "Surv: Meg Thomas (Мэг)");
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.streak_world_record), (4, 14, 91));
    assert_eq!((cfg.session_wins, cfg.session_losses, cfg.session_win_rate()), (8, 2, 80));
    assert_eq!(cfg.streak_title, "4K");
    assert_eq!(cfg.streak_solo_heading, "Моя серия");
    assert_eq!(cfg.streak_portrait_path, "my-blight.png");
    assert!(cfg.undo_streak_win());
    cfg.reset_streak_session();
    cfg.save_to(&file).unwrap();

    let mut cfg = Config::load_from(&file);
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.session_win_rate()), (3, 14, 0));
    cfg.switch_streak_role(StreakRole::Survivor);
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.streak_world_record), (2, 2, 55));
    assert_eq!((cfg.session_wins, cfg.session_losses, cfg.session_win_rate()), (2, 1, 67));
    assert_eq!(cfg.streak_title, "Побеги");
    assert_eq!(cfg.streak_solo_heading, "Дуо");
    assert_eq!(cfg.streak_character, "Surv: Meg Thomas (Мэг)");
    // The public profile was already active before the manual role override.
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert_eq!((cfg.streak_current, cfg.session_wins, cfg.session_losses), (3, 0, 0));
}

#[test]
fn streak_roles_follow_portraits_and_leave_neutral_profiles_on_the_last_role() {
    let mut cfg = Config::parse_resilient(r#"{
        "streak_character":"Survivor (Escape Streak)", "session_wins":3, "session_losses":1,
        "streak_current":2, "streak_best":6, "streak_theme":3
    }"#).unwrap();
    assert_eq!(cfg.streak_solo_heading, "SURVIVOR STREAK");
    cfg.select_streak_character("Surv: Dwight Fairfield (Дуайт)");
    assert_eq!(cfg.session_win_rate(), 75);
    cfg.switch_mode_profile(ModeProfileId::OneVOne);
    assert_eq!(cfg.streak_role(), StreakRole::Survivor);
    cfg.select_streak_character("All Killers (Общий)");
    assert_eq!((cfg.streak_current, cfg.session_win_rate()), (0, 0));
    cfg.streak_win();
    cfg.select_streak_character("The Oni (Они)");
    assert_eq!(cfg.streak_current, 1);
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.session_win_rate()), (2, 6, 75));
    cfg.select_streak_character("Survivor (Escape Streak)");
    cfg.switch_streak_role(StreakRole::Survivor);
    assert_eq!(cfg.session_win_rate(), 75);
    // A malformed unrelated setting must not drop the inactive role during recovery.
    let mut raw = serde_json::to_value(&cfg).unwrap();
    raw["hud_scale_pct"] = serde_json::json!("invalid");
    let mut restored = Config::parse_resilient(&raw.to_string()).unwrap();
    restored.switch_mode_profile(ModeProfileId::PublicKiller);
    assert_eq!(restored.streak_character, "The Oni (Они)");
    assert_eq!((restored.streak_current, restored.session_win_rate()), (1, 100));
}

#[test]
fn tutorial_prompt_seen_only_triggers_on_true_first_run_and_survives_upgrades_and_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    // 1. Brand-new install (no settings.json, no .bak): tutorial must be offered (`false`).
    let fresh = Config::load_from(&path);
    assert!(
        !fresh.tutorial_prompt_seen,
        "fresh install with no settings file must leave tutorial_prompt_seen = false"
    );

    // 2. Once user sees/dismisses/starts the tutorial, saving persists `true` across reloads
    //    and across mode profile switches/resets.
    let mut seen = fresh;
    seen.tutorial_prompt_seen = true;
    seen.switch_mode_profile(ModeProfileId::PublicSurvivor);
    seen.reset_mode_profile(ModeProfileId::PublicSurvivor);
    assert!(seen.tutorial_prompt_seen, "profile reset must never clear tutorial_prompt_seen");
    seen.save_to(&path).unwrap();
    let reloaded = Config::load_from(&path);
    assert!(reloaded.tutorial_prompt_seen, "saved tutorial_prompt_seen=true must persist across reloads");

    // 3. Existing user upgrading from an older version (settings.json exists without the key):
    //    must migrate to `true` so existing users are NEVER re-prompted after an update!
    let legacy_path = dir.path().join("legacy.json");
    fs::write(&legacy_path, r#"{"hud_scale_pct":90,"ui_theme":"liquid_glass"}"#).unwrap();
    let upgraded = Config::load_from(&legacy_path);
    assert!(
        upgraded.tutorial_prompt_seen,
        "existing pre-tutorial settings.json must migrate tutorial_prompt_seen to true"
    );
    assert_eq!(upgraded.hud_scale_pct, 90);
    assert_eq!(upgraded.ui_theme, UiTheme::LiquidGlass);

    // 4. Explicit `"tutorial_prompt_seen": false` in JSON must be respected (e.g. saved mid-offer).
    let explicit_false_path = dir.path().join("explicit_false.json");
    fs::write(&explicit_false_path, r#"{"tutorial_prompt_seen":false,"ui_lang":"en"}"#).unwrap();
    let explicit_false = Config::load_from(&explicit_false_path);
    assert!(!explicit_false.tutorial_prompt_seen);
    assert_eq!(explicit_false.ui_lang, UiLang::En);

    // 5. Corrupt settings.json with no .bak (user already ran app before): fallback must NOT nag tutorial.
    let corrupt_path = dir.path().join("corrupt.json");
    fs::write(&corrupt_path, "{broken json").unwrap();
    let corrupt_recovered = Config::load_from(&corrupt_path);
    assert!(
        corrupt_recovered.tutorial_prompt_seen,
        "corrupt existing settings.json fallback must not treat existing user as first-run"
    );

    // 6. Field-by-field recovery on an existing config with one bad field preserves tutorial_prompt_seen=true.
    let partial_bad = r#"{"hud_scale_pct":"oops","ui_lang":"en"}"#;
    let recovered = Config::parse_resilient(partial_bad).unwrap();
    assert!(recovered.tutorial_prompt_seen);
    assert_eq!(recovered.ui_lang, UiLang::En);

    // 7. Corrupt non-boolean `tutorial_prompt_seen` in an existing settings file must still recover to true.
    let bad_flag = r#"{"tutorial_prompt_seen":"not_a_bool","hud_scale_pct":88}"#;
    let recovered_flag = Config::parse_resilient(bad_flag).unwrap();
    assert!(
        recovered_flag.tutorial_prompt_seen,
        "corrupt tutorial_prompt_seen in existing settings must recover to true"
    );
    assert_eq!(recovered_flag.hud_scale_pct, 88);
}

#[test]
fn legacy_stream_profile_and_show_recommendations_migrate_and_persist_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    // 1. Existing user settings with removed `"stream"` active_profile & snapshot and no `show_recommendations`
    //    must load cleanly without losing top-level overlay toggles, other profiles, or defaults.
    let legacy_stream = r#"{
        "hud_scale_pct": 85,
        "streak": { "enabled": true, "x": 120, "y": 40, "scale": 110, "opacity": 95 },
        "active_profile": "stream",
        "mode_profiles": {
            "stream": { "streak": { "enabled": true }, "exclude_from_capture": false },
            "public_survivor": { "map": { "x": 210, "y": 15, "scale": 100, "opacity": 92, "enabled": true } }
        }
    }"#;
    fs::write(&path, legacy_stream).unwrap();
    let mut migrated = Config::load_from(&path);
    assert_eq!(migrated.active_profile, None, "removed Stream active_profile must migrate to None");
    assert_eq!(migrated.hud_scale_pct, 85);
    assert!(migrated.streak.enabled && migrated.streak.x == 120);
    assert_eq!(
        migrated.mode_profiles.get(&ModeProfileId::PublicSurvivor).map(|p| p.map.x),
        Some(210),
        "remaining valid profiles must be preserved when dropping removed Stream profile"
    );
    assert_eq!(migrated.mode_profiles.len(), 1);
    assert!(migrated.show_recommendations, "missing show_recommendations must default to true");

    // 2. Disabling recommendations persists across save/load and survives profile switches/resets.
    migrated.show_recommendations = false;
    migrated.switch_mode_profile(ModeProfileId::PublicSurvivor);
    migrated.reset_mode_profile(ModeProfileId::PublicSurvivor);
    assert!(!migrated.show_recommendations, "profile reset must never re-enable show_recommendations");
    migrated.save_to(&path).unwrap();
    let reloaded = Config::load_from(&path);
    assert!(!reloaded.show_recommendations, "show_recommendations=false must persist across reloads");

    // 3. Corrupt non-boolean show_recommendations recovers to true without losing other fields.
    let bad_rec = r#"{"show_recommendations":"nope","hud_scale_pct":92}"#;
    let recovered = Config::parse_resilient(bad_rec).unwrap();
    assert!(recovered.show_recommendations);
    assert_eq!(recovered.hud_scale_pct, 92);
}

#[test]
fn app_ui_scale_defaults_to_auto_persists_all_presets_and_survives_unknown_or_corrupt_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    // 1. Legacy settings without `app_ui_scale` default to `Auto` while keeping in-game `ui_scale_pct` untouched.
    fs::write(&path, r#"{"ui_scale_pct":90,"hud_scale_pct":85}"#).unwrap();
    let legacy = Config::load_from(&path);
    assert_eq!(legacy.app_ui_scale, AppUiScale::Auto);
    assert_eq!(legacy.ui_scale_pct, 90);
    assert_eq!(legacy.hud_scale_pct, 85);

    // 2. Round-trip persistence for every preset (`Auto`, `90%`..`150%`) without touching DBD `ui_scale_pct`.
    for scale in AppUiScale::ALL {
        let cfg = Config {
            app_ui_scale: scale,
            ui_scale_pct: 95,
            ..Config::default()
        };
        cfg.save_to(&path).unwrap();
        let loaded = Config::load_from(&path);
        assert_eq!(loaded.app_ui_scale, scale);
        assert_eq!(loaded.ui_scale_pct, 95);
    }

    // 3. Mode profile switches & resets never alter global `app_ui_scale`.
    let mut cfg = Config {
        app_ui_scale: AppUiScale::Pct125,
        ..Config::default()
    };
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    cfg.reset_mode_profile(ModeProfileId::PublicKiller);
    assert_eq!(cfg.app_ui_scale, AppUiScale::Pct125);

    // 4. Unknown future preset string falls back cleanly to `Auto`.
    let future = Config::parse_resilient(r#"{"app_ui_scale":"175","hud_scale_pct":88}"#).unwrap();
    assert_eq!(future.app_ui_scale, AppUiScale::Auto);
    assert_eq!(future.hud_scale_pct, 88);

    // 5. Wrong JSON type (integer instead of string) recovers to `Auto` without losing other settings.
    let corrupt = Config::parse_resilient(r#"{"app_ui_scale":125,"ui_lang":"en","hud_scale_pct":91}"#).unwrap();
    assert_eq!(corrupt.app_ui_scale, AppUiScale::Auto);
    assert_eq!(corrupt.ui_lang, UiLang::En);
    assert_eq!(corrupt.hud_scale_pct, 91);
}

#[test]
fn overlay_position_slots_detect_reset_individually_and_sync_active_profile() {
    let mut cfg = Config::default();
    assert_eq!(cfg.custom_overlay_position_count(), 0);
    for slot in OverlayPosSlot::ALL {
        assert!(!cfg.is_overlay_position_custom(slot), "{slot:?} should start default");
        assert!(!slot.label(UiLang::Ru).is_empty());
        assert!(!slot.label(UiLang::En).is_empty());
        assert!(!cfg.reset_overlay_position(slot), "resetting default {slot:?} should be no-op");
    }

    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    cfg.map.x = 420;
    cfg.map.y = 180;
    cfg.map_corner_preset = 0;
    cfg.ds.x = 640;
    cfg.ds.y = 320;
    cfg.ds_position_mode = 2;
    cfg.streak.x = 900;
    cfg.streak.y = 120;
    cfg.streak_anchor_right = false;
    cfg.hex_x = 1200;
    cfg.hex_y = 260;
    cfg.timer.x = 500;
    cfg.timer.y = 40;
    cfg.chase_timer.x = 510;
    cfg.chase_timer.y = 80;
    cfg.teammate_perks.x = 220;
    cfg.teammate_perks.y = 410;
    cfg.swf_party.x = 1400;
    cfg.swf_party.y = 600;
    assert_eq!(cfg.custom_overlay_position_count(), OverlayPosSlot::ALL.len());

    // Resetting a single slot leaves all other custom positions intact and syncs active profile.
    assert!(cfg.reset_overlay_position(OverlayPosSlot::Map));
    assert!(!cfg.is_overlay_position_custom(OverlayPosSlot::Map));
    assert_eq!(cfg.map.x, 0);
    assert_eq!(cfg.map.y, 0);
    assert_eq!(cfg.map_corner_preset, 1);
    assert_eq!(cfg.custom_overlay_position_count(), OverlayPosSlot::ALL.len() - 1);
    assert!(cfg.is_overlay_position_custom(OverlayPosSlot::Ds));
    let prof_snap = cfg.mode_profiles.get(&ModeProfileId::PublicSurvivor).unwrap();
    assert_eq!(prof_snap.map_corner_preset, 1);
    assert_eq!(prof_snap.ds.x, 640);

    // Resetting all slots restores every overlay cleanly and updates active profile snapshot.
    cfg.reset_overlay_positions();
    assert_eq!(cfg.custom_overlay_position_count(), 0);
    for slot in OverlayPosSlot::ALL {
        assert!(!cfg.is_overlay_position_custom(slot), "{slot:?} should be default after reset_all");
    }
    let prof_after = cfg.mode_profiles.get(&ModeProfileId::PublicSurvivor).unwrap();
    assert_eq!(prof_after.ds_position_mode, 0);
    assert_eq!(prof_after.ds.x, -1);
    assert!(prof_after.streak_anchor_right);
    assert_eq!(prof_after.streak_right_margin, 16);

    // Stale coordinates left over after switching back to a default preset must NOT falsely count as moved!
    cfg.map.x = 340;
    cfg.map.y = 140;
    cfg.map_corner_preset = 1; // Top-Left default ignores map.x/y
    cfg.ds.x = 720;
    cfg.ds.y = 290;
    cfg.ds_position_mode = 0; // Left of Portraits default ignores ds.x/y
    cfg.streak.x = 900;
    cfg.streak.y = -1;
    cfg.streak_anchor_right = true;
    cfg.streak_right_margin = 16; // Anchored right ignores streak.x
    assert!(!cfg.is_overlay_position_custom(OverlayPosSlot::Map));
    assert!(!cfg.is_overlay_position_custom(OverlayPosSlot::Ds));
    assert!(!cfg.is_overlay_position_custom(OverlayPosSlot::Streak));
    assert_eq!(cfg.custom_overlay_position_count(), 0);
    // Streak Y override under right anchor IS still custom.
    cfg.streak.y = 88;
    assert!(cfg.is_overlay_position_custom(OverlayPosSlot::Streak));
    assert_eq!(cfg.custom_overlay_position_count(), 1);
    assert!(cfg.reset_overlay_position(OverlayPosSlot::Streak));
    assert_eq!(cfg.streak.x, -1);
    assert_eq!(cfg.streak.y, -1);
}

#[test]
fn quiet_graphite_theme_and_new_fields_persist_with_legacy_compatibility() {
    // Legacy JSON without new fields keeps default Graphite, pablo_dim_idle = true, streak_compact = false.
    let legacy: Config = serde_json::from_str(r#"{"streak_theme":3,"hud_scale_pct":90}"#).unwrap();
    assert_eq!(legacy.ui_theme, UiTheme::Graphite);
    assert!(!legacy.ui_theme.is_quiet() && !legacy.ui_theme.is_glass());
    assert!(legacy.pablo_dim_idle);
    assert!(!legacy.streak_compact);
    assert_eq!(legacy.streak_theme, 3);

    // Round-trip QuietGraphite + toggles + preserved Solo Q setting across theme switch
    let mut cfg = legacy;
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.pablo_dim_idle = false;
    cfg.streak_compact = true;
    cfg.fix();
    assert!(cfg.ui_theme.is_quiet() && !cfg.ui_theme.is_glass());
    assert_eq!(cfg.streak_theme, 3, "QuietGraphite must never destroy saved streak_theme");

    let json = serde_json::to_string(&cfg).unwrap();
    assert!(json.contains("\"quiet_graphite\""));
    let restored: Config = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.ui_theme, UiTheme::QuietGraphite);
    assert!(!restored.pablo_dim_idle);
    assert!(restored.streak_compact);
    assert_eq!(restored.streak_theme, 3);

    // Profile snapshot preserves pablo_dim_idle and streak_compact independently
    let mut prof_cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ..Config::default()
    };
    prof_cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    prof_cfg.pablo_dim_idle = false;
    prof_cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert!(prof_cfg.pablo_dim_idle);
    prof_cfg.streak_compact = true;
    prof_cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert!(!prof_cfg.pablo_dim_idle);
    assert!(!prof_cfg.streak_compact);
    prof_cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert!(prof_cfg.streak_compact);
}

#[test]
fn dbd_ini_parses_standard_ue5_scales_resolution_and_fullscreen() {
    let raw = "\u{FEFF}[/Script/DeadByDaylight.DBDGameUserSettings]\r\n\
        HUDScaleFactor=90\r\n\
        MenuScaleFactor=105.000000\r\n\
        ResolutionSizeX=1920\r\n\
        ResolutionSizeY=1080\r\n\
        FullscreenMode=0\r\n";
    let parsed = super::parse_dbd_ini(
        raw,
        std::path::PathBuf::from(r"C:\Test\WindowsClient\GameUserSettings.ini"),
        "WindowsClient".into(),
    )
    .expect("valid DBD GameUserSettings.ini should parse");
    assert_eq!(parsed.hud_scale_pct, Some(90));
    assert_eq!(parsed.ui_scale_pct, Some(105));
    assert_eq!(parsed.effective_hud_scale(), 90);
    assert_eq!(parsed.effective_ui_scale(), 105);
    assert_eq!(parsed.resolution, Some((1920, 1080)));
    assert_eq!(parsed.fullscreen_mode, Some(0));
    let summary_ru = parsed.summary(UiLang::Ru);
    assert!(summary_ru.contains("HUD 90%"));
    assert!(summary_ru.contains("UI 105%"));
    assert!(summary_ru.contains("1920×1080"));
    assert!(summary_ru.contains("WindowsClient"));
}

#[test]
fn dbd_ini_handles_fraction_scales_clamping_fallback_res_and_omitted_defaults() {
    // Normalized fractions (0.85 -> 85%) + out-of-range clamping + LastUserConfirmedResolution fallback
    let raw = "[/Script/DeadByDaylight.DBDGameUserSettings]\n\
        hudscalefactor=0.85\n\
        menuscalefactor=140\n\
        ResolutionSizeX=0\n\
        ResolutionSizeY=0\n\
        LastUserConfirmedResolutionSizeX=1440\n\
        LastUserConfirmedResolutionSizeY=1080\n";
    let parsed = super::parse_dbd_ini(raw, std::path::PathBuf::from("ini"), "EGS".into()).unwrap();
    assert_eq!(parsed.hud_scale_pct, Some(85));
    assert_eq!(parsed.ui_scale_pct, Some(105)); // clamped to 70..=105
    assert_eq!(parsed.resolution, Some((1440, 1080)));

    // Section-recognized DBD INI with omitted HUD/UI scale defaults safely to 100%
    let minimal = "[/Script/DeadByDaylight.DBDGameUserSettings]\nFullscreenMode=0\n";
    let def_parsed = super::parse_dbd_ini(minimal, std::path::PathBuf::from("ini"), "WinGDK".into()).unwrap();
    assert_eq!(def_parsed.hud_scale_pct, None);
    assert_eq!(def_parsed.ui_scale_pct, None);
    assert_eq!(def_parsed.effective_hud_scale(), 100);
    assert_eq!(def_parsed.effective_ui_scale(), 100);

    // DBDGameUserSettings section wins over generic Engine section even if Engine appears later
    let multi_sec = "[/Script/DeadByDaylight.DBDGameUserSettings]\nHUDScaleFactor=82\n\
        [/Script/Engine.GameUserSettings]\nHUDScaleFactor=99\n";
    let sec_parsed = super::parse_dbd_ini(multi_sec, std::path::PathBuf::from("ini"), "WindowsClient".into()).unwrap();
    assert_eq!(sec_parsed.hud_scale_pct, Some(82));

    // Unrelated non-DBD INI returns None
    let junk = "[OtherApp]\nFoo=Bar\n";
    assert!(super::parse_dbd_ini(junk, std::path::PathBuf::from("junk.ini"), "WindowsClient".into()).is_none());
}

#[test]
fn dbd_ini_finds_newest_across_client_variants_and_applies_without_clobbering_viewport_mode() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_root = dir.path().join("DeadByDaylight").join("Saved").join("Config");
    let legacy = cfg_root.join("WindowsNoEditor");
    let egs = cfg_root.join("EGS");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::create_dir_all(&egs).unwrap();

    let legacy_ini = legacy.join("GameUserSettings.ini");
    std::fs::write(
        &legacy_ini,
        "[/Script/DeadByDaylight.DBDGameUserSettings]\nHUDScaleFactor=75\nMenuScaleFactor=80\n",
    )
    .unwrap();
    // Ensure EGS INI has a strictly newer mtime than legacy WindowsNoEditor
    std::thread::sleep(std::time::Duration::from_millis(25));
    let egs_ini = egs.join("GameUserSettings.ini");
    std::fs::write(
        &egs_ini,
        "[/Script/DeadByDaylight.DBDGameUserSettings]\nHUDScaleFactor=88\nMenuScaleFactor=96\nResolutionSizeX=1440\nResolutionSizeY=1080\nFullscreenMode=0\n",
    )
    .unwrap();

    let found_dir = super::find_dbd_config_dir_in(dir.path()).unwrap();
    assert_eq!(found_dir, egs);
    let parsed = super::read_dbd_ini_in(dir.path()).unwrap();
    assert_eq!(parsed.variant, "EGS");
    assert_eq!(parsed.effective_hud_scale(), 88);
    assert_eq!(parsed.effective_ui_scale(), 96);

    let mut cfg = Config {
        game_viewport_mode: GameViewportMode::Auto,
        ..Config::default()
    };
    assert!(parsed.apply_to_config(&mut cfg));
    assert_eq!(cfg.hud_scale_pct, 88);
    assert_eq!(cfg.ui_scale_pct, 96);
    assert_eq!(cfg.game_render_width, 1440);
    assert_eq!(cfg.game_render_height, 1080);
    assert_eq!(cfg.game_viewport_mode, GameViewportMode::Auto);
    // Idempotent second apply returns false
    assert!(!parsed.apply_to_config(&mut cfg));
}

#[test]
fn dbd_ini_first_run_auto_calibration_applies_only_when_no_saved_config_exists() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("settings.json");
    let local_app = dir.path().join("localappdata");
    let win_client = local_app
        .join("DeadByDaylight")
        .join("Saved")
        .join("Config")
        .join("WindowsClient");
    std::fs::create_dir_all(&win_client).unwrap();
    std::fs::write(
        win_client.join("GameUserSettings.ini"),
        "[/Script/DeadByDaylight.DBDGameUserSettings]\nHUDScaleFactor=83\nMenuScaleFactor=92\n",
    )
    .unwrap();

    // Fresh install (no settings.json, no settings.json.bak) auto-calibrates from DBD INI
    let fresh = Config::load_from_with_dbd_local(&cfg_path, Some(&local_app));
    assert_eq!(fresh.hud_scale_pct, 83);
    assert_eq!(fresh.ui_scale_pct, 92);

    // Existing saved settings.json must NEVER be silently overwritten by DBD INI
    let custom = Config {
        hud_scale_pct: 77,
        ui_scale_pct: 100,
        ..Config::default()
    };
    custom.save_to(&cfg_path).unwrap();
    let loaded = Config::load_from_with_dbd_local(&cfg_path, Some(&local_app));
    assert_eq!(loaded.hud_scale_pct, 77);
    assert_eq!(loaded.ui_scale_pct, 100);
}

#[test]
fn streak_characters_for_role_strictly_separates_killers_and_survivors() {
    let killers: Vec<&str> = crate::small_overlays::streak_characters_for_role(StreakRole::Killer).collect();
    let survivors: Vec<&str> = crate::small_overlays::streak_characters_for_role(StreakRole::Survivor).collect();

    assert_eq!(killers.len() + survivors.len(), crate::small_overlays::POPULAR_CHARACTERS.len());
    assert!(killers.contains(&"All Killers (Общий)"));
    assert!(killers.contains(&"The Blight (Мор)"));
    assert!(killers.iter().all(|c| StreakRole::for_character(c) == StreakRole::Killer));
    assert!(!killers.iter().any(|c| c.starts_with("Surv:") || c.starts_with("Survivor")));

    assert!(survivors.contains(&"Survivor (Escape Streak)"));
    assert!(survivors.contains(&"Surv: Dwight Fairfield (Дуайт)"));
    assert!(survivors.iter().all(|c| StreakRole::for_character(c) == StreakRole::Survivor));
    assert!(!survivors.iter().any(|c| c.starts_with("The ") || *c == "All Killers (Общий)"));
}

#[test]
fn overlay_positions_snapshot_captures_and_restores_all_slots_and_anchors() {
    let mut cfg = Config::default();
    assert!(!cfg.any_overlay_position_custom());

    cfg.map.x = 340;
    cfg.map.y = 140;
    cfg.map_corner_preset = 0;
    cfg.timer.x = 510;
    cfg.timer.y = 64;
    cfg.chase_timer.x = 610;
    cfg.chase_timer.y = 120;
    cfg.hex_x = 1420;
    cfg.hex_y = 220;
    cfg.ds.x = 720;
    cfg.ds.y = 290;
    cfg.ds_position_mode = 2;
    cfg.teammate_perks.x = 110;
    cfg.teammate_perks.y = 520;
    cfg.streak.x = 980;
    cfg.streak.y = 88;
    cfg.streak_anchor_right = false;
    cfg.streak_right_margin = 44;
    cfg.swf_party.x = 1320;
    cfg.swf_party.y = 480;

    cfg.tp_position_mode = 0; // Left of portraits
    assert!(cfg.any_overlay_position_custom());
    assert_eq!(cfg.custom_overlay_position_count(), OverlayPosSlot::ALL.len());

    let snap = cfg.snapshot_overlay_positions();
    cfg.reset_overlay_positions();
    cfg.tp_position_mode = 1; // Switch to Right of names after reset
    assert!(snap.differs_on_slot(&cfg, OverlayPosSlot::TeammatePerks));
    assert!(!cfg.any_overlay_position_custom());
    assert_eq!(cfg.custom_overlay_position_count(), 0);

    assert!(cfg.restore_overlay_positions(&snap));
    assert_eq!(cfg.snapshot_overlay_positions(), snap);
    assert_eq!(cfg.tp_position_mode, 0);
    assert_eq!(cfg.custom_overlay_position_count(), OverlayPosSlot::ALL.len());
    assert_eq!(cfg.map_corner_preset, 0);
    assert_eq!(cfg.ds_position_mode, 2);
    assert!(!cfg.streak_anchor_right);
    assert_eq!(cfg.streak_right_margin, 44);

    // Second restore with identical layout is an idempotent no-op.
    assert!(!cfg.restore_overlay_positions(&snap));
}

#[test]
fn legacy_overlay_tools_settings_migrate_to_google_ui_preserving_all_user_data() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let legacy_json = r#"{
        "ui_theme": "overlay_tools",
        "ui_lang": "en",
        "app_ui_scale": "125",
        "hud_scale_pct": 85,
        "ui_scale_pct": 92,
        "accent_index": 22,
        "only_when_dbd_active": true,
        "exclude_from_capture": true,
        "last_tab": "event_timers",
        "tutorial_prompt_seen": true,
        "player1": "Alice",
        "player2": "Bob",
        "ot_timer_theme": 5,
        "timer_name_bg": 2,
        "timer_sub60_compact": false,
        "timer_show_history": true,
        "ot_streak_theme": 4,
        "streak_character": "The Nurse (Медсестра)",
        "streak_title": "NURSE 4K",
        "streak_current": 19,
        "streak_best": 44,
        "streak_world_record": 500,
        "session_wins": 7,
        "session_losses": 2,
        "streak_theme": 3,
        "streak_anchor_right": false,
        "streak_right_margin": 32,
        "other_role_streak": {
            "character": "Surv: Meg Thomas (Мэг)",
            "portrait_path": "",
            "title": "SOLO Q STREAK",
            "heading": "SURVIVOR STREAK",
            "current": 5,
            "best": 11,
            "world_record": 250,
            "wins": 5,
            "losses": 1
        },
        "streak_by_character": {
            "The Blight (Мор)": { "current": 8, "best": 21, "world_record": 1947 }
        },
        "all_killers_completed": ["The Nurse (Медсестра)", "The Blight (Мор)"],
        "all_killers_best": 12,
        "all_killers_runs": 3,
        "map": { "x": 310, "y": 140, "scale": 115, "opacity": 88, "enabled": true },
        "map_corner_preset": 0,
        "timer": { "x": 520, "y": 48, "scale": 105, "opacity": 96, "enabled": true },
        "chase_timer": { "x": 620, "y": 90, "scale": 100, "opacity": 95, "enabled": false },
        "hex_x": 1440,
        "hex_y": 260,
        "ds": { "x": 700, "y": 310, "scale": 110, "opacity": 90, "enabled": true },
        "ds_position_mode": 2,
        "teammate_perks": { "x": 125, "y": 540, "scale": 100, "opacity": 96, "enabled": true },
        "tp_enabled": true,
        "tp_position_mode": 0,
        "streak": { "x": 960, "y": 75, "scale": 108, "opacity": 94, "enabled": true },
        "swf_party": { "x": 1310, "y": 490, "scale": 102, "opacity": 92, "enabled": true },
        "swf_nick": "SableMain",
        "active_profile": "public_killer",
        "mode_profiles": {
            "public_killer": {
                "map": { "x": 310, "y": 140, "scale": 115, "opacity": 88, "enabled": true },
                "map_corner_preset": 0,
                "streak": { "x": 960, "y": 75, "scale": 108, "opacity": 94, "enabled": true },
                "streak_anchor_right": false,
                "streak_right_margin": 32,
                "streak_theme": 3
            },
            "one_v_one": {
                "timer": { "x": 520, "y": 48, "scale": 105, "opacity": 96, "enabled": true }
            }
        },
        "bw_priorities_by_char": {
            "killer:blight": ["blight_alchemist_ring", "blight_crow"]
        },
        "hotkeys": {
            "t_main": "Mouse4",
            "c_toggle": "Mouse5",
            "ot_et_b:0": "Alt+1",
            "ot_et_c:custom1": "Alt+2"
        },
        "ot_suite": {
            "event_timers": {
                "pos": { "x": 200, "y": 300, "scale": 110, "opacity": 95, "enabled": true },
                "builtins": { "hook_stage": { "enabled": true, "hotkey": "Alt+1" } },
                "custom": [{ "id": 1, "name": "Test", "duration_sec": 30, "hotkey": "Alt+2" }]
            },
            "spin_wheel": { "pos": { "x": 210, "y": 310, "scale": 100, "opacity": 95, "enabled": true } },
            "ladder": { "pos": { "x": 280, "y": 380, "scale": 100, "opacity": 95, "enabled": true }, "player_name": "Alice" }
        }
    }"#;
    fs::write(&file, legacy_json).unwrap();

    let (cfg, summary) = Config::load_from_with_dbd_local_tracked(&file, None);
    assert_eq!(
        summary.health,
        ConfigLoadHealth::Ok,
        "legacy OverlayTools settings.json must load cleanly without fallback recovery"
    );
    assert_eq!(
        cfg.ui_theme,
        UiTheme::Graphite,
        "OverlayTools theme must automatically switch to standard Google UI (Graphite)"
    );
    assert!(
        cfg.migrated_legacy_overlay_tools,
        "loading legacy OverlayTools config must mark migrated_legacy_overlay_tools for startup persistence"
    );
    assert!(
        cfg.last_tab.is_empty(),
        "removed OverlayTools last_tab (`event_timers`) must be cleared on load, got {:?}",
        cfg.last_tab
    );
    // All non-OverlayTools user settings, profiles, statistics, hotkeys, and widget positions must remain intact.
    assert_eq!(cfg.ui_lang, UiLang::En);
    assert_eq!(cfg.app_ui_scale, AppUiScale::Pct125);
    assert_eq!((cfg.hud_scale_pct, cfg.ui_scale_pct), (85, 92));
    assert_eq!(cfg.accent_index, 22);
    assert!(cfg.only_when_dbd_active);
    assert!(cfg.exclude_from_capture);
    assert!(cfg.tutorial_prompt_seen);
    assert_eq!((cfg.player1.as_str(), cfg.player2.as_str()), ("Alice", "Bob"));
    assert_eq!(cfg.streak_character, "The Nurse (Медсестра)");
    assert_eq!(cfg.streak_title, "NURSE 4K");
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.streak_world_record), (19, 44, 500));
    assert_eq!((cfg.session_wins, cfg.session_losses), (7, 2));
    assert_eq!(cfg.streak_theme, 3);
    assert!(!cfg.streak_anchor_right);
    assert_eq!(cfg.streak_right_margin, 32);
    assert!(cfg.other_role_streak.is_some());
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)").map(|r| r.best), Some(21));
    assert_eq!(cfg.all_killers_completed.len(), 2);
    assert_eq!((cfg.all_killers_best, cfg.all_killers_runs), (12, 3));
    assert_eq!((cfg.map.x, cfg.map.y, cfg.map_corner_preset), (310, 140, 0));
    assert_eq!((cfg.timer.x, cfg.timer.y), (520, 48));
    assert_eq!((cfg.chase_timer.x, cfg.chase_timer.y), (620, 90));
    assert_eq!((cfg.hex_x, cfg.hex_y), (1440, 260));
    assert_eq!((cfg.ds.x, cfg.ds.y, cfg.ds_position_mode), (700, 310, 2));
    assert_eq!((cfg.teammate_perks.x, cfg.teammate_perks.y, cfg.tp_position_mode), (125, 540, 0));
    assert_eq!((cfg.streak.x, cfg.streak.y), (960, 75));
    assert_eq!((cfg.swf_party.x, cfg.swf_party.y), (1310, 490));
    assert_eq!(cfg.swf_nick, "SableMain");
    assert_eq!(cfg.active_profile, Some(ModeProfileId::PublicKiller));
    assert!(cfg.mode_profiles.contains_key(&ModeProfileId::PublicKiller));
    assert!(cfg.mode_profiles.contains_key(&ModeProfileId::OneVOne));
    assert_eq!(
        cfg.bw_priorities_by_char.get("killer:blight").map(Vec::as_slice),
        Some(["blight_alchemist_ring".to_owned(), "blight_crow".to_owned()].as_slice())
    );
    assert_eq!(cfg.hotkey("t_main"), Some("Mouse4"));
    assert_eq!(cfg.hotkey("c_toggle"), Some("Mouse5"));
    assert!(cfg.hotkey("ot_et_b:0").is_none(), "removed OverlayTools hotkeys must be pruned on load");
    assert!(cfg.hotkey("ot_et_c:custom1").is_none(), "removed custom OverlayTools hotkeys must be pruned on load");

    // Saving migrated config writes clean Google UI JSON with zero leftover OverlayTools keys or tabs.
    cfg.save_to(&file).unwrap();
    let saved_raw = fs::read_to_string(&file).unwrap();
    assert!(saved_raw.contains(r#""ui_theme": "graphite""#));
    assert!(!saved_raw.contains("overlay_tools"));
    assert!(!saved_raw.contains("ot_suite"));
    assert!(!saved_raw.contains("ot_timer_theme"));
    assert!(!saved_raw.contains("timer_name_bg"));
    assert!(!saved_raw.contains("timer_sub60_compact"));
    assert!(!saved_raw.contains("timer_show_history"));
    assert!(!saved_raw.contains("ot_streak_theme"));
    assert!(!saved_raw.contains("ot_et_"));
    assert!(!saved_raw.contains("event_timers"));

    // Reloading the newly saved Google UI config does NOT re-trigger legacy OT migration.
    let (clean_cfg, clean_summary) = Config::load_from_with_dbd_local_tracked(&file, None);
    assert_eq!(clean_summary.health, ConfigLoadHealth::Ok);
    assert_eq!(clean_cfg.ui_theme, UiTheme::Graphite);
    assert!(!clean_cfg.migrated_legacy_overlay_tools);

    // Every removed OverlayTools last_tab key is cleared by fix(), while valid/future tabs are preserved.
    for removed_tab in [
        "event_timers",
        "spin_wheels",
        "win_loss",
        "scoreboard",
        "scrims",
        "tournament",
        "broadcast",
        "event_countdown",
        "ladder",
    ] {
        let mut c = Config::default();
        c.last_tab = removed_tab.into();
        c.fix();
        assert!(c.last_tab.is_empty(), "removed OT tab `{removed_tab}` must be cleared");
        assert!(c.migrated_legacy_overlay_tools);
    }
    let mut keep_tab = Config::default();
    keep_tab.last_tab = "map".into();
    keep_tab.fix();
    assert_eq!(keep_tab.last_tab, "map");
    assert!(!keep_tab.migrated_legacy_overlay_tools);

    // Partial recovery path (corrupt unrelated field alongside legacy OverlayTools fields)
    // still switches to Google UI and preserves valid user data without dropping profiles/stats/positions.
    let mut partial_val: serde_json::Value = serde_json::from_str(legacy_json).unwrap();
    partial_val["hud_scale_pct"] = serde_json::json!("not_a_number");
    let partial_file = dir.path().join("partial_legacy.json");
    fs::write(&partial_file, partial_val.to_string()).unwrap();
    let (pcfg, psummary) = Config::load_from_with_dbd_local_tracked(&partial_file, None);
    assert_eq!(psummary.health, ConfigLoadHealth::RecoveredPartial);
    assert_eq!(pcfg.ui_theme, UiTheme::Graphite);
    assert!(
        !pcfg.migrated_legacy_overlay_tools,
        "partial recovery must not auto-persist legacy OverlayTools migration over a potentially healthy backup"
    );
    assert!(pcfg.last_tab.is_empty());
    assert_eq!(pcfg.streak_current, 19);
    assert_eq!((pcfg.map.x, pcfg.map.y), (310, 140));
    assert!(pcfg.mode_profiles.contains_key(&ModeProfileId::PublicKiller));
    assert_eq!(pcfg.hotkey("t_main"), Some("Mouse4"));
    assert!(pcfg.hotkey("ot_et_b:0").is_none());
}

#[test]
fn switching_streak_role_from_all_killers_to_survivor_preserves_survivor_streak_and_exits_all_killers() {
    let mut cfg = Config::default();
    cfg.select_streak_character("Surv: Dwight Fairfield (Дуайт)");
    cfg.streak_current = 12;
    cfg.streak_best = 15;
    cfg.streak_world_record = 250;
    cfg.session_wins = 12;
    cfg.session_losses = 1;

    cfg.switch_streak_role(StreakRole::Killer);
    cfg.set_streak_mode(StreakMode::AllKillers);
    cfg.streak_win();
    cfg.select_streak_character("The Nurse (Медсестра)");
    cfg.streak_win();
    assert_eq!(cfg.all_killers_completed.len(), 2);
    assert_eq!(cfg.streak_mode, StreakMode::AllKillers);

    // Switching back to Survivor must exit AllKillers cleanly without clobbering Survivor counters.
    cfg.switch_streak_role(StreakRole::Survivor);
    assert_eq!(cfg.streak_role(), StreakRole::Survivor);
    assert_eq!(cfg.streak_mode, StreakMode::Standard);
    assert_eq!(cfg.streak_current, 12);
    assert_eq!(cfg.streak_best, 15);
    assert_eq!(cfg.streak_world_record, 250);
    assert_eq!(cfg.session_wins, 12);
    assert_eq!(cfg.session_losses, 1);
    assert_eq!(cfg.all_killers_completed.len(), 2);

    // Switching back to Killer + re-entering AllKillers still preserves the 2 completed killers.
    cfg.switch_streak_role(StreakRole::Killer);
    cfg.set_streak_mode(StreakMode::AllKillers);
    assert_eq!(cfg.all_killers_completed.len(), 2);
    assert_eq!(cfg.streak_current, 2);
}

#[test]
fn legacy_removed_options_deserialize_cleanly_and_normalize_streak_themes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    // Existing user settings containing removed `map_show_title`, `tp_layout_mode`,
    // `swf_party_only_in_chase`, and removed `streak_theme` values 0 (Flat Dark) / 1 (Neon Border)
    // both at top-level and inside `mode_profiles` must deserialize cleanly (`ConfigLoadHealth::Ok`)
    // and normalize legacy streak themes to 2 (Classic) while preserving 2 & 3 (Solo Q).
    let legacy = r#"{
        "hud_scale_pct": 88,
        "map_show_title": true,
        "tp_layout_mode": 0,
        "swf_party_only_in_chase": true,
        "streak_theme": 1,
        "active_profile": "public_killer",
        "mode_profiles": {
            "public_killer": { "map_show_title": true, "tp_layout_mode": 0, "streak_theme": 0 },
            "public_survivor": { "map_show_title": true, "tp_layout_mode": 0, "streak_theme": 3 }
        }
    }"#;
    fs::write(&path, legacy).unwrap();
    let (mut cfg, summary) = Config::load_from_with_dbd_local_tracked(&path, None);
    assert_eq!(summary.health, ConfigLoadHealth::Ok);
    assert_eq!(cfg.hud_scale_pct, 88);
    assert_eq!(cfg.streak_theme, 2, "legacy Neon Border (1) must normalize to Classic (2)");
    assert_eq!(
        cfg.mode_profiles.get(&ModeProfileId::PublicKiller).map(|p| p.streak_theme),
        Some(2),
        "legacy Flat Dark (0) in mode profile must normalize to Classic (2)"
    );
    assert_eq!(
        cfg.mode_profiles.get(&ModeProfileId::PublicSurvivor).map(|p| p.streak_theme),
        Some(3),
        "Solo Q (3) in mode profile must be preserved"
    );

    // Switching profiles keeps normalized values and preserves Solo Q.
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    assert_eq!(cfg.streak_theme, 3);
    cfg.switch_mode_profile(ModeProfileId::PublicKiller);
    assert_eq!(cfg.streak_theme, 2);

    // Out-of-range streak_theme values also normalize cleanly to Classic (2).
    cfg.streak_theme = -7;
    cfg.fix();
    assert_eq!(cfg.streak_theme, 2);
    cfg.streak_theme = 99;
    cfg.fix();
    assert_eq!(cfg.streak_theme, 2);

    // Saving drops obsolete keys and reloads cleanly.
    cfg.save_to(&path).unwrap();
    let saved_text = fs::read_to_string(&path).unwrap();
    assert!(!saved_text.contains("map_show_title"));
    assert!(!saved_text.contains("tp_layout_mode"));
    assert!(!saved_text.contains("swf_party_only_in_chase"));
    let (reloaded, sum2) = Config::load_from_with_dbd_local_tracked(&path, None);
    assert_eq!(sum2.health, ConfigLoadHealth::Ok);
    assert_eq!(reloaded.streak_theme, 2);
}

#[test]
fn migrated_character_switches_never_overwrite_saved_per_killer_records() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let legacy_json = r#"{
        "ui_theme": "overlay_tools",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "streak_world_record": 500,
        "streak_by_character": {
            "The Blight (Мор)": { "current": 8, "best": 21, "world_record": 1947 }
        }
    }"#;
    fs::write(&file, legacy_json).unwrap();

    let blight_expected = CharacterStreakRecord {
        current: 8,
        best: 21,
        world_record: 1947,
    };

    // 1. Exact audit repro: select Blight, then select Nurse again -> Blight's saved record stays intact.
    let (mut cfg, summary) = Config::load_from_with_dbd_local_tracked(&file, None);
    assert_eq!(summary.health, ConfigLoadHealth::Ok);
    assert_eq!(cfg.ui_theme, UiTheme::Graphite);

    cfg.select_streak_character("The Blight (Мор)");
    assert_eq!((cfg.streak_current, cfg.streak_best, cfg.streak_world_record), (19, 44, 500));
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));

    cfg.select_streak_character("The Nurse (Медсестра)");
    assert_eq!(
        cfg.streak_by_character.get("The Blight (Мор)"),
        Some(&blight_expected),
        "switching Blight -> Nurse must never overwrite Blight's saved streak with Nurse's 19/44"
    );

    // 2. Selecting a killer not in `streak_by_character` and switching away must not fabricate a record.
    cfg.select_streak_character("The Trapper (Охотник)");
    cfg.select_streak_character("The Nurse (Медсестра)");
    assert!(!cfg.streak_by_character.contains_key("The Trapper (Охотник)"));

    // 3. Switching Nurse -> Blight -> Survivor -> Killer -> Copycat -> AllKillers -> Standard must not corrupt Blight.
    cfg.select_streak_character("The Blight (Мор)");
    cfg.switch_streak_role(StreakRole::Survivor);
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));
    cfg.switch_streak_role(StreakRole::Killer);
    assert_eq!(cfg.streak_character, "The Blight (Мор)");
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));
    cfg.set_streak_mode(StreakMode::Copycat);
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));
    cfg.set_streak_mode(StreakMode::AllKillers);
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));
    cfg.set_streak_mode(StreakMode::Standard);
    assert_eq!(
        (cfg.streak_current, cfg.streak_best, cfg.streak_world_record),
        (8, 21, 1947),
        "returning to Standard on Blight must restore Blight's uncorrupted 8/21/1947 record"
    );

    // 4. Persisting after Nurse -> Blight and restarting must still protect Blight's saved record across switches.
    let restart_file = dir.path().join("restart.json");
    fs::write(&restart_file, legacy_json).unwrap();
    let (mut before_restart, _) = Config::load_from_with_dbd_local_tracked(&restart_file, None);
    before_restart.select_streak_character("The Blight (Мор)");
    before_restart.save_to(&restart_file).unwrap();

    let (mut after_restart, _) = Config::load_from_with_dbd_local_tracked(&restart_file, None);
    assert_eq!(after_restart.streak_character, "The Blight (Мор)");
    assert_eq!(after_restart.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));
    after_restart.select_streak_character("The Nurse (Медсестра)");
    assert_eq!(after_restart.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));

    let (mut after_restart_mode, _) = Config::load_from_with_dbd_local_tracked(&restart_file, None);
    after_restart_mode.set_streak_mode(StreakMode::Copycat);
    assert_eq!(after_restart_mode.streak_by_character.get("The Blight (Мор)"), Some(&blight_expected));

    // 5. Explicit user actions (win, loss, WR reset, manual edit + sync, Copycat round-trip on owned Nurse) still sync.
    let (mut owned, _) = Config::load_from_with_dbd_local_tracked(&file, None);
    owned.set_streak_mode(StreakMode::Copycat);
    owned.streak_win();
    owned.streak_win();
    assert_eq!(owned.copycat_streak.current, 2);
    owned.set_streak_mode(StreakMode::Standard);
    assert_eq!((owned.streak_current, owned.streak_best, owned.streak_world_record), (19, 44, 500));

    owned.select_streak_character("The Trapper (Охотник)");
    owned.streak_current = 4;
    owned.streak_best = 9;
    owned.sync_active_character_record();
    assert_eq!(owned.streak_by_character.get("The Trapper (Охотник)").map(|r| (r.current, r.best)), Some((4, 9)));
    owned.apply_builtin_world_record();
    assert_eq!(
        owned.streak_by_character.get("The Trapper (Охотник)").map(|r| r.world_record),
        Some(builtin_world_record("The Trapper (Охотник)", StreakMode::Standard))
    );
    owned.streak_win();
    assert_eq!(owned.streak_by_character.get("The Trapper (Охотник)").map(|r| r.current), Some(5));
    owned.streak_loss();
    assert_eq!(owned.streak_by_character.get("The Trapper (Охотник)").map(|r| r.current), Some(0));
}

#[test]
fn standard_rotation_preserves_displayed_streak_and_undo_without_clobbering_next_killer() {
    // 1. Next killer has NO saved streak: Win -> RosterOrder advances portrait, keeps streak=1 so Undo works.
    let mut cfg = Config {
        ui_theme: UiTheme::Graphite,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::RosterOrder,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    assert!(cfg.streak_win_and_cycle());
    assert_eq!(cfg.streak_character, "The Executioner (Палач)");
    assert_eq!(cfg.streak_current, 1, "Standard rotation must preserve displayed streak after +1 Win");
    assert_eq!(cfg.session_wins, 1);
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)").map(|r| r.current), Some(1));
    assert!(cfg.undo_streak_win(), "Undo right after Standard RosterOrder win must succeed");
    assert_eq!(cfg.streak_current, 0);
    assert_eq!(cfg.session_wins, 0);
    assert!(
        !cfg.streak_by_character.contains_key("The Executioner (Палач)"),
        "Undo on cycled next killer must not write a bogus record into Executioner"
    );

    // 2. Next killer HAS saved streak (5/12/150): Win + immediate Undo must neither jump to 5 nor decrement Executioner.
    let exec_saved = CharacterStreakRecord {
        current: 5,
        best: 12,
        world_record: 150,
    };
    let mut cfg2 = Config {
        ui_theme: UiTheme::Graphite,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::RosterOrder,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    cfg2.streak_by_character
        .insert("The Executioner (Палач)".into(), exec_saved.clone());
    assert!(cfg2.streak_win_and_cycle());
    assert_eq!(cfg2.streak_character, "The Executioner (Палач)");
    assert_eq!(cfg2.streak_current, 1);
    assert_eq!(cfg2.streak_by_character.get("The Executioner (Палач)"), Some(&exec_saved));
    assert!(cfg2.undo_streak_win());
    assert_eq!(cfg2.streak_current, 0);
    assert_eq!(cfg2.session_wins, 0);
    assert_eq!(
        cfg2.streak_by_character.get("The Executioner (Палач)"),
        Some(&exec_saved),
        "Undo after Standard rotation must never decrement or overwrite the next killer's saved record"
    );

    // 3. Cycle Off: Win + Undo on the same killer still syncs that killer's record back to 0.
    let mut cfg3 = Config {
        ui_theme: UiTheme::Graphite,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::Off,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    assert!(!cfg3.streak_win_and_cycle());
    assert_eq!(cfg3.streak_by_character.get("The Blight (Мор)").map(|r| r.current), Some(1));
    assert!(cfg3.undo_streak_win());
    assert_eq!(cfg3.streak_current, 0);
    assert_eq!(cfg3.streak_by_character.get("The Blight (Мор)").map(|r| r.current), Some(0));
}

#[test]
fn highest_first_rotation_in_copycat_and_standard_visits_distinct_killers_without_ping_pong() {
    // 1. Copycat + HighestFirst with empty streak_by_character must visit all 45 distinct killers (no Blight<->Nurse ping-pong).
    let mut copycat = Config {
        streak_mode: StreakMode::Copycat,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    let mut visited_copycat = Vec::with_capacity(ALL_KILLERS_ROSTER_LEN);
    visited_copycat.push(copycat.streak_character.clone());
    for _ in 0..(ALL_KILLERS_ROSTER_LEN - 1) {
        assert!(copycat.streak_win_and_cycle());
        visited_copycat.push(copycat.streak_character.clone());
    }
    let unique_copycat: std::collections::HashSet<&str> =
        visited_copycat.iter().map(String::as_str).collect();
    assert_eq!(
        unique_copycat.len(),
        ALL_KILLERS_ROSTER_LEN,
        "Copycat HighestFirst must visit all {} distinct killers without ping-pong, got first 8: {:?}",
        ALL_KILLERS_ROSTER_LEN,
        &visited_copycat[..8]
    );
    assert_eq!(visited_copycat[0], "The Blight (Мор)");
    assert_eq!(visited_copycat[1], "The Nurse (Медсестра)");
    assert_eq!(visited_copycat[2], "The Spirit (Дух)");
    assert_eq!(visited_copycat[3], "The Mastermind (Вескер)");
    assert!(copycat.streak_by_character.is_empty());
    assert_eq!(copycat.copycat_streak.current, (ALL_KILLERS_ROSTER_LEN - 1) as i32);

    // 2. Standard + HighestFirst with empty streak_by_character must also visit all 45 distinct killers without ping-pong.
    let mut standard = Config {
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    let mut visited_standard = Vec::with_capacity(ALL_KILLERS_ROSTER_LEN);
    visited_standard.push(standard.streak_character.clone());
    for _ in 0..(ALL_KILLERS_ROSTER_LEN - 1) {
        assert!(standard.streak_win_and_cycle());
        visited_standard.push(standard.streak_character.clone());
    }
    let unique_standard: std::collections::HashSet<&str> =
        visited_standard.iter().map(String::as_str).collect();
    assert_eq!(
        unique_standard.len(),
        ALL_KILLERS_ROSTER_LEN,
        "Standard HighestFirst must visit all {} distinct killers without ping-pong, got first 8: {:?}",
        ALL_KILLERS_ROSTER_LEN,
        &visited_standard[..8]
    );
    assert_eq!(visited_standard[0], "The Blight (Мор)");
    assert_eq!(visited_standard[1], "The Nurse (Медсестра)");
    assert_eq!(visited_standard[2], "The Spirit (Дух)");
    assert_eq!(visited_standard[3], "The Mastermind (Вескер)");
}

#[test]
fn partial_recovery_legacy_overlay_tools_never_auto_persists_or_overwrites_healthy_backup() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let bak = Config::sidecar_path(&file, ".bak");

    let healthy_bak = r#"{
        "ui_theme": "overlay_tools",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "streak_world_record": 500,
        "streak_by_character": {
            "The Blight (Мор)": { "current": 8, "best": 21, "world_record": 1947 }
        }
    }"#;
    let partial_primary = r#"{
        "ui_theme": "overlay_tools",
        "last_tab": "event_timers",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "hotkeys": { "t_main": "Mouse4", "ot_et_b:0": "Alt+1" },
        "streak_by_character": {
            "The Blight (Мор)": { "current": "malformed_number", "best": 21, "world_record": 1947 }
        }
    }"#;
    fs::write(&bak, healthy_bak).unwrap();
    fs::write(&file, partial_primary).unwrap();

    // 1. Partial recovery drops malformed streak_by_character, switches in-memory theme to Graphite,
    //    and MUST NOT arm `migrated_legacy_overlay_tools` for automatic startup persistence.
    let (cfg, summary) = Config::load_from_with_dbd_local_tracked(&file, None);
    assert_eq!(summary.health, ConfigLoadHealth::RecoveredPartial);
    assert_eq!(cfg.ui_theme, UiTheme::Graphite);
    assert!(cfg.last_tab.is_empty());
    assert!(cfg.hotkey("ot_et_b:0").is_none());
    assert!(
        !cfg.migrated_legacy_overlay_tools,
        "RecoveredPartial must never trigger automatic legacy OverlayTools migration save"
    );

    // 2. Even if save_to is called later while the partially corrupted primary is on disk,
    //    it must NEVER rotate the damaged primary over the healthy `.bak` backup.
    cfg.save_to(&file).unwrap();
    assert_eq!(
        fs::read_to_string(&bak).unwrap(),
        healthy_bak,
        "healthy settings.json.bak must never be overwritten by a partially corrupted settings.json"
    );

    // 3. DefaultsFallback (corrupt primary, no backup) must never arm migrated_legacy_overlay_tools.
    let fallback_file = dir.path().join("broken_no_bak.json");
    fs::write(&fallback_file, "{broken json").unwrap();
    let (fb_cfg, fb_summary) = Config::load_from_with_dbd_local_tracked(&fallback_file, None);
    assert_eq!(fb_summary.health, ConfigLoadHealth::DefaultsFallback);
    assert!(!fb_cfg.migrated_legacy_overlay_tools);

    // 4. RecoveredFromBackup with a partially corrupted `.bak` must NOT arm migrated_legacy_overlay_tools.
    let partial_bak_primary = dir.path().join("missing_primary.json");
    let partial_bak = Config::sidecar_path(&partial_bak_primary, ".bak");
    fs::write(&partial_bak, partial_primary).unwrap();
    let (pb_cfg, pb_summary) = Config::load_from_with_dbd_local_tracked(&partial_bak_primary, None);
    assert_eq!(pb_summary.health, ConfigLoadHealth::RecoveredFromBackup);
    assert!(!pb_cfg.migrated_legacy_overlay_tools);

    // 5. RecoveredFromBackup with a CLEAN legacy OT `.bak` + unparseable primary still migrates cleanly
    //    and saving repairs primary without overwriting `.bak`.
    let clean_bak_primary = dir.path().join("corrupt_primary_clean_bak.json");
    let clean_bak = Config::sidecar_path(&clean_bak_primary, ".bak");
    fs::write(&clean_bak, healthy_bak).unwrap();
    fs::write(&clean_bak_primary, "{broken json").unwrap();
    let (cb_cfg, cb_summary) = Config::load_from_with_dbd_local_tracked(&clean_bak_primary, None);
    assert_eq!(cb_summary.health, ConfigLoadHealth::RecoveredFromBackup);
    assert_eq!(cb_cfg.ui_theme, UiTheme::Graphite);
    assert!(cb_cfg.migrated_legacy_overlay_tools);
    cb_cfg.save_to(&clean_bak_primary).unwrap();
    assert_eq!(fs::read_to_string(&clean_bak).unwrap(), healthy_bak);
}

#[test]
fn browsing_back_to_original_killer_preserves_ownership_and_post_restart_undo_protects_saved_record() {
    let dir = tempfile::tempdir().unwrap();
    let blight_saved = CharacterStreakRecord {
        current: 8,
        best: 21,
        world_record: 1947,
    };

    // 1a. Browsing Nurse -> Blight -> Nurse on a migrated config (Nurse not yet in map)
    //     must preserve Nurse's 19/44/500 across Standard -> Copycat -> Standard.
    let file = dir.path().join("legacy_browse.json");
    let legacy_json = r#"{
        "ui_theme": "overlay_tools",
        "streak_character": "The Nurse (Медсестра)",
        "streak_current": 19,
        "streak_best": 44,
        "streak_world_record": 500,
        "streak_by_character": {
            "The Blight (Мор)": { "current": 8, "best": 21, "world_record": 1947 }
        }
    }"#;
    fs::write(&file, legacy_json).unwrap();
    let (mut cfg, _) = Config::load_from_with_dbd_local_tracked(&file, None);
    cfg.select_streak_character("The Blight (Мор)");
    cfg.select_streak_character("The Nurse (Медсестра)");
    cfg.set_streak_mode(StreakMode::Copycat);
    cfg.set_streak_mode(StreakMode::Standard);
    assert_eq!(
        (cfg.streak_current, cfg.streak_best, cfg.streak_world_record),
        (19, 44, 500),
        "browsing Nurse -> Blight -> Nurse must not lose Nurse's streak across Copycat -> Standard"
    );
    assert_eq!(cfg.streak_by_character.get("The Blight (Мор)"), Some(&blight_saved));

    // 1b. Browsing Nurse -> Blight -> Nurse then pressing Undo must sync Nurse's record to 18.
    cfg.select_streak_character("The Blight (Мор)");
    cfg.select_streak_character("The Nurse (Медсестра)");
    assert!(cfg.undo_streak_win());
    assert_eq!(cfg.streak_current, 18);
    assert_eq!(
        cfg.streak_by_character.get("The Nurse (Медсестра)").map(|r| r.current),
        Some(18),
        "Undo after returning to original owner Nurse must sync Nurse's saved record"
    );
    cfg.set_streak_mode(StreakMode::Copycat);
    cfg.set_streak_mode(StreakMode::Standard);
    assert_eq!(cfg.streak_current, 18);

    // 1c. Saving after Nurse -> Blight, restarting, and pressing Undo must NOT corrupt Blight's 8/21/1947.
    let restart_file = dir.path().join("restart_undo.json");
    fs::write(&restart_file, legacy_json).unwrap();
    let (mut before_restart, _) = Config::load_from_with_dbd_local_tracked(&restart_file, None);
    before_restart.select_streak_character("The Blight (Мор)");
    before_restart.save_to(&restart_file).unwrap();

    let (mut after_restart, _) = Config::load_from_with_dbd_local_tracked(&restart_file, None);
    assert!(after_restart.undo_streak_win());
    assert_eq!(after_restart.streak_current, 18);
    assert_eq!(
        after_restart.streak_by_character.get("The Blight (Мор)"),
        Some(&blight_saved),
        "Undo after restarting on inherited killer Blight must never overwrite Blight's saved 8/21/1947"
    );
    // Switching from inherited Blight -> unrecorded Trapper after restart must not let Trapper claim ownership.
    after_restart.select_streak_character("The Trapper (Охотник)");
    after_restart.set_streak_mode(StreakMode::Copycat);
    assert!(
        !after_restart.streak_by_character.contains_key("The Trapper (Охотник)"),
        "switching Blight(inherited) -> Trapper after restart must not fabricate a Trapper record on mode switch"
    );
}

#[test]
fn standard_rotation_immediate_undo_reverts_pre_cycle_killer_record() {
    // 1. Fresh Blight (not in streak_by_character): Win + RosterOrder -> Executioner, then immediate Undo
    //    must revert Blight's phantom win as well as leaving Executioner untouched.
    let mut rot = Config {
        ui_theme: UiTheme::Graphite,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::RosterOrder,
        streak_character: "The Blight (Мор)".into(),
        ..Config::default()
    };
    assert!(rot.streak_win_and_cycle());
    assert_eq!(rot.streak_character, "The Executioner (Палач)");
    assert_eq!(rot.streak_by_character.get("The Blight (Мор)").map(|r| r.current), Some(1));
    assert!(rot.undo_streak_win());
    assert_eq!(rot.streak_current, 0);
    assert!(
        !rot.streak_by_character.contains_key("The Blight (Мор)"),
        "immediate Undo after Standard RosterOrder win must revert the phantom win on Blight"
    );
    assert!(!rot.streak_by_character.contains_key("The Executioner (Палач)"));

    // 2. Existing Blight record (5/10/1947) + existing Executioner record (5/12/150):
    //    Win + immediate Undo restores Blight to 5/10/1947 and leaves Executioner at 5/12/150.
    let blight_pre = CharacterStreakRecord {
        current: 5,
        best: 10,
        world_record: 1947,
    };
    let exec_pre = CharacterStreakRecord {
        current: 5,
        best: 12,
        world_record: 150,
    };
    let mut rot2 = Config {
        ui_theme: UiTheme::Graphite,
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::RosterOrder,
        streak_character: "The Blight (Мор)".into(),
        streak_current: 5,
        streak_best: 10,
        streak_world_record: 1947,
        ..Config::default()
    };
    rot2.streak_by_character.insert("The Blight (Мор)".into(), blight_pre.clone());
    rot2.streak_by_character.insert("The Executioner (Палач)".into(), exec_pre.clone());
    assert!(rot2.streak_win_and_cycle());
    assert_eq!(rot2.streak_character, "The Executioner (Палач)");
    assert!(rot2.undo_streak_win());
    assert_eq!(rot2.streak_current, 5);
    assert_eq!(rot2.streak_by_character.get("The Blight (Мор)"), Some(&blight_pre));
    assert_eq!(rot2.streak_by_character.get("The Executioner (Палач)"), Some(&exec_pre));
}

#[test]
fn standard_highest_first_with_inherited_world_record_keeps_builtin_ranking() {
    let mut hf = Config {
        streak_mode: StreakMode::Standard,
        streak_cycle_mode: StreakCycleMode::HighestFirst,
        streak_character: "The Blight (Мор)".into(),
        streak_world_record: 1947,
        ..Config::default()
    };
    hf.select_streak_character("The Spirit (Дух)");
    assert!(hf.streak_win_and_cycle());
    assert_eq!(
        hf.streak_character,
        "The Mastermind (Вескер)",
        "Spirit (WR 400) inheriting Blight's 1947 WR must still rank behind Nurse (500) and advance to Mastermind (300)"
    );
}

#[test]
fn legacy_settings_loads_swf_map_pin_defaults_and_clamps_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");

    // Pre-v5.6 settings.json without any `swf_map_ping_*` or `swf_sync_pins` keys
    let legacy = r#"{
        "swf_nick": "Meg",
        "hotkeys": { "map_toggle": "Alt+F10" }
    }"#;
    fs::write(&path, legacy).unwrap();
    let (mut cfg, summary) = Config::load_from_with_dbd_local_tracked(&path, None);
    assert_eq!(summary.health, ConfigLoadHealth::Ok);
    assert!(cfg.swf_sync_pins);
    assert!(!cfg.swf_map_ping_hold_mode);
    assert!(!cfg.swf_map_ping_close_on_place);
    assert!(!cfg.swf_map_ping_permanent);
    assert!(!cfg.swf_map_ping_clear_on_open);
    assert_eq!(cfg.swf_map_ping_height_pct, 80);
    assert_eq!(cfg.swf_map_ping_opacity, 65);
    assert_eq!(cfg.swf_map_ping_ttl_sec, 15);
    assert!(cfg.swf_map_ping_show_mini);
    assert_eq!(cfg.hotkey("swf_map_ping"), Some("Alt+M"));
    assert_eq!(cfg.hotkey("map_toggle"), Some("Alt+F10"));

    // New pin behavior flags persist and round-trip cleanly
    cfg.swf_map_ping_close_on_place = true;
    cfg.swf_map_ping_permanent = true;
    cfg.swf_map_ping_clear_on_open = true;
    cfg.save_to(&path).unwrap();
    let (reloaded, summary2) = Config::load_from_with_dbd_local_tracked(&path, None);
    assert_eq!(summary2.health, ConfigLoadHealth::Ok);
    assert!(reloaded.swf_map_ping_close_on_place);
    assert!(reloaded.swf_map_ping_permanent);
    assert!(reloaded.swf_map_ping_clear_on_open);

    // Out-of-range values clamp cleanly via Config::fix()
    cfg.swf_map_ping_height_pct = 10;
    cfg.swf_map_ping_opacity = 5;
    cfg.swf_map_ping_ttl_sec = 0;
    cfg.fix();
    assert_eq!(cfg.swf_map_ping_height_pct, 50);
    assert_eq!(cfg.swf_map_ping_opacity, 25);
    assert_eq!(cfg.swf_map_ping_ttl_sec, 5);

    cfg.swf_map_ping_height_pct = 200;
    cfg.swf_map_ping_opacity = 180;
    cfg.swf_map_ping_ttl_sec = 999;
    cfg.fix();
    assert_eq!(cfg.swf_map_ping_height_pct, 95);
    assert_eq!(cfg.swf_map_ping_opacity, 100);
    assert_eq!(cfg.swf_map_ping_ttl_sec, 120);
}
