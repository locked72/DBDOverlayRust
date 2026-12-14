use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path};

use serde::Deserialize;

use crate::config::{Config, StreakPortraitSet};
use crate::portrait_framing::frame_portrait;
use crate::small_overlays::{resolve_portrait_path, StreakPortrait};

#[derive(Deserialize)]
struct PortraitManifest {
    schema_version: u32,
    #[serde(default)]
    upper_body_framing: bool,
    portraits: HashMap<String, PortraitAsset>,
}

#[derive(Deserialize)]
struct PortraitAsset {
    file: String,
    title: String,
    source: String,
    usage: String,
    /// Optional contours in source pixels for portraits taken from game screenshots.
    outline: Option<Vec<Vec<[u16; 2]>>>,
    /// Optional percentage of the visible height to keep, starting at the head.
    frame_height_pct: Option<u8>,
    /// Let a tall, preframed portrait use the vertical padding of its slot.
    #[serde(default)]
    fill_slot: bool,
}

pub struct LoadedPortrait {
    pub image: Option<StreakPortrait>,
    pub status: String,
}

/// Stable English selection name, independent of the Russian display suffix.
fn character_key(label: &str) -> String {
    label
        .split('(')
        .next()
        .unwrap_or(label)
        .trim()
        .trim_start_matches("Surv:")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn bounded_read(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|error| error.to_string())?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > max_bytes {
        return Err("Файл превышает допустимый размер".into());
    }
    Ok(bytes)
}

fn apply_outline(image: &mut image::RgbaImage, contours: &[Vec<[u16; 2]>]) -> Result<(), String> {
    let invalid = "Неверный контур портрета в пакете";
    if contours.is_empty() || contours.len() > 8 {
        return Err(invalid.into());
    }
    let mut path = tiny_skia::PathBuilder::new();
    for contour in contours {
        if !(3..=128).contains(&contour.len())
            || contour
                .iter()
                .any(|&[x, y]| u32::from(x) > image.width() || u32::from(y) > image.height())
        {
            return Err(invalid.into());
        }
        let [x, y] = contour[0];
        path.move_to(f32::from(x), f32::from(y));
        for &[x, y] in &contour[1..] {
            path.line_to(f32::from(x), f32::from(y));
        }
        path.close();
    }
    let path = path.finish().ok_or(invalid)?;
    let mut mask = tiny_skia::Mask::new(image.width(), image.height()).ok_or(invalid)?;
    mask.fill_path(
        &path,
        tiny_skia::FillRule::EvenOdd,
        true,
        tiny_skia::Transform::identity(),
    );
    for (pixel, &coverage) in image.pixels_mut().zip(mask.data()) {
        pixel[3] = ((u16::from(pixel[3]) * u16::from(coverage) + 127) / 255) as u8;
    }
    Ok(())
}

fn decode_portrait(
    path: &Path,
    outline: Option<&[Vec<[u16; 2]>]>,
) -> Result<image::RgbaImage, String> {
    let data = bounded_read(path, 8 * 1024 * 1024)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| error.to_string())?;
    let image = if let Some(contours) = outline {
        let mut pixels = image.into_rgba8();
        apply_outline(&mut pixels, contours)?;
        image::DynamicImage::ImageRgba8(pixels)
    } else {
        image
    };
    let image = if image.width().max(image.height()) > 1024 {
        image.resize(1024, 1024, image::imageops::FilterType::Lanczos3)
    } else {
        image
    }
    .into_rgba8();
    if !image.pixels().any(|pixel| pixel[3] != 0) {
        return Err("Изображение полностью прозрачное".into());
    }
    Ok(image)
}

fn stock_config(cfg: &Config) -> Config {
    Config { streak_portrait_path: String::new(), ..cfg.clone() }
}

fn competitive_pack_dir(root: &Path) -> std::path::PathBuf {
    let external = root.join("portrait-packs/competitive");
    if external.join("manifest.json").is_file() {
        external
    } else {
        root.join("assets/portrait-packs/competitive")
    }
}

fn competitive_portrait(root: &Path, cfg: &Config) -> Result<(StreakPortrait, String), String> {
    let dir = competitive_pack_dir(root);
    if !dir.join("manifest.json").is_file() {
        return Err("Пакет Competitive не установлен".into());
    }
    let manifest: PortraitManifest =
        serde_json::from_slice(&bounded_read(&dir.join("manifest.json"), 128 * 1024)?)
            .map_err(|error| format!("Ошибка manifest.json · {error}"))?;
    if manifest.schema_version != 1 {
        return Err("Неподдерживаемая версия пакета".into());
    }
    let Some(asset) = manifest
        .portraits
        .get(&character_key(&cfg.streak_character))
    else {
        return Err("Для персонажа пока нет Competitive".into());
    };
    if [
        asset.title.as_str(),
        asset.source.as_str(),
        asset.usage.as_str(),
    ]
    .iter()
    .any(|s| s.trim().is_empty())
    {
        return Err("В пакете не заполнены название, источник или условия использования".into());
    }
    let relative = Path::new(&asset.file);
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("Неверный путь изображения в пакете".into());
    }
    let base = dir.canonicalize().map_err(|error| error.to_string())?;
    let file = base
        .join(relative)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !file.starts_with(&base) {
        return Err("Изображение находится за пределами пакета".into());
    }
    let image = decode_portrait(&file, asset.outline.as_deref())?;
    let height_pct = asset.frame_height_pct.filter(|pct| (20..=100).contains(pct));
    let image = match height_pct {
        Some(percent) => frame_portrait(image, None, Some(percent)),
        None if manifest.upper_body_framing => {
            let classic = resolve_portrait_path(root, &stock_config(cfg))
                .and_then(|path| decode_portrait(&path, None).ok());
            frame_portrait(image, classic.as_ref(), None)
        }
        None => image,
    };
    Ok((StreakPortrait::competitive(image, asset.fill_slot), format!("Competitive · {}", asset.title.trim())))
}

/// Runs on selection, explicit reload and startup, never in the drawing loop.
pub fn load(root: &Path, cfg: &Config) -> LoadedPortrait {
    let fallback_reason = if cfg.streak_portrait_set == StreakPortraitSet::Competitive {
        match competitive_portrait(root, cfg) {
            Ok((image, status)) => {
                return LoadedPortrait {
                    image: Some(image),
                    status,
                }
            }
            Err(error) => Some(error),
        }
    } else {
        None
    };
    // A broken custom image should also recover to the selected stock portrait.
    let custom = resolve_portrait_path(root, cfg);
    let classic = resolve_portrait_path(root, &stock_config(cfg));
    let image = custom
        .into_iter()
        .chain(classic)
        .find_map(|path| decode_portrait(&path, None).ok())
        .map(StreakPortrait::new);
    let status = match (image.is_some(), fallback_reason) {
        (true, Some(reason)) => format!("Classic · {reason}"),
        (true, None) => "Classic".into(),
        (false, _) => "Изображение недоступно · проверь папку assets/portraits".into(),
    };
    LoadedPortrait { image, status }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        capture::WindowRect,
        config::UiTheme,
        small_overlays::{render_streak_overlay, POPULAR_CHARACTERS},
    };

    fn setup(root: &Path) -> Config {
        std::fs::create_dir_all(root.join("assets/portraits")).unwrap();
        std::fs::create_dir_all(root.join("portrait-packs/competitive")).unwrap();
        image::RgbaImage::from_pixel(15, 30, image::Rgba([255, 0, 0, 255]))
            .save(root.join("assets/portraits/K18_TheOni_Portrait.png"))
            .unwrap();
        Config {
            streak_character: "The Oni (Они)".into(),
            streak_portrait_set: StreakPortraitSet::Competitive,
            ..Config::default()
        }
    }

    fn manifest(root: &Path, file: &str) {
        let value = serde_json::json!({"schema_version":1,"portraits":{"theoni":{
            "file":file,"title":"Test outfit","source":"https://example.com/asset","usage":"Test fixture"}}});
        std::fs::write(
            root.join("portrait-packs/competitive/manifest.json"),
            value.to_string(),
        )
        .unwrap();
    }

    #[test]
    fn old_unknown_and_roundtripped_settings_keep_the_selected_set() {
        for json in ["{}", r#"{"streak_portrait_set":"future"}"#] {
            let cfg: Config = serde_json::from_str(json).unwrap();
            assert_eq!(cfg.streak_portrait_set, StreakPortraitSet::Classic);
        }
        let cfg = Config {
            streak_portrait_set: StreakPortraitSet::Competitive,
            streak_current: 15,
            ..Config::default()
        };
        let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(restored.streak_portrait_set, StreakPortraitSet::Competitive);
        assert_eq!(restored.streak_current, 15);
    }

    #[test]
    fn selection_reload_and_invalid_assets_recover_to_the_current_character() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut cfg = setup(root);
        assert!(load(root, &cfg).status.starts_with("Classic"));
        manifest(root, "oni.png");
        let image_path = root.join("portrait-packs/competitive/oni.png");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 255, 0, 255]))
            .save(&image_path)
            .unwrap();
        let competitive = load(root, &cfg);
        assert!(competitive.status.starts_with("Competitive"));
        let (competitive_pixels, _, _) =
            render_streak_overlay(&cfg, competitive.image.as_ref(), None);
        cfg.streak_portrait_set = StreakPortraitSet::Classic;
        let classic = load(root, &cfg);
        assert_eq!(classic.status, "Classic");
        let (classic_pixels, _, _) = render_streak_overlay(&cfg, classic.image.as_ref(), None);
        assert_ne!(competitive_pixels.data(), classic_pixels.data());
        cfg.streak_portrait_set = StreakPortraitSet::Competitive;
        cfg.streak_character = "Surv: Nancy Wheeler (Нэнси)".into();
        assert!(load(root, &cfg).image.is_none());
        cfg.streak_character = "The Oni (Они)".into();
        std::fs::write(&image_path, "broken image").unwrap();
        let loaded = load(root, &cfg);
        assert!(loaded.status.starts_with("Classic"));
        assert!(loaded.image.is_some());
        image::RgbaImage::new(1, 1).save(&image_path).unwrap();
        assert!(load(root, &cfg).status.starts_with("Classic"));
        image::RgbaImage::from_pixel(4097, 1, image::Rgba([255, 255, 255, 255]))
            .save(&image_path)
            .unwrap();
        assert!(load(root, &cfg).status.starts_with("Classic"));
        std::fs::write(root.join("portrait-packs/competitive/manifest.json"), "{").unwrap();
        assert!(load(root, &cfg).image.is_some());
        manifest(root, "missing.png");
        assert!(load(root, &cfg).image.is_some());
        cfg.streak_portrait_path = image_path.to_string_lossy().into();
        cfg.streak_portrait_set = StreakPortraitSet::Classic;
        assert!(load(root, &cfg).image.is_some());
    }

    #[test]
    fn pack_paths_and_character_names_are_unambiguous() {
        assert_eq!(character_key("Surv: Nancy Wheeler (Нэнси)"), "nancywheeler");
        let temp = tempfile::tempdir().unwrap();
        let cfg = setup(temp.path());
        for path in [
            "../../assets/portraits/K18_TheOni_Portrait.png",
            "C:/Windows/a.png",
            "\\\\server\\file.png",
            "",
        ] {
            manifest(temp.path(), path);
            assert!(competitive_portrait(temp.path(), &cfg).is_err());
        }
        manifest(temp.path(), "missing.png");
        let mut data: serde_json::Value = serde_json::from_slice(
            &std::fs::read(temp.path().join("portrait-packs/competitive/manifest.json")).unwrap(),
        )
        .unwrap();
        data["schema_version"] = 2.into();
        std::fs::write(
            temp.path().join("portrait-packs/competitive/manifest.json"),
            data.to_string(),
        )
        .unwrap();
        assert!(load(temp.path(), &cfg).status.contains("Неподдерживаемая"));
    }

    #[test]
    fn screenshot_outline_keeps_source_color_and_cuts_enclosed_background() {
        let mut image = image::RgbaImage::from_pixel(12, 12, image::Rgba([70, 90, 110, 128]));
        let outline = [
            vec![[1, 1], [11, 1], [11, 11], [1, 11]],
            vec![[4, 4], [8, 4], [8, 8], [4, 8]],
        ];
        apply_outline(&mut image, &outline).unwrap();
        assert_eq!(image[(2, 2)].0, [70, 90, 110, 128]);
        assert_eq!(image[(0, 0)][3], 0);
        assert_eq!(image[(5, 5)][3], 0);
        assert!(apply_outline(&mut image, &[vec![[0, 0], [13, 0], [0, 9]]]).is_err());
        assert!(apply_outline(&mut image, &[]).is_err());
    }

    #[test]
    fn pack_reload_applies_automatic_and_per_portrait_framing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut cfg = setup(root);
        cfg.streak_theme = 2;
        manifest(root, "oni.png");
        let pack = root.join("portrait-packs/competitive");
        let mut original = image::RgbaImage::new(80, 150);
        for y in 10..140 {
            let (left, right) = if y < 28 { (34, 46) } else { (24, 56) };
            for x in left..right {
                original.put_pixel(x, y, image::Rgba([122, 70, 40, 255]));
            }
        }
        original.save(pack.join("oni.png")).unwrap();
        let manifest_path = pack.join("manifest.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();

        let render = |cfg| {
            let portrait = load(root, cfg);
            assert!(portrait.status.starts_with("Competitive"));
            render_streak_overlay(cfg, portrait.image.as_ref(), None).0
        };
        let full = render(&cfg);
        json["upper_body_framing"] = true.into();
        std::fs::write(&manifest_path, json.to_string()).unwrap();
        let auto = render(&cfg);
        assert_ne!(auto.data(), full.data());

        json["portraits"]["theoni"]["frame_height_pct"] = 48.into();
        std::fs::write(&manifest_path, json.to_string()).unwrap();
        let manual = render(&cfg);
        assert_ne!(manual.data(), auto.data());
        assert_ne!(manual.data(), full.data());
        json["portraits"]["theoni"]["frame_height_pct"] = 22.into();
        std::fs::write(&manifest_path, json.to_string()).unwrap();
        let close_up = render(&cfg);
        assert_ne!(close_up.data(), auto.data());
        assert_ne!(close_up.data(), manual.data());
        json["portraits"]["theoni"]["frame_height_pct"] = 100.into();
        std::fs::write(&manifest_path, json.to_string()).unwrap();
        assert_eq!(render(&cfg).data(), full.data());
    }

    #[test]
    fn stock_roster_renders_with_both_sets_and_all_card_styles() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for &character in POPULAR_CHARACTERS {
            let mut cfg = Config {
                streak_character: character.into(),
                streak_current: 99999,
                ..Config::default()
            };
            for set in [StreakPortraitSet::Classic, StreakPortraitSet::Competitive] {
                cfg.streak_portrait_set = set;
                let loaded = load(root, &cfg);
                assert!(loaded.image.is_some(), "{character} · {}", loaded.status);
                for ui_theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
                    cfg.ui_theme = ui_theme;
                    for style in 0..=2 {
                        cfg.streak_theme = style;
                        let game = WindowRect {
                            hwnd: 0,
                            pid: 0,
                            x: -2560,
                            y: 0,
                            width: 1280,
                            height: 720,
                        };
                        let (image, x, y) =
                            render_streak_overlay(&cfg, loaded.image.as_ref(), Some(game));
                        assert!(image.width() > 0 && image.height() > 0);
                        assert!(x >= game.x && y >= game.y);
                        assert!(x + image.width() as i32 <= game.x + game.width);
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "Requires the private local portrait pack"]
    fn local_competitive_pack_renders_each_installed_portrait() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest: PortraitManifest = serde_json::from_slice(
            &std::fs::read(root.join("portrait-packs/competitive/manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            manifest.portraits["acevisconti"].title,
            "Ace Visconti | S04"
        );
        assert_eq!(
            manifest.portraits["nancywheeler"].title,
            "Sad Cupcake"
        );
        let out = root.join("target/qa/comp-normalized");
        std::fs::create_dir_all(&out).unwrap();
        let mut rendered = 0;
        for &character in POPULAR_CHARACTERS {
            let key = character_key(character);
            let Some(asset) = manifest.portraits.get(&key) else {
                continue;
            };
            let mut cfg = Config {
                streak_character: character.into(),
                streak_title: "3K STREAK".into(),
                streak_current: 9,
                streak_best: 9,
                streak_world_record: 1992,
                session_wins: 13,
                session_losses: 1,
                streak_theme: 2,
                ..Config::default()
            };
            cfg.streak.scale = 140;
            let classic = load(root, &cfg);
            assert_eq!(classic.status, "Classic");
            cfg.streak_portrait_set = StreakPortraitSet::Competitive;
            let competitive = load(root, &cfg);
            assert_eq!(competitive.status, format!("Competitive · {}", asset.title));
            let full = StreakPortrait::new(decode_portrait(
                &root.join("portrait-packs/competitive").join(&asset.file),
                asset.outline.as_deref(),
            )
            .unwrap());
            for (theme, name) in [
                (UiTheme::LiquidGlass, "glass"),
                (UiTheme::Graphite, "graphite"),
            ] {
                cfg.ui_theme = theme;
                let (before, _, _) = render_streak_overlay(&cfg, classic.image.as_ref(), None);
                let (after, _, _) = render_streak_overlay(&cfg, competitive.image.as_ref(), None);
                assert_eq!(
                    (before.width(), before.height()),
                    (after.width(), after.height())
                );
                assert_ne!(before.data(), after.data());
                if manifest.upper_body_framing {
                    let (full, _, _) = render_streak_overlay(&cfg, Some(&full), None);
                    assert_eq!(
                        (full.width(), full.height()),
                        (after.width(), after.height())
                    );
                    full.save_png(out.join(format!("{key}-{name}-before.png")))
                        .unwrap();
                }
                after.save_png(out.join(format!("{key}-{name}.png"))).unwrap();
                for scale in [100, 200] {
                    cfg.streak.scale = scale;
                    let (sample, _, _) =
                        render_streak_overlay(&cfg, competitive.image.as_ref(), None);
                    sample.save_png(out.join(format!("{key}-{name}-{scale}.png"))).unwrap();
                }
                cfg.streak.scale = 140;
            }
            if matches!(key.as_str(), "renatolyra" | "nancywheeler" | "theblight" | "theoni") {
                for (width, height) in [(1280, 720), (1280, 1024), (1920, 1080), (1920, 1200), (2560, 1440), (3440, 1440), (3840, 2160)] {
                    let game = WindowRect { hwnd: 0, pid: 0, x: -2560, y: 120, width, height };
                    for theme in [UiTheme::LiquidGlass, UiTheme::Graphite] {
                        cfg.ui_theme = theme;
                        for scale in [50, 100, 140, 200] {
                            cfg.streak.scale = scale;
                            for style in 0..=2 {
                                cfg.streak_theme = style;
                                let (old, ox, oy) = render_streak_overlay(&cfg, Some(&full), Some(game));
                                let (new, nx, ny) = render_streak_overlay(&cfg, competitive.image.as_ref(), Some(game));
                                assert_eq!((ox, oy, old.width(), old.height()), (nx, ny, new.width(), new.height()), "{key}");
                                assert!(nx >= game.x && ny >= game.y);
                                assert!(nx + new.width() as i32 <= game.x + width && ny + new.height() as i32 <= game.y + height);
                                if style == 2 {
                                    // The right edge of each existing Classic Portrait slot (LiquidGlass: 11 + 108, Graphite: 6 + 124).
                                    let edge = if theme == UiTheme::LiquidGlass { 119 } else { 130 };
                                    let stride = old.width() as usize * 4;
                                    let start = ((edge * scale as usize).div_ceil(100) + 1) * 4;
                                    assert!(old.data().chunks_exact(stride).zip(new.data().chunks_exact(stride))
                                        .all(|(a, b)| a[start..] == b[start..]), "{key}");
                                } else {
                                    assert_eq!(old.data(), new.data(), "{key}");
                                }
                            }
                        }
                    }
                }
            }
            rendered += 1;
        }
        assert_eq!(rendered, manifest.portraits.len());
    }

    #[test]
    fn bundled_assets_competitive_pack_is_used_when_external_pack_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("assets/portraits")).unwrap();
        std::fs::create_dir_all(root.join("assets/portrait-packs/competitive")).unwrap();
        image::RgbaImage::from_pixel(15, 30, image::Rgba([255, 0, 0, 255]))
            .save(root.join("assets/portraits/K18_TheOni_Portrait.png"))
            .unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([10, 200, 30, 255]))
            .save(root.join("assets/portrait-packs/competitive/oni-comp.png"))
            .unwrap();
        let value = serde_json::json!({"schema_version":1,"portraits":{"theoni":{
            "file":"oni-comp.png","title":"Bundled outfit","source":"https://example.com/asset","usage":"Bundled test"}}});
        std::fs::write(
            root.join("assets/portrait-packs/competitive/manifest.json"),
            value.to_string(),
        )
        .unwrap();
        let cfg = Config {
            streak_character: "The Oni (Они)".into(),
            streak_portrait_set: StreakPortraitSet::Competitive,
            ..Config::default()
        };
        let loaded = load(root, &cfg);
        assert!(loaded.image.is_some());
        assert_eq!(loaded.status, "Competitive · Bundled outfit");
    }

    #[test]
    #[ignore = "Requires the locally retained research images; exports visual review PNGs"]
    fn export_research_winstreak_previews() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = root.join("target/qa/comp-widgets");
        std::fs::create_dir_all(&out).unwrap();
        for (key, character, image_file) in [
            ("oni-titan", "The Oni (Они)", "titan-outfit.webp"),
            ("oni-blind", "The Oni (Они)", "oni-outfit.webp"),
            ("blight-ice", "The Blight (Мор)", "blight-outfit.webp"),
            (
                "claudette-prestige",
                "Surv: Claudette Morel (Клодетт)",
                "clau-outfit.webp",
            ),
        ] {
            let reference = StreakPortrait::new(decode_portrait(
                &root.join("target/qa/comp-refs").join(image_file),
                None,
            )
            .unwrap());
            let mut cfg = Config {
                streak_character: character.into(),
                streak_current: 42,
                streak_best: 57,
                streak_world_record: 1992,
                session_wins: 11,
                session_losses: 1,
                ..Config::default()
            };
            let stock = load(root, &cfg).image.unwrap();
            for (name, theme) in [
                ("glass", UiTheme::LiquidGlass),
                ("graphite", UiTheme::Graphite),
            ] {
                cfg.ui_theme = theme;
                for style in 0..=2 {
                    cfg.streak_theme = style;
                    for scale in [50, 100, 180] {
                        cfg.streak.scale = scale;
                        for (kind, portrait) in [("classic", &stock), ("comp", &reference)] {
                            let (image, _, _) = render_streak_overlay(&cfg, Some(portrait), None);
                            image
                                .save_png(
                                    out.join(format!("{key}-{name}-{style}-{scale}-{kind}.png")),
                                )
                                .unwrap();
                        }
                    }
                }
            }
            for (width, height) in [
                (1280, 720),
                (1280, 1024),
                (1920, 1080),
                (2560, 1440),
                (3840, 2160),
            ] {
                let game = WindowRect {
                    hwnd: 0,
                    pid: 0,
                    x: 0,
                    y: 0,
                    width,
                    height,
                };
                let (image, x, y) = render_streak_overlay(&cfg, Some(&reference), Some(game));
                assert!(
                    x >= 0
                        && y >= 0
                        && x + image.width() as i32 <= width
                        && y + image.height() as i32 <= height
                );
            }
        }
    }
}
