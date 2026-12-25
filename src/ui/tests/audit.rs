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
    rt.dbd_running = true;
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

#[test]
fn hex_swf_disable_new_match_lobby_caps_and_lobby_inbound_filter() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason};
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let t0 = Instant::now();
    let ruin_page = vec![vec![
        OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
        OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
    ]];

    // B6.1: Disabling Hex Tracker mid-match MUST broadcast active=false so friends don't keep a zombie Hex!
    {
        let shared = runtime();
        let guest = join(&shared, "Bob");
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        {
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
            assert!(rt.hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
        }
        tracker.tick(&shared, &ctx);
        assert!(wait(|| guest
            .poll_inbound()
            .into_iter()
            .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if data.active))));
        // User turns Hex Tracker OFF mid-match (or switches profile)
        {
            let mut rt = shared.write_or_recover();
            rt.cfg.pablo_hex_tracker = false;
            rt.hex.clear();
        }
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| guest
                .poll_inbound()
                .into_iter()
                .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if !data.active))),
            "B6.1: disabling Hex Tracker mid-match must publish active=false to teammates"
        );
    }

    // B6.2: Missed-endgame transition via `confirm_new_map_intro` MUST release Match 1's Hex on teammates!
    {
        let shared = runtime();
        let guest = join(&shared, "Bob");
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        {
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
            assert!(rt.hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
        }
        tracker.tick(&shared, &ctx);
        assert!(wait(|| guest
            .poll_inbound()
            .into_iter()
            .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if data.active))));
        {
            let mut rt = shared.write_or_recover();
            rt.confirm_new_map_intro(t0 + Duration::from_secs(30));
        }
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| guest
                .poll_inbound()
                .into_iter()
                .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if !data.active))),
            "B6.2: confirm_new_map_intro must publish active=false for Match 1 Hex"
        );
    }

    // B5.1 + M9.1: When Full Scanner enters Lobby, can_scan_hex drops to false (Economy Mode peer takes over),
    // AND live active Hexes from teammates still in match must NOT pop up in Lobby!
    {
        let shared = runtime();
        let guest = join(&shared, "Bob");
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        assert!(wait(|| guest.has_remote_hex_scanner()));
        shared.write_or_recover().dbd_running = false;
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| !guest.has_remote_hex_scanner()),
            "Full Scanner with DBD closed (!dbd_running) must advertise can_scan_hex=false"
        );
        shared.write_or_recover().dbd_running = true;
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| guest.has_remote_hex_scanner()),
            "Full Scanner must advertise can_scan_hex=true once DBD is running again"
        );
        {
            let mut rt = shared.write_or_recover();
            rt.enter_lobby_and_cleanup(t0, LobbyReason::EndgameOcr, "Lobby");
        }
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| !guest.has_remote_hex_scanner()),
            "B5.1: scanner returning to Lobby must advertise can_scan_hex=false"
        );
        // Teammate still alive in match broadcasts live NOED -> host in Lobby must ignore it!
        send_hex(&shared, &guest, &mut tracker, &["No One Escapes Death"]);
        assert!(
            !shared.read_or_recover().hex.is_active(),
            "M9.1: live SWF Hex must not pop up while local player is in confirmed Lobby"
        );
    }

    // B6.3: DirectHost stale-socket reconnect with same peer_id clears stale Hex so a Hex cleansed
    // while offline never stays stuck forever!
    {
        use std::io::Write;
        use std::net::TcpStream;

        let shared = runtime();
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        let port = shared.read_or_recover().swf.snapshot().host_port;

        // Open raw TCP connection #1 as peer "bob-reconnect" and publish Hex: Ruin.
        let mut s1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let join1 = r#"{"type":"join","room":"ROOM01","peer_id":"bob-reconnect","nick":"Bob","protocol":1,"can_scan_map":true,"can_scan_hex":true}"#;
        let hex1 = r#"{"type":"hex","peer_id":"bob-reconnect","data":{"active":true,"names":["Ruin"],"sent_ms":100}}"#;
        writeln!(s1, "{join1}").unwrap();
        writeln!(s1, "{hex1}").unwrap();
        s1.flush().unwrap();
        assert!(wait(|| {
            tracker.tick(&shared, &ctx);
            shared.read_or_recover().hex.is_active()
        }));

        // Keep s1 half-open (simulating silent WiFi drop) and reconnect with s2 using the SAME peer_id!
        let mut s2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(s2, "{join1}").unwrap();
        s2.flush().unwrap();
        assert!(
            wait(|| {
                tracker.tick(&shared, &ctx);
                !shared.read_or_recover().hex.is_active()
            }),
            "B6.3: stale-socket reconnect with same peer_id must clear previous stale Hex"
        );
        drop(s2);
        drop(s1);
    }

    // Bug #4 (B6.2 via SwfInboundEvent::Map): Match 1 endgame missed -> teammate sends Match 2 Map
    // -> Alice's SwfSyncTracker runs confirm_new_map_intro AND must publish active=false for Match 1 Hex!
    {
        let shared = runtime();
        let guest = join(&shared, "Bob");
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        {
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
            assert!(rt.hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
        }
        tracker.tick(&shared, &ctx);
        assert!(wait(|| guest
            .poll_inbound()
            .into_iter()
            .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if data.active))));
        // Simulate missed endgame: HUD goes absent (no confirmed Lobby!), Match 2 starts and Bob sends Map!
        {
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(None, false, t0 + Duration::from_secs(60));
            rt.match_state.map_read_for_match = false;
        }
        let map_wire = audit_select_map(&shared, "Nostromo Wreckage");
        {
            let mut rt = shared.write_or_recover();
            rt.loaded_map = None;
        }
        let before_rx = shared.read_or_recover().swf.snapshot().rx_count;
        guest.publish_map(map_wire);
        assert!(wait(|| shared.read_or_recover().swf.snapshot().rx_count > before_rx));
        tracker.tick(&shared, &ctx);
        assert!(
            wait(|| guest
                .poll_inbound()
                .into_iter()
                .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if !data.active))),
            "Bug #4: SwfInboundEvent::Map triggering confirm_new_map_intro must release Match 1 Hex"
        );
    }

    // B6.5b: Cloud Snapshot-before-Hello + MembersChanged race must NOT wipe Bob's Plaything!
    {
        let shared = runtime();
        let mut tracker = SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);
        {
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
            // Feed a real Snapshot Hex event for "bob-cloud" BEFORE Bob is in members, followed
            // immediately by MembersChanged (exact Cloud MQTT Snapshot-before-Hello race)!
            rt.swf.push_test_inbound(SwfInboundEvent::Hex {
                from_peer_id: "bob-cloud".into(),
                from_nick: "Bob".into(),
                data: SwfHexWire {
                    active: true,
                    names: vec!["Plaything".into()],
                    sent_ms: 100,
                },
                from_snapshot: true,
            });
            rt.swf.push_test_inbound(SwfInboundEvent::MembersChanged);
        }
        tracker.tick(&shared, &ctx);
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Plaything".to_string()],
            "B6.5b: Snapshot Hex arriving before Hello + MembersChanged must NOT prune Bob's Plaything"
        );
    }
}

#[test]
fn hex_worker_b1_burst_cap_b2_occlusion_m3_stacked_stage2_and_m7_cold_start_retry() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct MockOcr {
        clock: Rc<Cell<Instant>>,
        ready: bool,
        cold_delay: Duration,
        stage1_delay: Duration,
        stage1_calls: usize,
        stage1_mask_only: Vec<bool>,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
        stage2_pages: Vec<Vec<OcrLine>>,
        on_ensure_ready: Option<Box<dyn FnMut()>>,
        on_stage1: Option<Box<dyn FnMut()>>,
        on_stage2: Option<Box<dyn FnMut()>>,
    }

    impl HexOcrBackend for MockOcr {
        fn reset(&mut self) {
            self.ready = false;
        }
        fn ensure_ready(&mut self) -> bool {
            let cold = !self.ready;
            self.ready = true;
            if cold && !self.cold_delay.is_zero() {
                self.clock.set(self.clock.get() + self.cold_delay);
            }
            if cold {
                if let Some(cb) = self.on_ensure_ready.as_mut() {
                    cb();
                }
            }
            cold
        }
        fn is_using_builtin(&self) -> bool {
            false
        }
        fn recognize_stage1(
            &mut self,
            _roi: &Frame,
            mask_only: bool,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage1_calls += 1;
            self.stage1_mask_only.push(mask_only);
            if !self.stage1_delay.is_zero() {
                self.clock.set(self.clock.get() + self.stage1_delay);
            }
            if let Some(cb) = self.on_stage1.as_mut() {
                cb();
            }
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            if let Some(cb) = self.on_stage2.as_mut() {
                cb();
            }
            self.stage2_pages.clone()
        }
    }

    let make_strip_with_cursed = |with_cursed: bool, white_toast_variant: Option<u32>, crimson_toast: bool, at: Instant| -> Frame {
        let strip_w = hex_strip_width(1920, 1080) as u32;
        let strip_h = 1080u32;
        let mut bgra = vec![28u8; (strip_w * strip_h * 4) as usize];
        if with_cursed {
            let src = image::load_from_memory(include_bytes!(
                "../../../tests/fixtures/pablo/patch103-cursed-and-broken.jpg"
            ))
            .unwrap()
            .into_rgba8();
            let dx_off = strip_w.saturating_sub(src.width());
            for y in 488..536u32 {
                for x in 478..526u32 {
                    let p = *src.get_pixel(x, y);
                    let tx = dx_off + x;
                    if tx < strip_w && y < strip_h {
                        let off = ((y * strip_w + tx) * 4) as usize;
                        bgra[off] = p[2];
                        bgra[off + 1] = p[1];
                        bgra[off + 2] = p[0];
                        bgra[off + 3] = 255;
                    }
                }
            }
        }
        if let Some(shift) = white_toast_variant {
            // Draw crisp white multi-letter HUD toast inside hex_notice_region (y=3%..49% -> y=160..176).
            for ch in 0..7u32 {
                let lx0 = 260 + shift + ch * 16;
                for y in 160..176u32 {
                    for x in lx0..(lx0 + 10) {
                        if x < strip_w && (y < 164 || y >= 172 || x < lx0 + 4) {
                            let off = ((y * strip_w + x) * 4) as usize;
                            bgra[off] = 235;
                            bgra[off + 1] = 235;
                            bgra[off + 2] = 238;
                            bgra[off + 3] = 255;
                        }
                    }
                }
            }
        }
        if crimson_toast {
            // Draw right-column crimson ring aligned with the toast band.
            for y in 154..184u32 {
                for x in (strip_w - 110)..(strip_w - 80) {
                    let dx = x as i32 - (strip_w as i32 - 95);
                    let dy = y as i32 - 169;
                    let d2 = dx * dx + dy * dy;
                    if (9 * 9..=13 * 13).contains(&d2) {
                        let off = ((y * strip_w + x) * 4) as usize;
                        bgra[off] = 24;
                        bgra[off + 1] = 28;
                        bgra[off + 2] = 210;
                        bgra[off + 3] = 255;
                    }
                }
            }
        }
        Frame::from_bgra_at(strip_w, strip_h, bgra, 1920 - strip_w as i32, 0, at)
    };

    let vp = GameViewport::unstretched(WindowRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        hwnd: 0,
        pid: 0,
    });
    let det = HexDetector::new();
    let ctx = egui::Context::default();

    // 1. M7 cold-start WinOcr::new() (>1800ms) skips stale frame and retries on next fresh frame,
    //    AND M3 stacked simultaneous toasts (Ruin resolved in Stage 1 + unresolved CURSED below)
    //    still trigger Stage 2 on the unresolved band and resolve BOTH Ruin AND Undying!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: false,
            cold_delay: Duration::from_millis(2100),
            stage1_delay: Duration::ZERO,
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (40.0, 46.0, 200.0, 68.0) },
                OcrLine { text: "CURSED".into(), bounds: (40.0, 120.0, 160.0, 142.0) },
            ]],
            stage2_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 120.0, 30.0) },
                OcrLine { text: "HEX: UNDYING".into(), bounds: (10.0, 34.0, 180.0, 56.0) },
            ]],
            on_ensure_ready: None,
            on_stage1: None,
            on_stage2: None,
        };

        // Frame 1: Cold-start WinOcr::new() takes 2100ms -> skips stale Stage 1 OCR, leaves crimson_pending!
        let f1 = make_strip_with_cursed(true, Some(0), true, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 0, "M7: stale cold-start frame must not waste OCR or stamp sig");

        // Frame 2 (220ms later): warm OCR runs immediately -> Stage 1 resolves Ruin AND Stage 2 resolves Undying!
        clock.set(clock.get() + Duration::from_millis(220));
        let f2 = make_strip_with_cursed(true, Some(0), true, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "M7: fresh frame right after cold-start must run Stage 1 immediately");
        assert_eq!(ocr.stage2_calls, 1, "M3: unresolved 2nd stacked CURSED band must still invoke Stage 2 even after Stage 1 resolved Ruin");
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "Undying".to_string()],
            "M3: both stacked Hexes must be resolved in a single frame"
        );

        // Bug #6a (B1 on named active Hex): Changing pure-white Bloodpoint toast at +500ms while
        // named Hex is active MUST NOT fire at 420ms; at +1700ms it uses mask_only=true!
        clock.set(clock.get() + Duration::from_millis(500));
        let f3 = make_strip_with_cursed(true, Some(28), false, clock.get());
        let c3 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f3, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c3.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "B1: named active Hex must NOT run 420ms OCR on pure-white score toasts");

        clock.set(clock.get() + Duration::from_millis(1200));
        ocr.stage1_pages.clear();
        let f4 = make_strip_with_cursed(true, Some(56), false, clock.get());
        let c4 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f4, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c4.get(),
        );
        assert_eq!(ocr.stage1_calls, 2);
        assert_eq!(
            ocr.stage1_mask_only.last().copied(),
            Some(true),
            "B1: named active Hex pure-white toast must use mask_only=true"
        );
    }

    // 2. B1 unnamed 8s burst cap + unfocused !dbd_foreground guard + B2 last_icon_rect occlusion!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: true,
            cold_delay: Duration::ZERO,
            stage1_delay: Duration::ZERO,
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: Vec::new(),
            stage2_pages: Vec::new(),
            on_ensure_ready: None,
            on_stage1: None,
            on_stage2: None,
        };

        // Activate unnamed Cursed icon over 3 frames (600ms) with NO toast on screen.
        for step in 0..3u64 {
            if step > 0 {
                clock.set(clock.get() + Duration::from_millis(300));
            }
            let f = make_strip_with_cursed(true, None, false, clock.get());
            let c = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &ctx, || c.get(),
            );
        }
        assert!(shared.read_or_recover().hex.is_locally_active());
        assert!(shared.read_or_recover().hex.local_needs_name());

        // Advance past the 8s burst window (9s total) -> blind slow_name_fallback_ok MUST STOP!
        clock.set(clock.get() + Duration::from_secs(9));
        let calls_before = ocr.stage1_calls;
        for _ in 0..3 {
            clock.set(clock.get() + Duration::from_millis(1500));
            let f = make_strip_with_cursed(true, None, false, clock.get());
            let c = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &ctx, || c.get(),
            );
        }
        assert_eq!(ocr.stage1_calls, calls_before, "B1: blind OCR must stop completely after 8s unnamed burst");

        // Brief !dbd_foreground dip must NOT wipe `needs_name_since` and restart another 8s burst!
        shared.write_or_recover().dbd_foreground = false;
        clock.set(clock.get() + Duration::from_millis(250));
        let f_unfoc = make_strip_with_cursed(true, None, false, clock.get());
        let cu = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_unfoc, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || cu.get(),
        );
        shared.write_or_recover().dbd_foreground = true;
        clock.set(clock.get() + Duration::from_millis(1500));
        let f_back = make_strip_with_cursed(true, None, false, clock.get());
        let cb = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_back, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || cb.get(),
        );
        assert_eq!(ocr.stage1_calls, calls_before, "Bug #6b: unfocused tick must not reset needs_name_since and restart 8s storm");

        // B2: Covering the detected Cursed icon rect with an overlay rect MUST NOT self-blink/clear it!
        let occluder = vec![(1780, 480, 140, 80)];
        for _ in 0..12 {
            clock.set(clock.get() + Duration::from_millis(400));
            let f_occ = make_strip_with_cursed(true, None, false, clock.get());
            let co = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f_occ, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: occluder.clone() },
                &det, &mut ocr, &shared, &ctx, || co.get(),
            );
        }
        assert!(
            shared.read_or_recover().hex.is_locally_active(),
            "B2: overlay masking last_icon_rect must downgrade AbsentWithHud -> Unavailable and never self-blink"
        );
    }

    // 3. Bug #6c (M7 slow warm OCR >2400ms): allows 1 throttled retry, then stamps signature so a
    //    slow CPU cannot spin back-to-back at 0ms forever on an unchanged non-Hex toast!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: true,
            cold_delay: Duration::ZERO,
            stage1_delay: Duration::from_millis(2600),
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: Vec::new(),
            stage2_pages: Vec::new(),
            on_ensure_ready: None,
            on_stage1: None,
            on_stage2: None,
        };
        // Call 1: crimson toast triggers warm OCR taking 2600ms (>2400ms -> not committed).
        let f1 = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);

        // Call 2 (+2600ms elapsed since f1 capture, so >= 250ms throttle): 1 retry allowed!
        let f2 = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "M7: one retry allowed after transient >2400ms OCR spike");

        // Call 3 (same unchanged toast after 2nd timeout): signature is now stamped -> stops spinning!
        let f3 = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c3 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f3, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c3.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "Bug #6c: repeated >2400ms warm OCR on same static toast must stop retrying");
    }

    // 4. Out-of-scope (`!dbd_foreground`) mid-Stage-1 MUST skip Stage 2 and preserve retry/sig state;
    //    out-of-scope mid-Stage-2 MUST keep Stage 1's committed dirty flag, request UI repaint,
    //    skip remaining crops, and preserve retry/sig state for the next in-focus frame!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let repaints = Arc::new(AtomicUsize::new(0));
        let repaint_ctx = egui::Context::default();
        let repaints_cb = Arc::clone(&repaints);
        repaint_ctx.set_request_repaint_callback(move |_| {
            repaints_cb.fetch_add(1, Ordering::Relaxed);
        });
        let drop_shared = Arc::clone(&shared);
        let mut drops_left = 2u8;
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: true,
            cold_delay: Duration::ZERO,
            stage1_delay: Duration::from_millis(150),
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (40.0, 46.0, 200.0, 68.0) },
                OcrLine { text: "CURSED".into(), bounds: (40.0, 120.0, 160.0, 142.0) },
            ]],
            stage2_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 120.0, 30.0) },
                OcrLine { text: "HEX: UNDYING".into(), bounds: (10.0, 34.0, 180.0, 56.0) },
            ]],
            on_ensure_ready: None,
            on_stage1: Some(Box::new(move || {
                if drops_left > 0 {
                    drops_left -= 1;
                    drop_shared.write_or_recover().dbd_foreground = false;
                }
            })),
            on_stage2: None,
        };

        // Two consecutive mid-Stage-1 focus drops: neither runs Stage 2, touches Hex state,
        // requests repaint, stamps `last_notice_read`/`last_notice_sig`, or increments `stale_ocr_retries`!
        for step in 0..2u64 {
            shared.write_or_recover().dbd_foreground = true;
            clock.set(clock.get() + Duration::from_millis(50));
            let f = make_strip_with_cursed(false, Some(0), true, clock.get());
            let c = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &repaint_ctx, || c.get(),
            );
            assert_eq!(ocr.stage1_calls, (step + 1) as usize);
            assert_eq!(ocr.stage2_calls, 0, "mid-Stage-1 focus drop must skip Stage 2 completely");
            assert_eq!(repaints.load(Ordering::Relaxed), 0, "mid-Stage-1 focus drop must not request UI repaint");
            assert!(!shared.read_or_recover().hex.is_active(), "mid-Stage-1 focus drop must leave Hex state untouched");
        }

        // Next in-focus frame (same static toast, <250ms later) immediately runs Stage 1 + Stage 2!
        shared.write_or_recover().dbd_foreground = true;
        clock.set(clock.get() + Duration::from_millis(50));
        let f_ok = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c_ok = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_ok, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &repaint_ctx, || c_ok.get(),
        );
        assert_eq!(ocr.stage1_calls, 3, "unstamped sig/read must allow immediate Stage 1 on next in-focus frame");
        assert_eq!(ocr.stage2_calls, 1);
        assert!(repaints.load(Ordering::Relaxed) >= 1);
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "Undying".to_string()]
        );
    }

    // 4b. Out-of-scope (`!dbd_foreground`) mid-Stage-2 stops remaining crops, keeps Stage 1's
    //     `overlays_dirty = true`, calls `request_ui_repaint_if_visible`, and leaves sig/read
    //     unstamped so the next in-focus frame finishes Stage 2!
    {
        let shared = runtime();
        {
            let mut rt = shared.write_or_recover();
            rt.dbd_foreground = true;
            rt.overlays_dirty = false;
        }
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let repaints = Arc::new(AtomicUsize::new(0));
        let repaint_ctx = egui::Context::default();
        let repaints_cb = Arc::clone(&repaints);
        repaint_ctx.set_request_repaint_callback(move |_| {
            repaints_cb.fetch_add(1, Ordering::Relaxed);
        });
        let drop_shared = Arc::clone(&shared);
        let mut drop_once = true;
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: true,
            cold_delay: Duration::ZERO,
            stage1_delay: Duration::from_millis(100),
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (40.0, 46.0, 200.0, 68.0) },
                OcrLine { text: "CURSED".into(), bounds: (40.0, 120.0, 160.0, 142.0) },
                OcrLine { text: "CURSED".into(), bounds: (40.0, 220.0, 160.0, 242.0) },
            ]],
            stage2_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 120.0, 30.0) },
                OcrLine { text: "HEX: UNDYING".into(), bounds: (10.0, 34.0, 180.0, 56.0) },
            ]],
            on_ensure_ready: None,
            on_stage1: None,
            on_stage2: Some(Box::new(move || {
                if drop_once {
                    drop_once = false;
                    drop_shared.write_or_recover().dbd_foreground = false;
                }
            })),
        };

        let f1 = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &repaint_ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        assert_eq!(ocr.stage2_calls, 1, "mid-Stage-2 focus drop must stop before running 2nd fallback crop");
        assert!(
            repaints.load(Ordering::Relaxed) >= 1,
            "mid-Stage-2 abort after Stage 1 apply must still notify UI repaint"
        );
        {
            let rt = shared.read_or_recover();
            assert!(rt.overlays_dirty, "Stage 1 apply must mark overlays_dirty even if Stage 2 aborts early");
            assert_eq!(
                rt.hex.names_snapshot(),
                vec!["Погибель (Ruin)".to_string()],
                "Stage 2 crop whose focus dropped in flight must not be merged"
            );
        }

        // Next in-focus frame (<250ms later, same static toast) immediately runs and resolves Undying!
        shared.write_or_recover().dbd_foreground = true;
        clock.set(clock.get() + Duration::from_millis(50));
        let f2 = make_strip_with_cursed(false, Some(0), true, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &repaint_ctx, || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "mid-Stage-2 abort must not stamp sig/read");
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "Undying".to_string()]
        );
    }

    // 4c. Fast cold-start `ensure_ready()` (<=1800ms) losing focus MUST skip Stage 1 AND preserve
    //     `rising_edge` (unlatched `prev_visible`) so the next in-focus frame still runs full
    //     `mask_only=false` OCR even when `has_toast_text` is false (e.g. washed-out snow toast)!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let drop_cold = Arc::clone(&shared);
        let drop_s1 = Arc::clone(&shared);
        let mut drop_s1_once = true;
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: false,
            cold_delay: Duration::from_millis(300),
            stage1_delay: Duration::from_millis(100),
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (40.0, 46.0, 200.0, 68.0) },
            ]],
            stage2_pages: Vec::new(),
            on_ensure_ready: Some(Box::new(move || {
                drop_cold.write_or_recover().dbd_foreground = false;
            })),
            on_stage1: Some(Box::new(move || {
                if drop_s1_once {
                    drop_s1_once = false;
                    drop_s1.write_or_recover().dbd_foreground = false;
                }
            })),
            on_stage2: None,
        };

        // Frame 1: rising edge of Cursed icon (no prefiltered toast text), focus drops during <=1800ms cold start.
        let f1 = make_strip_with_cursed(true, None, false, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 0, "cold-start focus drop (<=1800ms) must not invoke Stage 1");

        // Frame 2: focus returns -> `rising_edge` MUST still fire Stage 1; focus drops mid-Stage-1.
        shared.write_or_recover().dbd_foreground = true;
        clock.set(clock.get() + Duration::from_millis(50));
        let f2 = make_strip_with_cursed(true, None, false, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "rising_edge must survive cold-start abort");
        assert!(!shared.read_or_recover().hex.is_active());

        // Frame 3: focus returns again -> `rising_edge` MUST STILL fire Stage 1 with mask_only=false and resolve Ruin!
        shared.write_or_recover().dbd_foreground = true;
        clock.set(clock.get() + Duration::from_millis(50));
        let f3 = make_strip_with_cursed(true, None, false, clock.get());
        let c3 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f3, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c3.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "rising_edge must survive mid-Stage-1 focus drop");
        assert_eq!(ocr.stage1_mask_only.last().copied(), Some(false));
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string()]
        );
    }
}
