use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{Config, UiLang, UiTheme};

use super::codec::{base64_decode, base64_encode, sha1, ws_accept_key};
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
}

#[test]
fn invite_parser_handles_relay_codes_and_direct_formats() {
    assert_eq!(
        parse_invite("k7m9p2").unwrap(),
        InviteTarget::RelayCode("K7M9P2".into())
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
                    },
                    SwfMemberWire {
                        peer_id: "remote01".into(),
                        nick: "Friend".into(),
                        is_host: false,
                        in_chase: true,
                        chase_elapsed_ms: 9_000,
                        last_chase_sec: None,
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
            let pm = render_swf_party_overlay(&cfg, &snap, Instant::now(), false)
                .expect("overlay renders when teammate is in chase");
            assert!(pm.width() >= 170 && pm.height() >= 48);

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
