use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use native_tls::{TlsConnector, TlsStream};

use crate::sync_util::MutexExt;

use super::codec::{
    connect_tcp_any, now_epoch_ms, open_room_payload_with_nonce, room_cipher_key, room_topic_id,
    sanitize_nick, seal_room_payload, SwfHexWire, SwfMemberWire, SwfRoomSnapshotWire, SwfWireMsg,
    MAX_SWF_PEERS, MAX_WIRE_FRAME_BYTES,
};
use super::direct::sleep_stoppable;
use super::{SwfConnState, SwfInboundEvent, SwfManagerState, SwfOutboundCmd};

/// Built-in zero-config TLS brokers (global, free, CA-signed TLS, verified reachable from RU/EU/US).
/// Standard 6-char codes (`K7M9P2`) route to EMQX; if EMQX is unreachable when creating a room,
/// the host automatically falls back to HiveMQ and prefixes the code `H-K7M9P2` so friends land on
/// the exact same cluster automatically!
pub(super) const CLOUD_BROKER_PRIMARY: (&str, u16) = ("broker.emqx.io", 8883);
pub(super) const CLOUD_BROKER_BACKUP: (&str, u16) = ("broker.hivemq.com", 8883);

const MEMBER_STALE_SECS: u64 = 75;

enum MqttTransport {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl MqttTransport {
    fn set_read_timeout(&self, dur: Option<Duration>) {
        match self {
            Self::Plain(s) => {
                let _ = s.set_read_timeout(dur);
            }
            Self::Tls(s) => {
                let _ = s.get_ref().set_read_timeout(dur);
            }
        }
    }

    fn shutdown(&mut self) {
        match self {
            Self::Plain(s) => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            Self::Tls(s) => {
                let _ = s.shutdown();
                let _ = s.get_ref().shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

impl Read for MqttTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for MqttTransport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

fn push_mqtt_str(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    buf.extend_from_slice(bytes);
}

fn push_mqtt_bytes(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    buf.extend_from_slice(bytes);
}

fn push_varlen(buf: &mut Vec<u8>, mut len: usize) {
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if len == 0 {
            break;
        }
    }
}

pub(super) struct MqttClient {
    io: MqttTransport,
    read_buf: Vec<u8>,
}

#[derive(Debug)]
pub(super) enum MqttPacket {
    ConnAck(u8),
    SubAck(u8),
    PingResp,
    Publish { payload: Vec<u8> },
    Other,
}

impl MqttClient {
    pub(super) fn connect(
        host: &str,
        port: u16,
        use_tls: bool,
        client_id: &str,
        will_topic: &str,
        will_payload: &[u8],
    ) -> Result<Self, String> {
        let tcp = connect_tcp_any(host, port, Duration::from_secs(4))
            .map_err(|e| format!("Нет подключения к {host}:{port} ({e})"))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(4)));

        let io = if use_tls {
            let connector = TlsConnector::new().map_err(|e| format!("TLS ошибка: {e}"))?;
            let tls = connector
                .connect(host, tcp)
                .map_err(|e| format!("TLS рукопожатие с {host}: {e}"))?;
            MqttTransport::Tls(Box::new(tls))
        } else {
            MqttTransport::Plain(tcp)
        };

        let mut client = Self {
            io,
            read_buf: Vec::with_capacity(1024),
        };
        client
            .send_connect(client_id, will_topic, will_payload)
            .map_err(|e| format!("Ошибка MQTT CONNECT: {e}"))?;

        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(4) {
            match client.poll_packet() {
                Ok(Some(MqttPacket::ConnAck(0))) => {
                    client.io.set_read_timeout(Some(Duration::from_millis(60)));
                    return Ok(client);
                }
                Ok(Some(MqttPacket::ConnAck(rc))) => {
                    return Err(format!("Сервер отклонил подключение (код {rc})"));
                }
                Ok(Some(_)) | Ok(None) => {}
                Err(e) => return Err(format!("Ошибка ожидания CONNACK: {e}")),
            }
        }
        Err("Сервер не ответил на подключение".into())
    }

    fn send_connect(
        &mut self,
        client_id: &str,
        will_topic: &str,
        will_payload: &[u8],
    ) -> std::io::Result<()> {
        let mut body = Vec::with_capacity(64 + client_id.len() + will_topic.len() + will_payload.len());
        push_mqtt_str(&mut body, "MQTT");
        body.push(4); // MQTT 3.1.1
        // CleanSession (0x02) | WillFlag (0x04) — non-retained encrypted Leave LWT!
        // Leaves zero retained storage on broker and works on 100% of MQTT servers.
        body.push(0x06);
        body.extend_from_slice(&35u16.to_be_bytes());
        push_mqtt_str(&mut body, client_id);
        push_mqtt_str(&mut body, will_topic);
        push_mqtt_bytes(&mut body, will_payload);

        let mut pkt = Vec::with_capacity(5 + body.len());
        pkt.push(0x10);
        push_varlen(&mut pkt, body.len());
        pkt.extend_from_slice(&body);
        self.io.write_all(&pkt)?;
        self.io.flush()
    }

    pub(super) fn subscribe_and_wait(&mut self, packet_id: u16, filter: &str) -> Result<(), String> {
        let mut body = Vec::with_capacity(5 + filter.len());
        body.extend_from_slice(&packet_id.to_be_bytes());
        push_mqtt_str(&mut body, filter);
        body.push(0); // QoS 0
        let mut pkt = Vec::with_capacity(5 + body.len());
        pkt.push(0x82);
        push_varlen(&mut pkt, body.len());
        pkt.extend_from_slice(&body);
        self.io
            .write_all(&pkt)
            .and_then(|()| self.io.flush())
            .map_err(|e| format!("Ошибка SUBSCRIBE: {e}"))?;

        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(4) {
            match self.poll_packet() {
                Ok(Some(MqttPacket::SubAck(rc))) if rc != 0x80 => return Ok(()),
                Ok(Some(MqttPacket::SubAck(_))) => {
                    return Err("Сервер отклонил подписку на комнату (SUBACK 0x80)".into());
                }
                Ok(Some(_)) | Ok(None) => {}
                Err(e) => return Err(format!("Ошибка ожидания SUBACK: {e}")),
            }
        }
        Err("Сервер не подтвердил подписку на комнату".into())
    }

    pub(super) fn publish(&mut self, topic: &str, payload: &[u8]) -> std::io::Result<()> {
        let mut body = Vec::with_capacity(2 + topic.len() + payload.len());
        push_mqtt_str(&mut body, topic);
        body.extend_from_slice(payload);
        let mut pkt = Vec::with_capacity(5 + body.len());
        pkt.push(0x30); // PUBLISH QoS 0, non-retained
        push_varlen(&mut pkt, body.len());
        pkt.extend_from_slice(&body);
        self.io.write_all(&pkt)?;
        self.io.flush()
    }

    pub(super) fn ping(&mut self) -> std::io::Result<()> {
        self.io.write_all(&[0xC0, 0x00])?;
        self.io.flush()
    }

    pub(super) fn disconnect_clean(&mut self, topic: &str, leave_payload: &[u8]) {
        let _ = self.publish(topic, leave_payload);
        let _ = self.io.write_all(&[0xE0, 0x00]);
        let _ = self.io.flush();
        self.io.shutdown();
    }

    fn fill_more(&mut self) -> std::io::Result<bool> {
        let mut tmp = [0u8; 4096];
        match self.io.read(&mut tmp) {
            Ok(0) => Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "mqtt eof",
            )),
            Ok(n) => {
                self.read_buf.extend_from_slice(&tmp[..n]);
                Ok(true)
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(false)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(true),
            Err(e) => Err(e),
        }
    }

    pub(super) fn poll_packet(&mut self) -> std::io::Result<Option<MqttPacket>> {
        loop {
            if self.read_buf.len() >= 2 {
                let mut mult = 1usize;
                let mut rem_len = 0usize;
                let mut idx = 1usize;
                let mut complete_hdr = false;
                while idx < self.read_buf.len() && idx <= 4 {
                    let b = self.read_buf[idx];
                    rem_len += ((b & 0x7F) as usize) * mult;
                    idx += 1;
                    if (b & 0x80) == 0 {
                        complete_hdr = true;
                        break;
                    }
                    mult *= 128;
                }
                if complete_hdr {
                    if rem_len > MAX_WIRE_FRAME_BYTES + 256 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "mqtt packet exceeds max size",
                        ));
                    }
                    let total = idx + rem_len;
                    if self.read_buf.len() >= total {
                        let first = self.read_buf[0];
                        let ptype = first >> 4;
                        let body = self.read_buf[idx..total].to_vec();
                        self.read_buf.drain(..total);
                        return Ok(Some(decode_mqtt_packet(first, ptype, body)));
                    }
                } else if idx > 4 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "malformed mqtt remaining length",
                    ));
                }
            }
            if !self.fill_more()? {
                return Ok(None);
            }
        }
    }
}

fn decode_mqtt_packet(first: u8, ptype: u8, body: Vec<u8>) -> MqttPacket {
    match ptype {
        2 => MqttPacket::ConnAck(*body.get(1).unwrap_or(&255)),
        9 => MqttPacket::SubAck(*body.get(2).unwrap_or(&0x80)),
        13 => MqttPacket::PingResp,
        3 => {
            if body.len() < 2 {
                return MqttPacket::Other;
            }
            let tlen = u16::from_be_bytes([body[0], body[1]]) as usize;
            let qos = (first >> 1) & 0x03;
            let payload_start = 2 + tlen + if qos > 0 { 2 } else { 0 };
            if payload_start > body.len() {
                return MqttPacket::Other;
            }
            MqttPacket::Publish {
                payload: body[payload_start..].to_vec(),
            }
        }
        _ => MqttPacket::Other,
    }
}

pub(super) fn broker_for_room_code(room_code: &str) -> (&'static str, u16) {
    if room_code.starts_with("H-") {
        CLOUD_BROKER_BACKUP
    } else {
        CLOUD_BROKER_PRIMARY
    }
}

#[derive(Clone)]
pub(super) struct CloudEndpoint {
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) use_tls: bool,
    pub(super) allow_backup_failover: bool,
}

/// Zero-config E2EE Cloud SWF room worker: single exact MQTT topic (no wildcards, no retained
/// state left on broker), encrypted LWT Leave on crash, SUBACK handshake, and 1-RTT peer discovery!
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_cloud_room(
    endpoint: CloudEndpoint,
    room_code: String,
    peer_id: String,
    nick: String,
    is_host: bool,
    init_caps: (bool, bool),
    stop: Arc<AtomicBool>,
    out_rx: mpsc::Receiver<SwfOutboundCmd>,
    state: Arc<Mutex<SwfManagerState>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        crate::set_background_thread_priority(false);
        let mut active_code = room_code;
        let mut active_host = endpoint.host;
        let mut active_port = endpoint.port;
        let use_tls = endpoint.use_tls;
        let mut tried_failover = false;
        let nick_clean = sanitize_nick(&nick);

        let mut local_snapshot = SwfRoomSnapshotWire::default();
        let mut peer_hexes: Vec<(String, Vec<String>)> = Vec::new();
        let mut local_in_chase = false;
        let mut local_chase_ms = 0u64;
        let mut local_chase_updated_at = Instant::now();
        let mut local_last_chase: Option<f64> = None;
        let (mut can_scan_map, mut can_scan_hex) = init_caps;

        let mut backoff_ms = 1000u64;
        while !stop.load(Ordering::Acquire) {
            let topic_id = room_topic_id(&active_code);
            let key = room_cipher_key(&active_code);
            let room_topic = format!("dbd-swf/v1/{topic_id}");
            let client_id = format!("dbdswf-{peer_id}-{:04x}", now_epoch_ms() & 0xFFFF);

            let leave_wire = SwfWireMsg::Leave {
                peer_id: peer_id.clone(),
            };
            let leave_sealed = serde_json::to_vec(&leave_wire)
                .map(|raw| seal_room_payload(&key, &raw))
                .unwrap_or_default();

            let mut mqtt = match MqttClient::connect(
                &active_host,
                active_port,
                use_tls,
                &client_id,
                &room_topic,
                &leave_sealed,
            ) {
                Ok(c) => c,
                Err(err) => {
                    if endpoint.allow_backup_failover && !tried_failover && use_tls {
                        tried_failover = true;
                        active_host = CLOUD_BROKER_BACKUP.0.to_string();
                        active_port = CLOUD_BROKER_BACKUP.1;
                        if !active_code.starts_with("H-") {
                            active_code = format!("H-{active_code}");
                        }
                        if !stop.load(Ordering::Acquire) {
                            let mut st = state.lock_or_recover();
                            st.room_code = active_code.clone();
                            st.invite_text = active_code.clone();
                            st.failover_used = true;
                            drop(st);
                            crate::ui::notify_ui_repaint_if_visible();
                        }
                        continue;
                    }
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let mut st = state.lock_or_recover();
                    st.state = SwfConnState::Reconnecting;
                    st.error = Some(err);
                    drop(st);
                    crate::ui::notify_ui_repaint_if_visible();
                    sleep_stoppable(&stop, backoff_ms);
                    backoff_ms = (backoff_ms * 2).min(5000);
                    continue;
                }
            };

            if stop.load(Ordering::Acquire) {
                mqtt.disconnect_clean(&room_topic, &leave_sealed);
                break;
            }

            if let Err(err) = mqtt.subscribe_and_wait(1, &room_topic) {
                mqtt.disconnect_clean(&room_topic, &leave_sealed);
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.error = Some(err);
                drop(st);
                crate::ui::notify_ui_repaint_if_visible();
                sleep_stoppable(&stop, backoff_ms);
                backoff_ms = (backoff_ms * 2).min(5000);
                continue;
            }

            let publish_msg = |client: &mut MqttClient, msg: &SwfWireMsg| -> std::io::Result<()> {
                let raw = serde_json::to_vec(msg)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                let sealed = seal_room_payload(&key, &raw);
                client.publish(&room_topic, &sealed)
            };

            let make_self_member =
                |in_chase: bool,
                 elapsed_ms: u64,
                 chase_at: Instant,
                 last_sec: Option<f64>,
                 cmap: bool,
                 chex: bool| {
                    let live_ms = if in_chase {
                        elapsed_ms.saturating_add(chase_at.elapsed().as_millis() as u64)
                    } else {
                        0
                    };
                    SwfMemberWire {
                        peer_id: peer_id.clone(),
                        nick: nick_clean.clone(),
                        is_host,
                        in_chase,
                        chase_elapsed_ms: live_ms,
                        last_chase_sec: last_sec,
                        can_scan_map: cmap,
                        can_scan_hex: chex,
                    }
                };

            let connected_at = Instant::now();
            let mut seen_nonces: VecDeque<[u8; 12]> = VecDeque::with_capacity(256);
            // Map peer_id -> (member, last_seen, chase_updated_at)
            let mut roster: HashMap<String, (SwfMemberWire, Instant, Instant)> = HashMap::new();
            roster.insert(
                peer_id.clone(),
                (
                    make_self_member(
                        local_in_chase,
                        local_chase_ms,
                        local_chase_updated_at,
                        local_last_chase,
                        can_scan_map,
                        can_scan_hex,
                    ),
                    connected_at,
                    local_chase_updated_at,
                ),
            );

            let push_roster = |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let mut list: Vec<SwfMemberWire> = roster
                    .values()
                    .map(|(m, _, chase_at)| {
                        let mut item = m.clone();
                        if item.in_chase {
                            item.chase_elapsed_ms = item
                                .chase_elapsed_ms
                                .saturating_add(chase_at.elapsed().as_millis() as u64);
                        }
                        item
                    })
                    .collect();
                list.sort_by(|a, b| {
                    (!a.is_host)
                        .cmp(&(!b.is_host))
                        .then_with(|| a.peer_id.cmp(&b.peer_id))
                });
                let mut st = state.lock_or_recover();
                st.set_members_from_wire(list);
                st.inbound.push(SwfInboundEvent::MembersChanged);
            };

            // Announce presence and ask existing peers to reply immediately (1-RTT roster sync!).
            let hello = SwfWireMsg::Hello {
                member: make_self_member(
                    local_in_chase,
                    local_chase_ms,
                    local_chase_updated_at,
                    local_last_chase,
                    can_scan_map,
                    can_scan_hex,
                ),
                want_reply: true,
            };
            if publish_msg(&mut mqtt, &hello).is_err() {
                mqtt.disconnect_clean(&room_topic, &leave_sealed);
                sleep_stoppable(&stop, backoff_ms);
                continue;
            }

            if !stop.load(Ordering::Acquire) {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Connected;
                st.error = None;
                st.room_code = active_code.clone();
                st.invite_text = active_code.clone();
            }
            push_roster(&roster);
            if !stop.load(Ordering::Acquire) {
                crate::ui::notify_ui_repaint_if_visible();
            }
            backoff_ms = 1000;

            let mut ping_sent_at: Option<Instant> = None;
            if mqtt.ping().is_ok() {
                ping_sent_at = Some(Instant::now());
            }
            let mut last_ping = Instant::now();
            let mut last_pong = Instant::now();
            let mut last_hello_hb = Instant::now();
            let mut room_full_abort = false;

            while !stop.load(Ordering::Acquire) {
                // 1. Drain outbound publishes & control commands from Engine/UI.
                let mut send_failed = false;
                while let Ok(cmd) = out_rx.try_recv() {
                    match cmd {
                        SwfOutboundCmd::ClearSnapshot => {
                            local_snapshot = SwfRoomSnapshotWire::default();
                            peer_hexes.clear();
                        }
                        SwfOutboundCmd::UpdateCaps {
                            can_scan_map: cm,
                            can_scan_hex: ch,
                        } => {
                            if can_scan_map != cm || can_scan_hex != ch {
                                can_scan_map = cm;
                                can_scan_hex = ch;
                                if let Some((m, at, _)) = roster.get_mut(&peer_id) {
                                    m.can_scan_map = cm;
                                    m.can_scan_hex = ch;
                                    *at = Instant::now();
                                }
                                let hb = SwfWireMsg::Hello {
                                    member: make_self_member(
                                        local_in_chase,
                                        local_chase_ms,
                                        local_chase_updated_at,
                                        local_last_chase,
                                        can_scan_map,
                                        can_scan_hex,
                                    ),
                                    want_reply: false,
                                };
                                if publish_msg(&mut mqtt, &hb).is_err() {
                                    send_failed = true;
                                    break;
                                }
                                push_roster(&roster);
                            }
                        }
                        SwfOutboundCmd::Send(msg) => {
                            match msg.as_ref() {
                                SwfWireMsg::Map { data, .. } => {
                                    local_snapshot.map = Some(data.clone());
                                }
                                SwfWireMsg::Hex { data, .. } => {
                                    local_snapshot.hex = super::update_peer_hex_snapshot(
                                        &mut peer_hexes,
                                        &peer_id,
                                        data.active,
                                        &data.names,
                                        data.sent_ms,
                                    );
                                }
                                SwfWireMsg::Perks { data, .. } => {
                                    local_snapshot.perks = Some(data.clone());
                                }
                                SwfWireMsg::Chase {
                                    in_chase,
                                    elapsed_ms,
                                    last_sec,
                                    ..
                                } => {
                                    let now = Instant::now();
                                    local_in_chase = *in_chase;
                                    local_chase_ms = *elapsed_ms;
                                    local_chase_updated_at = now;
                                    if !*in_chase || last_sec.is_some() {
                                        local_last_chase = *last_sec;
                                    }
                                    if let Some((m, at, chase_at)) = roster.get_mut(&peer_id) {
                                        m.in_chase = local_in_chase;
                                        m.chase_elapsed_ms = local_chase_ms;
                                        m.last_chase_sec = local_last_chase;
                                        *at = now;
                                        *chase_at = now;
                                    }
                                }
                                _ => {}
                            }
                            if publish_msg(&mut mqtt, &msg).is_err() {
                                send_failed = true;
                                break;
                            }
                            state.lock_or_recover().tx_count += 1;
                        }
                    }
                }
                if send_failed {
                    break;
                }

                // 2. Periodic MQTT keepalive + RTT ping (15s) and presence heartbeat (20s).
                if last_ping.elapsed() >= Duration::from_secs(15) {
                    if mqtt.ping().is_err() {
                        break;
                    }
                    last_ping = Instant::now();
                    ping_sent_at = Some(Instant::now());
                }
                if last_pong.elapsed() >= Duration::from_secs(40) {
                    break;
                }
                if last_hello_hb.elapsed() >= Duration::from_secs(20) {
                    let hb = SwfWireMsg::Hello {
                        member: make_self_member(
                            local_in_chase,
                            local_chase_ms,
                            local_chase_updated_at,
                            local_last_chase,
                            can_scan_map,
                            can_scan_hex,
                        ),
                        want_reply: false,
                    };
                    if publish_msg(&mut mqtt, &hb).is_err() {
                        break;
                    }
                    last_hello_hb = Instant::now();
                    let before = roster.len();
                    roster.retain(|id, (_, seen, _)| {
                        id == &peer_id || seen.elapsed() < Duration::from_secs(MEMBER_STALE_SECS)
                    });
                    if roster.len() != before {
                        peer_hexes.retain(|(id, _)| id.is_empty() || roster.contains_key(id));
                        local_snapshot.hex =
                            super::recompute_peer_hex_snapshot(&peer_hexes, now_epoch_ms());
                        push_roster(&roster);
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                }

                // 3. Poll incoming MQTT packets.
                match mqtt.poll_packet() {
                    Ok(None) => {}
                    Ok(Some(MqttPacket::PingResp)) => {
                        last_pong = Instant::now();
                        if let Some(sent) = ping_sent_at.take() {
                            let rtt = sent.elapsed().as_millis().min(9999) as u32;
                            state.lock_or_recover().rtt_ms = Some(rtt);
                            crate::ui::notify_ui_repaint_if_visible();
                        }
                    }
                    Ok(Some(MqttPacket::SubAck(_) | MqttPacket::ConnAck(_) | MqttPacket::Other)) => {
                        last_pong = Instant::now();
                    }
                    Ok(Some(MqttPacket::Publish { payload })) => {
                        last_pong = Instant::now();
                        let Some((nonce, plain)) = open_room_payload_with_nonce(&key, &payload) else {
                            continue;
                        };
                        // Reject replayed encrypted frames on public brokers.
                        if seen_nonces.contains(&nonce) {
                            continue;
                        }
                        if seen_nonces.len() >= 256 {
                            seen_nonces.pop_front();
                        }
                        seen_nonces.push_back(nonce);
                        let Ok(msg) = serde_json::from_slice::<SwfWireMsg>(&plain) else {
                            continue;
                        };
                        match msg {
                            SwfWireMsg::Hello { member, want_reply }
                                if member.peer_id != peer_id =>
                            {
                                let before_stale = roster.len();
                                roster.retain(|id, (_, seen, _)| {
                                    id == &peer_id
                                        || seen.elapsed() < Duration::from_secs(MEMBER_STALE_SECS)
                                });
                                if roster.len() != before_stale {
                                    peer_hexes
                                        .retain(|(id, _)| id.is_empty() || roster.contains_key(id));
                                    local_snapshot.hex = super::recompute_peer_hex_snapshot(
                                        &peer_hexes,
                                        now_epoch_ms(),
                                    );
                                }
                                let is_new = !roster.contains_key(&member.peer_id);
                                if is_new && roster.len() >= MAX_SWF_PEERS {
                                    // Existing 4 peers NEVER abort when a 5th newcomer sends
                                    // `Hello { want_reply: true }`: they keep their seats and reply
                                    // with `Hello { want_reply: false }`. Only the newly joining
                                    // non-host peer receiving 4+ `!want_reply` responses aborts!
                                    if !want_reply
                                        && !is_host
                                        && connected_at.elapsed() < Duration::from_secs(5)
                                    {
                                        room_full_abort = true;
                                        let mut st = state.lock_or_recover();
                                        st.state = SwfConnState::Error;
                                        st.error = Some(
                                            "Комната заполнена (максимум 4 игрока)".into(),
                                        );
                                        drop(st);
                                        crate::ui::notify_ui_repaint_if_visible();
                                        break;
                                    }
                                    if want_reply {
                                        let reply = SwfWireMsg::Hello {
                                            member: make_self_member(
                                                local_in_chase,
                                                local_chase_ms,
                                                local_chase_updated_at,
                                                local_last_chase,
                                                can_scan_map,
                                                can_scan_hex,
                                            ),
                                            want_reply: false,
                                        };
                                        let _ = publish_msg(&mut mqtt, &reply);
                                    }
                                    continue;
                                }
                                let now = Instant::now();
                                let peer_for_snap = member.peer_id.clone();
                                let peer_nick = member.nick.clone();
                                // If an existing peer reconnects (`want_reply: true`) with the same
                                // `peer_id` after a silent drop (< MEMBER_STALE_SECS) without `Leave`,
                                // clear its stale Hex slot BEFORE sending any welcome snapshot so a
                                // Hex cleansed while offline never stays stuck (live Hexes re-publish).
                                let cleared_stale_hex = want_reply
                                    && peer_hexes.iter().any(|(id, _)| id == &peer_for_snap);
                                if cleared_stale_hex {
                                    let sent_ms = now_epoch_ms();
                                    local_snapshot.hex = super::remove_peer_hex_snapshot(
                                        &mut peer_hexes,
                                        &peer_for_snap,
                                        sent_ms,
                                    );
                                    let mut st = state.lock_or_recover();
                                    st.inbound.push(SwfInboundEvent::Hex {
                                        from_peer_id: peer_for_snap.clone(),
                                        from_nick: peer_nick,
                                        data: SwfHexWire {
                                            active: false,
                                            names: Vec::new(),
                                            sent_ms,
                                        },
                                        from_snapshot: false,
                                    });
                                }
                                let prev_chase_at = roster
                                    .get(&member.peer_id)
                                    .filter(|(old, _, _)| {
                                        old.in_chase == member.in_chase
                                            && old.chase_elapsed_ms == member.chase_elapsed_ms
                                    })
                                    .map(|(_, _, cat)| *cat)
                                    .unwrap_or(now);
                                roster.insert(member.peer_id.clone(), (member, now, prev_chase_at));
                                push_roster(&roster);
                                crate::ui::notify_ui_repaint_if_visible();

                                if want_reply
                                    || (is_new && connected_at.elapsed() >= Duration::from_secs(2))
                                {
                                    let reply = SwfWireMsg::Hello {
                                        member: make_self_member(
                                            local_in_chase,
                                            local_chase_ms,
                                            local_chase_updated_at,
                                            local_last_chase,
                                            can_scan_map,
                                            can_scan_hex,
                                        ),
                                        want_reply: false,
                                    };
                                    let _ = publish_msg(&mut mqtt, &reply);
                                }
                                // Host replies with targeted Snapshot; if original host left (or is
                                // the reconnecting peer requesting a snapshot), the deterministic
                                // leader among EXISTING peers (excluding `peer_for_snap`) replies!
                                let is_snap_leader = is_host
                                    || (!roster
                                        .iter()
                                        .any(|(k, (m, _, _))| k != &peer_for_snap && m.is_host)
                                        && roster
                                            .keys()
                                            .filter(|k| *k != &peer_for_snap)
                                            .min()
                                            .is_some_and(|k| k == &peer_id));
                                if want_reply && is_snap_leader {
                                    let has_snap = local_snapshot.map.is_some()
                                        || local_snapshot.hex.as_ref().is_some_and(|h| h.active)
                                        || local_snapshot.perks.is_some();
                                    if has_snap {
                                        let snap_msg = SwfWireMsg::Snapshot {
                                            peer_id: peer_id.clone(),
                                            target_peer_id: Some(peer_for_snap),
                                            snapshot: SwfRoomSnapshotWire {
                                                map: local_snapshot.map.clone(),
                                                hex_by_peer: peer_hexes.clone(),
                                                hex: local_snapshot
                                                    .hex
                                                    .clone()
                                                    .filter(|h| h.active),
                                                perks: local_snapshot.perks.clone(),
                                            },
                                        };
                                        let _ = publish_msg(&mut mqtt, &snap_msg);
                                    }
                                }
                            }
                            SwfWireMsg::Snapshot {
                                peer_id: from,
                                target_peer_id,
                                snapshot,
                            } if from != peer_id
                                && target_peer_id
                                    .as_deref()
                                    .is_none_or(|t| t == peer_id) =>
                            {
                                // Mirror received welcome snapshot into `local_snapshot` so if the
                                // original host leaves and this peer becomes the new snapshot leader,
                                // later joiners still inherit the active room state!
                                if let Some(ref map) = snapshot.map {
                                    local_snapshot.map = Some(map.clone());
                                }
                                // Retain our own live observation across reconnects. A newer
                                // leader provides owners, a legacy leader only an aggregate.
                                peer_hexes.retain(|(id, _)| id == &peer_id);
                                let sent_ms = snapshot.hex.as_ref().map_or(0, |h| h.sent_ms);
                                if snapshot.hex_by_peer.is_empty() {
                                    if let Some(hex) = snapshot.hex.as_ref().filter(|h| h.active) {
                                        super::update_peer_hex_snapshot(
                                            &mut peer_hexes, "", true, &hex.names, sent_ms,
                                        );
                                    }
                                } else {
                                    for (id, names) in snapshot.hex_by_peer.iter().take(8) {
                                        if id != &peer_id {
                                            super::update_peer_hex_snapshot(
                                                &mut peer_hexes, id, true, names, sent_ms,
                                            );
                                        }
                                    }
                                }
                                local_snapshot.hex =
                                    super::recompute_peer_hex_snapshot(&peer_hexes, sent_ms);
                                if let Some(ref perks) = snapshot.perks {
                                    local_snapshot.perks = Some(perks.clone());
                                }
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.push_welcome_snapshot(snapshot);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::Leave { peer_id: from } if from != peer_id => {
                                local_snapshot.hex = super::remove_peer_hex_snapshot(
                                    &mut peer_hexes,
                                    &from,
                                    now_epoch_ms(),
                                );
                                if roster.remove(&from).is_some() {
                                    push_roster(&roster);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::Map { peer_id: from, data } if from != peer_id => {
                                local_snapshot.map = Some(data.clone());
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
                            SwfWireMsg::Hex { peer_id: from, data } if from != peer_id => {
                                local_snapshot.hex = super::update_peer_hex_snapshot(
                                    &mut peer_hexes,
                                    &from,
                                    data.active,
                                    &data.names,
                                    data.sent_ms,
                                );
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
                            SwfWireMsg::Perks { peer_id: from, data } if from != peer_id => {
                                local_snapshot.perks = Some(data.clone());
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
                            SwfWireMsg::Chase {
                                peer_id: from,
                                in_chase,
                                elapsed_ms,
                                last_sec,
                            } if from != peer_id => {
                                let now = Instant::now();
                                if let Some((m, seen, chase_at)) = roster.get_mut(&from) {
                                    m.in_chase = in_chase;
                                    m.chase_elapsed_ms = elapsed_ms;
                                    if !in_chase || last_sec.is_some() {
                                        m.last_chase_sec = last_sec;
                                    }
                                    *seen = now;
                                    *chase_at = now;
                                }
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.apply_member_chase(&from, in_chase, elapsed_ms, last_sec);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            _ => {}
                        }
                    }
                    Err(_) => break,
                }
            }

            mqtt.disconnect_clean(&room_topic, &leave_sealed);
            local_in_chase = false;
            local_chase_ms = 0;
            local_last_chase = None;
            local_snapshot = SwfRoomSnapshotWire::default();
            peer_hexes.clear();
            if room_full_abort || stop.load(Ordering::Acquire) {
                break;
            }
            {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.rtt_ms = None;
                st.error = Some("Связь с облаком потеряна — переподключение…".into());
            }
            crate::ui::notify_ui_repaint_if_visible();
            sleep_stoppable(&stop, backoff_ms);
            backoff_ms = (backoff_ms * 2).min(5000);
        }
    })
}
