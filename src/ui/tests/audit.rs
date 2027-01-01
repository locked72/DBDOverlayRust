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
            match_gen: 0,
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
        from_intro: true,
        match_gen: 0,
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
            let past_hud = Instant::now() - Duration::from_secs(60);
            let mut rt = shared.write_or_recover();
            rt.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, past_hud);
            assert!(rt.hex.observe_positioned(past_hud, HexSignal::Present, Some(&ruin_page)));
        }
        tracker.tick(&shared, &ctx);
        assert!(wait(|| guest
            .poll_inbound()
            .into_iter()
            .any(|ev| matches!(ev, SwfInboundEvent::Hex { data, .. } if data.active))));
        // Simulate missed endgame: HUD went absent 10s ago (no confirmed Lobby!), Match 2 starts and Bob sends Map!
        {
            let mut rt = shared.write_or_recover();
            rt.match_state
                .observe_hud(None, false, Instant::now() - Duration::from_secs(10));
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
            match_gen: 0,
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

    // 6. SWF Economy Mode personal Hex detection: when a remote full scanner is active,
    //    pure-white score toasts run 0 OCR calls, while a personal Hex shown ONLY on this
    //    Economy Mode player's screen (icon rising edge or crimson toast, including a stacked
    //    2nd personal Hex) STILL runs OCR and resolves locally so SWF broadcasts it!
    {
        let host = runtime();
        let guest = runtime();
        {
            let mut h = host.write_or_recover();
            h.cfg.swf_economy_mode = false;
            h.cfg.swf_sync_hex = true;
            h.cfg.pablo_hex_tracker = true;
            h.swf.set_local_presence(true, true, true);
        }
        let invite = host
            .write_or_recover()
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("ECOHEX".into()))
            .unwrap();
        {
            let mut g = guest.write_or_recover();
            g.dbd_foreground = true;
            g.cfg.swf_economy_mode = true;
            g.cfg.swf_sync_hex = true;
            g.cfg.pablo_hex_tracker = true;
            g.swf.set_local_presence(false, false, true);
            g.swf.join_auto(&invite, "", "BobEco".into()).unwrap();
        }
        let wait_start = Instant::now();
        while wait_start.elapsed() < Duration::from_secs(3) {
            if guest.read_or_recover().swf.has_remote_hex_scanner() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            guest.read_or_recover().swf.has_remote_hex_scanner(),
            "Economy Mode guest must observe Alice's remote hex scanner"
        );

        let rev = {
            let g = guest.read_or_recover();
            (g.match_state.epoch, g.vision_revision, g.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            ready: true,
            cold_delay: Duration::from_millis(0),
            stage1_delay: Duration::from_millis(10),
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_mask_only: Vec::new(),
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: PLAYTHING".into(), bounds: (40.0, 46.0, 220.0, 68.0) },
            ]],
            stage2_pages: Vec::new(),
            on_ensure_ready: None,
            on_stage1: None,
            on_stage2: None,
        };

        // Step A: Pure-white Bloodpoint toast with NO local Cursed icon and NO crimson accent -> 0 OCR calls!
        let f_white = make_strip_with_cursed(false, Some(0), false, clock.get());
        let c0 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_white, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c0.get(),
        );
        assert_eq!(ocr.stage1_calls, 0, "Economy Mode must run 0 OCR on idle pure-white score toasts");

        // Step B: Personal Hex (Plaything) hits ONLY Economy Mode Bob -> icon + crimson toast -> OCR runs & resolves!
        clock.set(clock.get() + Duration::from_millis(600));
        let f_personal = make_strip_with_cursed(true, Some(10), true, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_personal, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "Economy Mode must immediately OCR personal Hex on local screen");
        assert!(guest.read_or_recover().hex.is_locally_active());
        assert_eq!(
            guest.read_or_recover().hex.names_snapshot(),
            vec!["Plaything".to_string()]
        );

        // Step C: Pure-white score toast while Plaything is already named -> STILL 0 extra OCR calls in Economy Mode!
        clock.set(clock.get() + Duration::from_millis(2000));
        let f_white_named = make_strip_with_cursed(true, Some(40), false, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_white_named, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "Economy Mode must skip pure-white toasts while local Hex is already named");

        // Step D: Stacked 2nd personal Hex (Third Seal) crimson toast -> triggers OCR and adds Third Seal!
        clock.set(clock.get() + Duration::from_millis(300));
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
            OcrLine { text: "HEX: THE THIRD SEAL".into(), bounds: (40.0, 46.0, 240.0, 68.0) },
        ]];
        let f_second = make_strip_with_cursed(true, Some(64), true, clock.get());
        let c3 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_second, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c3.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "Economy Mode must OCR stacked crimson Hex reveal toast");
        assert_eq!(
            guest.read_or_recover().hex.names_snapshot(),
            vec!["Plaything".to_string(), "The Third Seal".to_string()]
        );

        // Step E: Economy Mode pending-icon confirmation (Frame 1 rising edge catches icon before
        // toast finishes fading in -> Frame 2 has rising_edge=false & !has_crimson_accent, yet
        // `has_pending_local_icon()` MUST keep OCR enabled so Frame 2 resolves Plaything!)
        guest.write_or_recover().hex.clear();
        state = HexWorkerState::default();
        ocr.stage1_calls = 0;
        ocr.stage1_pages = Vec::new();
        clock.set(clock.get() + Duration::from_secs(3));
        let f_pending_1 = make_strip_with_cursed(true, Some(14), false, clock.get());
        let c4 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_pending_1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c4.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        assert!(
            guest.read_or_recover().hex.has_pending_local_icon()
                && !guest.read_or_recover().hex.is_locally_active(),
            "Frame 1 without resolved name must enter pending-icon state"
        );
        clock.set(clock.get() + Duration::from_millis(260));
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
            OcrLine { text: "HEX: PLAYTHING".into(), bounds: (40.0, 46.0, 220.0, 68.0) },
        ]];
        let f_pending_2 = make_strip_with_cursed(true, Some(30), false, clock.get());
        let c5 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_pending_2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &guest, &ctx, || c5.get(),
        );
        assert_eq!(ocr.stage1_calls, 2, "Economy Mode must OCR Frame 2 within ~260ms while local Cursed icon is pending confirmation");
        assert_eq!(
            ocr.stage1_mask_only.last().copied(),
            Some(false),
            "Pending-icon Frame 2 must keep Pass 2 raw BGRA OCR enabled (mask_only=false)"
        );
        assert_eq!(
            guest.read_or_recover().hex.names_snapshot(),
            vec!["Plaything".to_string()]
        );

        guest.write_or_recover().swf.leave();
        host.write_or_recover().swf.leave();
    }
}

#[test]
fn swf_end_to_end_late_load_lobby_replay_mid_match_enable_unavailable_map_and_diag_log() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchPhase};
    use crate::swf::SwfDiagDir;
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let t0 = Instant::now();
    let hex_pages = |texts: &[&str]| -> Vec<Vec<OcrLine>> {
        let mut lines = vec![OcrLine {
            text: "CURSED".into(),
            bounds: (40.0, 20.0, 160.0, 40.0),
        }];
        for (i, &t) in texts.iter().enumerate() {
            let y = 44.0 + i as f32 * 26.0;
            lines.push(OcrLine {
                text: t.into(),
                bounds: (40.0, y, 240.0, y + 20.0),
            });
        }
        vec![lines]
    };

    let make_peer = |nick: &str, host_code: Option<&str>, connect_to: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_sync_chase = true;
        cfg.map.enabled = true;
        cfg.map_creator = "Hens333".into();
        cfg.map_auto_show_on_detect = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect_to {
            rt.swf
                .join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };

    let alice = make_peer("Alice", Some("LATE01"), None);
    assert!(wait(|| alice.read_or_recover().swf.is_connected()));
    let snap_a = alice.read_or_recover().swf.snapshot();
    let bob = make_peer("Bob", None, Some((snap_a.host_port, snap_a.room_code.clone())));
    assert!(wait(|| {
        bob.read_or_recover().swf.is_connected()
            && alice.read_or_recover().swf.snapshot().members.len() == 2
            && bob.read_or_recover().swf.snapshot().members.len() == 2
    }));

    let mut tr_a = SwfSyncTracker::default();
    let mut tr_b = SwfSyncTracker::default();

    // 1. Exact user-reported bug: Alice spawns into match first and detects Ruin + Undying while
    //    Bob is still in confirmed Lobby (loading screen / camera pan).
    alice
        .write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    bob.write_or_recover()
        .match_state
        .enter_lobby(t0, LobbyReason::EndgameOcr, false);
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);

    {
        let pages = hex_pages(&["HEX: RUIN", "HEX: UNDYING"]);
        let mut rt = alice.write_or_recover();
        assert!(rt.hex.observe_positioned(t0, HexSignal::Present, Some(&pages)));
    }
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| bob.read_or_recover().swf.snapshot().rx_count > 0));
    tr_b.tick(&bob, &ctx);

    // While still in Lobby, Bob's overlay stays clean AND the Hex is buffered!
    {
        let rt_b = bob.read_or_recover();
        assert!(!rt_b.hex.is_active(), "Hex must NOT flash in Lobby before Bob enters match");
        assert!(
            rt_b.swf.diag_summary().rx_buffered >= 1,
            "Live Hex received in Lobby must be recorded as buffered"
        );
    }

    // Even if Bob transitions Lobby -> Unknown (e.g. Map Intro) -> InMatch, buffered Hex MUST replay!
    bob.write_or_recover().match_state.phase = MatchPhase::Unknown;
    tr_b.tick(&bob, &ctx);
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t0 + Duration::from_secs(2),
    );
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        assert!(
            rt_b.hex.is_active(),
            "Buffered Hex must immediately appear when Bob enters InMatch (even via Lobby -> Unknown -> InMatch)"
        );
        let names = rt_b.hex.names_snapshot();
        assert!(names.iter().any(|n| n.contains("Ruin")), "missing Ruin in {names:?}");
        assert!(names.iter().any(|n| n.contains("Undying")), "missing Undying in {names:?}");
        assert!(
            !rt_b.swf.last_event_note.is_empty(),
            "last_event_note must display replayed Hex sync event"
        );
    }

    // 2. If Alice detects a fresh Hex while Bob is in Lobby and then returns to Lobby (releasing
    //    her Hex) before Bob loads into Match 2, Bob must NOT replay a stale Hex in Match 2!
    let t1 = t0 + Duration::from_secs(10);
    bob.write_or_recover()
        .enter_lobby_and_cleanup(t1, LobbyReason::EndgameOcr, "Lobby");
    tr_b.tick(&bob, &ctx);
    let rx_before_devour = bob.read_or_recover().swf.snapshot().rx_count;
    {
        let pages = hex_pages(&["HEX: DEVOUR HOPE"]);
        let mut rt_a = alice.write_or_recover();
        assert!(rt_a.hex.observe_positioned(t1, HexSignal::Present, Some(&pages)));
    }
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| bob.read_or_recover().swf.snapshot().rx_count > rx_before_devour));
    tr_b.tick(&bob, &ctx); // Bob buffers Devour Hope while in Lobby!
    let rx_before_release = bob.read_or_recover().swf.snapshot().rx_count;
    alice.write_or_recover().enter_lobby_and_cleanup(
        t1 + Duration::from_secs(1),
        LobbyReason::EndgameOcr,
        "Lobby",
    );
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| bob.read_or_recover().swf.snapshot().rx_count > rx_before_release));
    tr_b.tick(&bob, &ctx); // Bob processes active=false and clears buffered Devour Hope!
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t1 + Duration::from_secs(2),
    );
    tr_b.tick(&bob, &ctx);
    assert!(
        !bob.read_or_recover().hex.is_active(),
        "Cleared Lobby Hex must NEVER leak into Match 2"
    );

    // 3. Mid-match enabling `pablo_hex_tracker` (`false -> true`) triggers SyncReq and pulls
    //    Alice's live Plaything automatically!
    let t2 = t1 + Duration::from_secs(10);
    alice
        .write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t2);
    bob.write_or_recover().cfg.pablo_hex_tracker = false;
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);

    {
        let pages = hex_pages(&["HEX: PLAYTHING"]);
        let mut rt_a = alice.write_or_recover();
        assert!(rt_a.hex.observe_positioned(t2, HexSignal::Present, Some(&pages)));
    }
    let rx_b_before = bob.read_or_recover().swf.snapshot().rx_count;
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| bob.read_or_recover().swf.snapshot().rx_count > rx_b_before));
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        assert!(!rt_b.hex.is_active());
        assert!(rt_b.swf.diag_summary().rx_filtered >= 1);
        let diag = rt_b.swf.diagnostics();
        assert!(
            diag.events.iter().any(|e| {
                e.dir == SwfDiagDir::Skip && e.detail.contains("Hex overlay OFF in Pablo")
            }),
            "Diagnostic log must explain why incoming Hex was skipped: {:?}",
            diag.events
        );
    }

    // Bob enables Hex overlay mid-match -> SyncReq -> Alice replies -> Bob receives Plaything!
    // Wait past SYNC_REQ_SEND_COOLDOWN (3s) so Bob's toggle_enabled SyncReq is not debounced.
    std::thread::sleep(Duration::from_millis(3100));
    bob.write_or_recover().cfg.pablo_hex_tracker = true;
    tr_b.tick(&bob, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_b.tick(&bob, &ctx);
            bob.read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Plaything"))
        }),
        "Enabling pablo_hex_tracker mid-match must send SyncReq and pull Alice's live Plaything"
    );

    // 4. Late-joining Carol (Unknown -> InMatch) STILL gets Alice's live Hex via SyncReq even if
    //    Alice's host snapshot was cleared right before Carol joined!
    alice.read_or_recover().swf.clear_local_snapshot();
    std::thread::sleep(Duration::from_millis(80));
    let carol = make_peer("Carol", None, Some((snap_a.host_port, snap_a.room_code.clone())));
    assert!(wait(|| carol.read_or_recover().swf.is_connected()));
    let mut tr_c = SwfSyncTracker::default();
    tr_c.tick(&carol, &ctx); // Unknown phase
    std::thread::sleep(Duration::from_millis(2100)); // clear Alice's 2s SyncReq reply cooldown
    carol.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        Instant::now(),
    );
    tr_c.tick(&carol, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_c.tick(&carol, &ctx);
            carol
                .read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Plaything"))
        }),
        "Unknown -> InMatch transition must send SyncReq('entered_match') and rescue live Hex"
    );

    // 5. `can_scan_map` requires `dbd_running == true`; unavailable map & hidden confirmed match
    //    map still publish to teammates!
    alice.write_or_recover().dbd_running = false;
    tr_a.tick(&alice, &ctx);
    assert!(
        !alice.read_or_recover().swf.local_capabilities().0,
        "can_scan_map must be false when DBD is not running"
    );
    alice.write_or_recover().dbd_running = true;
    tr_a.tick(&alice, &ctx);
    assert!(alice.read_or_recover().swf.local_capabilities().0);

    {
        let mut rt_a = alice.write_or_recover();
        rt_a.cfg.map_hidden = true;
        rt_a.match_state.map_read_for_match = true;
        rt_a.map_from_startup = false;
        rt_a.show_map_unavailable("NoSuchMapUnavailable");
    }
    let rx_b_map = bob.read_or_recover().swf.snapshot().rx_count;
    tr_a.tick(&alice, &ctx);
    assert!(
        wait(|| bob.read_or_recover().swf.snapshot().rx_count > rx_b_map),
        "Unavailable map must publish even when sender's map overlay is hidden"
    );
    tr_b.tick(&bob, &ctx);
    assert_eq!(
        bob.read_or_recover().unavailable_map_name.as_deref(),
        Some("NoSuchMapUnavailable"),
        "Bob must receive Alice's unavailable map name"
    );
    assert!(
        bob.read_or_recover().swf.last_event_note.contains("NoSuchMapUnavailable"),
        "Bob last_event_note must display unavailable map name: got {:?}",
        bob.read_or_recover().swf.last_event_note
    );

    // 6. Privacy-safe DiagLog::record_swf: writes nothing when disabled, writes ASCII metrics when enabled.
    let tmp = std::env::temp_dir().join(format!(
        "dbd_swf_diag_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let log_path = tmp.join("recognition_diag.log");
    {
        let mut dlog = crate::diag_log::DiagLog::with_path_and_limit(log_path.clone(), 16 * 1024);
        dlog.record_swf(false, 1, "rx", "hex", "applied", 2);
        assert!(
            !log_path.exists(),
            "DiagLog::record_swf must not create log file when diag_log_enabled == false"
        );
        dlog.record_swf(true, 1, "rx", "hex", "applied", 2);
        let text = std::fs::read_to_string(&log_path).expect("read diag log");
        assert!(text.is_ascii(), "SWF diag log must be pure ASCII");
        assert!(text.contains("SWF dir=rx kind=hex count=2 outcome=applied"));
    }
    let _ = std::fs::remove_dir_all(&tmp);

    carol.write_or_recover().swf.leave();
    bob.write_or_recover().swf.leave();
    alice.write_or_recover().swf.leave();
}

#[test]
fn swf_review_reconnect_after_reconnecting_per_peer_reply_burst_toggle_and_cloud_hex_before_hello() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchPhase};
    use crate::swf::{SwfConnState, SwfDiagDir};
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let t0 = Instant::now();
    let hex_pages = |name: &str| -> Vec<Vec<OcrLine>> {
        vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 40.0) },
            OcrLine { text: name.into(), bounds: (40.0, 44.0, 240.0, 64.0) },
        ]]
    };

    let make_peer = |nick: &str, host_code: Option<&str>, connect_to: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_sync_chase = true;
        cfg.map.enabled = true;
        cfg.map_creator = "Hens333".into();
        cfg.map_auto_show_on_detect = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect_to {
            rt.swf
                .join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };

    let alice = make_peer("Alice", Some("REV001"), None);
    assert!(wait(|| alice.read_or_recover().swf.is_connected()));
    let snap_a = alice.read_or_recover().swf.snapshot();
    let port = snap_a.host_port;
    let code = snap_a.room_code.clone();

    let bob = make_peer("Bob", None, Some((port, code.clone())));
    let carol = make_peer("Carol", None, Some((port, code.clone())));
    let dave = make_peer("Dave", None, Some((port, code.clone())));
    assert!(wait(|| {
        bob.read_or_recover().swf.is_connected()
            && carol.read_or_recover().swf.is_connected()
            && dave.read_or_recover().swf.is_connected()
            && alice.read_or_recover().swf.snapshot().members.len() == 4
    }));

    let mut tr_a = SwfSyncTracker::default();
    let mut tr_b = SwfSyncTracker::default();
    let mut tr_c = SwfSyncTracker::default();
    let mut tr_d = SwfSyncTracker::default();

    // 1. Per-peer SyncReq reply cooldown (4-player SWF):
    //    Alice is in-match with Ruin, host snapshot cleared; Carol & Dave request sync 100ms apart
    //    (well under 2s!). Alice MUST reply to BOTH Carol AND Dave without starving Dave!
    alice
        .write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    bob.write_or_recover().cfg.pablo_hex_tracker = false;
    carol.write_or_recover().cfg.pablo_hex_tracker = false;
    dave.write_or_recover().cfg.pablo_hex_tracker = false;
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);
    tr_c.tick(&carol, &ctx);
    tr_d.tick(&dave, &ctx);

    {
        let pages = hex_pages("HEX: RUIN");
        let mut rt = alice.write_or_recover();
        assert!(rt.hex.observe_positioned(t0, HexSignal::Present, Some(&pages)));
    }
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| carol.read_or_recover().swf.snapshot().rx_count > 0));
    tr_b.tick(&bob, &ctx);
    tr_c.tick(&carol, &ctx);
    tr_d.tick(&dave, &ctx);
    // Wipe Alice's host snapshot so ONLY Alice's live SyncReq reply can deliver Ruin!
    alice.read_or_recover().swf.clear_local_snapshot();
    std::thread::sleep(Duration::from_millis(80));

    // Carol enables Hex overlay -> sends SyncReq -> Alice replies!
    carol.write_or_recover().cfg.pablo_hex_tracker = true;
    tr_c.tick(&carol, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_c.tick(&carol, &ctx);
            carol
                .read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Ruin"))
        }),
        "Carol must receive Alice's Ruin via SyncReq"
    );
    // Only 80ms later (< 2s cooldown!), wipe host snapshot again and let Dave enable Hex overlay!
    alice.read_or_recover().swf.clear_local_snapshot();
    std::thread::sleep(Duration::from_millis(80));
    dave.write_or_recover().cfg.pablo_hex_tracker = true;
    tr_d.tick(&dave, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_d.tick(&dave, &ctx);
            dave.read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Ruin"))
        }),
        "Per-peer reply cooldown must NOT starve Dave when Carol requested sync < 2s earlier"
    );

    // 2. Distinct-reason burst floor (`entered_match` -> 350ms later `toggle_enabled`):
    //    Bob enters match with Hex OFF (`entered_match` SyncReq), then enables Hex 350ms later
    //    (NOT waiting 3.1s!) -> Bob MUST send `toggle_enabled` SyncReq and receive Ruin!
    alice.read_or_recover().swf.clear_local_snapshot();
    std::thread::sleep(Duration::from_millis(80));
    bob.write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    tr_b.tick(&bob, &ctx); // sends SyncReq("entered_match") while Hex is OFF
    std::thread::sleep(Duration::from_millis(350));
    bob.write_or_recover().cfg.pablo_hex_tracker = true;
    tr_b.tick(&bob, &ctx); // MUST send SyncReq("toggle_enabled") without 3s cooldown block!
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_b.tick(&bob, &ctx);
            bob.read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Ruin"))
        }),
        "Enabling pablo_hex_tracker 350ms after entered_match must NOT be dropped by 3s cooldown"
    );

    // 3. Cloud Hex-before-Hello + MembersChanged race in Lobby MUST NOT wipe buffered Hex!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.enter_lobby_and_cleanup(t0 + Duration::from_secs(5), LobbyReason::EndgameOcr, "Lobby");
        rt_b.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "unseen-cloud-peer".into(),
            from_nick: "CloudMate".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Plaything".into()],
                sent_ms: 9000,
            match_gen: 0,
            },
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::MembersChanged);
    }
    tr_b.tick(&bob, &ctx);
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t0 + Duration::from_secs(6),
    );
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover()
            .hex
            .names_snapshot()
            .iter()
            .any(|n| n.contains("Plaything")),
        "Buffered Hex arriving before peer's Hello must survive MembersChanged and replay on InMatch"
    );

    // 4. `local_cleanse` while in `HudAbsent` MUST still release remote Hex (not stay stuck!),
    //    AND missed-endgame `apply_inbound_map` with `map_read_for_match == true` + `HudAbsent >= 6s`
    //    MUST clear Match 1's stale Hex!
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(2),
            last_hud_entered_at: Instant::now() - Duration::from_secs(30),
        };
        rt_a.hex.clear();
    }
    let rx_c_before = carol.read_or_recover().swf.snapshot().rx_count;
    tr_a.tick(&alice, &ctx);
    assert!(
        wait(|| carol.read_or_recover().swf.snapshot().rx_count > rx_c_before),
        "Clearing local Hex in HudAbsent must publish active=false to teammates"
    );
    tr_c.tick(&carol, &ctx);
    assert!(
        !carol.read_or_recover().hex.is_active(),
        "Carol must clear Alice's Hex after Alice cleared it in HudAbsent"
    );

    // Missed-endgame Match 2 Map arrival while Carol is in HudAbsent >= 6s with map_read_for_match=true:
    {
        let mut rt_c = carol.write_or_recover();
        rt_c.match_state.map_read_for_match = true;
        rt_c.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: Instant::now() - Duration::from_secs(90),
        };
        assert!(rt_c.hex.apply_remote_hex_state_from("stale-m1", true, &["Ruin".into()]));
    }
    let map_wire = audit_select_map(&alice, "Nostromo Wreckage");
    let rx_c_map = carol.read_or_recover().swf.snapshot().rx_count;
    alice.read_or_recover().swf.publish_map(map_wire);
    assert!(wait(|| carol.read_or_recover().swf.snapshot().rx_count > rx_c_map));
    tr_c.tick(&carol, &ctx);
    assert!(
        !carol.read_or_recover().hex.is_active(),
        "Missed-endgame Match 2 Map arrival after >=6s HudAbsent must wipe Match 1 stale Hex even when map_read_for_match was true"
    );

    // 5. Real reconnect AFTER ticking in `SwfConnState::Reconnecting` (which resets `was_connected`!)
    //    while in `MatchPhase::HudAbsent` MUST detect `conn_gen > 1` and send `SyncReq("reconnect")`!
    carol.write_or_recover().swf.leave();
    dave.write_or_recover().swf.leave();
    bob.write_or_recover().match_state.phase = MatchPhase::HudAbsent {
        absent_since: Instant::now() - Duration::from_secs(1),
        last_hud_entered_at: Instant::now() - Duration::from_secs(10),
    };
    let req_before_drop = bob.read_or_recover().swf.diag_summary().sync_req_sent;
    // Drop Alice's DirectHost -> wait until Bob enters `Reconnecting` AND tick `tr_b` while disconnected!
    alice.write_or_recover().swf.leave();
    assert!(wait_for(Duration::from_secs(4), || {
        bob.read_or_recover().swf.snapshot().state == SwfConnState::Reconnecting
    }));
    tr_b.tick(&bob, &ctx); // Resets `was_connected = false` during Reconnecting!

    // Restart Alice on the exact same port with an active local Hex (no snapshot yet).
    let alice2 = make_peer("Alice", None, None);
    alice2
        .write_or_recover()
        .swf
        .start_direct_host("127.0.0.1", "127.0.0.1", port, "Alice".into(), Some(code.clone()))
        .unwrap();
    alice2
        .write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
    let mut tr_a2 = SwfSyncTracker::default();
    tr_a2.tick(&alice2, &ctx);
    {
        let pages = hex_pages("HEX: UNDYING");
        let mut rt = alice2.write_or_recover();
        assert!(rt.hex.observe_positioned(Instant::now(), HexSignal::Present, Some(&pages)));
    }

    assert!(
        wait_for(Duration::from_secs(6), || {
            bob.read_or_recover().swf.is_connected()
                && bob.read_or_recover().swf.connection_gen() >= 2
        }),
        "Bob must reconnect to restarted DirectHost with conn_gen >= 2"
    );
    tr_b.tick(&bob, &ctx);
    let bob_diag = bob.read_or_recover().swf.diagnostics();
    assert!(
        bob_diag.summary.sync_req_sent > req_before_drop
            && bob_diag
                .events
                .iter()
                .any(|e| e.dir == SwfDiagDir::Tx && e.detail.contains("SyncReq (reconnect)")),
        "Reconnecting after Reconnecting state in HudAbsent must still send SyncReq(reconnect)! diag={:?}",
        bob_diag.events
    );
    assert!(
        wait(|| {
            tr_a2.tick(&alice2, &ctx);
            tr_b.tick(&bob, &ctx);
            bob.read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Undying"))
        }),
        "Bob must recover Alice's live Undying after Reconnecting -> Connected in HudAbsent"
    );

    bob.write_or_recover().swf.leave();
    alice2.write_or_recover().swf.leave();
}

#[test]
fn swf_r2_sync_races_host_early_death_map_intro_perks_retry_and_economy_hud_warmup() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchPhase};
    use crate::swf::{SwfConnState, SwfHexWire, SwfInboundEvent, SwfMapWire, SwfPerkRowWire, SwfPerksWire};
    use crate::teammate_perks::analyze_tab_for_overlay;
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let t0 = Instant::now();
    let hex_pages = |name: &str| -> Vec<Vec<OcrLine>> {
        vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 40.0) },
            OcrLine { text: name.into(), bounds: (40.0, 44.0, 240.0, 64.0) },
        ]]
    };

    let make_peer = |nick: &str, host_code: Option<&str>, connect_to: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_sync_chase = true;
        cfg.map.enabled = true;
        cfg.map_creator = "Hens333".into();
        cfg.map_auto_show_on_detect = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        cfg.chase_timer.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect_to {
            rt.swf
                .join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };

    let alice = make_peer("Alice", Some("R2TEST"), None);
    assert!(wait(|| alice.read_or_recover().swf.is_connected()));
    let snap_a = alice.read_or_recover().swf.snapshot();
    let port = snap_a.host_port;
    let code = snap_a.room_code.clone();
    let bob = make_peer("Bob", None, Some((port, code.clone())));
    assert!(wait(|| {
        bob.read_or_recover().swf.is_connected()
            && alice.read_or_recover().swf.snapshot().members.len() == 2
            && bob.read_or_recover().swf.snapshot().members.len() == 2
    }));
    let mut tr_a = SwfSyncTracker::default();
    let mut tr_b = SwfSyncTracker::default();
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);

    // 1. H01: Cleanse-vs-buffer resurrection race on FIRST InMatch tick!
    //    Bob buffers Alice's Ruin while in Lobby, then enters InMatch on the EXACT same tick that
    //    Alice's live `active: false` cleanse arrives -> Step 2 must NOT resurrect Ruin!
    bob.write_or_recover()
        .match_state
        .enter_lobby(t0, LobbyReason::EndgameOcr, false);
    tr_b.tick(&bob, &ctx);
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Hex {
        from_peer_id: "alice-p1".into(),
        from_nick: "Alice".into(),
        data: SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 100,
            match_gen: 0,
        },
        from_snapshot: false,
    });
    tr_b.tick(&bob, &ctx);
    assert!(!bob.read_or_recover().hex.is_active());
    assert!(bob.read_or_recover().swf.diag_summary().rx_buffered >= 1);

    // First InMatch tick + live cleanse arriving BEFORE Step 2 replays deferred_remote_hexes!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.match_state
            .observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(2));
        rt_b.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "alice-p1".into(),
            from_nick: "Alice".into(),
            data: SwfHexWire {
                active: false,
                names: Vec::new(),
                sent_ms: 105,
            match_gen: 0,
            },
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    assert!(
        !bob.read_or_recover().hex.is_active(),
        "H01: live Hex cleanse on first InMatch tick must clear deferred buffer and NEVER resurrect Ruin"
    );

    // 2. H06: Match-boundary clears Match 1 deferred Hex/Perks so they never leak into Match 2,
    //    AND overflow beyond cap (8) evicts oldest entry instead of dropping newest!
    bob.write_or_recover()
        .enter_lobby_and_cleanup(t0 + Duration::from_secs(5), LobbyReason::EndgameOcr, "Lobby");
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "m1-peer".into(),
            from_nick: "Mate".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Devour Hope".into()],
                sent_ms: 200,
            match_gen: 0,
            },
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "m1-peer".into(),
            from_nick: "Mate".into(),
            data: SwfPerksWire {
                rows: vec![SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                    perk_bgs: [[0; 3]; 4],
                    tab_names: vec!["Mate".into()],
                    is_obsession: false,
                }],
                sent_ms: 201,
            },
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx); // buffered in Lobby
    // New match epoch boundary!
    bob.write_or_recover().advance_match();
    tr_b.tick(&bob, &ctx);
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t0 + Duration::from_secs(8),
    );
    tr_b.tick(&bob, &ctx);
    assert!(
        !bob.read_or_recover().hex.is_active() && !bob.read_or_recover().tp.has_match_perks(),
        "H06: Match 1 buffered Hex/Perks must be wiped on match boundary and never leak into Match 2"
    );

    // Cap overflow eviction: 9 distinct peers buffered in Lobby -> 9th peer (newest) survives!
    bob.write_or_recover()
        .enter_lobby_and_cleanup(t0 + Duration::from_secs(10), LobbyReason::EndgameOcr, "Lobby");
    tr_b.tick(&bob, &ctx);
    for i in 0..9u8 {
        let name = if i == 8 { "Plaything" } else { "Ruin" };
        bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: format!("peer-{i}"),
            from_nick: format!("P{i}"),
            data: SwfHexWire {
                active: true,
                names: vec![name.into()],
                sent_ms: 300 + u64::from(i),
            match_gen: 0,
            },
            from_snapshot: false,
        });
        tr_b.tick(&bob, &ctx);
    }
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t0 + Duration::from_secs(12),
    );
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover()
            .hex
            .names_snapshot()
            .iter()
            .any(|n| n.contains("Plaything")),
        "H06: overflow eviction must keep newest buffered Hex instead of silently dropping it"
    );

    // 3. H02: Receiver master overlay OFF updates last_event_note + increments rx_overlay_off,
    //    whereas routine Lobby snapshot skip only increments rx_filtered (NOT rx_overlay_off).
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.ui_lang = UiLang::Ru;
        rt_b.cfg.pablo_hex_tracker = false;
        rt_b.cfg.map.enabled = false;
        rt_b.cfg.tp_enabled = false;
        rt_b.swf.last_event_note.clear();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "a1".into(),
            from_nick: "Alice".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Ruin".into()],
                sent_ms: 400,
            match_gen: 0,
            },
            from_snapshot: false,
        });
    }
    let ov_before = bob.read_or_recover().swf.diag_summary().rx_overlay_off;
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        assert_eq!(rt_b.swf.diag_summary().rx_overlay_off, ov_before + 1);
        assert!(
            rt_b.swf.last_event_note.contains("Alice")
                && rt_b.swf.last_event_note.contains("оверлей Порч выкл."),
            "H02: Hex overlay OFF must explain reason in last_event_note, got {:?}",
            rt_b.swf.last_event_note
        );
    }
    // Same for Map & Perks in EN:
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.ui_lang = UiLang::En;
        rt_b.swf.push_test_inbound(SwfInboundEvent::Map {
            from_nick: "Alice".into(),
            data: SwfMapWire {
                name_en: "Coal Tower".into(),
                name_ru: String::new(),
                realm: "MacMillan Estate".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 401,
                from_intro: false,
        match_gen: 0,
            },
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover()
            .swf
            .last_event_note
            .contains("Map overlay OFF"),
        "H02: Map overlay OFF must explain reason in last_event_note"
    );
    {
        let rt_b = bob.read_or_recover();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "a1".into(),
            from_nick: "Alice".into(),
            data: SwfPerksWire {
                rows: vec![SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                    perk_bgs: [[0; 3]; 4],
                    tab_names: vec![],
                    is_obsession: false,
                }],
                sent_ms: 402,
            },
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover()
            .swf
            .last_event_note
            .contains("Perks overlay OFF"),
        "H02: Perks overlay OFF must explain reason in last_event_note"
    );
    assert_eq!(bob.read_or_recover().swf.diag_summary().rx_overlay_off, ov_before + 3);

    // Routine Lobby snapshot skip must NOT bump rx_overlay_off!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.pablo_hex_tracker = true;
        rt_b.cfg.map.enabled = true;
        rt_b.cfg.tp_enabled = true;
        rt_b.enter_lobby_and_cleanup(t0 + Duration::from_secs(15), LobbyReason::EndgameOcr, "Lobby");
    }
    tr_b.tick(&bob, &ctx);
    let ov_snap_before = bob.read_or_recover().swf.diag_summary().rx_overlay_off;
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Hex {
        from_peer_id: "a1".into(),
        from_nick: "Alice".into(),
        data: SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 403,
            match_gen: 0,
        },
        from_snapshot: true,
    });
    tr_b.tick(&bob, &ctx);
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().rx_overlay_off,
        ov_snap_before,
        "Routine Lobby snapshot skip must NOT increment actionable rx_overlay_off"
    );

    // 4. H03 (DirectHost): Host Alice dies early and enters Lobby while Bob is still in-match
    //    with Plaything -> Host's room snapshot MUST preserve Map + Bob's Plaything for late Carol!
    let t2 = t0 + Duration::from_secs(20);
    alice
        .write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t2);
    bob.write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, t2);
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);
    let _ = audit_select_map(&alice, "Nostromo Wreckage");
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.map_read_for_match = true;
        rt_a.map_from_intro = true;
        assert!(rt_a.hex.observe_positioned(t2, HexSignal::Present, Some(&hex_pages("HEX: RUIN"))));
    }
    {
        let mut rt_b = bob.write_or_recover();
        assert!(rt_b.hex.observe_positioned(t2, HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
    }
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);
    assert!(wait(|| {
        tr_a.tick(&alice, &ctx);
        tr_b.tick(&bob, &ctx);
        alice
            .read_or_recover()
            .hex
            .names_snapshot()
            .iter()
            .any(|n| n.contains("Plaything"))
    }));
    // Host Alice dies early and enters Lobby -> releases ONLY Alice's Ruin, keeping Bob's Plaything + Map!
    alice
        .write_or_recover()
        .enter_lobby_and_cleanup(t2 + Duration::from_secs(2), LobbyReason::EndgameOcr, "Lobby");
    tr_a.tick(&alice, &ctx);
    std::thread::sleep(Duration::from_millis(80));
    let carol = make_peer("Carol", None, Some((port, code.clone())));
    assert!(wait(|| carol.read_or_recover().swf.is_connected()));
    let (mut c_map, mut c_plaything, mut c_ruin) = (false, false, false);
    assert!(
        wait(|| {
            for ev in carol.read_or_recover().swf.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, from_snapshot: true, .. }
                        if data.name_en == "Nostromo Wreckage" => c_map = true,
                    SwfInboundEvent::Hex { data, from_snapshot: true, .. } => {
                        if data.names.iter().any(|n| n.contains("Plaything")) {
                            c_plaything = true;
                        }
                        if data.names.iter().any(|n| n.contains("Ruin")) {
                            c_ruin = true;
                        }
                    }
                    _ => {}
                }
            }
            c_map && c_plaything
        }),
        "H03: Host early death must NOT wipe live teammate Plaything ({c_plaything}) or Map ({c_map})"
    );
    assert!(!c_ruin, "H03: Host early death must release Host's own Ruin");
    carol.write_or_recover().swf.leave();

    // 5. H07: Bounded SyncReq retry (+2.5s and +7s, max 2 retries, cancelled on live sync / Lobby).
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.advance_match();
        rt_b.hex.clear();
    }
    tr_b.tick(&bob, &ctx);
    let sent0 = bob.read_or_recover().swf.diag_summary().sync_req_sent;
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t2 + Duration::from_secs(5),
    );
    tr_b.tick(&bob, &ctx); // initial entered_match SyncReq
    assert_eq!(bob.read_or_recover().swf.diag_summary().sync_req_sent, sent0 + 1);
    tr_b.advance_sync_retry_for_test(Duration::from_millis(2600));
    tr_b.tick(&bob, &ctx); // retry #1
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().sync_req_sent,
        sent0 + 2,
        "H07: 1st bounded SyncReq retry must fire at +2.5s"
    );
    tr_b.advance_sync_retry_for_test(Duration::from_millis(4600));
    tr_b.tick(&bob, &ctx); // retry #2
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().sync_req_sent,
        sent0 + 3,
        "H07: 2nd bounded SyncReq retry must fire at +7.0s"
    );
    tr_b.advance_sync_retry_for_test(Duration::from_secs(10));
    tr_b.tick(&bob, &ctx); // NO 3rd retry!
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().sync_req_sent,
        sent0 + 3,
        "H07: SyncReq retries must be strictly capped at 2"
    );
    // R08: Unmatched Map and Map-only (while Hex/Perks still missing) do NOT cancel retries;
    // satisfying all enabled categories DOES cancel retries cleanly!
    bob.write_or_recover().advance_match();
    tr_b.tick(&bob, &ctx);
    let sent1 = bob.read_or_recover().swf.diag_summary().sync_req_sent;
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        t2 + Duration::from_secs(6),
    );
    tr_b.tick(&bob, &ctx);
    assert_eq!(bob.read_or_recover().swf.diag_summary().sync_req_sent, sent1 + 1);
    // Unmatched Map must NOT cancel retries:
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Map {
        from_nick: "Alice".into(),
        data: SwfMapWire {
            name_en: "Nonexistent Phantom Map XYZ".into(),
            name_ru: String::new(),
            realm: String::new(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 499,
            from_intro: false,
        match_gen: 0,
        },
        from_snapshot: false,
    });
    tr_b.tick(&bob, &ctx);
    tr_b.advance_sync_retry_for_test(Duration::from_millis(2600));
    tr_b.tick(&bob, &ctx);
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().sync_req_sent,
        sent1 + 2,
        "R08: unmatched Map must NOT cancel pending SyncReq retries"
    );
    // Satisfy all enabled categories (Map + Hex + Perks) -> cancels remaining retry!
    {
        let rt_b = bob.read_or_recover();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Map {
            from_nick: "Alice".into(),
            data: SwfMapWire {
                name_en: "Nostromo Wreckage".into(),
                name_ru: String::new(),
                realm: "Dvarka Deepwood".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 500,
                from_intro: false,
        match_gen: 0,
            },
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "live-p".into(),
            from_nick: "Alice".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Ruin".into()],
                sent_ms: 501,
            match_gen: 0,
            },
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "live-p".into(),
            from_nick: "Alice".into(),
            data: SwfPerksWire {
                rows: vec![SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                    perk_bgs: [[0; 3]; 4],
                    tab_names: vec!["Alice".into()],
                    is_obsession: false,
                }],
                sent_ms: 502,
            },
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    tr_b.advance_sync_retry_for_test(Duration::from_secs(5));
    tr_b.tick(&bob, &ctx);
    assert_eq!(
        bob.read_or_recover().swf.diag_summary().sync_req_sent,
        sent1 + 2,
        "R08: receiving all enabled sync categories must cancel remaining SyncReq retries"
    );

    // 6. H11: Map `from_intro` guard + consecutive same-map reset + Lobby `map_auto_hidden` guard + SyncReq dedup.
    {
        let _ = audit_select_map(&bob, "Nostromo Wreckage");
        let mut rt_b = bob.write_or_recover();
        rt_b.hex.clear();
        rt_b.match_state.map_read_for_match = true;
        rt_b.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: Instant::now() - Duration::from_secs(60),
        };
        assert!(rt_b.hex.apply_remote_hex_state_from("m1-hex", true, &["Ruin".into()]));
    }
    // Non-intro Map (e.g. SyncReq reply or manual Lobby pick) MUST NOT wipe active match during 7s Esc pause!
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Map {
        from_nick: "Alice".into(),
        data: SwfMapWire {
            name_en: "Midwich Elementary School".into(),
            name_ru: String::new(),
            realm: "Silent Hill".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 600,
            from_intro: false,
        match_gen: 0,
        },
        from_snapshot: false,
    });
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover().hex.is_active(),
        "H11: non-intro Map (from_intro=false) must NEVER wipe active player's Hex during 7s HudAbsent"
    );
    // Consecutive Match 2 on the EXACT SAME already-loaded map with `from_intro: true` MUST wipe Match 1 Hex!
    {
        let _ = audit_select_map(&bob, "Nostromo Wreckage");
        let mut rt_b = bob.write_or_recover();
        rt_b.match_state.map_read_for_match = true;
        rt_b.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: Instant::now() - Duration::from_secs(60),
        };
    }
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Map {
        from_nick: "Alice".into(),
        data: SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 601,
            from_intro: true,
        match_gen: 0,
        },
        from_snapshot: false,
    });
    tr_b.tick(&bob, &ctx);
    assert!(
        !bob.read_or_recover().hex.is_active(),
        "H11: consecutive same-map intro (same_loaded=true, from_intro=true) must still reset Match 1 Hex"
    );
    // Confirmed Lobby with `map_auto_hidden = true` must NOT unhide on non-intro Map!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby");
        rt_b.cfg.map_hidden = true;
        rt_b.cfg.map_auto_hidden = true;
    }
    tr_b.tick(&bob, &ctx);
    bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Map {
        from_nick: "Alice".into(),
        data: SwfMapWire {
            name_en: "Midwich Elementary School".into(),
            name_ru: String::new(),
            realm: "Silent Hill".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 602,
            from_intro: false,
        match_gen: 0,
        },
        from_snapshot: false,
    });
    tr_b.tick(&bob, &ctx);
    assert!(
        bob.read_or_recover().cfg.map_hidden && bob.read_or_recover().cfg.map_auto_hidden,
        "H11: non-intro Map must not undo map_auto_hidden while in confirmed Lobby"
    );
    // Same-tick SyncReq map reply deduplication: sender with fresh map + SyncRequested in the
    // exact same tick must publish the map ONCE (not twice via SyncReq reply + Step 3!).
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
        rt_a.loaded_map = None;
    }
    tr_a.tick(&alice, &ctx);
    let _ = audit_select_map(&alice, "Midwich Elementary School");
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.map_read_for_match = true;
        rt_a.map_from_intro = true;
        rt_a.swf.push_test_inbound(SwfInboundEvent::SyncRequested {
            from_peer_id: "dedup-req".into(),
        });
    }
    let tx_before_dedup = alice.read_or_recover().swf.snapshot().tx_count;
    tr_a.tick(&alice, &ctx);
    assert!(wait(|| alice.read_or_recover().swf.snapshot().tx_count > tx_before_dedup));
    std::thread::sleep(Duration::from_millis(80));
    let tx_map_count = alice
        .read_or_recover()
        .swf
        .diagnostics()
        .events
        .iter()
        .filter(|e| {
            e.dir == crate::swf::SwfDiagDir::Tx
                && e.kind == "map"
                && e.detail.contains("Midwich Elementary School")
        })
        .count();
    assert_eq!(
        tx_map_count, 1,
        "H11: same-tick SyncReq map reply + Step 3 must publish Midwich exactly once (got {tx_map_count})"
    );

    // 7. Item 11: Economy Mode scanner availability drops after >15s unfocused and restores on focus!
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
        rt_a.dbd_running = true;
        rt_a.dbd_foreground = false;
        rt_a.dbd_unfocused_since = Some(Instant::now() - Duration::from_secs(16));
    }
    tr_a.tick(&alice, &ctx);
    assert_eq!(
        alice.read_or_recover().swf.local_capabilities(),
        (false, false),
        "Item 11: minimizing/unfocusing DBD for >15s must drop scanner capabilities so Economy guests take over"
    );
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.dbd_foreground = true;
        rt_a.dbd_unfocused_since = None;
    }
    tr_a.tick(&alice, &ctx);
    assert_eq!(alice.read_or_recover().swf.local_capabilities(), (true, true));

    // 8. H13 + Economy Mode Guest integration test (REAL pair02 fixture, guest NEVER presses Tab!):
    //    - Multi-sender Lobby buffering replays richest 4-row scan FIRST before a partial 2-row scan.
    //    - Economy Mode guest receives 4 remote rows BEFORE HUD portraits warm up -> shows waiting note,
    //      then HUD portraits warm up -> automatically binds slots 1..=3 & updates note to "Alice → Perks (3/3)"!
    let pair02_img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = pair02_img.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let pair02_frame = crate::capture::Frame::from_bgra(1920, 1080, bgra);
    let analysis = analyze_tab_for_overlay(&pair02_frame, 100);
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.tp.clear();
        rt_a.tp.update_hud_portraits(&pair02_frame, 100, [false; 4]);
        let sum = rt_a.tp.apply_tab_analysis(analysis);
        assert_eq!(sum.assigned_teammates, 3);
        assert_eq!(sum.assigned_perks, 12);
    }
    let (_, full_4_rows) = alice
        .read_or_recover()
        .tp
        .export_swf_perks()
        .expect("Alice exports 4 rows");
    assert_eq!(full_4_rows.rows.len(), 4);
    let partial_2_rows = SwfPerksWire {
        rows: full_4_rows.rows.iter().take(2).cloned().collect(),
        sent_ms: full_4_rows.sent_ms + 10,
    };

    // Configure Bob as Economy Mode guest in Lobby with 0 HUD portraits and RU UI.
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.ui_lang = UiLang::Ru;
        rt_b.cfg.swf_economy_mode = true;
        rt_b.tp.clear();
        rt_b.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby");
    }
    tr_b.tick(&bob, &ctx);
    // Buffer Alice's 4-row scan FIRST, then a partial 2-row scan from Carol SECOND (two senders!).
    {
        let rt_b = bob.read_or_recover();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "alice-id".into(),
            from_nick: "Alice".into(),
            data: full_4_rows.clone(),
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "carol-id".into(),
            from_nick: "Carol".into(),
            data: partial_2_rows,
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    // Bob spawns into match BEFORE HUD portraits warm up!
    bob.write_or_recover().match_state.observe_hud(
        Some(HudObservation::strong_4v1()),
        false,
        Instant::now(),
    );
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        assert_eq!(rt_b.tp.hud_summary().1, 0, "no HUD portraits yet");
        assert!(
            rt_b.swf.last_event_note.contains("Перки (ожидание HUD)"),
            "Economy guest before HUD warmup must show waiting-HUD note, got {:?}",
            rt_b.swf.last_event_note
        );
    }
    // HUD portraits warm up on Economy guest Bob (NEVER pressed Tab!) -> auto-binds slots 1..=3!
    assert!(bob
        .write_or_recover()
        .tp
        .update_hud_portraits(&pair02_frame, 100, [false; 4]));
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        let (perks, mates, hud_slots) = rt_b.tp.hud_summary();
        assert_eq!(hud_slots, 4);
        assert_eq!(mates, 3, "Economy Mode guest must auto-bind all 3 teammates once HUD warms up");
        assert!(perks >= 11, "Economy Mode guest must preserve richest 4-row scan (got {perks} perks)");
        assert_eq!(
            rt_b.swf.last_event_note, "Alice → Perks (3/3)",
            "last_event_note must transition from waiting-HUD to 'Alice → Perks (3/3)'"
        );
    }

    // H13 local merge non-suppression: receiver has 2 local rows, receives 2 disjoint remote rows
    // -> `apply_swf_perks` merges into 4 rows -> Step 3 MUST publish the richer 4-row union instead
    // of suppressing it via `last_pub_perks_sig`!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.swf_economy_mode = false;
        rt_b.tp.clear();
        let first_two = SwfPerksWire {
            rows: full_4_rows.rows.iter().take(2).cloned().collect(),
            sent_ms: 800,
        };
        assert!(rt_b.tp.apply_swf_perks(&first_two, "LocalSeed"));
    }
    tr_b.tick(&bob, &ctx); // publishes initial 2 rows
    std::thread::sleep(Duration::from_millis(60));
    let _ = alice.read_or_recover().swf.poll_inbound();
    {
        let last_two = SwfPerksWire {
            rows: full_4_rows.rows.iter().skip(2).take(2).cloned().collect(),
            sent_ms: 810,
        };
        bob.read_or_recover().swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "mate-p".into(),
            from_nick: "Mate".into(),
            data: last_two,
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    assert!(
        wait(|| {
            alice.read_or_recover().swf.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::Perks { data, .. } if data.rows.len() == 4)
            })
        }),
        "H13: merging disjoint inbound Perks with pre-existing local rows must publish the richer 4-row union"
    );

    // 9. H05: Reconnect clears Hex & Chase that were cleansed/stopped locally while offline!
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.swf_economy_mode = false;
        rt_b.chase_timer.toggle_manual();
        assert!(rt_b.chase_timer.running);
        assert!(rt_b.hex.observe_positioned(Instant::now(), HexSignal::Present, Some(&hex_pages("HEX: UNDYING"))));
    }
    tr_b.tick(&bob, &ctx);
    assert!(wait(|| {
        tr_a.tick(&alice, &ctx);
        alice.read_or_recover().swf.any_in_chase()
            && alice
                .read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Undying"))
    }));
    // Drop host -> Bob enters Reconnecting -> tick while disconnected -> Bob cleanses Hex & stops Chase offline!
    alice.write_or_recover().swf.leave();
    assert!(wait_for(Duration::from_secs(4), || {
        bob.read_or_recover().swf.snapshot().state == SwfConnState::Reconnecting
    }));
    tr_b.tick(&bob, &ctx); // resets was_connected
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.hex.clear();
        rt_b.chase_timer.finish();
        assert!(!rt_b.hex.is_locally_active());
        assert!(!rt_b.chase_timer.running);
    }
    // Restart host on same port; observe that reconnecting Bob explicitly sends Hex(false) + Chase(false)!
    let alice2 = make_peer("Alice", None, None);
    alice2
        .write_or_recover()
        .swf
        .start_direct_host("127.0.0.1", "127.0.0.1", port, "Alice".into(), Some(code.clone()))
        .unwrap();
    assert!(wait_for(Duration::from_secs(6), || {
        bob.read_or_recover().swf.is_connected()
            && bob.read_or_recover().swf.connection_gen() >= 2
    }));
    let _ = alice2.read_or_recover().swf.poll_inbound();
    tr_b.tick(&bob, &ctx);
    let mut saw_hex_clear = false;
    assert!(
        wait(|| {
            for ev in alice2.read_or_recover().swf.poll_inbound() {
                if matches!(ev, SwfInboundEvent::Hex { data, from_snapshot: false, .. } if !data.active) {
                    saw_hex_clear = true;
                }
            }
            saw_hex_clear && !alice2.read_or_recover().swf.any_in_chase()
        }),
        "H05: reconnecting peer must publish Hex(active=false) and Chase(in_chase=false) to reconcile offline cleanse"
    );

    bob.write_or_recover().swf.leave();
    alice2.write_or_recover().swf.leave();
}

#[test]
fn swf_r3_p1_reconnect_intro_offline_toggle_perks_richness_and_fg_map_cap() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchPhase};
    use crate::swf::{SwfConnState, SwfInboundEvent, SwfPerksWire};
    use crate::teammate_perks::analyze_tab_for_overlay;
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let hex_pages = |name: &str| -> Vec<Vec<OcrLine>> {
        vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 40.0) },
            OcrLine { text: name.into(), bounds: (40.0, 44.0, 240.0, 64.0) },
        ]]
    };

    let make_peer = |nick: &str, host_code: Option<&str>, connect_to: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_sync_chase = true;
        cfg.map.enabled = true;
        cfg.map_creator = "Hens333".into();
        cfg.map_auto_show_on_detect = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.teammate_perks.enabled = true;
        cfg.chase_timer.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect_to {
            rt.swf
                .join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };

    let alice = make_peer("Alice", Some("R3P100"), None);
    assert!(wait(|| alice.read_or_recover().swf.is_connected()));
    let snap_a = alice.read_or_recover().swf.snapshot();
    let port = snap_a.host_port;
    let code = snap_a.room_code.clone();
    let bob = make_peer("Bob", None, Some((port, code.clone())));
    assert!(wait(|| {
        bob.read_or_recover().swf.is_connected()
            && alice.read_or_recover().swf.snapshot().members.len() == 2
            && bob.read_or_recover().swf.snapshot().members.len() == 2
    }));
    let mut tr_a = SwfSyncTracker::default();
    let mut tr_b = SwfSyncTracker::default();
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);

    // 1. R09: Immediately dropping DBD foreground drops `can_scan_map` to `false` (time-sensitive
    //    18s Map Intro cannot wait 15s for Alt-Tabbed scanners).
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.dbd_foreground = false;
        rt_a.dbd_unfocused_since = Some(Instant::now());
    }
    tr_a.tick(&alice, &ctx);
    assert_eq!(
        alice.read_or_recover().swf.local_capabilities().0,
        false,
        "R09: losing DBD foreground must withdraw can_scan_map immediately"
    );
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.dbd_foreground = true;
        rt_a.dbd_unfocused_since = None;
    }
    tr_a.tick(&alice, &ctx);
    assert!(alice.read_or_recover().swf.local_capabilities().0);

    // 2. R10: Same sender delivers a 4-row perks scan then a weaker 2-row scan during Lobby ->
    //    the richer 4-row scan MUST be preserved and replayed on match spawn!
    let pair02_img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = pair02_img.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let pair02_frame = crate::capture::Frame::from_bgra(1920, 1080, bgra);
    let analysis = analyze_tab_for_overlay(&pair02_frame, 100);
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.tp.clear();
        rt_a.tp.update_hud_portraits(&pair02_frame, 100, [false; 4]);
        let _ = rt_a.tp.apply_tab_analysis(analysis);
    }
    let (_, full_4_rows) = alice.read_or_recover().tp.export_swf_perks().unwrap();
    let weak_1_row = SwfPerksWire {
        rows: full_4_rows.rows.iter().take(1).cloned().collect(),
        sent_ms: full_4_rows.sent_ms + 50,
    };
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.tp.clear();
        rt_b.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby");
    }
    tr_b.tick(&bob, &ctx);
    {
        let rt_b = bob.read_or_recover();
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "alice-same".into(),
            from_nick: "Alice".into(),
            data: full_4_rows.clone(),
            from_snapshot: false,
        });
        rt_b.swf.push_test_inbound(SwfInboundEvent::Perks {
            from_peer_id: "alice-same".into(),
            from_nick: "Alice".into(),
            data: weak_1_row,
            from_snapshot: false,
        });
    }
    tr_b.tick(&bob, &ctx);
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.match_state
            .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
        rt_b.tp.update_hud_portraits(&pair02_frame, 100, [false; 4]);
    }
    tr_b.tick(&bob, &ctx);
    assert_eq!(
        bob.read_or_recover().tp.hud_summary().1,
        3,
        "R10: weaker partial scan from same sender during Lobby must NOT overwrite earlier 4-row scan"
    );

    // 3. R04 & R07: Bob is in-match with `map_from_intro = true`, active local Hex (`Undying`),
    //    and active Chase. Host drops -> Bob enters Reconnecting -> while offline, Bob disables
    //    BOTH `swf_sync_hex` and `swf_sync_chase`!
    //    Host restarts while Alice2 sits in a 7s `HudAbsent` menu pause holding a live Hex (`Ruin`).
    //    When Bob reconnects:
    //    - R04: Bob republishes Map with `from_intro: false`, so Alice2's `Ruin` is NOT wiped!
    //    - R07: Bob STILL publishes `Hex(active: false)` and `Chase(in_chase: false)` even though
    //      both sharing toggles were turned OFF offline!
    let _ = audit_select_map(&bob, "Nostromo Wreckage");
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.match_state.map_read_for_match = true;
        rt_b.map_from_intro = true;
        rt_b.chase_timer.toggle_manual();
        assert!(rt_b.chase_timer.running);
        assert!(rt_b.hex.observe_positioned(
            Instant::now(),
            HexSignal::Present,
            Some(&hex_pages("HEX: UNDYING"))
        ));
    }
    tr_b.tick(&bob, &ctx); // initial intro publish (`from_intro: true`) + Hex + Chase!
    assert!(wait(|| {
        tr_a.tick(&alice, &ctx);
        alice.read_or_recover().swf.any_in_chase()
            && alice
                .read_or_recover()
                .hex
                .names_snapshot()
                .iter()
                .any(|n| n.contains("Undying"))
    }));

    // Drop host -> Bob disconnects -> disable Hex & Chase sharing toggles while offline!
    alice.write_or_recover().swf.leave();
    assert!(wait_for(Duration::from_secs(4), || {
        bob.read_or_recover().swf.snapshot().state == SwfConnState::Reconnecting
    }));
    tr_b.tick(&bob, &ctx);
    {
        let mut rt_b = bob.write_or_recover();
        rt_b.cfg.swf_sync_hex = false;
        rt_b.cfg.swf_sync_chase = false;
    }

    // Restart Host on same port; put Alice2 into a 7s HudAbsent pause holding active Ruin!
    let alice2 = make_peer("Alice", None, None);
    alice2
        .write_or_recover()
        .swf
        .start_direct_host("127.0.0.1", "127.0.0.1", port, "Alice".into(), Some(code.clone()))
        .unwrap();
    assert!(wait_for(Duration::from_secs(6), || {
        bob.read_or_recover().swf.is_connected()
            && bob.read_or_recover().swf.connection_gen() >= 2
    }));
    let mut tr_a2 = SwfSyncTracker::default();
    {
        let _ = audit_select_map(&alice2, "Nostromo Wreckage");
        let mut rt_a2 = alice2.write_or_recover();
        rt_a2.match_state.map_read_for_match = true;
        rt_a2.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: Instant::now() - Duration::from_secs(60),
        };
        assert!(rt_a2.hex.apply_remote_hex_state_from("m1-ruin", true, &["Ruin".into()]));
    }
    let _ = alice2.read_or_recover().swf.poll_inbound();
    let rx_before_reconn = alice2.read_or_recover().swf.snapshot().rx_count;
    tr_b.tick(&bob, &ctx);

    let (mut saw_map_non_intro, mut saw_hex_clear, mut saw_chase_members) = (false, false, false);
    assert!(
        wait(|| {
            for ev in alice2.read_or_recover().swf.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, .. } => {
                        assert!(
                            !data.from_intro,
                            "R04: reconnect mid-match MUST republish Map with from_intro=false"
                        );
                        saw_map_non_intro = true;
                        alice2
                            .read_or_recover()
                            .swf
                            .push_test_inbound(SwfInboundEvent::Map {
                                from_nick: "Bob".into(),
                                data,
                                from_snapshot: false,
                            });
                    }
                    SwfInboundEvent::Hex { data, from_snapshot: false, .. } if !data.active => {
                        saw_hex_clear = true;
                    }
                    SwfInboundEvent::MembersChanged => {
                        saw_chase_members = true;
                    }
                    _ => {}
                }
            }
            tr_a2.tick(&alice2, &ctx);
            // Expect rx_count to receive all 3 explicit packets (Map + Hex(false) + Chase(false))!
            saw_map_non_intro
                && saw_hex_clear
                && saw_chase_members
                && alice2.read_or_recover().swf.snapshot().rx_count >= rx_before_reconn + 3
                && !alice2.read_or_recover().swf.any_in_chase()
        }),
        "R04/R07: reconnect must explicitly publish non-intro Map ({saw_map_non_intro}), Hex(false) ({saw_hex_clear}), AND Chase(false) (rx_delta={})",
        alice2
            .read_or_recover()
            .swf
            .snapshot()
            .rx_count
            .saturating_sub(rx_before_reconn)
    );
    assert!(
        alice2.read_or_recover().hex.is_active(),
        "R04: reconnected peer's non-intro Map must NOT wipe teammate's Ruin during 7s HudAbsent pause"
    );

    // 4. N02: Genuine fresh Map Intro coinciding with an incoming SyncReq on the exact same tick
    //    must still be published ONCE with `from_intro: true` (never suppressed as `from_intro: false`)!
    {
        let mut rt_a2 = alice2.write_or_recover();
        rt_a2.advance_match();
        rt_a2.match_state
            .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
        rt_a2.loaded_map = None;
    }
    tr_a2.tick(&alice2, &ctx);
    let _ = audit_select_map(&alice2, "Midwich Elementary School");
    {
        let mut rt_a2 = alice2.write_or_recover();
        rt_a2.match_state.map_read_for_match = true;
        rt_a2.map_from_intro = true;
        rt_a2.swf.push_test_inbound(SwfInboundEvent::SyncRequested {
            from_peer_id: "n02-req".into(),
        });
    }
    let _ = bob.read_or_recover().swf.poll_inbound();
    tr_a2.tick(&alice2, &ctx);
    let mut saw_fresh_intro = false;
    assert!(
        wait(|| {
            for ev in bob.read_or_recover().swf.poll_inbound() {
                if let SwfInboundEvent::Map { data, .. } = ev {
                    if data.name_en == "Midwich Elementary School" && data.from_intro {
                        saw_fresh_intro = true;
                    }
                }
            }
            saw_fresh_intro
        }),
        "N02: genuine fresh Map Intro coinciding with SyncReq must publish with from_intro=true"
    );

    // 5. NEW-01a/b: DirectHost Alice2 holds Match 1 Perks in hub snapshot and sits in 7s HudAbsent.
    //    Bob sends Match 2 Map (`from_intro: true`) AND fresh Match 2 Perks BEFORE Alice2 ticks ->
    //    transport synchronously clears Match 1 Perks, installs Match 2 Map + Match 2 Perks, and
    //    Alice2's engine tick MUST preserve fresh Match 2 Perks (no delayed race wipe)!
    assert!(alice2.read_or_recover().swf.publish_perks(SwfPerksWire {
        rows: vec![crate::swf::SwfPerkRowWire {
            portrait_q: None,
            perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
            perk_bgs: [[0; 3]; 4],
            tab_names: vec!["OldM1".into()],
            is_obsession: false,
        }],
        sent_ms: 9000,
    }));
    std::thread::sleep(Duration::from_millis(60));
    {
        let mut rt_a2 = alice2.write_or_recover();
        rt_a2.match_state.map_read_for_match = true;
        rt_a2.match_state.phase = MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: Instant::now() - Duration::from_secs(60),
        };
        assert!(rt_a2.hex.apply_remote_hex_state_from("old-m1-hex", true, &["Ruin".into()]));
    }
    let rx_before_m2 = alice2.read_or_recover().swf.snapshot().rx_count;
    assert!(bob.read_or_recover().swf.publish_map(crate::swf::SwfMapWire {
        name_en: "Nostromo Wreckage".into(),
        name_ru: String::new(),
        realm: "Dvarka Deepwood".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 9500,
        from_intro: true,
        match_gen: 0,
    }));
    // Wait until Match 2 Map reaches DirectHost, then send fresh Match 2 Perks and wait until
    // BOTH reach DirectHost BEFORE Alice2 runs her engine tick (deterministic NEW-01b ordering!).
    assert!(wait(|| alice2.read_or_recover().swf.snapshot().rx_count >= rx_before_m2 + 1));
    assert!(bob.read_or_recover().swf.publish_perks(SwfPerksWire {
        rows: vec![crate::swf::SwfPerkRowWire {
            portrait_q: None,
            perk_ids: [Some("perk_survivor_dead_hard".into()), None, None, None],
            perk_bgs: [[0; 3]; 4],
            tab_names: vec!["FreshM2".into()],
            is_obsession: false,
        }],
        sent_ms: 9600,
    }));
    assert!(wait(|| alice2.read_or_recover().swf.snapshot().rx_count >= rx_before_m2 + 2));
    assert!(wait(|| {
        tr_a2.tick(&alice2, &ctx);
        !alice2.read_or_recover().hex.is_active()
    }));
    std::thread::sleep(Duration::from_millis(80));
    let carol_new01 = make_peer("CarolN01", None, Some((port, code.clone())));
    assert!(wait(|| carol_new01.read_or_recover().swf.is_connected()));
    let (mut got_m2_map, mut got_m2_perks, mut got_m1_perks) = (false, false, false);
    assert!(wait(|| {
        for ev in carol_new01.read_or_recover().swf.poll_inbound() {
            match ev {
                SwfInboundEvent::Map { data, from_snapshot: true, .. }
                    if data.name_en == "Nostromo Wreckage" => got_m2_map = true,
                SwfInboundEvent::Perks { data, from_snapshot: true, .. } => {
                    if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "FreshM2")) {
                        got_m2_perks = true;
                    }
                    if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "OldM1")) {
                        got_m1_perks = true;
                    }
                }
                _ => {}
            }
        }
        got_m2_map && got_m2_perks
    }));
    assert!(
        !got_m1_perks,
        "NEW-01: DirectHost must drop Match 1 Perks and preserve fresh Match 2 Perks arriving before engine tick"
    );
    carol_new01.write_or_recover().swf.leave();

    // 6. NEW-08: Bob is ALREADY actively playing Match 2 (strong HUD) with active local Hex (Ruin)
    //    AND Perks (`BobM2`) already published. Alice2 publishes a delayed live Match 2 intro Map
    //    (`from_intro: true`), wiping ALL peers' Hex/Perks from the transport snapshot.
    //    Bob MUST preserve his active gameplay state AND immediately republish BOTH Hex & Perks
    //    without any local state change or SyncReq — BOTH when Map overlay is ON and when Map
    //    overlay is OFF!
    for map_enabled_on_bob in [true, false] {
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.cfg.map.enabled = map_enabled_on_bob;
            rt_b.cfg.swf_sync_map = true;
            rt_b.cfg.pablo_hex_tracker = true;
            rt_b.cfg.swf_sync_hex = true;
            rt_b.cfg.tp_enabled = true;
            rt_b.cfg.swf_sync_perks = true;
            rt_b.advance_match();
            rt_b.hex.clear();
            rt_b.tp.clear();
            let now_m2 = Instant::now();
            rt_b.match_state
                .observe_hud(Some(HudObservation::strong_4v1()), false, now_m2);
            let pages = hex_pages("HEX: RUIN");
            assert!(rt_b.hex.observe_positioned(now_m2, HexSignal::Present, Some(&pages)));
            let mut bob_row = full_4_rows.rows[0].clone();
            bob_row.tab_names = vec!["BobM2".into()];
            assert!(rt_b.tp.apply_swf_perks(
                &SwfPerksWire {
                    rows: vec![bob_row],
                    sent_ms: 10_000,
                },
                "BobLocal"
            ));
        }
        let _ = alice2.read_or_recover().swf.poll_inbound();
        tr_b.tick(&bob, &ctx);
        let (mut init_hex, mut init_perks) = (false, false);
        assert!(
            wait(|| {
                for ev in alice2.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Hex { data, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => init_hex = true,
                        SwfInboundEvent::Perks { data, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => init_perks = true,
                        _ => {}
                    }
                }
                init_hex && init_perks
            }),
            "NEW-08 setup (map_enabled={map_enabled_on_bob}): Bob's initial Match 2 Hex ({init_hex}) + Perks ({init_perks}) must reach host"
        );
        let _ = bob.read_or_recover().swf.poll_inbound();
        let _ = alice2.read_or_recover().swf.poll_inbound();
        let map_name = if map_enabled_on_bob {
            "Coal Tower"
        } else {
            "Midwich Elementary School"
        };
        assert!(alice2.read_or_recover().swf.publish_map(crate::swf::SwfMapWire {
            name_en: map_name.into(),
            name_ru: String::new(),
            realm: String::new(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 11_000,
            from_intro: true,
        match_gen: 0,
        }));
        let (mut repub_hex, mut repub_perks) = (false, false);
        assert!(
            wait(|| {
                tr_b.tick(&bob, &ctx);
                for ev in alice2.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Hex { data, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => repub_hex = true,
                        SwfInboundEvent::Perks { data, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => repub_perks = true,
                        _ => {}
                    }
                }
                repub_hex && repub_perks
            }),
            "NEW-08 (map_enabled={map_enabled_on_bob}): Bob must immediately republish active Match 2 Hex ({repub_hex}) & Perks ({repub_perks}) after receiving live from_intro Map"
        );
        assert!(
            bob.read_or_recover().hex.is_locally_active(),
            "NEW-08 (map_enabled={map_enabled_on_bob}): Bob's active Match 2 Hex must be preserved"
        );
        assert!(
            bob.read_or_recover().tp.export_swf_perks().is_some(),
            "NEW-08 (map_enabled={map_enabled_on_bob}): Bob's active Match 2 Perks must be preserved"
        );
        let carol_n08 = make_peer("CarolN08", None, Some((port, code.clone())));
        assert!(wait(|| carol_n08.read_or_recover().swf.is_connected()));
        let (mut got_map, mut got_hex, mut got_perks) = (false, false, false);
        assert!(
            wait(|| {
                for ev in carol_n08.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == map_name => got_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => got_hex = true,
                        SwfInboundEvent::Perks { data, from_snapshot: true, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => got_perks = true,
                        _ => {}
                    }
                }
                got_map && got_hex && got_perks
            }),
            "NEW-08 (map_enabled={map_enabled_on_bob}): late-joining Carol must get intro Map ({got_map}), Bob's Hex ({got_hex}), AND Bob's Perks ({got_perks}) from snapshot"
        );
        carol_n08.write_or_recover().swf.leave();
    }

    // 7. NEW-07 & NEW-09:
    //    - NEW-07 (mid-tick capacity release): initial intro attempt fails (`fail_next_map_sends(1)`),
    //      then queue capacity is IMMEDIATELY available when simultaneous SyncReq runs -> SyncReq
    //      MUST NOT emit `from_intro: false` or commit dedup keys; Step 3 publishes `from_intro: true`!
    //    - NEW-09 (cross-tick inbound non-intro Map): BOTH intro attempts fail on tick 1
    //      (`fail_next_map_sends(2)`), then an inbound non-intro Map arrives before tick 2 ->
    //      tick 2 MUST preserve pending local intro intent and publish `"Coal Tower"` with `from_intro: true`!
    {
        // NEW-07: exact mid-tick capacity release race (fails 1st publish_map, succeeds on 2nd!)
        let qpeer = make_peer("QueuePeer7", None, None);
        let qrx = qpeer.write_or_recover().swf.attach_test_connected_queue(8);
        let mut tr_q = SwfSyncTracker::default();
        {
            let mut rt_q = qpeer.write_or_recover();
            rt_q.match_state
                .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
            rt_q.loaded_map = None;
        }
        tr_q.tick(&qpeer, &ctx);
        let _ = qrx.drain_all();
        let _ = audit_select_map(&qpeer, "Coal Tower");
        {
            let mut rt_q = qpeer.write_or_recover();
            rt_q.match_state.map_read_for_match = true;
            rt_q.map_from_intro = true;
            // Fail ONLY the pre-SyncReq intro publish so capacity is FREE for SyncReq & Step 3!
            rt_q.swf.set_fail_next_map_sends(1);
            rt_q.swf.push_test_inbound(SwfInboundEvent::SyncRequested {
                from_peer_id: "late-peer".into(),
            });
        }
        tr_q.tick(&qpeer, &ctx);
        let maps = qrx.drain_all();
        assert_eq!(
            maps.len(),
            1,
            "NEW-07: exactly one Map must publish after mid-tick capacity frees up"
        );
        assert!(
            maps[0].from_intro && maps[0].name_en == "Coal Tower",
            "NEW-07: SyncReq must NOT steal the freed slot with from_intro=false; Step 3 must emit from_intro=true"
        );

        // NEW-09: both intro attempts fail on tick 1 -> inbound non-intro Map on tick 2 MUST NOT
        // clobber `s.map_from_intro` or seed dedup keys before retry!
        let qpeer9 = make_peer("QueuePeer9", None, None);
        let qrx9 = qpeer9.write_or_recover().swf.attach_test_connected_queue(8);
        let mut tr_q9 = SwfSyncTracker::default();
        {
            let mut rt_q9 = qpeer9.write_or_recover();
            rt_q9
                .match_state
                .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
            rt_q9.loaded_map = None;
        }
        tr_q9.tick(&qpeer9, &ctx);
        let _ = qrx9.drain_all();
        let _ = audit_select_map(&qpeer9, "Coal Tower");
        {
            let mut rt_q9 = qpeer9.write_or_recover();
            rt_q9.match_state.map_read_for_match = true;
            rt_q9.map_from_intro = true;
            // Fail BOTH pre-SyncReq intro AND Step 3 intro on tick 1!
            rt_q9.swf.set_fail_next_map_sends(2);
            rt_q9.swf.push_test_inbound(SwfInboundEvent::SyncRequested {
                from_peer_id: "late-peer-9".into(),
            });
        }
        tr_q9.tick(&qpeer9, &ctx);
        assert!(
            qrx9.drain_all().is_empty(),
            "NEW-09: tick 1 with 2 failed sends must not queue any Map"
        );
        // Before tick 2, an inbound non-intro Map arrives for another map -> must be skipped!
        qpeer9
            .read_or_recover()
            .swf
            .push_test_inbound(SwfInboundEvent::Map {
                from_nick: "Mate".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Midwich Elementary School".into(),
                    name_ru: String::new(),
                    realm: "Silent Hill".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 12_000,
                    from_intro: false,
        match_gen: 0,
                },
                from_snapshot: false,
            });
        tr_q9.tick(&qpeer9, &ctx);
        let maps9 = qrx9.drain_all();
        assert_eq!(maps9.len(), 1, "NEW-09: tick 2 must retry and publish pending intro Map");
        assert!(
            maps9[0].from_intro && maps9[0].name_en == "Coal Tower",
            "NEW-09: inbound non-intro Map must NOT suppress pending local Coal Tower intro (got {:?})",
            maps9[0]
        );

        // NEW-09a: Previously seeded identical `last_pub_map_id` (from a non-intro selection)
        // MUST NOT suppress a genuine unpublished Match Intro for the same map, and once that
        // intro publishes (`published_intro_epoch` set), subsequent inbound non-intro maps apply!
        let qpeer9a = make_peer("QueuePeer9a", None, None);
        let qrx9a = qpeer9a.write_or_recover().swf.attach_test_connected_queue(8);
        let mut tr_q9a = SwfSyncTracker::default();
        {
            let mut rt = qpeer9a.write_or_recover();
            rt.match_state
                .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
            rt.loaded_map = None;
        }
        tr_q9a.tick(&qpeer9a, &ctx);
        let _ = qrx9a.drain_all();
        // Step A: Publish Coal Tower as non-intro -> seeds `last_pub_map_id` & `last_checked_map_path`!
        let _ = audit_select_map(&qpeer9a, "Coal Tower");
        {
            let mut rt = qpeer9a.write_or_recover();
            rt.match_state.map_read_for_match = true;
            rt.map_from_intro = false;
        }
        tr_q9a.tick(&qpeer9a, &ctx);
        let seed_maps = qrx9a.drain_all();
        assert_eq!(seed_maps.len(), 1);
        assert!(!seed_maps[0].from_intro && seed_maps[0].name_en == "Coal Tower");
        // Step B: Genuine intro OCR now fires for identical Coal Tower -> MUST still publish
        // `from_intro: true` and set `published_intro_epoch`!
        qpeer9a.write_or_recover().map_from_intro = true;
        tr_q9a.tick(&qpeer9a, &ctx);
        let intro_maps = qrx9a.drain_all();
        assert_eq!(
            intro_maps.len(),
            1,
            "NEW-09a: genuine unpublished intro must bypass prior non-intro same-map dedup"
        );
        assert!(
            intro_maps[0].from_intro && intro_maps[0].name_en == "Coal Tower",
            "NEW-09a: published map must carry from_intro=true"
        );
        // Step C: Subsequent inbound non-intro map must NOT be blocked by stuck `local_intro_pending`!
        qpeer9a
            .read_or_recover()
            .swf
            .push_test_inbound(SwfInboundEvent::Map {
                from_nick: "Mate".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Midwich Elementary School".into(),
                    name_ru: String::new(),
                    realm: "Silent Hill".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 12_500,
                    from_intro: false,
        match_gen: 0,
                },
                from_snapshot: false,
            });
        tr_q9a.tick(&qpeer9a, &ctx);
        assert!(
            {
                let note = &qpeer9a.read_or_recover().swf.last_event_note;
                note.contains("Midwich") || note.contains("Мидвич")
            },
            "NEW-09a: once intro published, later non-intro teammate map must apply (note={:?})",
            qpeer9a.read_or_recover().swf.last_event_note
        );
    }

    // 8. NEW-08a (recent-HUD brief absence with `map_read_for_match == false`) +
    //    NEW-10 (congested Direct guest misses live intro, receives authoritative recovery
    //    snapshot `HexPruneExcept { republish_local_hex: true, republish_local_perks: true }`):
    //    Both MUST preserve Bob's active Match 2 Hex + Perks AND immediately republish them!
    {
        // First re-establish Bob in Match 2 with strong HUD, local Ruin, and BobM2 Perks.
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.cfg.map.enabled = true;
            rt_b.cfg.swf_sync_map = true;
            rt_b.advance_match();
            rt_b.hex.clear();
            rt_b.tp.clear();
            let now_m2 = Instant::now();
            rt_b.match_state
                .observe_hud(Some(HudObservation::strong_4v1()), false, now_m2);
            let pages = hex_pages("HEX: RUIN");
            assert!(rt_b.hex.observe_positioned(now_m2, HexSignal::Present, Some(&pages)));
            let mut bob_row = full_4_rows.rows[0].clone();
            bob_row.tab_names = vec!["BobM2".into()];
            assert!(rt_b.tp.apply_swf_perks(
                &SwfPerksWire {
                    rows: vec![bob_row],
                    sent_ms: 13_000,
                },
                "BobLocal"
            ));
        }
        let _ = alice2.read_or_recover().swf.poll_inbound();
        tr_b.tick(&bob, &ctx);
        let (mut init_hex, mut init_perks) = (false, false);
        assert!(wait(|| {
            for ev in alice2.read_or_recover().swf.poll_inbound() {
                match ev {
                    SwfInboundEvent::Hex { data, .. }
                        if data.active && data.names.iter().any(|n| n.contains("Ruin")) => init_hex = true,
                    SwfInboundEvent::Perks { data, .. }
                        if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => init_perks = true,
                    _ => {}
                }
            }
            init_hex && init_perks
        }));

        // NEW-08a: Bob briefly pauses HUD (2s < 6s) while `map_read_for_match == false`.
        // Live `from_intro: true` from Alice2 MUST NOT wipe Bob's state and MUST trigger republish!
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.match_state.map_read_for_match = false;
            rt_b.match_state.phase = MatchPhase::HudAbsent {
                absent_since: Instant::now() - Duration::from_secs(2),
                last_hud_entered_at: Instant::now() - Duration::from_secs(15),
            };
        }
        let _ = bob.read_or_recover().swf.poll_inbound();
        let _ = alice2.read_or_recover().swf.poll_inbound();
        assert!(alice2.read_or_recover().swf.publish_map(crate::swf::SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 14_000,
            from_intro: true,
        match_gen: 0,
        }));
        let (mut repub_hex, mut repub_perks) = (false, false);
        assert!(
            wait(|| {
                tr_b.tick(&bob, &ctx);
                for ev in alice2.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Hex { data, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => repub_hex = true,
                        SwfInboundEvent::Perks { data, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => repub_perks = true,
                        _ => {}
                    }
                }
                repub_hex && repub_perks
            }),
            "NEW-08a: brief 2s HUD pause with map_read_for_match=false must preserve active Match 2 state and republish Hex ({repub_hex}) & Perks ({repub_perks})"
        );
        assert!(bob.read_or_recover().hex.is_locally_active());
        assert!(bob.read_or_recover().tp.export_swf_perks().is_some());

        // NEW-10: Congested Direct guest misses live `from_intro: true` Map and instead receives
        // an authoritative recovery snapshot (`from_snapshot: true` Map + `HexPruneExcept` with
        // `republish_local_hex: true, republish_local_perks: true`). Host snapshot is cleared
        // (`clear_local_snapshot`) simulating host intro cleanup; Bob MUST immediately republish!
        alice2.read_or_recover().swf.clear_local_snapshot();
        std::thread::sleep(Duration::from_millis(60));
        let _ = alice2.read_or_recover().swf.poll_inbound();
        {
            let rt_b = bob.read_or_recover();
            rt_b.swf.push_test_inbound(SwfInboundEvent::Map {
                from_nick: "SWF".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Nostromo Wreckage".into(),
                    name_ru: String::new(),
                    realm: "Dvarka Deepwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 14_500,
                    from_intro: true,
        match_gen: 0,
                },
                from_snapshot: true,
            });
            rt_b.swf.push_test_inbound(SwfInboundEvent::HexPruneExcept {
                keep_peers: Vec::new(),
                republish_local_hex: true,
                republish_local_perks: true,
            });
        }
        let (mut rec_hex, mut rec_perks) = (false, false);
        assert!(
            wait(|| {
                tr_b.tick(&bob, &ctx);
                for ev in alice2.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Hex { data, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => rec_hex = true,
                        SwfInboundEvent::Perks { data, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => rec_perks = true,
                        _ => {}
                    }
                }
                rec_hex && rec_perks
            }),
            "NEW-10: authoritative recovery snapshot (HexPruneExcept) must trigger active Match 2 Hex ({rec_hex}) & Perks ({rec_perks}) republish"
        );

        // NEW-08b: Reconnect during a brief 2s HUD pause with `map_read_for_match == false`!
        // `reset_connection()` MUST preserve recent match-HUD evidence so a subsequent live
        // `from_intro: true` Map does NOT wipe Bob's active Match 2 Hex/Perks and DOES trigger
        // immediate republish!
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.match_state.map_read_for_match = false;
            rt_b.match_state.phase = MatchPhase::HudAbsent {
                absent_since: Instant::now() - Duration::from_secs(2),
                last_hud_entered_at: Instant::now() - Duration::from_secs(15),
            };
        }
        // Trigger a real same-port reconnect (`conn_gen` increments + `reset_connection()` runs)
        // while Bob is STILL in the brief 2s HudAbsent pause!
        alice2.write_or_recover().swf.leave();
        assert!(wait(|| !bob.read_or_recover().swf.is_connected()));
        tr_b.tick(&bob, &ctx); // runs `reset_connection()` while disconnected!
        let alice3 = make_peer("Alice", None, None);
        alice3
            .write_or_recover()
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", port, "Alice".into(), Some(code.clone()))
            .unwrap();
        assert!(wait(|| {
            alice3.read_or_recover().swf.is_connected()
                && bob.read_or_recover().swf.is_connected()
                && alice3.read_or_recover().swf.snapshot().members.len() == 2
        }));
        let _ = alice3.read_or_recover().swf.poll_inbound();
        tr_b.tick(&bob, &ctx); // reconnects during 2s HudAbsent pause & publishes initial Hex+Perks
        let (mut r8b_init_hex, mut r8b_init_perks) = (false, false);
        assert!(wait(|| {
            for ev in alice3.read_or_recover().swf.poll_inbound() {
                match ev {
                    SwfInboundEvent::Hex { data, .. }
                        if data.active && data.names.iter().any(|n| n.contains("Ruin")) => r8b_init_hex = true,
                    SwfInboundEvent::Perks { data, .. }
                        if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => r8b_init_perks = true,
                    _ => {}
                }
            }
            r8b_init_hex && r8b_init_perks
        }));
        let _ = bob.read_or_recover().swf.poll_inbound();
        let _ = alice3.read_or_recover().swf.poll_inbound();
        // Now Alice3 sends a live `from_intro: true` Map while Bob is still in the 2s HudAbsent
        // pause with `map_read_for_match == false`!
        assert!(alice3.read_or_recover().swf.publish_map(crate::swf::SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "The MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 15_000,
            from_intro: true,
        match_gen: 0,
        }));
        let (mut r8b_hex, mut r8b_perks) = (false, false);
        assert!(
            wait(|| {
                tr_b.tick(&bob, &ctx);
                for ev in alice3.read_or_recover().swf.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Hex { data, .. }
                            if data.active && data.names.iter().any(|n| n.contains("Ruin")) => r8b_hex = true,
                        SwfInboundEvent::Perks { data, .. }
                            if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobM2")) => r8b_perks = true,
                        _ => {}
                    }
                }
                r8b_hex && r8b_perks
            }),
            "NEW-08b: reconnect during brief 2s HUD pause must preserve active Match 2 state and republish Hex ({r8b_hex}) & Perks ({r8b_perks}) on live intro"
        );
        assert!(bob.read_or_recover().hex.is_locally_active());
        assert!(bob.read_or_recover().tp.export_swf_perks().is_some());
        alice3.write_or_recover().swf.leave();
    }

    bob.write_or_recover().swf.leave();
}

#[test]
fn swf_economy_personal_hex_generic_hud_and_lobby_buffer_before_map_intro() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchHudKind, MatchPhase};
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let hex_pages = |name: &str| -> Vec<Vec<OcrLine>> {
        vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 40.0) },
            OcrLine { text: name.into(), bounds: (40.0, 44.0, 240.0, 64.0) },
        ]]
    };
    fn wait(mut pred: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        false
    }
    let plaything_ru = vec!["Plaything".to_string()];
    let make_peer = |nick: &str, eco: bool, host_code: Option<&str>, connect_to: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_economy_mode = eco;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        rt.ocr_initialized = true;
        rt.ocr_languages = vec!["en-US".into()];
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect_to {
            rt.swf.join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };

    // 1. Personal Hex shown ONLY on Economy Mode guest Bob (Alice is full scanner with NO Hex),
    //    detected BEFORE Alice detects Map Intro -> Alice sees Bob's personal Plaything AND
    //    late-joining Carol receives BOTH Map AND Bob's personal Plaything!
    let alice = make_peer("Alice", false, Some("ECOP01"), None);
    assert!(wait(|| alice.read_or_recover().swf.is_connected()));
    let port = alice.read_or_recover().swf.snapshot().host_port;
    let bob = make_peer("BobEco", true, None, Some((port, "ECOP01".into())));
    assert!(wait(|| {
        bob.read_or_recover().swf.is_connected()
            && alice.read_or_recover().swf.snapshot().members.len() == 2
    }));

    let mut tr_a = SwfSyncTracker::default();
    let mut tr_b = SwfSyncTracker::default();
    let now = Instant::now();
    alice.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
    // Put Bob in Generic InMatch HUD (testing BOTH personal Hex sync AND Generic HUD protection!)
    bob.write_or_recover().match_state.phase = MatchPhase::InMatch {
        entered_at: now,
        hud_kind: MatchHudKind::Generic,
        recent_gap: None,
    };
    tr_a.tick(&alice, &ctx);
    tr_b.tick(&bob, &ctx);
    assert!(wait(|| {
        tr_a.tick(&alice, &ctx);
        tr_b.tick(&bob, &ctx);
        bob.read_or_recover().swf.has_remote_hex_scanner()
    }));

    // Bob (Economy Mode) detects personal Plaything BEFORE any Map exists!
    assert!(bob.write_or_recover().hex.observe_positioned(now, HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
    tr_b.tick(&bob, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            alice.read_or_recover().hex.names_snapshot() == plaything_ru
        }),
        "Full scanner Alice must receive personal Plaything from Economy Mode Bob"
    );

    // Alice has NO local Cursed icon (`AbsentWithHud` for >3s) -> MUST NOT clear Bob's remote Plaything!
    for i in 1..=10 {
        let t = now + Duration::from_millis(i * 400);
        let _ = alice.write_or_recover().hex.observe_positioned(t, HexSignal::AbsentWithHud, None);
    }
    tr_a.tick(&alice, &ctx);
    assert_eq!(
        alice.read_or_recover().hex.names_snapshot(),
        plaything_ru,
        "Alice's local AbsentWithHud must NEVER clear Bob's personal Hex"
    );

    // Alice now detects Map Intro (from_intro=true) AFTER Bob's personal Hex!
    let _ = audit_select_map(&alice, "Coal Tower");
    {
        let mut rt_a = alice.write_or_recover();
        rt_a.match_state.map_read_for_match = true;
        rt_a.map_from_intro = true;
    }
    tr_a.tick(&alice, &ctx);
    // Bob (in Generic HUD!) receives Alice's from_intro Map -> MUST preserve his local Plaything!
    assert!(wait(|| {
        tr_b.tick(&bob, &ctx);
        bob.read_or_recover().loaded_map.is_some() || bob.read_or_recover().map_requests.pending
    }));
    assert!(
        bob.read_or_recover().hex.is_locally_active(),
        "Generic InMatch HUD must preserve Bob's active personal Hex on teammate from_intro Map"
    );

    // Late-joining Carol connects -> MUST receive BOTH Coal Tower AND Bob's personal Plaything!
    let carol = make_peer("Carol", true, None, Some((port, "ECOP01".into())));
    let mut tr_c = SwfSyncTracker::default();
    assert!(wait(|| carol.read_or_recover().swf.is_connected()));
    assert!(
        wait(|| {
            tr_c.tick(&carol, &ctx);
            let rt_c = carol.read_or_recover();
            rt_c.hex.names_snapshot() == plaything_ru
                && (rt_c.loaded_map.is_some() || rt_c.map_requests.pending)
        }),
        "Late-joining Carol must receive BOTH Coal Tower and Economy-Mode Bob's pre-map personal Plaything"
    );

    // 2. Lobby-buffered live Hex arriving before live from_intro Map when Lobby peer still has
    //    stale Pablo history must NOT be wiped by maybe_confirm_missed_endgame_intro!
    let dave = make_peer("DaveLobby", true, None, Some((port, "ECOP01".into())));
    let mut tr_d = SwfSyncTracker::default();
    assert!(wait(|| dave.read_or_recover().swf.is_connected()));
    {
        let mut rt_d = dave.write_or_recover();
        rt_d.enter_lobby_and_cleanup(now, LobbyReason::EndgameOcr, "Lobby");
        // Simulate leftover Pablo chase history awaiting 6s clear in Lobby
        rt_d.cfg.chase_timer.enabled = true;
        rt_d.chase_timer.toggle_manual();
        rt_d.chase_timer.toggle_manual();
    }
    tr_d.tick(&dave, &ctx);
    // Inject live Hex first, then live from_intro Map second while Dave is still in Lobby!
    {
        let rt_d = dave.read_or_recover();
        rt_d.swf.push_test_inbound(SwfInboundEvent::Hex {
            from_peer_id: "bob-peer".into(),
            from_nick: "BobEco".into(),
            data: crate::swf::SwfHexWire {
                active: true,
                names: vec!["Plaything".into()],
                sent_ms: 8000,
            match_gen: 0,
            },
            from_snapshot: false,
        });
        rt_d.swf.push_test_inbound(SwfInboundEvent::Map {
            from_nick: "Alice".into(),
            data: crate::swf::SwfMapWire {
                name_en: "Coal Tower".into(),
                name_ru: String::new(),
                realm: "The MacMillan Estate".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 8500,
                from_intro: true,
        match_gen: 0,
            },
            from_snapshot: false,
        });
    }
    tr_d.tick(&dave, &ctx);
    // Dave spawns into match -> buffered Plaything MUST replay immediately!
    dave.write_or_recover()
        .match_state
        .observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
    tr_d.tick(&dave, &ctx);
    assert_eq!(
        dave.read_or_recover().hex.names_snapshot(),
        plaything_ru,
        "Live Hex buffered in Lobby before from_intro Map must survive and replay on spawn"
    );

    // 3. Bob cleanses his personal Plaything -> Alice & Carol clear cleanly!
    for i in 1..=10 {
        let t = now + Duration::from_secs(10) + Duration::from_millis(i * 400);
        let _ = bob.write_or_recover().hex.observe_positioned(t, HexSignal::AbsentWithHud, None);
    }
    assert!(!bob.read_or_recover().hex.is_locally_active());
    tr_b.tick(&bob, &ctx);
    assert!(
        wait(|| {
            tr_a.tick(&alice, &ctx);
            tr_c.tick(&carol, &ctx);
            !alice.read_or_recover().hex.is_active() && !carol.read_or_recover().hex.is_active()
        }),
        "Cleansing personal Plaything on Economy Mode Bob must clear it on Alice and Carol"
    );

    dave.write_or_recover().swf.leave();
    carol.write_or_recover().swf.leave();
    bob.write_or_recover().swf.leave();
    alice.write_or_recover().swf.leave();

    // 4. Real ocr_worker.rs path: Host Alice has a Match 2 HUD gap, Bob sends pre-map Plaything
    //    FIRST, THEN Alice executes `confirm_new_map_intro(intro_at)` + `map_from_intro = true`!
    //    Verify:
    //    (a) `confirm_new_map_intro` preserves Bob's post-floor remote Plaything on Alice,
    //    (b) `SwfSyncTracker::tick` does NOT call `clear_local_snapshot()` before `publish_map(from_intro=true)`,
    //    (c) Late-joining Erin receives BOTH the new intro Map AND Bob's pre-map Plaything!
    {
        let alice2 = make_peer("AliceIntro", false, Some("ECOP02"), None);
        assert!(wait(|| alice2.read_or_recover().swf.is_connected()));
        let port2 = alice2.read_or_recover().swf.snapshot().host_port;
        let bob2 = make_peer("BobUnk", true, None, Some((port2, "ECOP02".into())));
        assert!(wait(|| {
            bob2.read_or_recover().swf.is_connected()
                && alice2.read_or_recover().swf.snapshot().members.len() == 2
        }));
        let mut tr_a2 = SwfSyncTracker::default();
        let mut tr_b2 = SwfSyncTracker::default();
        let t_gap = Instant::now() - Duration::from_secs(6);
        let t_spawn = Instant::now() - Duration::from_secs(1);
        {
            let mut rt_a2 = alice2.write_or_recover();
            rt_a2.match_state.phase = MatchPhase::InMatch {
                entered_at: t_spawn,
                hud_kind: MatchHudKind::StrongFourSurv,
                recent_gap: Some((t_gap, t_spawn)),
            };
        }
        // Keep Bob in `MatchPhase::Unknown` (before HUD settles) to test BOTH Bug A-1 & Bug A-2!
        assert_eq!(bob2.read_or_recover().match_state.phase, MatchPhase::Unknown);
        tr_a2.tick(&alice2, &ctx);
        tr_b2.tick(&bob2, &ctx);

        // Bob detects Plaything in Unknown phase BEFORE Alice's Map Intro OCR finishes!
        assert!(bob2
            .write_or_recover()
            .hex
            .observe_positioned(Instant::now(), HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
        tr_b2.tick(&bob2, &ctx);
        assert!(
            wait(|| {
                tr_a2.tick(&alice2, &ctx);
                alice2.read_or_recover().hex.names_snapshot() == plaything_ru
            }),
            "Host Alice must receive Bob's pre-map Plaything before local intro OCR finishes"
        );

        // Now Alice's ocr_worker finishes reading Nostromo Wreckage -> calls REAL confirm_new_map_intro!
        let _ = audit_select_map(&alice2, "Nostromo Wreckage");
        {
            let mut rt_a2 = alice2.write_or_recover();
            let intro_at = Instant::now();
            assert!(rt_a2.is_new_match_intro(intro_at));
            rt_a2.confirm_new_map_intro(intro_at);
            rt_a2.match_state.map_observed_at = Some(intro_at);
            rt_a2.match_state.map_read_for_match = true;
            rt_a2.map_from_startup = false;
            rt_a2.map_from_intro = true;
        }
        assert_eq!(
            alice2.read_or_recover().hex.names_snapshot(),
            plaything_ru,
            "confirm_new_map_intro must preserve post-floor pre-map Plaything on Alice"
        );
        tr_a2.tick(&alice2, &ctx);
        // Bob (still in MatchPhase::Unknown!) receives Alice's from_intro Map -> MUST NOT wipe his
        // own Plaything or broadcast active=false!
        assert!(wait(|| {
            tr_b2.tick(&bob2, &ctx);
            bob2.read_or_recover().loaded_map.is_some() || bob2.read_or_recover().map_requests.pending
        }));
        tr_a2.tick(&alice2, &ctx);
        assert!(
            bob2.read_or_recover().hex.is_locally_active(),
            "Unknown-phase peer must preserve its own fresh pre-map Plaything on teammate from_intro Map"
        );

        // Late-joining Erin connects -> MUST receive BOTH Nostromo Wreckage AND Bob's Plaything!
        let erin = make_peer("ErinLate", true, None, Some((port2, "ECOP02".into())));
        let mut tr_e = SwfSyncTracker::default();
        assert!(wait(|| erin.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_e.tick(&erin, &ctx);
                let rt_e = erin.read_or_recover();
                rt_e.hex.names_snapshot() == plaything_ru
                    && (rt_e.loaded_map.is_some() || rt_e.map_requests.pending)
            }),
            "Late-joining Erin must receive BOTH Nostromo Wreckage and Bob's pre-map Plaything after confirm_new_map_intro"
        );

        // Also test Match 1 -> Match 2 with prev_map present on Host while Bob is in Unknown phase:
        // Alice sends a DIFFERENT from_intro Map (Coal Tower) -> Host wipes prev_map's old hexes,
        // and Unknown-phase Bob MUST immediately republish his live local Plaything!
        let _ = audit_select_map(&alice2, "Coal Tower");
        {
            let mut rt_a2 = alice2.write_or_recover();
            rt_a2.match_state.epoch = rt_a2.match_state.epoch.wrapping_add(1);
            rt_a2.match_state.map_read_for_match = true;
            rt_a2.map_from_intro = true;
        }
        tr_a2.tick(&alice2, &ctx);
        assert!(
            wait(|| {
                tr_b2.tick(&bob2, &ctx);
                tr_a2.tick(&alice2, &ctx);
                let note = bob2.read_or_recover().swf.last_event_note.clone();
                bob2.read_or_recover().hex.is_locally_active()
                    && alice2.read_or_recover().hex.names_snapshot() == plaything_ru
                    && (note.contains("Coal") || note.contains("Угольн"))
            }),
            "Unknown-phase Bob must preserve and republish live local Plaything even on prev_map -> new_map intro"
        );

        erin.write_or_recover().swf.leave();
        bob2.write_or_recover().swf.leave();
        alice2.write_or_recover().swf.leave();
    }

    // 5. Astra Finding #1 & #2 end-to-end via SwfSyncTracker:
    //    (a) Match 1 leaves Map A + stale Match 1 Perks cached (missed endgame).
    //        Economy Mode Bob transitions to Match 2 via HUD gap and detects pre-map Plaything
    //        (match_gen=2) BEFORE Alice's Map 2 intro. Alice publishes Map 2 intro (match_gen=2).
    //        Late-joining Carol connects IMMEDIATELY (without ticking Bob after Map 2!) ->
    //        Carol receives BOTH Map 2 AND Bob's Plaything, with ZERO stale Match 1 perks!
    //    (b) Host has local map detection + SWF perks sync ON, but SWF map sync OFF
    //        (`cfg.swf_sync_map = false`). On missed-endgame Match 3 local Map Intro, Host MUST
    //        still clear stale Match 2 perks from the room snapshot while preserving Match 3 Hex!
    {
        let alice3 = make_peer("AliceGen", false, Some("GENM03"), None);
        assert!(wait(|| alice3.read_or_recover().swf.is_connected()));
        let port3 = alice3.read_or_recover().swf.snapshot().host_port;
        let bob3 = make_peer("BobGen", true, None, Some((port3, "GENM03".into())));
        assert!(wait(|| {
            bob3.read_or_recover().swf.is_connected()
                && alice3.read_or_recover().swf.snapshot().members.len() == 2
        }));
        let mut tr_a3 = SwfSyncTracker::default();
        let mut tr_b3 = SwfSyncTracker::default();
        tr_a3.tick(&alice3, &ctx);
        tr_b3.tick(&bob3, &ctx);

        // Match 1: Alice publishes Coal Tower intro (gen=1) + Match 1 Perks (stays cached on missed endgame).
        let _ = audit_select_map(&alice3, "Coal Tower");
        {
            let mut rt_a = alice3.write_or_recover();
            rt_a.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, Instant::now());
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
            let m1_perks = crate::swf::SwfPerksWire {
                rows: vec![crate::swf::SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                    perk_bgs: [[80, 50, 100]; 4],
                    tab_names: vec!["StaleM1".into()],
                    is_obsession: false,
                }],
                sent_ms: 1000,
            };
            assert!(rt_a.tp.apply_swf_perks(&m1_perks, "Local"));
        }
        tr_a3.tick(&alice3, &ctx);
        assert!(wait(|| {
            tr_b3.tick(&bob3, &ctx);
            bob3.read_or_recover().loaded_map.is_some() || bob3.read_or_recover().map_requests.pending
        }));
        assert!(bob3.read_or_recover().tp.has_match_perks());

        // Match 2 starts after missed endgame (Map A + StaleM1 perks STILL cached on Host!).
        // Bob observes a new-match HUD gap -> stamps pre-map Plaything with match_gen=2!
        {
            let now_m2 = Instant::now();
            let mut rt_b = bob3.write_or_recover();
            rt_b.match_state.phase = MatchPhase::InMatch {
                entered_at: now_m2 + Duration::from_secs(4),
                hud_kind: MatchHudKind::StrongFourSurv,
                recent_gap: Some((now_m2 + Duration::from_millis(50), now_m2 + Duration::from_secs(4))),
            };
            assert!(rt_b.hex.observe_positioned(
                now_m2 + Duration::from_secs(4),
                HexSignal::Present,
                Some(&hex_pages("HEX: PLAYTHING")),
            ));
        }
        tr_b3.tick(&bob3, &ctx);
        assert!(wait(|| {
            tr_a3.tick(&alice3, &ctx);
            alice3.read_or_recover().hex.names_snapshot() == plaything_ru
        }));

        // Alice finishes Match 2 intro OCR for Nostromo Wreckage (gen=2).
        // Do NOT tick Bob again before Carol joins -> proves transport preserved gen=2 Plaything atomically!
        let _ = audit_select_map(&alice3, "Nostromo Wreckage");
        {
            let now_a2 = Instant::now();
            let mut rt_a = alice3.write_or_recover();
            rt_a.match_state.phase = MatchPhase::InMatch {
                entered_at: now_a2,
                hud_kind: MatchHudKind::StrongFourSurv,
                recent_gap: Some((now_a2 - Duration::from_secs(5), now_a2)),
            };
            rt_a.confirm_new_map_intro(now_a2);
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a3.tick(&alice3, &ctx);
        std::thread::sleep(Duration::from_millis(60));

        let carol3 = make_peer("CarolImm", true, None, Some((port3, "GENM03".into())));
        let mut tr_c3 = SwfSyncTracker::default();
        assert!(wait(|| carol3.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_c3.tick(&carol3, &ctx);
                let rt_c = carol3.read_or_recover();
                rt_c.hex.names_snapshot() == plaything_ru
                    && (rt_c.loaded_map.is_some() || rt_c.map_requests.pending)
            }),
            "Immediate late joiner Carol must receive Match 2 Map + Bob's gen=2 Plaything without waiting for Bob to republish"
        );
        assert!(
            !carol3.read_or_recover().tp.has_match_perks(),
            "Match 2 intro must clear stale Match 1 perks before Carol joins"
        );

        // (b) Finding #2: Disable SWF map sync on Host (`swf_sync_map = false`), seed Match 2 perks,
        //     have Bob publish a Match 3 pre-map Hex (gen=3), then trigger local Match 3 Map Intro on Host ->
        //     Host MUST clear Match 2 stale perks from snapshot while keeping Bob's Match 3 Hex!
        {
            let mut rt_a = alice3.write_or_recover();
            rt_a.cfg.swf_sync_map = false;
            let m2_perks = crate::swf::SwfPerksWire {
                rows: vec![crate::swf::SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_survivor_kindred".into()), None, None, None],
                    perk_bgs: [[80, 50, 100]; 4],
                    tab_names: vec!["StaleM2".into()],
                    is_obsession: false,
                }],
                sent_ms: 3000,
            };
            assert!(rt_a.tp.apply_swf_perks(&m2_perks, "Local"));
        }
        tr_a3.tick(&alice3, &ctx);
        // Let Bob receive Map 2 (gen=2) first so his Match 3 transition stamps gen=3.
        assert!(wait(|| {
            tr_b3.tick(&bob3, &ctx);
            bob3.read_or_recover().tp.has_match_perks()
        }));
        {
            let mut rt_b = bob3.write_or_recover();
            rt_b.match_state.advance_match();
            rt_b.hex.clear();
            assert!(rt_b.hex.observe_positioned(
                Instant::now(),
                HexSignal::Present,
                Some(&hex_pages("HEX: DEVOUR HOPE")),
            ));
        }
        tr_b3.tick(&bob3, &ctx);
        let devour_en: Vec<String> = vec!["Devour Hope".to_string()];
        assert!(wait(|| {
            tr_a3.tick(&alice3, &ctx);
            alice3.read_or_recover().hex.names_snapshot() == devour_en
        }));

        // Host detects local Match 3 Map Intro with `swf_sync_map == false`!
        let _ = audit_select_map(&alice3, "Coal Tower");
        {
            let now_a3 = Instant::now();
            let mut rt_a = alice3.write_or_recover();
            rt_a.match_state.phase = MatchPhase::InMatch {
                entered_at: now_a3,
                hud_kind: MatchHudKind::StrongFourSurv,
                recent_gap: Some((now_a3 - Duration::from_secs(5), now_a3)),
            };
            rt_a.confirm_new_map_intro(now_a3);
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a3.tick(&alice3, &ctx);
        std::thread::sleep(Duration::from_millis(60));

        // Late-joining Dave connects -> MUST receive Bob's Match 3 Devour Hope, and ZERO stale Match 2 perks!
        let dave3 = make_peer("DaveNoMapSync", true, None, Some((port3, "GENM03".into())));
        let mut tr_d3 = SwfSyncTracker::default();
        assert!(wait(|| dave3.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_d3.tick(&dave3, &ctx);
                dave3.read_or_recover().hex.names_snapshot() == devour_en
            }),
            "Local intro with swf_sync_map=false must preserve current-match gen=3 Hex for late joiners"
        );
        assert!(
            !dave3.read_or_recover().tp.has_match_perks(),
            "Local intro with swf_sync_map=false MUST clear stale previous-match perks from room snapshot!"
        );

        dave3.write_or_recover().swf.leave();
        carol3.write_or_recover().swf.leave();
        bob3.write_or_recover().swf.leave();
        alice3.write_or_recover().swf.leave();
    }
}

#[test]
fn swf_review_concurrent_intro_and_lobby_join_pre_map_hex() {
    use crate::hex_tracker::HexSignal;
    use crate::match_state::{HudObservation, LobbyReason, MatchHudKind, MatchPhase};
    use crate::vision::OcrLine;

    let ctx = egui::Context::default();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(&root);
    let make_peer = |nick: &str, economy: bool, host_code: Option<&str>, connect: Option<(u16, String)>| {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.map_auto_detect = true;
        cfg.pablo_hex_tracker = true;
        cfg.tp_enabled = true;
        cfg.swf_sync_map = true;
        cfg.swf_sync_hex = true;
        cfg.swf_sync_perks = true;
        cfg.swf_economy_mode = economy;
        let mut rt = SharedRuntime::new(cfg, &root, catalog.clone(), None);
        rt.dbd_running = true;
        rt.dbd_foreground = true;
        if let Some(code) = host_code {
            rt.swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, nick.into(), Some(code.into()))
                .unwrap();
        } else if let Some((port, code)) = connect {
            rt.swf.join_direct("127.0.0.1".into(), port, code, nick.into());
        }
        Arc::new(RwLock::new(rt))
    };
    fn wait(mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        false
    }
    let hex_pages = |title: &str| {
        vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
            OcrLine { text: title.into(), bounds: (40.0, 46.0, 240.0, 68.0) },
        ]]
    };
    let plaything = vec!["Plaything".to_string()];

    // Case 1A: Host has swf_sync_map=false while Guest Bob publishes Match 1 Plaything + Coal Tower intro (gen=1).
    // When Host's own local Match 1 Map Intro finishes 100ms later, Host MUST NOT wipe Bob's Match 1 Map & Plaything!
    {
        let alice = make_peer("AliceNoMapSync", false, Some("REV1A0"), None);
        alice.write_or_recover().cfg.swf_sync_map = false;
        assert!(wait(|| alice.read_or_recover().swf.is_connected()));
        let port = alice.read_or_recover().swf.snapshot().host_port;
        let bob = make_peer("BobScanner", false, None, Some((port, "REV1A0".into())));
        assert!(wait(|| {
            bob.read_or_recover().swf.is_connected()
                && alice.read_or_recover().swf.snapshot().members.len() == 2
        }));
        let mut tr_a = SwfSyncTracker::default();
        let mut tr_b = SwfSyncTracker::default();
        let now = Instant::now();
        alice.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        bob.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        tr_a.tick(&alice, &ctx);
        tr_b.tick(&bob, &ctx);

        // Bob detects Plaything (gen=1) then publishes Coal Tower intro (gen=1).
        assert!(bob.write_or_recover().hex.observe_positioned(now, HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
        tr_b.tick(&bob, &ctx);
        assert!(wait(|| {
            tr_a.tick(&alice, &ctx);
            alice.read_or_recover().hex.names_snapshot() == plaything
        }));
        let _ = audit_select_map(&bob, "Coal Tower");
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.match_state.map_read_for_match = true;
            rt_b.map_from_startup = false;
            rt_b.map_from_intro = true;
        }
        tr_b.tick(&bob, &ctx);
        // Let Host Alice receive Bob's live from_intro Map (even though Alice has swf_sync_map=false).
        assert!(wait(|| {
            tr_a.tick(&alice, &ctx);
            alice.read_or_recover().swf.diag_summary().rx_filtered >= 1
        }));

        // Now Host Alice finishes her OWN local Match 1 Map Intro OCR -> MUST NOT wipe Bob's Match 1 Map & Plaything!
        let _ = audit_select_map(&alice, "Coal Tower");
        {
            let t_intro = Instant::now();
            let mut rt_a = alice.write_or_recover();
            rt_a.confirm_new_map_intro(t_intro);
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a.tick(&alice, &ctx);
        std::thread::sleep(Duration::from_millis(60));

        let carol = make_peer("CarolLate1A", true, None, Some((port, "REV1A0".into())));
        {
            let mut rt_c = carol.write_or_recover();
            rt_c.loaded_map = None;
            rt_c.map_from_startup = false;
        }
        let mut tr_c = SwfSyncTracker::default();
        assert!(wait(|| carol.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_c.tick(&carol, &ctx);
                let rt_c = carol.read_or_recover();
                rt_c.hex.names_snapshot() == plaything
                    && (rt_c.loaded_map.is_some() || rt_c.map_requests.pending)
            }),
            "Host local same-match intro with swf_sync_map=false must NOT wipe teammate's Match 1 Map & Plaything!"
        );
        carol.write_or_recover().swf.leave();
        bob.write_or_recover().swf.leave();
        alice.write_or_recover().swf.leave();
    }

    // Case 1B: Two full-scanners both have swf_sync_map=true; Carol (Economy) publishes pre-map Plaything (gen=1).
    // Alice publishes Coal Tower intro (gen=1); Bob receives it, then 50ms later Bob's own local intro resolves a
    // different map variant / unavailable_name -> Bob MUST keep match_gen=1 (not bump to 2), preserving Carol's Plaything!
    {
        let alice = make_peer("AliceScan1B", false, Some("REV1B0"), None);
        assert!(wait(|| alice.read_or_recover().swf.is_connected()));
        let port = alice.read_or_recover().swf.snapshot().host_port;
        let bob = make_peer("BobScan1B", false, None, Some((port, "REV1B0".into())));
        let carol = make_peer("CarolEco1B", true, None, Some((port, "REV1B0".into())));
        assert!(wait(|| {
            bob.read_or_recover().swf.is_connected()
                && carol.read_or_recover().swf.is_connected()
                && alice.read_or_recover().swf.snapshot().members.len() == 3
        }));
        let mut tr_a = SwfSyncTracker::default();
        let mut tr_b = SwfSyncTracker::default();
        let mut tr_c = SwfSyncTracker::default();
        let now = Instant::now();
        alice.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        bob.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        carol.write_or_recover().match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        tr_a.tick(&alice, &ctx);
        tr_b.tick(&bob, &ctx);
        tr_c.tick(&carol, &ctx);

        // Carol publishes Match 1 pre-map Plaything (gen=1).
        assert!(carol.write_or_recover().hex.observe_positioned(now, HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
        tr_c.tick(&carol, &ctx);
        assert!(wait(|| {
            tr_a.tick(&alice, &ctx);
            alice.read_or_recover().hex.names_snapshot() == plaything
        }));

        // Alice finishes Match 1 intro OCR -> publishes Coal Tower (gen=1).
        let _ = audit_select_map(&alice, "Coal Tower");
        {
            let mut rt_a = alice.write_or_recover();
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a.tick(&alice, &ctx);
        assert!(wait(|| {
            tr_b.tick(&bob, &ctx);
            bob.read_or_recover().loaded_map.is_some() || bob.read_or_recover().map_requests.pending
        }));

        // Bob's local intro OCR finishes right after with a different variant / unavailable_name ->
        // MUST NOT bump match_gen to 2 and wipe Carol's gen=1 Plaything from Host snapshot!
        {
            let t_intro = Instant::now();
            let mut rt_b = bob.write_or_recover();
            rt_b.confirm_new_map_intro(t_intro);
            rt_b.loaded_map = None;
            rt_b.map_requests.pending = false;
            rt_b.unavailable_map_name = Some("Coal Tower II".into());
            rt_b.match_state.map_read_for_match = true;
            rt_b.map_from_startup = false;
            rt_b.map_from_intro = true;
        }
        tr_b.tick(&bob, &ctx);
        std::thread::sleep(Duration::from_millis(80));
        // Do NOT tick Carol after Bob's second intro -> proves Host snapshot itself preserved Carol's Plaything!
        let dave = make_peer("DaveLate1B", true, None, Some((port, "REV1B0".into())));
        let mut tr_d = SwfSyncTracker::default();
        assert!(wait(|| dave.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_d.tick(&dave, &ctx);
                dave.read_or_recover().hex.names_snapshot() == plaything
            }),
            "Second peer's same-match intro with variant name must reuse match_gen=1 and preserve Carol's Plaything!"
        );
        dave.write_or_recover().swf.leave();
        carol.write_or_recover().swf.leave();
        bob.write_or_recover().swf.leave();
        alice.write_or_recover().swf.leave();
    }

    // Case 2: Match 1 leaves Map A (gen=1) cached after missed endgame. Economy Mode Bob JOINS the room
    // while in Confirmed Lobby, receives skipped Match 1 snapshot Map A, loads into Match 2 (Lobby -> InMatch,
    // which has recent_gap=None and no epoch bump!), and detects personal Plaything BEFORE Alice's Match 2 intro ->
    // Bob MUST stamp Plaything with gen=2 so immediate late joiner Carol gets BOTH Map 2 AND Plaything!
    {
        let alice = make_peer("AliceLobby2", false, Some("REV2L0"), None);
        assert!(wait(|| alice.read_or_recover().swf.is_connected()));
        let port = alice.read_or_recover().swf.snapshot().host_port;
        let mut tr_a = SwfSyncTracker::default();
        let now = Instant::now();
        let _ = audit_select_map(&alice, "Coal Tower");
        {
            let mut rt_a = alice.write_or_recover();
            rt_a.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a.tick(&alice, &ctx);
        std::thread::sleep(Duration::from_millis(60));

        // Bob joins while in Confirmed Lobby (most common real-world SWF flow!)
        let bob = make_peer("BobLobby2", true, None, Some((port, "REV2L0".into())));
        bob.write_or_recover().enter_lobby_and_cleanup(now, LobbyReason::EndgameOcr, "Lobby");
        assert!(wait(|| {
            bob.read_or_recover().swf.is_connected()
                && alice.read_or_recover().swf.snapshot().members.len() == 2
        }));
        let mut tr_b = SwfSyncTracker::default();
        // Let Bob process Welcome snapshot containing stale Match 1 Map A (gen=1, skipped in Lobby).
        assert!(wait(|| {
            tr_b.tick(&bob, &ctx);
            bob.read_or_recover().swf.diag_summary().rx_filtered >= 1
        }));

        // Match 2 starts: Bob transitions Lobby -> InMatch (no recent_gap, no epoch bump!) and gets Plaything!
        let t_m2 = Instant::now();
        {
            let mut rt_b = bob.write_or_recover();
            rt_b.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, t_m2);
            assert!(rt_b.hex.observe_positioned(t_m2, HexSignal::Present, Some(&hex_pages("HEX: PLAYTHING"))));
        }
        tr_b.tick(&bob, &ctx);
        assert!(wait(|| {
            tr_a.tick(&alice, &ctx);
            alice.read_or_recover().hex.names_snapshot() == plaything
        }));

        // Alice finishes Match 2 intro OCR (Nostromo Wreckage, gen=2) — do NOT tick Bob after!
        let _ = audit_select_map(&alice, "Nostromo Wreckage");
        {
            let now_a2 = Instant::now();
            let mut rt_a = alice.write_or_recover();
            rt_a.match_state.phase = MatchPhase::InMatch {
                entered_at: now_a2,
                hud_kind: MatchHudKind::StrongFourSurv,
                recent_gap: Some((now_a2 - Duration::from_secs(5), now_a2)),
            };
            rt_a.confirm_new_map_intro(now_a2);
            rt_a.match_state.map_read_for_match = true;
            rt_a.map_from_startup = false;
            rt_a.map_from_intro = true;
        }
        tr_a.tick(&alice, &ctx);
        std::thread::sleep(Duration::from_millis(60));

        let carol = make_peer("CarolLate2", true, None, Some((port, "REV2L0".into())));
        let mut tr_c = SwfSyncTracker::default();
        assert!(wait(|| carol.read_or_recover().swf.is_connected()));
        assert!(
            wait(|| {
                tr_c.tick(&carol, &ctx);
                let rt_c = carol.read_or_recover();
                rt_c.hex.names_snapshot() == plaything
                    && (rt_c.loaded_map.is_some() || rt_c.map_requests.pending)
            }),
            "Guest joining in Confirmed Lobby before Match 2 must tag pre-map Plaything as gen=2 so it survives Match 2 intro for late joiners!"
        );
        carol.write_or_recover().swf.leave();
        bob.write_or_recover().swf.leave();
        alice.write_or_recover().swf.leave();
    }
}

#[test]
fn hex_worker_detects_back_to_back_crimson_noed_and_runs_stage2_for_second_hex() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct MockOcr {
        clock: Rc<Cell<Instant>>,
        stage1_calls: usize,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
        stage2_pages: Vec<Vec<OcrLine>>,
    }

    impl HexOcrBackend for MockOcr {
        fn reset(&mut self) {}
        fn ensure_ready(&mut self) -> bool {
            false
        }
        fn is_using_builtin(&self) -> bool {
            false
        }
        fn recognize_stage1(
            &mut self,
            _roi: &Frame,
            _mask_only: bool,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage1_calls += 1;
            let _ = self.clock.get();
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            self.stage2_pages.clone()
        }
    }

    let make_strip = |y_shift: u32, at: Instant| -> Frame {
        let strip_w = hex_strip_width(1920, 1080) as u32;
        let strip_h = 1080u32;
        let mut bgra = vec![28u8; (strip_w * strip_h * 4) as usize];
        // Crisp white toast letters + right-column crimson ring inside hex_notice_region.
        let y0 = 140 + y_shift;
        for ch in 0..7u32 {
            let lx0 = 260 + ch * 16;
            for y in y0..(y0 + 16) {
                for x in lx0..(lx0 + 10) {
                    if x < strip_w && (y < y0 + 4 || y >= y0 + 12 || x < lx0 + 4) {
                        let off = ((y * strip_w + x) * 4) as usize;
                        bgra[off] = 235;
                        bgra[off + 1] = 235;
                        bgra[off + 2] = 238;
                        bgra[off + 3] = 255;
                    }
                }
            }
        }
        let cy = (y0 + 8) as i32;
        let cx = strip_w as i32 - 95;
        for y in (cy - 15).max(0)..=(cy + 15) {
            for x in (cx - 15).max(0)..=(cx + 15) {
                let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                if (9 * 9..=13 * 13).contains(&d2) {
                    let off = ((y as u32 * strip_w + x as u32) * 4) as usize;
                    bgra[off] = 24;
                    bgra[off + 1] = 28;
                    bgra[off + 2] = 210;
                    bgra[off + 3] = 255;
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

    // 1. Back-to-back crimson toast: `BROKEN` / red score toast at t=0 sets `prev_has_crimson=true`,
    //    then 550ms later NOED `EXPOSED` toast shifts the notice signature -> MUST scan promptly
    //    at 550ms (instead of waiting 1500ms) and detect NOED!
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
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: vec![vec![OcrLine {
                text: "BROKEN".into(),
                bounds: (390.0, 108.0, 470.0, 124.0),
            }]],
            stage2_pages: Vec::new(),
        };

        let f1 = make_strip(0, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob {
                revision: rev,
                frame: f1,
                vp,
                scale: 100,
                match_hud_recent: true,
                verified_hud: true,
                masked_rects: Vec::new(),
            },
            &det,
            &mut ocr,
            &shared,
            &ctx,
            || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);

        // 550ms later, NOED stacks below BROKEN (changed signature while crimson accent stays active).
        clock.set(clock.get() + Duration::from_millis(550));
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 148.0, 471.0, 159.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 176.0, 433.0, 185.0) },
        ]];
        let f2 = make_strip(48, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob {
                revision: rev,
                frame: f2,
                vp,
                scale: 100,
                match_hud_recent: true,
                verified_hud: true,
                masked_rects: Vec::new(),
            },
            &det,
            &mut ocr,
            &shared,
            &ctx,
            || c2.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "changed crimson toast 550ms after BROKEN must trigger Stage 1 OCR instead of waiting 1500ms"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["No One Escapes Death".to_string()]
        );
    }

    // 2. Second Hex (NOED while Ruin is already named) or toast-first NOED when Stage 1 misses the
    //    header over a bright background -> Stage 2 enhanced fallback MUST run on crimson rising edge!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let t0 = Instant::now();
        shared.write_or_recover().hex.observe_positioned(
            t0,
            crate::hex_tracker::HexSignal::Present,
            Some(&[vec![
                OcrLine { text: "CURSED".into(), bounds: (405.0, 86.0, 471.0, 97.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 114.0, 433.0, 123.0) },
            ]]),
        );
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(t0 + Duration::from_secs(30)));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            clock: Rc::clone(&clock),
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: Vec::new(), // Stage 1 missed both header and subtitle on bright map
            stage2_pages: vec![vec![
                OcrLine { text: "EXPOSED".into(), bounds: (395.0, 20.0, 471.0, 31.0) },
                OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 48.0, 433.0, 57.0) },
            ]],
        };

        let f_noed = make_strip(0, clock.get());
        let c = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob {
                revision: rev,
                frame: f_noed,
                vp,
                scale: 100,
                match_hud_recent: true,
                verified_hud: true,
                masked_rects: Vec::new(),
            },
            &det,
            &mut ocr,
            &shared,
            &ctx,
            || c.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        assert_eq!(
            ocr.stage2_calls, 1,
            "crimson rising edge for a 2nd Hex (NOED while Ruin is named) must still run Stage 2 fallback when Stage 1 misses the header"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()]
        );
    }

    // 3. Back-to-back crimson NOED stacking 550ms after BROKEN (where `crimson_pending` was ALREADY
    //    consumed by BROKEN!) when Stage 1 misses the header on a bright map -> Stage 2 MUST run!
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
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: vec![vec![OcrLine {
                text: "BROKEN".into(),
                bounds: (390.0, 108.0, 470.0, 124.0),
            }]],
            stage2_pages: Vec::new(),
        };

        let f1 = make_strip(0, clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob {
                revision: rev,
                frame: f1,
                vp,
                scale: 100,
                match_hud_recent: true,
                verified_hud: true,
                masked_rects: Vec::new(),
            },
            &det,
            &mut ocr,
            &shared,
            &ctx,
            || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        let stage2_after_broken = ocr.stage2_calls;

        // 550ms later, NOED stacks below BROKEN (changed crimson signature, crimson_pending == false).
        // Stage 1 misses the header over bright background -> Stage 2 must run and resolve NOED!
        clock.set(clock.get() + Duration::from_millis(550));
        ocr.stage1_pages.clear();
        ocr.stage2_pages = vec![vec![
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 20.0, 471.0, 31.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 48.0, 433.0, 57.0) },
        ]];
        let f2 = make_strip(48, clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob {
                revision: rev,
                frame: f2,
                vp,
                scale: 100,
                match_hud_recent: true,
                verified_hud: true,
                masked_rects: Vec::new(),
            },
            &det,
            &mut ocr,
            &shared,
            &ctx,
            || c2.get(),
        );
        assert_eq!(ocr.stage1_calls, 2);
        assert_eq!(
            ocr.stage2_calls,
            stage2_after_broken + 1,
            "changed crimson toast after BROKEN must still invoke Stage 2 fallback when Stage 1 misses header"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["No One Escapes Death".to_string()]
        );
    }
}

#[test]
fn hex_worker_astra_audit_late_silver_retry_and_white_gold_noed() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct MockOcr {
        stage1_calls: usize,
        stage1_mask_only: Vec<bool>,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
        stage2_pages: Vec<Vec<OcrLine>>,
    }

    impl HexOcrBackend for MockOcr {
        fn reset(&mut self) {}
        fn ensure_ready(&mut self) -> bool {
            false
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
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            self.stage2_pages.clone()
        }
    }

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
    let strip_w = hex_strip_width(1920, 1080) as u32;
    let strip_h = 1080u32;

    let make_exposed_strip =
        |with_silver_subtitle: bool, ring_kind: &str, at: Instant| -> Frame {
            let mut bgra = vec![28u8; (strip_w * strip_h * 4) as usize];
            // White `EXPOSED` header at screen y = 120..134 (inside notice_roi y = 32..528)
            for ch in 0..7u32 {
                let lx0 = 360 + ch * 14;
                for y in 120..134u32 {
                    for x in lx0..(lx0 + 9) {
                        if x < strip_w && (y < 123 || y >= 131 || x < lx0 + 3) {
                            let off = ((y * strip_w + x) * 4) as usize;
                            bgra[off] = 235;
                            bgra[off + 1] = 235;
                            bgra[off + 2] = 238;
                            bgra[off + 3] = 255;
                        }
                    }
                }
            }
            if with_silver_subtitle {
                // Muted silver RGB(130,130,130) `HEX: NO ONE ESCAPES DEATH` subtitle at y = 148..158
                for ch in 0..14u32 {
                    let lx0 = 200 + ch * 15;
                    for y in 148..158u32 {
                        for x in lx0..(lx0 + 10) {
                            if x < strip_w && (y < 151 || y >= 155 || x < lx0 + 3) {
                                let off = ((y * strip_w + x) * 4) as usize;
                                bgra[off] = 130;
                                bgra[off + 1] = 130;
                                bgra[off + 2] = 130;
                                bgra[off + 3] = 255;
                            }
                        }
                    }
                }
            }
            if ring_kind != "none" {
                let cy = 132i32;
                let cx = strip_w as i32 - 95;
                for y in (cy - 15).max(0)..=(cy + 15) {
                    for x in (cx - 15).max(0)..=(cx + 15) {
                        let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                        if (9 * 9..=13 * 13).contains(&d2) {
                            let off = ((y as u32 * strip_w + x as u32) * 4) as usize;
                            if ring_kind == "crimson" {
                                bgra[off] = 24;
                                bgra[off + 1] = 28;
                                bgra[off + 2] = 210;
                            } else {
                                // Gold/amber status ring (no crimson!)
                                bgra[off] = 36;
                                bgra[off + 1] = 178;
                                bgra[off + 2] = 228;
                            }
                            bgra[off + 3] = 255;
                        }
                    }
                }
            }
            Frame::from_bgra_at(strip_w, strip_h, bgra, 1920 - strip_w as i32, 0, at)
        };

    // 1. Item 3 (late-appearing muted silver RGB(130,130,130) subtitle + bounded delayed retry):
    //    (a) Ruin is already named; EXPOSED appears 1 frame before silver subtitle fades in ->
    //        next frame with silver subtitle flips signature and resolves NOED!
    //    (b) Even if signature stays identical (e.g. subtitle appeared too faint on frame 1),
    //        ONE bounded delayed retry (~850ms) runs and resolves NOED, while a persistently
    //        unresolved BROKEN toast runs at most 1 retry (2 calls total, never looping endlessly)!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let t0 = Instant::now();
        shared.write_or_recover().hex.observe_positioned(
            t0,
            crate::hex_tracker::HexSignal::Present,
            Some(&[vec![
                OcrLine { text: "CURSED".into(), bounds: (405.0, 86.0, 471.0, 97.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 114.0, 433.0, 123.0) },
            ]]),
        );
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(t0 + Duration::from_secs(30)));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![OcrLine {
                text: "EXPOSED".into(),
                bounds: (395.0, 86.0, 471.0, 97.0),
            }]],
            stage2_pages: Vec::new(),
        };

        // Frame 1: EXPOSED alone (before silver subtitle fades in) -> runs Stage 1 + Stage 2, misses NOED.
        let f1 = make_exposed_strip(false, "crimson", clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);

        // Frame 2 (+550ms): silver RGB(130,130,130) subtitle fades in -> signature MUST change & resolve NOED!
        clock.set(clock.get() + Duration::from_millis(550));
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 86.0, 471.0, 97.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 114.0, 433.0, 123.0) },
        ]];
        let f2 = make_exposed_strip(true, "crimson", clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f2, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c2.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "late-appearing RGB(130) silver subtitle must flip signature and re-trigger OCR"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()]
        );
    }

    // 1b. Bounded delayed retry on identical unresolved crimson toast (~850ms): resolves NOED on
    //     retry, AND never loops endlessly on an unresolved static BROKEN toast!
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
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![OcrLine {
                text: "BROKEN".into(),
                bounds: (395.0, 86.0, 471.0, 97.0),
            }]],
            stage2_pages: Vec::new(),
        };

        // t=0: unresolved crimson toast -> runs once (call 1)
        let f0 = make_exposed_strip(false, "crimson", clock.get());
        let c0 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f0, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c0.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);

        // t=+400ms: identical frame before delayed retry window -> 0 extra calls
        clock.set(clock.get() + Duration::from_millis(400));
        let f_mid = make_exposed_strip(false, "crimson", clock.get());
        let cm = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_mid, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || cm.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);

        // t=+900ms: identical unresolved crimson frame -> ONE bounded delayed retry fires (call 2)!
        clock.set(clock.get() + Duration::from_millis(500));
        let f_retry = make_exposed_strip(false, "crimson", clock.get());
        let cr = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_retry, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || cr.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "unresolved crimson toast must allow one bounded delayed retry around 850ms"
        );

        // t=+2500ms, +5000ms, +8000ms: still identical unresolved toast -> NEVER loops endlessly!
        for _ in 0..3 {
            clock.set(clock.get() + Duration::from_millis(2500));
            let f_static = make_exposed_strip(false, "crimson", clock.get());
            let cs = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f_static, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &ctx, || cs.get(),
            );
        }
        assert_eq!(
            ocr.stage1_calls, 2,
            "bounded crimson retry must fire at most once per unresolved toast"
        );
    }

    // 1c. Stacked toast where Toast 1 (`CURSED` + `HEX: RUIN`) resolves on Frame 1 (`applied=true`)
    //     while Toast 2 (`EXPOSED` at y=198) is still unresolved (Stage 2 gets 1 crop, finds nothing):
    //     MUST STILL schedule the one bounded +850ms delayed retry and resolve NOED on retry!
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
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
                OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            ]],
            stage2_pages: Vec::new(),
        };

        let f0 = make_exposed_strip(false, "crimson", clock.get());
        let c0 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f0, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c0.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        assert_eq!(ocr.stage2_calls, 1);
        assert_eq!(shared.read_or_recover().hex.names_snapshot(), vec!["Погибель (Ruin)".to_string()]);

        // +900ms: identical frame signature, NOED subtitle finishes fading in -> delayed retry fires!
        clock.set(clock.get() + Duration::from_millis(900));
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
            OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 224.0, 433.0, 236.0) },
        ]];
        let f1 = make_exposed_strip(false, "crimson", clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "resolved Toast 1 must NOT cancel delayed retry for an unresolved stacked EXPOSED toast"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()]
        );
    }

    // 2. Item 6: White/gold EXPOSED + muted silver HEX: NO ONE ESCAPES DEATH (ZERO crimson pixels!)
    //    with an already-named Hex (Ruin) MUST run full OCR (`mask_only=false`) in normal mode AND
    //    MUST NOT be skipped in SWF Economy Mode, while staying 0 OCR on unchanged frames!
    for economy in [false, true] {
        let host = runtime();
        let target = runtime();
        let t0 = Instant::now();
        {
            let mut rt = target.write_or_recover();
            rt.dbd_foreground = true;
            rt.cfg.pablo_hex_tracker = true;
            rt.cfg.swf_sync_hex = true;
            rt.cfg.swf_economy_mode = economy;
            rt.hex.observe_positioned(
                t0,
                crate::hex_tracker::HexSignal::Present,
                Some(&[vec![
                    OcrLine { text: "CURSED".into(), bounds: (405.0, 86.0, 471.0, 97.0) },
                    OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 114.0, 433.0, 123.0) },
                ]]),
            );
        }
        if economy {
            {
                let mut h = host.write_or_recover();
                h.cfg.swf_economy_mode = false;
                h.cfg.swf_sync_hex = true;
                h.cfg.pablo_hex_tracker = true;
                h.swf.set_local_presence(true, true, true);
            }
            let invite = host
                .write_or_recover()
                .swf
                .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("WGNOED".into()))
                .unwrap();
            {
                let mut g = target.write_or_recover();
                g.swf.set_local_presence(false, false, true);
                g.swf.join_auto(&invite, "", "BobEco".into()).unwrap();
            }
            let wait_start = Instant::now();
            while wait_start.elapsed() < Duration::from_secs(3) {
                if target.read_or_recover().swf.has_remote_hex_scanner() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            assert!(target.read_or_recover().swf.has_remote_hex_scanner());
        }
        let rev = {
            let rt = target.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(t0 + Duration::from_secs(30)));
        let mut state = HexWorkerState::default();
        let mut ocr = MockOcr {
            stage1_calls: 0,
            stage1_mask_only: Vec::new(),
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "EXPOSED".into(), bounds: (395.0, 86.0, 471.0, 97.0) },
                OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 114.0, 433.0, 123.0) },
            ]],
            stage2_pages: Vec::new(),
        };

        // White/gold EXPOSED + silver subtitle (NO crimson ring at all, gold ring only!)
        let f_wg = make_exposed_strip(true, "gold", clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_wg, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &target, &ctx, || c1.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 1,
            "white/gold EXPOSED + silver NOED (economy={economy}) must trigger Stage 1 OCR even when Ruin is already named"
        );
        assert_eq!(
            ocr.stage1_mask_only,
            vec![false],
            "white/gold status toast (economy={economy}) must not bypass Built-in/Pass 2 via mask_only=true"
        );
        assert_eq!(
            target.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()]
        );

        // Unchanged frame 3s later -> 0 extra OCR calls!
        clock.set(clock.get() + Duration::from_secs(3));
        let f_same = make_exposed_strip(true, "gold", clock.get());
        let c2 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_same, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &target, &ctx, || c2.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 1,
            "unchanged white/gold status toast (economy={economy}) must run 0 steady-state OCR calls"
        );
        if economy {
            target.write_or_recover().swf.leave();
            host.write_or_recover().swf.leave();
        }
    }
}

#[test]
fn builtin_ecoqos_slow_ocr_commits_hex_and_never_deadlocks_present_streak() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct BuiltinMockOcr {
        clock: Rc<Cell<Instant>>,
        stage1_delay: Duration,
        stage2_delay: Duration,
        stage1_calls: usize,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
        stage2_pages: Vec<Vec<OcrLine>>,
    }

    impl HexOcrBackend for BuiltinMockOcr {
        fn reset(&mut self) {}
        fn ensure_ready(&mut self) -> bool {
            false
        }
        fn is_using_builtin(&self) -> bool {
            true
        }
        fn recognize_stage1(
            &mut self,
            _roi: &Frame,
            _mask_only: bool,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage1_calls += 1;
            self.clock.set(self.clock.get() + self.stage1_delay);
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            self.clock.set(self.clock.get() + self.stage2_delay);
            self.stage2_pages.clone()
        }
    }

    let make_cursed_strip = |with_cursed: bool, toast_shift: Option<u32>, at: Instant| -> Frame {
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
        if let Some(shift) = toast_shift {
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

    // Case A: Built-in EcoQoS PaddleOCR takes 3400ms (>2400ms WinRT budget, <=7500ms Built-in budget)
    // and resolves HEX: RUIN -> MUST commit instead of silently dropping as stale!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = BuiltinMockOcr {
            clock: Rc::clone(&clock),
            stage1_delay: Duration::from_millis(3400),
            stage2_delay: Duration::ZERO,
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (40.0, 20.0, 160.0, 42.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (40.0, 46.0, 200.0, 68.0) },
            ]],
            stage2_pages: Vec::new(),
        };
        let f1 = make_cursed_strip(true, Some(0), clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(ocr.stage1_calls, 1);
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string()],
            "Built-in EcoQoS OCR taking 3400ms in the same match revision must commit resolved Hex"
        );
    }

    // Case B: Unreadable toast + persistent Cursed icon where EVERY frame triggers a 3400ms Built-in OCR:
    // `present_streak` MUST bridge the blocking OCR elapsed time and confirm icon-only active by Frame 3
    // instead of deadlocking at count=1 forever!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = BuiltinMockOcr {
            clock: Rc::clone(&clock),
            stage1_delay: Duration::from_millis(3400),
            stage2_delay: Duration::ZERO,
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: Vec::new(),
            stage2_pages: Vec::new(),
        };
        for step in 0..3u32 {
            if step > 0 {
                clock.set(clock.get() + Duration::from_millis(260));
            }
            let f = make_cursed_strip(true, Some(step * 18), clock.get());
            let c = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &ctx, || c.get(),
            );
        }
        assert!(
            shared.read_or_recover().hex.is_locally_active(),
            "persistent Cursed icon must confirm active across 3 frames even when Built-in OCR blocks 3400ms per frame"
        );
    }

    // Case C: Single 2-frame Cursed flicker followed by AbsentWithHud MUST STILL stay inactive!
    {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = BuiltinMockOcr {
            clock: Rc::clone(&clock),
            stage1_delay: Duration::from_millis(3400),
            stage2_delay: Duration::ZERO,
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: Vec::new(),
            stage2_pages: Vec::new(),
        };
        for step in 0..2u32 {
            if step > 0 {
                clock.set(clock.get() + Duration::from_millis(260));
            }
            let f = make_cursed_strip(true, Some(step * 18), clock.get());
            let c = Rc::clone(&clock);
            state.process_job_with_clock(
                HexJob { revision: rev, frame: f, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
                &det, &mut ocr, &shared, &ctx, || c.get(),
            );
        }
        clock.set(clock.get() + Duration::from_millis(260));
        let f_abs = make_cursed_strip(false, None, clock.get());
        let c_abs = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f_abs, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c_abs.get(),
        );
        assert!(
            !shared.read_or_recover().hex.is_locally_active(),
            "2-frame Cursed flicker must NOT activate icon-only Hex overlay"
        );
    }
}

#[test]
fn astra_audit_slow_stage1_ocr_preserves_stacked_exposed_retry() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct SlowStage1MockOcr {
        clock: Rc<Cell<Instant>>,
        using_builtin: bool,
        stage1_delay: Duration,
        stage1_calls: usize,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
    }

    impl HexOcrBackend for SlowStage1MockOcr {
        fn reset(&mut self) {}
        fn ensure_ready(&mut self) -> bool {
            false
        }
        fn is_using_builtin(&self) -> bool {
            self.using_builtin
        }
        fn recognize_stage1(
            &mut self,
            _roi: &Frame,
            _mask_only: bool,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage1_calls += 1;
            self.clock.set(self.clock.get() + self.stage1_delay);
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            Vec::new()
        }
    }

    let make_crimson_strip = |at: Instant| -> Frame {
        let strip_w = hex_strip_width(1920, 1080) as u32;
        let strip_h = 1080u32;
        let mut bgra = vec![28u8; (strip_w * strip_h * 4) as usize];
        for ch in 0..7u32 {
            let lx0 = 260 + ch * 16;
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

    // Bug 14: Stage 1 resolves Ruin while leaving a stacked EXPOSED subtitle unresolved, AND
    // Stage 1 takes >2.0s (WinRT) or >5.5s (Built-in), so Stage 2 is skipped by deadline.
    // The bounded delayed retry MUST still fire on the unchanged signature and resolve NOED!
    for &(label, using_builtin, delay_ms) in &[
        ("WinRT slow Stage 1 (2150ms > 2000ms Stage-2 deadline)", false, 2150u64),
        ("Built-in slow Stage 1 (5800ms > 5500ms Stage-2 deadline)", true, 5800u64),
    ] {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = SlowStage1MockOcr {
            clock: Rc::clone(&clock),
            using_builtin,
            stage1_delay: Duration::from_millis(delay_ms),
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
                OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            ]],
        };

        let f0 = make_crimson_strip(clock.get());
        let c0 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f0, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c0.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "{label}: Stage 1 must run");
        assert_eq!(ocr.stage2_calls, 0, "{label}: Stage 2 should be skipped due to deadline");
        assert_eq!(shared.read_or_recover().hex.names_snapshot(), vec!["Погибель (Ruin)".to_string()]);

        // Next frame after +900ms with identical signature -> bounded retry MUST fire and resolve NOED!
        clock.set(clock.get() + Duration::from_millis(900));
        ocr.stage1_delay = Duration::from_millis(120);
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
            OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 224.0, 433.0, 236.0) },
        ]];
        let f1 = make_crimson_strip(clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "Bug 14 ({label}): slow Stage 1 skipping Stage 2 must NOT cancel bounded stacked-toast retry"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()],
            "Bug 14 ({label}): stacked EXPOSED NOED must resolve on bounded retry"
        );
    }
}

#[test]
fn review_audit_slow_stage1_white_gold_exposed_preserves_stacked_retry() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::capture::{GameViewport, WindowRect};
    use crate::hex_tracker::{hex_strip_width, HexDetector};
    use crate::ui::engine::{HexJob, HexOcrBackend, HexWorkerState};
    use crate::vision::OcrLine;

    struct SlowStage1MockOcr {
        clock: Rc<Cell<Instant>>,
        using_builtin: bool,
        stage1_delay: Duration,
        stage1_calls: usize,
        stage2_calls: usize,
        stage1_pages: Vec<Vec<OcrLine>>,
    }

    impl HexOcrBackend for SlowStage1MockOcr {
        fn reset(&mut self) {}
        fn ensure_ready(&mut self) -> bool {
            false
        }
        fn is_using_builtin(&self) -> bool {
            self.using_builtin
        }
        fn recognize_stage1(
            &mut self,
            _roi: &Frame,
            _mask_only: bool,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage1_calls += 1;
            self.clock.set(self.clock.get() + self.stage1_delay);
            self.stage1_pages.clone()
        }
        fn recognize_stage2(
            &mut self,
            _crop: &Frame,
            _on_page: &mut dyn FnMut(&[OcrLine]) -> bool,
        ) -> Vec<Vec<OcrLine>> {
            self.stage2_calls += 1;
            Vec::new()
        }
    }

    // White/gold status toast (ZERO crimson pixels! Gold ring + crisp white header).
    let make_gold_strip = |at: Instant| -> Frame {
        let strip_w = hex_strip_width(1920, 1080) as u32;
        let strip_h = 1080u32;
        let mut bgra = vec![28u8; (strip_w * strip_h * 4) as usize];
        for ch in 0..7u32 {
            let lx0 = 260 + ch * 16;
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
        // Gold ring in right column (`R>=150, G>=110, B<=95`, zero crimson!)
        for y in 154..184u32 {
            for x in (strip_w - 110)..(strip_w - 80) {
                let dx = x as i32 - (strip_w as i32 - 95);
                let dy = y as i32 - 169;
                let d2 = dx * dx + dy * dy;
                if (9 * 9..=13 * 13).contains(&d2) {
                    let off = ((y * strip_w + x) * 4) as usize;
                    bgra[off] = 35;
                    bgra[off + 1] = 175;
                    bgra[off + 2] = 230;
                    bgra[off + 3] = 255;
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

    for &(label, using_builtin, delay_ms) in &[
        ("WinRT slow white/gold Stage 1", false, 2150u64),
        ("Built-in slow white/gold Stage 1", true, 5800u64),
    ] {
        let shared = runtime();
        shared.write_or_recover().dbd_foreground = true;
        let rev = {
            let rt = shared.read_or_recover();
            (rt.match_state.epoch, rt.vision_revision, rt.hex_revision)
        };
        let clock = Rc::new(Cell::new(Instant::now()));
        let mut state = HexWorkerState::default();
        let mut ocr = SlowStage1MockOcr {
            clock: Rc::clone(&clock),
            using_builtin,
            stage1_delay: Duration::from_millis(delay_ms),
            stage1_calls: 0,
            stage2_calls: 0,
            stage1_pages: vec![vec![
                OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
                OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
                OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            ]],
        };

        let f0 = make_gold_strip(clock.get());
        let c0 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f0, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c0.get(),
        );
        assert_eq!(ocr.stage1_calls, 1, "{label}: Stage 1 must run");
        assert_eq!(ocr.stage2_calls, 0, "{label}: Stage 2 should be skipped due to deadline");

        // Next unchanged frame after +900ms -> bounded delayed retry MUST fire even on non-crimson gold EXPOSED!
        clock.set(clock.get() + Duration::from_millis(900));
        ocr.stage1_delay = Duration::from_millis(120);
        ocr.stage1_pages = vec![vec![
            OcrLine { text: "CURSED".into(), bounds: (405.0, 54.0, 471.0, 68.0) },
            OcrLine { text: "HEX: RUIN".into(), bounds: (340.0, 80.0, 433.0, 92.0) },
            OcrLine { text: "EXPOSED".into(), bounds: (395.0, 198.0, 471.0, 212.0) },
            OcrLine { text: "HEX: NO ONE ESCAPES DEATH".into(), bounds: (210.0, 224.0, 433.0, 236.0) },
        ]];
        let f1 = make_gold_strip(clock.get());
        let c1 = Rc::clone(&clock);
        state.process_job_with_clock(
            HexJob { revision: rev, frame: f1, vp, scale: 100, match_hud_recent: true, verified_hud: true, masked_rects: Vec::new() },
            &det, &mut ocr, &shared, &ctx, || c1.get(),
        );
        assert_eq!(
            ocr.stage1_calls, 2,
            "{label}: slow Stage 1 skipping Stage 2 on white/gold EXPOSED must fire bounded retry"
        );
        assert_eq!(
            shared.read_or_recover().hex.names_snapshot(),
            vec!["Погибель (Ruin)".to_string(), "No One Escapes Death".to_string()],
            "{label}: white/gold stacked EXPOSED NOED must resolve on retry"
        );
    }
}
