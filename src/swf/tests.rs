use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{Config, UiLang, UiTheme};

use super::codec::{
    base64_decode, base64_encode, open_room_payload, room_cipher_key, room_topic_id,
    seal_room_payload, sha1, sha256, ws_accept_key,
};
use super::ws::parse_relay_ws_url;
use super::*;

fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut pred: F) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    pred()
}

#[test]
fn base64_and_rfc6455_sha1_test_vector_match_spec() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64_decode("Zm9vYmFy").as_deref(), Some(b"foobar".as_slice()));
    assert_eq!(base64_decode("Zg==").as_deref(), Some(b"f".as_slice()));

    // Official RFC 6455 Section 1.3 handshake key verification vector.
    let accept = ws_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");

    // FIPS 180-4 empty-string SHA-1 digest.
    let empty_digest = sha1(b"");
    assert_eq!(
        empty_digest,
        [
            0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55,
            0xbf, 0xef, 0x95, 0x60, 0x18, 0x90, 0xaf, 0xd8, 0x07, 0x09,
        ]
    );

    // FIPS 180-4 "abc" SHA-256 digest + E2EE room payload seal/open + tamper rejection.
    let abc_sha256 = sha256(b"abc");
    assert_eq!(
        abc_sha256,
        [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea,
            0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
            0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
            0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
        ]
    );
    let k1 = room_cipher_key("K7M9P2");
    let k2 = room_cipher_key("OTHER1");
    let t1 = room_topic_id("K7M9P2");
    assert_eq!(t1, "5a83b5acf1b65eafaa9c2162");
    assert_eq!(
        k1,
        [
            0xf1, 0xd4, 0x80, 0x5f, 0x9e, 0x98, 0x28, 0xde,
            0x1a, 0x3b, 0xae, 0xcf, 0x31, 0xdd, 0x0f, 0x68,
            0x9b, 0xf3, 0xb5, 0x82, 0x3e, 0xb6, 0xea, 0x2c,
            0x94, 0xc7, 0x1c, 0x31, 0x7e, 0x13, 0xdc, 0xe3,
        ]
    );
    // Verify software PBKDF2 fallback matches OS BCrypt (RFC 2898 / .NET Rfc2898DeriveBytes).
    assert_eq!(
        codec::pbkdf2_hmac_sha256_software(b"K7M9P2", b"DBDOverlaySuite-SWF-Key-v2", 20_000),
        k1
    );
    assert_ne!(t1, room_topic_id("OTHER1"));
    let msg = br#"{"type":"map","name":"Coal Tower"}"#;
    let mut sealed = seal_room_payload(&k1, msg);
    assert_eq!(open_room_payload(&k1, &sealed).as_deref(), Some(msg.as_slice()));
    assert!(open_room_payload(&k2, &sealed).is_none(), "wrong room key must fail MAC");
    sealed[14] ^= 0x01;
    assert!(open_room_payload(&k1, &sealed).is_none(), "tampered ciphertext must fail MAC");
}

#[test]
fn e2ee_mqtt_cloud_room_syncs_two_clients_and_clears_presence_on_leave() {
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        alice.join_cloud_endpoint(
            "127.0.0.1",
            port,
            false,
            "K7M9P2".into(),
            "Alice".into(),
            true,
        );
        assert!(wait_until(Duration::from_secs(3), || alice.is_connected()));

        let mut bob = SwfManager::new();
        bob.join_cloud_endpoint(
            "127.0.0.1",
            port,
            false,
            "K7M9P2".into(),
            "Bob".into(),
            false,
        );
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.is_connected()
                    && alice.snapshot().members.len() == 2
                    && bob.snapshot().members.len() == 2
            }),
            "Alice and Bob see each other via E2EE MQTT presence"
        );

        // Alice publishes Map & Chase -> Bob receives decrypted events!
        alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: "Угольная башня".into(),
            realm: "The MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: false,
        match_gen: 0,
        });
        alice.publish_chase(true, 15_000, None);

        let mut bob_got_map = false;
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in bob.poll_inbound() {
                    if let SwfInboundEvent::Map { data, .. } = ev {
                        if data.name_en == "Coal Tower" {
                            bob_got_map = true;
                        }
                    }
                }
                bob_got_map && bob.any_in_chase()
            }),
            "Bob received Alice's E2EE Map and Chase over MQTT"
        );

        // Bob leaves -> Alice's roster drops back to 1 member cleanly!
        bob.leave();
        assert!(
            wait_until(Duration::from_secs(3), || alice.snapshot().members.len()
                == 1),
            "Alice saw Bob leave immediately via cleared retained presence"
        );

        alice.leave();
    });
}

#[test]
fn audit_cloud_snapshot_after_host_leaves() {
    with_loopback_broker(|port| {
        let join = |nick: &str, host: bool| {
            let mut peer = SwfManager::new();
            peer.join_cloud_endpoint("127.0.0.1", port, false, "K7M9P2".into(), nick.into(), host);
            assert!(wait_until(Duration::from_secs(3), || peer.is_connected()));
            peer
        };
        let mut alice = join("Alice", true);
        let before = alice.snapshot().tx_count;
        alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "The MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 0,
            from_intro: false,
        match_gen: 0,
        });
        assert!(wait_until(Duration::from_secs(3), || alice
            .snapshot()
            .tx_count
            > before));
        let got_snapshot = |peer: &SwfManager| {
            wait_until(Duration::from_secs(3), || {
                peer.poll_inbound().iter().any(|e| matches!(e, SwfInboundEvent::Map { data, from_snapshot: true, .. } if data.name_en == "Coal Tower"))
            })
        };
        let bob = join("Bob", false);
        assert!(got_snapshot(&bob), "Bob should receive Alice's snapshot");
        alice.leave();
        assert!(wait_until(Duration::from_secs(3), || bob
            .snapshot()
            .members
            .len()
            == 1));
        let carol = join("Carol", false);
        assert!(wait_until(Duration::from_secs(3), || carol
            .snapshot()
            .members
            .len()
            == 2
            && bob.snapshot().members.len() == 2));
        assert!(
            got_snapshot(&carol),
            "Carol received no map from the new leader Bob"
        );
    });
}

fn with_loopback_broker(run: impl FnOnce(u16)) {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    // Tiny RFC-compliant MQTT 3.1.1 loopback broker (supports CONNECT+LWT, SUBSCRIBE, PUBLISH retained, PINGREQ, DISCONNECT).
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let broker_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_bg = Arc::clone(&broker_stop);

    struct BrokerState {
        retained: HashMap<String, Vec<u8>>,
        clients: Vec<std::net::TcpStream>,
    }
    let state = Arc::new(Mutex::new(BrokerState {
        retained: HashMap::new(),
        clients: Vec::new(),
    }));
    let state_acc = Arc::clone(&state);

    let send_publish = |stream: &mut std::net::TcpStream, topic: &str, payload: &[u8], retained: bool| {
        let mut body = Vec::with_capacity(2 + topic.len() + payload.len());
        body.extend_from_slice(&(topic.len() as u16).to_be_bytes());
        body.extend_from_slice(topic.as_bytes());
        body.extend_from_slice(payload);
        let mut pkt = vec![if retained { 0x31 } else { 0x30 }];
        let mut len = body.len();
        loop {
            let mut b = (len % 128) as u8;
            len /= 128;
            if len > 0 { b |= 0x80; }
            pkt.push(b);
            if len == 0 { break; }
        }
        pkt.extend_from_slice(&body);
        let _ = stream.write_all(&pkt);
    };

    let broker_thread = thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !stop_bg.load(std::sync::atomic::Ordering::Acquire) {
            if let Ok((sock, _)) = listener.accept() {
                let st = Arc::clone(&state_acc);
                let stop_c = Arc::clone(&stop_bg);
                thread::spawn(move || {
                    let _ = sock.set_nonblocking(false);
                    let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
                    let mut reader = sock.try_clone().unwrap();
                    let mut writer = sock;
                    let mut registered = false;
                    while !stop_c.load(std::sync::atomic::Ordering::Acquire) {
                        let mut first = [0u8; 1];
                        match reader.read_exact(&mut first) {
                            Ok(()) => {}
                            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                            Err(_) => break,
                        }
                        let mut rem = 0usize;
                        let mut mult = 1usize;
                        loop {
                            let mut b = [0u8; 1];
                            if reader.read_exact(&mut b).is_err() { return; }
                            rem += ((b[0] & 0x7F) as usize) * mult;
                            if (b[0] & 0x80) == 0 { break; }
                            mult *= 128;
                        }
                        let mut body = vec![0u8; rem];
                        if rem > 0 && reader.read_exact(&mut body).is_err() { break; }
                        let ptype = first[0] >> 4;
                        match ptype {
                            1 => {
                                // CONNECT -> CONNACK 0
                                let _ = writer.write_all(&[0x20, 0x02, 0x00, 0x00]);
                            }
                            8 => {
                                // SUBSCRIBE -> SUBACK + replay retained messages
                                let pid = [body[0], body[1]];
                                let _ = writer.write_all(&[0x90, 0x03, pid[0], pid[1], 0x00]);
                                let mut g = st.lock().unwrap();
                                if !registered {
                                    g.clients.push(writer.try_clone().unwrap());
                                    registered = true;
                                }
                                let retained: Vec<(String, Vec<u8>)> =
                                    g.retained.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                                drop(g);
                                for (t, p) in retained {
                                    send_publish(&mut writer, &t, &p, true);
                                }
                            }
                            3 => {
                                // PUBLISH -> store retained if set & fan out to all clients
                                let tlen = u16::from_be_bytes([body[0], body[1]]) as usize;
                                let topic = String::from_utf8_lossy(&body[2..2 + tlen]).into_owned();
                                let payload = body[2 + tlen..].to_vec();
                                let retain = (first[0] & 0x01) != 0;
                                let mut g = st.lock().unwrap();
                                if retain {
                                    if payload.is_empty() {
                                        g.retained.remove(&topic);
                                    } else {
                                        g.retained.insert(topic.clone(), payload.clone());
                                    }
                                }
                                for c in &mut g.clients {
                                    send_publish(c, &topic, &payload, retain);
                                }
                            }
                            12 => {
                                let _ = writer.write_all(&[0xD0, 0x00]);
                            }
                            14 => break,
                            _ => {}
                        }
                    }
                });
            } else {
                thread::sleep(Duration::from_millis(15));
            }
        }
    });

    run(port);
    broker_stop.store(true, std::sync::atomic::Ordering::Release);
    let _ = broker_thread.join();
}

#[test]
fn invite_parser_handles_relay_codes_and_direct_formats() {
    assert_eq!(
        parse_invite("k7m9p2").unwrap(),
        InviteTarget::RelayCode("K7M9P2".into())
    );
    assert_eq!(
        parse_invite("h-k7m9p2").unwrap(),
        InviteTarget::RelayCode("H-K7M9P2".into())
    );
    assert_eq!(
        parse_invite("dbdswf://relay/abc123").unwrap(),
        InviteTarget::RelayCode("ABC123".into())
    );
    assert_eq!(
        parse_invite("dbdswf://26.10.20.30:37420/K7M9P2").unwrap(),
        InviteTarget::Direct {
            host: "26.10.20.30".into(),
            port: 37420,
            code: "K7M9P2".into(),
        }
    );
    assert_eq!(
        parse_invite("dbdswf://26.10.20.30/K7M9P2").unwrap(),
        InviteTarget::Direct {
            host: "26.10.20.30".into(),
            port: SWF_DEFAULT_PORT,
            code: "K7M9P2".into(),
        }
    );
    assert_eq!(
        parse_invite("192.168.1.50:40000/ROOM99").unwrap(),
        InviteTarget::Direct {
            host: "192.168.1.50".into(),
            port: 40000,
            code: "ROOM99".into(),
        }
    );
    assert_eq!(
        parse_invite("26.1.2.3:37420 ROOM99").unwrap(),
        InviteTarget::Direct {
            host: "26.1.2.3".into(),
            port: 37420,
            code: "ROOM99".into(),
        }
    );
    assert!(parse_invite("").is_err());
    assert!(parse_invite("ab").is_err());

    let parsed = parse_relay_ws_url("wss://swf.example.workers.dev", "K7M9P2").unwrap();
    assert!(parsed.tls);
    assert_eq!(parsed.host, "swf.example.workers.dev");
    assert_eq!(parsed.port, 443);
    assert_eq!(parsed.path, "/ws/K7M9P2");

    let parsed2 = parse_relay_ws_url("ws://127.0.0.1:8787/ws/", "ROOM42").unwrap();
    assert!(!parsed2.tls);
    assert_eq!(parsed2.port, 8787);
    assert_eq!(parsed2.path, "/ws/ROOM42");
}

#[test]
fn direct_tcp_host_and_two_clients_sync_all_four_subsystems_and_snapshot() {
    let mut host = SwfManager::new();
    let invite = host
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("SWF777".into()))
        .expect("direct host starts on ephemeral port");
    let port = host.snapshot().host_port;
    assert_ne!(port, 0);
    assert!(invite.contains("SWF777"));

    let mut bob = SwfManager::new();
    bob.join_direct("127.0.0.1".into(), port, "SWF777".into(), "Bob".into());
    assert!(
        wait_until(Duration::from_secs(3), || {
            bob.is_connected() && host.snapshot().members.len() == 2
        }),
        "Bob connected to Alice's Direct host"
    );

    // 1. Alice publishes Map + Hex -> Bob receives both live.
    host.publish_map(SwfMapWire {
        name_en: "Coal Tower".into(),
        name_ru: "Угольная башня".into(),
        realm: "The MacMillan Estate".into(),
        file_path: "maps/Hens333/The MacMillan Estate/Coal Tower.webp".into(),
        unavailable_name: None,
        sent_ms: 1000,
        from_intro: false,
        match_gen: 0,
    });
    host.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Ruin".into(), "Undying".into()],
        sent_ms: 1001,
            match_gen: 0,
    });

    let mut bob_got_map = false;
    let mut bob_got_hex = false;
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, .. } if data.name_en == "Coal Tower" => {
                        bob_got_map = true;
                    }
                    SwfInboundEvent::Hex { data, .. }
                        if data.active && data.names == vec!["Ruin", "Undying"] =>
                    {
                        bob_got_hex = true;
                    }
                    _ => {}
                }
            }
            bob_got_map && bob_got_hex
        }),
        "Bob received Alice's Map & Hex sync"
    );

    // 2. Bob publishes Perks + Chase -> Alice receives both live.
    bob.publish_perks(SwfPerksWire {
        rows: vec![SwfPerkRowWire {
            portrait_q: Some(base64_encode(&[10, 20, 30, 40])),
            perk_ids: [
                Some("dead_hard".into()),
                Some("decisive_strike".into()),
                None,
                None,
            ],
            perk_bgs: [[118, 52, 168]; 4],
            tab_names: vec!["Bob".into()],
            is_obsession: true,
        }],
        sent_ms: 1002,
    });
    bob.publish_chase(true, 12_500, None);

    let mut host_got_perks = false;
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in host.poll_inbound() {
                if let SwfInboundEvent::Perks { data, .. } = ev {
                    if data.rows.len() == 1 && data.rows[0].perk_ids[0].as_deref() == Some("dead_hard") {
                        host_got_perks = true;
                    }
                }
            }
            host_got_perks && host.any_in_chase()
        }),
        "Alice received Bob's Perks & live Chase status"
    );

    // 3. Charlie joins late -> immediately receives Welcome snapshot (Map + Hex + Perks) + 3 members!
    let mut charlie = SwfManager::new();
    charlie.join_direct("127.0.0.1".into(), port, "SWF777".into(), "Charlie".into());
    let mut c_map = false;
    let mut c_hex = false;
    let mut c_perks = false;
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in charlie.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { from_snapshot: true, data, .. }
                        if data.name_en == "Coal Tower" =>
                    {
                        c_map = true;
                    }
                    SwfInboundEvent::Hex { from_snapshot: true, data, .. }
                        if data.active && data.names.len() == 2 =>
                    {
                        c_hex = true;
                    }
                    SwfInboundEvent::Perks { from_snapshot: true, data, .. }
                        if data.rows.len() == 1 =>
                    {
                        c_perks = true;
                    }
                    _ => {}
                }
            }
            c_map && c_hex && c_perks && charlie.snapshot().members.len() == 3
        }),
        "Late joiner Charlie received complete room snapshot"
    );

    // 4. Wrong room code is rejected cleanly with Error state.
    let mut intruder = SwfManager::new();
    intruder.join_direct("127.0.0.1".into(), port, "WRONG9".into(), "Intruder".into());
    assert!(
        wait_until(Duration::from_secs(3), || {
            intruder.snapshot().state == SwfConnState::Error
        }),
        "Wrong room code rejected with Error"
    );

    intruder.leave();
    charlie.leave();
    bob.leave();
    host.leave();
}

#[test]
fn rfc6455_websocket_client_handshake_and_bidirectional_sync_work_on_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
        let mut req = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = sock.read(&mut buf).unwrap();
            req.extend_from_slice(&buf[..n]);
            if req.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let req_str = std::str::from_utf8(&req).unwrap();
        assert!(req_str.starts_with("GET /ws/RELAY9 HTTP/1.1"));
        let key = req_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim())
            })
            .unwrap();
        let accept = ws_accept_key(key);
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        sock.write_all(resp.as_bytes()).unwrap();

        // Helper: read one masked client WS text frame.
        let read_client_frame = |s: &mut std::net::TcpStream| -> (u8, Vec<u8>) {
            let mut hdr = [0u8; 2];
            s.read_exact(&mut hdr).unwrap();
            let opcode = hdr[0] & 0x0F;
            assert_ne!(hdr[1] & 0x80, 0, "RFC 6455 client frames must be masked");
            let mut len = (hdr[1] & 0x7F) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                s.read_exact(&mut ext).unwrap();
                len = u16::from_be_bytes(ext) as usize;
            }
            let mut mask = [0u8; 4];
            s.read_exact(&mut mask).unwrap();
            let mut payload = vec![0u8; len];
            s.read_exact(&mut payload).unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            (opcode, payload)
        };
        let send_server_text = |s: &mut std::net::TcpStream, msg: &SwfWireMsg| {
            let payload = serde_json::to_vec(msg).unwrap();
            let mut frame = Vec::with_capacity(payload.len() + 4);
            frame.push(0x81);
            if payload.len() < 126 {
                frame.push(payload.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(&payload);
            s.write_all(&frame).unwrap();
        };

        let (op, join_bytes) = read_client_frame(&mut sock);
        assert_eq!(op, 0x1);
        let join: SwfWireMsg = serde_json::from_slice(&join_bytes).unwrap();
        let client_pid = match join {
            SwfWireMsg::Join { room, peer_id, .. } => {
                assert_eq!(room, "RELAY9");
                peer_id
            }
            other => panic!("expected Join, got {other:?}"),
        };

        // Reply with Welcome + a remote Map event.
        send_server_text(
            &mut sock,
            &SwfWireMsg::Welcome {
                room: "RELAY9".into(),
                members: vec![
                    SwfMemberWire {
                        peer_id: client_pid,
                        nick: "Tester".into(),
                        is_host: false,
                        in_chase: false,
                        chase_elapsed_ms: 0,
                        last_chase_sec: None,
                        can_scan_map: true,
                        can_scan_hex: true,
                        in_match: true,
                    },
                    SwfMemberWire {
                        peer_id: "remote01".into(),
                        nick: "Friend".into(),
                        is_host: false,
                        in_chase: true,
                        chase_elapsed_ms: 9_000,
                        last_chase_sec: None,
                        can_scan_map: true,
                        can_scan_hex: true,
                        in_match: true,
                    },
                ],
                snapshot: SwfRoomSnapshotWire::default(),
            },
        );
        send_server_text(
            &mut sock,
            &SwfWireMsg::Map {
                peer_id: "remote01".into(),
                data: SwfMapWire {
                    name_en: "Midwich Elementary School".into(),
                    name_ru: "Начальная школа Мидвича".into(),
                    realm: "Silent Hill".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 2000,
                    from_intro: false,
        match_gen: 0,
                },
            },
        );

        // Drain Ping / outbound Hex from client.
        let mut saw_hex = false;
        for _ in 0..4 {
            let (op, bytes) = read_client_frame(&mut sock);
            if op == 0x8 {
                break;
            }
            if op == 0x1 {
                if let Ok(msg) = serde_json::from_slice::<SwfWireMsg>(&bytes) {
                    match msg {
                        SwfWireMsg::Ping { ts_ms } => {
                            send_server_text(&mut sock, &SwfWireMsg::Pong { ts_ms });
                        }
                        SwfWireMsg::Hex { data, .. } if data.names == vec!["Devour Hope"] => {
                            saw_hex = true;
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(saw_hex, "server received client Hex broadcast over WebSocket");
    });

    let mut client = SwfManager::new();
    client
        .join_relay(
            format!("ws://127.0.0.1:{port}"),
            "RELAY9".into(),
            "Tester".into(),
        )
        .unwrap();

    let mut got_map = false;
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in client.poll_inbound() {
                if let SwfInboundEvent::Map { data, .. } = ev {
                    if data.name_en == "Midwich Elementary School" {
                        got_map = true;
                    }
                }
            }
            got_map && client.is_connected() && client.any_in_chase()
        }),
        "WS client completed RFC 6455 handshake and received Map + Chase"
    );

    client.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Devour Hope".into()],
        sent_ms: 2001,
            match_gen: 0,
    });
    server.join().unwrap();
    client.leave();
}

#[test]
fn party_overlay_renders_cleanly_in_both_themes_and_languages() {
    let mut cfg = Config::default();
    let snap = SwfStatusSnapshot {
        mode: SwfMode::DirectHost,
        state: SwfConnState::Connected,
        room_code: "K7M9P2".into(),
        host_port: SWF_DEFAULT_PORT,
        invite_text: "dbdswf://26.1.2.3/K7M9P2".into(),
        failover_used: false,
        rtt_ms: Some(18),
        error: None,
        members: vec![
            SwfMemberView {
                peer_id: "local1".into(),
                nick: "You".into(),
                is_local: true,
                is_host: true,
                in_chase: false,
                chase_elapsed_ms: 0,
                chase_updated_at: Instant::now(),
                last_chase_sec: None,
                can_scan_map: true,
                can_scan_hex: true,
                in_match: true,
            },
            SwfMemberView {
                peer_id: "peer2".into(),
                nick: "Max".into(),
                is_local: false,
                is_host: false,
                in_chase: true,
                chase_elapsed_ms: 24_000,
                chase_updated_at: Instant::now(),
                last_chase_sec: None,
                can_scan_map: true,
                can_scan_hex: true,
                in_match: true,
            },
        ],
        tx_count: 1,
        rx_count: 2,
    };

    for theme in [
        UiTheme::Graphite,
        UiTheme::LiquidGlass,
        UiTheme::QuietGraphite,
    ] {
        for lang in [UiLang::Ru, UiLang::En] {
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            cfg.chase_timer.enabled = true;
            let pm = render_swf_party_overlay(&cfg, &snap, Instant::now(), false)
                .expect("overlay renders when teammate is in chase");
            assert!(pm.width() >= 108 && pm.height() >= 48);

            // Party overlay always stays visible when connected — including when nobody is in chase,
            // when only the local player is in chase (even with Pablo enabled), and in a 1-player room!
            let mut idle_party = snap.clone();
            idle_party.members[0].in_chase = false;
            idle_party.members[1].in_chase = false;
            assert!(
                render_swf_party_overlay(&cfg, &idle_party, Instant::now(), false).is_some(),
                "party overlay must remain visible when connected and idle ({theme:?}/{lang:?})"
            );

            let mut local_only = snap.clone();
            local_only.members[0].in_chase = true;
            local_only.members[1].in_chase = false;
            assert!(
                render_swf_party_overlay(&cfg, &local_only, Instant::now(), false).is_some(),
                "party overlay must stay visible on local chase even when Pablo is enabled"
            );

            let mut solo = local_only.clone();
            solo.members.truncate(1);
            assert!(
                render_swf_party_overlay(&cfg, &solo, Instant::now(), false).is_some(),
                "connected solo room must still render party overlay"
            );

            // Preview renders even when disconnected.
            let disc = SwfStatusSnapshot {
                state: SwfConnState::Disconnected,
                members: Vec::new(),
                ..snap.clone()
            };
            assert!(render_swf_party_overlay(&cfg, &disc, Instant::now(), false).is_none());
            assert!(render_swf_party_overlay(&cfg, &disc, Instant::now(), true).is_some());
        }
    }
}

#[test]
fn swf_bugfixes_snapshot_clear_fast_leave_isolation_and_economy_capabilities() {
    // 1. Bug #3 (Fast Leave -> immediate Rejoin isolation):
    // Rapidly leaving Room A and immediately opening Room B must never let old worker state bleed into B.
    let mut host = SwfManager::new();
    let _ = host
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("ROOMA1".into()))
        .unwrap();
    assert!(wait_until(Duration::from_secs(2), || host.is_connected()));
    host.leave();
    assert_eq!(host.snapshot().state, SwfConnState::Disconnected);
    let _ = host
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("ROOMB2".into()))
        .unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        let s = host.snapshot();
        s.state == SwfConnState::Connected && s.room_code == "ROOMB2"
    }));
    let port = host.snapshot().host_port;

    // 2. Bug #5 (Economy Mode capability negotiation):
    // Both Alice and Bob turn scanning OFF -> neither sees a remote scanner (no deadlock!).
    host.set_local_capabilities(false, false);
    let mut bob = SwfManager::new();
    bob.set_local_capabilities(false, false);
    bob.join_direct("127.0.0.1".into(), port, "ROOMB2".into(), "Bob".into());
    assert!(wait_until(Duration::from_secs(3), || {
        bob.is_connected() && host.snapshot().members.len() == 2 && bob.snapshot().members.len() == 2
    }));
    assert!(!bob.has_remote_map_scanner(), "zero-scanner deadlock prevented for Bob");
    assert!(!bob.has_remote_hex_scanner());
    assert!(!host.has_remote_map_scanner(), "zero-scanner deadlock prevented for Alice");

    // Once Alice enables scanning, Bob sees an active remote Map & Hex scanner!
    host.set_local_capabilities(true, true);
    assert!(
        wait_until(Duration::from_secs(3), || {
            bob.has_remote_map_scanner() && bob.has_remote_hex_scanner()
        }),
        "Bob detects Alice's updated scanner capabilities live"
    );
    // And Alice still knows Bob is in Economy Mode (no remote scanner for Alice).
    assert!(!host.has_remote_map_scanner());

    // 3. Bug #1 (ClearSnapshot across match boundary):
    // Alice publishes Match 1 Map + Hex, then clears snapshot (as on Lobby return / new match epoch).
    host.publish_map(SwfMapWire {
        name_en: "Coal Tower".into(),
        name_ru: "Угольная башня".into(),
        realm: "The MacMillan Estate".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 1000,
        from_intro: false,
        match_gen: 0,
    });
    host.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Ruin".into()],
        sent_ms: 1001,
            match_gen: 0,
    });
    assert!(wait_until(Duration::from_secs(2), || {
        bob.poll_inbound()
            .into_iter()
            .any(|ev| matches!(ev, SwfInboundEvent::Hex { .. }))
    }));
    host.clear_local_snapshot();
    thread::sleep(Duration::from_millis(80));

    // Late joiner Charlie connects AFTER snapshot clear -> must receive NO stale Match 1 Map or Hex!
    let mut charlie = SwfManager::new();
    charlie.join_direct("127.0.0.1".into(), port, "ROOMB2".into(), "Charlie".into());
    assert!(wait_until(Duration::from_secs(3), || {
        charlie.is_connected() && charlie.snapshot().members.len() == 3
    }));
    let stale_events: Vec<_> = charlie
        .poll_inbound()
        .into_iter()
        .filter(|ev| !matches!(ev, SwfInboundEvent::MembersChanged))
        .collect();
    assert!(
        stale_events.is_empty(),
        "late joiner must NOT receive stale previous-match snapshot: {stale_events:?}"
    );

    // 4. Bug #7 (Graceful shutdown finishes promptly without hanging).
    let t0 = Instant::now();
    charlie.shutdown_graceful(Duration::from_millis(250));
    bob.shutdown_graceful(Duration::from_millis(250));
    host.shutdown_graceful(Duration::from_millis(250));
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[test]
fn swf_hardening_split_ndjson_fragmented_ws_cloud_5th_peer_rehost_and_chase_reset() {
    use std::io::BufReader;
    use std::net::TcpStream;

    // 1. Direct TCP `read_ndjson_line` preserves partial bytes across `TimedOut`!
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sender = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.write_all(b"{\"type\":\"ping\",").unwrap();
            s.flush().unwrap();
            thread::sleep(Duration::from_millis(90));
            s.write_all(b"\"ts_ms\":42}\n").unwrap();
            s.flush().unwrap();
        });
        let client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_millis(30))).unwrap();
        let mut reader = BufReader::new(client);
        let mut line_buf = Vec::new();
        let mut got = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            match super::direct::read_ndjson_line(&mut reader, &mut line_buf) {
                Ok(Some(line)) => {
                    got = Some(line);
                    break;
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
                other => panic!("unexpected ndjson result: {other:?}"),
            }
        }
        assert_eq!(got.as_deref(), Some("{\"type\":\"ping\",\"ts_ms\":42}"));
        sender.join().unwrap();
    }

    // 2. RFC 6455 `WsClient::poll_frame` reassembles fragmented text frames across timeouts AND
    //    interleaved control `Ping` frames without hanging or corrupting payload!
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sender = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            // Fragment 1 (FIN=0, opcode=1 "hello ")
            s.write_all(&[0x01, 6]).unwrap();
            s.write_all(b"hello ").unwrap();
            s.flush().unwrap();
            thread::sleep(Duration::from_millis(60));
            // Interleaved Ping control frame (FIN=1, opcode=9 "hi")
            s.write_all(&[0x89, 2, b'h', b'i']).unwrap();
            s.flush().unwrap();
            thread::sleep(Duration::from_millis(60));
            // Fragment 2 (FIN=1, opcode=0 "world")
            s.write_all(&[0x80, 5]).unwrap();
            s.write_all(b"world").unwrap();
            s.flush().unwrap();
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(25))).unwrap();
        let mut ws = super::ws::WsClient::from_plain_stream(stream);
        let mut saw_ping = false;
        let mut text = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            match ws.poll_frame().unwrap() {
                None => {}
                Some(super::ws::WsFrame::Ping(p)) => {
                    assert_eq!(p, b"hi");
                    saw_ping = true;
                }
                Some(super::ws::WsFrame::Text(t)) => {
                    text = Some(t);
                    break;
                }
                other => panic!("unexpected ws frame: {other:?}"),
            }
        }
        assert!(saw_ping, "interleaved Ping during fragmented text must be delivered");
        assert_eq!(text.as_deref(), Some("hello world"));
        sender.join().unwrap();
    }

    // 3. Fixed-port DirectHost `leave()` + immediate re-host on the EXACT same port succeeds (no WSAEADDRINUSE)!
    {
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let fixed_port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", fixed_port, "Host".into(), Some("FIX001".into()))
            .expect("first bind on fixed port");
        host.leave();
        host.start_direct_host("127.0.0.1", "127.0.0.1", fixed_port, "Host".into(), Some("FIX002".into()))
            .expect("immediate re-host on same fixed port must succeed after leave()");
        host.leave();
    }

    // 4. `any_in_chase` ticks whenever any connected member (including local) is in chase,
    //    `apply_member_chase` clears `last_chase_sec` on `(!in_chase, None)`, `set_members_from_wire` preserves
    //    `chase_updated_at`, and `swf_party_default_position` never panics on tiny windows!
    {
        let (x, y) = swf_party_default_position((0, 0, 320, 90), (220, 80));
        assert!(x >= 0 && y >= 0);

        let mut st = SwfManagerState::disconnected();
        st.state = SwfConnState::Connected;
        st.peer_id = "p1".into();
        st.set_members_from_wire(vec![SwfMemberWire {
            peer_id: "p1".into(),
            nick: "Me".into(),
            is_host: true,
            in_chase: true,
            chase_elapsed_ms: 5000,
            last_chase_sec: Some(22.0),
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        }]);
        let t_first = st.members[0].chase_updated_at;
        thread::sleep(Duration::from_millis(20));
        // Re-applying identical wire state must preserve `chase_updated_at` (no backwards timer jump!).
        st.set_members_from_wire(vec![SwfMemberWire {
            peer_id: "p1".into(),
            nick: "Me".into(),
            is_host: true,
            in_chase: true,
            chase_elapsed_ms: 5000,
            last_chase_sec: Some(22.0),
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        }]);
        assert_eq!(st.members[0].chase_updated_at, t_first);
        // Clearing chase with `last_sec = None` must wipe stale `last_chase_sec`!
        st.apply_member_chase("p1", false, 0, None);
        assert_eq!(st.members[0].last_chase_sec, None);

        let mut mgr = SwfManager::new();
        mgr.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Solo".into(), Some("VIS001".into()))
            .unwrap();
        mgr.publish_chase(true, 1000, None);
        assert!(
            mgr.any_in_chase(),
            "local active chase MUST tick party overlay"
        );
        mgr.publish_chase(false, 0, None);
        assert!(
            !mgr.any_in_chase(),
            "ending local chase must stop chase tick"
        );
        mgr.leave();
    }

    // 5. Cloud 5th-peer join rejects ONLY the 5th newcomer without booting established 4 players!
    {
        use std::sync::{Arc, Mutex};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::new(Mutex::new(Vec::new()));
        let clients_bg = Arc::clone(&clients);
        let broker = thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !stop_bg.load(std::sync::atomic::Ordering::Acquire) {
                if let Ok((sock, _)) = listener.accept() {
                    let cs = Arc::clone(&clients_bg);
                    let sc = Arc::clone(&stop_bg);
                    thread::spawn(move || {
                        let _ = sock.set_nonblocking(false);
                        let _ = sock.set_read_timeout(Some(Duration::from_millis(80)));
                        let mut r = sock.try_clone().unwrap();
                        let mut w = sock;
                        while !sc.load(std::sync::atomic::Ordering::Acquire) {
                            let mut first = [0u8; 1];
                            match r.read_exact(&mut first) {
                                Ok(()) => {}
                                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                                Err(_) => break,
                            }
                            let mut rem = 0usize;
                            let mut mult = 1usize;
                            loop {
                                let mut b = [0u8; 1];
                                if r.read_exact(&mut b).is_err() { return; }
                                rem += ((b[0] & 0x7F) as usize) * mult;
                                if (b[0] & 0x80) == 0 { break; }
                                mult *= 128;
                            }
                            let mut body = vec![0u8; rem];
                            if rem > 0 && r.read_exact(&mut body).is_err() { break; }
                            match first[0] >> 4 {
                                1 => { let _ = w.write_all(&[0x20, 0x02, 0x00, 0x00]); }
                                8 => {
                                    let _ = w.write_all(&[0x90, 0x03, body[0], body[1], 0x00]);
                                    cs.lock().unwrap().push(w.try_clone().unwrap());
                                }
                                3 => {
                                    let mut pkt = vec![0x30];
                                    let mut len = body.len();
                                    loop {
                                        let mut b = (len % 128) as u8;
                                        len /= 128;
                                        if len > 0 { b |= 0x80; }
                                        pkt.push(b);
                                        if len == 0 { break; }
                                    }
                                    pkt.extend_from_slice(&body);
                                    for c in cs.lock().unwrap().iter_mut() {
                                        let _ = c.write_all(&pkt);
                                    }
                                }
                                12 => { let _ = w.write_all(&[0xD0, 0x00]); }
                                14 => break,
                                _ => {}
                            }
                        }
                    });
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        });

        let mut p1 = SwfManager::new();
        let mut p2 = SwfManager::new();
        let mut p3 = SwfManager::new();
        let mut p4 = SwfManager::new();
        p1.join_cloud_endpoint("127.0.0.1", port, false, "FULL44".into(), "P1".into(), true);
        assert!(wait_until(Duration::from_secs(3), || p1.is_connected()));
        p2.join_cloud_endpoint("127.0.0.1", port, false, "FULL44".into(), "P2".into(), false);
        p3.join_cloud_endpoint("127.0.0.1", port, false, "FULL44".into(), "P3".into(), false);
        p4.join_cloud_endpoint("127.0.0.1", port, false, "FULL44".into(), "P4".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            p1.snapshot().members.len() == 4
                && p2.snapshot().members.len() == 4
                && p3.snapshot().members.len() == 4
                && p4.snapshot().members.len() == 4
        }));

        // 5th peer joins -> MUST self-abort with Error, while p1..p4 remain Connected with 4 members!
        let mut p5 = SwfManager::new();
        p5.join_cloud_endpoint("127.0.0.1", port, false, "FULL44".into(), "P5".into(), false);
        assert!(
            wait_until(Duration::from_secs(4), || p5.snapshot().state == SwfConnState::Error),
            "5th peer must self-abort with room_full Error"
        );
        thread::sleep(Duration::from_millis(100));
        assert!(p1.is_connected() && p1.snapshot().members.len() == 4, "host P1 must stay connected with 4 peers");
        assert!(p2.is_connected() && p2.snapshot().members.len() == 4, "established P2 must stay connected");

        p5.leave();
        p4.leave();
        p3.leave();
        p2.leave();
        p1.leave();
        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = broker.join();
    }

    // 6. MQTT `subscribe_and_wait` fails on `SUBACK 0x80` (broker rejection)!
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 256];
            let _ = s.read(&mut buf);
            let _ = s.write_all(&[0x20, 0x02, 0x00, 0x00]); // CONNACK OK
            let _ = s.read(&mut buf);
            let _ = s.write_all(&[0x90, 0x03, 0x00, 0x01, 0x80]); // SUBACK Failure 0x80
        });
        let mut client = super::cloud::MqttClient::connect("127.0.0.1", port, false, "cid", "t", b"w").unwrap();
        assert!(
            client.subscribe_and_wait(1, "dbd-swf/v1/test").is_err(),
            "SUBACK 0x80 must be treated as subscription failure"
        );
        server.join().unwrap();
    }
}

#[test]
#[ignore = "live internet test against broker.emqx.io:8883"]
fn live_cloud_six_char_room_syncs_two_peers_over_tls() {
    let mut host = SwfManager::new();
    let code = host.create_cloud_room("HostPlayer".into(), None);
    assert!(code.len() == 6 || code.starts_with("H-"));
    assert!(
        wait_until(Duration::from_secs(8), || host.is_connected()),
        "Host connected to live TLS broker (state={:?}, err={:?})",
        host.snapshot().state,
        host.snapshot().error
    );
    let final_code = host.snapshot().room_code;

    let mut friend = SwfManager::new();
    friend.join_cloud_room(final_code.clone(), "FriendPlayer".into()).unwrap();
    assert!(
        wait_until(Duration::from_secs(8), || {
            friend.is_connected()
                && host.snapshot().members.len() == 2
                && friend.snapshot().members.len() == 2
        }),
        "Friend joined live room {final_code} and both see 2 members"
    );

    host.publish_map(SwfMapWire {
        name_en: "Coal Tower".into(),
        name_ru: "Угольная башня".into(),
        realm: "The MacMillan Estate".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: now_epoch_ms(),
        from_intro: false,
        match_gen: 0,
    });
    friend.publish_chase(true, 11_000, None);

    let mut friend_got_map = false;
    assert!(
        wait_until(Duration::from_secs(6), || {
            for ev in friend.poll_inbound() {
                if let SwfInboundEvent::Map { data, .. } = ev {
                    if data.name_en == "Coal Tower" {
                        friend_got_map = true;
                    }
                }
            }
            friend_got_map && host.any_in_chase()
        }),
        "Encrypted Map and Chase synced live over TLS broker"
    );

    friend.leave();
    assert!(
        wait_until(Duration::from_secs(6), || host.snapshot().members.len() == 1),
        "Host saw Friend leave live room"
    );
    host.leave();
}

#[test]
fn welcome_hex_supports_legacy_owners_and_self_reconnect() {
    let legacy: SwfRoomSnapshotWire =
        serde_json::from_str(r#"{"hex":{"active":true,"names":["Ruin"]}}"#).unwrap();
    let mut state = SwfManagerState::disconnected();
    state.peer_id = "self".into();
    state.push_welcome_snapshot(legacy.clone());
    assert!(matches!(state.inbound.pop(), Some(SwfInboundEvent::Hex {
        from_peer_id, from_snapshot: true, ..
    }) if from_peer_id.is_empty()));

    let snapshot = SwfRoomSnapshotWire {
        hex_by_peer: vec![
            ("self".into(), vec!["Ruin".into()]),
            ("other".into(), vec!["Ruin".into()]),
        ],
        ..legacy
    };
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    state.push_welcome_snapshot(serde_json::from_slice(&encoded).unwrap());
    assert_eq!(state.inbound.len(), 1);
    assert!(matches!(state.inbound.pop(), Some(SwfInboundEvent::Hex {
        from_peer_id, from_snapshot: true, data, ..
    }) if from_peer_id == "other" && data.names == ["Ruin"]));
}

#[test]
fn cloud_welcome_preserves_each_hex_owner() {
    with_loopback_broker(|port| {
        let join = |nick: &str, host: bool| {
            let mut peer = SwfManager::new();
            peer.join_cloud_endpoint("127.0.0.1", port, false, "K7M9P2".into(), nick.into(), host);
            let startup = Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 3 });
            assert!(
                wait_until(startup, || peer.is_connected()),
                "Failed to connect {nick}"
            );
            peer
        };
        let alice = join("Alice", true);
        let bob = join("Bob", false);
        assert!(wait_until(Duration::from_secs(3), || alice
            .snapshot()
            .members
            .len()
            == 2));
        let active = |name: &str| SwfHexWire {
            active: true,
            names: vec![name.to_string()],
            sent_ms: 0,
            match_gen: 0,
        };
        alice.publish_hex(active("Ruin"));
        bob.publish_hex(active("Plaything"));
        assert!(wait_until(Duration::from_secs(3), || alice
            .poll_inbound()
            .iter()
            .any(
                |e| matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Plaything"])
            )));
        let late = join("Carol", false);
        let mut owners = std::collections::HashMap::new();
        assert!(wait_until(Duration::from_secs(3), || {
            for event in late.poll_inbound() {
                if let SwfInboundEvent::Hex {
                    from_peer_id,
                    from_snapshot: true,
                    data,
                    ..
                } = event
                {
                    owners.insert(from_peer_id, data.names);
                }
            }
            owners.len() == 2
        }));
        assert_eq!(owners[&alice.peer_id], ["Ruin"]);
        assert_eq!(owners[&bob.peer_id], ["Plaything"]);
    });
}

#[test]
fn cloud_reconnect_with_same_peer_id_clears_stale_hex_and_snapshot() {
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "K7M9P2".into(), "Alice".into(), true);
        let mut bob = SwfManager::new();
        bob.join_cloud_endpoint("127.0.0.1", port, false, "K7M9P2".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));
        let bob_id = bob.peer_id.clone();

        bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 100,
            match_gen: 0,
        });
        assert!(wait_until(Duration::from_secs(3), || {
            alice.poll_inbound().iter().any(|e| {
                matches!(
                    e,
                    SwfInboundEvent::Hex { from_peer_id, data, .. }
                        if from_peer_id == &bob_id && data.active
                )
            })
        }));

        // Simulate silent WiFi drop (no Leave packet!) followed by Bob reconnecting with the SAME
        // peer_id sending `Hello { want_reply: true }` over Cloud MQTT!
        let key = room_cipher_key("K7M9P2");
        let topic = format!("dbd-swf/v1/{}", room_topic_id("K7M9P2"));
        let mut raw = super::cloud::MqttClient::connect(
            "127.0.0.1",
            port,
            false,
            "bob-reconn",
            &topic,
            b"",
        )
        .unwrap();
        let hello = SwfWireMsg::Hello {
            member: SwfMemberWire {
                peer_id: bob_id.clone(),
                nick: "Bob".into(),
                is_host: false,
                in_chase: false,
                chase_elapsed_ms: 0,
                last_chase_sec: None,
                can_scan_map: true,
                can_scan_hex: true,
                in_match: true,
            },
            want_reply: true,
            auth_pk: None,
            auth_epoch: 0,
            auth_sig: String::new(),
        };
        let plain = serde_json::to_vec(&hello).unwrap();
        let sealed = seal_room_payload(&key, &plain);
        raw.publish(&topic, &sealed).unwrap();

        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|e| {
                    matches!(
                        e,
                        SwfInboundEvent::Hex { from_peer_id, data, from_snapshot: false, .. }
                            if from_peer_id == &bob_id && !data.active
                    )
                })
            }),
            "Bug #5 (Cloud B6.3): Cloud reconnect Hello(want_reply=true) with same peer_id must clear stale Hex"
        );

        // Late joiner Carol must NOT receive Bob's cleared stale Ruin in Alice's welcome snapshot!
        let mut carol = SwfManager::new();
        carol.join_cloud_endpoint("127.0.0.1", port, false, "K7M9P2".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            carol.is_connected() && carol.snapshot().members.len() == 3
        }));
        thread::sleep(Duration::from_millis(120));
        assert!(
            !carol
                .poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, .. } if data.active)),
            "Bug #5 (Cloud B6.3): welcome snapshot must not contain reconnected peer's cleared stale Hex"
        );
        carol.leave();
        bob.leave();
        alice.leave();
    });
}

#[test]
fn swf_sync_req_peer_left_guest_clear_guard_and_reconnect_gen() {
    // 1. Cloud MQTT loopback: SyncReq triggers both targeted Snapshot & SyncRequested on leader,
    //    and clean Leave emits SwfInboundEvent::PeerLeft to remaining teammates.
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "S9N3Q2".into(), "Alice".into(), true);
        assert!(wait_until(Duration::from_secs(4), || alice.is_connected()));
        assert_eq!(alice.connection_gen(), 1);
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: "Угольная башня".into(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: false,
        match_gen: 0,
        }));
        assert!(alice.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Погибель (Ruin)".into()],
            sent_ms: 1001,
            match_gen: 0,
        }));
        // Ensure Alice's worker has processed both publishes into `local_snapshot` BEFORE Bob
        // connects and requests the initial Welcome snapshot!
        assert!(wait_until(Duration::from_secs(3), || {
            alice.snapshot().tx_count >= 2
        }));

        bob.join_cloud_endpoint("127.0.0.1", port, false, "S9N3Q2".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            bob.is_connected() && bob.snapshot().members.len() == 2 && alice.snapshot().members.len() == 2
        }));
        // Drain initial Welcome snapshot before testing explicit SyncReq!
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, from_snapshot: true, .. } if data.active))
        }));
        let _ = alice.poll_inbound();
        let _ = bob.poll_inbound();

        assert!(bob.request_room_sync("test_cloud"));
        assert_eq!(bob.diag_summary().sync_req_sent, 1);

        let mut alice_got_sync_req = false;
        let mut bob_got_snap_hex = false;
        assert!(
            wait_until(Duration::from_secs(4), || {
                for ev in alice.poll_inbound() {
                    if matches!(ev, SwfInboundEvent::SyncRequested { .. }) {
                        alice_got_sync_req = true;
                    }
                }
                for ev in bob.poll_inbound() {
                    if matches!(ev, SwfInboundEvent::Hex { data, from_snapshot: true, .. } if data.active) {
                        bob_got_snap_hex = true;
                    }
                }
                alice_got_sync_req && bob_got_snap_hex
            }),
            "Cloud SyncReq must emit SyncRequested on Alice ({alice_got_sync_req}) and targeted Snapshot Hex on Bob ({bob_got_snap_hex})"
        );
        assert!(alice.diag_summary().sync_req_rx >= 1);

        // Bob leaves -> Alice receives PeerLeft!
        let bob_id = bob
            .snapshot()
            .members
            .into_iter()
            .find(|m| m.is_local)
            .unwrap()
            .peer_id;
        bob.leave();
        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::PeerLeft { peer_id } if peer_id == &bob_id)
                })
            }),
            "Cloud Leave must emit SwfInboundEvent::PeerLeft to remaining teammates"
        );
        alice.leave();
    });

    // 2. DirectHost: guest ClearSnapshot MUST NOT wipe host snapshot; SyncReq returns targeted
    //    Snapshot to requester and forwards SyncRequested to host & other guests; DirectClient
    //    reconnect increments connection_gen() and diag_summary.reconnect_count.
    let mut host = SwfManager::new();
    let invite = host
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), None)
        .expect("start direct host");
    assert!(wait_until(Duration::from_secs(3), || host.is_connected()));
    let port = host.snapshot().host_port;
    assert!(host.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Пожирание надежды (Devour Hope)".into()],
        sent_ms: 2000,
            match_gen: 0,
    }));

    let mut guest1 = SwfManager::new();
    guest1.join_auto(&invite, "", "Guest1".into()).unwrap();
    assert!(wait_until(Duration::from_secs(3), || {
        guest1.is_connected() && host.snapshot().members.len() == 2
    }));
    let _ = guest1.poll_inbound();
    let _ = host.poll_inbound();

    // Guest 1 returns to Lobby and calls clear_local_snapshot() -> must NOT wipe Host's snapshot!
    guest1.clear_local_snapshot();
    thread::sleep(Duration::from_millis(120));

    let mut guest2 = SwfManager::new();
    guest2.join_auto(&invite, "", "Guest2".into()).unwrap();
    assert!(wait_until(Duration::from_secs(3), || {
        guest2.is_connected() && host.snapshot().members.len() == 3
    }));
    assert!(
        wait_until(Duration::from_secs(3), || {
            guest2.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, from_snapshot: true, .. } if data.active)
            })
        }),
        "DirectHost must ignore guest ClearSnapshot so Guest2 still gets Host's active Hex"
    );
    let _ = host.poll_inbound();
    let _ = guest1.poll_inbound();
    let _ = guest2.poll_inbound();

    assert!(guest2.request_room_sync("test_direct"));
    let (mut host_sync, mut g1_sync, mut g2_snap) = (false, false, false);
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in host.poll_inbound() {
                if matches!(ev, SwfInboundEvent::SyncRequested { .. }) {
                    host_sync = true;
                }
            }
            for ev in guest1.poll_inbound() {
                if matches!(ev, SwfInboundEvent::SyncRequested { .. }) {
                    g1_sync = true;
                }
            }
            for ev in guest2.poll_inbound() {
                if matches!(ev, SwfInboundEvent::Hex { data, from_snapshot: true, .. } if data.active) {
                    g2_snap = true;
                }
            }
            host_sync && g1_sync && g2_snap
        }),
        "DirectHost SyncReq must deliver Snapshot to requester ({g2_snap}) and forward SyncRequested to Host ({host_sync}) & Guest1 ({g1_sync})"
    );

    // Restart DirectHost on the exact same port while Guest1 stays connected -> verify Guest1
    // reconnects automatically, bumps connection_gen() > 1, and records reconnect_count >= 1!
    let gen_before = guest1.connection_gen();
    let code = host.snapshot().room_code;
    guest2.leave();
    host.leave();
    thread::sleep(Duration::from_millis(150));
    let mut host2 = SwfManager::new();
    host2
        .start_direct_host("127.0.0.1", "127.0.0.1", port, "Host".into(), Some(code))
        .expect("rebind direct host on same port");
    assert!(
        wait_until(Duration::from_secs(6), || {
            guest1.is_connected() && guest1.connection_gen() > gen_before
        }),
        "DirectClient must reconnect and bump connection_gen() (was {gen_before}, now {})",
        guest1.connection_gen()
    );
    assert!(
        guest1.diag_summary().reconnect_count >= 1,
        "DirectClient reconnect must increment diag reconnect_count"
    );
    guest1.leave();
    host2.leave();

    // 3. WebSocket Relay loopback: SyncReq -> server replies with Snapshot AND forwards SyncReq.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ws_port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
        let mut req = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = sock.read(&mut buf).unwrap();
            req.extend_from_slice(&buf[..n]);
            if req.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let req_str = std::str::from_utf8(&req).unwrap();
        let key = req_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim())
            })
            .unwrap();
        let accept = ws_accept_key(key);
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        sock.write_all(resp.as_bytes()).unwrap();

        let read_client_frame = |s: &mut std::net::TcpStream| -> (u8, Vec<u8>) {
            let mut hdr = [0u8; 2];
            s.read_exact(&mut hdr).unwrap();
            let opcode = hdr[0] & 0x0F;
            let mut len = (hdr[1] & 0x7F) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                s.read_exact(&mut ext).unwrap();
                len = u16::from_be_bytes(ext) as usize;
            }
            let mut mask = [0u8; 4];
            s.read_exact(&mut mask).unwrap();
            let mut payload = vec![0u8; len];
            s.read_exact(&mut payload).unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            (opcode, payload)
        };
        let send_server_text = |s: &mut std::net::TcpStream, msg: &SwfWireMsg| {
            let payload = serde_json::to_vec(msg).unwrap();
            let mut frame = Vec::with_capacity(payload.len() + 4);
            frame.push(0x81);
            if payload.len() < 126 {
                frame.push(payload.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(&payload);
            s.write_all(&frame).unwrap();
        };

        let (_, join_bytes) = read_client_frame(&mut sock);
        let client_pid = match serde_json::from_slice::<SwfWireMsg>(&join_bytes).unwrap() {
            SwfWireMsg::Join { peer_id, .. } => peer_id,
            other => panic!("expected Join, got {other:?}"),
        };
        send_server_text(
            &mut sock,
            &SwfWireMsg::Welcome {
                room: "WSYNC1".into(),
                members: vec![
                    SwfMemberWire {
                        peer_id: client_pid.clone(),
                        nick: "Tester".into(),
                        is_host: false,
                        in_chase: false,
                        chase_elapsed_ms: 0,
                        last_chase_sec: None,
                        can_scan_map: true,
                        can_scan_hex: true,
                        in_match: true,
                    },
                    SwfMemberWire {
                        peer_id: "peer99".into(),
                        nick: "Friend".into(),
                        is_host: true,
                        in_chase: false,
                        chase_elapsed_ms: 0,
                        last_chase_sec: None,
                        can_scan_map: true,
                        can_scan_hex: true,
                        in_match: true,
                    },
                ],
                snapshot: SwfRoomSnapshotWire::default(),
            },
        );
        // Wait for SyncReq from client, then respond with Snapshot + incoming SyncReq from peer99.
        loop {
            let (op, bytes) = read_client_frame(&mut sock);
            if op != 0x1 {
                continue;
            }
            if let Ok(SwfWireMsg::SyncReq { .. }) = serde_json::from_slice::<SwfWireMsg>(&bytes) {
                send_server_text(
                    &mut sock,
                    &SwfWireMsg::Snapshot {
                        peer_id: "relay".into(),
                        target_peer_id: Some(client_pid.clone()),
                        snapshot: SwfRoomSnapshotWire {
                            map: None,
                            hex: Some(SwfHexWire {
                                active: true,
                                names: vec!["Игрушка (Plaything)".into()],
                                sent_ms: 3000,
            match_gen: 0,
                            }),
                            hex_by_peer: vec![("peer99".into(), vec!["Игрушка (Plaything)".into()])],
                            hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                            authoritative_hex: false,
                            perks: None,
                            map_pins: Vec::new(),
                            authoritative_pins: false,
                        },
                    },
                );
                send_server_text(
                    &mut sock,
                    &SwfWireMsg::SyncReq {
                        peer_id: "peer99".into(),
                    },
                );
                break;
            }
        }
        thread::sleep(Duration::from_millis(150));
    });

    let mut ws = SwfManager::new();
    ws.join_auto("WSYNC1", &format!("ws://127.0.0.1:{ws_port}"), "Tester".into())
        .unwrap();
    assert!(wait_until(Duration::from_secs(3), || ws.is_connected()));
    let _ = ws.poll_inbound();
    assert!(ws.request_room_sync("test_ws"));
    let (mut got_snap, mut got_req) = (false, false);
    assert!(
        wait_until(Duration::from_secs(3), || {
            for ev in ws.poll_inbound() {
                match ev {
                    SwfInboundEvent::Hex { data, from_snapshot: true, .. } if data.active => {
                        got_snap = true;
                    }
                    SwfInboundEvent::SyncRequested { from_peer_id } if from_peer_id == "peer99" => {
                        got_req = true;
                    }
                    _ => {}
                }
            }
            got_snap && got_req
        }),
        "WsClient must handle both Snapshot ({got_snap}) and incoming SyncReq ({got_req})"
    );
    assert!(ws.diag_summary().sync_req_sent >= 1);
    assert!(ws.diag_summary().sync_req_rx >= 1);
    ws.leave();
    server.join().unwrap();
}

#[test]
fn swf_review_cloud_failover_guard_snapshot_non_clobber_and_direct_peer_left() {
    // 1a. Cloud failover BEFORE initial connect (`!ever_connected`): closed primary port fails over
    //     to backup broker, sets `H-` prefix + `failover_used == true`, and connects cleanly!
    with_loopback_broker(|backup_port| {
        let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let mut host = SwfManager::new();
        host.create_cloud_endpoint_with_backup(
            "127.0.0.1",
            dead_port,
            "127.0.0.1",
            backup_port,
            "F1A2B3".into(),
            "Host".into(),
        );
        assert!(
            wait_until(Duration::from_secs(10), || host.is_connected()),
            "Cloud host must fail over to backup broker when primary is unreachable initially"
        );
        let snap = host.snapshot();
        assert!(snap.failover_used, "failover_used must be true after initial failover");
        assert_eq!(snap.room_code, "H-F1A2B3", "failover must prefix room code with H-");
        host.leave();
    });

    // 1b. Cloud mid-session drop AFTER `ever_connected == true`: host MUST NOT fail over to backup
    //     or rename room code to `H-...` (staying on original code so teammates stay on the same broker!).
    with_loopback_broker(|backup_port| {
        let primary_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let primary_port = primary_listener.local_addr().unwrap().port();
        let accept_once = thread::spawn(move || {
            let (mut sock, _) = primary_listener.accept().unwrap();
            let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
            let mut buf = [0u8; 512];
            // Read CONNECT -> reply CONNACK (0x20 0x02 0x00 0x00)
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(&[0x20, 0x02, 0x00, 0x00]);
            // Read SUBSCRIBE -> reply SUBACK (0x90 0x03 0x00 0x01 0x00)
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(&[0x90, 0x03, 0x00, 0x01, 0x00]);
            // Let host finish initial Hello + mark_connected (`ever_connected = true`), then drop!
            thread::sleep(Duration::from_millis(250));
            drop(sock);
            drop(primary_listener);
        });

        let mut host = SwfManager::new();
        host.create_cloud_endpoint_with_backup(
            "127.0.0.1",
            primary_port,
            "127.0.0.1",
            backup_port,
            "K9M8N7".into(),
            "Host".into(),
        );
        assert!(wait_until(Duration::from_secs(4), || host.is_connected()));
        accept_once.join().unwrap();
        // Wait for host to detect drop and attempt reconnects (which must NOT fail over to backup!).
        assert!(wait_until(Duration::from_secs(4), || {
            host.snapshot().state == SwfConnState::Reconnecting
        }));
        thread::sleep(Duration::from_millis(1400));
        let snap = host.snapshot();
        assert!(
            !snap.failover_used,
            "Mid-session drop after ever_connected must NEVER fail over onto backup broker!"
        );
        assert_eq!(
            snap.room_code, "K9M8N7",
            "Mid-session drop must preserve original room code instead of splitting host onto H-..."
        );
        host.leave();
    });

    // 2. Cloud Snapshot non-clobber & non-wipe:
    //    - Older Snapshot Map (`sent_ms = 1000`) MUST NOT overwrite Bob's newer Map (`sent_ms = 5000`)
    //      NOR leak into Bob's `poll_inbound()`.
    //    - Map-only/empty-Hex Snapshot MUST NOT wipe Carol's live Hex from Bob's `peer_hexes`!
    with_loopback_broker(|port| {
        let mut bob = SwfManager::new();
        let mut carol = SwfManager::new();
        bob.join_cloud_endpoint("127.0.0.1", port, false, "SNAP99".into(), "Bob".into(), false);
        carol.join_cloud_endpoint("127.0.0.1", port, false, "SNAP99".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            bob.is_connected() && carol.is_connected() && bob.snapshot().members.len() == 2
        }));

        // Carol publishes newer Map (sent_ms = 5000) and active Hex: Plaything.
        assert!(carol.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: "Угольная башня".into(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: false,
        match_gen: 0,
        }));
        assert!(carol.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 5001,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Plaything"]))
        }));
        let _ = bob.poll_inbound();

        // Inject a lagging leader's older Snapshot (map sent_ms = 1000, empty hex!) directly on broker.
        let key = codec::room_cipher_key("SNAP99");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("SNAP99"));
        let mut raw = cloud::MqttClient::connect(
            "127.0.0.1",
            port,
            false,
            "lagging-leader",
            &topic,
            &[],
        )
        .unwrap();
        let lagging_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: Some(SwfMapWire {
                    name_en: "Badham Preschool".into(),
                    name_ru: String::new(),
                    realm: "Springwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 1000,
                    from_intro: false,
        match_gen: 0,
                }),
                hex: None,
                hex_by_peer: Vec::new(),
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed = codec::seal_room_payload(&key, &serde_json::to_vec(&lagging_snap).unwrap());
        raw.publish(&topic, &sealed).unwrap();
        thread::sleep(Duration::from_millis(180));

        // Bob MUST NOT have received the older "Badham Preschool" Map in `poll_inbound()`!
        let leaked_old_map = bob.poll_inbound().into_iter().any(|e| {
            matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == "Badham Preschool")
        });
        assert!(
            !leaked_old_map,
            "Lagging Snapshot with older sent_ms must NOT leak into inbound events and clobber newer Map"
        );

        // Now Carol leaves -> Bob is the remaining leader -> Dave joins and MUST STILL receive
        // Coal Tower (sent_ms = 5000), NOT Badham! Wait: keep Carol connected so Carol's Hex stays
        // active and force Bob as leader by giving Dave a fresh SyncReq / checking Bob's snapshot.
        // Instead, have Bob have the smallest peer_id or simply have Dave join with Carol still in room:
        // Wait — if Bob's `peer_hexes` was wiped, and Bob had smaller `peer_id` than Carol, Dave would miss Plaything!
        // Verify directly by making Bob the sole host-promoted peer after a fake peer "peer-keep" owns a Hex!
        let peer_keep_hex = SwfWireMsg::Hex {
            peer_id: "peer-keep".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Devour Hope".into()],
                sent_ms: 5002,
            match_gen: 0,
            },
        };
        let sealed_keep =
            codec::seal_room_payload(&key, &serde_json::to_vec(&peer_keep_hex).unwrap());
        raw.publish(&topic, &sealed_keep).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { from_peer_id, .. } if from_peer_id == "peer-keep")
            })
        }));
        // Send another hex-empty Snapshot to Bob — MUST NOT wipe "peer-keep"'s Devour Hope from Bob's `peer_hexes`!
        let sealed_snap2 =
            codec::seal_room_payload(&key, &serde_json::to_vec(&lagging_snap).unwrap());
        raw.publish(&topic, &sealed_snap2).unwrap();
        thread::sleep(Duration::from_millis(150));

        carol.leave();
        assert!(wait_until(Duration::from_secs(3), || bob.snapshot().members.len() == 1));
        let mut dave = SwfManager::new();
        dave.join_cloud_endpoint("127.0.0.1", port, false, "SNAP99".into(), "Dave".into(), false);
        assert!(wait_until(Duration::from_secs(4), || dave.is_connected()));
        let (mut dave_got_coal, mut dave_got_devour) = (false, false);
        assert!(
            wait_until(Duration::from_secs(4), || {
                for ev in dave.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Coal Tower" =>
                        {
                            dave_got_coal = true;
                        }
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. }
                            if data.names.iter().any(|n| n.contains("Devour Hope")) =>
                        {
                            dave_got_devour = true;
                        }
                        _ => {}
                    }
                }
                dave_got_coal && dave_got_devour
            }),
            "Bob's snapshot must preserve newer Coal Tower ({dave_got_coal}) and live remote Devour Hope ({dave_got_devour}) after lagging hex-empty Snapshot"
        );
        dave.leave();
        bob.leave();
    });

    // 3. DirectClient receives ordered `PeerLeft` when another guest disconnects (eliminates
    //    Welcome -> fast-disconnect ghost-Hex race on Direct TCP & Relay clients).
    let mut host = SwfManager::new();
    let invite = host
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), None)
        .unwrap();
    assert!(wait_until(Duration::from_secs(3), || host.is_connected()));
    let mut guest1 = SwfManager::new();
    let mut guest2 = SwfManager::new();
    guest1.join_auto(&invite, "", "Guest1".into()).unwrap();
    guest2.join_auto(&invite, "", "Guest2".into()).unwrap();
    assert!(wait_until(Duration::from_secs(3), || {
        guest1.is_connected()
            && guest2.is_connected()
            && guest2.snapshot().members.len() == 3
    }));
    let guest1_id = guest1
        .snapshot()
        .members
        .into_iter()
        .find(|m| m.is_local)
        .unwrap()
        .peer_id;
    let _ = guest2.poll_inbound();

    guest1.leave();
    assert!(
        wait_until(Duration::from_secs(3), || {
            guest2.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::PeerLeft { peer_id } if peer_id == &guest1_id)
            })
        }),
        "DirectClient must emit SwfInboundEvent::PeerLeft when another guest disconnects"
    );
    guest2.leave();
    host.leave();
}

#[test]
fn swf_r2_direct_roster_rev_snapshot_ordering_backpressure_cloud_failover_and_stale_chase() {
    // 1. H10: Monotonic roster_rev prevents stale out-of-order roster from overwriting a newer one.
    {
        let mut st = SwfManagerState::disconnected();
        st.peer_id = "host".into();
        let mk = |id: &str| SwfMemberWire {
            peer_id: id.into(),
            nick: id.into(),
            is_host: id == "host",
            in_chase: false,
            chase_elapsed_ms: 0,
            last_chase_sec: None,
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        };
        assert!(st
            .set_members_from_wire_rev(5, vec![mk("host"), mk("bob"), mk("carol")])
            .is_some());
        assert_eq!(st.members.len(), 3);
        assert!(
            st.set_members_from_wire_rev(3, vec![mk("host")]).is_none(),
            "H10: older roster_rev must be ignored so concurrent threads cannot regress roster"
        );
        assert_eq!(st.members.len(), 3);
        assert!(st.set_members_from_wire_rev(6, vec![mk("host"), mk("bob")]).is_some());
        assert_eq!(st.members.len(), 2);
    }

    // 2. Item 12: Remote chase expires automatically after >= 45s without heartbeat; local stays active.
    {
        let mut st = SwfManagerState::disconnected();
        st.state = SwfConnState::Connected;
        st.peer_id = "local".into();
        st.set_members_from_wire(vec![
            SwfMemberWire {
                peer_id: "local".into(),
                nick: "Me".into(),
                is_host: true,
                in_chase: true,
                chase_elapsed_ms: 5000,
                last_chase_sec: None,
                can_scan_map: true,
                can_scan_hex: true,
                in_match: true,
            },
            SwfMemberWire {
                peer_id: "remote1".into(),
                nick: "Alice".into(),
                is_host: false,
                in_chase: true,
                chase_elapsed_ms: 12000,
                last_chase_sec: None,
                can_scan_map: true,
                can_scan_hex: true,
                in_match: true,
            },
        ]);
        let stale_at = Instant::now() - Duration::from_secs(46);
        st.members[0].chase_updated_at = stale_at;
        st.members[1].chase_updated_at = stale_at;

        let now = Instant::now();
        assert!(st.members[0].is_active_chase(now), "local chase must not auto-expire");
        assert!(
            !st.members[1].is_active_chase(now),
            "remote chase >= 45s without heartbeat must expire"
        );
        let snap = st.to_snapshot();
        assert!(snap.members[0].in_chase);
        assert!(
            !snap.members[1].in_chase,
            "to_snapshot must expire stale remote in_chase"
        );
        let cfg = crate::config::Config::default();
        let pm_stale = render_swf_party_overlay(&cfg, &snap, now, false)
            .expect("connected party overlay stays visible");
        let mut snap_idle_remote = snap.clone();
        snap_idle_remote.members[1].in_chase = false;
        let pm_idle = render_swf_party_overlay(&cfg, &snap_idle_remote, now, false).unwrap();
        assert_eq!(
            pm_stale.data(),
            pm_idle.data(),
            "stale remote chase must render as non-chasing on party overlay"
        );
    }

    // 3. Item 16: Diagnostic detail strings are capped at 160 chars (UTF-8 safe).
    {
        let mut st = SwfManagerState::disconnected();
        let long_ru = "Порча ".repeat(50);
        assert!(long_ru.chars().count() > 160);
        st.push_diag(SwfDiagDir::Sys, "test", long_ru);
        let ev = st.diag_events.back().unwrap();
        assert!(ev.detail.chars().count() <= 160);
        assert!(ev.detail.ends_with('…'));
    }

    // 4. Item 10a: Cloud MQTT initial subscribe_and_wait failure (SUBACK 0x80) fails over to backup broker!
    with_loopback_broker(|backup_port| {
        let subfail_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let subfail_port = subfail_listener.local_addr().unwrap().port();
        let subfail_srv = thread::spawn(move || {
            let (mut sock, _) = subfail_listener.accept().unwrap();
            let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(&[0x20, 0x02, 0x00, 0x00]); // CONNACK OK
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(&[0x90, 0x03, 0x00, 0x01, 0x80]); // SUBACK 0x80 failure!
            thread::sleep(Duration::from_millis(80));
        });

        let mut host = SwfManager::new();
        host.create_cloud_endpoint_with_backup(
            "127.0.0.1",
            subfail_port,
            "127.0.0.1",
            backup_port,
            "SUB901".into(),
            "Host".into(),
        );
        assert!(
            wait_until(Duration::from_secs(6), || host.is_connected()),
            "Item 10: Cloud host must fail over to backup broker when primary SUBACK fails"
        );
        let snap = host.snapshot();
        assert!(snap.failover_used);
        assert_eq!(snap.room_code, "H-SUB901");
        host.leave();
        subfail_srv.join().unwrap();
    });

    // 5. Item 10b & Item 3 (Cloud): Undated Snapshot (sent_ms == 0) MUST NOT overwrite dated Map/Perks,
    //    AND Host release_lobby_snapshot preserves live teammate Hex/Map while releasing Host's Hex!
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "CLD010".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "CLD010".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        // Alice publishes dated Map (sent_ms=5000) & dated Perks (sent_ms=5001) & Hex Ruin; Bob publishes Hex Plaything.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(alice.publish_perks(SwfPerksWire {
            rows: vec![SwfPerkRowWire {
                portrait_q: None,
                perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                perk_bgs: [[0; 3]; 4],
                tab_names: vec!["Alice".into()],
                is_obsession: false,
            }],
            sent_ms: 5001,
        }));
        assert!(alice.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 5002,
            match_gen: 0,
        }));
        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 5003,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            alice.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Plaything"])
            })
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| matches!(e, SwfInboundEvent::Perks { .. }))
        }));
        let _ = bob.poll_inbound();

        // Inject undated Snapshot (sent_ms == 0) for Bob -> MUST NOT overwrite Bob's dated Map/Perks!
        let key = codec::room_cipher_key("CLD010");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("CLD010"));
        let mut raw = cloud::MqttClient::connect("127.0.0.1", port, false, "undated-ldr", &topic, &[]).unwrap();
        let undated_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: Some(SwfMapWire {
                    name_en: "Badham Preschool".into(),
                    name_ru: String::new(),
                    realm: "Springwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 0,
                    from_intro: false,
        match_gen: 0,
                }),
                hex: None,
                hex_by_peer: Vec::new(),
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: Some(SwfPerksWire {
                    rows: vec![SwfPerkRowWire {
                        portrait_q: None,
                        perk_ids: [Some("perk_survivor_kindred".into()), None, None, None],
                        perk_bgs: [[0; 3]; 4],
                        tab_names: vec!["Old".into()],
                        is_obsession: false,
                    }],
                    sent_ms: 0,
                }),
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed = codec::seal_room_payload(&key, &serde_json::to_vec(&undated_snap).unwrap());
        raw.publish(&topic, &sealed).unwrap();
        thread::sleep(Duration::from_millis(160));
        let leaked_undated = bob.poll_inbound().into_iter().any(|e| {
            matches!(e, SwfInboundEvent::Map { ref data, .. } if data.name_en == "Badham Preschool")
                || matches!(e, SwfInboundEvent::Perks { ref data, .. } if data.sent_ms == 0)
        });
        assert!(
            !leaked_undated,
            "Item 10: undated Snapshot (sent_ms==0) must NOT overwrite dated Map/Perks"
        );

        // Host Alice dies early -> calls release_lobby_snapshot() while Bob still holds Plaything!
        alice.release_lobby_snapshot();
        thread::sleep(Duration::from_millis(120));
        let mut carol = SwfManager::new();
        carol.join_cloud_endpoint("127.0.0.1", port, false, "CLD010".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let (mut got_coal, mut got_plaything, mut got_ruin) = (false, false, false);
        assert!(
            wait_until(Duration::from_secs(4), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Coal Tower" => got_coal = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. } => {
                            if data.names.iter().any(|n| n.contains("Plaything")) {
                                got_plaything = true;
                            }
                            if data.names.iter().any(|n| n.contains("Ruin")) {
                                got_ruin = true;
                            }
                        }
                        _ => {}
                    }
                }
                got_coal && got_plaything
            }),
            "Item 3 (Cloud): Host release_lobby_snapshot must keep Coal Tower ({got_coal}) and Bob's Plaything ({got_plaything})"
        );
        assert!(
            !got_ruin,
            "Item 3 (Cloud): Host release_lobby_snapshot must drop Host's own Ruin"
        );
        carol.leave();
        bob.leave();
        alice.leave();
    });

    // 6. H09 & H08 (Direct TCP): Snapshot ordered strictly before later cleanse inside hub lock,
    //    AND wedged slow guest hitting >=4 consecutive critical drops is force-closed!
    {
        use std::io::{BufRead, BufReader};
        use std::net::TcpStream;
        let mut host = SwfManager::new();
        let _ = host
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("ORD009".into()))
            .unwrap();
        assert!(wait_until(Duration::from_secs(3), || host.is_connected()));
        let port = host.snapshot().host_port;

        // H09: Host sets active Hex -> Guest sends SyncReq, immediately Host cleanses -> Guest must
        // never see Hex{active:false} BEFORE Snapshot{hex:active}!
        assert!(host.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 100,
            match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(60));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(
            s,
            r#"{{"type":"join","room":"ORD009","peer_id":"g_ord","nick":"Ord","protocol":1,"can_scan_map":true,"can_scan_hex":true}}"#
        )
        .unwrap();
        s.flush().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut welcome_line = String::new();
        r.read_line(&mut welcome_line).unwrap();
        assert!(welcome_line.contains("\"welcome\""));

        writeln!(s, r#"{{"type":"sync_req","peer_id":"g_ord"}}"#).unwrap();
        s.flush().unwrap();
        thread::sleep(Duration::from_millis(30));
        assert!(host.publish_hex(SwfHexWire {
            active: false,
            names: Vec::new(),
            sent_ms: 200,
            match_gen: 0,
        }));
        let mut saw_snap_idx = None;
        let mut saw_cleanse_idx = None;
        let mut idx = 0usize;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && (saw_snap_idx.is_none() || saw_cleanse_idx.is_none()) {
            let mut line = String::new();
            match r.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if line.contains("\"snapshot\"") && saw_snap_idx.is_none() {
                        saw_snap_idx = Some(idx);
                    }
                    if line.contains("\"hex\"") && line.contains("\"active\":false") && saw_cleanse_idx.is_none() {
                        saw_cleanse_idx = Some(idx);
                    }
                    idx += 1;
                }
                Err(_) => break,
            }
        }
        if let (Some(si), Some(ci)) = (saw_snap_idx, saw_cleanse_idx) {
            assert!(
                si < ci,
                "H09: SyncReq Snapshot (idx={si}) must NEVER arrive after later Hex cleanse (idx={ci})"
            );
        }
        drop(r);
        drop(s);
        host.leave();

        // H08: Deterministic backpressure convergence test (transient recovery -> catch-up Snapshot+Members,
        // quiet-room authoritative empty Hex recovery, and 4 consecutive critical drops -> force_close).
        super::direct::verify_hub_backpressure_convergence();
    }
}

#[test]
fn swf_r3_p1_in_match_presence_cloud_tombstones_and_direct_replaced_conn() {
    // 1. R01 (DirectHost & Cloud): Host enters Lobby while surviving teammate Bob is `in_match=true`
    //    with NO active Hex and NO active Chase -> shared Map + Perks MUST be preserved!
    //    Once Bob also transitions to Lobby (`in_match=false`), snapshot wipes cleanly.
    {
        let mut host = SwfManager::new();
        let invite = host
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("R01DIR".into()))
            .unwrap();
        assert!(wait_until(Duration::from_secs(3), || host.is_connected()));
        let mut bob = SwfManager::new();
        bob.set_local_presence(true, true, true);
        bob.join_auto(&invite, "", "Bob".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            bob.is_connected() && host.snapshot().members.len() == 2
        }));
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(host.publish_perks(SwfPerksWire {
            rows: vec![SwfPerkRowWire {
                portrait_q: None,
                perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                perk_bgs: [[0; 3]; 4],
                tab_names: vec!["Bob".into()],
                is_obsession: false,
            }],
            sent_ms: 5001,
        }));
        thread::sleep(Duration::from_millis(80));

        // Host enters Lobby (no Hex, no Chase on Bob, ONLY `in_match == true` on Bob!).
        host.set_local_presence(true, false, false);
        host.release_lobby_snapshot();
        thread::sleep(Duration::from_millis(80));

        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, false);
        carol.join_auto(&invite, "", "Carol".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || carol.is_connected()));
        let (mut got_map, mut got_perks) = (false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Coal Tower" => got_map = true,
                        SwfInboundEvent::Perks { from_snapshot: true, .. } => got_perks = true,
                        _ => {}
                    }
                }
                got_map && got_perks
            }),
            "R01 (Direct): Host Lobby exit must preserve Map ({got_map}) & Perks ({got_perks}) while Bob is in_match without Hex/Chase"
        );
        carol.leave();

        // R01 (Direct): Host enters Lobby while Bob is in Lobby (`in_match=false`) EXCEPT Bob is
        // still chasing (`in_chase=true`) -> snapshot preserved until Bob's chase stops, then wipes!
        bob.publish_chase(true, 3000, None);
        thread::sleep(Duration::from_millis(60));
        bob.set_local_presence(true, false, false);
        thread::sleep(Duration::from_millis(80));
        bob.publish_chase(false, 0, None);
        thread::sleep(Duration::from_millis(120));
        let mut dave_chase = SwfManager::new();
        dave_chase.join_auto(&invite, "", "DaveChase".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || dave_chase.is_connected()));
        thread::sleep(Duration::from_millis(120));
        assert!(
            !dave_chase.poll_inbound().iter().any(|e| matches!(
                e,
                SwfInboundEvent::Map { from_snapshot: true, .. }
                    | SwfInboundEvent::Perks { from_snapshot: true, .. }
            )),
            "R01 (Direct): stopping the last active Chase after Lobby transition must wipe shared snapshot"
        );
        dave_chase.leave();

        // Also verify final-guest disconnect while Host is in Lobby wipes shared snapshot!
        bob.set_local_presence(true, true, true);
        thread::sleep(Duration::from_millis(60));
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5100,
            from_intro: true,
        match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(60));
        bob.leave();
        thread::sleep(Duration::from_millis(120));
        let mut dave = SwfManager::new();
        dave.join_auto(&invite, "", "Dave".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || dave.is_connected()));
        thread::sleep(Duration::from_millis(120));
        assert!(
            !dave.poll_inbound().iter().any(|e| matches!(
                e,
                SwfInboundEvent::Map { from_snapshot: true, .. }
                    | SwfInboundEvent::Perks { from_snapshot: true, .. }
            )),
            "R01 (Direct): shared snapshot must clear when the last active guest disconnects while host is in Lobby"
        );
        dave.leave();
        bob.leave();
        host.leave();
    }

    // 2. R01 (Cloud) + R03 (Cloud delayed active Hex Snapshot after live cleanse + live Map/Perks freshness):
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.set_local_presence(true, true, true);
        bob.set_local_presence(true, true, true);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        // R01 (Cloud): Alice publishes Map (no Hex, no Chase on Bob), then enters Lobby.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == "Coal Tower"))
        }));
        alice.set_local_presence(true, false, false);
        alice.release_lobby_snapshot();
        thread::sleep(Duration::from_millis(120));

        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, false);
        carol.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        assert!(
            wait_until(Duration::from_secs(3), || {
                carol.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Map { data, from_snapshot: true, .. } if data.name_en == "Coal Tower")
                })
            }),
            "R01 (Cloud): Host Lobby exit must preserve Map while Bob is in_match without Hex/Chase"
        );

        // R03a: Live Hex activate (sent_ms=6000) -> live Hex cleanse (sent_ms=7000) -> delayed
        // Snapshot from lagging leader carrying old active Hex (sent_ms=6000) MUST NOT resurrect it!
        // Also test NEW-01a: mapless stale Match 1 Hex snapshot (`sent_ms=4000 < intro 5000`) from
        // an unseen peer `"old-m1-peer"` MUST be rejected across the Match 2 intro boundary!
        let alice_id = alice.peer_id.clone();
        assert!(alice.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 6000,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, .. } if data.active))
        }));
        assert!(alice.publish_hex(SwfHexWire {
            active: false,
            names: Vec::new(),
            sent_ms: 7000,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, .. } if !data.active))
        }));
        let _ = bob.poll_inbound();

        let key = codec::room_cipher_key("R03CLD");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("R03CLD"));
        let mut raw = cloud::MqttClient::connect("127.0.0.1", port, false, "r03-lag", &topic, &[]).unwrap();

        let delayed_hex_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: None,
                hex: Some(SwfHexWire {
                    active: true,
                    names: vec!["Ruin".into()],
                    sent_ms: 6000,
            match_gen: 0,
                }),
                hex_by_peer: vec![(alice_id.clone(), vec!["Ruin".into()])],
                hex_ts_by_peer: vec![(alice_id.clone(), 6000)],
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_snap =
            codec::seal_room_payload(&key, &serde_json::to_vec(&delayed_hex_snap).unwrap());
        raw.publish(&topic, &sealed_snap).unwrap();

        let mapless_m1_hex_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: None,
                hex: Some(SwfHexWire {
                    active: true,
                    names: vec!["Devour Hope".into()],
                    sent_ms: 4000,
            match_gen: 0,
                }),
                hex_by_peer: vec![("old-m1-peer".into(), vec!["Devour Hope".into()])],
                hex_ts_by_peer: vec![("old-m1-peer".into(), 4000)],
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_m1_hex =
            codec::seal_room_payload(&key, &serde_json::to_vec(&mapless_m1_hex_snap).unwrap());
        raw.publish(&topic, &sealed_m1_hex).unwrap();

        // Also inject a multi-owner LEGACY Hex snapshot (empty `hex_ts_by_peer`, aggregate
        // `hex.sent_ms = 9000` from another owner `"other-active"`) -> Alice's cleansed Ruin MUST
        // NOT be resurrected by another owner's newer aggregate timestamp!
        let legacy_multi_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: None,
                hex: Some(SwfHexWire {
                    active: true,
                    names: vec!["Ruin".into(), "Plaything".into()],
                    sent_ms: 9000,
            match_gen: 0,
                }),
                hex_by_peer: vec![
                    (alice_id.clone(), vec!["Ruin".into()]),
                    ("other-active".into(), vec!["Plaything".into()]),
                ],
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_legacy =
            codec::seal_room_payload(&key, &serde_json::to_vec(&legacy_multi_snap).unwrap());
        raw.publish(&topic, &sealed_legacy).unwrap();

        // Also inject an AGGREGATE-ONLY legacy Hex snapshot (empty `hex_by_peer`, aggregate
        // `hex.sent_ms = 9500`) -> must NOT resurrect cleansed Ruin into the `""` bucket!
        let legacy_agg_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: None,
                hex: Some(SwfHexWire {
                    active: true,
                    names: vec!["Ruin".into()],
                    sent_ms: 9500,
            match_gen: 0,
                }),
                hex_by_peer: Vec::new(),
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_agg =
            codec::seal_room_payload(&key, &serde_json::to_vec(&legacy_agg_snap).unwrap());
        raw.publish(&topic, &sealed_agg).unwrap();

        // NEW-01a: Delayed Match 1 Snapshot whose Map is older (`sent_ms=4000 < 5000`) MUST NOT
        // inject its Match 1 Perks into Bob's empty Match 2 Perks cache!
        let stale_m1_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: Some(SwfMapWire {
                    name_en: "Badham Preschool".into(),
                    name_ru: String::new(),
                    realm: "Springwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 4000,
                    from_intro: false,
        match_gen: 0,
                }),
                hex: None,
                hex_by_peer: Vec::new(),
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: Some(SwfPerksWire {
                    rows: vec![SwfPerkRowWire {
                        portrait_q: None,
                        perk_ids: [Some("perk_survivor_lithe".into()), None, None, None],
                        perk_bgs: [[0; 3]; 4],
                        tab_names: vec!["StaleM1".into()],
                        is_obsession: false,
                    }],
                    sent_ms: 4001,
                }),
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_m1 =
            codec::seal_room_payload(&key, &serde_json::to_vec(&stale_m1_snap).unwrap());
        raw.publish(&topic, &sealed_m1).unwrap();

        // Also inject a forwarded anonymous `""` entry inside `hex_by_peer` -> MUST NOT bypass
        // Alice's live cleanse tombstone!
        let fwd_anon_snap = SwfWireMsg::Snapshot {
            peer_id: "00000001".into(),
            target_peer_id: Some(bob.peer_id.clone()),
            snapshot: SwfRoomSnapshotWire {
                map: None,
                hex: Some(SwfHexWire {
                    active: true,
                    names: vec!["Ruin".into()],
                    sent_ms: 9600,
            match_gen: 0,
                }),
                hex_by_peer: vec![(String::new(), vec!["Ruin".into()])],
                hex_ts_by_peer: Vec::new(),
                hex_gen_by_peer: Vec::new(),
                authoritative_hex: false,
                perks: None,
                map_pins: Vec::new(),
                            authoritative_pins: false,
            },
        };
        let sealed_anon =
            codec::seal_room_payload(&key, &serde_json::to_vec(&fwd_anon_snap).unwrap());
        raw.publish(&topic, &sealed_anon).unwrap();

        // Also inject an undated live Map (sent_ms=0), an older same-sender live Map (sent_ms=4000),
        // AND an older CROSS-SENDER live Map (sent_ms=4000 from "other-peer") after Coal Tower (5000)
        // -> ALL THREE must be rejected!
        for (sender, name, ts) in [
            (alice_id.as_str(), "Undated Old Map", 0u64),
            (alice_id.as_str(), "Older Same Sender Map", 4000u64),
            ("other-peer", "Older Cross Sender Map", 4000u64),
        ] {
            let stale_map = SwfWireMsg::Map {
                peer_id: sender.into(),
                data: SwfMapWire {
                    name_en: name.into(),
                    name_ru: String::new(),
                    realm: "Springwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: ts,
                    from_intro: false,
        match_gen: 0,
                },
            };
            let sealed_m =
                codec::seal_room_payload(&key, &serde_json::to_vec(&stale_map).unwrap());
            raw.publish(&topic, &sealed_m).unwrap();
        }

        thread::sleep(Duration::from_millis(220));
        let bob_events = bob.poll_inbound();
        assert!(
            !bob_events.iter().any(|e| matches!(
                e,
                SwfInboundEvent::Hex { from_peer_id, data, .. }
                    if (from_peer_id == &alice_id
                        || from_peer_id == "old-m1-peer"
                        || from_peer_id.is_empty())
                        && data.active
            )),
            "R03/NEW-01a: delayed/legacy/aggregate/mapless-M1 active Hex Snapshot must NOT resurrect or leak! events={bob_events:?}"
        );
        assert!(
            !bob_events.iter().any(|e| matches!(
                e,
                SwfInboundEvent::Map { data, .. }
                    if data.name_en == "Undated Old Map"
                        || data.name_en == "Older Same Sender Map"
                        || data.name_en == "Older Cross Sender Map"
            )),
            "R03: undated/older live Map (same or cross sender) must NOT replace dated Map! events={bob_events:?}"
        );
        assert!(
            !bob_events.iter().any(|e| matches!(e, SwfInboundEvent::Perks { .. })),
            "NEW-01a: stale Match 1 Snapshot with rejected Map must NOT leak Match 1 Perks into empty Match 2 cache! events={bob_events:?}"
        );

        // NEW-11 (Cloud cross-PC clock skew): Alice publishes Match 2 intro at 10_000 and partial
        // Perks at 10_100. Bob has a slower PC clock (9_500) and publishes richer Perks ->
        // Cloud Lamport clamp bumps Bob's outbound `sent_ms` past `local_snapshot.perks.sent_ms`
        // (10_101) so Alice accepts Bob's richer Perks instead of rejecting via `stale_vs_cur`!
        let _ = bob.poll_inbound();
        let _ = alice.poll_inbound();
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 10_000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound()
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == "Nostromo Wreckage"))
        }));
        assert!(alice.publish_perks(SwfPerksWire {
            rows: vec![SwfPerkRowWire {
                portrait_q: None,
                perk_ids: [Some("perk_a".into()), None, None, None],
                perk_bgs: [[0; 3]; 4],
                tab_names: vec!["AlicePartial".into()],
                is_obsession: false,
            }],
            sent_ms: 10_100,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Perks { data, .. }
                    if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "AlicePartial")))
            })
        }));
        let _ = alice.poll_inbound();
        assert!(bob.publish_perks(SwfPerksWire {
            rows: vec![
                SwfPerkRowWire {
                    portrait_q: None,
                    perk_ids: [Some("perk_a".into()), Some("perk_b".into()), None, None],
                    perk_bgs: [[0; 3]; 4],
                    tab_names: vec!["BobRicher".into()],
                    is_obsession: false,
                },
            ],
            sent_ms: 9_500,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Perks { data, .. }
                        if data.sent_ms >= 10_101
                            && data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobRicher")))
                })
            }),
            "NEW-11: Bob's slower-clock richer Perks must clamp >= 10_101 and be accepted by Alice"
        );
        let mut erin = SwfManager::new();
        erin.set_local_presence(false, false, false);
        erin.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Erin".into(), false);
        assert!(wait_until(Duration::from_secs(4), || erin.is_connected()));
        assert!(
            wait_until(Duration::from_secs(3), || {
                erin.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Perks { data, from_snapshot: true, .. }
                        if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobRicher")))
                })
            }),
            "NEW-11: late-joining Erin must receive Bob's richer Perks in Cloud Welcome snapshot"
        );
        erin.leave();
        assert!(wait_until(Duration::from_secs(3), || {
            alice.snapshot().members.len() == 3
        }));

        // NEW-11a (Cloud concurrent slower-clock richer Perks): Alice already holds concurrent
        // partial Perks at 10_200 (`AliceConcPartial`). Another peer (`bob-conc`) concurrently
        // published richer 2-row Perks BEFORE receiving Alice's 10_200, so its timestamp clamped
        // to `last_intro_ms = 10_000` (< 10_200!). Alice MUST accept the richer 2-row Perks AND
        // upgrade her cached snapshot so late-joining Fiona receives `BobConcRicher`!
        let _ = alice.poll_inbound();
        assert!(alice.publish_perks(SwfPerksWire {
            rows: vec![SwfPerkRowWire {
                portrait_q: None,
                perk_ids: [Some("perk_c1".into()), None, None, None],
                perk_bgs: [[0; 3]; 4],
                tab_names: vec!["AliceConcPartial".into()],
                is_obsession: false,
            }],
            sent_ms: 10_200,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Perks { data, .. }
                    if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "AliceConcPartial")))
            })
        }));
        let conc_richer = SwfWireMsg::Perks {
            peer_id: "bob-conc".into(),
            data: SwfPerksWire {
                rows: vec![
                    SwfPerkRowWire {
                        portrait_q: None,
                        perk_ids: [Some("perk_c1".into()), Some("perk_c2".into()), None, None],
                        perk_bgs: [[0; 3]; 4],
                        tab_names: vec!["BobConcRicher".into()],
                        is_obsession: false,
                    },
                    SwfPerkRowWire {
                        portrait_q: None,
                        perk_ids: [Some("perk_c3".into()), None, None, None],
                        perk_bgs: [[0; 3]; 4],
                        tab_names: vec!["MateConcRow2".into()],
                        is_obsession: false,
                    },
                ],
                sent_ms: 10_000,
            },
        };
        let sealed_conc =
            codec::seal_room_payload(&key, &serde_json::to_vec(&conc_richer).unwrap());
        raw.publish(&topic, &sealed_conc).unwrap();
        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Perks { data, .. }
                        if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobConcRicher")))
                })
            }),
            "NEW-11a: Alice must accept concurrent richer Match 2 Perks at sent_ms=10_000 (< 10_200)"
        );
        let mut fiona = SwfManager::new();
        fiona.set_local_presence(false, false, false);
        fiona.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Fiona".into(), false);
        assert!(wait_until(Duration::from_secs(4), || fiona.is_connected()));
        assert!(
            wait_until(Duration::from_secs(3), || {
                fiona.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Perks { data, from_snapshot: true, .. }
                        if data.rows.iter().any(|r| r.tab_names.iter().any(|n| n == "BobConcRicher")))
                })
            }),
            "NEW-11a: late-joining Fiona must receive upgraded BobConcRicher in Welcome snapshot"
        );
        fiona.leave();
        assert!(wait_until(Duration::from_secs(3), || {
            alice.snapshot().members.len() == 3
        }));

        // R01 (Cloud): Once Bob transitions to Lobby via Hello (`in_match = false`) while Alice
        // & Carol are already in Lobby, Alice's Cloud snapshot must wipe cleanly!
        bob.set_local_presence(true, false, false);
        thread::sleep(Duration::from_millis(160));
        let mut dave_c = SwfManager::new();
        dave_c.set_local_presence(false, false, false);
        dave_c.join_cloud_endpoint("127.0.0.1", port, false, "R03CLD".into(), "Dave".into(), false);
        assert!(wait_until(Duration::from_secs(4), || dave_c.is_connected()));
        thread::sleep(Duration::from_millis(180));
        assert!(
            !dave_c.poll_inbound().iter().any(|e| matches!(
                e,
                SwfInboundEvent::Map { from_snapshot: true, .. }
            )),
            "R01 (Cloud): once all Cloud peers report in_match=false, shared Map snapshot must wipe"
        );
        dave_c.leave();

        carol.leave();
        bob.leave();
        alice.leave();
    });

    // 3. R05 (DirectHost): Duplicate reconnect replaces old connection ID; old connection sending
    //    stale Hex AFTER replacement cannot mutate hub state, and closing old socket emits NO PeerLeft!
    {
        use std::io::{BufRead, BufReader};
        use std::net::TcpStream;
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("R05DUP".into()))
            .unwrap();
        assert!(wait_until(Duration::from_secs(3), || host.is_connected()));
        let port = host.snapshot().host_port;

        // Socket 1 joins as "dup1"
        let mut s1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s1.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(
            s1,
            r#"{{"type":"join","room":"R05DUP","peer_id":"dup1","nick":"Dup","protocol":1,"can_scan_map":true,"can_scan_hex":true,"in_match":true}}"#
        )
        .unwrap();
        s1.flush().unwrap();
        let mut r1 = BufReader::new(s1.try_clone().unwrap());
        let mut line = String::new();
        r1.read_line(&mut line).unwrap();
        assert!(line.contains("\"welcome\""));

        // Socket 2 replaces "dup1"
        let mut s2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(
            s2,
            r#"{{"type":"join","room":"R05DUP","peer_id":"dup1","nick":"Dup","protocol":1,"can_scan_map":true,"can_scan_hex":true,"in_match":true}}"#
        )
        .unwrap();
        s2.flush().unwrap();
        let mut r2 = BufReader::new(s2.try_clone().unwrap());
        let mut line2 = String::new();
        r2.read_line(&mut line2).unwrap();
        assert!(line2.contains("\"welcome\""));
        let _ = host.poll_inbound();

        // Old socket 1 attempts to write a stale Hex packet and then closes!
        let _ = writeln!(
            s1,
            r#"{{"type":"hex","peer_id":"dup1","data":{{"active":true,"names":["Ruin"],"sent_ms":50}}}}"#
        );
        let _ = s1.flush();
        drop(r1);
        drop(s1);
        thread::sleep(Duration::from_millis(160));

        let host_events = host.poll_inbound();
        assert!(
            !host_events
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::Hex { data, .. } if data.active)),
            "R05: replaced connection must NEVER mutate hub or emit active Hex! events={host_events:?}"
        );
        assert!(
            !host_events
                .iter()
                .any(|e| matches!(e, SwfInboundEvent::PeerLeft { peer_id } if peer_id == "dup1")),
            "R05: closing replaced socket must NEVER emit PeerLeft for active replacement peer! events={host_events:?}"
        );
        assert_eq!(host.snapshot().members.len(), 2);
        // NEW-05: Duplicate reconnect replacing the final active guest with an idle Lobby peer
        // while Host is already in Lobby must wipe shared Map BEFORE constructing Welcome!
        host.set_local_presence(true, false, false);
        host.release_lobby_snapshot();
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 7000,
            from_intro: false,
        match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(60));
        // Socket 3 replaces "dup1" with `in_match: false` while Host is in Lobby -> Welcome has NO Coal Tower!
        let mut s3 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s3.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(
            s3,
            r#"{{"type":"join","room":"R05DUP","peer_id":"dup1","nick":"Dup","protocol":1,"can_scan_map":true,"can_scan_hex":false,"in_match":false}}"#
        )
        .unwrap();
        s3.flush().unwrap();
        let mut r3 = BufReader::new(s3.try_clone().unwrap());
        let mut line3 = String::new();
        r3.read_line(&mut line3).unwrap();
        assert!(
            line3.contains("\"welcome\"") && !line3.contains("Coal Tower"),
            "NEW-05: duplicate reconnect replacing final active guest with idle Lobby peer must wipe snapshot before Welcome! got={line3}"
        );
        drop(r3);
        drop(s3);
        drop(r2);
        drop(s2);
        host.leave();
    }
}

#[test]
fn hex_before_intro_map_is_preserved_for_late_joiners_in_direct_and_cloud() {
    // 1. Direct TCP: Hex arrives BEFORE Map (from_intro=true) in a fresh match ->
    //    late-joining Carol MUST receive BOTH Map AND Hex in her Welcome snapshot!
    //    Also verify duplicate same-map from_intro from a second teammate does NOT wipe Hex.
    {
        let mut host = SwfManager::new();
        host.set_local_presence(true, true, true);
        let invite = host
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("HBM001".into()))
            .unwrap();
        assert!(wait_until(Duration::from_secs(3), || host.is_connected()));

        let mut bob = SwfManager::new();
        bob.set_local_presence(true, true, true);
        bob.join_auto(&invite, "", "Bob".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            bob.is_connected() && host.snapshot().members.len() == 2
        }));

        // Bob detects Hex BEFORE anyone detects Map!
        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 4000,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            host.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.active && data.names == ["Plaything"])
            })
        }));

        // Alice finishes Map Intro OCR AFTER Bob's Hex arrived.
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == "Coal Tower")
            })
        }));

        // Duplicate same-match intro from Bob 500ms later must ALSO preserve active Hex.
        assert!(bob.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5500,
            from_intro: true,
        match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(80));

        // Late-joining Carol connects -> MUST get both Coal Tower and Plaything!
        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, true);
        carol.join_auto(&invite, "", "Carol".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || carol.is_connected()));
        let (mut got_map, mut got_hex) = (false, false);
        assert!(
            wait_until(Duration::from_secs(2), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Coal Tower" => got_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. }
                            if data.active && data.names.iter().any(|n| n == "Plaything") => got_hex = true,
                        _ => {}
                    }
                }
                got_map && got_hex
            }),
            "Direct TCP late joiner must receive pre-map Hex alongside intro Map (got_map={got_map}, got_hex={got_hex})"
        );
        carol.leave();
        bob.leave();
        host.leave();
    }

    // 2. Cloud E2EE MQTT: Hex arrives at t=4000 BEFORE Map (from_intro=true, t=5000) ->
    //    late-joining Carol MUST receive BOTH Map AND Hex in her Welcome snapshot, AND
    //    Bob's subsequent cleanse MUST still clear Carol's Hex cleanly!
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.set_local_presence(true, true, true);
        bob.set_local_presence(true, true, true);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "HBMCLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "HBMCLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        // Bob sends Hex BEFORE Alice sends Map Intro!
        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 4000,
            match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            alice.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.active && data.names == ["Ruin"])
            })
        }));

        // Alice sends Map Intro (from_intro=true, sent_ms=5000 > 4000).
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Map { data, .. } if data.name_en == "Nostromo Wreckage")
            })
        }));

        // Late-joining Carol connects -> MUST receive BOTH Nostromo Wreckage AND Ruin!
        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, true);
        carol.join_cloud_endpoint("127.0.0.1", port, false, "HBMCLD".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let (mut got_map, mut got_hex) = (false, false);
        assert!(
            wait_until(Duration::from_secs(2), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Nostromo Wreckage" => got_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. }
                            if data.active && data.names.iter().any(|n| n == "Ruin") => got_hex = true,
                        _ => {}
                    }
                }
                got_map && got_hex
            }),
            "Cloud late joiner must receive pre-map Hex alongside intro Map (got_map={got_map}, got_hex={got_hex})"
        );

        // Bob cleanses Ruin -> Carol MUST receive active=false cleanly!
        let _ = carol.poll_inbound();
        assert!(bob.publish_hex(SwfHexWire {
            active: false,
            names: Vec::new(),
            sent_ms: 4500, // even with a slower clock, Cloud clamps >= last_intro_ms (5000)!,
            match_gen: 0,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                carol.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Hex { data, .. } if !data.active)
                })
            }),
            "Cloud late joiner must receive subsequent Hex cleanse after pre-map Hex snapshot"
        );

        carol.leave();
        bob.leave();
        alice.leave();
    });

    // 3. Cloud E2EE MQTT concurrent/clock-skew race:
    //    (a) Fresh match: Alice publishes Map (from_intro=true, sent_ms=5000) FIRST, then
    //        slower-clock Bob's concurrent pre-map Hex (sent_ms=4000 < 5000) arrives AFTER Map ->
    //        Alice MUST accept it (not drop via older_than_intro) and late-joining Carol MUST get both!
    //    (b) Match 1 -> Match 2 (prev_map.is_some()): Match 2 intro (sent_ms=9000) wipes Match 1
    //        Hex & blocks lagging Match 1 Hex (sent_ms=1500), while duplicate Match 2 intro
    //        (sent_ms=9500) preserves concurrent Match 2 Hex (sent_ms=9200)!
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        alice.set_local_presence(true, true, true);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "HBMCSK".into(), "Alice".into(), true);
        assert!(wait_until(Duration::from_secs(4), || alice.is_connected()));

        // Alice publishes fresh-match Map Intro (sent_ms=5000) BEFORE Bob's pre-map Hex arrives.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
        match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(80));

        // Inject slower-clock peer's concurrent pre-map Hex (sent_ms=4000 < 5000) over MQTT!
        let key = codec::room_cipher_key("HBMCSK");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("HBMCSK"));
        let mut raw = cloud::MqttClient::connect("127.0.0.1", port, false, "bob-skew", &topic, &[]).unwrap();
        let bob_hello = SwfWireMsg::Hello {
            member: SwfMemberWire {
                peer_id: "bob-skew-id".into(),
                nick: "BobSkew".into(),
                is_host: false,
                in_chase: false,
                chase_elapsed_ms: 0,
                last_chase_sec: None,
                can_scan_map: false,
                can_scan_hex: false,
                in_match: true,
            },
            want_reply: false,
            auth_pk: None,
            auth_epoch: 0,
            auth_sig: String::new(),
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&bob_hello).unwrap())).unwrap();
        let pre_map_hex = SwfWireMsg::Hex {
            peer_id: "bob-skew-id".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Plaything".into()],
                sent_ms: 4000,
            match_gen: 0,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&pre_map_hex).unwrap())).unwrap();
        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Hex { data, .. } if data.active && data.names == ["Plaything"])
                })
            }),
            "Fresh-match Cloud intro must NOT drop concurrent/clock-skewed pre-map Hex (4000 < 5000)"
        );

        // Late-joining Carol receives both Coal Tower and Plaything (with authentic ts=4000),
        // so an in-flight cleanse at ts=4500 (< 5000!) still clears Carol cleanly!
        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, true);
        carol.join_cloud_endpoint("127.0.0.1", port, false, "HBMCSK".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let (mut c_map, mut c_hex) = (false, false);
        assert!(
            wait_until(Duration::from_secs(2), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Coal Tower" => c_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. }
                            if data.active && data.names.iter().any(|n| n == "Plaything") => c_hex = true,
                        _ => {}
                    }
                }
                c_map && c_hex
            }),
            "Carol must receive Coal Tower ({c_map}) + slower-clock pre-map Plaything ({c_hex})"
        );
        let cleanse_4500 = SwfWireMsg::Hex {
            peer_id: "bob-skew-id".into(),
            data: SwfHexWire {
                active: false,
                names: Vec::new(),
                sent_ms: 4500,
            match_gen: 0,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&cleanse_4500).unwrap())).unwrap();
        assert!(
            wait_until(Duration::from_secs(3), || {
                carol.poll_inbound().iter().any(|e| {
                    matches!(e, SwfInboundEvent::Hex { from_peer_id, data, .. }
                        if from_peer_id == "bob-skew-id" && !data.active)
                })
            }),
            "Uninflated pre-map peer_hex_ts must allow Bob's 4500 cleanse to clear Carol cleanly"
        );

        // Match 1 -> Match 2 (prev_map = Some("Coal Tower")): new intro at 9000 raises intro_filter_ms,
        // blocking stale Match 1 Hex (sent_ms=1500), while duplicate Match 2 intro (9500) must NOT
        // raise intro_filter_ms past concurrent Match 2 Hex (9200)!
        let _ = alice.poll_inbound();
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 9000,
            from_intro: true,
        match_gen: 0,
        }));
        thread::sleep(Duration::from_millis(80));
        // Duplicate Match 2 intro at 9500
        let dup_intro = SwfWireMsg::Map {
            peer_id: "bob-skew-id".into(),
            data: SwfMapWire {
                name_en: "Nostromo Wreckage".into(),
                name_ru: String::new(),
                realm: "Dvarka Deepwood".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 9500,
                from_intro: true,
        match_gen: 0,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&dup_intro).unwrap())).unwrap();
        thread::sleep(Duration::from_millis(80));
        // Lagging Match 1 Hex (1500 < 9000) must be blocked; concurrent Match 2 Hex (9200 >= 9000) must pass!
        let stale_m1 = SwfWireMsg::Hex {
            peer_id: "bob-skew-id".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["No One Escapes Death".into()],
                sent_ms: 1500,
            match_gen: 0,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&stale_m1).unwrap())).unwrap();
        let fresh_m2 = SwfWireMsg::Hex {
            peer_id: "bob-skew-id".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Devour Hope".into()],
                sent_ms: 9200,
            match_gen: 0,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&fresh_m2).unwrap())).unwrap();
        let (mut saw_stale, mut saw_fresh) = (false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in alice.poll_inbound() {
                    if let SwfInboundEvent::Hex { data, .. } = ev {
                        if data.names.iter().any(|n| n.contains("Death")) {
                            saw_stale = true;
                        }
                        if data.names.iter().any(|n| n == "Devour Hope") {
                            saw_fresh = true;
                        }
                    }
                }
                saw_fresh
            }),
            "Duplicate Match 2 intro (9500) must NOT block concurrent Match 2 Hex (9200)"
        );
        assert!(!saw_stale, "Match 1 -> Match 2 intro (9000) must still block stale Match 1 Hex (1500)");

        carol.leave();
        alice.leave();
    });
}

#[test]
fn cached_previous_map_preserves_next_gen_pre_map_hex_and_blocks_old_gen_hex() {
    // 1. Direct TCP: Match 1 (match_gen=1) leaves Map A + Dave's stale Ruin cached after missed
    //    endgame. Bob publishes Match 2's pre-map Plaything (match_gen=2) BEFORE Alice publishes
    //    Match 2's intro Map B (match_gen=2). Carol joins immediately BEFORE Bob republishes ->
    //    Carol MUST receive Map B + Bob's Plaything, and MUST NOT receive Dave's stale Ruin!
    {
        let mut host = SwfManager::new();
        host.set_local_presence(true, true, true);
        let invite = host
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("GEN001".into()))
            .unwrap();
        assert!(wait_until(Duration::from_secs(3), || host.is_connected()));

        let mut bob = SwfManager::new();
        bob.set_local_presence(false, true, true);
        bob.join_auto(&invite, "", "Bob".into()).unwrap();
        let mut dave = SwfManager::new();
        dave.set_local_presence(false, true, true);
        dave.join_auto(&invite, "", "Dave".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            bob.is_connected() && dave.is_connected() && host.snapshot().members.len() == 3
        }));

        // Match 1 cached state (missed endgame)
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: true,
            match_gen: 1,
        }));
        assert!(dave.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 2000,
            match_gen: 1,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            host.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Ruin"])
            })
        }));

        // Match 2 begins before Map 2 OCR: Bob sends pre-map Plaything with match_gen=2.
        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 4800,
            match_gen: 2,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            host.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Plaything"])
            })
        }));

        // Alice publishes Match 2 intro Map B (match_gen=2); Carol joins immediately (no Bob republish!).
        assert!(host.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
            match_gen: 2,
        }));
        thread::sleep(Duration::from_millis(80));

        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, true);
        carol.join_auto(&invite, "", "Carol".into()).unwrap();
        assert!(wait_until(Duration::from_secs(3), || carol.is_connected()));
        let (mut got_map, mut got_plaything, mut got_stale_ruin) = (false, false, false);
        assert!(
            wait_until(Duration::from_secs(2), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Nostromo Wreckage" => got_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. } => {
                            if data.names.iter().any(|n| n == "Plaything") {
                                got_plaything = true;
                            }
                            if data.names.iter().any(|n| n == "Ruin") {
                                got_stale_ruin = true;
                            }
                        }
                        _ => {}
                    }
                }
                got_map && got_plaything
            }),
            "Direct TCP late joiner must receive Match 2 Map ({got_map}) + pre-map gen=2 Plaything ({got_plaything})"
        );
        assert!(!got_stale_ruin, "Direct TCP must wipe Match 1 gen=1 Ruin on Match 2 intro");
        carol.leave();
        dave.leave();
        bob.leave();
        host.leave();
    }

    // 2. Cloud E2EE MQTT: Match 1 (match_gen=1) cached Map A + Dave's stale gen=1 Ruin.
    //    (a) Bob publishes Match 2 pre-map Plaything (match_gen=2, sent_ms=4800) BEFORE Alice's
    //        Match 2 intro (match_gen=2, sent_ms=5000) -> Carol joins immediately and gets Map B +
    //        Plaything, NOT Ruin!
    //    (b) Delayed in-flight Match 2 pre-map Hex (match_gen=2, sent_ms=4700 < 5000) arriving
    //        AFTER Match 2 intro is ACCEPTED, while lagging Match 1 Hex (match_gen=1, sent_ms=9999)
    //        is REJECTED even with a faster PC clock!
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.set_local_presence(true, true, true);
        bob.set_local_presence(false, true, true);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "GENCLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "GENCLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: true,
            match_gen: 1,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|e| matches!(e, SwfInboundEvent::Map { .. }))
        }));

        // Inject Match 1 stale Hex (match_gen=1) from Dave over MQTT.
        let key = codec::room_cipher_key("GENCLD");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("GENCLD"));
        let mut raw = cloud::MqttClient::connect("127.0.0.1", port, false, "gen-raw", &topic, &[]).unwrap();
        let dave_m1 = SwfWireMsg::Hex {
            peer_id: "dave-m1".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Ruin".into()],
                sent_ms: 2000,
                match_gen: 1,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&dave_m1).unwrap())).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            alice.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Ruin"])
            })
        }));

        // Match 2 starts before Map 2 OCR: Bob sends pre-map Plaything (match_gen=2, sent_ms=4800).
        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 4800,
            match_gen: 2,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            alice.poll_inbound().iter().any(|e| {
                matches!(e, SwfInboundEvent::Hex { data, .. } if data.names == ["Plaything"])
            })
        }));

        // Alice sends Match 2 intro (match_gen=2, sent_ms=5000) -> wipes Dave's gen=1 Ruin, keeps Bob's gen=2 Plaything!
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
            match_gen: 2,
        }));
        thread::sleep(Duration::from_millis(80));

        // Delayed live gen=2 Hex carrying pre-intro sent_ms=4700 (< 5000) MUST be accepted, while
        // lagging gen=1 Hex with faster PC clock sent_ms=9999 MUST be rejected!
        let _ = alice.poll_inbound();
        let stale_fast_clock = SwfWireMsg::Hex {
            peer_id: "dave-fast".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["No One Escapes Death".into()],
                sent_ms: 9999,
                match_gen: 1,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&stale_fast_clock).unwrap())).unwrap();
        let delayed_m2 = SwfWireMsg::Hex {
            peer_id: "erin-m2".into(),
            data: SwfHexWire {
                active: true,
                names: vec!["Devour Hope".into()],
                sent_ms: 4700,
                match_gen: 2,
            },
        };
        raw.publish(&topic, &codec::seal_room_payload(&key, &serde_json::to_vec(&delayed_m2).unwrap())).unwrap();
        let (mut saw_delayed_m2, mut saw_stale_m1) = (false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in alice.poll_inbound() {
                    if let SwfInboundEvent::Hex { data, .. } = ev {
                        if data.names.iter().any(|n| n == "Devour Hope") {
                            saw_delayed_m2 = true;
                        }
                        if data.names.iter().any(|n| n.contains("Death")) {
                            saw_stale_m1 = true;
                        }
                    }
                }
                saw_delayed_m2
            }),
            "Cloud must accept delayed live Match 2 gen=2 Hex with pre-intro sent_ms=4700 (< 5000)"
        );
        assert!(!saw_stale_m1, "Cloud must reject lagging Match 1 gen=1 Hex even with sent_ms=9999");

        // Late-joining Carol receives Map B + Bob's Plaything + Erin's Devour Hope, and ZERO Ruin!
        let mut carol = SwfManager::new();
        carol.set_local_presence(false, false, true);
        carol.join_cloud_endpoint("127.0.0.1", port, false, "GENCLD".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let (mut c_map, mut c_play, mut c_devour, mut c_ruin) = (false, false, false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in carol.poll_inbound() {
                    match ev {
                        SwfInboundEvent::Map { data, from_snapshot: true, .. }
                            if data.name_en == "Nostromo Wreckage" => c_map = true,
                        SwfInboundEvent::Hex { data, from_snapshot: true, .. } => {
                            if data.names.iter().any(|n| n == "Plaything") { c_play = true; }
                            if data.names.iter().any(|n| n == "Devour Hope") { c_devour = true; }
                            if data.names.iter().any(|n| n == "Ruin") { c_ruin = true; }
                        }
                        _ => {}
                    }
                }
                c_map && c_play && c_devour
            }),
            "Cloud late joiner must receive Map B ({c_map}) + Plaything ({c_play}) + Devour Hope ({c_devour})"
        );
        assert!(!c_ruin, "Cloud late joiner must NOT receive stale Match 1 gen=1 Ruin");

        carol.leave();
        bob.leave();
        alice.leave();
    });
}

#[test]
fn cloud_chase_idle_wipe_resets_intro_filter_gen_for_next_match() {
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.set_local_presence(true, true, false);
        bob.set_local_presence(false, true, false);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "CHWIPE".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "CHWIPE".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        // Keep Bob active via Chase while both peers have `in_match=false`.
        assert!(bob.publish_chase(true, 5_000, None));
        assert!(wait_until(Duration::from_secs(3), || {
            alice.snapshot().members.iter().any(|m| !m.is_local && m.in_chase)
        }));

        // Publish Match 1 (gen=1) then Match 2 (gen=2) intro so Alice sets `intro_filter_gen = 2`.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: true,
            match_gen: 1,
        }));
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Nostromo Wreckage".into(),
            name_ru: String::new(),
            realm: "Dvarka Deepwood".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 2000,
            from_intro: true,
            match_gen: 2,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::Map { data, .. } if data.name_en == "Nostromo Wreckage")
                })
            }),
            "Bob must observe Alice's gen=2 intro before stopping chase so Alice's intro_filter_gen is 2"
        );

        // Bob stops chase -> all members now idle -> inbound `SwfWireMsg::Chase` wipe MUST reset
        // `intro_filter_gen` back to 0 so a fresh Match 1 (`match_gen=1`) Hex is NOT dropped!
        assert!(bob.publish_chase(false, 0, Some(12.0)));
        assert!(wait_until(Duration::from_secs(3), || {
            alice.snapshot().members.iter().any(|m| !m.is_local && !m.in_chase && m.last_chase_sec == Some(12.0))
        }));
        let _ = alice.poll_inbound();

        assert!(bob.publish_hex(SwfHexWire {
            active: true,
            names: vec!["Plaything".into()],
            sent_ms: 3000,
            match_gen: 1,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::Hex { data, .. } if data.active && data.names == ["Plaything"])
                })
            }),
            "Inbound Chase all-idle wipe must reset intro_filter_gen so lower-gen new-match Hexes are accepted"
        );

        bob.leave();
        alice.leave();
    });
}

#[test]
fn swf_party_render_signature_tracks_host_mode_last_chase_stale_and_idle_stability() {
    let t0 = Instant::now();
    let make_member = |id: &str, nick: &str, is_local: bool, is_host: bool| SwfMemberView {
        peer_id: id.into(),
        nick: nick.into(),
        is_local,
        is_host,
        in_chase: false,
        chase_elapsed_ms: 0,
        chase_updated_at: t0,
        last_chase_sec: None,
        can_scan_map: true,
        can_scan_hex: true,
        in_match: true,
    };
    let mut snap = SwfStatusSnapshot {
        mode: SwfMode::Cloud,
        state: SwfConnState::Connected,
        room_code: "K7M9P2".into(),
        host_port: 0,
        invite_text: "K7M9P2".into(),
        rtt_ms: Some(18),
        error: None,
        failover_used: false,
        members: vec![
            make_member("p1", "Alice", true, false),
            make_member("p2", "Bob", false, true),
            make_member("p3", "Cara", false, false),
            make_member("p4", "Dan", false, false),
        ],
        tx_count: 1,
        rx_count: 1,
    };

    // 1. 4-player idle party signature stays completely stable over time (zero idle repaint churn).
    let sig_idle_0 = snap.render_signature(t0, false);
    assert_eq!(sig_idle_0, snap.render_signature(t0 + Duration::from_secs(5), false));
    assert_eq!(sig_idle_0, snap.render_signature(t0 + Duration::from_secs(60), false));

    // 2. Host migration (`is_host: false -> true`) must invalidate signature AND change rendered header to "HOST".
    let mut cfg = Config::default();
    cfg.ui_theme = UiTheme::Graphite;
    let pm_guest = render_swf_party_overlay(&cfg, &snap, t0, false).unwrap();
    let mut snap_host = snap.clone();
    snap_host.members[0].is_host = true;
    snap_host.members[1].is_host = false;
    assert_ne!(
        sig_idle_0,
        snap_host.render_signature(t0, false),
        "host promotion must invalidate SwfParty render_signature"
    );
    let pm_host = render_swf_party_overlay(&cfg, &snap_host, t0, false).unwrap();
    assert_ne!(pm_guest.data(), pm_host.data(), "host header must visibly change from RTT to HOST");

    // 3. Mode change (`DirectClient` -> `DirectHost`) must invalidate signature.
    let mut snap_direct_client = snap.clone();
    snap_direct_client.mode = SwfMode::DirectClient;
    let mut snap_direct_host = snap_direct_client.clone();
    snap_direct_host.mode = SwfMode::DirectHost;
    assert_ne!(
        snap_direct_client.render_signature(t0, false),
        snap_direct_host.render_signature(t0, false),
        "DirectClient vs DirectHost mode change must invalidate render_signature"
    );

    // 4. `last_chase_sec`: None vs Some(0.0) vs Some(15.0) must all produce distinct signatures.
    let mut snap_last_zero = snap.clone();
    snap_last_zero.members[1].last_chase_sec = Some(0.0);
    let mut snap_last_15 = snap.clone();
    snap_last_15.members[1].last_chase_sec = Some(15.0);
    assert_ne!(sig_idle_0, snap_last_zero.render_signature(t0, false));
    assert_ne!(
        snap_last_zero.render_signature(t0, false),
        snap_last_15.render_signature(t0, false)
    );

    // 5. Remote chase start -> +1s tick -> stale expiry past REMOTE_CHASE_STALE (45s).
    snap.members[1].in_chase = true;
    snap.members[1].chase_elapsed_ms = 5_000;
    snap.members[1].chase_updated_at = t0;
    let sig_c0 = snap.render_signature(t0, false);
    let sig_c1 = snap.render_signature(t0 + Duration::from_secs(1), false);
    assert_ne!(sig_idle_0, sig_c0);
    assert_ne!(sig_c0, sig_c1, "active chase timer must advance signature every second");
    let sig_stale = snap.render_signature(t0 + REMOTE_CHASE_STALE + Duration::from_secs(1), false);
    assert_ne!(sig_c1, sig_stale, "stale remote chase expiry must invalidate signature");
    assert_eq!(sig_stale, sig_idle_0, "expired remote chase signature must match idle state");

    // 6. Nick length boundaries prevent collisions like ("ab","c") vs ("a","bc").
    let mut a = snap_last_zero.clone();
    a.members.truncate(2);
    a.members[0].nick = "ab".into();
    a.members[1].nick = "c".into();
    a.members[1].last_chase_sec = None;
    let mut b = a.clone();
    b.members[0].nick = "a".into();
    b.members[1].nick = "bc".into();
    assert_ne!(a.render_signature(t0, false), b.render_signature(t0, false));
}

#[test]
fn swf_map_pins_sync_across_direct_cloud_and_ws_relay_and_keep_v1_compat() {
    // 1. Protocol v1 backward compatibility: legacy snapshot JSON without `map_pins` deserializes,
    //    and empty `map_pins` is omitted when serializing.
    let legacy_snap_json = r#"{"map":null,"hex":null,"perks":null}"#;
    let parsed: SwfRoomSnapshotWire = serde_json::from_str(legacy_snap_json).unwrap();
    assert!(parsed.map_pins.is_empty());
    let serialized = serde_json::to_string(&parsed).unwrap();
    assert!(
        !serialized.contains("map_pins"),
        "empty map_pins must be omitted for v1 backward compatibility: {serialized}"
    );

    // 2. Direct TCP loopback: all 7 pin types sync, ownership enforced on remove, late joiner
    //    gets active pins in Welcome snapshot, disconnect drops peer's pins, from_intro clears all.
    {
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("PINS01".into()))
            .unwrap();
        let port = host.snapshot().host_port;

        let mut bob = SwfManager::new();
        bob.join_direct("127.0.0.1".into(), port, "PINS01".into(), "Bob".into());
        assert!(wait_until(Duration::from_secs(3), || {
            host.snapshot().members.len() == 2 && bob.is_connected()
        }));

        // Host publishes all 7 marker types; Bob must receive all 7.
        for (i, kind) in SwfMapPinKind::ALL.iter().enumerate() {
            let pin = SwfMapPinWire {
                id: format!("a-{i}"),
                peer_id: host.local_peer_id(),
                nick: "Alice".into(),
                kind: *kind,
                x: 0.1 + i as f32 * 0.1,
                y: 0.2 + i as f32 * 0.08,
                ttl_sec: 30,
                age_ms: 0,
                sent_ms: 1000 + i as u64,
                match_gen: 1,
                map_id: String::new(),
                diagram_key: String::new(),
                auth_sig: String::new(),
            };
            assert!(host.publish_map_pin(pin));
        }
        let mut seen_kinds = Vec::new();
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in bob.poll_inbound() {
                    if let SwfInboundEvent::MapPin { pin, .. } = ev {
                        seen_kinds.push(pin.kind);
                    }
                }
                seen_kinds.len() >= SwfMapPinKind::ALL.len()
            }),
            "Bob must receive all 7 pin types, got {seen_kinds:?}"
        );
        for kind in SwfMapPinKind::ALL {
            assert!(seen_kinds.contains(&kind), "missing pin kind {kind:?}");
        }

        // Bob places a pin; Alice receives it.
        assert!(bob.publish_map_pin(SwfMapPinWire {
            id: "b-1".into(),
            peer_id: bob.local_peer_id(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::ThreeGen,
            x: 0.42,
            y: 0.77,
            ttl_sec: 25,
            age_ms: 0,
            sent_ms: 2000,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            host.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::MapPin { pin, .. } if pin.id == "b-1" && pin.kind == SwfMapPinKind::ThreeGen)
            })
        }));

        // Late joiner Carol receives active pins in Welcome snapshot (capped at MAX_PINS_PER_PEER=6 for Alice + 1 for Bob = 7).
        let mut carol = SwfManager::new();
        carol.join_direct("127.0.0.1".into(), port, "PINS01".into(), "Carol".into());
        assert!(wait_until(Duration::from_secs(3), || carol.is_connected()));
        let mut carol_snap_pins = Vec::new();
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in carol.poll_inbound() {
                    if let SwfInboundEvent::MapPin { pin, from_snapshot: true, .. } = ev {
                        carol_snap_pins.push(pin);
                    }
                }
                carol_snap_pins.iter().any(|p| p.id == "b-1")
                    && carol_snap_pins.iter().any(|p| p.id == "a-6")
            }),
            "Carol must receive active pins from Welcome snapshot, got {carol_snap_pins:?}"
        );

        // Bob removes own pin -> Alice & Carol receive MapPinRemove.
        assert!(bob.publish_map_pin_remove("b-1".into()));
        assert!(wait_until(Duration::from_secs(3), || {
            host.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::MapPinRemove { pin_id, .. } if pin_id == "b-1")
            })
        }));

        // New match intro map clears all stored pins for subsequent late joiner Dave.
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 3000,
            from_intro: true,
            match_gen: 2,
        }));
        thread::sleep(Duration::from_millis(80));
        let mut dave = SwfManager::new();
        dave.join_direct("127.0.0.1".into(), port, "PINS01".into(), "Dave".into());
        assert!(wait_until(Duration::from_secs(3), || dave.is_connected()));
        let mut dave_saw_map = false;
        let mut dave_saw_pin = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in dave.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, from_snapshot: true, .. } if data.name_en == "Coal Tower" => {
                        dave_saw_map = true;
                    }
                    SwfInboundEvent::MapPin { .. } => dave_saw_pin = true,
                    _ => {}
                }
            }
            dave_saw_map
        }));
        assert!(!dave_saw_pin, "from_intro map must clear previous-match pins from snapshot");

        dave.leave();
        carol.leave();
        bob.leave();
        host.leave();
    }

    // 3. Cloud E2EE MQTT loopback: live MapPin + MapPinRemove + late-join Snapshot replay.
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "PINCLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "PINCLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "c-1".into(),
            peer_id: alice.local_peer_id(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.33,
            y: 0.66,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 1000,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "c-2".into(),
            peer_id: alice.local_peer_id(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Pallet,
            x: 0.72,
            y: 0.25,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 1100,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut bob_ids = Vec::new();
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    bob_ids.push(pin.id);
                }
            }
            bob_ids.contains(&"c-1".to_string()) && bob_ids.contains(&"c-2".to_string())
        }));

        // Alice deletes c-1 before Carol joins; Carol must get ONLY c-2 in Snapshot!
        assert!(alice.publish_map_pin_remove("c-1".into()));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::MapPinRemove { pin_id, .. } if pin_id == "c-1")
            })
        }));

        let mut carol = SwfManager::new();
        carol.join_cloud_endpoint("127.0.0.1", port, false, "PINCLD".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let mut c_got_c2 = false;
        let mut c_got_c1 = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in carol.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, from_snapshot: true, .. } = ev {
                    if pin.id == "c-2" {
                        c_got_c2 = true;
                    }
                    if pin.id == "c-1" {
                        c_got_c1 = true;
                    }
                }
            }
            c_got_c2
        }));
        assert!(!c_got_c1, "removed pin c-1 must NOT appear in Cloud late-join snapshot");

        carol.leave();
        bob.leave();
        alice.leave();
    });

    // 4. WebSocket Relay loopback: Welcome snapshot pins + live inbound/outbound MapPin & MapPinRemove.
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let n = sock.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_str = std::str::from_utf8(&req).unwrap();
            let key = req_str
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim())
                })
                .unwrap();
            let accept = ws_accept_key(key);
            sock.write_all(
                format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();

            let read_frame = |s: &mut std::net::TcpStream| -> Option<SwfWireMsg> {
                let mut hdr = [0u8; 2];
                s.read_exact(&mut hdr).ok()?;
                let mut len = (hdr[1] & 0x7F) as usize;
                if len == 126 {
                    let mut ext = [0u8; 2];
                    s.read_exact(&mut ext).ok()?;
                    len = u16::from_be_bytes(ext) as usize;
                }
                let mut mask = [0u8; 4];
                s.read_exact(&mut mask).ok()?;
                let mut payload = vec![0u8; len];
                s.read_exact(&mut payload).ok()?;
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i & 3];
                }
                serde_json::from_slice(&payload).ok()
            };
            let send_msg = |s: &mut std::net::TcpStream, msg: &SwfWireMsg| {
                let payload = serde_json::to_vec(msg).unwrap();
                let mut frame = Vec::with_capacity(payload.len() + 4);
                frame.push(0x81);
                if payload.len() < 126 {
                    frame.push(payload.len() as u8);
                } else {
                    frame.push(126);
                    frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
                }
                frame.extend_from_slice(&payload);
                let _ = s.write_all(&frame);
            };

            let client_pid = match read_frame(&mut sock).unwrap() {
                SwfWireMsg::Join { peer_id, .. } => peer_id,
                other => panic!("expected Join, got {other:?}"),
            };
            send_msg(
                &mut sock,
                &SwfWireMsg::Welcome {
                    room: "WSPIN1".into(),
                    members: vec![
                        SwfMemberWire {
                            peer_id: client_pid,
                            nick: "Tester".into(),
                            is_host: false,
                            in_chase: false,
                            chase_elapsed_ms: 0,
                            last_chase_sec: None,
                            can_scan_map: true,
                            can_scan_hex: true,
                            in_match: true,
                        },
                        SwfMemberWire {
                            peer_id: "rem-ws".into(),
                            nick: "Buddy".into(),
                            is_host: true,
                            in_chase: false,
                            chase_elapsed_ms: 0,
                            last_chase_sec: None,
                            can_scan_map: true,
                            can_scan_hex: true,
                            in_match: true,
                        },
                    ],
                    snapshot: SwfRoomSnapshotWire {
                        map_pins: vec![SwfMapPinWire {
                            id: "ws-snap-1".into(),
                            peer_id: "rem-ws".into(),
                            nick: "Buddy".into(),
                            kind: SwfMapPinKind::Totem,
                            x: 0.25,
                            y: 0.75,
                            ttl_sec: 20,
                            age_ms: 1500,
                            sent_ms: 500,
                            match_gen: 1,
                            map_id: String::new(),
                            diagram_key: String::new(),
                            auth_sig: String::new(),
                        }],
                        ..SwfRoomSnapshotWire::default()
                    },
                },
            );
            send_msg(
                &mut sock,
                &SwfWireMsg::MapPinRemove {
                    peer_id: "rem-ws".into(),
                    pin_id: "ws-snap-1".into(),
                    sent_ms: 0,
                    auth_sig: String::new(),
                },
            );

            let (mut saw_out_pin, mut saw_out_rem) = (false, false);
            for _ in 0..8 {
                let Some(m) = read_frame(&mut sock) else { break };
                match m {
                    SwfWireMsg::MapPin { pin, .. } if pin.id == "loc-ws-1" && pin.kind == SwfMapPinKind::GoingHere => {
                        saw_out_pin = true;
                    }
                    SwfWireMsg::MapPinRemove { pin_id, .. } if pin_id == "loc-ws-1" => {
                        saw_out_rem = true;
                    }
                    _ => {}
                }
                if saw_out_pin && saw_out_rem {
                    break;
                }
            }
            assert!(saw_out_pin, "WS server must receive outbound MapPin");
            assert!(saw_out_rem, "WS server must receive outbound MapPinRemove");
        });

        let mut ws = SwfManager::new();
        ws.join_relay(
            format!("ws://127.0.0.1:{port}"),
            "WSPIN1".into(),
            "Tester".into(),
        )
        .unwrap();
        assert!(wait_until(Duration::from_secs(3), || ws.is_connected()));
        let (mut got_snap_pin, mut got_rem) = (false, false);
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in ws.poll_inbound() {
                match ev {
                    SwfInboundEvent::MapPin { pin, from_snapshot: true, .. }
                        if pin.id == "ws-snap-1" && pin.kind == SwfMapPinKind::Totem =>
                    {
                        got_snap_pin = true;
                    }
                    SwfInboundEvent::MapPinRemove { pin_id, .. } if pin_id == "ws-snap-1" => {
                        got_rem = true;
                    }
                    _ => {}
                }
            }
            got_snap_pin && got_rem
        }));

        assert!(ws.publish_map_pin(SwfMapPinWire {
            id: "loc-ws-1".into(),
            peer_id: ws.local_peer_id(),
            nick: "Tester".into(),
            kind: SwfMapPinKind::GoingHere,
            x: 0.6,
            y: 0.4,
            ttl_sec: 15,
            age_ms: 0,
            sent_ms: 1234,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(ws.publish_map_pin_remove("loc-ws-1".into()));
        server.join().unwrap();
        ws.leave();
    }
}

#[test]
fn swf_map_pins_preserve_age_ms_reject_expired_and_clear_on_manual_map_switch() {
    // 1. Direct TCP: aged sync_req re-publish preserves age_ms, expired age_ms is rejected,
    //    and manual non-intro map switch (Coal Tower -> Midwich) clears stale pins for late joiners.
    {
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("AGE001".into()))
            .unwrap();
        let port = host.snapshot().host_port;

        let mut bob = SwfManager::new();
        bob.join_direct("127.0.0.1".into(), port, "AGE001".into(), "Bob".into());
        assert!(wait_until(Duration::from_secs(3), || {
            host.snapshot().members.len() == 2 && bob.is_connected()
        }));

        // Install Coal Tower manually (from_intro = false)
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: false,
            match_gen: 1,
        }));

        // Expired pin (age_ms >= ttl_sec * 1000) is rejected before sending
        assert!(!bob.publish_map_pin(SwfMapPinWire {
            id: "expired-1".into(),
            peer_id: bob.local_peer_id(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.5,
            y: 0.5,
            ttl_sec: 15,
            age_ms: 15_500,
            sent_ms: 1050,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));

        // Aged pin (age_ms = 6_000 on 20s TTL) must preserve age_ms on host AND late joiner Carol!
        assert!(bob.publish_map_pin(SwfMapPinWire {
            id: "aged-b".into(),
            peer_id: bob.local_peer_id(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Generator,
            x: 0.3,
            y: 0.4,
            ttl_sec: 20,
            age_ms: 6_000,
            sent_ms: 1100,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut host_age = None;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in host.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if pin.id == "aged-b" {
                        host_age = Some(pin.age_ms);
                    }
                }
            }
            host_age.is_some()
        }));
        assert!(
            host_age.unwrap() >= 6_000,
            "Direct host must preserve sender age_ms instead of resetting to 0 (got {host_age:?})"
        );

        let mut carol = SwfManager::new();
        carol.join_direct("127.0.0.1".into(), port, "AGE001".into(), "Carol".into());
        assert!(wait_until(Duration::from_secs(3), || carol.is_connected()));
        let mut carol_age = None;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in carol.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, from_snapshot: true, .. } = ev {
                    if pin.id == "aged-b" {
                        carol_age = Some(pin.age_ms);
                    }
                }
            }
            carol_age.is_some()
        }));
        assert!(
            carol_age.unwrap() >= 6_000,
            "Late joiner Welcome snapshot must preserve age_ms >= 6000ms (got {carol_age:?})"
        );

        // Switching manually (from_intro = false) to a different map clears stale Coal Tower pins!
        assert!(host.publish_map(SwfMapWire {
            name_en: "Midwich Elementary School".into(),
            name_ru: String::new(),
            realm: "Silent Hill".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 2000,
            from_intro: false,
            match_gen: 1,
        }));
        thread::sleep(Duration::from_millis(80));
        let mut dave = SwfManager::new();
        dave.join_direct("127.0.0.1".into(), port, "AGE001".into(), "Dave".into());
        assert!(wait_until(Duration::from_secs(3), || dave.is_connected()));
        let mut dave_saw_midwich = false;
        let mut dave_saw_pin = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in dave.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, from_snapshot: true, .. }
                        if data.name_en == "Midwich Elementary School" =>
                    {
                        dave_saw_midwich = true;
                    }
                    SwfInboundEvent::MapPin { .. } => dave_saw_pin = true,
                    _ => {}
                }
            }
            dave_saw_midwich
        }));
        assert!(
            !dave_saw_pin,
            "Manual map switch (from_intro=false) must clear previous-map pins for late joiners"
        );

        dave.leave();
        carol.leave();
        bob.leave();
        host.leave();
    }

    // 2. Cloud E2EE MQTT loopback: aged pin preserves age_ms & manual map switch clears snapshot pins.
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "AGECLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "AGECLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected() && bob.is_connected() && alice.snapshot().members.len() == 2
        }));

        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: false,
            match_gen: 1,
        }));
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "cld-aged".into(),
            peer_id: alice.local_peer_id(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Pallet,
            x: 0.2,
            y: 0.8,
            ttl_sec: 25,
            age_ms: 7_500,
            sent_ms: 1200,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut bob_age = None;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if pin.id == "cld-aged" {
                        bob_age = Some(pin.age_ms);
                    }
                }
            }
            bob_age.is_some()
        }));
        assert!(
            bob_age.unwrap() >= 7_500,
            "Cloud E2EE live pin must preserve age_ms >= 7500ms (got {bob_age:?})"
        );

        // Manual non-intro map switch to Midwich clears Coal Tower pins before Carol joins.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Midwich Elementary School".into(),
            name_ru: String::new(),
            realm: "Silent Hill".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 2500,
            from_intro: false,
            match_gen: 1,
        }));
        thread::sleep(Duration::from_millis(120));

        let mut carol = SwfManager::new();
        carol.join_cloud_endpoint("127.0.0.1", port, false, "AGECLD".into(), "Carol".into(), false);
        assert!(wait_until(Duration::from_secs(4), || carol.is_connected()));
        let mut carol_saw_midwich = false;
        let mut carol_saw_pin = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in carol.poll_inbound() {
                match ev {
                    SwfInboundEvent::Map { data, from_snapshot: true, .. }
                        if data.name_en == "Midwich Elementary School" =>
                    {
                        carol_saw_midwich = true;
                    }
                    SwfInboundEvent::MapPin { .. } => carol_saw_pin = true,
                    _ => {}
                }
            }
            carol_saw_midwich
        }));
        assert!(
            !carol_saw_pin,
            "Cloud manual map switch must clear previous-map pins from snapshot"
        );

        carol.leave();
        bob.leave();
        alice.leave();
    });
}

#[test]
fn swf_map_pins_audit_stale_gen_lobby_exit_cloud_ownership_and_tombstones() {
    // 1. DirectHost: Finding #6 (delayed gen-1 pin rejected after gen-2 from_intro) &
    //    Finding #10 (Lobby exit `in_match: true -> false` clears remote pins on existing clients).
    {
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("AUD001".into()))
            .unwrap();
        let port = host.snapshot().host_port;

        let mut bob = SwfManager::new();
        bob.join_direct("127.0.0.1".into(), port, "AUD001".into(), "Bob".into());
        assert!(wait_until(Duration::from_secs(3), || {
            host.snapshot().members.len() == 2 && bob.is_connected()
        }));

        // Advance room to gen=2 via from_intro Map.
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 5000,
            from_intro: true,
            match_gen: 2,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::Map { data, .. } if data.match_gen == 2)
            })
        }));

        // Bob sends a delayed gen=1 pin -> DirectHost MUST reject it (neither host nor late joiner sees it).
        assert!(bob.publish_map_pin(SwfMapPinWire {
            id: "stale-gen1".into(),
            peer_id: bob.local_peer_id(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.5,
            y: 0.5,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 5100,
            match_gen: 1,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        // Bob sends a valid gen=2 pin -> DirectHost accepts & delivers it!
        assert!(bob.publish_map_pin(SwfMapPinWire {
            id: "fresh-gen2".into(),
            peer_id: bob.local_peer_id(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Generator,
            x: 0.4,
            y: 0.6,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 5200,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut saw_fresh = false;
        let mut saw_stale = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in host.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if pin.id == "stale-gen1" {
                        saw_stale = true;
                    }
                    if pin.id == "fresh-gen2" {
                        saw_fresh = true;
                    }
                }
            }
            saw_fresh
        }));
        assert!(!saw_stale, "Finding #6: DirectHost must reject stale gen=1 pin after gen=2 intro");

        // Finding #10: Bob returns to Lobby (`in_match: false`) while staying connected in roster ->
        // Host MUST immediately receive MapPinRemove clearing Bob's pins!
        let bob_pid = bob.local_peer_id();
        bob.set_local_presence(true, false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                host.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::MapPinRemove { from_peer_id, pin_id } if from_peer_id == &bob_pid && pin_id.is_empty())
                })
            }),
            "Finding #10: DirectHost must emit MapPinRemove when guest returns to Lobby"
        );

        bob.leave();
        host.leave();
    }

    // 2. Cloud E2EE MQTT: Findings #6 (stale gen), #9 (deletion tombstones block delayed snapshot
    //    resurrection), #10 (Lobby exit clears remote pins), and #11 (roster/owner verification).
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.set_local_presence(true, true, true);
        bob.set_local_presence(true, true, true);
        alice.join_cloud_endpoint("127.0.0.1", port, false, "AUDCLD".into(), "Alice".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "AUDCLD".into(), "Bob".into(), false);
        assert!(wait_until(Duration::from_secs(4), || {
            alice.is_connected()
                && bob.is_connected()
                && alice.snapshot().members.len() == 2
                && bob.snapshot().members.len() == 2
        }));
        let alice_id = alice.local_peer_id();
        let bob_id = bob.local_peer_id();
        let key = codec::room_cipher_key("AUDCLD");
        let topic = format!("dbd-swf/v1/{}", codec::room_topic_id("AUDCLD"));
        let mut raw =
            cloud::MqttClient::connect("127.0.0.1", port, false, "aud-inject", &topic, &[])
                .unwrap();
        let inject = |client: &mut cloud::MqttClient, msg: &SwfWireMsg| {
            let sealed = codec::seal_room_payload(&key, &serde_json::to_vec(msg).unwrap());
            client.publish(&topic, &sealed).unwrap();
        };

        // Advance match to gen=2 via from_intro Map.
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 10_000,
            from_intro: true,
            match_gen: 2,
        }));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::Map { data, .. } if data.match_gen == 2)
            })
        }));

        // Finding #11: Inject MapPin from unknown peer NOT in roster -> MUST be rejected!
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: "ghost-peer".into(),
                pin: SwfMapPinWire {
                    id: "ghost-1".into(),
                    peer_id: "ghost-peer".into(),
                    nick: "Impostor".into(),
                    kind: SwfMapPinKind::Killer,
                    x: 0.5,
                    y: 0.5,
                    ttl_sec: 30,
                    age_ms: 0,
                    sent_ms: 10_100,
                    match_gen: 2,
                    map_id: String::new(),
                    diagram_key: String::new(),
                    auth_sig: String::new(),
                },
            },
        );
        // Finding #11: Inject MapPin with mismatched owner (`peer_id = alice_id`, `pin.peer_id = bob_id`) -> rejected!
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: alice_id.clone(),
                pin: SwfMapPinWire {
                    id: "forged-1".into(),
                    peer_id: bob_id.clone(),
                    nick: "Bob".into(),
                    kind: SwfMapPinKind::Killer,
                    x: 0.5,
                    y: 0.5,
                    ttl_sec: 30,
                    age_ms: 0,
                    sent_ms: 10_150,
                    match_gen: 2,
                    map_id: String::new(),
                    diagram_key: String::new(),
                    auth_sig: String::new(),
                },
            },
        );
        // Finding #11 (Cryptographic Impersonation): Another room member possessing the shared
        // room E2EE key spoofs `peer_id = alice_id` AND `pin.peer_id = alice_id` WITHOUT Alice's
        // ECDSA P-256 private key -> MUST be rejected!
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: alice_id.clone(),
                pin: SwfMapPinWire {
                    id: "spoof-alice-sig".into(),
                    peer_id: alice_id.clone(),
                    nick: "Alice".into(),
                    kind: SwfMapPinKind::Danger,
                    x: 0.5,
                    y: 0.5,
                    ttl_sec: 30,
                    age_ms: 0,
                    sent_ms: 10_175,
                    match_gen: 2,
                    map_id: "macmillan estate|coal tower".into(),
                    diagram_key: String::new(),
                    auth_sig: codec::base64_encode(&[0x42u8; 64]),
                },
            },
        );
        // Finding #6: Inject stale gen=1 pin from real roster member Alice -> MUST be rejected!
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "stale-cld-1".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.2,
            y: 0.2,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 10_200,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));

        // Legitimate signed gen=2 pin from Alice -> MUST arrive on Bob!
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "alice-live-1".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Pallet,
            x: 0.3,
            y: 0.7,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 10_300,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut saw_live = None;
        let mut saw_bad = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if matches!(
                        pin.id.as_str(),
                        "ghost-1" | "forged-1" | "spoof-alice-sig" | "stale-cld-1"
                    ) {
                        saw_bad = true;
                    }
                    if pin.id == "alice-live-1" {
                        saw_live = Some(pin);
                    }
                }
            }
            saw_live.is_some()
        }));
        let alice_signed_pin = saw_live.unwrap();
        assert!(!alice_signed_pin.auth_sig.is_empty(), "Cloud pin must carry ECDSA authorship signature");
        assert!(
            !saw_bad,
            "Findings #6 & #11: Cloud must reject ghost peer, forged owner, spoofed Alice sig, and stale gen=1 pins"
        );

        // Finding #11: Both unknown peer AND same-room impersonator spoofing Alice's peer_id
        // trying to delete `alice-live-1` (or forging unsigned Lobby Hello) MUST be rejected!
        inject(
            &mut raw,
            &SwfWireMsg::MapPinRemove {
                peer_id: "ghost-peer".into(),
                pin_id: "alice-live-1".into(),
                sent_ms: 999_999_999_999,
                auth_sig: String::new(),
            },
        );
        inject(
            &mut raw,
            &SwfWireMsg::MapPinRemove {
                peer_id: alice_id.clone(),
                pin_id: "alice-live-1".into(),
                sent_ms: 999_999_999_999,
                auth_sig: codec::base64_encode(&[0x11u8; 64]),
            },
        );
        inject(
            &mut raw,
            &SwfWireMsg::Hello {
                member: SwfMemberWire {
                    peer_id: alice_id.clone(),
                    nick: "Alice".into(),
                    is_host: true,
                    in_chase: false,
                    chase_elapsed_ms: 0,
                    last_chase_sec: None,
                    can_scan_map: true,
                    can_scan_hex: true,
                    in_match: false,
                },
                want_reply: false,
                auth_pk: None,
                auth_epoch: 0,
                auth_sig: String::new(),
            },
        );
        // Alice legitimately deletes `alice-live-1` -> Bob receives MapPinRemove and records tombstone.
        assert!(alice.publish_map_pin_remove("alice-live-1".into()));
        let mut saw_bad_del = false;
        let mut saw_alice_del = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPinRemove { from_peer_id, pin_id } = ev {
                    if from_peer_id == "ghost-peer"
                        || (from_peer_id == alice_id && pin_id.is_empty())
                    {
                        saw_bad_del = true;
                    }
                    if from_peer_id == alice_id && pin_id == "alice-live-1" {
                        saw_alice_del = true;
                    }
                }
            }
            saw_alice_del
        }));
        assert!(
            !saw_bad_del,
            "Finding #11: Cloud must reject non-roster delete, forged-sig delete, and unsigned Lobby Hello pin clear"
        );

        // Finding #9 & #11: Delayed Snapshot containing:
        //   (a) Alice's REAL signed `alice-live-1` (must be blocked by deletion tombstone!),
        //   (b) A forged unsigned/bad-sig pin claiming `peer_id = alice_id` (must be blocked by ECDSA!),
        //   (c) A tampered copy of Alice's signed pin with modified `x` coord (must be blocked by ECDSA!),
        //   (d) A non-roster owner `"ghost-snap"` (must be blocked by roster + ECDSA!).
        let mut tampered_alice = alice_signed_pin.clone();
        tampered_alice.id = "alice-tampered".into();
        tampered_alice.x = 0.99;
        inject(
            &mut raw,
            &SwfWireMsg::Snapshot {
                peer_id: alice_id.clone(),
                target_peer_id: Some(bob_id.clone()),
                snapshot: SwfRoomSnapshotWire {
                    map: None,
                    hex: None,
                    hex_by_peer: Vec::new(),
                    hex_ts_by_peer: Vec::new(),
                    hex_gen_by_peer: Vec::new(),
                    authoritative_hex: false,
                    perks: None,
                    map_pins: vec![
                        alice_signed_pin.clone(),
                        tampered_alice,
                        SwfMapPinWire {
                            id: "forged-snap-alice".into(),
                            peer_id: alice_id.clone(),
                            nick: "Alice".into(),
                            kind: SwfMapPinKind::Killer,
                            x: 0.1,
                            y: 0.1,
                            ttl_sec: 30,
                            age_ms: 100,
                            sent_ms: 10_400,
                            match_gen: 2,
                            map_id: "macmillan estate|coal tower".into(),
                            diagram_key: String::new(),
                            auth_sig: codec::base64_encode(&[0x99u8; 64]),
                        },
                        SwfMapPinWire {
                            id: "ghost-snap-1".into(),
                            peer_id: "ghost-snap".into(),
                            nick: "Ghost".into(),
                            kind: SwfMapPinKind::Danger,
                            x: 0.8,
                            y: 0.8,
                            ttl_sec: 30,
                            age_ms: 100,
                            sent_ms: 10_350,
                            match_gen: 2,
                            map_id: "macmillan estate|coal tower".into(),
                            diagram_key: String::new(),
                            auth_sig: codec::base64_encode(&[0x77u8; 64]),
                        },
                    ],
                    authoritative_pins: false,
                },
            },
        );
        // Send a brand-new live pin `alice-live-2` as a fence so we know Bob processed the Snapshot above!
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "alice-live-2".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::GoingHere,
            x: 0.6,
            y: 0.4,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 10_500,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut saw_live2 = None;
        let mut saw_resurrected_or_ghost = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if matches!(
                        pin.id.as_str(),
                        "alice-live-1" | "alice-tampered" | "forged-snap-alice" | "ghost-snap-1"
                    ) {
                        saw_resurrected_or_ghost = true;
                    }
                    if pin.id == "alice-live-2" {
                        saw_live2 = Some(pin);
                    }
                }
            }
            saw_live2.is_some()
        }));
        let alice_live2 = saw_live2.unwrap();
        assert!(
            !saw_resurrected_or_ghost,
            "Findings #9 & #11: Cloud tombstone & ECDSA must block resurrected, tampered, forged, and non-roster snapshot pins"
        );

        // Finding #9 (clear-all tombstone under snapshot transit delay): Alice clears all pins,
        // then a delayed Snapshot with small `age_ms=10` (so `now - age_ms > clear_at`) replays
        // Alice's real signed `alice-live-2` -> MUST STILL be blocked by `clear_sent_ms` tombstone!
        assert!(alice.publish_map_pin_remove(String::new()));
        assert!(wait_until(Duration::from_secs(3), || {
            bob.poll_inbound().iter().any(|ev| {
                matches!(ev, SwfInboundEvent::MapPinRemove { from_peer_id, pin_id } if from_peer_id == &alice_id && pin_id.is_empty())
            })
        }));
        thread::sleep(Duration::from_millis(30));
        let mut delayed_live2 = alice_live2.clone();
        delayed_live2.age_ms = 5;
        inject(
            &mut raw,
            &SwfWireMsg::Snapshot {
                peer_id: alice_id.clone(),
                target_peer_id: Some(bob_id.clone()),
                snapshot: SwfRoomSnapshotWire {
                    map_pins: vec![delayed_live2],
                    ..SwfRoomSnapshotWire::default()
                },
            },
        );
        // Post-clear fresh pin `alice-live-3` MUST succeed (monotonic local clock > clear_sent_ms)
        // and acts as a fence verifying Bob did NOT resurrect `alice-live-2`!
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "alice-live-3".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Generator,
            x: 0.4,
            y: 0.4,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 0,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut saw_live3 = false;
        let mut saw_live2_resurrect = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                if let SwfInboundEvent::MapPin { pin, .. } = ev {
                    if pin.id == "alice-live-2" {
                        saw_live2_resurrect = true;
                    }
                    if pin.id == "alice-live-3" {
                        saw_live3 = true;
                    }
                }
            }
            saw_live3
        }));
        assert!(
            !saw_live2_resurrect,
            "Finding #9: Cloud clear-all tombstone must block transit-delayed snapshot resurrection via sent_ms"
        );

        // Finding #11 (Forged Leave -> key-hijack attack): Same-room attacker injects unsigned
        // `Leave { peer_id: alice_id }`, then tries to TOFU-pin an attacker ECDSA keypair for
        // `alice_id` and publish a pin signed by that attacker key -> MUST ALL BE REJECTED!
        let evil_kp = codec::CloudPinKeypair::generate().unwrap();
        let evil_pk = evil_kp.public_key_b64().to_string();
        let evil_leave_sig = evil_kp
            .sign(&codec::cloud_leave_sign_payload(&topic, &alice_id, 99, &evil_pk))
            .unwrap();
        // Unsigned Leave AND attacker-signed Leave MUST both be rejected while Alice's real key is pinned!
        inject(
            &mut raw,
            &SwfWireMsg::Leave {
                peer_id: alice_id.clone(),
                auth_epoch: 0,
                auth_sig: String::new(),
            },
        );
        inject(
            &mut raw,
            &SwfWireMsg::Leave {
                peer_id: alice_id.clone(),
                auth_epoch: 99,
                auth_sig: evil_leave_sig,
            },
        );
        let evil_hello_sig = evil_kp
            .sign(&codec::cloud_hello_sign_payload(
                &topic, &alice_id, true, false, 99, &evil_pk,
            ))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::Hello {
                member: SwfMemberWire {
                    peer_id: alice_id.clone(),
                    nick: "AliceHijacked".into(),
                    is_host: true,
                    in_chase: false,
                    chase_elapsed_ms: 0,
                    last_chase_sec: None,
                    can_scan_map: true,
                    can_scan_hex: true,
                    in_match: true,
                },
                want_reply: false,
                auth_pk: Some(evil_pk.clone()),
                auth_epoch: 99,
                auth_sig: evil_hello_sig,
            },
        );
        let mut hijack_pin = SwfMapPinWire {
            id: "evil-hijack-pin".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Danger,
            x: 0.9,
            y: 0.9,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: codec::now_epoch_ms() + 1000,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        };
        hijack_pin.auth_sig = evil_kp
            .sign(&codec::cloud_pin_sign_payload(&topic, &hijack_pin))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: alice_id.clone(),
                pin: hijack_pin,
            },
        );

        // Finding #11 (3-player out-of-order Snapshot-before-Hello): Peer C's validly signed pin
        // arrives inside Alice's Snapshot BEFORE Peer C's own signed Hello arrives -> MUST buffer
        // in `pending_snap_pins` without emitting, then release cleanly once C's signed Hello lands!
        let carol_id = "carol-ooo".to_string();
        let carol_kp = codec::CloudPinKeypair::generate().unwrap();
        let carol_pk = carol_kp.public_key_b64().to_string();
        let mut carol_pin = SwfMapPinWire {
            id: "carol-buffered-1".into(),
            peer_id: carol_id.clone(),
            nick: "Carol".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.25,
            y: 0.75,
            ttl_sec: 30,
            age_ms: 200,
            sent_ms: codec::now_epoch_ms(),
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        };
        carol_pin.auth_sig = carol_kp
            .sign(&codec::cloud_pin_sign_payload(&topic, &carol_pin))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::Snapshot {
                peer_id: alice_id.clone(),
                target_peer_id: Some(bob_id.clone()),
                snapshot: SwfRoomSnapshotWire {
                    map_pins: vec![carol_pin],
                    ..SwfRoomSnapshotWire::default()
                },
            },
        );
        // Fence pin from real Alice verifies Bob processed the hijack attempts AND Carol's buffered snapshot.
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "alice-live-4".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Pallet,
            x: 0.5,
            y: 0.5,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 0,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        let mut saw_live4 = false;
        let mut saw_hijack_or_early_carol = false;
        assert!(wait_until(Duration::from_secs(3), || {
            for ev in bob.poll_inbound() {
                match ev {
                    SwfInboundEvent::PeerLeft { peer_id } if peer_id == alice_id => {
                        saw_hijack_or_early_carol = true;
                    }
                    SwfInboundEvent::MapPin { pin, .. } => {
                        if matches!(pin.id.as_str(), "evil-hijack-pin" | "carol-buffered-1") {
                            saw_hijack_or_early_carol = true;
                        }
                        if pin.id == "alice-live-4" {
                            saw_live4 = true;
                        }
                    }
                    _ => {}
                }
            }
            saw_live4
        }));
        assert!(
            !saw_hijack_or_early_carol,
            "Forged Leave/key-hijack must be rejected and Carol's Snapshot pin must NOT emit before Carol's signed Hello"
        );
        assert!(
            bob.snapshot()
                .members
                .iter()
                .any(|m| m.peer_id == alice_id && m.nick == "Alice"),
            "Forged Leave + Hello must NOT evict Alice or overwrite her nick"
        );

        // Now deliver Carol's signed Hello -> Bob verifies and emits `carol-buffered-1` from `pending_snap_pins`!
        let carol_hello_sig = carol_kp
            .sign(&codec::cloud_hello_sign_payload(
                &topic, &carol_id, true, false, 1, &carol_pk,
            ))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::Hello {
                member: SwfMemberWire {
                    peer_id: carol_id.clone(),
                    nick: "Carol".into(),
                    is_host: false,
                    in_chase: false,
                    chase_elapsed_ms: 0,
                    last_chase_sec: None,
                    can_scan_map: true,
                    can_scan_hex: true,
                    in_match: true,
                },
                want_reply: false,
                auth_pk: Some(carol_pk.clone()),
                auth_epoch: 1,
                auth_sig: carol_hello_sig,
            },
        );
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { from_peer_id, from_nick, pin, from_snapshot: true }
                            if from_peer_id == &carol_id && from_nick == "Carol" && pin.id == "carol-buffered-1"
                    )
                })
            }),
            "Buffered Snapshot pin from Carol must release once Carol's signed Hello arrives"
        );

        // Cloud reconnect permanent-pin republish regression:
        // Carol places a permanent pin (`sent_ms = t1`), then briefly disconnects and reconnects
        // (`Hello { want_reply: true, auth_epoch: 2 }`). Bob clears Carol's stale pins and blocks
        // any stale Snapshot replay (`sent_ms <= t1`), YET MUST accept Carol's live republished
        // permanent pin (`age_ms = 60_000`, `sent_ms = t1 + 60_000`) instead of tombstoning it!
        let carol_t1 = codec::now_epoch_ms().max(20_000);
        let mut carol_perm = SwfMapPinWire {
            id: "carol-perm-repub".into(),
            peer_id: carol_id.clone(),
            nick: "Carol".into(),
            kind: SwfMapPinKind::ThreeGen,
            x: 0.42,
            y: 0.58,
            ttl_sec: PERMANENT_MAP_PIN_TTL_SEC,
            age_ms: 0,
            sent_ms: carol_t1,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        };
        carol_perm.auth_sig = carol_kp
            .sign(&codec::cloud_pin_sign_payload(&topic, &carol_perm))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: carol_id.clone(),
                pin: carol_perm.clone(),
            },
        );
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { from_peer_id, pin, .. }
                            if from_peer_id == &carol_id && pin.id == "carol-perm-repub"
                    )
                })
            }),
            "Bob must receive Carol's initial permanent pin"
        );
        let carol_reconn_sig = carol_kp
            .sign(&codec::cloud_hello_sign_payload(
                &topic, &carol_id, true, true, 2, &carol_pk,
            ))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::Hello {
                member: SwfMemberWire {
                    peer_id: carol_id.clone(),
                    nick: "Carol".into(),
                    is_host: false,
                    in_chase: false,
                    chase_elapsed_ms: 0,
                    last_chase_sec: None,
                    can_scan_map: true,
                    can_scan_hex: true,
                    in_match: true,
                },
                want_reply: true,
                auth_pk: Some(carol_pk),
                auth_epoch: 2,
                auth_sig: carol_reconn_sig,
            },
        );
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPinRemove { from_peer_id, pin_id }
                            if from_peer_id == &carol_id && pin_id.is_empty()
                    )
                })
            }),
            "Bob must clear Carol's pre-reconnect pins on Carol's reconnect Hello"
        );
        // Stale Snapshot replay of pre-reconnect `sent_ms = carol_t1` must be blocked, while
        // Carol's live republished permanent pin (`age_ms = 60_000`, `sent_ms = carol_t1 + 60_000`)
        // MUST be accepted!
        let mut carol_stale_snap = carol_perm.clone();
        carol_stale_snap.age_ms = 500;
        inject(
            &mut raw,
            &SwfWireMsg::Snapshot {
                peer_id: alice_id.clone(),
                target_peer_id: Some(bob_id.clone()),
                snapshot: SwfRoomSnapshotWire {
                    map_pins: vec![carol_stale_snap],
                    ..SwfRoomSnapshotWire::default()
                },
            },
        );
        let mut carol_perm_repub = carol_perm;
        carol_perm_repub.age_ms = 60_000;
        carol_perm_repub.sent_ms = carol_t1 + 60_000;
        carol_perm_repub.auth_sig = carol_kp
            .sign(&codec::cloud_pin_sign_payload(&topic, &carol_perm_repub))
            .unwrap();
        inject(
            &mut raw,
            &SwfWireMsg::MapPin {
                peer_id: carol_id.clone(),
                pin: carol_perm_repub,
            },
        );
        let mut saw_stale_snap = false;
        let mut saw_live_repub = false;
        assert!(
            wait_until(Duration::from_secs(3), || {
                for ev in bob.poll_inbound() {
                    if let SwfInboundEvent::MapPin {
                        from_peer_id,
                        pin,
                        from_snapshot,
                        ..
                    } = ev
                    {
                        if from_peer_id == carol_id && pin.id == "carol-perm-repub" {
                            if from_snapshot {
                                saw_stale_snap = true;
                            } else if pin.sent_ms == carol_t1 + 60_000 {
                                saw_live_repub = true;
                            }
                        }
                    }
                }
                saw_live_repub
            }),
            "Bob MUST accept Carol's live republished permanent pin (age_ms=60s) after reconnect"
        );
        assert!(
            !saw_stale_snap,
            "Bob must still block stale pre-reconnect Snapshot replay of Carol's pin"
        );

        // Permanent pin (`ttl_sec: 0`) over Cloud E2EE: ECDSA signed, delivered with ttl_sec==0,
        // survives a same-map floor switch (`Coal Tower - Upper` -> `Coal Tower - Lower`),
        // and cleanly clears when Alice transitions to Lobby (`in_match: false`)!
        assert!(alice.publish_map_pin(SwfMapPinWire {
            id: "alice-perm-1".into(),
            peer_id: alice_id.clone(),
            nick: "Alice".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.33,
            y: 0.66,
            ttl_sec: PERMANENT_MAP_PIN_TTL_SEC,
            age_ms: 0,
            sent_ms: 0,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { from_peer_id, pin, .. }
                            if from_peer_id == &alice_id
                                && pin.id == "alice-perm-1"
                                && pin.ttl_sec == PERMANENT_MAP_PIN_TTL_SEC
                    )
                })
            }),
            "Cloud E2EE must sign, transmit, and verify permanent pins with ttl_sec=0"
        );

        // Switching map variant/floor of the SAME canonical map must NOT wipe Cloud `peer_pins`!
        assert!(alice.publish_map(SwfMapWire {
            name_en: "Coal Tower - Lower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 0,
            from_intro: false,
            match_gen: 2,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::Map { data, .. } if data.name_en == "Coal Tower - Lower")
                })
            }),
            "Bob must receive same-map floor switch update"
        );
        // Bob requests a SyncReq snapshot -> Alice (host/leader) MUST still include `alice-perm-1`!
        assert!(bob.request_room_sync("floor_switch_check"));
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { from_peer_id, pin, from_snapshot: true, .. }
                            if from_peer_id == &alice_id
                                && pin.id == "alice-perm-1"
                                && pin.ttl_sec == PERMANENT_MAP_PIN_TTL_SEC
                    )
                })
            }),
            "Cloud same-map floor/variant switch must preserve active room pins in snapshot"
        );

        // Finding #10: Alice legitimately transitions to Lobby (`in_match: false`, signed Hello!) ->
        // Bob immediately receives MapPinRemove!
        alice.set_local_presence(true, false, false);
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::MapPinRemove { from_peer_id, pin_id } if from_peer_id == &alice_id && pin_id.is_empty())
                })
            }),
            "Finding #10: Cloud peer returning to Lobby must clear their pins on existing connected clients"
        );

        bob.leave();
        alice.leave();
    });

    // Direct TCP: switching floors on the SAME canonical map (`The Game - Upper` -> `The Game - Lower`)
    // preserves room pins for late joiners, while switching to a DIFFERENT map clears them!
    {
        let mut host = SwfManager::new();
        host.start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("FLR001".into()))
            .unwrap();
        let port = host.snapshot().host_port;
        assert!(host.publish_map(SwfMapWire {
            name_en: "The Game - Upper".into(),
            name_ru: String::new(),
            realm: "Gideon Meat Plant".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1000,
            from_intro: true,
            match_gen: 1,
        }));
        assert!(host.publish_map_pin(SwfMapPinWire {
            id: "direct-floor-perm".into(),
            peer_id: host.local_peer_id(),
            nick: "Host".into(),
            kind: SwfMapPinKind::ThreeGen,
            x: 0.4,
            y: 0.6,
            ttl_sec: PERMANENT_MAP_PIN_TTL_SEC,
            age_ms: 0,
            sent_ms: 1100,
            match_gen: 1,
            map_id: "gideon meat plant|the game".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(host.publish_map(SwfMapWire {
            name_en: "The Game - Lower".into(),
            name_ru: String::new(),
            realm: "Gideon Meat Plant".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 1200,
            from_intro: false,
            match_gen: 1,
        }));
        // Join a late guest and confirm `direct-floor-perm` survived the floor switch!
        let mut guest = SwfManager::new();
        guest.join_direct("127.0.0.1".into(), port, "FLR001".into(), "Guest".into());
        assert!(
            wait_until(Duration::from_secs(3), || {
                guest.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { pin, from_snapshot: true, .. }
                            if pin.id == "direct-floor-perm" && pin.ttl_sec == PERMANENT_MAP_PIN_TTL_SEC
                    )
                })
            }),
            "Direct TCP floor switch on same canonical map must preserve room pins for late joiners"
        );
        // Also verify cross-catalog duplicate `from_intro` (`The MacMillan Estate` vs `MacMillan Estate`)
        // within 25s does NOT wipe existing match pins!
        assert!(host.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "The MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 2000,
            from_intro: true,
            match_gen: 2,
        }));
        assert!(host.publish_map_pin(SwfMapPinWire {
            id: "direct-intro-survive".into(),
            peer_id: host.local_peer_id(),
            nick: "Host".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.25,
            y: 0.75,
            ttl_sec: PERMANENT_MAP_PIN_TTL_SEC,
            age_ms: 0,
            sent_ms: 2050,
            match_gen: 2,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        }));
        assert!(guest.publish_map(SwfMapWire {
            name_en: "Coal Tower".into(),
            name_ru: String::new(),
            realm: "MacMillan Estate".into(),
            file_path: String::new(),
            unavailable_name: None,
            sent_ms: 2100,
            from_intro: true,
            match_gen: 2,
        }));
        assert!(
            wait_until(Duration::from_secs(3), || {
                host.poll_inbound().iter().any(|ev| {
                    matches!(ev, SwfInboundEvent::Map { data, .. } if data.realm == "MacMillan Estate")
                })
            }),
            "Host must receive guest's cross-catalog duplicate intro"
        );
        let mut late = SwfManager::new();
        late.join_direct("127.0.0.1".into(), port, "FLR001".into(), "Late".into());
        assert!(
            wait_until(Duration::from_secs(3), || {
                late.poll_inbound().iter().any(|ev| {
                    matches!(
                        ev,
                        SwfInboundEvent::MapPin { pin, from_snapshot: true, .. }
                            if pin.id == "direct-intro-survive"
                    )
                })
            }),
            "Cross-catalog duplicate intro (The MacMillan Estate vs MacMillan Estate) must NOT wipe pins"
        );
        late.leave();
        guest.leave();
        host.leave();
    }

    // Realm & map canonicalization across ALL bundled creator catalogs (`images.json` + `hens_callouts.json`):
    {
        let hens_classic = codec::canonical_pin_map_id("The MacMillan Estate", "Coal Tower");
        let hens_dark = codec::canonical_pin_map_id("MacMillan Estate", "Coal Tower");
        let mac_var = codec::canonical_pin_map_id("Macmillan Estate I", "Coal Tower II");
        assert_eq!(hens_classic, "macmillan estate|coal tower");
        assert_eq!(hens_classic, hens_dark);
        assert_eq!(hens_classic, mac_var);
        assert_eq!(
            codec::canonical_pin_map_id("Léry's Memorial Institute", "Treatment Theatre"),
            codec::canonical_pin_map_id("Lery's Memorial Institute", "Treatment Theatre")
        );
        for (a, b) in [
            (("The MacMillan Estate", "Coal Tower"), ("MacMillan Estate", "Coal Tower")),
            (("Raccoon City", "RPD East Wing"), ("Raccoon City", "Raccoon City Police Station East Wing")),
            (("Raccoon City", "RPD East Wing"), ("Raccoon City", "Raccoon City East (Upper Floor)")),
            (("Raccoon City", "RPD West Wing"), ("Raccoon City", "Raccoon City West (Lower Floor)")),
            (("Silent Hill", "Midwich Elementary School"), ("Silent Hill", "Midwich (Lower Floor)")),
            (("Crotus Prenn Asylum", "Disturbed Ward"), ("Disturbed Ward", "Disturbed Ward")),
            (("Crotus Prenn Asylum", "Father Campbell's Chapel"), ("Disturbed Ward", "Father Cambell's Chapel")),
            (("Sleepless District", "Trickster's Delusion"), ("Sleepless District", "Tricksters Delusion")),
            (("Backwater Swamp", "The Pale Rose"), ("Backwater Swamp", "Pale Rose - Istari")),
            (("Red Forest", "The Temple of Purgation"), ("Red Forest", "Temple of Purgation")),
            (("The Decimated Borgo", "The Shattered Square"), ("Decimated Borgo", "Shattered Square - Istari")),
            (("Hawkins National Laboratory", "The Underground Complex"), ("Hawkins National Laboratory", "Underground Complex - Istari")),
            (("Hawkins National Laboratory", "The Underground Complex"), ("Hawkins National Laboratory", "The Undrground Complex")),
            (("Ormond", "Ormond Lake Mine"), ("Ormond", "Lake Mine")),
            (("Grave of Glenvale", "Dead Dawg Saloon"), ("Grave of Glenvale", "Dead Dawg Saloon EU - Istari")),
            (("Gideon Meat Plant", "The Game"), ("Gideon Meat Plant", "Gideon Meat Plant")),
            (("Springwood", "Badham Preeschool"), ("Springwood Preschool", "Badham Preschool")),
            (("Coldwind Farm", "Rancid Abbatoir"), ("Coldwind Farm", "Rancid Abattoir")),
        ] {
            let ca = codec::canonical_pin_map_id(a.0, a.1);
            let cb = codec::canonical_pin_map_id(b.0, b.1);
            assert!(
                codec::pin_map_ids_compatible(&ca, &cb),
                "expected compatible cross-catalog map IDs for {a:?} ({ca}) vs {b:?} ({cb})"
            );
        }
        assert!(codec::pin_map_ids_compatible(
            "|coal tower",
            "macmillan estate|coal tower"
        ));
        // Distinct maps MUST remain incompatible (including RPD East vs West Wing & Disturbed Ward vs Chapel!)
        for (a, b) in [
            (("Raccoon City", "RPD East Wing"), ("Raccoon City", "RPD West Wing")),
            (("Crotus Prenn Asylum", "Disturbed Ward"), ("Crotus Prenn Asylum", "Father Campbell's Chapel")),
            (("Ormond", "Ormond Lake Mine"), ("Ormond", "Mount Ormond Resort")),
            (("MacMillan Estate", "Coal Tower"), ("Silent Hill", "Midwich Elementary School")),
        ] {
            let ca = codec::canonical_pin_map_id(a.0, a.1);
            let cb = codec::canonical_pin_map_id(b.0, b.1);
            assert!(
                !codec::pin_map_ids_compatible(&ca, &cb),
                "distinct DBD maps must remain incompatible: {a:?} ({ca}) vs {b:?} ({cb})"
            );
        }
    }
}

#[test]
fn manager_render_signature_matches_snapshot_and_tracks_live_and_last_chase() {
    with_loopback_broker(|port| {
        let mut alice = SwfManager::new();
        let mut bob = SwfManager::new();
        alice.join_cloud_endpoint("127.0.0.1", port, false, "CHG501".into(), "Professional".into(), true);
        bob.join_cloud_endpoint("127.0.0.1", port, false, "CHG501".into(), "упал".into(), false);

        assert!(
            wait_until(Duration::from_secs(3), || {
                alice.is_connected()
                    && bob.is_connected()
                    && alice.snapshot().members.len() == 2
                    && bob.snapshot().members.len() == 2
            }),
            "both peers must connect and sync roster immediately"
        );

        let now0 = Instant::now();
        assert_eq!(
            alice.render_signature(now0, false),
            alice.snapshot().render_signature(now0, false),
            "zero-alloc SwfManager::render_signature must match SwfStatusSnapshot::render_signature bit-for-bit"
        );
        let sig_idle = alice.render_signature(now0, false);

        // 1. Local chase starts -> signature MUST change immediately without waiting for any other overlay dirty flag!
        assert!(alice.publish_chase(true, 0, None));
        let now1 = Instant::now();
        let sig_live_0 = alice.render_signature(now1, false);
        assert_ne!(sig_live_0, sig_idle, "local chase start must change SWF party render signature immediately");
        assert_eq!(sig_live_0, alice.snapshot().render_signature(now1, false));
        // Advancing by 1.2s changes the displayed live second -> signature ticks cleanly!
        let sig_live_1 = alice.render_signature(now1 + Duration::from_millis(1200), false);
        assert_ne!(sig_live_1, sig_live_0, "1s live chase advance must invalidate SWF party render signature");

        // Teammate receives live chase promptly.
        assert!(
            wait_until(Duration::from_secs(3), || {
                bob.snapshot().members.iter().any(|m| !m.is_local && m.in_chase)
            }),
            "teammate must see live chase over Cloud transport"
        );

        // 2. Local chase finishes with `last_sec = 40.0` AND teammate finishes with `last_sec = 12.0`:
        assert!(alice.publish_chase(false, 0, Some(40.0)));
        assert!(bob.publish_chase(false, 0, Some(12.0)));
        assert!(
            wait_until(Duration::from_secs(3), || {
                let snap = alice.snapshot();
                snap.members.iter().any(|m| m.is_local && !m.in_chase && m.last_chase_sec == Some(40.0))
                    && snap.members.iter().any(|m| !m.is_local && !m.in_chase && m.last_chase_sec == Some(12.0))
            }),
            "both local and remote last_chase_sec must be visible in the same match"
        );
        let now2 = Instant::now();
        let sig_after_end = alice.render_signature(now2, false);
        assert_ne!(sig_after_end, sig_idle, "last_chase_sec must differ from idle signature");

        // 3. Clearing local chase history (`last_sec = None`) while idle (`any_in_chase() == false`)
        //    MUST STILL change `render_signature` so stale `посл. 0:40` clears immediately!
        assert!(alice.publish_chase(false, 0, None));
        let sig_cleared = alice.render_signature(Instant::now(), false);
        assert_ne!(
            sig_cleared, sig_after_end,
            "clearing local last_chase_sec while idle must change render_signature immediately"
        );

        bob.leave();
        alice.leave();
    });
}

#[test]
fn astra_findings_12_and_13_stale_roster_local_chase_and_remote_45s_timeout() {
    let mk = |peer_id: &str, nick: &str, in_chase: bool, chase_elapsed_ms: u64, last_chase_sec: Option<f64>| {
        SwfMemberWire {
            peer_id: peer_id.to_string(),
            nick: nick.to_string(),
            is_host: peer_id == "me",
            in_chase,
            chase_elapsed_ms,
            last_chase_sec,
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        }
    };

    let t0 = Instant::now();
    let mut st = SwfManagerState::disconnected();
    st.peer_id = "me".to_string();
    let _ = st.mark_connected();
    st.set_members_from_welcome_at(
        vec![mk("me", "Me", false, 0, None), mk("ally", "Ally", false, 0, None)],
        t0,
    );

    // Finding #12: Local player starts chase, then queues Caps + Chase(false) together.
    // Relay echoes pre-stop Members (`me.in_chase = true`) back to sender while excluding sender
    // from the Chase(false) broadcast. Client MUST preserve locally authoritative stopped state!
    st.apply_member_chase_at("me", true, 0, None, t0 + Duration::from_secs(1));
    let t_stop = t0 + Duration::from_secs(15);
    st.apply_member_chase_at("me", false, 0, Some(14.0), t_stop);
    st.set_members_from_wire_at(
        vec![
            mk("me", "Me", true, 14_000, None),
            mk("ally", "Ally", false, 0, None),
        ],
        t_stop + Duration::from_millis(50),
    );
    let me = st.members.iter().find(|m| m.peer_id == "me").unwrap();
    assert!(
        !me.in_chase && !me.is_active_chase(t_stop + Duration::from_secs(1)),
        "stale pre-stop Members roster must NEVER resurrect a stopped local chase"
    );
    assert_eq!(me.last_chase_sec, Some(14.0));

    // Fresh reconnect (`Welcome`) MUST explicitly reset the local override!
    let t_reconn = t0 + Duration::from_secs(20);
    let _ = st.mark_connected();
    st.set_members_from_welcome_at(
        vec![mk("me", "Me", false, 0, None), mk("ally", "Ally", false, 0, None)],
        t_reconn,
    );
    let me_reconn = st.members.iter().find(|m| m.peer_id == "me").unwrap();
    assert!(!me_reconn.in_chase && me_reconn.last_chase_sec.is_none());

    // Finding #13: Remote peer starts chase at t_start, then stops sending heartbeats.
    // Another member toggles caps at +44s -> server sends Members with extrapolated elapsed=44_000.
    // Client MUST preserve real chase-message freshness (`t_start`) so timeout STILL fires at 45s!
    let t_start = t0 + Duration::from_secs(30);
    st.apply_member_chase_at("ally", true, 0, None, t_start);
    let t_44 = t_start + Duration::from_secs(44);
    st.set_members_from_wire_at(
        vec![
            mk("me", "Me", false, 0, None),
            mk("ally", "Ally", true, 44_000, None),
        ],
        t_44,
    );
    let ally = st.members.iter().find(|m| m.peer_id == "ally").unwrap();
    assert_eq!(
        ally.chase_updated_at, t_start,
        "extrapolated Members roster snapshot must NOT refresh remote chase_updated_at"
    );
    assert!(
        (ally.live_chase_sec(t_44) - 44.0).abs() < 0.05,
        "preserved chase_elapsed_ms + chase_updated_at must display accurate 44.0s without jump"
    );
    assert!(ally.is_active_chase(t_44));
    assert!(
        !ally.is_active_chase(t_start + Duration::from_secs(46)),
        "remote chase without heartbeats MUST still expire past 45s despite +44s roster update"
    );

    // Round 2 #13: Even a DELAYED roster generated at +44s and delivered at +47s (3s lag,
    // behind prev_live_ms by >2s) must NEVER reset chase_updated_at or resurrect an expired chase!
    let t_47 = t_start + Duration::from_secs(47);
    st.set_members_from_wire_at(
        vec![
            mk("me", "Me", false, 0, None),
            mk("ally", "Ally", true, 44_000, None),
        ],
        t_47,
    );
    let ally_delayed = st.members.iter().find(|m| m.peer_id == "ally").unwrap();
    assert_eq!(
        ally_delayed.chase_updated_at, t_start,
        "delayed +44s roster arriving at +47s must NOT refresh chase_updated_at"
    );
    assert!(
        !ally_delayed.is_active_chase(t_47),
        "delayed roster arriving after 45s must NOT resurrect an expired remote chase"
    );

    // A genuine new remote `Chase` heartbeat DOES refresh `chase_updated_at` cleanly!
    let t_hb = t_start + Duration::from_secs(15);
    st.apply_member_chase_at("ally", true, 15_000, None, t_hb);
    let ally_hb = st.members.iter().find(|m| m.peer_id == "ally").unwrap();
    assert_eq!(ally_hb.chase_updated_at, t_hb);
    assert!(ally_hb.is_active_chase(t_start + Duration::from_secs(46)));
    assert!(!ally_hb.is_active_chase(t_hb + REMOTE_CHASE_STALE + Duration::from_secs(1)));

    // Round 2 NEW P1: Direct Host receiving real guest `Chase` heartbeats over live TCP MUST
    // refresh the guest's `chase_updated_at` on the host's own SwfManagerState so a >45s guest
    // chase never expires while heartbeats keep arriving!
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let mut host = SwfManager::new();
    let _ = host
        .start_direct_host("127.0.0.1", "127.0.0.1", port, "Host".into(), Some("HB4501".into()))
        .expect("start direct host");
    let mut guest = SwfManager::new();
    guest.join_direct("127.0.0.1".into(), port, "HB4501".into(), "Guest".into());
    assert!(wait_until(Duration::from_secs(3), || {
        host.snapshot().members.len() == 2 && guest.is_connected()
    }));
    guest.publish_chase(true, 1_000, None);
    assert!(wait_until(Duration::from_secs(2), || {
        host.snapshot()
            .members
            .iter()
            .any(|m| !m.is_local && m.in_chase)
    }));
    let t_host_first = host
        .snapshot()
        .members
        .iter()
        .find(|m| !m.is_local)
        .unwrap()
        .chase_updated_at;
    thread::sleep(Duration::from_millis(40));
    guest.publish_chase(true, 11_000, None);
    assert!(
        wait_until(Duration::from_secs(2), || {
            host.snapshot()
                .members
                .iter()
                .find(|m| !m.is_local)
                .is_some_and(|m| m.chase_updated_at > t_host_first && m.chase_elapsed_ms >= 11_000)
        }),
        "Direct Host MUST refresh guest chase_updated_at on real guest Chase heartbeats"
    );
    guest.shutdown_graceful(Duration::from_millis(200));
    host.shutdown_graceful(Duration::from_millis(200));
}
