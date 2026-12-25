use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::sync_util::MutexExt;

use super::codec::{
    connect_tcp_any, now_epoch_ms, sanitize_nick, SwfHexWire, SwfMemberWire, SwfRoomSnapshotWire,
    SwfWireMsg, MAX_SWF_PEERS, MAX_WIRE_FRAME_BYTES, SWF_PROTOCOL_VERSION,
};
use super::{SwfConnState, SwfInboundEvent, SwfManagerState, SwfOutboundCmd};

fn write_ndjson_line(stream: &mut TcpStream, msg: &SwfWireMsg) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

/// Reads one newline-delimited JSON line into a caller-owned persistent buffer `line_buf`,
/// preserving partial bytes across `TimedOut`/`WouldBlock` errors so split TCP frames never drop!
pub(super) fn read_ndjson_line(
    reader: &mut BufReader<TcpStream>,
    line_buf: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            if line_buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if line_buf.len() + take > MAX_WIRE_FRAME_BYTES {
                line_buf.clear();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "SWF message exceeds max frame size",
                ));
            }
            line_buf.extend_from_slice(&available[..pos]);
            reader.consume(take);
            break;
        }
        let len = available.len();
        if line_buf.len() + len > MAX_WIRE_FRAME_BYTES {
            line_buf.clear();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "SWF message exceeds max frame size",
            ));
        }
        line_buf.extend_from_slice(available);
        reader.consume(len);
    }
    let mut raw = std::mem::take(line_buf);
    if raw.last() == Some(&b'\r') {
        raw.pop();
    }
    String::from_utf8(raw)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

struct DirectClientSlot {
    conn_id: u64,
    member: SwfMemberWire,
    chase_updated_at: Instant,
    tx: mpsc::SyncSender<SwfWireMsg>,
}

struct DirectHostHub {
    room_code: String,
    next_conn_id: u64,
    host_member: SwfMemberWire,
    host_chase_updated_at: Instant,
    clients: Vec<DirectClientSlot>,
    snapshot: SwfRoomSnapshotWire,
    peer_hexes: Vec<(String, Vec<String>)>,
}

impl DirectHostHub {
    fn live_member(member: &SwfMemberWire, chase_updated_at: Instant) -> SwfMemberWire {
        let mut out = member.clone();
        if out.in_chase {
            out.chase_elapsed_ms = out
                .chase_elapsed_ms
                .saturating_add(chase_updated_at.elapsed().as_millis() as u64);
        }
        out
    }

    fn members_wire(&self) -> Vec<SwfMemberWire> {
        let mut out = Vec::with_capacity(1 + self.clients.len());
        out.push(Self::live_member(&self.host_member, self.host_chase_updated_at));
        for c in &self.clients {
            out.push(Self::live_member(&c.member, c.chase_updated_at));
        }
        out
    }

    fn broadcast_except(&mut self, exclude_peer: Option<&str>, msg: &SwfWireMsg) {
        // The connection's reader owns removal, including roster and Hex cleanup.
        for c in &self.clients {
            if exclude_peer != Some(c.member.peer_id.as_str()) {
                let _ = c.tx.try_send(msg.clone());
            }
        }
    }

    fn clear_snapshot(&mut self) {
        self.snapshot = SwfRoomSnapshotWire::default();
        self.peer_hexes.clear();
    }

    fn update_snapshot(&mut self, msg: &SwfWireMsg) {
        match msg {
            SwfWireMsg::Map { data, .. } => self.snapshot.map = Some(data.clone()),
            SwfWireMsg::Hex { peer_id, data } => {
                self.snapshot.hex = super::update_peer_hex_snapshot(
                    &mut self.peer_hexes,
                    peer_id,
                    data.active,
                    &data.names,
                    data.sent_ms,
                );
            }
            SwfWireMsg::Perks { data, .. } => self.snapshot.perks = Some(data.clone()),
            SwfWireMsg::ClearSnapshot { .. } => self.clear_snapshot(),
            SwfWireMsg::Chase {
                peer_id,
                in_chase,
                elapsed_ms,
                last_sec,
            } => {
                let now = Instant::now();
                if self.host_member.peer_id == *peer_id {
                    self.host_member.in_chase = *in_chase;
                    self.host_member.chase_elapsed_ms = *elapsed_ms;
                    self.host_chase_updated_at = now;
                    if !*in_chase || last_sec.is_some() {
                        self.host_member.last_chase_sec = *last_sec;
                    }
                } else if let Some(c) = self.clients.iter_mut().find(|c| c.member.peer_id == *peer_id) {
                    c.member.in_chase = *in_chase;
                    c.member.chase_elapsed_ms = *elapsed_ms;
                    c.chase_updated_at = now;
                    if !*in_chase || last_sec.is_some() {
                        c.member.last_chase_sec = *last_sec;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Starts a lightweight built-in Direct TCP host (0 external infrastructure, works over
/// Radmin VPN / Tailscale / ZeroTier / LAN / port-forward). Returns the actually bound port.
    pub(super) fn spawn_direct_host(
        bind_host: &str,
        port: u16,
        room_code: String,
        host_peer_id: String,
        host_nick: String,
        init_caps: (bool, bool),
        stop: Arc<AtomicBool>,
        out_rx: mpsc::Receiver<SwfOutboundCmd>,
        state: Arc<Mutex<SwfManagerState>>,
    ) -> Result<(u16, thread::JoinHandle<()>), String> {
    let listener = TcpListener::bind((bind_host, port))
        .map_err(|e| format!("Не удалось открыть порт {port}: {e}"))?;
    let bound_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Ошибка nonblocking сокета: {e}"))?;

    let host_member = SwfMemberWire {
        peer_id: host_peer_id,
        nick: sanitize_nick(&host_nick),
        is_host: true,
        in_chase: false,
        chase_elapsed_ms: 0,
        last_chase_sec: None,
        can_scan_map: init_caps.0,
        can_scan_hex: init_caps.1,
    };
    let hub = Arc::new(Mutex::new(DirectHostHub {
        room_code,
        next_conn_id: 0,
        host_member: host_member.clone(),
        host_chase_updated_at: Instant::now(),
        clients: Vec::new(),
        snapshot: SwfRoomSnapshotWire::default(),
        peer_hexes: Vec::new(),
    }));

    {
        let mut st = state.lock_or_recover();
        st.state = SwfConnState::Connected;
        st.host_port = bound_port;
        st.rtt_ms = Some(0);
        st.error = None;
        st.set_members_from_wire(vec![host_member]);
    }
    crate::ui::notify_ui_repaint_if_visible();

    // Host outbound fan-out thread (blocks cleanly on channel recv; wakes immediately on stop).
    {
        let hub_out = Arc::clone(&hub);
        let state_out = Arc::clone(&state);
        let stop_out = Arc::clone(&stop);
        thread::spawn(move || {
            crate::set_background_thread_priority(false);
            while !stop_out.load(Ordering::Acquire) {
                match out_rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(SwfOutboundCmd::ClearSnapshot) => {
                        hub_out.lock_or_recover().clear_snapshot();
                    }
                    Ok(SwfOutboundCmd::UpdateCaps {
                        can_scan_map,
                        can_scan_hex,
                    }) => {
                        let members = {
                            let mut h = hub_out.lock_or_recover();
                            h.host_member.can_scan_map = can_scan_map;
                            h.host_member.can_scan_hex = can_scan_hex;
                            let m = h.members_wire();
                            h.broadcast_except(None, &SwfWireMsg::Members { members: m.clone() });
                            m
                        };
                        if !stop_out.load(Ordering::Acquire) {
                            state_out.lock_or_recover().set_members_from_wire(members);
                        }
                    }
                    Ok(SwfOutboundCmd::Send(msg)) => {
                        let mut h = hub_out.lock_or_recover();
                        h.update_snapshot(&msg);
                        let members = matches!(*msg, SwfWireMsg::Chase { .. }).then(|| h.members_wire());
                        h.broadcast_except(None, &msg);
                        drop(h);
                        if !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            st.tx_count = st.tx_count.saturating_add(1);
                            if let Some(m) = members {
                                st.set_members_from_wire(m);
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
    }

    // Main non-blocking accept loop.
    let accept_handle = thread::spawn(move || {
        crate::set_background_thread_priority(false);
        while !stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _peer_addr)) => {
                    let hub_c = Arc::clone(&hub);
                    let state_c = Arc::clone(&state);
                    let stop_c = Arc::clone(&stop);
                    thread::spawn(move || {
                        crate::set_background_thread_priority(false);
                        handle_direct_host_client(stream, hub_c, state_c, stop_c);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
        // Dropping hub drops all client writer senders, closing client connections cleanly.
        hub.lock_or_recover().clients.clear();
    });

    Ok((bound_port, accept_handle))
}

fn handle_direct_host_client(
    stream: TcpStream,
    hub: Arc<Mutex<DirectHostHub>>,
    state: Arc<Mutex<SwfManagerState>>,
    stop: Arc<AtomicBool>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let Ok(mut writer_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line_buf = Vec::with_capacity(256);

    // 1. Expect Join handshake within 4 seconds.
    let first_line = match read_ndjson_line(&mut reader, &mut line_buf) {
        Ok(Some(line)) => line,
        _ => return,
    };
    let join_msg: SwfWireMsg = match serde_json::from_str(&first_line) {
        Ok(m) => m,
        Err(_) => {
            let _ = write_ndjson_line(
                &mut writer_stream,
                &SwfWireMsg::Error {
                    code: "bad_request".into(),
                    message: "Неверный формат рукопожатия SWF".into(),
                },
            );
            return;
        }
    };
    let (req_room, peer_id, nick, proto, can_scan_map, can_scan_hex) = match join_msg {
        SwfWireMsg::Join {
            room,
            peer_id,
            nick,
            protocol,
            can_scan_map,
            can_scan_hex,
        } => (
            room,
            peer_id,
            sanitize_nick(&nick),
            protocol,
            can_scan_map,
            can_scan_hex,
        ),
        _ => return,
    };
    if proto != SWF_PROTOCOL_VERSION {
        let _ = write_ndjson_line(
            &mut writer_stream,
            &SwfWireMsg::Error {
                code: "version_mismatch".into(),
                message: "Несовместимая версия протокола SWF — обновите оверлей".into(),
            },
        );
        return;
    }

    let (client_tx, client_rx) = mpsc::sync_channel::<SwfWireMsg>(64);
    let (conn_id, welcome, updated_members, cleared_stale_hex) = {
        let mut h = hub.lock_or_recover();
        if !h.room_code.eq_ignore_ascii_case(req_room.trim()) {
            drop(h);
            let _ = write_ndjson_line(
                &mut writer_stream,
                &SwfWireMsg::Error {
                    code: "wrong_code".into(),
                    message: "Неверный код комнаты".into(),
                },
            );
            return;
        }
        // Replace stale connection with same peer_id (reconnect) or enforce 4-player cap.
        // If that reconnecting peer held a Hex before dropping, clear its stale slot so a Hex
        // cleansed while offline never stays stuck (if still active, client re-publishes immediately).
        let had_stale = h.clients.iter().any(|c| c.member.peer_id == peer_id);
        h.clients.retain(|c| c.member.peer_id != peer_id);
        let cleared_stale_hex = if had_stale && h.peer_hexes.iter().any(|(id, _)| id == &peer_id) {
            let sent_ms = now_epoch_ms();
            h.snapshot.hex = super::remove_peer_hex_snapshot(&mut h.peer_hexes, &peer_id, sent_ms);
            h.broadcast_except(
                Some(&peer_id),
                &SwfWireMsg::Hex {
                    peer_id: peer_id.clone(),
                    data: SwfHexWire {
                        active: false,
                        names: Vec::new(),
                        sent_ms,
                    },
                },
            );
            true
        } else {
            false
        };
        if 1 + h.clients.len() >= MAX_SWF_PEERS {
            drop(h);
            let _ = write_ndjson_line(
                &mut writer_stream,
                &SwfWireMsg::Error {
                    code: "room_full".into(),
                    message: "Комната заполнена (максимум 4 игрока)".into(),
                },
            );
            return;
        }
        h.next_conn_id = h.next_conn_id.wrapping_add(1);
        let conn_id = h.next_conn_id;
        let member = SwfMemberWire {
            peer_id: peer_id.clone(),
            nick: nick.clone(),
            is_host: false,
            in_chase: false,
            chase_elapsed_ms: 0,
            last_chase_sec: None,
            can_scan_map,
            can_scan_hex,
        };
        h.clients.push(DirectClientSlot {
            conn_id,
            member,
            chase_updated_at: Instant::now(),
            tx: client_tx.clone(),
        });
        let members = h.members_wire();
        let welcome = SwfWireMsg::Welcome {
            room: h.room_code.clone(),
            members: members.clone(),
            snapshot: SwfRoomSnapshotWire {
                hex_by_peer: h.peer_hexes.clone(),
                ..h.snapshot.clone()
            },
        };
        h.broadcast_except(
            Some(&peer_id),
            &SwfWireMsg::Members {
                members: members.clone(),
            },
        );
        (conn_id, welcome, members, cleared_stale_hex)
    };

    if write_ndjson_line(&mut writer_stream, &welcome).is_err() {
        remove_direct_host_client(&hub, &state, conn_id);
        return;
    }
    {
        let mut st = state.lock_or_recover();
        st.set_members_from_wire(updated_members);
        if cleared_stale_hex {
            st.inbound.push(SwfInboundEvent::Hex {
                from_peer_id: peer_id.clone(),
                from_nick: nick.clone(),
                data: SwfHexWire {
                    active: false,
                    names: Vec::new(),
                    sent_ms: now_epoch_ms(),
                },
                from_snapshot: false,
            });
        }
        st.inbound.push(SwfInboundEvent::MembersChanged);
    }
    crate::ui::notify_ui_repaint_if_visible();

    // Dedicated writer thread for this client so slow sockets never stall other peers!
    let stop_w = Arc::clone(&stop);
    let writer_handle = thread::spawn(move || {
        crate::set_background_thread_priority(false);
        while !stop_w.load(Ordering::Acquire) {
            match client_rx.recv_timeout(Duration::from_millis(150)) {
                Ok(msg) => {
                    if write_ndjson_line(&mut writer_stream, &msg).is_err() {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = writer_stream.shutdown(std::net::Shutdown::Both);
    });

    // Reader loop with short timeout so stop flag terminates cleanly.
    let _ = reader.get_ref().set_read_timeout(Some(Duration::from_millis(200)));
    let mut last_seen = Instant::now();
    while !stop.load(Ordering::Acquire) {
        match read_ndjson_line(&mut reader, &mut line_buf) {
            Ok(Some(line)) => {
                last_seen = Instant::now();
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<SwfWireMsg>(&line) else {
                    continue;
                };
                match msg {
                    SwfWireMsg::Ping { ts_ms } => {
                        let _ = client_tx.try_send(SwfWireMsg::Pong { ts_ms });
                    }
                    SwfWireMsg::Map { mut data, .. } => {
                        if data.sent_ms == 0 {
                            data.sent_ms = now_epoch_ms();
                        }
                        let wire = SwfWireMsg::Map {
                            peer_id: peer_id.clone(),
                            data: data.clone(),
                        };
                        {
                            let mut h = hub.lock_or_recover();
                            h.update_snapshot(&wire);
                            h.broadcast_except(Some(&peer_id), &wire);
                        }
                        let mut st = state.lock_or_recover();
                        st.rx_count = st.rx_count.saturating_add(1);
                        st.inbound.push(SwfInboundEvent::Map {
                            from_nick: nick.clone(),
                            data,
                            from_snapshot: false,
                        });
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::Hex { mut data, .. } => {
                        if data.sent_ms == 0 {
                            data.sent_ms = now_epoch_ms();
                        }
                        let wire = SwfWireMsg::Hex {
                            peer_id: peer_id.clone(),
                            data: data.clone(),
                        };
                        {
                            let mut h = hub.lock_or_recover();
                            h.update_snapshot(&wire);
                            h.broadcast_except(Some(&peer_id), &wire);
                        }
                        let mut st = state.lock_or_recover();
                        st.rx_count = st.rx_count.saturating_add(1);
                        st.inbound.push(SwfInboundEvent::Hex {
                            from_peer_id: peer_id.clone(),
                            from_nick: nick.clone(),
                            data,
                            from_snapshot: false,
                        });
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::Perks { mut data, .. } => {
                        if data.sent_ms == 0 {
                            data.sent_ms = now_epoch_ms();
                        }
                        if data.rows.len() > 4 {
                            data.rows.truncate(4);
                        }
                        let wire = SwfWireMsg::Perks {
                            peer_id: peer_id.clone(),
                            data: data.clone(),
                        };
                        {
                            let mut h = hub.lock_or_recover();
                            h.update_snapshot(&wire);
                            h.broadcast_except(Some(&peer_id), &wire);
                        }
                        let mut st = state.lock_or_recover();
                        st.rx_count = st.rx_count.saturating_add(1);
                        st.inbound.push(SwfInboundEvent::Perks {
                            from_nick: nick.clone(),
                            data,
                            from_snapshot: false,
                        });
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::Chase {
                        in_chase,
                        elapsed_ms,
                        last_sec,
                        ..
                    } => {
                        let wire = SwfWireMsg::Chase {
                            peer_id: peer_id.clone(),
                            in_chase,
                            elapsed_ms,
                            last_sec,
                        };
                        let members = {
                            let mut h = hub.lock_or_recover();
                            h.update_snapshot(&wire);
                            h.broadcast_except(Some(&peer_id), &wire);
                            h.members_wire()
                        };
                        let mut st = state.lock_or_recover();
                        st.rx_count = st.rx_count.saturating_add(1);
                        st.set_members_from_wire(members);
                        st.inbound.push(SwfInboundEvent::MembersChanged);
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::Caps {
                        can_scan_map,
                        can_scan_hex,
                        ..
                    } => {
                        let members = {
                            let mut h = hub.lock_or_recover();
                            if let Some(c) =
                                h.clients.iter_mut().find(|c| c.conn_id == conn_id)
                            {
                                c.member.can_scan_map = can_scan_map;
                                c.member.can_scan_hex = can_scan_hex;
                            }
                            let m = h.members_wire();
                            h.broadcast_except(None, &SwfWireMsg::Members { members: m.clone() });
                            m
                        };
                        let mut st = state.lock_or_recover();
                        st.set_members_from_wire(members);
                        st.inbound.push(SwfInboundEvent::MembersChanged);
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::ClearSnapshot { .. } => {
                        hub.lock_or_recover().clear_snapshot();
                    }
                    _ => {}
                }
            }
            Ok(None) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                if last_seen.elapsed() > Duration::from_secs(35) {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // The hub owns another sender. Remove it before waiting on recv_timeout,
    // and interrupt a possible socket write without holding the hub lock.
    remove_direct_host_client(&hub, &state, conn_id);
    let _ = reader.get_ref().shutdown(std::net::Shutdown::Both);
    drop(client_tx);
    let _ = writer_handle.join();
}

fn remove_direct_host_client(
    hub: &Arc<Mutex<DirectHostHub>>,
    state: &Arc<Mutex<SwfManagerState>>,
    conn_id: u64,
) {
    let members = {
        let mut h = hub.lock_or_recover();
        let departed_id = h
            .clients
            .iter()
            .find(|c| c.conn_id == conn_id)
            .map(|c| c.member.peer_id.clone());
        let before = h.clients.len();
        h.clients.retain(|c| c.conn_id != conn_id);
        if h.clients.len() == before {
            return;
        }
        if let Some(pid) = departed_id {
            h.snapshot.hex = super::remove_peer_hex_snapshot(&mut h.peer_hexes, &pid, now_epoch_ms());
        }
        let m = h.members_wire();
        h.broadcast_except(None, &SwfWireMsg::Members { members: m.clone() });
        m
    };
    let mut st = state.lock_or_recover();
    st.set_members_from_wire(members);
    st.inbound.push(SwfInboundEvent::MembersChanged);
    crate::ui::notify_ui_repaint_if_visible();
}

/// Runs Direct TCP client worker with keepalive Ping/Pong RTT tracking and clean auto-reconnect.
pub(super) fn spawn_direct_client(
    host: String,
    port: u16,
    room_code: String,
    peer_id: String,
    nick: String,
    initial_caps: (bool, bool),
    stop: Arc<AtomicBool>,
    out_rx: mpsc::Receiver<SwfOutboundCmd>,
    state: Arc<Mutex<SwfManagerState>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        crate::set_background_thread_priority(false);
        let (mut can_scan_map, mut can_scan_hex) = initial_caps;
        let mut backoff_ms = 1000u64;
        while !stop.load(Ordering::Acquire) {
            let stream = match connect_tcp_any(&host, port, Duration::from_secs(4)) {
                Ok(s) => s,
                Err(e) => {
                    let mut st = state.lock_or_recover();
                    st.state = SwfConnState::Reconnecting;
                    st.error = Some(format!("Нет связи с {host}:{port} ({e})"));
                    drop(st);
                    crate::ui::notify_ui_repaint_if_visible();
                    sleep_stoppable(&stop, backoff_ms);
                    backoff_ms = (backoff_ms * 2).min(5000);
                    continue;
                }
            };
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(80)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
            let Ok(mut writer) = stream.try_clone() else {
                sleep_stoppable(&stop, backoff_ms);
                continue;
            };
            let mut reader = BufReader::new(stream);
            let mut line_buf = Vec::with_capacity(256);

            let join = SwfWireMsg::Join {
                room: room_code.clone(),
                peer_id: peer_id.clone(),
                nick: sanitize_nick(&nick),
                protocol: SWF_PROTOCOL_VERSION,
                can_scan_map,
                can_scan_hex,
            };
            if write_ndjson_line(&mut writer, &join).is_err() {
                sleep_stoppable(&stop, backoff_ms);
                backoff_ms = (backoff_ms * 2).min(5000);
                continue;
            }

            let connected_at = Instant::now();
            let mut welcomed = false;
            let mut fatal_err = false;
            let mut last_ping = Instant::now();
            let mut last_pong = Instant::now();
            let mut last_ping_sent: Option<(u64, Instant)> = None;

            while !stop.load(Ordering::Acquire) {
                // Drain outbound publishes immediately.
                let mut send_failed = false;
                while let Ok(cmd) = out_rx.try_recv() {
                    match cmd {
                        SwfOutboundCmd::Send(msg) => {
                            if write_ndjson_line(&mut writer, &msg).is_err() {
                                send_failed = true;
                                break;
                            }
                            let mut st = state.lock_or_recover();
                            st.tx_count = st.tx_count.saturating_add(1);
                        }
                        SwfOutboundCmd::UpdateCaps {
                            can_scan_map: m,
                            can_scan_hex: h,
                        } => {
                            can_scan_map = m;
                            can_scan_hex = h;
                            if write_ndjson_line(
                                &mut writer,
                                &SwfWireMsg::Caps {
                                    peer_id: peer_id.clone(),
                                    can_scan_map,
                                    can_scan_hex,
                                },
                            )
                            .is_err()
                            {
                                send_failed = true;
                                break;
                            }
                        }
                        SwfOutboundCmd::ClearSnapshot => {}
                    }
                }
                if send_failed {
                    break;
                }

                if !welcomed && connected_at.elapsed() >= Duration::from_secs(6) {
                    break;
                }

                // 10s keepalive Ping + RTT measurement.
                if welcomed && last_ping.elapsed() >= Duration::from_secs(10) {
                    let ts = now_epoch_ms();
                    if write_ndjson_line(&mut writer, &SwfWireMsg::Ping { ts_ms: ts }).is_err() {
                        break;
                    }
                    last_ping = Instant::now();
                    last_ping_sent = Some((ts, Instant::now()));
                }
                if welcomed && last_pong.elapsed() >= Duration::from_secs(32) {
                    break;
                }

                match read_ndjson_line(&mut reader, &mut line_buf) {
                    Ok(Some(line)) => {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let Ok(msg) = serde_json::from_str::<SwfWireMsg>(&line) else {
                            continue;
                        };
                        last_pong = Instant::now();
                        match msg {
                            SwfWireMsg::Welcome {
                                members, snapshot, ..
                            } => {
                                welcomed = true;
                                backoff_ms = 1000;
                                let mut st = state.lock_or_recover();
                                st.state = SwfConnState::Connected;
                                st.error = None;
                                st.set_members_from_wire(members);
                                st.push_welcome_snapshot(snapshot);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                                // Measure initial RTT right after Welcome.
                                let ts = now_epoch_ms();
                                if write_ndjson_line(&mut writer, &SwfWireMsg::Ping { ts_ms: ts }).is_ok() {
                                    last_ping = Instant::now();
                                    last_ping_sent = Some((ts, Instant::now()));
                                }
                            }
                            SwfWireMsg::Members { members } => {
                                let mut st = state.lock_or_recover();
                                st.set_members_from_wire(members);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::Map { peer_id: from, data } => {
                                if from != peer_id {
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    let from_nick = st.nick_for(&from);
                                    st.inbound.push(SwfInboundEvent::Map {
                                        from_nick,
                                        data,
                                        from_snapshot: false,
                                    });
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::Hex { peer_id: from, data } => {
                                if from != peer_id {
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    let from_nick = st.nick_for(&from);
                                    st.inbound.push(SwfInboundEvent::Hex {
                                        from_peer_id: from,
                                        from_nick,
                                        data,
                                        from_snapshot: false,
                                    });
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::Perks { peer_id: from, data } => {
                                if from != peer_id {
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    let from_nick = st.nick_for(&from);
                                    st.inbound.push(SwfInboundEvent::Perks {
                                        from_nick,
                                        data,
                                        from_snapshot: false,
                                    });
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::Chase {
                                peer_id: from,
                                in_chase,
                                elapsed_ms,
                                last_sec,
                            } => {
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.apply_member_chase(&from, in_chase, elapsed_ms, last_sec);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::Ping { ts_ms } => {
                                let _ = write_ndjson_line(&mut writer, &SwfWireMsg::Pong { ts_ms });
                            }
                            SwfWireMsg::Pong { ts_ms } => {
                                if let Some((sent_ts, sent_at)) = last_ping_sent {
                                    if sent_ts == ts_ms {
                                        let rtt = sent_at.elapsed().as_millis().min(9999) as u32;
                                        state.lock_or_recover().rtt_ms = Some(rtt);
                                        crate::ui::notify_ui_repaint_if_visible();
                                    }
                                }
                            }
                            SwfWireMsg::Error { code, message } => {
                                let mut st = state.lock_or_recover();
                                st.state = SwfConnState::Error;
                                st.error = Some(message);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                                if matches!(
                                    code.as_str(),
                                    "wrong_code" | "room_full" | "version_mismatch"
                                ) {
                                    fatal_err = true;
                                }
                                break;
                            }
                            SwfWireMsg::Join { .. }
                            | SwfWireMsg::SyncReq { .. }
                            | SwfWireMsg::Hello { .. }
                            | SwfWireMsg::Leave { .. }
                            | SwfWireMsg::Snapshot { .. }
                            | SwfWireMsg::ClearSnapshot { .. }
                            | SwfWireMsg::Caps { .. } => {}
                        }
                    }
                    Ok(None) => break,
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) => {}
                    Err(_) => break,
                }
            }

            let _ = writer.shutdown(std::net::Shutdown::Both);
            if fatal_err || stop.load(Ordering::Acquire) {
                break;
            }
            {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.rtt_ms = None;
                st.error = Some("Соединение потеряно — переподключение…".into());
            }
            crate::ui::notify_ui_repaint_if_visible();
            sleep_stoppable(&stop, backoff_ms);
            backoff_ms = (backoff_ms * 2).min(5000);
        }
    })
}

pub(super) fn sleep_stoppable(stop: &AtomicBool, total_ms: u64) {
    let mut rem = total_ms;
    while rem > 0 && !stop.load(Ordering::Acquire) {
        let step = rem.min(80);
        thread::sleep(Duration::from_millis(step));
        rem -= step;
    }
}
