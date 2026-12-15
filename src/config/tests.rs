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

    cfg.switch_mode_profile(ModeProfileId::Stream);
    assert!(cfg.streak.enabled && cfg.chase_timer.enabled && cfg.pablo_hex_tracker && cfg.ds.enabled);
    assert!(!cfg.map.enabled && !cfg.timer.enabled && !cfg.tp_enabled && !cfg.exclude_from_capture);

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
