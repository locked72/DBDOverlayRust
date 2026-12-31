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
