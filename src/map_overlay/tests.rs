use std::path::{Path, PathBuf};

use image::{ImageFormat, RgbaImage};

use crate::capture::Frame;
use crate::config::Config;
use super::*;


#[test]
fn corrupted_map_names_use_the_embedded_aliases() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("assets/data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("map_names.json"), b"{!broken").unwrap();
    let catalog = MapCatalog::load(root.path());
    assert_eq!(catalog.match_ocr_name(&["Hartshorne Mall".into()]), Some("Hartshorne Mall"));
}

#[test]
fn recognizes_hartshorne_mall_when_no_scheme_is_available() {
    let mut catalog = MapCatalog::load(Path::new("."));
    catalog.entries.retain(|entry| entry.name_en != "Hartshorne Mall");
    for lines in [
        vec!["Hartshorne Mall".into(), "The Subdivisions".into()],
        vec!["HARTSHORNE".into(), "MALL".into()],
        vec!["ТОРГОВЫЙ ЦЕНТР".into(), "ХАРТШОРН".into()],
    ] {
        assert!(catalog.match_ocr_filtered(&lines, "Hens333", &[]).is_none());
        assert_eq!(catalog.match_ocr_name(&lines), Some("Hartshorne Mall"));
    }
    assert_eq!(catalog.unschematized_maps_matching("хартшорн").len(), 1);
    assert_eq!(catalog.match_ocr_name(&["The Subdivisions".into()]), None);
}

#[test]
fn reported_intro_uses_runtime_capture_geometry_at_common_resolutions() {
    let fixture = image::load_from_memory(include_bytes!("../../tests/fixtures/map-ocr/midwich-reported-title.png"))
        .unwrap().into_rgba8();
    let mut original = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([32, 32, 32, 255]));
    image::imageops::replace(&mut original, &fixture, 0, 798);
    let catalog = MapCatalog::load(Path::new("."));
    let ocr = crate::vision::WinOcr::new();
    for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160), (1920, 1200), (3440, 1440)] {
        let mut viewport = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
        let game_w = w.min(h * 16 / 9);
        let game_h = h.min(w * 9 / 16);
        let resized = image::imageops::resize(&original, game_w, game_h, image::imageops::FilterType::Triangle);
        image::imageops::replace(&mut viewport, &resized, i64::from((w - game_w) / 2), i64::from((h - game_h) / 2));
        let mut bgra = viewport.into_raw();
        for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
        let frame = Frame::from_bgra(w, h, bgra).into_game_view();
        let (x, y, cw, ch) = map_intro_region(frame.width as i32, frame.height as i32);
        let roi = frame.crop(x, y, cw, ch);
        assert!(may_contain_intro_title(&roi), "fast probe missed the title at {w}×{h}");
        let primary = ocr.recognize_frame_with_mode(&roi, 2);
        let entry = catalog.match_ocr_filtered(&primary, "Hens333", &[]).or_else(|| {
            let fallback = ocr.recognize_frame_with_mode(&dim_map_intro_frame(&roi), 2);
            catalog.match_ocr_filtered(&fallback, "Hens333", &[])
                .or_else(|| catalog.match_intro_realm(&fallback, "Hens333", &[]))
        });
        assert_eq!(entry.map(|e| e.name_en.as_str()), Some("Midwich Elementary School"), "{w}×{h}: {primary:?}");
    }
    assert!(!may_contain_intro_title(&Frame::from_bgra(640, 200, vec![0; 640 * 200 * 4])));
}

#[test]
fn every_catalog_map_can_be_identified_by_its_localized_name_and_realm() {
    let catalog = MapCatalog::load(Path::new("."));
    assert!(catalog.translations.len() >= 46);
    for map in &catalog.translations {
        for name in &map.all_names {
            for realm in &map.realm_names {
                let footer = format!("{realm} - {name}");
                assert_eq!(catalog.match_tab_map_name(&[footer.clone()]), Some(map.key.as_str()), "{footer}");
            }
        }
    }
}

#[test]
fn distinct_realm_fallback_and_localized_tab_titles_use_catalog_data() {
    let catalog = MapCatalog::load(Path::new("."));
    for (title, expected) in [
        ("SILENT HILL — ESCUELA DE PRIMARIA MIDWICH", "Midwich Elementary School"),
        ("SILENT HILL — ÉCOLE PRIMAIRE MIDWICH", "Midwich Elementary School"),
        ("САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ ШКОЛА МИДВИЧА", "Midwich Elementary School"),
    ] {
        assert_eq!(catalog.match_tab_map_name(&[title.into()]), Some(expected));
    }
    assert!(catalog.match_intro_realm(&["AUTOHAVEN WRECKERS".into()], "Hens333", &[]).is_none());
    assert_eq!(catalog.match_intro_realm(&["SILENT HILL".into()], "Hens333", &[])
        .map(|entry| entry.name_en.as_str()), Some("Midwich Elementary School"));
}

#[test]
fn midwich_tab_accepts_a_wrapped_or_partially_read_title() {
    let catalog = MapCatalog::load(Path::new("."));
    let allowed = ["Hens333".into()];
    for lines in [
        vec!["SILENT HILL", "MIDWICH ELEMENTARY SCHOOL", "A_Escape_02"],
        vec!["САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ", "ШКОЛА МИДВИЧА"],
        vec!["SILENT HILL — MIDWICH ELEMFNTARY SCH00L", "A_Escape_02"],
        vec!["САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ ШК0ЛА МИДВИЧА"],
        vec!["SILENT HILL — MIDWICH ELEMENTARY"],
    ] {
        let lines: Vec<_> = lines.into_iter().map(str::to_owned).collect();
        assert_eq!(
            catalog.match_tab_map(&lines, "Hens333", &allowed).map(|entry| entry.name_en.as_str()),
            Some("Midwich Elementary School"),
            "{lines:?}",
        );
        assert_eq!(catalog.match_tab_map_name(&lines), Some("Midwich Elementary School"));
    }
    for lines in [
        vec!["SILENT HILL", "A_Escape_02"],
        vec!["RACCOON CITY — MIDWICH ELEMENTARY SCHOOL"],
        vec!["SILENT HILL — THE GAME"],
        vec!["SILENT HILL — MIDWICH", "GIDEON MEAT PLANT — THE GAME"],
    ] {
        let lines: Vec<_> = lines.into_iter().map(str::to_owned).collect();
        assert!(catalog.match_tab_map(&lines, "Hens333", &allowed).is_none(), "{lines:?}");
        assert!(catalog.match_tab_map_name(&lines).is_none(), "{lines:?}");
    }
}

#[test]
fn midwich_ocr_from_reported_intro_and_tab() {
    use crate::capture::Frame;
    use crate::vision::WinOcr;
    let catalog = MapCatalog::load(Path::new("."));
    let ocr = WinOcr::new();
    let load = |bytes| {
        let image = image::load_from_memory(bytes).unwrap().into_rgba8();
        let (w, h) = image.dimensions();
        let mut bgra = image.into_raw();
        for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
        Frame::from_bgra(w, h, bgra)
    };
    let intro_frame = load(include_bytes!("../../tests/fixtures/map-ocr/midwich-intro.png"));
    let intro = ocr.recognize_frame_with_mode(&intro_frame, 2);
    let fallback = ocr.recognize_frame_with_mode(&dim_map_intro_frame(&intro_frame), 1);
    let allowed = ["Hens333".into()];
    let intro_map = catalog.match_ocr_filtered(&intro, "Hens333", &allowed)
        .or_else(|| catalog.match_ocr_filtered(&fallback, "Hens333", &allowed))
        .or_else(|| catalog.match_intro_realm(&fallback, "Hens333", &allowed));
    assert_eq!(intro_map.map(|e| e.name_en.as_str()), Some("Midwich Elementary School"), "Intro OCR: {intro:?}, fallback OCR: {fallback:?}");
    let detected = intro_map.unwrap();

    let fixture = image::load_from_memory(include_bytes!("../../tests/fixtures/map-ocr/midwich-tab.png")).unwrap().into_rgba8();
    let mut screen = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([21, 23, 25, 255]));
    image::imageops::replace(&mut screen, &fixture, 740, 863);
    let mut bgra = screen.into_raw();
    for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let footer = tab_map_footer_frame(&Frame::from_bgra(1920, 1080, bgra));
    let tab = ocr.recognize_frame(&footer);
    let enhanced = ocr.recognize_frame_with_mode(&boost_map_text(&footer), 1);
    let tab_map = catalog.match_tab_map(&tab, "Hens333", &allowed)
        .or_else(|| catalog.match_tab_map(&enhanced, "Hens333", &allowed));
    assert!(tab_map.is_some_and(|entry| detected.same_map(entry)), "Tab OCR: {tab:?}, enhanced OCR: {enhanced:?}");

    let russian = ["САЙЛЕНТ ХИЛЛ НАЧАЛЬНАЯ ШКОЛА МИДВИЧА".into(), "A_Escape_02".into()];
    assert!(detected.same_map(catalog.match_tab_map(&russian, "Hens333", &allowed).unwrap()));
    for lines in [
        &["САЙЛЕНТ ХИЛЛ".into()][..],
        &["САЙЛЕНТХИЛЛ".into()][..],
    ] {
        assert!(detected.same_map(catalog.match_intro_realm(lines, "Hens333", &allowed).unwrap()));
    }
    assert!(catalog.match_intro_realm(&["SILENT".into()], "Hens333", &allowed).is_none());
}

#[test]
fn tab_footer_matches_the_realm_and_map_before_choosing_a_scheme() {
    let mut catalog = MapCatalog::load(Path::new("."));
    catalog.apply_images_index_json(EMBEDDED_IMAGES_INDEX);
    let select = |lines: &[&str], preferred: &str, allowed: &[String]| {
        let lines: Vec<_> = lines.iter().map(ToString::to_string).collect();
        catalog.match_tab_map(&lines, preferred, allowed)
    };
    let screenshot = ["DVARKA DEEPWOOD - NOSTROMO WRECKAGE", "213"];
    let hens = select(&screenshot, "Hens333", &[]).unwrap();
    let kaiser = select(&screenshot, "KaiserAleex", &[]).unwrap();
    assert_ne!(hens.file_path, kaiser.file_path);
    assert!(hens.same_map(kaiser));
    assert_eq!(select(&screenshot, "KaiserAleex", &["Hens333".into()]).unwrap().creator, "Hens333");
    assert!(select(&["RACCOON CITY - NOSTROMO WRECKAGE"], "Hens333", &[]).is_none());
    assert!(select(&["NOSTROMO WRECKAGE", "213"], "Hens333", &[]).is_none());
    assert!(select(&["DVARKA DEEPWOOD - NOSTROMO WRECKAGE", "DVARKA DEEPWOOD - TOBA LANDING"], "Hens333", &[]).is_none());
    let floor = select(&["МЯСОКОМБИНАТ «ГИДЕОН»—ИГРА"], "KaiserAleex", &[]).unwrap();
    assert_eq!(floor.creator, "KaiserAleex");
    assert!(floor.same_map(select(&["GIDEON MEAT PLANT - THE GAME"], "Hens333", &[]).unwrap()));
    let east = select(&["RACCOON CITY - RACCOON CITY POLICE STATION EAST WING"], "Hens333", &[]).unwrap();
    let west = select(&["RACCOON CITY - RACCOON CITY POLICE STATION WEST WING"], "Hens333", &[]).unwrap();
    assert!(!east.same_map(west));
}

#[test]
fn tab_footer_handles_variations_diacritics_typos_and_low_ui_scale() {
    let catalog = MapCatalog::load(Path::new("."));
    for (line, expected) in [
        ("THE MACMILLAN ESTATE — COAL TOWER II", "Coal Tower"),
        ("ПОМЕСТЬЕ МАКМИЛЛАН — УГОЛЬНАЯ БАШНЯ II", "Coal Tower"),
        ("SPRINGWOOD — BADHAM PRESCHOOL IV", "Badham Preschool"),
        ("СПРИНГВУД — ДЕТСКИЙ САД БЭДХЕМ III", "Badham Preschool"),
        ("ОРМОНД — КУРОРТ «ГОРА ОРМОНД» II", "Mount Ormond Resort"),
        ("LERY'S MEMORIAL INSTITUTE — TREATMENT THEATRE", "Treatment Theatre"),
        ("AUT0HAVEN WRECKERS — WRECKERS YARD", "Wreckers' Yard"),
        ("ПОМЕСТЬЕ МАКМИЛАН — УГОЛЬНАЯ БАШНR", "Coal Tower"),
        ("I THE MACMILLAN ESTATE — COAL TOWER", "Coal Tower"),
        ("RACCOON CITY — RACCOON CITY P0LICE STATION EAST WING", "Raccoon City Police Station East Wing"),
        ("RACCOON CITY — RACCOON CITY P0LICE STATION WEST WING", "Raccoon City Police Station West Wing"),
    ] {
        let lines = [line.to_string()];
        assert_eq!(
            catalog.match_tab_map_name(&lines),
            Some(expected),
            "match_tab_map_name failed on: {line}"
        );
        assert!(
            catalog.match_tab_map(&lines, "Hens333", &[]).is_some(),
            "match_tab_map failed on: {line}"
        );
    }
    // Verify widened Tab footer crop covers 70% UI scale (y ≈ 71%) through 105% UI scale (y ≈ 92%).
    let screen = Frame::from_bgra(1920, 1080, vec![0; 1920 * 1080 * 4]);
    let footer = tab_map_footer_frame(&screen);
    assert!(footer.origin_y <= 760, "must cover 70% UI scale footer y≈766: got {}", footer.origin_y);
    assert!(footer.origin_y + footer.height as i32 >= 990, "must cover 105% UI scale footer");
}

#[test]
#[ignore = "requires network and an isolated APPDATA profile"]
fn live_catalog_download_and_offline_map_reopen() {
    assert_eq!(std::env::var("DBD_OVERLAY_NETWORK_TEST").as_deref(), Ok("1"), "set DBD_OVERLAY_NETWORK_TEST=1 and use an isolated APPDATA");
    let json = MapCatalog::fetch_remote_index_json().unwrap();
    let mut catalog = MapCatalog::load(Path::new("."));
    catalog.apply_images_index_json(&json);
    let entry = catalog.entries.iter().find(|e| e.creator == "Hens333" && e.name_en == "Coal Tower").unwrap();
    let local = MapCatalog::cache_path_for(&entry.file_path);
    let (img, checksum) = MapCatalog::download_or_cached_map(entry).unwrap();
    assert!(img.frame(0).width() > 100 && img.frame(0).height() > 100);
    assert_eq!(checksum, entry.md5);
    let (cached, _) = load_cached_image(&local, entry.md5.as_deref(), || panic!("unexpected HTTP request")).unwrap();
    assert_eq!(img.frame(0), cached.frame(0));
    println!("Live catalog: {} maps, downloaded {} ({}x{})", catalog.entries.len(), entry.file_path, img.frame(0).width(), img.frame(0).height());
}

#[test]
fn switching_creator_preserves_floor_and_rejects_unrelated_maps() {
    let mut cat = MapCatalog::load(Path::new("."));
    let mut entries = Vec::new();
    for (creator, map) in [("A", "Test - Upper"), ("B", "Test - Lower"), ("B", "Test - Upper"), ("C", "Other")] {
        let mut entry = cat.entries[0].clone();
        entry.creator = creator.into();
        entry.name_en = map.into();
        entry.name_ru.clear();
        entry.file_path = format!("{creator}/{map}");
        entries.push(entry);
    }
    cat.entries = entries;
    assert_eq!(cat.find_same_map_for_creator("A/Test - Upper", "B").unwrap().name_en, "Test - Upper");
    assert!(cat.find_same_map_for_creator("A/Test - Upper", "C").is_none());
}

#[test]
fn cache_recovers_corrupt_images_and_reuses_valid_files_offline() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("map.png");
    let mut bytes = std::io::Cursor::new(Vec::new());
    let img = image::DynamicImage::new_rgba8(32, 32);
    img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let valid = bytes.into_inner();
    let mut broken = valid[..33].to_vec();
    broken.resize(300, 0);
    assert!(load_cached_image(&local, None, || Ok(broken.clone())).is_err());
    assert!(!local.exists());
    std::fs::write(&local, &broken).unwrap();
    assert_eq!(load_cached_image(&local, None, || Ok(valid.clone())).unwrap().0.frame(0).width(), 32);
    assert_eq!(std::fs::read(&local).unwrap(), valid);
    assert_eq!(load_cached_image(&local, None, || panic!("unnecessary download")).unwrap().0.frame(0).height(), 32);
}

#[test]
fn changed_map_checksum_refreshes_the_same_path_and_keeps_offline_fallback() {
    assert_eq!(image_md5(b"abc").as_deref(), Some("900150983cd24fb0d6963f7d28e17f72"));
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("map.png");
    let encode = |size| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(size, size).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let old = encode(20);
    let new = encode(32);
    let old_hash = image_md5(&old).unwrap();
    let new_hash = image_md5(&new).unwrap();
    let json = format!(r#"[{{"filePath":"maps/Hens333/Realm/Some Map.png","md5":"{new_hash}"}}]"#);
    let mut catalog = MapCatalog::load(Path::new("."));
    catalog.apply_images_index_json(&json);
    let expected = catalog.entries[0].md5.as_deref();
    assert_eq!(expected, Some(new_hash.as_str()));
    std::fs::write(&local, &old).unwrap();

    let (offline, revision) = load_cached_image(&local, expected, || Err("offline".into())).unwrap();
    assert_eq!(offline.frame(0).width(), 20);
    assert_eq!(revision.as_deref(), Some(old_hash.as_str()));
    load_cached_image(&local, expected, || Ok(encode(24))).unwrap();
    assert_eq!(std::fs::read(&local).unwrap(), old, "a mismatched response cannot replace the cache");

    let (current, revision) = load_cached_image(&local, expected, || Ok(new.clone())).unwrap();
    assert_eq!((current.frame(0).width(), revision.as_deref()), (32, Some(new_hash.as_str())));
    assert_eq!(std::fs::read(&local).unwrap(), new);
    assert_eq!(load_cached_image(&local, expected, || panic!("already current")).unwrap().0.frame(0).width(), 32);
}

#[test]
fn catalog_loads_embedded_luca_entries_and_decodes_webp() {
    let cat = MapCatalog::load(Path::new("nonexistent_dir"));
    assert!(cat.entries.len() >= 200, "expected >=200 entries, got {}", cat.entries.len());
    assert!(cat.creators.contains(&"Hens333".to_string()));
    assert!(cat.creators.contains(&"KaiserAleex".to_string()));
    let webp = Path::new("target/test_coal.webp");
    if webp.is_file() {
        let img = image::open(webp).expect("should decode LucaFontanot Coal Tower.webp");
        assert!(img.width() > 100 && img.height() > 100);
    }
}

#[test]
fn hens_midwich_plays_six_gif_frames_from_download_and_offline_cache() {
    let bytes = include_bytes!("../../tests/fixtures/map-ocr/hens-midwich.webp");
    let catalog = MapCatalog::load(Path::new("."));
    let entry = catalog.match_tab_map(
        &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "Hens333", &[],
    ).unwrap();
    assert_eq!(entry.creator, "Hens333");
    let kaiser = catalog.match_tab_map(
        &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "KaiserAleex", &[],
    ).unwrap();
    assert!(entry.same_map(kaiser));
    assert_eq!(catalog.find_same_map_for_creator(&kaiser.file_path, "Hens333").unwrap().file_path, entry.file_path);
    assert_eq!(entry.md5, image_md5(bytes));
    assert_eq!(image::guess_format(bytes).unwrap(), ImageFormat::Gif);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("midwich.webp");
    let hash = entry.md5.as_deref();
    let (online, _) = load_cached_image(&path, hash, || Ok(bytes.to_vec())).unwrap();
    let (offline, _) = load_cached_image(&path, hash, || panic!("offline cache should be enough")).unwrap();
    assert_eq!(online.frames.len(), 6);
    assert_ne!(online.frame(0), online.frame(1));
    assert_eq!(&*online.frames, &*offline.frames);
    assert_eq!(offline.playback_at(0).0, 0);
    assert_eq!(offline.playback_at(offline.frames[0].0).0, 1);
    assert_eq!(offline.playback_at(offline.frames[5].0).0, 0);
    let map = LoadedMapImage {
        file_path: entry.file_path.clone(), md5: entry.md5.clone(), creator: entry.creator.clone(),
        title: entry.overlay_title(), picture: offline,
    };
    let cfg = Config::default();
    let (a, x1, y1) = render_map_overlay(&cfg, Some(&map), None, 0);
    let (b, x2, y2) = render_map_overlay(&cfg, Some(&map), None, 1);
    assert_eq!((x1, y1, a.width(), a.height()), (x2, y2, b.width(), b.height()));
    assert_ne!(a.data(), b.data());
}

#[test]
fn animated_webp_and_apng_publish_frames_while_static_maps_do_not_tick() {
    // Decoder fixtures from image-rs/image-webp (reset_animation.webp)
    // and image-rs/image (tests/images/png/apng/ball.png).
    for bytes in [
        include_bytes!("../../tests/fixtures/map-ocr/animated-sample.webp").as_slice(),
        include_bytes!("../../tests/fixtures/map-ocr/animated-sample.png").as_slice(),
    ] {
        let picture = decode_map(bytes).unwrap();
        assert!(picture.frames.len() >= 2);
        assert_eq!(picture.playback_at(picture.frames[0].0).0, 1);
    }
    let picture = MapPicture::from(RgbaImage::new(8, 8));
    assert_eq!(picture.playback_at(100_000), (0, None));
}

#[test]
#[ignore = "requires a snapshot of the upstream index and map files"]
fn audit_upstream_map_pack() {
    let folder = PathBuf::from(std::env::var_os("DBD_MAP_AUDIT_DIR").expect("path to map snapshot"));
    let index = std::fs::read_to_string(folder.join("images.json")).unwrap();
    let mut catalog = MapCatalog::load(Path::new("."));
    catalog.apply_images_index_json(&index);
    assert_eq!(catalog.entries.len(), serde_json::from_str::<Vec<ImagesIndexItem>>(&index).unwrap().len());
    let mut animated = Vec::new();
    let mut problems = Vec::new();
    for entry in &catalog.entries {
        let local = MapCatalog::cache_path_for(&entry.file_path);
        let bytes = std::fs::read(folder.join(local.file_name().unwrap())).unwrap();
        assert_eq!(entry.md5, image_md5(&bytes), "{}", entry.file_path);
        match decode_map(&bytes) {
            Ok(picture) if picture.frames.len() > 1 => animated.push((&entry.file_path, picture.frames.len())),
            Ok(_) => {}
            Err(error) => problems.push(format!("{}: {error}", entry.file_path)),
        }
    }
    println!("{} maps across {} creators, animated: {animated:?}", catalog.entries.len(), catalog.creators.len());
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn hens_callouts_html_parser_merges_new_maps_dark_pack_and_deduplicates() {
    let html = r#"
<section class="realm" id="macmillan-estate"><h2 class="realm-name"><span class="tick"></span>MacMillan Estate<span class="realm-count">5<span data-variation>+5 old</span></span></h2><ul>
<li data-map="coal tower"><a href="/callouts/coal-tower"><img src="/_astro/coal-tower.B6Izm6ck_ZsA0VD.webp" data-style="classic"><img src="/_astro/coal-tower.DARK1234_abcde.webp" data-style="dark"><span class="map-name">Coal Tower</span></a></li>
<li data-map="coal tower ii" data-variation><a href="/callouts/coal-tower-ii"><img src="/_astro/coal-tower-ii.B6Izm6ck_ZsA0VD.webp" data-style="classic"><span class="map-name">Coal Tower II</span></a></li>
</ul></section>
<section class="realm" id="raccoon-city"><h2 class="realm-name"><span class="tick"></span>Raccoon City<span class="realm-count">2</span></h2><ul>
<li data-map="rpd east wing"><a href="/callouts/rpd-east-wing"><img src="/_astro/rpd-east-wing.CI_1Bknc_bbbkA.webp" data-style="classic"><img src="/_astro/rpd-east-wing.DARK5678_xyz.webp" data-style="dark"><span class="map-name">RPD East Wing</span></a></li>
</ul></section>
<section class="realm" id="the-subdivisions"><h2 class="realm-name"><span class="tick"></span>The Subdivisions<span class="realm-count">1</span></h2><ul>
<li data-map="hartshorne mall"><a href="/callouts/hartshorne-mall"><img src="/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp" data-style="classic"><img src="/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp" data-style="dark"><span class="map-name">Hartshorne Mall</span></a></li>
</ul></section>
<section class="realm" id="new-realm"><h2 class="realm-name"><span class="tick"></span>Neon &#39;84<span class="realm-count">1</span></h2><ul>
<li data-map="future lab"><a href="/callouts/future-lab"><img src="/_astro/future-lab.AaBbCcDd_EfGhI.webp" data-style="classic"><span class="map-name">Future Lab</span></a></li>
</ul></section>"#;
    let parsed = parse_hens_callouts_html(html);
    assert_eq!(parsed.len(), 4, "data-variation Coal Tower II must be skipped: {parsed:?}");
    assert_eq!(parsed[0].realm, "MacMillan Estate");
    assert_eq!(parsed[0].name, "Coal Tower");
    assert!(parsed[0].dark_url.is_some());
    assert_eq!(parsed[2].realm, "The Subdivisions");
    assert_eq!(parsed[2].name, "Hartshorne Mall");
    assert!(parsed[2].dark_url.is_none(), "identical classic/dark URL should collapse to None");
    assert_eq!(parsed[3].realm, "Neon '84");
    assert_eq!(parsed[3].name, "Future Lab");

    // Verify loaded default catalog has Hartshorne Mall in Hens333 without duplicating existing Luca maps,
    // exposes Hens333 (Dark), and auto-detects Hartshorne Mall in both EN and RU!
    let mut catalog = MapCatalog::load(Path::new("."));
    assert_eq!(catalog.creators[0], "Hens333");
    assert_eq!(catalog.creators[1], "Hens333 (Dark)");
    let hens_count = catalog.count_for_creator("Hens333");
    assert_eq!(hens_count, 46, "Hens333 should have 45 Luca maps + 1 Hartshorne Mall with zero duplicates");
    let dark_count = catalog.count_for_creator("Hens333 (Dark)");
    assert!(dark_count >= 44, "Hens333 (Dark) should expose full Hens map set, got {dark_count}");

    for lines in [
        vec!["HARTSHORNE MALL".into()],
        vec!["ТОРГОВЫЙ ЦЕНТР ХАРТШОРН".into()],
    ] {
        let m = catalog.match_ocr(&lines, "Hens333").expect("Hartshorne Mall OCR match");
        assert_eq!(m.creator, "Hens333");
        assert_eq!(m.name_en, "Hartshorne Mall");
        assert!(m.source_url.as_deref().is_some_and(|u| u.starts_with("https://hens333.com/_astro/hartshorne-mall.")));
    }
    for tab_lines in [
        vec!["THE SUBDIVISIONS - HARTSHORNE MALL".into()],
        vec!["ПОДОТДЕЛЫ - ТОРГОВЫЙ ЦЕНТР ХАРТШОРН".into()],
    ] {
        let m = catalog.match_tab_map(&tab_lines, "Hens333", &[]).expect("Hartshorne Mall Tab match");
        assert_eq!(m.creator, "Hens333");
        assert_eq!(m.name_en, "Hartshorne Mall");
    }

    // Future map not yet in map_names.json still works immediately via EN OCR & Tab when fetched from hens333.com!
    catalog.apply_hens_callouts(&parsed);
    assert_eq!(catalog.entries.iter().filter(|e| e.creator == "Hens333" && e.name_en == "Coal Tower").count(), 1);
    assert_eq!(catalog.entries.iter().filter(|e| e.creator == "Hens333" && e.name_en.contains("East Wing")).count(), 1);
    let future = catalog.match_ocr(&["FUTURE LAB".into()], "Hens333").expect("brand-new future map matches");
    assert_eq!(future.creator, "Hens333");
    assert_eq!(future.name_en, "Future Lab");
    let future_tab = catalog.match_tab_map(&["NEON '84 - FUTURE LAB".into()], "Hens333", &[])
        .expect("brand-new future map Tab matches");
    assert_eq!(future_tab.name_en, "Future Lab");
}

#[test]
fn hens_full_res_url_and_url_cache_invalidation_with_offline_fallback() {
    assert_eq!(
        hens_full_res_url("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp").as_deref(),
        Some("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1.webp")
    );
    assert_eq!(
        hens_full_res_url("https://hens333.com/_astro/the-pale-rose.DI_f5s_n_Z1Lrhug.webp").as_deref(),
        Some("https://hens333.com/_astro/the-pale-rose.DI_f5s_n.webp")
    );
    assert_eq!(
        hens_full_res_url("https://hens333.com/_astro/fallen-refuge.C3z_V0OH_ktQyD.webp").as_deref(),
        Some("https://hens333.com/_astro/fallen-refuge.C3z_V0OH.webp")
    );
    assert_eq!(hens_full_res_url("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1.webp"), None);

    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("hartshorne.png");
    let mut png_v1 = Vec::new();
    image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([20, 40, 80, 255])))
        .write_to(&mut std::io::Cursor::new(&mut png_v1), ImageFormat::Png)
        .unwrap();
    let mut png_v2 = Vec::new();
    image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([200, 120, 40, 255])))
        .write_to(&mut std::io::Cursor::new(&mut png_v2), ImageFormat::Png)
        .unwrap();

    let u1 = "https://hens333.com/_astro/hartshorne-mall.AAAAAAAA_11111.webp";
    let u2 = "https://hens333.com/_astro/hartshorne-mall.BBBBBBBB_22222.webp";

    let (pic1, rev1) = load_cached_url_image(&local, u1, || Ok(png_v1.clone())).unwrap();
    assert_eq!(rev1.as_deref(), Some(u1));
    assert_eq!(pic1.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

    // Same URL -> instant cache hit with zero network call
    let (cached, rev_c) = load_cached_url_image(&local, u1, || panic!("unexpected network fetch")).unwrap();
    assert_eq!(rev_c.as_deref(), Some(u1));
    assert_eq!(cached.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

    // Updated URL while offline -> falls back to stale v1 cache gracefully
    let (stale, rev_s) = load_cached_url_image(&local, u2, || Err("offline".into())).unwrap();
    assert_eq!(rev_s.as_deref(), Some(u1));
    assert_eq!(stale.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

    // Updated URL while online -> downloads v2 and updates sidecar
    let (fresh, rev_f) = load_cached_url_image(&local, u2, || Ok(png_v2.clone())).unwrap();
    assert_eq!(rev_f.as_deref(), Some(u2));
    assert_eq!(fresh.frame(0).get_pixel(0, 0).0, [200, 120, 40, 255]);
}

#[test]
fn endgame_ocr_rejects_short_word_prose_but_accepts_real_key_hints() {
    assert!(!is_endgame_ocr(&["Are you ready".into()]));
    assert!(!is_endgame_ocr(&["You can continue".into()]));
    assert!(!is_endgame_ocr(&["Вы не готовы".into()]));
    assert!(is_endgame_ocr(&["Не готов".into()]));
    assert!(is_endgame_ocr(&["[ESC] CONTINUE".into()]));
    assert!(is_endgame_ocr(&["SPECTATE CONTINUE".into()]));
    assert!(is_endgame_ocr(&["НАБЛЮДАТЬ ПРОДОЛЖИТЬ".into()]));
    // Main Menu bottom-left `QUIT [ESC]` / `ВЫХОД [ESC]` confirms Lobby, while mid-match `BACK [ESC]` / bare `QUIT` do not!
    assert!(is_endgame_ocr(&["QUIT [ESC]".into()]));
    assert!(is_endgame_ocr(&["QUlT [Escl".into()]));
    assert!(is_endgame_ocr(&["ВЫХОД [ESC]".into()]));
    assert!(!is_endgame_ocr(&["BACK [ESC]".into()]));
    assert!(!is_endgame_ocr(&["QUIT".into()]));
}

#[test]
fn split_tab_realm_and_title_handles_dropped_apostrophes_and_merged_realm_words() {
    // `fold("Léry's Memorial Institute")` splits `lery's` into two words ("lery s"), whereas
    // OCR frequently drops the apostrophe ("lerys memorial institute treatment theatre").
    let realm = fold("Léry's Memorial Institute");
    let ocr = fold("LERYS MEMORIAL INSTITUTE - TREATMENT THEATRE");
    let (title, dist) = split_tab_realm_and_title(&ocr, &realm)
        .expect("dropped apostrophe in realm must still split cleanly");
    assert_eq!(title, "treatment theatre");
    assert_eq!(dist, 0);

    // Merged realm words (e.g. OCR drops a space in "Coldwind Farm")
    let realm2 = fold("Coldwind Farm");
    let ocr2 = fold("COLDWINDFARM ROTTEN FIELDS");
    let (title2, dist2) = split_tab_realm_and_title(&ocr2, &realm2)
        .expect("merged realm words must still split cleanly");
    assert_eq!(title2, "rotten fields");
    assert_eq!(dist2, 0);
}

#[test]
fn gameplay_dead_hard_prompt_never_falsely_matches_dead_sands() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);
    let dead_hard_lines: Vec<String> = [
        "THROW<TAP)",
        "E DEAD HARD",
        "DEAD HARDS",
        "THROW (TAP) / CHARGE (HOLD)",
        "Nea Karlsson",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert!(
        catalog.match_ocr(&dead_hard_lines, "Hens333").is_none(),
        "In-game [E] DEAD HARD prompt must never falsely match Dead Sands"
    );

    // Genuine Dead Sands intro (exact or 1-char OCR typo) must still match cleanly.
    let exact = catalog.match_ocr(&["DEAD SANDS".into(), "FORSAKEN BONEYARD".into()], "Hens333");
    assert_eq!(exact.map(|e| e.name_en.as_str()), Some("Dead Sands"));
    let one_typo = catalog.match_ocr(&["DEAD SAND5".into()], "Hens333");
    assert_eq!(one_typo.map(|e| e.name_en.as_str()), Some("Dead Sands"));
}

#[test]
fn map_audit_regressions_4k_short_intro_gideon_realm_apostrophe_german_and_wrapped_fuzzy() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);

    // 1. 4K short title banner ("ИГРА" = 4 compact letters on 1498x345 intro ROI) must pass `may_contain_intro_title`.
    let (w4k, h4k) = (1498u32, 345u32);
    let mut buf4k = vec![18u8; (w4k * h4k * 4) as usize];
    for ch in 0..4u32 {
        let x0 = 140 + ch * 52;
        for y in 130..186u32 {
            for x in x0..(x0 + 30) {
                let stroke = y < 140 || y >= 176 || x < x0 + 10;
                if stroke {
                    let off = ((y * w4k + x) * 4) as usize;
                    buf4k[off] = 235;
                    buf4k[off + 1] = 235;
                    buf4k[off + 2] = 235;
                    buf4k[off + 3] = 255;
                }
            }
        }
    }
    assert!(
        may_contain_intro_title(&Frame::from_bgra(w4k, h4k, buf4k)),
        "short 4-letter 4K intro title must not be rejected by double-scaled width threshold"
    );

    // 2. Gideon Meat Plant ("StanleyWav/Gideon Meat Plant") gets Russian "Игра" translation.
    let stanley_gideon = catalog
        .entries
        .iter()
        .find(|e| e.creator == "StanleyWav" && e.realm.to_ascii_lowercase().contains("gideon"));
    if let Some(entry) = stanley_gideon {
        assert_eq!(entry.name_ru, "Игра");
        assert!(entry.all_names.iter().any(|n| n.eq_ignore_ascii_case("The Game")));
    }

    // 3. `match_intro_realm` strips leading "THE " so "THE SLEEPLESS DISTRICT" / "THE SUBDIVISIONS" match.
    assert!(
        catalog.match_intro_realm(&["THE SUBDIVISIONS".into()], "Hens333", &[]).is_some()
            || catalog.match_intro_realm(&["THE MACMILLAN ESTATE".into()], "Hens333", &[]).is_some(),
        "match_intro_realm must normalize leading 'THE '"
    );

    // 4. Dropped apostrophe in Tab map title ("MOTHERS DWELLING" -> "Mother's Dwelling").
    let mothers = catalog.match_tab_map(
        &["RED FOREST - MOTHERS DWELLING".into()],
        "Hens333",
        &[],
    );
    assert_eq!(
        mothers.map(|e| e.name_en.as_str()),
        Some("Mother's Dwelling"),
        "dropped apostrophe in Tab footer must still match Mother's Dwelling"
    );

    // 5. German directional compatibility prevents Ostflügel <-> Westflügel cross-matching.
    assert!(!super::ocr::directions_compatible(
        &fold("Raccoon City Police Station Ostflügel"),
        &fold("Raccoon City Police Station Westflügel"),
    ));
    assert!(super::ocr::directions_compatible(
        &fold("Raccoon City Police Station Ostflügel"),
        &fold("Raccoon City Police Station Ostflügel"),
    ));

    // 6. Wrapped 2-line intro with 1 OCR typo matches via 2-line fuzzy window.
    let wrapped = catalog.match_ocr(&["GARDEN OF".into(), "J0Y".into()], "Hens333");
    assert_eq!(wrapped.map(|e| e.name_en.as_str()), Some("Garden of Joy"));
}

#[test]
fn map_overlay_renders_without_title_bar_in_all_themes_and_styles() {
    let loaded = LoadedMapImage {
        file_path: "hens-midwich.webp".into(),
        md5: None,
        creator: "Hens333".into(),
        title: "Midwich Elementary School".into(),
        picture: decode_map(include_bytes!(
            "../../tests/fixtures/map-ocr/hens-midwich.webp"
        ))
        .unwrap(),
    };
    let src = loaded.picture.frame(0);
    let game = Some(crate::capture::WindowRect {
        hwnd: 0,
        pid: 0,
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    });
    for theme in [
        crate::config::UiTheme::Graphite,
        crate::config::UiTheme::LiquidGlass,
        crate::config::UiTheme::QuietGraphite,
    ] {
        for transparent in [false, true] {
            let mut cfg = Config::default();
            cfg.ui_theme = theme;
            cfg.map.scale = 100;
            cfg.map_transparent_style = transparent;
            let (pm, _, _) = render_map_overlay(&cfg, Some(&loaded), game, 0);
            let k = (390.0_f32 / src.width().max(1) as f32).min(390.0_f32 / src.height().max(1) as f32);
            let expected_h = (src.height() as f32 * k).round() as u32;
            assert_eq!(
                pm.height(),
                expected_h,
                "map overlay must render pure callout image without title bar ({theme:?}, transparent={transparent})"
            );
        }
    }
    // Empty placeholder also omits any title strip (strictly square 320x320 at 100% scale).
    let cfg = Config::default();
    let (empty_pm, _, _) = render_map_overlay(&cfg, None, game, 0);
    assert_eq!((empty_pm.width(), empty_pm.height()), (320, 320));
}

#[test]
fn mini_map_overlay_renders_pins_across_all_rotations_and_respects_toggle() {
    use crate::swf::{canonical_to_rotated, ActivePinView, SwfMapPinKind};

    let loaded = LoadedMapImage {
        file_path: "hens-midwich.webp".into(),
        md5: None,
        creator: "Hens333".into(),
        title: "Midwich Elementary School".into(),
        picture: decode_map(include_bytes!(
            "../../tests/fixtures/map-ocr/hens-midwich.webp"
        ))
        .unwrap(),
    };
    let game = Some(crate::capture::WindowRect {
        hwnd: 0,
        pid: 0,
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    });
    let pin = ActivePinView {
        id: "p1".into(),
        peer_id: "alice".into(),
        nick: "Alice".into(),
        kind: SwfMapPinKind::Killer,
        x: 0.20,
        y: 0.25,
        is_local: true,
        is_permanent: false,
        color_rgb: [56, 189, 248],
        remaining_frac: 0.85,
        fade_alpha: 1.0,
    };
    let perm_pin = ActivePinView {
        id: "p2".into(),
        peer_id: "bob".into(),
        nick: "Bob".into(),
        kind: SwfMapPinKind::Totem,
        x: 0.72,
        y: 0.68,
        is_local: false,
        is_permanent: true,
        color_rgb: [251, 191, 36],
        remaining_frac: 1.0,
        fade_alpha: 1.0,
    };
    // Verify readable-yet-compact badge radii on both mini-map and tactical map
    let mini_r = super::pins_render::pin_badge_radius((0.0, 0.0, 280.0, 280.0), true);
    let tac_r = super::pins_render::pin_badge_radius((0.0, 0.0, 720.0, 720.0), false);
    assert!((8.5..=12.5).contains(&mini_r), "expected readable mini pin radius 8.5..=12.5, got {mini_r}");
    assert!((13.5..=18.5).contains(&tac_r), "expected readable tactical pin radius 13.5..=18.5, got {tac_r}");

    for rot in [0, 90, 180, 270] {
        let mut cfg = Config::default();
        cfg.map_rotation = rot;
        cfg.swf_map_ping_show_mini = true;
        let (base, _, _) = render_map_overlay_with_pins(&cfg, Some(&loaded), game, 0, false, false, &[]);
        let (with_pin, _, _) = render_map_overlay_with_pins(
            &cfg,
            Some(&loaded),
            game,
            0,
            false,
            false,
            std::slice::from_ref(&pin),
        );
        assert_eq!((base.width(), base.height()), (with_pin.width(), with_pin.height()));
        assert_ne!(
            base.data(),
            with_pin.data(),
            "mini-overlay must visibly render active pins at rotation {rot}°"
        );

        // Verify the rendered pixel delta lands around the rotated coordinate (ru, rv)
        let (ru, rv) = canonical_to_rotated(pin.x, pin.y, rot);
        let cx = (ru * base.width() as f32).round() as usize;
        let cy = (rv * base.height() as f32).round() as usize;
        let mut local_diff_pixels = 0usize;
        for dy in -14_i32..=14 {
            for dx in -14_i32..=14 {
                let px = (cx as i32 + dx).clamp(0, base.width() as i32 - 1) as usize;
                let py = (cy as i32 + dy).clamp(0, base.height() as i32 - 1) as usize;
                let idx = (py * base.width() as usize + px) * 4;
                if base.data()[idx..idx + 4] != with_pin.data()[idx..idx + 4] {
                    local_diff_pixels += 1;
                }
            }
        }
        assert!(
            local_diff_pixels > 40,
            "expected pin artwork near rotated ({cx},{cy}) at {rot}°, found {local_diff_pixels} changed px"
        );

        // Permanent pin renders cleanly with distinct ring without crashing or fading
        cfg.swf_map_ping_show_mini = true;
        let (with_perm, _, _) = render_map_overlay_with_pins(
            &cfg,
            Some(&loaded),
            game,
            0,
            false,
            false,
            std::slice::from_ref(&perm_pin),
        );
        assert_ne!(base.data(), with_perm.data());

        // Disabling `swf_map_ping_show_mini` suppresses pin drawing completely
        cfg.swf_map_ping_show_mini = false;
        let (hidden, _, _) = render_map_overlay_with_pins(
            &cfg,
            Some(&loaded),
            game,
            0,
            false,
            false,
            std::slice::from_ref(&pin),
        );
        assert_eq!(base.data(), hidden.data());
    }
}

#[test]
fn transparent_cutout_removes_patterned_plus_crosses_and_title_counters_while_preserving_map() {
    use image::{Rgba, RgbaImage};

    // Build a realistic Hens333-style map (Sanctum of Wrath / Ormond):
    // - Dark navy canvas (38, 42, 72) tiled with tilted slate-blue '+' crosses (84, 94, 130)
    //   including crosses in the corners, floating in margins, touching the map border,
    //   and touching the floating white title letters!
    // - Crisp dark-bordered blue map polygon (142, 156, 232) with interior black rooms (M/S/P)
    //   and white callout marks.
    // - Floating outlined white title box at top with an 'O' counter hole of dark navy.
    let w = 400u32;
    let h = 420u32;
    let bg = Rgba([38, 42, 72, 255]);
    let cross = Rgba([84, 94, 130, 255]);
    let map_fill = Rgba([142, 156, 232, 255]);
    let black = Rgba([12, 14, 18, 255]);
    let white = Rgba([250, 252, 255, 255]);

    let mut img = RgbaImage::from_pixel(w, h, bg);
    let draw_cross = |im: &mut RgbaImage, cx: i32, cy: i32| {
        for d in -11i32..=11 {
            for t in -2i32..=2 {
                // Slightly tilted '+' cross (like Hens333 callouts)
                let pts = [
                    (cx + d, cy + t + d / 6),
                    (cx + t - d / 6, cy + d),
                ];
                for (px, py) in pts {
                    if px >= 0 && py >= 0 && (px as u32) < im.width() && (py as u32) < im.height() {
                        im.put_pixel(px as u32, py as u32, cross);
                    }
                }
            }
        }
    };
    // Tile crosses across the entire canvas (including top-left corner (1,1)!)
    draw_cross(&mut img, 2, 2);
    for gy in (24..410).step_by(56) {
        for gx in (24..390).step_by(62) {
            draw_cross(&mut img, gx + (gy / 28) % 2 * 18, gy);
        }
    }

    // Draw T-shaped Sanctum-like blue map polygon with 2px crisp dark border
    let in_map = |x: u32, y: u32| -> bool {
        ((60..340).contains(&x) && (60..200).contains(&y))
            || ((110..260).contains(&x) && (200..260).contains(&y))
            || ((20..300).contains(&x) && (260..380).contains(&y))
    };
    for y in 0..h {
        for x in 0..w {
            if in_map(x, y) {
                let border = x == 0
                    || y == 0
                    || !in_map(x - 1, y)
                    || !in_map(x + 1, y)
                    || !in_map(x, y - 1)
                    || !in_map(x, y + 1);
                img.put_pixel(x, y, if border { black } else { map_fill });
            }
        }
    }
    // Interior black main building 'M' + white 'M' glyph inside
    for y in 165..250 {
        for x in 150..215 {
            img.put_pixel(x, y, black);
        }
    }
    for y in 190..225 {
        for x in 172..192 {
            img.put_pixel(x, y, white);
        }
    }
    // Floating outlined white 'O' title letter at top (x=170..202, y=14..42) with dark-navy counter hole!
    for y in 14..=42 {
        for x in 170..=202 {
            let outer_edge = x == 170 || x == 202 || y == 14 || y == 42;
            let in_hole = (178..=194).contains(&x) && (22..=34).contains(&y);
            let inner_edge = !in_hole
                && ((177..=195).contains(&x) && (21..=35).contains(&y));
            if in_hole {
                img.put_pixel(x, y, bg);
            } else if outer_edge || inner_edge {
                img.put_pixel(x, y, black);
            } else {
                img.put_pixel(x, y, white);
            }
        }
    }

    let mut cut = img.clone();
    super::apply_transparent_cutout(&mut cut);

    // 1. Every floating '+' cross and margin pixel outside map & title must be transparent!
    let mut stray_outer_opaque = 0usize;
    for y in 0..h {
        for x in 0..w {
            let is_map_or_pad = in_map(x, y)
                || (x > 0 && in_map(x - 1, y))
                || (x + 1 < w && in_map(x + 1, y))
                || (y > 0 && in_map(x, y - 1))
                || (y + 1 < h && in_map(x, y + 1));
            let is_title = (169..=203).contains(&x) && (13..=43).contains(&y);
            if !is_map_or_pad && !is_title && cut.get_pixel(x, y)[3] > 24 {
                stray_outer_opaque += 1;
            }
        }
    }
    assert_eq!(
        stray_outer_opaque, 0,
        "patterned '+' crosses in outer margin must be completely removed, left {stray_outer_opaque} opaque px"
    );

    // 2. The dark-navy hole inside the floating title letter 'O' must also become transparent!
    assert!(
        cut.get_pixel(186, 28)[3] < 24,
        "enclosed background counter inside floating title letter 'O' must be transparent, got {:?}",
        cut.get_pixel(186, 28)
    );

    // 3. The white title strokes, blue map interior, and black interior 'M' room must stay fully opaque!
    assert_eq!(cut.get_pixel(174, 28)[3], 255, "floating white title stroke must stay opaque");
    assert_eq!(cut.get_pixel(100, 120)[3], 255, "map interior fill must stay opaque");
    assert_eq!(cut.get_pixel(160, 180)[3], 255, "interior black room M must stay opaque");
    assert_eq!(cut.get_pixel(182, 205)[3], 255, "white glyph inside black room M must stay opaque");

    // 4. Real Hens333 Midwich fixture: outer corners, margins (including '+' crosses), and title counters clean!
    let midwich = decode_map(include_bytes!(
        "../../tests/fixtures/map-ocr/hens-midwich.webp"
    ))
    .unwrap();
    let mut mid_cut = midwich.frame(0).clone();
    let (mw, mh) = mid_cut.dimensions();
    super::apply_transparent_cutout(&mut mid_cut);
    let mut mid_margin_opaque = 0usize;
    for y in (mh / 4)..(mh * 3 / 4) {
        for x in 0..(mw / 30) {
            if mid_cut.get_pixel(x, y)[3] > 24 {
                mid_margin_opaque += 1;
            }
        }
    }
    assert_eq!(
        mid_margin_opaque, 0,
        "real Hens Midwich left margin (with '+' crosses) must have 0 opaque pixels, got {mid_margin_opaque}"
    );
    assert_eq!(
        mid_cut.get_pixel(mw / 2, mh / 2)[3],
        255,
        "real Hens Midwich interior must stay fully opaque"
    );

    // 5. Hens333 Dark patterned '+' crosses (dark charcoal canvas + lighter slate crosses + black corner room 'S'):
    //    crosses must vanish while dark-slate map fill AND pure-black corner room stay 100% opaque!
    {
        let dark_bg = Rgba([26, 28, 34, 255]);
        let dark_cross = Rgba([62, 66, 78, 255]);
        let dark_map = Rgba([92, 98, 114, 255]);
        let pure_black = Rgba([0, 0, 0, 255]);
        let mut dark_img = RgbaImage::from_pixel(320, 320, dark_bg);
        for gy in (20..305).step_by(52) {
            for gx in (20..305).step_by(56) {
                draw_cross(&mut dark_img, gx, gy);
            }
        }
        // Recolor crosses to dark_cross
        for px in dark_img.pixels_mut() {
            if *px == cross {
                *px = dark_cross;
            }
        }
        // Draw bordered dark-slate map polygon (70..250, 70..250) + black corner room S inside border
        for y in 70..=250 {
            for x in 70..=250 {
                let border = x == 70 || x == 250 || y == 70 || y == 250;
                dark_img.put_pixel(x, y, if border { pure_black } else { dark_map });
            }
        }
        for y in 205..248 {
            for x in 205..248 {
                dark_img.put_pixel(x, y, pure_black);
            }
        }
        super::apply_transparent_cutout(&mut dark_img);
        let mut stray = 0usize;
        for y in 0..320 {
            for x in 0..320 {
                if !((69..=251).contains(&x) && (69..=251).contains(&y)) && dark_img.get_pixel(x, y)[3] > 24 {
                    stray += 1;
                }
            }
        }
        assert_eq!(stray, 0, "Hens333 Dark '+' crosses must be completely removed, left {stray} px");
        assert_eq!(dark_img.get_pixel(150, 150)[3], 255, "dark map interior must stay opaque");
        assert_eq!(dark_img.get_pixel(225, 225)[3], 255, "pure-black interior room S must stay opaque");
    }

    // 6. Subtle radial vignette + JPEG-like backdrop & light/white canvas with gray crosses:
    {
        let mut vig = RgbaImage::new(260, 260);
        for y in 0..260u32 {
            for x in 0..260u32 {
                let dx = (x as f32 - 130.0) / 130.0;
                let dy = (y as f32 - 130.0) / 130.0;
                let dist = (dx * dx + dy * dy).sqrt().min(1.0);
                let lift = ((1.0 - dist) * 32.0).round() as u8;
                vig.put_pixel(x, y, Rgba([22 + lift, 24 + lift, 32 + lift, 255]));
            }
        }
        for y in 65..195 {
            for x in 65..195 {
                vig.put_pixel(x, y, Rgba([160, 175, 220, 255]));
            }
        }
        super::apply_transparent_cutout(&mut vig);
        assert!(vig.get_pixel(10, 10)[3] == 0 && vig.get_pixel(55, 130)[3] == 0, "vignette backdrop must clear cleanly");
        assert_eq!(vig.get_pixel(130, 130)[3], 255, "map interior inside vignette must stay opaque");

        // Light/white backdrop with subtle gray '+' crosses and dark floating title stroke
        let mut light = RgbaImage::from_pixel(280, 280, Rgba([244, 245, 248, 255]));
        for gy in (24..260).step_by(54) {
            for gx in (24..260).step_by(54) {
                draw_cross(&mut light, gx, gy);
            }
        }
        for px in light.pixels_mut() {
            if *px == cross {
                *px = Rgba([202, 206, 214, 255]);
            }
        }
        for y in 75..225 {
            for x in 65..215 {
                light.put_pixel(x, y, Rgba([115, 140, 210, 255]));
            }
        }
        // Dark floating title bar at top
        for y in 18..34 {
            for x in 95..185 {
                light.put_pixel(x, y, Rgba([22, 24, 30, 255]));
            }
        }
        super::apply_transparent_cutout(&mut light);
        assert_eq!(light.get_pixel(24, 24)[3], 0, "light-canvas '+' cross must be cleared");
        assert_eq!(light.get_pixel(140, 26)[3], 255, "dark floating title on light canvas must stay opaque");
        assert_eq!(light.get_pixel(140, 150)[3], 255, "map on light canvas must stay opaque");
    }

    // 7. Already-transparent PNG & full-bleed map (no backdrop) must remain untouched!
    {
        let mut already = RgbaImage::from_pixel(120, 120, Rgba([0, 0, 0, 0]));
        for y in 25..95 {
            for x in 25..95 {
                already.put_pixel(x, y, Rgba([130, 150, 220, 255]));
            }
        }
        let before = already.clone();
        super::apply_transparent_cutout(&mut already);
        assert_eq!(already.as_raw(), before.as_raw(), "already-transparent PNG must not be altered");

        let mut full_bleed = RgbaImage::new(120, 120);
        for y in 0..120u32 {
            for x in 0..120u32 {
                full_bleed.put_pixel(x, y, Rgba([(x * 2) as u8, (y * 2) as u8, 120, 255]));
            }
        }
        let fb_before = full_bleed.clone();
        super::apply_transparent_cutout(&mut full_bleed);
        assert_eq!(full_bleed.as_raw(), fb_before.as_raw(), "full-bleed map without backdrop must not be altered");
    }

    // 8. prepare_map_image downscales with cutout-first + premultiplied alpha across all 4 rotations
    //    preserving exact output dimensions and preventing dark-navy halos around floating white text!
    for rot in [0, 90, 180, 270] {
        let (pw, ph) = (200u32, 210u32);
        let prepared = super::prepare_map_image(&img, pw, ph, rot, true);
        let expected = if matches!(rot, 90 | 270) { (ph, pw) } else { (pw, ph) };
        assert_eq!(prepared.dimensions(), expected, "prepare_map_image must preserve exact pin dimensions at {rot}°");
        // Corner pixel (was a '+' cross at (2,2)) must be cleanly transparent at every rotation!
        assert_eq!(prepared.get_pixel(1, 1)[3], 0, "corner '+' cross must stay transparent after prepare_map_image at {rot}°");
    }
    // Verify premultiplied resize produces bright white anti-aliased edge (no black RGB bleed!)
    let mut white_on_navy = RgbaImage::from_pixel(160, 160, bg);
    for y in 40..120 {
        for x in 40..120 {
            white_on_navy.put_pixel(x, y, white);
        }
    }
    let scaled_white = super::prepare_map_image(&white_on_navy, 65, 65, 0, true);
    let mut semi_edge_checked = 0usize;
    for px in scaled_white.pixels() {
        if (20..=235).contains(&px[3]) {
            semi_edge_checked += 1;
            assert!(
                px[0] >= 220 && px[1] >= 220 && px[2] >= 220,
                "premultiplied resize must preserve clean white RGB on semi-transparent edges, got {:?}",
                px
            );
        }
    }
    assert!(semi_edge_checked > 0, "expected anti-aliased edge pixels on downscaled cutout");
}

#[test]
fn transparent_cutout_handles_real_drop_shadows_dark_edge_rooms_borderless_maps_legends_and_all_midwich_frames() {
    use image::{Rgba, RgbaImage};

    let draw_cross = |im: &mut RgbaImage, cx: i32, cy: i32, color: Rgba<u8>| {
        for d in -14i32..=14 {
            for t in -3i32..=3 {
                let pts = [(cx + d, cy + t + d / 6), (cx + t - d / 6, cy + d)];
                for (px, py) in pts {
                    if px >= 0 && py >= 0 && (px as u32) < im.width() && (py as u32) < im.height() {
                        im.put_pixel(px as u32, py as u32, color);
                    }
                }
            }
        }
    };

    let mut failures: Vec<String> = Vec::new();
    // 1. Hens333 Dark WITH real soft Gaussian-style drop shadow + pure-black border + pure-black
    //    corner/edge room touching the outer wall (like RPD East / Sanctum Dark after CatmullRom decode):
    //    smooth gradient BFS MUST NOT walk down the drop shadow through the black border into the black room!
    {
        let bg = Rgba([26, 28, 34, 255]);
        let cross = Rgba([60, 64, 76, 255]);
        let map_fill = Rgba([92, 98, 114, 255]);
        let black = Rgba([4, 4, 6, 255]);
        let mut dark = RgbaImage::from_pixel(360, 360, bg);
        for gy in (22..345).step_by(56) {
            for gx in (22..345).step_by(58) {
                draw_cross(&mut dark, gx, gy, cross);
            }
        }
        // Soft 10px drop shadow around map box (80..280, 80..280) blending smoothly toward dark shadow
        for y in 70..=290u32 {
            for x in 70..=290u32 {
                let dx = if x < 80 { 80 - x } else { x.saturating_sub(280) };
                let dy = if y < 80 { 80 - y } else { y.saturating_sub(280) };
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                if dist > 0.0 && dist <= 10.0 {
                    let shadow = (1.0 - dist / 10.0) * 0.78;
                    let p = dark.get_pixel_mut(x, y);
                    for c in 0..3 {
                        p[c] = ((p[c] as f32) * (1.0 - shadow)).round() as u8;
                    }
                }
            }
        }
        for y in 80..=280u32 {
            for x in 80..=280u32 {
                let border = x <= 81 || x >= 279 || y <= 81 || y >= 279;
                dark.put_pixel(x, y, if border { black } else { map_fill });
            }
        }
        // Pure-black edge room S touching the right & bottom border (like RPD East / Sanctum Dark)
        for y in 225..=280u32 {
            for x in 225..=280u32 {
                dark.put_pixel(x, y, black);
            }
        }
        super::apply_transparent_cutout(&mut dark);
        if dark.get_pixel(250, 250)[3] != 255 {
            failures.push(format!("case1: pure-black edge room alpha={}", dark.get_pixel(250, 250)[3]));
        }
        if dark.get_pixel(180, 180)[3] != 255 {
            failures.push(format!("case1: dark map interior alpha={}", dark.get_pixel(180, 180)[3]));
        }
        let mut outer_stray = 0usize;
        for y in 0..360u32 {
            for x in 0..360u32 {
                if !((68..=292).contains(&x) && (68..=292).contains(&y)) && dark.get_pixel(x, y)[3] > 24 {
                    outer_stray += 1;
                }
            }
        }
        if outer_stray != 0 {
            failures.push(format!("case1: outer_stray={outer_stray}"));
        }
    }

    // 2. Real Hens333 Classic Sanctum of Wrath with soft drop shadow around map AND '+' crosses
    //    overlapping the drop shadow (darkened crosses sticking out of the top/right/bottom map border!):
    {
        let bg = Rgba([42, 46, 72, 255]);
        let cross = Rgba([88, 96, 134, 255]);
        let map_fill = Rgba([142, 156, 232, 255]);
        let black = Rgba([10, 12, 16, 255]);
        let white = Rgba([248, 250, 255, 255]);
        let mut img = RgbaImage::from_pixel(420, 440, bg);
        for gy in (24..425).step_by(54) {
            for gx in (24..405).step_by(58) {
                draw_cross(&mut img, gx + (gy / 27) % 2 * 16, gy, cross);
            }
        }
        let in_map = |x: u32, y: u32| -> bool {
            ((64..=356).contains(&x) && (68..=210).contains(&y))
                || ((116..=268).contains(&x) && (210..=270).contains(&y))
                || ((24..=312).contains(&x) && (270..=396).contains(&y))
        };
        let dist_to_rect = |x: i32, y: i32, x0: i32, x1: i32, y0: i32, y1: i32| -> i32 {
            let dx = if x < x0 { x0 - x } else if x > x1 { x - x1 } else { 0 };
            let dy = if y < y0 { y0 - y } else if y > y1 { y - y1 } else { 0 };
            dx * dx + dy * dy
        };
        let min_map_d2 = |x: u32, y: u32| -> i32 {
            let (xi, yi) = (x as i32, y as i32);
            dist_to_rect(xi, yi, 64, 356, 68, 210)
                .min(dist_to_rect(xi, yi, 116, 268, 210, 270))
                .min(dist_to_rect(xi, yi, 24, 312, 270, 396))
        };
        for y in 0..440u32 {
            for x in 0..420u32 {
                let d2 = min_map_d2(x, y);
                if d2 > 0 && d2 <= 100 {
                    let shadow = (1.0 - (d2 as f32).sqrt() / 10.0) * 0.72;
                    let p = img.get_pixel_mut(x, y);
                    for c in 0..3 {
                        p[c] = ((p[c] as f32) * (1.0 - shadow)).round() as u8;
                    }
                }
            }
        }
        for y in 0..440u32 {
            for x in 0..420u32 {
                if in_map(x, y) {
                    let border = !in_map(x - 1, y)
                        || !in_map(x + 1, y)
                        || !in_map(x, y - 1)
                        || !in_map(x, y + 1);
                    img.put_pixel(x, y, if border { black } else { map_fill });
                }
            }
        }
        for y in 16..=44u32 {
            for x in 172..=204u32 {
                let hole = (180..=196).contains(&x) && (24..=36).contains(&y);
                if !hole {
                    img.put_pixel(x + 3, y + 3, black);
                    img.put_pixel(x, y, white);
                }
            }
        }
        for y in 38..=42u32 {
            for x in 212..=216u32 {
                img.put_pixel(x, y, white);
            }
        }
        super::apply_transparent_cutout(&mut img);
        let mut stray = 0usize;
        for y in 0..440u32 {
            for x in 0..420u32 {
                let near_map = (x.saturating_sub(4)..=(x + 4).min(419))
                    .any(|nx| (y.saturating_sub(4)..=(y + 4).min(439)).any(|ny| in_map(nx, ny)));
                let near_title = (168..=222).contains(&x) && (12..=52).contains(&y);
                if !near_map && !near_title && img.get_pixel(x, y)[3] > 24 {
                    stray += 1;
                }
            }
        }
        if stray != 0 {
            failures.push(format!("case2: Sanctum drop-shadow stray={stray}"));
        }
        if img.get_pixel(214, 40)[3] != 255 {
            failures.push(format!("case2: period alpha={}", img.get_pixel(214, 40)[3]));
        }
        if img.get_pixel(188, 30)[3] >= 24 {
            failures.push(format!("case2: 'O' counter alpha={}", img.get_pixel(188, 30)[3]));
        }
        if img.get_pixel(64, 120)[3] != 255 {
            failures.push(format!("case2: black border alpha={}", img.get_pixel(64, 120)[3]));
        }
    }

    // 3. Borderless slate-colored map on same hue axis as `bg_primary -> pat` MUST NOT be eaten!
    {
        let bg = Rgba([26, 28, 34, 255]);
        let cross = Rgba([58, 62, 74, 255]);
        let map_fill = Rgba([74, 79, 93, 255]);
        let mut img = RgbaImage::from_pixel(300, 300, bg);
        for gy in (20..285).step_by(52) {
            for gx in (20..285).step_by(54) {
                draw_cross(&mut img, gx, gy, cross);
            }
        }
        for y in 70..230u32 {
            for x in 70..230u32 {
                img.put_pixel(x, y, map_fill);
            }
        }
        super::apply_transparent_cutout(&mut img);
        if img.get_pixel(150, 150)[3] != 255 {
            failures.push(format!("case3: borderless slate map alpha={}", img.get_pixel(150, 150)[3]));
        }
        if img.get_pixel(20, 20)[3] != 0 {
            failures.push(format!("case3: outer cross alpha={}", img.get_pixel(20, 20)[3]));
        }
    }

    // 4. Compact framed legend card containing text (hole area < total/300) AND thin-wireframe
    //    legend color swatch box MUST NOT be punched transparent by Stage 4 title-counter removal!
    {
        let bg = Rgba([38, 42, 72, 255]);
        let mut img = RgbaImage::from_pixel(400, 400, bg);
        for y in 60..280u32 {
            for x in 60..340u32 {
                img.put_pixel(x, y, Rgba([140, 155, 225, 255]));
            }
        }
        // Small framed badge (28x22, interior ~432px < total/300 = 533px) with inner white dot text
        for y in 310..332u32 {
            for x in 270..298u32 {
                let border = x <= 271 || x >= 296 || y <= 311 || y >= 330;
                img.put_pixel(x, y, if border { Rgba([245, 245, 250, 255]) } else { bg });
            }
        }
        for y in 318..324u32 {
            for x in 280..288u32 {
                img.put_pixel(x, y, Rgba([245, 245, 250, 255]));
            }
        }
        // Thin-wireframe legend color-swatch box (24x22, 1px white frame around solid bg-colored swatch)
        for y in 344..366u32 {
            for x in 270..294u32 {
                let border = x == 270 || x == 293 || y == 344 || y == 365;
                img.put_pixel(x, y, if border { Rgba([245, 245, 250, 255]) } else { bg });
            }
        }
        super::apply_transparent_cutout(&mut img);
        if img.get_pixel(275, 315)[3] != 255 {
            failures.push(format!("case4: framed legend panel with text alpha={}", img.get_pixel(275, 315)[3]));
        }
        if img.get_pixel(282, 355)[3] != 255 {
            failures.push(format!("case4: thin wireframe swatch box alpha={}", img.get_pixel(282, 355)[3]));
        }
    }

    // 4b. Pure-black canvas (e.g. DbDLeague) with dark isometric trees/stone `(20, 26, 20)` on edge
    //     MUST clear the pure-black backdrop without chewing into the dark 3D foliage!
    {
        let mut img = RgbaImage::from_pixel(260, 260, Rgba([0, 0, 0, 255]));
        for y in 60..200u32 {
            for x in 60..200u32 {
                let edge_tree = y < 85;
                img.put_pixel(x, y, if edge_tree { Rgba([20, 26, 20, 255]) } else { Rgba([70, 95, 72, 255]) });
            }
        }
        super::apply_transparent_cutout(&mut img);
        if img.get_pixel(10, 10)[3] != 0 {
            failures.push(format!("case4b: black canvas corner alpha={}", img.get_pixel(10, 10)[3]));
        }
        if img.get_pixel(130, 70)[3] != 255 {
            failures.push(format!("case4b: dark edge tree on black canvas alpha={}", img.get_pixel(130, 70)[3]));
        }
    }

    // 5. Real animated `hens-midwich.webp` — ALL 6 frames!
    {
        let midwich = decode_map(include_bytes!("../../tests/fixtures/map-ocr/hens-midwich.webp")).unwrap();
        for fi in 0..midwich.frames.len() {
            let mut f = midwich.frame(fi).clone();
            let (mw, mh) = f.dimensions();
            super::apply_transparent_cutout(&mut f);
            let mut edge_stray = 0usize;
            for y in (mh / 4)..(mh * 3 / 4) {
                for x in (0..(mw / 30)).chain((mw - mw / 30)..mw) {
                    if f.get_pixel(x, y)[3] > 24 {
                        edge_stray += 1;
                    }
                }
            }
            for x in (mw / 4)..(mw * 3 / 4) {
                for y in (mh - mh / 30)..mh {
                    if f.get_pixel(x, y)[3] > 24 {
                        edge_stray += 1;
                    }
                }
            }
            if edge_stray != 0 {
                failures.push(format!("case5: midwich frame {fi} edge_stray={edge_stray}"));
            }
            if f.get_pixel(mw / 2, mh / 2)[3] != 255 {
                failures.push(format!("case5: midwich frame {fi} interior alpha={}", f.get_pixel(mw / 2, mh / 2)[3]));
            }
        }
    }

    assert!(failures.is_empty(), "transparent cutout failures:\n{}", failures.join("\n"));
}
