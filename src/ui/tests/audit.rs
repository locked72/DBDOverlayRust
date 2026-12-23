use super::super::*;
use crate::swf::{SwfHexWire, SwfInboundEvent, SwfManager};
use crate::ui::engine::SwfSyncTracker;

fn wait(predicate: impl FnMut() -> bool) -> bool {
    wait_for(Duration::from_secs(3), predicate)
}

fn wait_for(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    predicate()
}

fn host(rt: &mut SharedRuntime, code: &str) {
    rt.swf
        .start_direct_host(
            "127.0.0.1",
            "127.0.0.1",
            0,
            "Alice".into(),
            Some(code.into()),
        )
        .unwrap();
}

fn runtime() -> Arc<RwLock<SharedRuntime>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.swf_sync_map = true;
    cfg.map.enabled = true;
    cfg.map_creator = "Hens333".into();
    cfg.map_detect_on_tab = true;
    cfg.map_auto_show_on_detect = true;
    cfg.map_auto_hide_endgame = true;
    cfg.swf_sync_hex = true;
    cfg.pablo_hex_tracker = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    host(&mut rt, "ROOM01");
    Arc::new(RwLock::new(rt))
}

fn join(shared: &Arc<RwLock<SharedRuntime>>, name: &str) -> SwfManager {
    let mut client = SwfManager::new();
    let snap = shared.read_or_recover().swf.snapshot();
    client.join_direct(
        "127.0.0.1".into(),
        snap.host_port,
        snap.room_code,
        name.to_owned(),
    );
    assert!(wait(|| client.is_connected()));
    client
}

#[test]
fn audit_repeat_map_after_lobby() {
    let shared = runtime();
    let guest = join(&shared, "Bob");
    let mut tracker = SwfSyncTracker::default();
    let ctx = egui::Context::default();
    tracker.tick(&shared, &ctx);
    {
        let mut rt = shared.write_or_recover();
        let e = rt
            .map_catalog
            .entries
            .iter()
            .find(|e| e.creator == "Hens333" && e.name_en == "Nostromo Wreckage")
            .unwrap()
            .clone();
        rt.cfg.map_last_key = e.file_path.clone();
        rt.loaded_map = Some(LoadedMapImage {
            file_path: e.file_path,
            creator: e.creator,
            title: e.name_en,
            md5: e.md5,
            picture: image::RgbaImage::new(16, 16).into(),
        });
    }
    for round in 1..=2 {
        let job = {
            let mut rt = shared.write_or_recover();
            rt.note_hud_visibility(true, Instant::now());
            TabJob {
                revision: rt.tab_revision(),
                map_generation: Some(rt.map_requests.generation),
                map_ocr_lang_mode: 0,
                press_seq: round,
                since_press_ms: 100,
                ui_scale_pct: 100,
                frame: Frame::empty(),
            }
        };
        assert!(apply_tab_map(
            &shared,
            &job,
            &["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()]
        ));
        assert!(!shared.read_or_recover().cfg.map_hidden);
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| {
                guest.poll_inbound().iter().any(|e| matches!(e, SwfInboundEvent::Map{data,..} if data.name_en == "Nostromo Wreckage"))
            }),
            "No map received in round {round}"
        );
        assert!(shared
            .write_or_recover()
            .cleanup_for_lobby_or_endgame(Instant::now(), "test"));
        tracker.tick(&shared, &ctx);
    }
}

fn send_hex(
    shared: &Arc<RwLock<SharedRuntime>>,
    peer: &SwfManager,
    tracker: &mut SwfSyncTracker,
    names: &[&str],
) {
    let before = shared.read_or_recover().swf.snapshot().rx_count;
    peer.publish_hex(SwfHexWire {
        active: !names.is_empty(),
        names: names.iter().map(|n| n.to_string()).collect(),
        sent_ms: 0,
    });
    assert!(wait(
        || shared.read_or_recover().swf.snapshot().rx_count > before
    ));
    tracker.tick(shared, &egui::Context::default());
}

#[test]
fn audit_hex_from_previous_room() {
    let shared = runtime();
    let mut tracker = SwfSyncTracker::default();
    let ctx = egui::Context::default();
    let bob = join(&shared, "Bob");
    tracker.tick(&shared, &ctx);
    send_hex(&shared, &bob, &mut tracker, &["Ruin"]);
    assert!(shared.read_or_recover().hex.is_active());
    assert!(!shared.read_or_recover().hex.is_locally_active());
    shared.write_or_recover().swf.leave();
    tracker.tick(&shared, &ctx);
    host(&mut shared.write_or_recover(), "ROOM02");
    let carol = join(&shared, "Carol");
    tracker.tick(&shared, &ctx);
    shared.read_or_recover().swf.publish_chase(true, 0, None);
    assert!(wait(|| carol.any_in_chase()));
    assert!(
        !carol
            .poll_inbound()
            .iter()
            .any(|ev| matches!(ev,SwfInboundEvent::Hex{data,..} if data.active)),
        "Room 02 received a remote-only Hex from room 01"
    );
}

#[test]
fn audit_one_peer_cleanses_another_still_active() {
    let shared = runtime();
    let mut tracker = SwfSyncTracker::default();
    let bob = join(&shared, "Bob");
    let carol = join(&shared, "Carol");
    tracker.tick(&shared, &egui::Context::default());
    send_hex(&shared, &bob, &mut tracker, &["Ruin"]);
    send_hex(&shared, &carol, &mut tracker, &["Plaything"]);
    assert_eq!(shared.read_or_recover().hex.names_snapshot().len(), 2);
    send_hex(&shared, &bob, &mut tracker, &[]);
    assert!(
        shared
            .read_or_recover()
            .hex
            .names_snapshot()
            .contains(&"Plaything".to_string()),
        "Bob's cleanse removed Carol's Plaything"
    );
}

#[test]
fn audit_economy_scanner_without_ocr() {
    let shared = runtime();
    let mut tracker = SwfSyncTracker::default();
    let ctx = egui::Context::default();
    {
        let mut rt = shared.write_or_recover();
        rt.cfg.map_auto_detect = true;
        rt.cfg.swf_economy_mode = false;
        rt.ocr_initialized = true;
        rt.ocr_languages.clear();
        rt.ocr_using_builtin = false;
        rt.ocr_builtin_status = crate::vision::BuiltinOcrStatus::Failed("offline".into());
    }
    tracker.tick(&shared, &ctx);
    let guest = join(&shared, "Bob");
    shared.read_or_recover().swf.publish_chase(true, 0, None);
    assert!(wait(|| guest.any_in_chase()));
    assert!(
        !guest.has_remote_map_scanner(),
        "Host with no OCR advertised as a map scanner"
    );
}

fn audit_late_client(shared: &Arc<RwLock<SharedRuntime>>) -> Arc<RwLock<SharedRuntime>> {
    let late = runtime();
    let port = shared.read_or_recover().swf.snapshot().host_port;
    late.write_or_recover()
        .swf
        .join_direct("127.0.0.1".into(), port, "ROOM01".into(), "Dave".into());
    assert!(wait(|| late.read_or_recover().swf.is_connected()));
    late
}

fn check_late_hex(leave: bool) {
    let shared = runtime();
    let mut tracker = SwfSyncTracker::default();
    let mut bob = join(&shared, "Bob");
    let carol = join(&shared, "Carol");
    let ctx = egui::Context::default();
    tracker.tick(&shared, &ctx);
    send_hex(&shared, &bob, &mut tracker, &["Ruin"]);
    send_hex(&shared, &carol, &mut tracker, &["Plaything"]);
    let late = audit_late_client(&shared);
    let mut tr = SwfSyncTracker::default();
    tr.tick(&late, &ctx);
    assert_eq!(late.read_or_recover().hex.names_snapshot().len(), 2);
    assert_eq!(late.read_or_recover().swf.snapshot().members.len(), 4);
    let before = late.read_or_recover().swf.snapshot().rx_count;
    if leave {
        bob.leave();
        let timeout = Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 3 });
        assert!(wait_for(timeout, || late
            .read_or_recover()
            .swf
            .snapshot()
            .members
            .len()
            == 3));
    } else {
        send_hex(&shared, &bob, &mut tracker, &[]);
        assert!(wait(|| late.read_or_recover().swf.snapshot().rx_count > before));
    }
    tr.tick(&late, &ctx);
    assert_eq!(
        late.read_or_recover().hex.names_snapshot(),
        vec!["Plaything".to_string()],
        "A late joiner should keep exactly Carol's Hex"
    );
}

#[test]
fn audit48_late_hex_cleanse() {
    check_late_hex(false);
}

#[test]
fn audit48_late_hex_leave() {
    check_late_hex(true);
}

fn audit_select_map(shared: &Arc<RwLock<SharedRuntime>>, name: &str) -> crate::swf::SwfMapWire {
    let mut rt = shared.write_or_recover();
    let e = rt
        .map_catalog
        .entries
        .iter()
        .find(|e| e.creator == "Hens333" && e.name_en == name)
        .unwrap()
        .clone();
    let wire = crate::swf::SwfMapWire {
        name_en: e.name_en.clone(),
        name_ru: e.name_ru.clone(),
        realm: e.realm.clone(),
        file_path: e.file_path.clone(),
        unavailable_name: None,
        sent_ms: 0,
    };
    rt.cfg.map_last_key = e.file_path.clone();
    rt.loaded_map = Some(LoadedMapImage {
        file_path: e.file_path,
        creator: e.creator,
        title: e.name_en,
        md5: e.md5,
        picture: image::RgbaImage::new(16, 16).into(),
    });
    rt.map_from_startup = false;
    rt.cfg.map_hidden = false;
    wire
}

#[test]
fn audit48_publish_local_return_to_remote_map() {
    let shared = runtime();
    let guest = join(&shared, "Bob");
    let ctx = egui::Context::default();
    let mut tracker = SwfSyncTracker::default();
    tracker.tick(&shared, &ctx);
    let a = "Nostromo Wreckage";
    let b = "Midwich Elementary School";
    let before = shared.read_or_recover().swf.snapshot().rx_count;
    guest.publish_map(audit_select_map(&shared, a));
    assert!(wait(|| shared.read_or_recover().swf.snapshot().rx_count > before));
    tracker.tick(&shared, &ctx);
    assert!(shared.read_or_recover().match_state.map_read_for_match);
    for name in [b, a] {
        audit_select_map(&shared, name);
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| guest
                .poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == name))),
            "Missing map after local selection of {name}"
        );
    }
}

#[test]
fn audit48_idle_direct_leave_releases_slot() {
    let shared = runtime();
    let mut guest = join(&shared, "Bob");
    assert!(wait(|| shared.read_or_recover().swf.snapshot().members.len() == 2));
    guest.leave();
    assert!(
        wait(|| shared.read_or_recover().swf.snapshot().members.len() == 1),
        "The host still lists the disconnected guest in an idle room"
    );
}
