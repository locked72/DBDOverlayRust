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
    assert_ne!(room_topic_id("K7M9P2"), room_topic_id("OTHER1"));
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
    });
    host.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Ruin".into(), "Undying".into()],
        sent_ms: 1001,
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
            },
        ],
        tx_count: 1,
        rx_count: 2,
    };

    for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
        for lang in [UiLang::Ru, UiLang::En] {
            cfg.ui_theme = theme;
            cfg.ui_lang = lang;
            cfg.swf_party_only_in_chase = true;
            cfg.chase_timer.enabled = true;
            let pm = render_swf_party_overlay(&cfg, &snap, Instant::now(), false)
                .expect("overlay renders when teammate is in chase");
            assert!(pm.width() >= 170 && pm.height() >= 48);

            // Bug #10: When only local player is in chase & Pablo is enabled, don't duplicate Pablo!
            let mut local_only = snap.clone();
            local_only.members[0].in_chase = true;
            local_only.members[1].in_chase = false;
            assert!(
                render_swf_party_overlay(&cfg, &local_only, Instant::now(), false).is_none(),
                "local-only chase must stay hidden when Pablo timer is active"
            );
            // If Pablo is disabled and there are teammates in the room, local chase renders.
            cfg.chase_timer.enabled = false;
            assert!(
                render_swf_party_overlay(&cfg, &local_only, Instant::now(), false).is_some(),
                "local chase renders in multi-member party when Pablo is disabled"
            );
            // Solo room (only 1 member) never flashes a solo-self chase bar.
            let mut solo = local_only.clone();
            solo.members.truncate(1);
            assert!(
                render_swf_party_overlay(&cfg, &solo, Instant::now(), false).is_none(),
                "solo room must not render local-only chase pill"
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
    });
    host.publish_hex(SwfHexWire {
        active: true,
        names: vec!["Ruin".into()],
        sent_ms: 1001,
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

    // 4. `any_visible_chase_for_overlay` matches renderer when `only_in_chase = false` & `pablo_enabled = true`,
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
            mgr.any_visible_chase_for_overlay(false, true),
            "when only_in_chase=false, local chase MUST tick even when Pablo is enabled"
        );
        assert!(
            !mgr.any_visible_chase_for_overlay(true, true),
            "when only_in_chase=true and Pablo is enabled, solo local chase stays suppressed"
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
            },
            want_reply: true,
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
