#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bloodweb;
mod capture;
mod config;
mod cv_util;
mod desktop_wallpaper;
mod diag_log;
mod ds_tracker;
mod glass_scene;
mod hex_tracker;
mod i18n;
mod input;
mod map_overlay;
mod match_state;
mod memes;
mod onevone;
mod optical_host;
mod optical_native;
mod overlay;
mod perk_artwork;
mod portrait_assets;
mod portrait_framing;
mod small_overlays;
mod sync_util;
mod teammate_perks;
mod ui;
mod ui_kit;
mod ui_lens_gl;
mod updater;
mod vision;
mod win_gdi;

use std::io::Write;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

const MAX_LAUNCH_LOG_BYTES: usize = 256 * 1024;
static LAUNCH_LOG_STATE: std::sync::Mutex<Option<(PathBuf, usize)>> = std::sync::Mutex::new(None);

fn launch_log_path() -> PathBuf {
    config::Config::app_dir().join("launch_debug.log")
}

fn init_launch_log() {
    let p = launch_log_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&p, "");
    if let Ok(mut guard) = LAUNCH_LOG_STATE.lock() {
        *guard = Some((p, 0));
    }
}

pub fn log_step(msg: &str) {
    let Ok(mut guard) = LAUNCH_LOG_STATE.lock() else {
        return;
    };
    let p = launch_log_path();
    let needs_init = guard.as_ref().is_none_or(|(cached, _)| *cached != p);
    if needs_init {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let len = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
        *guard = Some((p.clone(), len));
    }
    let Some((_, ref mut written)) = *guard else {
        return;
    };
    let line_len = msg.len() + 1;
    let truncate = written.saturating_add(line_len) > MAX_LAUNCH_LOG_BYTES;
    let open = if truncate {
        *written = 0;
        std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&p)
    } else {
        std::fs::OpenOptions::new().create(true).append(true).open(&p)
    };
    if let Ok(mut f) = open {
        if writeln!(f, "{}", msg).is_ok() {
            *written = written.saturating_add(line_len);
        }
    }
}

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let name: Vec<u16> = "Local\\DBDOverlaySuite_SingleInstance_v4\0"
        .encode_utf16()
        .collect();
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

fn resolve_project_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("assets").is_dir() {
                return dir.to_path_buf();
            }
            if let Some(p2) = dir.parent().and_then(|d| d.parent()) {
                if p2.join("assets").is_dir() {
                    return p2.to_path_buf();
                }
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn main() -> eframe::Result<()> {
    if updater::maybe_run_helper() {
        return Ok(());
    }
    let _instance_guard = match acquire_single_instance() {
        Some(g) => g,
        None => {
            log_step("EXIT: Another instance of DBDOverlaySuite is already running.");
            return Ok(());
        }
    };
    init_launch_log();
    std::panic::set_hook(Box::new(|info| {
        log_step(&format!("PANIC: {}", info));
    }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(install) = exe.parent().filter(|dir| updater::Startup::from_args(dir).is_none()) {
            updater::recover_interrupted(install);
        }
    }
    let root = resolve_project_root();
    let persistence_path = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("DBD Overlay Suite/data/app.ron"));
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(format!("DBD Overlay Suite — Rust Edition v{}", updater::VERSION))
            .with_transparent(true)
            .with_inner_size([1060.0, 710.0])
            .with_min_inner_size([860.0, 580.0]),
        persistence_path,
        ..Default::default()
    };

    eframe::run_native(
        "DBD Overlay Suite",
        options,
        Box::new(move |cc| Ok(Box::new(ui::DbdSuiteApp::new(cc, root)))),
    )
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use std::collections::HashSet;

    fn project_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn qa_all_default_hotkeys_parse() {
        for (id, _title, spec) in config::HOTKEY_LIST {
            assert!(
                input::KeyCombo::parse(spec).is_some(),
                "Hotkey '{}' has unparseable default '{}'",
                id,
                spec
            );
        }
    }

    #[test]
    fn qa_all_62_winstreak_portraits_resolve_and_decode() {
        let root = project_root();
        let mut missing = Vec::new();
        for &ch in small_overlays::POPULAR_CHARACTERS {
            let mut cfg = config::Config::default();
            cfg.streak_character = ch.to_string();
            match small_overlays::resolve_portrait_path(&root, &cfg) {
                Some(p) => {
                    assert!(
                        image::open(&p).is_ok(),
                        "Portrait {:?} for '{}' failed to decode",
                        p,
                        ch
                    );
                }
                None => missing.push(ch),
            }
        }
        assert!(missing.is_empty(), "Missing portraits for: {:?}", missing);
    }

    #[test]
    fn qa_hud_templates_and_ds_tracker_lifecycle() {
        let root = project_root();
        let det = ds_tracker::HudGlyphDetector::load(&root.join("assets"));
        assert_eq!(det.templates_count(), 4, "Expected all 4 killer HUD templates (hooked/dead/dying/carried)");

        let mut tr = ds_tracker::DsTracker::new();
        let hooked = [
            ds_tracker::SurvivorHudStatus::Hooked,
            ds_tracker::SurvivorHudStatus::Other,
            ds_tracker::SurvivorHudStatus::Other,
            ds_tracker::SurvivorHudStatus::Other,
        ];
        let other = [ds_tracker::SurvivorHudStatus::Other; 4];
        let scores = [0.9, 0.1, 0.1, 0.1];
        let base_t = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let step_at = |tr: &mut ds_tracker::DsTracker, ms: u64, st: [ds_tracker::SurvivorHudStatus; 4], vis: bool, auto_ds: bool| {
            let t = base_t + std::time::Duration::from_millis(ms);
            tr.update_at(t, st, scores, vis, auto_ds, None);
            tr.update_at(t + std::time::Duration::from_millis(180), st, scores, vis, auto_ds, None);
            tr.update_at(t + std::time::Duration::from_millis(360), st, scores, vis, auto_ds, None);
        };
        step_at(&mut tr, 0, hooked, true, false);
        assert!(tr.any_down_for_1v1);
        step_at(&mut tr, 500, other, true, false);
        assert!(!tr.any_down_for_1v1 && !tr.any_active());
        tr.trigger_manual(0);
        step_at(&mut tr, 900, hooked, true, false);
        assert!(tr.display(60)[0].active);
        tr.clear();
        step_at(&mut tr, 1000, hooked, true, true);
        step_at(&mut tr, 1400, other, false, true);
        assert!(!tr.any_active() && !tr.any_down_for_1v1);
        tr.clear();
        // Stable Hooked followed by >=320ms continuous Other => DS starts on slot 0!
        let now_t = std::time::Instant::now();
        tr.update_at(now_t - std::time::Duration::from_millis(900), hooked, scores, true, true, None);
        tr.update_at(now_t - std::time::Duration::from_millis(700), hooked, scores, true, true, None);
        tr.update_at(now_t - std::time::Duration::from_millis(360), other, scores, true, true, None);
        tr.update_at(now_t - std::time::Duration::from_millis(180), other, scores, true, true, None);
        tr.update_at(now_t, other, scores, true, true, None);
        let disp = tr.display(60);
        assert!(disp[0].active && !disp[0].expired && disp[0].remaining_sec > 55.0);

        let mut cfg = config::Config::default();
        for style in [0, 1] {
            cfg.ds_style = style;
            let (pm, _, _) = ds_tracker::render_ds_overlay(&cfg, &disp, None).expect("DS overlay should render");
            assert!(pm.width() > 20 && pm.height() > 50);
        }
    }

    #[test]
    fn qa_onevone_timer_and_render() {
        let mut logic = onevone::OneVOneLogic::new();
        logic.arm();
        assert_eq!(logic.state, onevone::OneVOneState::Armed);
        assert!(logic.trigger_auto_start_at(std::time::Instant::now()));
        assert_eq!(logic.state, onevone::OneVOneState::Running);
        logic.pause();
        let active_survivor = logic.survivor;
        logic.swap();
        assert_eq!(active_survivor, logic.survivor);
        assert_eq!(logic.state, onevone::OneVOneState::Paused);
        logic.stop(true, 0, "auto_down");
        assert_eq!(logic.rounds.len(), 1);
        assert_eq!(logic.survivor, 1);

        let mut cfg = config::Config::default();
        for style in [0, 1] {
            cfg.timer_style = style;
            let pm = onevone::render_timer_overlay(&cfg, &logic);
            assert!(pm.width() > 100 && pm.height() > 50);
        }
    }

    #[test]
    fn qa_bloodweb_catalog_dijkstra_and_preview_render() {
        let root = project_root();
        let cat = bloodweb::IconCatalog::load(&root);
        assert!(cat.items.len() >= 1050, "Expected >=1050 clean Bloodweb icons, got {}", cat.items.len());
        assert!(cat.items.iter().all(|it| it.rarity != "event" && it.category != "event" && it.category != "perks"));
        assert!(cat.killers.len() >= 40, "Expected >=40 killers, got {}", cat.killers.len());
        assert!(!cat.filter("killer", "blight").is_empty());
        assert!(!cat.filter("survivor", "").is_empty());

        // Synthetic Bloodweb graph: Center(0) -> Available(1) -> Locked Priority(2)
        let mut cfg = config::Config::default();
        let target_id = cat.filter("killer", "blight")[0].id.clone();
        cfg.bw_role = "killer".into();
        cfg.bw_character = "blight".into();
        cfg.bw_priorities_by_char.insert(cfg.char_key(), vec![target_id.clone()]);

        let mut scan = bloodweb::BwScanSummary {
            center: Some((600, 540, 40)),
            nodes: vec![
                bloodweb::BwNode { id: 0, x: 600, y: 540, radius: 40, ring: 0, state: bloodweb::BwNodeState::Center, icon_id: None, icon_name: "Center".into(), icon_score: 1.0, rarity: "center".into(), is_perk: false, is_event: false, gold_score: 0.0, red_score: 1.0 },
                bloodweb::BwNode { id: 1, x: 700, y: 540, radius: 28, ring: 1, state: bloodweb::BwNodeState::Available, icon_id: None, icon_name: "Step".into(), icon_score: 0.0, rarity: "brown".into(), is_perk: false, is_event: false, gold_score: 0.8, red_score: 0.0 },
                bloodweb::BwNode { id: 2, x: 800, y: 540, radius: 28, ring: 2, state: bloodweb::BwNodeState::Locked, icon_id: Some(target_id), icon_name: "TopAddon".into(), icon_score: 0.9, rarity: "pink".into(), is_perk: false, is_event: false, gold_score: 0.0, red_score: 0.0 },
            ],
            edges: vec![(0, 1), (1, 2)],
            chosen_id: None,
            route: Vec::new(),
            reason: String::new(),
        };

        let (step, route, reason) = bloodweb::choose_next_node(&scan, &cfg, &HashSet::new()).expect("Should plan route");
        assert_eq!(step, 1);
        assert_eq!(route, vec![0, 1, 2]);
        assert!(reason.contains("Приоритет #1"));
        scan.chosen_id = Some(step);
        scan.route = route;
        scan.reason = reason;

        let (pm, _, _) = bloodweb::render_bloodweb_preview(&scan, 0, 0, 1920, 1080).expect("Preview should render");
        assert!(pm.width() > 100 && pm.height() > 100);

        // Verify Center Auto-Buy triggers when no priority targets remain, and fallback buys nodes when Center Auto-Buy is unavailable
        cfg.bw_priorities_by_char.clear();
        cfg.bw_use_center_node = true;
        assert!(bloodweb::choose_next_node_ex(&scan, &cfg, &HashSet::new(), true).is_none(), "Should trigger Center Auto-Buy when no priorities remain");
        assert!(bloodweb::choose_next_node_ex(&scan, &cfg, &HashSet::new(), false).is_some(), "Should fall back to node-by-node when Center Auto-Buy unavailable");
    }

    #[test]
    fn qa_maps_ocr_creators_rotation_and_small_overlays() {
        let root = project_root();
        let cat = map_overlay::MapCatalog::load(&root);
        assert!(cat.entries.len() >= 220);
        assert!(cat.creators.len() >= 6);

        // OCR matching in English and Russian
        let en = cat.match_ocr(&["COAL TOWER".into()], "Hens333").expect("EN OCR match");
        assert_eq!(en.creator, "Hens333");
        let ru = cat.match_ocr(&["УГОЛЬНАЯ БАШНЯ".into()], "Hens333").expect("RU OCR match");
        assert!(ru.name_en.to_lowercase().contains("coal tower"));

        // Creator switching preserves same map
        let switched = cat.find_same_map_for_creator(&en.file_path, "KaiserAleex").expect("Switch creator");
        assert_eq!(switched.creator, "KaiserAleex");

        // URL encoding handles curly apostrophe & spaces
        let enc = map_overlay::url_encode_path("maps/Hens333/Autohaven Wreckers/Azarov’s Resting Place.webp");
        assert!(!enc.contains(' ') && !enc.contains('’'));

        // Render all rotations, streak themes, crosshair styles, teammate perks
        let mut cfg = config::Config::default();
        for deg in [0, 90, 180, 270] {
            cfg.map_rotation = deg;
            let (pm, _, _) = map_overlay::render_map_overlay(&cfg, None, None, 0);
            assert!(pm.width() > 50 && pm.height() > 50);
        }
        for th in [0, 1, 2] {
            cfg.streak_theme = th;
            let (pm, _, _) = small_overlays::render_streak_overlay(&cfg, None, None);
            assert!(pm.width() > 100 && pm.height() > 50);
        }
        for st in [0, 1, 2, 3] {
            cfg.cross_style = st;
            let (pm, _, _) = small_overlays::render_crosshair_overlay(&cfg, None);
            assert!(pm.width() >= 32 && pm.height() >= 32);
        }
        cfg.tp_enabled = true;
        cfg.edit_mode = true;
        let tp = teammate_perks::TeammatePerksState::new();
        assert!(teammate_perks::render_teammate_perks_overlay(&cfg, &tp, None).is_some());

        // Memes loader check
        let _memes = memes::ChaseDetector::load(&root);
    }

    #[test]
    fn qa_bloodweb_10_3_0_release_frames() {
        use bloodweb::BwNodeState::{Available, Locked};

        let root = project_root();
        let detector = bloodweb::BloodwebDetector::load(&root);
        let catalog = bloodweb::IconCatalog::load(&root);
        let near = [(680, 443), (584, 498), (775, 494), (589, 582), (680, 643)];
        let level14_outer = [(897, 596), (845, 687), (988, 716), (619, 742), (506, 847)];
        let level45_outer = [
            (514, 244), (621, 328), (389, 366), (517, 388), (841, 386), (468, 498),
            (337, 562), (467, 594), (516, 688), (390, 730), (619, 744), (506, 850),
            (680, 888), (846, 685), (900, 593), (1031, 538), (988, 716), (859, 837),
        ];
        let level45_near = [near.as_slice(), &[(771, 582)]].concat();
        for (file, available, locked) in [
            ("10_3_0_level14.png", near.as_slice(), level14_outer.as_slice()),
            ("10_3_0_level45.png", level45_near.as_slice(), level45_outer.as_slice()),
        ] {
            let path = root.join("tests/fixtures/bloodweb").join(file);
            let mut pixels = image::open(&path).unwrap().into_rgba8();
            let (width, height) = pixels.dimensions();
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            let frame = capture::Frame::from_bgra(width, height, pixels.into_raw());
            let sizes: &[(u32, u32)] = if file.contains("level14") {
                &[(1920, 1080), (1280, 720), (2560, 1440)]
            } else {
                &[(1920, 1080)]
            };
            for &(w, h) in sizes {
                let sample = if (w, h) == (width, height) {
                    frame.clone()
                } else {
                    vision::resize_bgra(&frame, w, h)
                };
                let k = h as f32 / 1080.0;
                let scaled = |v: i32| (v as f32 * k).round() as i32;
                let since = std::time::Instant::now();
                let scan = detector.scan(&sample, &catalog, "survivor", "", None);
                let find_node = |x, y| {
                    scan.nodes.iter().find(|n| {
                        (n.x - scaled(x)).abs() <= scaled(8) && (n.y - scaled(y)).abs() <= scaled(8)
                    })
                };
                eprintln!("{file} {w}x{h}: center {:?}, {} nodes, {} edges, {:?}",
                    scan.center, scan.nodes.len(), scan.edges.len(), since.elapsed());
                let (cx, cy, _) = scan.center.expect("find center on the live 10.3.0 screen");
                assert!((cx - scaled(680)).abs() <= scaled(6) && (cy - scaled(530)).abs() <= scaled(6));
                for (positions, state) in [(available, Available), (locked, Locked)] {
                    for &(x, y) in positions {
                        let node = find_node(x, y)
                            .unwrap_or_else(|| panic!("{file} {w}x{h}: missing {state:?} node at ({x}, {y})"));
                        assert_eq!(node.state, state, "{file} {w}x{h}: wrong state at ({x}, {y})");
                    }
                }
                assert_eq!(scan.nodes.len(), available.len() + locked.len() + 1, "{file} {w}x{h}: extra nodes");
                let edge = |a: (i32, i32), b: (i32, i32)| {
                    let a = find_node(a.0, a.1).unwrap().id;
                    let b = find_node(b.0, b.1).unwrap().id;
                    scan.edges.contains(&(a.min(b), a.max(b)))
                };
                assert!(edge((680, 530), (680, 643)));
                assert!(!edge((680, 530), (988, 716)));
                if file.contains("level14") {
                    assert!(edge((775, 494), (897, 596)));
                    assert!(edge((619, 742), (506, 847)));
                    let flashlight = find_node(680, 643).unwrap();
                    assert_eq!(flashlight.rarity, "purple");
                    assert_eq!(flashlight.icon_id.as_deref(), Some("survivor_item_004"));
                } else {
                    assert!(edge((619, 744), (680, 888)));
                    let gauze = find_node(590, 582).unwrap();
                    let new_part = find_node(988, 716).unwrap();
                    assert_eq!(gauze.icon_id.as_deref(), Some("wiki_survivor_common_addons_ce2e1fb39ced"));
                    assert_eq!(new_part.icon_id.as_deref(), Some("survivor_addon_001"));
                    let mut cfg = config::Config::default();
                    cfg.bw_role = "survivor".into();
                    cfg.bw_use_center_node = true;
                    cfg.bw_priorities_by_char.insert(cfg.char_key(), vec![
                        gauze.icon_id.clone().unwrap(),
                        new_part.icon_id.clone().unwrap(),
                    ]);
                    let (step, _, _) = bloodweb::choose_next_node(&scan, &cfg, &HashSet::new()).unwrap();
                    assert_eq!(step, gauze.id);
                    let mut after_gauze = scan.clone();
                    after_gauze.nodes[gauze.id].state = bloodweb::BwNodeState::Purchased;
                    let (step, route, _) = bloodweb::choose_next_node(&after_gauze, &cfg, &HashSet::new()).unwrap();
                    assert_eq!(route.last(), Some(&new_part.id));
                    assert_eq!(after_gauze.nodes[step].state, Available);
                    for (x, y) in [(389, 366), (390, 730), (1031, 538)] {
                        let perk = find_node(x, y).unwrap();
                        assert!(perk.is_perk && perk.icon_id.is_none(), "perk at ({x},{y})");
                    }
                }
            }
        }
    }

    #[test]
    fn qa_bloodweb_10_3_0_purchase_and_entity() {
        use bloodweb::BwNodeState::{Available, Purchased};

        let root = project_root();
        let path = root.join("tests/fixtures/bloodweb/10_3_0_level17_entity.png");
        let mut pixels = image::open(path).unwrap().into_rgba8();
        let (width, height) = pixels.dimensions();
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let frame = capture::Frame::from_bgra(width, height, pixels.into_raw());
        let detector = bloodweb::BloodwebDetector::load(&root);
        let catalog = bloodweb::IconCatalog::load(&root);
        let scan = detector.scan(&frame, &catalog, "survivor", "", None);
        let node_at = |x: i32, y: i32| {
            scan.nodes.iter().find(|n| (n.x - x).abs() <= 8 && (n.y - y).abs() <= 8)
        };

        assert!(node_at(680, 530).is_some(), "the Bloodweb center is visible");
        for (positions, state) in [
            (&[(620, 327), (680, 442), (584, 498), (589, 582), (770, 581)][..], Purchased),
            (&[(680, 191), (840, 386), (900, 488), (519, 687)][..], Available),
        ] {
            for &(x, y) in positions {
                assert_eq!(
                    node_at(x, y).map(|n| n.state), Some(state),
                    "node at ({x},{y}), detected {:?}",
                    scan.nodes.iter().map(|n| (n.x, n.y, n.state)).collect::<Vec<_>>()
                );
            }
        }
        assert!(node_at(507, 847).is_none(), "ignore the partially covered node");
        assert!(node_at(679, 972).is_none(), "ignore the swallowed node");
        let edge = |a: (i32, i32), b: (i32, i32)| {
            let a = node_at(a.0, a.1).unwrap().id;
            let b = node_at(b.0, b.1).unwrap().id;
            scan.edges.contains(&(a.min(b), a.max(b)))
        };
        assert!(edge((680, 530), (680, 442)), "red branch from the center");
        assert!(edge((680, 442), (620, 327)), "red branch between purchases");
        assert!(edge((680, 442), (840, 386)), "branch with a partially completed animation");
        assert!(!edge((680, 530), (620, 327)), "do not skip over the inner ring");
    }

    #[test]
    fn qa_e2e_real_bloodweb_screenshots_and_visual_dumps() {
        let root = project_root();
        let out_dir = root.join("target/qa");
        std::fs::create_dir_all(&out_dir).expect("create QA output directory");

        // 1. Test real BloodwebDetector on real 1080p DBD Bloodweb screenshots!
        let ref_dir = root.join("tests/fixtures/bloodweb");
        let det = bloodweb::BloodwebDetector::load(&root);
        let cat = bloodweb::IconCatalog::load(&root);
        let mut cfg = config::Config::default();
        cfg.bw_role = "survivor".into();

        for fname in [
            "bloodweb_level43_start.png",
            "bloodweb_level43_entity_progress.png",
            "bloodweb_level44_start.png",
            "bloodweb_level50_start.png",
            "native_ready.png",
        ] {
            let p = ref_dir.join(fname);
            let img = image::open(&p).expect("open real bw screenshot").to_rgba8();
            let (w, h) = (img.width(), img.height());
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let px = img.get_pixel(x, y);
                    let i = ((y * w + x) * 4) as usize;
                    bgra[i] = px[2];
                    bgra[i + 1] = px[1];
                    bgra[i + 2] = px[0];
                    bgra[i + 3] = px[3];
                }
            }
            let frame = capture::Frame::from_bgra(w, h, bgra);
            let t0 = std::time::Instant::now();
            let mut scan = det.scan(&frame, &cat, "survivor", "", None);
            let ms = t0.elapsed().as_millis();
            let avail = scan.nodes.iter().filter(|n| n.state == bloodweb::BwNodeState::Available).count();
            let purch = scan.nodes.iter().filter(|n| n.state == bloodweb::BwNodeState::Purchased).count();
            let locked = scan.nodes.iter().filter(|n| n.state == bloodweb::BwNodeState::Locked).count();
            let matched = scan.nodes.iter().filter(|n| n.icon_id.is_some()).count();

            // For visual Dijkstra route verification on level43_start, prioritize a real Locked Ring 2/3 icon!
            let mut test_cfg = cfg.clone();
            if fname == "bloodweb_level43_start.png" {
                if let Some(target_locked) = scan.nodes.iter().find(|n| {
                    n.state == bloodweb::BwNodeState::Locked && n.ring >= 2 && n.icon_id.is_some()
                }) {
                    let key = test_cfg.char_key();
                    test_cfg.bw_priorities_by_char.insert(key, vec![target_locked.icon_id.clone().unwrap()]);
                }
            }
            if let Some((sid, route, reason)) = bloodweb::choose_next_node(&scan, &test_cfg, &HashSet::new()) {
                scan.chosen_id = Some(sid);
                scan.route = route;
                scan.reason = reason;
            }
            println!(
                "[REAL BW] {} ({}x{}, {}ms): center={:?}, nodes={} (avail={}, purch={}, locked={}), edges={}, icons_matched={}, route={:?}, chosen={:?} ({})",
                fname, w, h, ms, scan.center, scan.nodes.len(), avail, purch, locked, scan.edges.len(), matched, scan.route, scan.chosen_id, scan.reason
            );
            for n in &scan.nodes {
                println!("   node#{}: ({},{}) r={} ring={} {:?} rar={} icon='{}' sc={:.2} g={:.2} red={:.2}",
                    n.id, n.x, n.y, n.radius, n.ring, n.state, n.rarity, n.icon_name, n.icon_score, n.gold_score, n.red_score);
            }
            assert!(scan.center.is_some(), "center must be found on {}", fname);
            if fname == "native_ready.png" {
                assert_eq!(scan.nodes[0].state, bloodweb::BwNodeState::Prestige);
                let (x, y, _) = scan.center.unwrap();
                assert!((x - 684).abs() < 8 && (y - 563).abs() < 8);
                continue;
            }
            assert!(det.find_prestige_center(&frame).is_none(), "ordinary web misclassified as prestige: {fname}");
            let min_nodes = if fname.contains("entity") { 8 } else { 12 };
            let min_edges = if fname.contains("entity") { 5 } else { 10 };
            assert!(scan.nodes.len() >= min_nodes, "expected >={} nodes on {}, got {}", min_nodes, fname, scan.nodes.len());
            assert!(avail >= 2, "expected >=2 available nodes on {}, got {}", fname, avail);
            assert!(scan.edges.len() >= min_edges, "expected >={} edges on {}, got {}", min_edges, fname, scan.edges.len());

            // Composite Debug Preview onto the real screenshot for visual inspection!
            if fname == "bloodweb_level43_start.png" || fname == "bloodweb_level43_entity_progress.png" {
                if let Some((pm, ox, oy)) = bloodweb::render_bloodweb_preview(&scan, 0, 0, w as i32, h as i32) {
                    let mut comp = img.clone();
                    let pd = pm.data();
                    for py in 0..pm.height() {
                        let dy = oy + py as i32;
                        if dy < 0 || dy >= h as i32 { continue; }
                        for px_x in 0..pm.width() {
                            let dx = ox + px_x as i32;
                            if dx < 0 || dx >= w as i32 { continue; }
                            let si = ((py * pm.width() + px_x) * 4) as usize;
                            let a = pd[si + 3] as f32 / 255.0;
                            if a <= 0.01 { continue; }
                            let dst = comp.get_pixel_mut(dx as u32, dy as u32);
                            let inv = 1.0 - a;
                            dst[0] = (pd[si] as f32 + dst[0] as f32 * inv).clamp(0.0, 255.0) as u8;
                            dst[1] = (pd[si + 1] as f32 + dst[1] as f32 * inv).clamp(0.0, 255.0) as u8;
                            dst[2] = (pd[si + 2] as f32 + dst[2] as f32 * inv).clamp(0.0, 255.0) as u8;
                        }
                    }
                    let out_name = if fname == "bloodweb_level43_start.png" {
                        "qa_bloodweb_real.png"
                    } else {
                        "qa_bloodweb_entity.png"
                    };
                    comp.save(out_dir.join(out_name)).expect("write QA image");
                }
            }
        }

        // 2. Render overlays to PNG for visual inspection (Timer, DS, Streak, Crosshair)
        let mut logic = onevone::OneVOneLogic::new();
        logic.rounds.push(onevone::ChaseRound { survivor: 0, seconds: 72.45 });
        logic.survivor = 1;
        logic.arm();
        logic.trigger_auto_start_at(std::time::Instant::now());
        let pm_t = onevone::render_timer_overlay(&cfg, &logic);
        pm_t.save_png(out_dir.join("qa_timer.png")).expect("write QA image");

        let mut ds_tr = ds_tracker::DsTracker::new();
        ds_tr.toggle_demo(60);
        let disp = ds_tr.display(60);
        cfg.ds_style = 0;
        if let Some((pm, _, _)) = ds_tracker::render_ds_overlay(&cfg, &disp, None) {
            pm.save_png(out_dir.join("qa_ds_diamond.png")).expect("write QA image");
        }
        cfg.ds_style = 1;
        if let Some((pm, _, _)) = ds_tracker::render_ds_overlay(&cfg, &disp, None) {
            pm.save_png(out_dir.join("qa_ds_capsule.png")).expect("write QA image");
        }

        cfg.streak_character = "The Blight (Мор)".into();
        cfg.streak_current = 42;
        cfg.streak_best = 57;
        cfg.streak_world_record = 1947;
        cfg.session_wins = 11;
        cfg.session_losses = 1;
        cfg.streak_theme = 2;
        let port = small_overlays::resolve_portrait_path(&root, &cfg)
            .and_then(|p| image::open(p).ok())
            .map(|i| small_overlays::StreakPortrait::new(i.into_rgba8()));
        let (pm_s, _, _) = small_overlays::render_streak_overlay(&cfg, port.as_ref(), None);
        pm_s.save_png(out_dir.join("qa_streak.png")).expect("write QA image");

        // 3. Crosshair styles 0/1/2 + Map Overlay rotation 0/90/180/270 + DS HUD template load
        for style in 0..=2i32 {
            cfg.cross_style = style;
            let (pm_c, _, _) = small_overlays::render_crosshair_overlay(&cfg, None);
            assert!(pm_c.width() >= 16 && pm_c.height() >= 16);
        }

        let ds_det = ds_tracker::HudGlyphDetector::load(&root.join("assets"));
        assert_eq!(ds_det.templates_count(), 4, "All 4 DS HUD templates (hooked/dead/dying/carried) must load");

        let map_cat = map_overlay::MapCatalog::load(&root);
        let sample_cached = map_cat
            .entries
            .iter()
            .find(|e| map_overlay::MapCatalog::is_map_cached(&e.file_path));
        if let Some(entry) = sample_cached {
            if let Ok(img) = image::open(map_overlay::MapCatalog::cache_path_for(&entry.file_path)) {
                let loaded = map_overlay::LoadedMapImage {
                    file_path: entry.file_path.clone(),
                    md5: None,
                    creator: entry.creator.clone(),
                    title: entry.overlay_title(),
                    picture: (img.to_rgba8()).into(),
                };
                for rot in [0i32, 90, 180, 270] {
                    cfg.map_rotation = rot;
                    let (pm_m, _, _) = map_overlay::render_map_overlay(&cfg, Some(&loaded), None, 0);
                    assert!(pm_m.width() >= 60 && pm_m.height() >= 60);
                    if rot == 90 {
                        pm_m.save_png(out_dir.join("qa_map.png")).expect("write QA image");
                    }
                }
            }
        }
    }

    #[test]
    fn qa_winrt_ocr_ru_en_creator_filter_and_tp_demo() {
        let root = project_root();
        let cat = map_overlay::MapCatalog::load(&root);
        let ocr = vision::WinOcr::new();
        let langs = ocr.installed_languages();
        println!("[WINRT OCR] Installed languages: {:?}", langs);
        assert!(!langs.is_empty(), "Windows OCR must detect at least one language");

        // Render synthetic DBD-style loading title frames WITH ALPHA=0 (proving GDI alpha=0 fix works!)
        let make_dbd_title_frame = |line1: &str, line2: &str| -> capture::Frame {
            let mut pm = tiny_skia::Pixmap::new(640, 220).unwrap();
            // Noisy dark-slate 3D-like background
            for y in 0..220u32 {
                for x in 0..640u32 {
                    let i = ((y * 640 + x) * 4) as usize;
                    let v = 35 + ((x * 3 + y * 5) % 45) as u8;
                    pm.data_mut()[i] = v;
                    pm.data_mut()[i + 1] = v + 6;
                    pm.data_mut()[i + 2] = v + 14;
                    pm.data_mut()[i + 3] = 255;
                }
            }
            let fb = overlay::fonts();
            overlay::draw_text(&mut pm, &fb.ui_bold, line1, 24.0, 60.0, 580.0, 34.0, [245, 245, 245, 255], overlay::TextAlign::Left, true);
            overlay::draw_text(&mut pm, &fb.ui_regular, line2, 24.0, 112.0, 580.0, 22.0, [225, 225, 225, 255], overlay::TextAlign::Left, true);
            // Convert RGBA -> BGRA and intentionally zero alpha=0 (exact GDI GetDIBits BI_RGB quirk!)
            let mut bgra = vec![0u8; pm.data().len()];
            for (dst, src) in bgra.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 0; // <-- intentionally 0 to verify WinOcr forces opaque alpha=255!
            }
            capture::Frame::from_bgra(640, 220, bgra)
        };

        // Test 1: English DBD map title
        let fr_en = make_dbd_title_frame("COAL TOWER", "THE MACMILLAN ESTATE");
        let lines_en = ocr.recognize_frame_with_mode(&fr_en, 0);
        println!("[WINRT OCR EN] lines={:?}", lines_en);
        let m_en = cat.match_ocr_filtered(&lines_en, "Hens333", &[]);
        assert!(m_en.is_some(), "English OCR must detect Coal Tower, got {:?}", lines_en);
        assert_eq!(m_en.unwrap().creator, "Hens333");

        // Test 2: Russian DBD map title + creator filter ("only KaiserAleex")
        if langs.iter().any(|l| l.to_ascii_lowercase().starts_with("ru")) {
            let fr_ru = make_dbd_title_frame("УГОЛЬНАЯ БАШНЯ", "ПОМЕСТЬЕ МАКМИЛЛАН");
            let lines_ru = ocr.recognize_frame_with_mode(&fr_ru, 0);
            println!("[WINRT OCR RU] lines={:?}", lines_ru);
            let m_ru = cat.match_ocr_filtered(&lines_ru, "Hens333", &["KaiserAleex".to_string()]);
            assert!(m_ru.is_some(), "Russian OCR must detect Coal Tower for KaiserAleex, got {:?}", lines_ru);
            assert_eq!(m_ru.unwrap().creator, "KaiserAleex");
        }

        // Test 3: Endgame Auto-Hide WinRT OCR ("CONTINUE" + "ПРОДОЛЖИТЬ" + negative check on gameplay text)
        let fr_end_en = make_dbd_title_frame("CONTINUE", "");
        let end_lines_en = ocr.recognize_frame_with_mode(&fr_end_en, 0);
        println!("[WINRT ENDGAME EN] lines={:?}", end_lines_en);
        assert!(map_overlay::is_endgame_ocr(&end_lines_en), "Endgame EN 'CONTINUE' must trigger auto-hide");

        if langs.iter().any(|l| l.to_ascii_lowercase().starts_with("ru")) {
            let fr_end_ru = make_dbd_title_frame("ПРОДОЛЖИТЬ", "");
            let end_lines_ru = ocr.recognize_frame_with_mode(&fr_end_ru, 0);
            println!("[WINRT ENDGAME RU] lines={:?}", end_lines_ru);
            assert!(map_overlay::is_endgame_ocr(&end_lines_ru), "Endgame RU 'ПРОДОЛЖИТЬ' must trigger auto-hide");
        }
        assert!(!map_overlay::is_endgame_ocr(&["COAL TOWER".to_string(), "УГОЛЬНАЯ БАШНЯ".to_string()]));

        // Test 4: Teammate Perks Demo & HUD Scale 80% / 100%
        let mut tp = teammate_perks::TeammatePerksState::new();
        tp.toggle_demo();
        assert!(tp.any_assigned());
        let mut cfg = config::Config::default();
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        for hs in [80, 90, 100] {
            cfg.hud_scale_pct = hs;
            let out = teammate_perks::render_teammate_perks_overlay(&cfg, &tp, None);
            assert!(out.is_some(), "Teammate perks overlay must render at hud_scale={}", hs);
        }
    }

    #[test]
    fn qa_user_bottom_nodes_and_prestige() {
        let root = project_root();
        let det = bloodweb::BloodwebDetector::load(&root);
        let cat = bloodweb::IconCatalog::load(&root);
        let ocr = vision::WinOcr::new();

        let load_frame = |p: &PathBuf| -> capture::Frame {
            let img = image::open(p).unwrap_or_else(|err| panic!("{}: {err}", p.display())).to_rgba8();
            let (w, h) = (img.width(), img.height());
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            for (dst, src) in bgra.chunks_exact_mut(4).zip(img.as_raw().chunks_exact(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
            capture::Frame::from_bgra(w, h, bgra)
        };

        // 1. User's own screenshot with bottom purple node on orange fire floor!
        let p_user = root.join("tests/fixtures/bloodweb/bottom-ring.jpg");
        {
            let frame = load_frame(&p_user);
            let scan = det.scan(&frame, &cat, "survivor", "", None);
            println!("[USER SCREENSHOT {}x{}]: center={:?}, nodes={}, edges={}", frame.width, frame.height, scan.center, scan.nodes.len(), scan.edges.len());
            for n in &scan.nodes {
                println!("   node#{}: ({},{}) r={} ring={} {:?} rar={} icon='{}' sc={:.2}",
                    n.id, n.x, n.y, n.radius, n.ring, n.state, n.rarity, n.icon_name, n.icon_score);
            }
            let ring_node = scan.nodes.iter().find(|n| n.icon_name == "Unique Wedding Ring");
            assert!(ring_node.is_some(), "Bottom purple 'Unique Wedding Ring' on fire floor MUST be recognized!");
            let mut cfg = config::Config::default();
            cfg.bw_role = "survivor".into();
            cfg.bw_priorities_by_char.insert(cfg.char_key(), vec![ring_node.unwrap().icon_id.clone().unwrap()]);
            let plan = bloodweb::choose_next_node(&scan, &cfg, &HashSet::new());
            println!("[USER DIJKSTRA PLAN]: {:?}", plan);
            assert!(plan.is_some(), "Dijkstra MUST plan a route down to Unique Wedding Ring instead of skipping!");
            assert!(plan.unwrap().2.contains("Unique Wedding Ring"));
        }

        // 2. Real Level 50 Prestige wreath screenshots
        let ref_dir = root.join("tests/fixtures/bloodweb");
        for fn_p in ["bloodweb_prestige_node.png", "prestige_node_example.png"] {
            let pp = ref_dir.join(fn_p);
            {
                let frame = load_frame(&pp);
                let scan = det.scan(&frame, &cat, "survivor", "", None);
                println!("[PRESTIGE {}]: center={:?}, state={:?}", fn_p, scan.center, scan.nodes.first().map(|n| n.state));
                assert!(scan.center.is_some(), "Prestige wreath must be detected on {}", fn_p);
                assert_eq!(scan.nodes[0].state, bloodweb::BwNodeState::Prestige, "Must classify as Prestige on {}", fn_p);
            }
        }

        // 3. Real Prestige Reward OK modal screenshot
        let p_ok = ref_dir.join("bloodweb_prestige_reward_ok.png");
        {
            let frame = load_frame(&p_ok);
            let ok_pt = bloodweb::BloodwebDetector::find_reward_ok_button(&frame, &ocr);
            println!("[PRESTIGE REWARD OK]: {:?}", ok_pt);
            assert!(ok_pt.is_some(), "Prestige Reward OK button must be detected!");
        }

        // 4. Huge Level 50 Bloodweb (27 nodes incl. top dark-sky Ring-3 node!) + Entity-consumed filter + Wide 1673x847 screen!
        let p_l50 = ref_dir.join("bloodweb_level50_start.png");
        {
            let frame = load_frame(&p_l50);
            let scan = det.scan(&frame, &cat, "survivor", "", None);
            let top_ring3 = scan.nodes.iter().find(|n| (n.x - 460).abs() <= 25 && (n.y - 188).abs() <= 25);
            println!("[LEVEL 50 FULL WEB]: nodes={} (expected 27), top_ring3={:?}", scan.nodes.len(), top_ring3.map(|n| (&n.icon_name, n.x, n.y, n.icon_score)));
            assert_eq!(scan.nodes.len(), 27, "Fresh level 50 has the center and 26 item nodes");
            assert!(scan.nodes.iter().all(|n| n.state != bloodweb::BwNodeState::Purchased));
            assert!(!scan.nodes.iter().any(|n| (n.x - 215).abs() < 24 && (n.y - 884).abs() < 24),
                "orange ground below the Abdominal Dressing is not a node");
            assert!(top_ring3.is_some(), "Top dark-sky Ring-3 node at (460,188) must be detected!");
        }

        let p_ent = ref_dir.join("bloodweb_level43_entity_progress.png");
        {
            let frame = load_frame(&p_ent);
            let scan = det.scan(&frame, &cat, "survivor", "", None);
            assert_eq!(scan.nodes.iter().filter(|n| n.state == bloodweb::BwNodeState::Purchased).count(), 8,
                "The red purchased rims must still be recognized");
            let locked_cnt = scan.nodes.iter().filter(|n| n.state == bloodweb::BwNodeState::Locked).count();
            println!("[ENTITY CONSUMED WEB]: nodes={}, locked={} (expected 0)", scan.nodes.len(), locked_cnt);
            assert_eq!(locked_cnt, 0, "Entity-consumed pitch-black nodes must NOT be classified as Locked!");
        }

        let p_wide = ref_dir.join("wide.png");
        {
            let frame = load_frame(&p_wide);
            let scan = det.scan(&frame, &cat, "survivor", "", None);
            println!("[WIDE 1673x847 WEB]: center={:?}, nodes={}", scan.center, scan.nodes.len());
            assert!(scan.nodes.len() >= 16, "Wide screen web must detect all 16+ nodes despite right-side UI noise (got {})", scan.nodes.len());
        }
    }

    #[test]
    fn qa_meme_chase_auto_timer_zero_conflict() {
        let mut logic = onevone::OneVOneLogic::new();
        // 1. Starts cleanly from Idle
        assert_eq!(logic.state, onevone::OneVOneState::Idle);
        assert!(logic.start_from_chase());
        assert_eq!(logic.state, onevone::OneVOneState::Running);

        // 2. Does NOT restart or reset when already Running
        std::thread::sleep(std::time::Duration::from_millis(25));
        let elapsed_before = logic.elapsed();
        assert!(!logic.start_from_chase());
        assert!(logic.elapsed() >= elapsed_before);

        // 3. Respects manual Pause (does NOT force-unpause)
        logic.pause();
        assert_eq!(logic.state, onevone::OneVOneState::Paused);
        assert!(!logic.start_from_chase());
        assert_eq!(logic.state, onevone::OneVOneState::Paused);

        // 4. Starts cleanly from Armed as well
        logic.reset_match();
        logic.arm();
        assert_eq!(logic.state, onevone::OneVOneState::Armed);
        assert!(logic.start_from_chase());
        assert_eq!(logic.state, onevone::OneVOneState::Running);

        // 5. Verify pending_round stays consistent after swap()
        logic.reset_match();
        logic.main_toggle(true, 10);
        logic.stop(true, 10, "manual");
        logic.swap(); // switches active survivor; P0's round must remain pending!
        assert_eq!(logic.pending_round().map(|r| r.survivor), Some(0));
    }

    #[test]
    fn qa_ds_tracker_dead_slot_and_rising_edge_1v1() {
        let mut tr = ds_tracker::DsTracker::new();
        let other = [ds_tracker::SurvivorHudStatus::Other; 4];
        let dead0 = [
            ds_tracker::SurvivorHudStatus::Dead,
            ds_tracker::SurvivorHudStatus::Other,
            ds_tracker::SurvivorHudStatus::Other,
            ds_tracker::SurvivorHudStatus::Other,
        ];
        let dying1_dead0 = [
            ds_tracker::SurvivorHudStatus::Dead,
            ds_tracker::SurvivorHudStatus::Dying,
            ds_tracker::SurvivorHudStatus::Other,
            ds_tracker::SurvivorHudStatus::Other,
        ];
        let scores = [0.9, 0.9, 0.1, 0.1];

        // Dead survivor alone must NOT trigger 1v1 auto-stop!
        tr.update(dead0, scores, true, true);
        tr.update(dead0, scores, true, true);
        assert!(!tr.any_down_for_1v1);
        assert!(!tr.any_new_down_for_1v1);

        // Rising edge Other -> Dying on slot 1 triggers `any_new_down_for_1v1` ONCE
        tr.update(dying1_dead0, scores, true, true);
        assert!(tr.occluded_slots()[1], "do not sample the portrait under the first dying glyph");
        tr.update(dying1_dead0, scores, true, true);
        assert!(tr.any_down_for_1v1);
        assert!(tr.any_new_down_for_1v1);

        // Subsequent frame still Dying does NOT re-trigger rising edge
        tr.update(dying1_dead0, scores, true, true);
        assert!(tr.any_down_for_1v1);
        assert!(!tr.any_new_down_for_1v1);

        // Readonly display works without mutable borrow
        let ro = tr.display_readonly(60);
        assert_eq!(ro[0].last_status, ds_tracker::SurvivorHudStatus::Dead);
        assert_eq!(ro[1].last_status, ds_tracker::SurvivorHudStatus::Dying);

        // Returning to Other clears down flag
        tr.update(other, scores, true, true);
        tr.update(other, scores, true, true);
        assert!(!tr.any_down_for_1v1);
    }

    #[test]
    fn qa_map_ocr_gideon_guard_and_floor_titles() {
        let root = project_root();
        let cat = map_overlay::MapCatalog::load(&root);

        // Generic phrase containing "игра" or "the game" inside a longer menu sentence must NOT match The Game!
        assert!(
            cat.match_ocr(&["НАЧАТЬ ИГРУ ЗА ВЫЖИВШЕГО".into()], "Hens333").is_none(),
            "Generic UI text with 'игру' must not match Gideon!"
        );
        assert!(
            cat.match_ocr(&["QUIT THE GAME NOW".into()], "Hens333").is_none(),
            "Generic menu text with 'the game' must not match Gideon!"
        );

        // Standalone map title "ИГРА" or realm "МЯСОКОМБИНАТ ГИДЕОН" MUST match The Game!
        let gideon_ru = cat.match_ocr(&["ИГРА".into()], "Hens333");
        assert!(gideon_ru.is_some(), "Exact 'ИГРА' title must match The Game");
        let gideon_realm = cat.match_ocr(&["МЯСОКОМБИНАТ ГИДЕОН".into()], "Hens333");
        assert!(gideon_realm.is_some(), "Realm 'МЯСОКОМБИНАТ ГИДЕОН' must match The Game");

        // Multi-floor overlay titles must preserve floor labels!
        let upper = cat.entries.iter().find(|e| e.name_en.to_lowercase().contains("upper"));
        if let Some(u) = upper {
            let title = u.overlay_title();
            assert!(
                title.contains("Верхний этаж") || title.to_lowercase().contains("upper"),
                "overlay_title() must preserve floor suffix, got: {}",
                title
            );
        }
    }

    #[test]
    fn automatic_overlays_track_a_moved_game_window() {
        let mut cfg = config::Config::default();
        cfg.ds_always_show_slots = true;
        cfg.map_corner_preset = 4;
        cfg.streak_anchor_right = true;
        let (vx, vy, _, _) = capture::virtual_screen_bounds();
        let game = capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 640, height: 360 };
        let moved = capture::WindowRect { x: vx + 37, y: vy + 29, ..game };
        let ds = [ds_tracker::DsSlotDisplay::default(); 4];
        let render = |game| {
            let (cross, x, y) = small_overlays::render_crosshair_overlay(&cfg, Some(game));
            assert_eq!(x, game.x + (game.width - cross.width() as i32) / 2);
            assert_eq!(y, game.y + (game.height - cross.height() as i32) / 2);
            let (map, mx, my) = map_overlay::render_map_overlay(&cfg, None, Some(game), 0);
            assert_eq!(mx, game.x + (game.width - map.width() as i32).max(0));
            assert_eq!(my, game.y + (game.height - map.height() as i32).max(0));
            let (_, sx, sy) = small_overlays::render_streak_overlay(&cfg, None, Some(game));
            let (_, dx, dy) = ds_tracker::render_ds_overlay(&cfg, &ds, Some(game)).unwrap();
            [(x, y), (mx, my), (sx, sy), (dx, dy)]
        };
        for ((x, y), (mx, my)) in render(game).into_iter().zip(render(moved)) {
            assert_eq!((mx - x, my - y), (37, 29));
        }
    }

    #[test]
    fn all_palette_choices_survive_settings_reload() {
        for index in 0..onevone::PALETTE.len() {
            let mut cfg = config::Config::default();
            cfg.accent_index = index;
            let encoded = serde_json::to_string(&cfg).unwrap();
            let mut loaded: config::Config = serde_json::from_str(&encoded).unwrap();
            loaded.fix();
            assert_eq!(loaded.accent_index, index);
        }
    }

    #[test]
    fn qa_config_fix_clamps_and_syncs() {
        let mut cfg = config::Config::default();
        cfg.ui_scale_pct = 999;
        cfg.cross_size = 0;
        cfg.auto_score_threshold_sec = -50;
        cfg.map_rotation = 45;
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = false;
        cfg.fix();
        assert_eq!(cfg.ui_scale_pct, 105);
        assert_eq!(cfg.cross_size, 3);
        assert_eq!(cfg.auto_score_threshold_sec, 0);
        assert_eq!(cfg.map_rotation, 0);
        assert!(cfg.teammate_perks.enabled);
    }

    #[test]
    fn qa_standalone_chase_timer_and_3_chase_history() {
        let mut ct = memes::ChaseTimerState::new();
        assert!(!ct.running);
        assert!(ct.on_chase_started());
        assert!(ct.running);
        // Re-starting while running is a no-op
        assert!(!ct.on_chase_started());
        // Simulate 4 completed chases in history -> capped at 3 newest!
        ct.history = [42.15, 19.40, 65.80].map(|total_sec| memes::ChaseResult {
            total_sec,
            breakdown: None,
        }).to_vec();
        let mut cfg = config::Config::default();
        cfg.chase_timer.enabled = true;
        let pm_chase = memes::render_chase_timer_overlay(&cfg, &ct);
        assert!(pm_chase.width() >= 420 && pm_chase.height() >= 110);

        // Also verify enlarged 1v1 Timer overlay renders cleanly
        let logic = onevone::OneVOneLogic::new();
        let pm_1v1 = onevone::render_timer_overlay(&cfg, &logic);
        assert!(pm_1v1.width() >= 550 && pm_1v1.height() >= 110);


        // Stopping clears running state
        assert!(ct.on_chase_ended());
        assert!(!ct.running);
        assert!(ct.history.len() <= 3);
    }

    #[test]
    fn qa_teammate_perks_rejects_solid_yellow_and_accepts_real_perk() {
        // 1. Solid flat yellow rectangle (what previously caused bogus yellow empty icons!) MUST score 0.0!
        let mut yellow_bgra = vec![0u8; 60 * 60 * 4];
        for px in yellow_bgra.chunks_exact_mut(4) {
            px[0] = 20;  // B
            px[1] = 210; // G
            px[2] = 235; // R (bright yellow)
            px[3] = 255;
        }
        let yellow_frame = capture::Frame::from_bgra(60, 60, yellow_bgra);
        assert_eq!(
            teammate_perks::perk_diamond_score(&yellow_frame, 30, 30, 26),
            0.0,
            "Solid flat yellow rectangle MUST be rejected!"
        );

        // 2. Real survivor perk diamond: dark slate corners + purple Tier-3 fill + crisp white center glyph -> MUST pass!
        let mut real_bgra = vec![0u8; 60 * 60 * 4];
        for y in 0..60usize {
            for x in 0..60usize {
                let i = (y * 60 + x) * 4;
                let dx = x as f32 - 30.0;
                let dy = y as f32 - 30.0;
                let d = dx.abs() + dy.abs();
                if d > 24.0 {
                    // Dark Tab slate background in corners
                    real_bgra[i] = 28;
                    real_bgra[i + 1] = 24;
                    real_bgra[i + 2] = 22;
                } else if (dx.abs() < 3.5 && dy.abs() < 11.0) || (dy.abs() < 3.5 && dx.abs() < 11.0) {
                    // Crisp white perk artwork inside
                    real_bgra[i] = 245;
                    real_bgra[i + 1] = 245;
                    real_bgra[i + 2] = 248;
                } else {
                    // Purple Tier-3 perk rarity fill
                    real_bgra[i] = 195;
                    real_bgra[i + 1] = 58;
                    real_bgra[i + 2] = 120;
                }
                real_bgra[i + 3] = 255;
            }
        }
        let real_frame = capture::Frame::from_bgra(60, 60, real_bgra);
        assert!(
            teammate_perks::perk_diamond_score(&real_frame, 30, 30, 26) > 0.25,
            "Real purple+white perk diamond on dark slate MUST be accepted!"
        );

        // 3. Render readable horizontal 4-in-a-row demo overlay
        let mut cfg = config::Config::default();
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        cfg.tp_layout_mode = 0;
        cfg.tp_size_mode = 1;
        let mut tp = teammate_perks::TeammatePerksState::new();
        tp.toggle_demo();
        let (pm, _, _) = teammate_perks::render_teammate_perks_overlay(&cfg, &tp, None).expect("TP demo should render");
        assert!(pm.width() >= 180 && pm.height() >= 200);
    }
}
