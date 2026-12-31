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
    cloud_hello_sign_payload, cloud_leave_sign_payload, cloud_pin_remove_sign_payload,
    cloud_pin_sign_payload, connect_tcp_any, now_epoch_ms, open_room_payload_with_nonce,
    room_cipher_key, room_topic_id, sanitize_nick, seal_room_payload,
    validate_ecdsa_p256_public_key_b64, verify_ecdsa_p256_sig, CloudPinKeypair, SwfHexWire,
    SwfMapPinWire, SwfMemberWire, SwfRoomSnapshotWire, SwfWireMsg, MAX_SWF_PEERS,
    MAX_WIRE_FRAME_BYTES,
};
use super::direct::sleep_stoppable;
use super::{SwfConnState, SwfDiagDir, SwfInboundEvent, SwfManagerState, SwfOutboundCmd};

/// Built-in zero-config TLS brokers (global, free, CA-signed TLS, verified reachable from RU/EU/US).
/// Standard 6-char codes (`K7M9P2`) route to EMQX; if EMQX is unreachable when creating a room,
/// the host automatically falls back to HiveMQ and prefixes the code `H-K7M9P2` so friends land on
/// the exact same cluster automatically!
pub(super) const CLOUD_BROKER_PRIMARY: (&str, u16) = ("broker.emqx.io", 8883);
pub(super) const CLOUD_BROKER_BACKUP: (&str, u16) = ("broker.hivemq.com", 8883);

const MEMBER_STALE_SECS: u64 = 55;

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
    #[cfg(test)]
    pub(super) backup_override: Option<(String, u16)>,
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
    init_caps: (bool, bool, bool),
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
        let mut ever_connected = false;
        let nick_clean = sanitize_nick(&nick);

        let (mut can_scan_map, mut can_scan_hex, mut in_match) = init_caps;
        let local_pin_kp = CloudPinKeypair::generate();
        let mut local_pin_clock_ms = 0u64;
        let mut local_auth_epoch = 0u64;
        // Preserve delete tombstones & monotonic watermarks across transient Cloud reconnects
        // inside the same room so deleted permanent pins cannot be resurrected and surviving
        // permanent pins republished after a blip (`sent_ms > watermark`) are never tombstoned.
        let mut pin_delete_tombstones: HashMap<(String, String), Instant> = HashMap::new();
        let mut pin_clear_all_tombstones: HashMap<String, (Instant, u64)> = HashMap::new();
        let mut peer_last_pin_rm_ms: HashMap<String, u64> = HashMap::new();
        let mut peer_max_pin_sent_ms: HashMap<String, u64> = HashMap::new();

        let mut backoff_ms = 1000u64;
        let mut derived_for_code: Option<(String, String, [u8; 32])> = None;
        while !stop.load(Ordering::Acquire) {
            local_auth_epoch = local_auth_epoch.saturating_add(1);
            // Fresh per-connection state guarantees stale offline chase/hex/snapshot state
            // is never re-advertised on reconnect `Hello` heartbeats.
            let mut local_snapshot = SwfRoomSnapshotWire::default();
            let mut peer_hexes: Vec<(String, Vec<String>)> = Vec::new();
            let mut peer_hex_ts: HashMap<String, u64> = HashMap::new();
            let mut peer_hex_gen: HashMap<String, u64> = HashMap::new();
            let mut peer_hex_freshness: HashMap<String, (u64, bool)> = HashMap::new();
            let mut peer_pins: Vec<(SwfMapPinWire, Instant)> = Vec::new();
            let mut peer_auth_keys: HashMap<String, String> = HashMap::new();
            let mut peer_auth_epochs: HashMap<String, u64> = HashMap::new();
            let mut pending_snap_pins: Vec<(SwfMapPinWire, Instant)> = Vec::new();
            let mut live_map_freshness: HashMap<String, u64> = HashMap::new();
            let mut live_perks_freshness: HashMap<String, u64> = HashMap::new();
            let mut last_intro_ms = 0u64;
            let mut intro_filter_ms = 0u64;
            let mut last_intro_gen = 0u64;
            let mut intro_filter_gen = 0u64;
            let mut last_intro_at: Option<Instant> = None;
            let mut local_in_chase = false;
            let mut local_chase_ms = 0u64;
            let mut local_chase_updated_at = Instant::now();
            let mut local_last_chase: Option<f64> = None;

            // Drain stale pre-disconnect commands while preserving latest scanner/match presence
            // so initial `Hello` immediately reflects current settings and never executes an old ClearSnapshot.
            while let Ok(cmd) = out_rx.try_recv() {
                if let SwfOutboundCmd::UpdateCaps {
                    can_scan_map: cm,
                    can_scan_hex: ch,
                    in_match: im,
                } = cmd
                {
                    can_scan_map = cm;
                    can_scan_hex = ch;
                    in_match = im;
                }
            }

            let (topic_id, key) = match derived_for_code.as_ref() {
                Some((code, tid, k)) if code == &active_code => (tid.clone(), *k),
                _ => {
                    let tid = room_topic_id(&active_code);
                    let k = room_cipher_key(&active_code);
                    derived_for_code = Some((active_code.clone(), tid.clone(), k));
                    (tid, k)
                }
            };
            let room_topic = format!("dbd-swf/v1/{topic_id}");
            let client_id = format!("dbdswf-{peer_id}-{:04x}", now_epoch_ms() & 0xFFFF);

            let leave_auth_sig = local_pin_kp
                .as_ref()
                .and_then(|kp| {
                    let payload = cloud_leave_sign_payload(
                        &room_topic,
                        &peer_id,
                        local_auth_epoch,
                        kp.public_key_b64(),
                    );
                    kp.sign(&payload)
                })
                .unwrap_or_default();
            let leave_wire = SwfWireMsg::Leave {
                peer_id: peer_id.clone(),
                auth_epoch: if leave_auth_sig.is_empty() {
                    0
                } else {
                    local_auth_epoch
                },
                auth_sig: leave_auth_sig,
            };
            let leave_sealed = serde_json::to_vec(&leave_wire)
                .map(|raw| seal_room_payload(&key, &raw))
                .unwrap_or_default();

            let try_initial_failover = |tried_failover: &mut bool,
                                        active_host: &mut String,
                                        active_port: &mut u16,
                                        active_code: &mut String,
                                        reason: &str|
             -> bool {
                // Fail over to backup broker ONLY before initial connection succeeds; once the
                // room code has been established & shared, temporary ISP drops must reconnect
                // to the same broker instead of silently splitting the host onto `H-...`!
                let backup_target = if use_tls {
                    Some((CLOUD_BROKER_BACKUP.0.to_string(), CLOUD_BROKER_BACKUP.1))
                } else {
                    #[cfg(test)]
                    {
                        endpoint.backup_override.clone()
                    }
                    #[cfg(not(test))]
                    {
                        None
                    }
                };
                if endpoint.allow_backup_failover && !ever_connected && !*tried_failover {
                    if let Some((b_host, b_port)) = backup_target {
                        *tried_failover = true;
                        *active_host = b_host;
                        *active_port = b_port;
                        if !active_code.starts_with("H-") {
                            *active_code = format!("H-{active_code}");
                        }
                        if !stop.load(Ordering::Acquire) {
                            let mut st = state.lock_or_recover();
                            st.room_code = active_code.clone();
                            st.invite_text = active_code.clone();
                            st.failover_used = true;
                            st.push_diag(
                                SwfDiagDir::Warn,
                                "conn",
                                format!(
                                    "primary broker {reason}, switching to {active_host}:{active_port}"
                                ),
                            );
                            drop(st);
                            crate::ui::notify_ui_repaint_if_visible();
                        }
                        return true;
                    }
                }
                false
            };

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
                    if try_initial_failover(
                        &mut tried_failover,
                        &mut active_host,
                        &mut active_port,
                        &mut active_code,
                        "connect failed",
                    ) {
                        continue;
                    }
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let mut st = state.lock_or_recover();
                    st.state = SwfConnState::Reconnecting;
                    st.error = Some(err.clone());
                    st.push_diag(SwfDiagDir::Warn, "conn", format!("connect failed: {err}"));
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
                if try_initial_failover(
                    &mut tried_failover,
                    &mut active_host,
                    &mut active_port,
                    &mut active_code,
                    "subscribe failed",
                ) {
                    continue;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.error = Some(err.clone());
                st.push_diag(SwfDiagDir::Warn, "conn", format!("subscribe failed: {err}"));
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
                 chex: bool,
                 im: bool| {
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
                        in_match: im,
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
                        in_match,
                    ),
                    connected_at,
                    local_chase_updated_at,
                ),
            );

            let push_roster = |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let list_now = Instant::now();
                let mut list: Vec<SwfMemberWire> = roster
                    .values()
                    .map(|(m, _, chase_at)| {
                        let mut item = m.clone();
                        if item.in_chase {
                            let elapsed = list_now.saturating_duration_since(*chase_at);
                            if item.peer_id != peer_id && elapsed >= super::REMOTE_CHASE_STALE {
                                item.in_chase = false;
                                item.chase_elapsed_ms = 0;
                            } else {
                                item.chase_elapsed_ms = item
                                    .chase_elapsed_ms
                                    .saturating_add(elapsed.as_millis() as u64);
                            }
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
                let departed = st.set_members_from_wire(list);
                for pid in departed {
                    st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: pid });
                }
                st.inbound.push(SwfInboundEvent::MembersChanged);
            };

            let make_self_hello =
                |in_chase: bool,
                 elapsed_ms: u64,
                 chase_at: Instant,
                 last_sec: Option<f64>,
                 cmap: bool,
                 chex: bool,
                 im: bool,
                 want_reply: bool| {
                    let member = make_self_member(
                        in_chase, elapsed_ms, chase_at, last_sec, cmap, chex, im,
                    );
                    let (auth_pk, auth_epoch, auth_sig) = if let Some(ref kp) = local_pin_kp {
                        let pk = kp.public_key_b64().to_string();
                        let payload = cloud_hello_sign_payload(
                            &room_topic,
                            &member.peer_id,
                            member.in_match,
                            want_reply,
                            local_auth_epoch,
                            &pk,
                        );
                        let sig = kp.sign(&payload).unwrap_or_default();
                        (Some(pk), local_auth_epoch, sig)
                    } else {
                        (None, 0, String::new())
                    };
                    SwfWireMsg::Hello {
                        member,
                        want_reply,
                        auth_pk,
                        auth_epoch,
                        auth_sig,
                    }
                };

            // Announce presence and ask existing peers to reply immediately (1-RTT roster sync!).
            let hello = make_self_hello(
                local_in_chase,
                local_chase_ms,
                local_chase_updated_at,
                local_last_chase,
                can_scan_map,
                can_scan_hex,
                in_match,
                true,
            );
            if publish_msg(&mut mqtt, &hello).is_err() {
                mqtt.disconnect_clean(&room_topic, &leave_sealed);
                sleep_stoppable(&stop, backoff_ms);
                continue;
            }

            if !stop.load(Ordering::Acquire) {
                ever_connected = true;
                let init_list: Vec<SwfMemberWire> =
                    roster.values().map(|(m, _, _)| m.clone()).collect();
                let mut st = state.lock_or_recover();
                let is_reconnect = st.mark_connected();
                st.room_code = active_code.clone();
                st.invite_text = active_code.clone();
                st.endpoint_label = format!(
                    "{active_host}:{active_port}{}",
                    if use_tls { " (TLS)" } else { "" }
                );
                let label = st.endpoint_label.clone();
                let generation = st.conn_gen;
                let departed = st.set_members_from_welcome(init_list);
                for pid in departed {
                    st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: pid });
                }
                st.inbound.push(SwfInboundEvent::MembersChanged);
                st.push_diag(
                    SwfDiagDir::Sys,
                    "conn",
                    if is_reconnect {
                        format!("reconnected (#{generation}) via {label}")
                    } else {
                        format!("connected via {label}")
                    },
                );
            }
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
            let mut solo_retry_sent = false;
            let mut room_full_abort = false;

            let is_any_member_active =
                |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>,
                 peer_hexes: &[(String, Vec<String>)],
                 self_in_match: bool,
                 self_in_chase: bool|
                 -> bool {
                    if self_in_match || self_in_chase || !peer_hexes.is_empty() {
                        return true;
                    }
                    let now = Instant::now();
                    roster.iter().any(|(id, (m, _, chase_at))| {
                        id != &peer_id
                            && (m.in_match
                                || (m.in_chase
                                    && now.saturating_duration_since(*chase_at)
                                        < super::REMOTE_CHASE_STALE))
                    })
                };

            let prune_freshness_maps =
                |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>,
                 peer_hex_freshness: &mut HashMap<String, (u64, bool)>,
                 live_map_freshness: &mut HashMap<String, u64>,
                 live_perks_freshness: &mut HashMap<String, u64>| {
                    live_map_freshness.retain(|id, _| roster.contains_key(id));
                    live_perks_freshness.retain(|id, _| roster.contains_key(id));
                    if peer_hex_freshness.len() > 16 {
                        peer_hex_freshness.retain(|id, _| roster.contains_key(id));
                    }
                };

            let bound_u64_map =
                |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>,
                 map: &mut HashMap<String, u64>,
                 key: &str| {
                    if map.len() >= 16 && !map.contains_key(key) {
                        map.retain(|id, _| roster.contains_key(id));
                        if map.len() >= 16 {
                            map.clear();
                        }
                    }
                };

            let perks_richness = |p: &super::SwfPerksWire| -> (usize, usize) {
                let perk_count: usize = p
                    .rows
                    .iter()
                    .map(|r| r.perk_ids.iter().filter(|id| id.is_some()).count())
                    .sum();
                (perk_count, p.rows.len())
            };

            let perks_replaces_cached = |cur: &super::SwfPerksWire, incoming: &super::SwfPerksWire| -> bool {
                if cur.sent_ms > 0 && incoming.sent_ms == 0 {
                    return false;
                }
                let cur_r = perks_richness(cur);
                let inc_r = perks_richness(incoming);
                if inc_r != cur_r {
                    return inc_r > cur_r;
                }
                cur.sent_ms == 0 || (incoming.sent_ms > 0 && incoming.sent_ms >= cur.sent_ms)
            };

            let bound_hex_map =
                |roster: &HashMap<String, (SwfMemberWire, Instant, Instant)>,
                 map: &mut HashMap<String, (u64, bool)>,
                 key: &str| {
                    if map.len() >= 16 && !map.contains_key(key) {
                        map.retain(|id, _| roster.contains_key(id));
                        if map.len() >= 16 {
                            map.clear();
                        }
                    }
                };

            let retain_peer_hexes_from_gen =
                |peer_hexes: &mut Vec<(String, Vec<String>)>,
                 peer_hex_ts: &mut HashMap<String, u64>,
                 peer_hex_gen: &mut HashMap<String, u64>,
                 peer_hex_freshness: &mut HashMap<String, (u64, bool)>,
                 min_gen: u64|
                 -> Option<SwfHexWire> {
                    if min_gen > 0 {
                        peer_hexes.retain(|(id, _)| {
                            peer_hex_gen.get(id).copied().unwrap_or(0) >= min_gen
                        });
                        peer_hex_gen.retain(|id, g| {
                            *g >= min_gen && peer_hexes.iter().any(|(k, _)| k == id)
                        });
                        peer_hex_ts.retain(|id, _| peer_hexes.iter().any(|(k, _)| k == id));
                        peer_hex_freshness.retain(|id, _| peer_hexes.iter().any(|(k, _)| k == id));
                        super::recompute_peer_hex_snapshot(peer_hexes, now_epoch_ms())
                    } else {
                        peer_hexes.clear();
                        peer_hex_ts.clear();
                        peer_hex_gen.clear();
                        peer_hex_freshness.clear();
                        None
                    }
                };

            // Keep delete tombstones alive across full matches (permanent pins have no short TTL;
            // maps are bounded to 128/16 entries and wiped on match/lobby/disconnect).
            let pin_tombstone_ttl = Duration::from_secs(3600);
            let record_pin_tombstone =
                |del_map: &mut HashMap<(String, String), Instant>,
                 clear_map: &mut HashMap<String, (Instant, u64)>,
                 owner: &str,
                 pin_id: &str,
                 clear_sent_ms: u64,
                 now: Instant| {
                    if owner.is_empty() {
                        return;
                    }
                    del_map.retain(|_, at| now.saturating_duration_since(*at) < pin_tombstone_ttl);
                    clear_map.retain(|_, (at, _)| {
                        now.saturating_duration_since(*at) < pin_tombstone_ttl
                    });
                    if pin_id.trim().is_empty() {
                        if clear_map.len() >= 16 && !clear_map.contains_key(owner) {
                            if let Some(oldest) = clear_map
                                .iter()
                                .min_by_key(|(_, (at, _))| *at)
                                .map(|(k, _)| k.clone())
                            {
                                clear_map.remove(&oldest);
                            }
                        }
                        let prev_ms = clear_map.get(owner).map_or(0, |&(_, ms)| ms);
                        clear_map.insert(owner.to_string(), (now, prev_ms.max(clear_sent_ms)));
                    } else {
                        let key = (owner.to_string(), pin_id.trim().to_string());
                        if del_map.len() >= 128 && !del_map.contains_key(&key) {
                            if let Some(oldest) = del_map
                                .iter()
                                .min_by_key(|(_, at)| *at)
                                .map(|(k, _)| k.clone())
                            {
                                del_map.remove(&oldest);
                            }
                        }
                        del_map.insert(key, now);
                    }
                };
            let is_pin_tombstoned =
                |del_map: &HashMap<(String, String), Instant>,
                 clear_map: &HashMap<String, (Instant, u64)>,
                 owner: &str,
                 pin_id: &str,
                 pin_sent_ms: u64,
                 created_at: Instant,
                 now: Instant|
                 -> bool {
                    if let Some(&at) = del_map.get(&(owner.to_string(), pin_id.to_string())) {
                        if now.saturating_duration_since(at) < pin_tombstone_ttl {
                            return true;
                        }
                    }
                    if let Some(&(clear_at, clear_sent_ms)) = clear_map.get(owner) {
                        if now.saturating_duration_since(clear_at) < pin_tombstone_ttl {
                            if clear_sent_ms > 0 && pin_sent_ms > 0 {
                                if pin_sent_ms <= clear_sent_ms {
                                    return true;
                                }
                            } else if created_at <= clear_at {
                                return true;
                            }
                        }
                    }
                    false
                };

            while !stop.load(Ordering::Acquire) {
                // 1. Drain outbound publishes & control commands from Engine/UI.
                let mut send_failed = false;
                while let Ok(cmd) = out_rx.try_recv() {
                    match cmd {
                        SwfOutboundCmd::ClearSnapshot {
                            keep_map,
                            keep_hex_from_gen,
                        } => {
                            let kept_map = keep_map.then(|| local_snapshot.map.take()).flatten();
                            let kept_hex = if !keep_map && keep_hex_from_gen > 0 {
                                retain_peer_hexes_from_gen(
                                    &mut peer_hexes,
                                    &mut peer_hex_ts,
                                    &mut peer_hex_gen,
                                    &mut peer_hex_freshness,
                                    keep_hex_from_gen,
                                )
                            } else {
                                peer_hexes.clear();
                                peer_hex_ts.clear();
                                peer_hex_gen.clear();
                                peer_hex_freshness.clear();
                                None
                            };
                            local_snapshot = SwfRoomSnapshotWire {
                                map: kept_map,
                                hex: kept_hex,
                                ..SwfRoomSnapshotWire::default()
                            };
                            peer_pins.clear();
                            if !keep_map {
                                live_map_freshness.clear();
                                last_intro_ms = 0;
                                intro_filter_ms = 0;
                                last_intro_gen = keep_hex_from_gen;
                                intro_filter_gen = keep_hex_from_gen;
                                last_intro_at = None;
                            }
                            live_perks_freshness.clear();
                        }
                        SwfOutboundCmd::ReleaseLobbySnapshot => {
                            let was_in_match = in_match;
                            in_match = false;
                            if let Some((m, _, _)) = roster.get_mut(&peer_id) {
                                m.in_match = false;
                            }
                            local_snapshot.hex = super::remove_peer_hex_snapshot(
                                &mut peer_hexes,
                                &peer_id,
                                now_epoch_ms(),
                            );
                            peer_hex_ts.remove(&peer_id);
                            peer_hex_gen.remove(&peer_id);
                            let had_pins = super::remove_peer_pin(&mut peer_pins, &peer_id, "");
                            let rm_ts = now_epoch_ms().max(local_pin_clock_ms.saturating_add(1));
                            local_pin_clock_ms = rm_ts;
                            record_pin_tombstone(
                                &mut pin_delete_tombstones,
                                &mut pin_clear_all_tombstones,
                                &peer_id,
                                "",
                                rm_ts,
                                Instant::now(),
                            );
                            peer_hex_freshness
                                .entry(peer_id.clone())
                                .and_modify(|e| e.1 = false)
                                .or_insert((0, false));
                            if was_in_match || had_pins {
                                let auth_sig = local_pin_kp
                                    .as_ref()
                                    .and_then(|kp| {
                                        kp.sign(&cloud_pin_remove_sign_payload(
                                            &room_topic,
                                            &peer_id,
                                            "",
                                            rm_ts,
                                        ))
                                    })
                                    .unwrap_or_default();
                                let rem = SwfWireMsg::MapPinRemove {
                                    peer_id: peer_id.clone(),
                                    pin_id: String::new(),
                                    sent_ms: rm_ts,
                                    auth_sig,
                                };
                                if publish_msg(&mut mqtt, &rem).is_err() {
                                    send_failed = true;
                                    break;
                                }
                            }
                            if !is_any_member_active(&roster, &peer_hexes, in_match, local_in_chase)
                            {
                                local_snapshot = SwfRoomSnapshotWire::default();
                                peer_hexes.clear();
                                peer_hex_ts.clear();
                                peer_hex_gen.clear();
                                peer_hex_freshness.clear();
                                peer_pins.clear();
                                pin_delete_tombstones.clear();
                                pin_clear_all_tombstones.clear();
                                peer_max_pin_sent_ms.clear();
                                live_map_freshness.clear();
                                live_perks_freshness.clear();
                                last_intro_ms = 0;
                                intro_filter_ms = 0;
                                last_intro_gen = 0;
                                intro_filter_gen = 0;
                                last_intro_at = None;
                            }
                        }
                        SwfOutboundCmd::RequestSync => {
                            let req = SwfWireMsg::SyncReq {
                                peer_id: peer_id.clone(),
                            };
                            if publish_msg(&mut mqtt, &req).is_err() {
                                send_failed = true;
                                break;
                            }
                            state.lock_or_recover().tx_count += 1;
                        }
                        SwfOutboundCmd::UpdateCaps {
                            can_scan_map: cm,
                            can_scan_hex: ch,
                            in_match: im,
                        } => {
                            if can_scan_map != cm || can_scan_hex != ch || in_match != im {
                                let was_in_match = in_match;
                                can_scan_map = cm;
                                can_scan_hex = ch;
                                in_match = im;
                                if let Some((m, at, _)) = roster.get_mut(&peer_id) {
                                    m.can_scan_map = cm;
                                    m.can_scan_hex = ch;
                                    m.in_match = im;
                                    *at = Instant::now();
                                }
                                if was_in_match && !im {
                                    super::remove_peer_pin(&mut peer_pins, &peer_id, "");
                                    let rm_ts =
                                        now_epoch_ms().max(local_pin_clock_ms.saturating_add(1));
                                    local_pin_clock_ms = rm_ts;
                                    record_pin_tombstone(
                                        &mut pin_delete_tombstones,
                                        &mut pin_clear_all_tombstones,
                                        &peer_id,
                                        "",
                                        rm_ts,
                                        Instant::now(),
                                    );
                                    let rm_sig = local_pin_kp
                                        .as_ref()
                                        .and_then(|kp| {
                                            kp.sign(&cloud_pin_remove_sign_payload(
                                                &room_topic,
                                                &peer_id,
                                                "",
                                                rm_ts,
                                            ))
                                        })
                                        .unwrap_or_default();
                                    let rem = SwfWireMsg::MapPinRemove {
                                        peer_id: peer_id.clone(),
                                        pin_id: String::new(),
                                        sent_ms: rm_ts,
                                        auth_sig: rm_sig,
                                    };
                                    if publish_msg(&mut mqtt, &rem).is_err() {
                                        send_failed = true;
                                        break;
                                    }
                                }
                                let hb = make_self_hello(
                                    local_in_chase,
                                    local_chase_ms,
                                    local_chase_updated_at,
                                    local_last_chase,
                                    can_scan_map,
                                    can_scan_hex,
                                    in_match,
                                    false,
                                );
                                if publish_msg(&mut mqtt, &hb).is_err() {
                                    send_failed = true;
                                    break;
                                }
                                push_roster(&roster);
                            }
                        }
                        SwfOutboundCmd::Send(mut msg) => {
                            match msg.as_mut() {
                                SwfWireMsg::Map { data, .. } => {
                                    // Lamport-clamp outbound Map timestamp >= `last_intro_ms`,
                                    // own previous Map, and current cached Map so fresh local
                                    // maps/intros survive cross-PC clock skew against `stale_vs_cur`.
                                    let min_ts = last_intro_ms
                                        .max(
                                            live_map_freshness
                                                .get(&peer_id)
                                                .map_or(0, |&ts| ts.saturating_add(1)),
                                        )
                                        .max(
                                            local_snapshot
                                                .map
                                                .as_ref()
                                                .map_or(0, |cur| cur.sent_ms.saturating_add(1)),
                                        );
                                    if data.sent_ms > 0 && data.sent_ms < min_ts {
                                        data.sent_ms = min_ts;
                                    }
                                    let replace = local_snapshot.map.as_ref().is_none_or(|cur| {
                                        cur.sent_ms == 0
                                            || (data.sent_ms > 0 && data.sent_ms >= cur.sent_ms)
                                    });
                                    if replace {
                                        if local_snapshot
                                            .map
                                            .as_ref()
                                            .is_some_and(|cur| !super::same_pin_map_wire(cur, data))
                                        {
                                            peer_pins.clear();
                                        }
                                        if data.from_intro {
                                            let prev_map = local_snapshot.map.as_ref();
                                            let same_recent_intro = prev_map.is_some_and(|cur| {
                                                cur.from_intro
                                                    && super::same_pin_map_wire(cur, data)
                                                    && last_intro_at.is_some_and(|at| {
                                                        at.elapsed() < super::SAME_INTRO_WINDOW
                                                    })
                                            });
                                            if !same_recent_intro {
                                                local_snapshot.perks = None;
                                                live_perks_freshness.clear();
                                                peer_pins.clear();
                                                if prev_map.is_some() {
                                                    local_snapshot.hex = retain_peer_hexes_from_gen(
                                                        &mut peer_hexes,
                                                        &mut peer_hex_ts,
                                                        &mut peer_hex_gen,
                                                        &mut peer_hex_freshness,
                                                        data.match_gen,
                                                    );
                                                    intro_filter_ms =
                                                        intro_filter_ms.max(data.sent_ms);
                                                    intro_filter_gen =
                                                        intro_filter_gen.max(data.match_gen);
                                                }
                                                last_intro_at = Some(Instant::now());
                                                last_intro_ms = last_intro_ms.max(data.sent_ms);
                                                last_intro_gen = last_intro_gen.max(data.match_gen);
                                            }
                                        }
                                        local_snapshot.map = Some(data.clone());
                                    }
                                    bound_u64_map(&roster, &mut live_map_freshness, &peer_id);
                                    live_map_freshness.insert(peer_id.clone(), data.sent_ms);
                                }
                                SwfWireMsg::Hex { data, .. } => {
                                    // Lamport-clamp outbound timestamp >= `last_intro_ms` and strictly
                                    // monotonic vs our previous Hex so post-intro republishes survive
                                    // cross-PC clock skew against `older_than_intro` / `stale_hex`.
                                    let min_ts = last_intro_ms.max(
                                        peer_hex_freshness
                                            .get(&peer_id)
                                            .map_or(0, |&(ts, _)| ts.saturating_add(1)),
                                    );
                                    if data.sent_ms > 0 && data.sent_ms < min_ts {
                                        data.sent_ms = min_ts;
                                    }
                                    local_snapshot.hex = super::update_peer_hex_snapshot(
                                        &mut peer_hexes,
                                        &peer_id,
                                        data.active,
                                        &data.names,
                                        data.sent_ms,
                                    );
                                    bound_hex_map(&roster, &mut peer_hex_freshness, &peer_id);
                                    peer_hex_freshness
                                        .insert(peer_id.clone(), (data.sent_ms, data.active));
                                    if data.active {
                                        bound_u64_map(&roster, &mut peer_hex_ts, &peer_id);
                                        peer_hex_ts.insert(peer_id.clone(), data.sent_ms);
                                        bound_u64_map(&roster, &mut peer_hex_gen, &peer_id);
                                        peer_hex_gen.insert(peer_id.clone(), data.match_gen);
                                    } else {
                                        peer_hex_ts.remove(&peer_id);
                                        peer_hex_gen.remove(&peer_id);
                                    }
                                }
                                SwfWireMsg::Perks { data, .. } => {
                                    // NEW-11: Include current cached Perks timestamp from any sender
                                    // (`local_snapshot.perks`) so a peer with a slower PC clock
                                    // publishing richer Match 2 Perks is never rejected by `stale_vs_cur`.
                                    let min_ts = last_intro_ms
                                        .max(
                                            live_perks_freshness
                                                .get(&peer_id)
                                                .map_or(0, |&ts| ts.saturating_add(1)),
                                        )
                                        .max(
                                            local_snapshot
                                                .perks
                                                .as_ref()
                                                .map_or(0, |cur| cur.sent_ms.saturating_add(1)),
                                        );
                                    if data.sent_ms > 0 && data.sent_ms < min_ts {
                                        data.sent_ms = min_ts;
                                    }
                                    let replace = local_snapshot.perks.as_ref().is_none_or(|cur| {
                                        cur.sent_ms == 0
                                            || (data.sent_ms > 0 && data.sent_ms >= cur.sent_ms)
                                    });
                                    if replace {
                                        local_snapshot.perks = Some(data.clone());
                                    }
                                    bound_u64_map(&roster, &mut live_perks_freshness, &peer_id);
                                    live_perks_freshness.insert(peer_id.clone(), data.sent_ms);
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
                                    state.lock_or_recover().apply_member_chase(
                                        &peer_id,
                                        local_in_chase,
                                        local_chase_ms,
                                        local_last_chase,
                                    );
                                    if !*in_chase
                                        && !is_any_member_active(
                                            &roster,
                                            &peer_hexes,
                                            in_match,
                                            local_in_chase,
                                        )
                                    {
                                        local_snapshot = SwfRoomSnapshotWire::default();
                                        peer_hexes.clear();
                                        peer_hex_ts.clear();
                                        peer_hex_gen.clear();
                                        peer_hex_freshness.clear();
                                        peer_pins.clear();
                                        pin_delete_tombstones.clear();
                                        pin_clear_all_tombstones.clear();
                                        peer_max_pin_sent_ms.clear();
                                        live_map_freshness.clear();
                                        live_perks_freshness.clear();
                                        last_intro_ms = 0;
                                        intro_filter_ms = 0;
                                        last_intro_gen = 0;
                                        intro_filter_gen = 0;
                                        last_intro_at = None;
                                    }
                                }
                                SwfWireMsg::MapPin { pin, .. } => {
                                    let pin_gen_floor = last_intro_gen.max(intro_filter_gen);
                                    if !super::pin_matches_room_context(
                                        pin,
                                        pin_gen_floor,
                                        local_snapshot.map.as_ref(),
                                    ) {
                                        continue;
                                    }
                                    pin.peer_id = peer_id.clone();
                                    pin.nick = nick_clean.clone();
                                    let ts = pin
                                        .sent_ms
                                        .max(now_epoch_ms())
                                        .max(last_intro_ms)
                                        .max(local_pin_clock_ms.saturating_add(1));
                                    pin.sent_ms = ts;
                                    local_pin_clock_ms = ts;
                                    if !super::codec::sanitize_map_pin(pin) {
                                        continue;
                                    }
                                    if let Some(ref kp) = local_pin_kp {
                                        let payload = cloud_pin_sign_payload(&room_topic, pin);
                                        let Some(sig) = kp.sign(&payload) else {
                                            continue;
                                        };
                                        pin.auth_sig = sig;
                                    }
                                    let _ = super::upsert_peer_pin(
                                        &mut peer_pins,
                                        pin.clone(),
                                        &peer_id,
                                        &nick_clean,
                                        Instant::now(),
                                    );
                                }
                                SwfWireMsg::MapPinRemove {
                                    pin_id,
                                    sent_ms,
                                    auth_sig,
                                    ..
                                } => {
                                    let clean_id: String = pin_id
                                        .trim()
                                        .chars()
                                        .filter(|c| !c.is_control())
                                        .take(48)
                                        .collect();
                                    *pin_id = clean_id.clone();
                                    let ts = (*sent_ms)
                                        .max(now_epoch_ms())
                                        .max(local_pin_clock_ms.saturating_add(1));
                                    *sent_ms = ts;
                                    local_pin_clock_ms = ts;
                                    if let Some(ref kp) = local_pin_kp {
                                        let payload = cloud_pin_remove_sign_payload(
                                            &room_topic,
                                            &peer_id,
                                            &clean_id,
                                            ts,
                                        );
                                        let Some(sig) = kp.sign(&payload) else {
                                            continue;
                                        };
                                        *auth_sig = sig;
                                    }
                                    super::remove_peer_pin(&mut peer_pins, &peer_id, &clean_id);
                                    record_pin_tombstone(
                                        &mut pin_delete_tombstones,
                                        &mut pin_clear_all_tombstones,
                                        &peer_id,
                                        &clean_id,
                                        ts,
                                        Instant::now(),
                                    );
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

                // 2. Periodic MQTT keepalive + RTT ping (12s), fast dead-socket detection (10s unacked ping / 28s idle),
                //    one-shot 2.5s solo discovery retry for simultaneous joins, and 15s presence heartbeat.
                if last_ping.elapsed() >= Duration::from_secs(12) {
                    if mqtt.ping().is_err() {
                        break;
                    }
                    last_ping = Instant::now();
                    ping_sent_at = Some(Instant::now());
                }
                if ping_sent_at.is_some_and(|sent| sent.elapsed() >= Duration::from_secs(10))
                    || last_pong.elapsed() >= Duration::from_secs(28)
                {
                    break;
                }
                if !solo_retry_sent
                    && roster.len() <= 1
                    && connected_at.elapsed() >= Duration::from_millis(2500)
                {
                    solo_retry_sent = true;
                    let retry_hello = make_self_hello(
                        local_in_chase,
                        local_chase_ms,
                        local_chase_updated_at,
                        local_last_chase,
                        can_scan_map,
                        can_scan_hex,
                        in_match,
                        true,
                    );
                    if publish_msg(&mut mqtt, &retry_hello).is_err() {
                        break;
                    }
                }
                if last_hello_hb.elapsed() >= Duration::from_secs(15) {
                    let hb = make_self_hello(
                        local_in_chase,
                        local_chase_ms,
                        local_chase_updated_at,
                        local_last_chase,
                        can_scan_map,
                        can_scan_hex,
                        in_match,
                        false,
                    );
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
                        peer_hex_ts.retain(|id, _| id.is_empty() || roster.contains_key(id));
                        peer_hex_gen.retain(|id, _| id.is_empty() || roster.contains_key(id));
                        peer_pins.retain(|(p, _)| roster.contains_key(&p.peer_id));
                        peer_auth_keys.retain(|id, _| roster.contains_key(id));
                        peer_auth_epochs.retain(|id, _| roster.contains_key(id));
                        peer_last_pin_rm_ms.retain(|id, _| roster.contains_key(id));
                        prune_freshness_maps(
                            &roster,
                            &mut peer_hex_freshness,
                            &mut live_map_freshness,
                            &mut live_perks_freshness,
                        );
                        local_snapshot.hex =
                            super::recompute_peer_hex_snapshot(&peer_hexes, now_epoch_ms());
                        if !is_any_member_active(&roster, &peer_hexes, in_match, local_in_chase) {
                            local_snapshot = SwfRoomSnapshotWire::default();
                            peer_hexes.clear();
                            peer_hex_ts.clear();
                            peer_hex_gen.clear();
                            peer_hex_freshness.clear();
                            peer_pins.clear();
                            pin_delete_tombstones.clear();
                            pin_clear_all_tombstones.clear();
                            peer_max_pin_sent_ms.clear();
                            live_map_freshness.clear();
                            live_perks_freshness.clear();
                            last_intro_ms = 0;
                            intro_filter_ms = 0;
                            last_intro_gen = 0;
                            intro_filter_gen = 0;
                            last_intro_at = None;
                        }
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
                            SwfWireMsg::Hello {
                                member,
                                want_reply,
                                auth_pk,
                                auth_epoch,
                                auth_sig,
                            } if member.peer_id != peer_id => {
                                let before_stale = roster.len();
                                roster.retain(|id, (_, seen, _)| {
                                    id == &peer_id
                                        || seen.elapsed() < Duration::from_secs(MEMBER_STALE_SECS)
                                });
                                if roster.len() != before_stale {
                                    peer_hexes
                                        .retain(|(id, _)| id.is_empty() || roster.contains_key(id));
                                    peer_hex_ts
                                        .retain(|id, _| id.is_empty() || roster.contains_key(id));
                                    peer_hex_gen
                                        .retain(|id, _| id.is_empty() || roster.contains_key(id));
                                    peer_pins.retain(|(p, _)| roster.contains_key(&p.peer_id));
                                    peer_auth_keys.retain(|id, _| roster.contains_key(id));
                                    peer_auth_epochs.retain(|id, _| roster.contains_key(id));
                                    peer_last_pin_rm_ms.retain(|id, _| roster.contains_key(id));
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
                                        let msg = "Комната заполнена (максимум 4 игрока)".to_string();
                                        st.push_diag(SwfDiagDir::Warn, "conn", msg.clone());
                                        st.error = Some(msg);
                                        drop(st);
                                        crate::ui::notify_ui_repaint_if_visible();
                                        break;
                                    }
                                    if want_reply {
                                        let reply = make_self_hello(
                                            local_in_chase,
                                            local_chase_ms,
                                            local_chase_updated_at,
                                            local_last_chase,
                                            can_scan_map,
                                            can_scan_hex,
                                            in_match,
                                            false,
                                        );
                                        let _ = publish_msg(&mut mqtt, &reply);
                                    }
                                    continue;
                                }
                                let now = Instant::now();
                                let peer_for_snap = member.peer_id.clone();
                                let peer_nick = member.nick.clone();
                                // TOFU-pin per-member ECDSA P-256 public key on first signed Hello
                                // and verify Hello authorship so room peers cannot hijack keys or
                                // forge Lobby-exit pin clears for another teammate!
                                let mut hello_pin_auth_ok = true;
                                if let Some(pinned_pk) = peer_auth_keys.get(&peer_for_snap) {
                                    let seen_epoch =
                                        peer_auth_epochs.get(&peer_for_snap).copied().unwrap_or(0);
                                    let same_pk =
                                        auth_pk.as_deref().is_some_and(|pk| pk == pinned_pk);
                                    let epoch_ok = auth_epoch >= seen_epoch;
                                    let sig_ok = same_pk
                                        && epoch_ok
                                        && verify_ecdsa_p256_sig(
                                            pinned_pk,
                                            &cloud_hello_sign_payload(
                                                &room_topic,
                                                &peer_for_snap,
                                                member.in_match,
                                                want_reply,
                                                auth_epoch,
                                                pinned_pk,
                                            ),
                                            &auth_sig,
                                        );
                                    if !sig_ok
                                        && (auth_pk.is_some()
                                            || !auth_sig.is_empty()
                                            || auth_epoch > 0)
                                    {
                                        // Explicitly forged key/signature/stale epoch -> drop entire Hello!
                                        continue;
                                    }
                                    if sig_ok {
                                        peer_auth_epochs
                                            .insert(peer_for_snap.clone(), auth_epoch.max(seen_epoch));
                                    }
                                    hello_pin_auth_ok = sig_ok;
                                } else if let Some(ref pk) = auth_pk {
                                    if validate_ecdsa_p256_public_key_b64(pk).is_some()
                                        && verify_ecdsa_p256_sig(
                                            pk,
                                            &cloud_hello_sign_payload(
                                                &room_topic,
                                                &peer_for_snap,
                                                member.in_match,
                                                want_reply,
                                                auth_epoch,
                                                pk,
                                            ),
                                            &auth_sig,
                                        )
                                    {
                                        peer_auth_keys.insert(peer_for_snap.clone(), pk.clone());
                                        peer_auth_epochs.insert(peer_for_snap.clone(), auth_epoch);
                                    }
                                }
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
                                    peer_hex_ts.remove(&peer_for_snap);
                                    peer_hex_gen.remove(&peer_for_snap);
                                    peer_hex_freshness
                                        .entry(peer_for_snap.clone())
                                        .and_modify(|e| e.1 = false)
                                        .or_insert((0, false));
                                    let mut st = state.lock_or_recover();
                                    st.inbound.push(SwfInboundEvent::Hex {
                                        from_peer_id: peer_for_snap.clone(),
                                        from_nick: peer_nick.clone(),
                                        data: SwfHexWire {
                                            active: false,
                                            names: Vec::new(),
                                            sent_ms,
                                            match_gen: 0,
                                        },
                                        from_snapshot: false,
                                    });
                                }
                                let clear_watermark = peer_max_pin_sent_ms
                                    .get(&peer_for_snap)
                                    .copied()
                                    .unwrap_or(0)
                                    .max(
                                        peer_pins
                                            .iter()
                                            .filter(|(p, _)| p.peer_id == peer_for_snap)
                                            .map(|(p, _)| p.sent_ms)
                                            .max()
                                            .unwrap_or(0),
                                    );
                                let cleared_stale_pins = hello_pin_auth_ok
                                    && want_reply
                                    && super::remove_peer_pin(&mut peer_pins, &peer_for_snap, "");
                                if cleared_stale_pins {
                                    record_pin_tombstone(
                                        &mut pin_delete_tombstones,
                                        &mut pin_clear_all_tombstones,
                                        &peer_for_snap,
                                        "",
                                        clear_watermark,
                                        now,
                                    );
                                    state
                                        .lock_or_recover()
                                        .inbound
                                        .push(SwfInboundEvent::MapPinRemove {
                                            from_peer_id: peer_for_snap.clone(),
                                            pin_id: String::new(),
                                        });
                                }
                                let prev_in_match = roster
                                    .get(&member.peer_id)
                                    .is_some_and(|(old, _, _)| old.in_match);
                                let prev_chase_at = roster
                                    .get(&member.peer_id)
                                    .filter(|(old, _, _)| {
                                        old.in_chase == member.in_chase
                                            && old.chase_elapsed_ms == member.chase_elapsed_ms
                                    })
                                    .map(|(_, _, cat)| *cat)
                                    .unwrap_or(now);
                                let mut next_member = member;
                                if !hello_pin_auth_ok && prev_in_match && !next_member.in_match {
                                    // Unauthenticated Hello cannot forge a Lobby exit (`in_match: true -> false`).
                                    next_member.in_match = true;
                                }
                                let peer_exited_match = prev_in_match && !next_member.in_match;
                                roster.insert(next_member.peer_id.clone(), (next_member, now, prev_chase_at));
                                if peer_exited_match {
                                    local_snapshot.hex = super::remove_peer_hex_snapshot(
                                        &mut peer_hexes,
                                        &peer_for_snap,
                                        now_epoch_ms(),
                                    );
                                    peer_hex_ts.remove(&peer_for_snap);
                                    peer_hex_gen.remove(&peer_for_snap);
                                    if hello_pin_auth_ok {
                                        let exit_watermark = peer_max_pin_sent_ms
                                            .get(&peer_for_snap)
                                            .copied()
                                            .unwrap_or(0)
                                            .max(
                                                peer_pins
                                                    .iter()
                                                    .filter(|(p, _)| p.peer_id == peer_for_snap)
                                                    .map(|(p, _)| p.sent_ms)
                                                    .max()
                                                    .unwrap_or(0),
                                            );
                                        super::remove_peer_pin(&mut peer_pins, &peer_for_snap, "");
                                        record_pin_tombstone(
                                            &mut pin_delete_tombstones,
                                            &mut pin_clear_all_tombstones,
                                            &peer_for_snap,
                                            "",
                                            exit_watermark,
                                            now,
                                        );
                                        state
                                            .lock_or_recover()
                                            .inbound
                                            .push(SwfInboundEvent::MapPinRemove {
                                                from_peer_id: peer_for_snap.clone(),
                                                pin_id: String::new(),
                                            });
                                    }
                                    peer_hex_freshness
                                        .entry(peer_for_snap.clone())
                                        .and_modify(|e| e.1 = false)
                                        .or_insert((0, false));
                                    if !is_any_member_active(
                                        &roster,
                                        &peer_hexes,
                                        in_match,
                                        local_in_chase,
                                    ) {
                                        local_snapshot = SwfRoomSnapshotWire::default();
                                        peer_hexes.clear();
                                        peer_hex_ts.clear();
                                        peer_hex_gen.clear();
                                        peer_hex_freshness.clear();
                                        peer_pins.clear();
                                        pin_delete_tombstones.clear();
                                        pin_clear_all_tombstones.clear();
                                        peer_max_pin_sent_ms.clear();
                                        live_map_freshness.clear();
                                        live_perks_freshness.clear();
                                        last_intro_ms = 0;
                                        intro_filter_ms = 0;
                                        last_intro_gen = 0;
                                        intro_filter_gen = 0;
                                        last_intro_at = None;
                                    }
                                }
                                // Drain any buffered Snapshot pins waiting for this peer's own Hello key!
                                pending_snap_pins
                                    .retain(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(5));
                                if let Some(pinned_pk) = peer_auth_keys.get(&peer_for_snap) {
                                    let snap_pin_gen_floor = last_intro_gen.max(intro_filter_gen);
                                    let mut ready_pins: Vec<SwfMapPinWire> = Vec::new();
                                    let mut remaining: Vec<(SwfMapPinWire, Instant)> =
                                        Vec::with_capacity(pending_snap_pins.len());
                                    for (mut cand, queued_at) in pending_snap_pins.drain(..) {
                                        if cand.peer_id != peer_for_snap {
                                            remaining.push((cand, queued_at));
                                            continue;
                                        }
                                        let extra_ms = now
                                            .saturating_duration_since(queued_at)
                                            .as_millis()
                                            .min(u32::MAX as u128)
                                            as u32;
                                        cand.age_ms = cand.age_ms.saturating_add(extra_ms);
                                        if !super::codec::sanitize_map_pin(&mut cand)
                                            || !super::pin_matches_room_context(
                                                &cand,
                                                snap_pin_gen_floor,
                                                local_snapshot.map.as_ref(),
                                            )
                                            || !verify_ecdsa_p256_sig(
                                                pinned_pk,
                                                &cloud_pin_sign_payload(&room_topic, &cand),
                                                &cand.auth_sig,
                                            )
                                        {
                                            continue;
                                        }
                                        let age = Duration::from_millis(u64::from(cand.age_ms));
                                        let created_at = now.checked_sub(age).unwrap_or(now);
                                        if is_pin_tombstoned(
                                            &pin_delete_tombstones,
                                            &pin_clear_all_tombstones,
                                            &cand.peer_id,
                                            &cand.id,
                                            cand.sent_ms,
                                            created_at,
                                            now,
                                        ) {
                                            continue;
                                        }
                                        if let Some(clean_pin) = super::upsert_peer_pin(
                                            &mut peer_pins,
                                            cand,
                                            &peer_for_snap,
                                            &peer_nick,
                                            now,
                                        ) {
                                            if clean_pin.sent_ms > 0 {
                                                peer_max_pin_sent_ms
                                                    .entry(peer_for_snap.clone())
                                                    .and_modify(|m| *m = (*m).max(clean_pin.sent_ms))
                                                    .or_insert(clean_pin.sent_ms);
                                            }
                                            ready_pins.push(clean_pin);
                                        }
                                    }
                                    pending_snap_pins = remaining;
                                    if !ready_pins.is_empty() {
                                        let mut st = state.lock_or_recover();
                                        for pin in ready_pins {
                                            st.inbound.push(SwfInboundEvent::MapPin {
                                                from_peer_id: peer_for_snap.clone(),
                                                from_nick: peer_nick.clone(),
                                                pin,
                                                from_snapshot: true,
                                            });
                                        }
                                    }
                                }
                                push_roster(&roster);
                                crate::ui::notify_ui_repaint_if_visible();

                                if want_reply
                                    || (is_new && connected_at.elapsed() >= Duration::from_secs(2))
                                {
                                    let reply = make_self_hello(
                                        local_in_chase,
                                        local_chase_ms,
                                        local_chase_updated_at,
                                        local_last_chase,
                                        can_scan_map,
                                        can_scan_hex,
                                        in_match,
                                        false,
                                    );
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
                                    let snap_pins =
                                        super::snapshot_peer_pins(&mut peer_pins, Instant::now());
                                    let has_snap = local_snapshot.map.is_some()
                                        || local_snapshot.hex.as_ref().is_some_and(|h| h.active)
                                        || local_snapshot.perks.is_some()
                                        || !snap_pins.is_empty();
                                    if has_snap {
                                        let hex_ts_by_peer = peer_hexes
                                            .iter()
                                            .filter_map(|(id, _)| {
                                                peer_hex_ts.get(id).copied().map(|ts| (id.clone(), ts))
                                            })
                                            .collect();
                                        let hex_gen_by_peer = peer_hexes
                                            .iter()
                                            .filter_map(|(id, _)| {
                                                peer_hex_gen
                                                    .get(id)
                                                    .copied()
                                                    .filter(|&g| g > 0)
                                                    .map(|g| (id.clone(), g))
                                            })
                                            .collect();
                                        let snap_msg = SwfWireMsg::Snapshot {
                                            peer_id: peer_id.clone(),
                                            target_peer_id: Some(peer_for_snap),
                                            snapshot: SwfRoomSnapshotWire {
                                                map: local_snapshot.map.clone(),
                                                hex_by_peer: peer_hexes.clone(),
                                                hex_ts_by_peer,
                                                hex_gen_by_peer,
                                                authoritative_hex: false,
                                                hex: local_snapshot
                                                    .hex
                                                    .clone()
                                                    .filter(|h| h.active),
                                                perks: local_snapshot.perks.clone(),
                                                map_pins: snap_pins,
                                                authoritative_pins: false,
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
                                // later joiners still inherit the active room state! Filter out any
                                // older Map/Perks or already-cleansed Hex owners BEFORE forwarding
                                // so a lagging leader can never resurrect cleansed Hexes or clobber
                                // newer live updates!
                                // Check Hex in THIS snapshot against `prev_intro_filter_ms` and
                                // Perks against `prev_last_intro_ms` so pre-map Hexes bundled
                                // alongside a fresh `from_intro: true` Map are never dropped or
                                // timestamp-inflated (preserving sender clock monotonicity).
                                let prev_last_intro_ms = last_intro_ms;
                                let prev_intro_filter_ms = intro_filter_ms;
                                let prev_last_intro_gen = last_intro_gen;
                                let prev_intro_filter_gen = intro_filter_gen;
                                // A snapshot carrying the accepted current-match `map` attests
                                // that its bundled pre-map Hexes belong to this match (use
                                // `prev_intro_filter_*`), whereas a mapless snapshot has no
                                // match context and must clear `prev_last_intro_*` (R03/NEW-01a).
                                let snap_hex_floor = if snapshot.map.is_some() {
                                    prev_intro_filter_ms
                                } else {
                                    prev_last_intro_ms
                                };
                                let snap_hex_gen_floor = if snapshot.map.is_some() {
                                    prev_intro_filter_gen
                                } else {
                                    prev_last_intro_gen
                                };
                                let mut deliver_snap = SwfRoomSnapshotWire::default();
                                if let Some(ref map) = snapshot.map {
                                    let replace = local_snapshot.map.as_ref().is_none_or(|cur| {
                                        cur.sent_ms == 0
                                            || (map.sent_ms > 0 && map.sent_ms >= cur.sent_ms)
                                    });
                                    if !replace {
                                        // Stale cross-match snapshot (older/undated Map): reject
                                        // the ENTIRE snapshot so Match 1 Perks/Hex cannot bleed
                                        // into an empty Match 2 cache!
                                        continue;
                                    }
                                    let prev_map = local_snapshot.map.as_ref();
                                    if prev_map.is_some_and(|cur| !super::same_pin_map_wire(cur, map)) {
                                        peer_pins.clear();
                                    }
                                    let same_recent_intro = prev_map.is_some_and(|cur| {
                                        cur.from_intro
                                            && super::same_pin_map_wire(cur, map)
                                            && last_intro_at.is_some_and(|at| {
                                                at.elapsed() < super::SAME_INTRO_WINDOW
                                            })
                                    });
                                    let is_newer_intro = map.from_intro
                                        && !same_recent_intro
                                        && prev_map.is_none_or(|cur| {
                                            cur.sent_ms == 0 || map.sent_ms > cur.sent_ms
                                        });
                                    if is_newer_intro {
                                        local_snapshot.perks = None;
                                        live_perks_freshness.clear();
                                        peer_pins.clear();
                                        if prev_map.is_some() {
                                            local_snapshot.hex = retain_peer_hexes_from_gen(
                                                &mut peer_hexes,
                                                &mut peer_hex_ts,
                                                &mut peer_hex_gen,
                                                &mut peer_hex_freshness,
                                                map.match_gen,
                                            );
                                            intro_filter_ms = intro_filter_ms.max(map.sent_ms);
                                            intro_filter_gen = intro_filter_gen.max(map.match_gen);
                                        }
                                        last_intro_at = Some(Instant::now());
                                        last_intro_ms = last_intro_ms.max(map.sent_ms);
                                        last_intro_gen = last_intro_gen.max(map.match_gen);
                                    }
                                    local_snapshot.map = Some(map.clone());
                                    deliver_snap.map = Some(map.clone());
                                }
                                let snap_sent_ms = snapshot.hex.as_ref().map_or(0, |h| h.sent_ms);
                                if !snapshot.hex_by_peer.is_empty() {
                                    for (id, names) in snapshot.hex_by_peer.iter().take(8) {
                                        if id == &peer_id {
                                            continue;
                                        }
                                        // Forwarded anonymous `""` bucket has no owner attribution;
                                        // block it whenever ANY cleanse/Leave tombstone exists!
                                        if id.is_empty()
                                            && peer_hex_freshness
                                                .values()
                                                .any(|&(_, active)| !active)
                                        {
                                            continue;
                                        }
                                        // Never substitute another owner's aggregate timestamp for
                                        // a missing per-owner timestamp in multi-owner legacy snapshots!
                                        let explicit_owner_ts = snapshot
                                            .hex_ts_by_peer
                                            .iter()
                                            .find(|(k, _)| k == id)
                                            .map(|(_, ts)| *ts);
                                        let entry_ts = explicit_owner_ts.unwrap_or(
                                            if snapshot.hex_by_peer.len() <= 1 {
                                                snap_sent_ms
                                            } else {
                                                0
                                            },
                                        );
                                        let entry_gen = snapshot
                                            .hex_gen_by_peer
                                            .iter()
                                            .find(|(k, _)| k == id)
                                            .map_or(0, |(_, g)| *g);
                                        let blocked_by_intro =
                                            if entry_gen > 0 && snap_hex_gen_floor > 0 {
                                                entry_gen < snap_hex_gen_floor
                                            } else {
                                                snap_hex_floor > 0
                                                    && (entry_ts == 0 || entry_ts < snap_hex_floor)
                                            };
                                        if blocked_by_intro {
                                            continue;
                                        }
                                        let stale_owner = peer_hex_freshness.get(id).is_some_and(
                                            |&(seen_ts, seen_active)| {
                                                if !seen_active {
                                                    // Never resurrect a live cleanse / Leave unless
                                                    // the snapshot carries an EXPLICIT strictly newer
                                                    // per-owner timestamp from that owner's clock.
                                                    !explicit_owner_ts.is_some_and(|ts| {
                                                        ts > 0 && seen_ts > 0 && ts > seen_ts
                                                    })
                                                } else {
                                                    // Allow equal timestamps so SyncReq / Lobby->Match
                                                    // catch-up snapshots deliver active Hex cleanly, while
                                                    // blocking older or undated downgrades.
                                                    seen_ts > 0
                                                        && (entry_ts == 0 || entry_ts < seen_ts)
                                                }
                                            },
                                        );
                                        if stale_owner {
                                            continue;
                                        }
                                        super::update_peer_hex_snapshot(
                                            &mut peer_hexes, id, true, names, entry_ts,
                                        );
                                        bound_u64_map(&roster, &mut peer_hex_ts, id);
                                        peer_hex_ts.insert(id.clone(), entry_ts);
                                        bound_u64_map(&roster, &mut peer_hex_gen, id);
                                        peer_hex_gen.insert(id.clone(), entry_gen);
                                        bound_hex_map(&roster, &mut peer_hex_freshness, id);
                                        peer_hex_freshness.insert(id.clone(), (entry_ts, true));
                                        deliver_snap.hex_by_peer.push((id.clone(), names.clone()));
                                        if entry_gen > 0 {
                                            deliver_snap
                                                .hex_gen_by_peer
                                                .push((id.clone(), entry_gen));
                                        }
                                    }
                                    if !deliver_snap.hex_by_peer.is_empty() {
                                        deliver_snap.hex = snapshot.hex.clone().filter(|h| h.active);
                                    }
                                    local_snapshot.hex = super::recompute_peer_hex_snapshot(
                                        &peer_hexes,
                                        snap_sent_ms,
                                    );
                                } else if let Some(hex) = snapshot.hex.as_ref().filter(|h| h.active) {
                                    // An aggregate-only legacy snapshot lacks per-owner attribution
                                    // and per-owner timestamps; never let it resurrect into `""`
                                    // once any peer has recorded a live cleanse/Leave tombstone
                                    // or across a Match 2 intro boundary!
                                    let blocked_by_cleanse =
                                        peer_hex_freshness.values().any(|&(_, active)| !active)
                                            || (snap_hex_floor > 0
                                                && (snap_sent_ms == 0
                                                    || snap_sent_ms < snap_hex_floor));
                                    if !blocked_by_cleanse {
                                        super::update_peer_hex_snapshot(
                                            &mut peer_hexes, "", true, &hex.names, snap_sent_ms,
                                        );
                                        deliver_snap.hex = Some(hex.clone());
                                        local_snapshot.hex = super::recompute_peer_hex_snapshot(
                                            &peer_hexes,
                                            snap_sent_ms,
                                        );
                                    }
                                }
                                if let Some(ref perks) = snapshot.perks {
                                    let older_than_intro = prev_last_intro_ms > 0
                                        && (perks.sent_ms == 0 || perks.sent_ms < prev_last_intro_ms);
                                    let cur_ts = local_snapshot.perks.as_ref().map_or(0, |c| c.sent_ms);
                                    let replace = !older_than_intro
                                        && local_snapshot
                                            .perks
                                            .as_ref()
                                            .is_none_or(|cur| perks_replaces_cached(cur, perks));
                                    if replace {
                                        let mut stored = perks.clone();
                                        stored.sent_ms = stored.sent_ms.max(cur_ts);
                                        local_snapshot.perks = Some(stored);
                                        deliver_snap.perks = Some(perks.clone());
                                    }
                                }
                                let now_snap = Instant::now();
                                let snap_pin_gen_floor = last_intro_gen.max(intro_filter_gen);
                                // Finding #11: Require the snapshot sender to be in `roster` AND
                                // verify EVERY pin's ECDSA P-256 signature against its claimed
                                // author's pinned `auth_pk` (if the author's Hello hasn't arrived
                                // yet during a simultaneous 3-4 player join, buffer up to 5s until
                                // their own signed Hello arrives; never accept unverified pins!).
                                if roster.contains_key(&from) {
                                    for pin in snapshot
                                        .map_pins
                                        .iter()
                                        .take(super::pins::MAX_PINS_TOTAL)
                                    {
                                        if pin.peer_id.is_empty() || pin.peer_id == peer_id {
                                            continue;
                                        }
                                        let mut cand = pin.clone();
                                        if !super::codec::sanitize_map_pin(&mut cand) {
                                            continue;
                                        }
                                        if cand.auth_sig.is_empty() {
                                            continue;
                                        }
                                        if !super::pin_matches_room_context(
                                            &cand,
                                            snap_pin_gen_floor,
                                            local_snapshot.map.as_ref(),
                                        ) {
                                            continue;
                                        }
                                        if cand.match_gen == 0
                                            && last_intro_ms > 0
                                            && (cand.sent_ms == 0 || cand.sent_ms < last_intro_ms)
                                        {
                                            continue;
                                        }
                                        let age = Duration::from_millis(u64::from(cand.age_ms));
                                        let created_at =
                                            now_snap.checked_sub(age).unwrap_or(now_snap);
                                        if is_pin_tombstoned(
                                            &pin_delete_tombstones,
                                            &pin_clear_all_tombstones,
                                            &cand.peer_id,
                                            &cand.id,
                                            cand.sent_ms,
                                            created_at,
                                            now_snap,
                                        ) {
                                            continue;
                                        }
                                        let Some((owner_member, _, _)) = roster.get(&cand.peer_id)
                                        else {
                                            // Author's own Hello may still be in flight during join;
                                            // hold briefly and verify once their signed Hello pins auth_pk.
                                            if pending_snap_pins.len() >= super::pins::MAX_PINS_TOTAL
                                            {
                                                pending_snap_pins.remove(0);
                                            }
                                            pending_snap_pins.push((cand, now_snap));
                                            continue;
                                        };
                                        let Some(owner_pk) = peer_auth_keys.get(&cand.peer_id)
                                        else {
                                            continue;
                                        };
                                        if !verify_ecdsa_p256_sig(
                                            owner_pk,
                                            &cloud_pin_sign_payload(&room_topic, &cand),
                                            &cand.auth_sig,
                                        ) {
                                            continue;
                                        }
                                        if let Some(clean_pin) = super::upsert_peer_pin(
                                            &mut peer_pins,
                                            cand,
                                            &pin.peer_id,
                                            &owner_member.nick,
                                            now_snap,
                                        ) {
                                            if clean_pin.sent_ms > 0 {
                                                peer_max_pin_sent_ms
                                                    .entry(clean_pin.peer_id.clone())
                                                    .and_modify(|m| *m = (*m).max(clean_pin.sent_ms))
                                                    .or_insert(clean_pin.sent_ms);
                                            }
                                            deliver_snap.map_pins.push(clean_pin);
                                        }
                                    }
                                }
                                let has_delivery = deliver_snap.map.is_some()
                                    || deliver_snap.hex.is_some()
                                    || !deliver_snap.hex_by_peer.is_empty()
                                    || deliver_snap.perks.is_some()
                                    || !deliver_snap.map_pins.is_empty();
                                if has_delivery {
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    st.push_welcome_snapshot(deliver_snap);
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::SyncReq { peer_id: from } if from != peer_id => {
                                let is_snap_leader = is_host
                                    || (!roster
                                        .iter()
                                        .any(|(k, (m, _, _))| k != &from && m.is_host)
                                        && roster
                                            .keys()
                                            .filter(|k| *k != &from)
                                            .min()
                                            .is_some_and(|k| k == &peer_id));
                                if is_snap_leader {
                                    let snap_pins =
                                        super::snapshot_peer_pins(&mut peer_pins, Instant::now());
                                    let has_snap = local_snapshot.map.is_some()
                                        || local_snapshot.hex.as_ref().is_some_and(|h| h.active)
                                        || local_snapshot.perks.is_some()
                                        || !snap_pins.is_empty();
                                    if has_snap {
                                        let hex_ts_by_peer = peer_hexes
                                            .iter()
                                            .filter_map(|(id, _)| {
                                                peer_hex_ts.get(id).copied().map(|ts| (id.clone(), ts))
                                            })
                                            .collect();
                                        let hex_gen_by_peer = peer_hexes
                                            .iter()
                                            .filter_map(|(id, _)| {
                                                peer_hex_gen
                                                    .get(id)
                                                    .copied()
                                                    .filter(|&g| g > 0)
                                                    .map(|g| (id.clone(), g))
                                            })
                                            .collect();
                                        let snap_msg = SwfWireMsg::Snapshot {
                                            peer_id: peer_id.clone(),
                                            target_peer_id: Some(from.clone()),
                                            snapshot: SwfRoomSnapshotWire {
                                                map: local_snapshot.map.clone(),
                                                hex_by_peer: peer_hexes.clone(),
                                                hex_ts_by_peer,
                                                hex_gen_by_peer,
                                                authoritative_hex: false,
                                                hex: local_snapshot
                                                    .hex
                                                    .clone()
                                                    .filter(|h| h.active),
                                                perks: local_snapshot.perks.clone(),
                                                map_pins: snap_pins,
                                                authoritative_pins: false,
                                            },
                                        };
                                        let _ = publish_msg(&mut mqtt, &snap_msg);
                                    }
                                }
                                let mut st = state.lock_or_recover();
                                st.diag_summary.sync_req_rx =
                                    st.diag_summary.sync_req_rx.saturating_add(1);
                                st.inbound.push(SwfInboundEvent::SyncRequested {
                                    from_peer_id: from,
                                });
                                drop(st);
                            }
                            SwfWireMsg::Leave {
                                peer_id: from,
                                auth_epoch,
                                auth_sig,
                            } if from != peer_id => {
                                // Finding #11: A key-pinned peer CANNOT be evicted or stripped of
                                // its pinned ECDSA key/pins by an unsigned or forged `Leave`!
                                if let Some(pinned_pk) = peer_auth_keys.get(&from) {
                                    let seen_epoch =
                                        peer_auth_epochs.get(&from).copied().unwrap_or(0);
                                    let leave_ok = auth_epoch >= seen_epoch
                                        && verify_ecdsa_p256_sig(
                                            pinned_pk,
                                            &cloud_leave_sign_payload(
                                                &room_topic,
                                                &from,
                                                auth_epoch,
                                                pinned_pk,
                                            ),
                                            &auth_sig,
                                        );
                                    if !leave_ok {
                                        continue;
                                    }
                                }
                                local_snapshot.hex = super::remove_peer_hex_snapshot(
                                    &mut peer_hexes,
                                    &from,
                                    now_epoch_ms(),
                                );
                                peer_hex_ts.remove(&from);
                                peer_hex_gen.remove(&from);
                                let leave_watermark = peer_max_pin_sent_ms
                                    .get(&from)
                                    .copied()
                                    .unwrap_or(0)
                                    .max(
                                        peer_pins
                                            .iter()
                                            .filter(|(p, _)| p.peer_id == from)
                                            .map(|(p, _)| p.sent_ms)
                                            .max()
                                            .unwrap_or(0),
                                    );
                                super::remove_peer_pin(&mut peer_pins, &from, "");
                                peer_auth_keys.remove(&from);
                                peer_auth_epochs.remove(&from);
                                peer_last_pin_rm_ms.remove(&from);
                                pending_snap_pins.retain(|(p, _)| p.peer_id != from);
                                record_pin_tombstone(
                                    &mut pin_delete_tombstones,
                                    &mut pin_clear_all_tombstones,
                                    &from,
                                    "",
                                    leave_watermark,
                                    Instant::now(),
                                );
                                live_map_freshness.remove(&from);
                                live_perks_freshness.remove(&from);
                                peer_hex_freshness
                                    .entry(from.clone())
                                    .and_modify(|e| e.1 = false)
                                    .or_insert((0, false));
                                let removed = roster.remove(&from).is_some();
                                prune_freshness_maps(
                                    &roster,
                                    &mut peer_hex_freshness,
                                    &mut live_map_freshness,
                                    &mut live_perks_freshness,
                                );
                                // R01: If the last active peer disconnects while remaining peers
                                // are in Lobby, wipe shared Map/Perks immediately!
                                if !is_any_member_active(
                                    &roster,
                                    &peer_hexes,
                                    in_match,
                                    local_in_chase,
                                ) {
                                    local_snapshot = SwfRoomSnapshotWire::default();
                                    peer_hexes.clear();
                                    peer_hex_ts.clear();
                                    peer_hex_gen.clear();
                                    peer_hex_freshness.clear();
                                    peer_pins.clear();
                                    pin_delete_tombstones.clear();
                                    pin_clear_all_tombstones.clear();
                                    peer_max_pin_sent_ms.clear();
                                    live_map_freshness.clear();
                                    live_perks_freshness.clear();
                                    last_intro_ms = 0;
                                    intro_filter_ms = 0;
                                    last_intro_gen = 0;
                                    intro_filter_gen = 0;
                                    last_intro_at = None;
                                }
                                if removed {
                                    push_roster(&roster);
                                } else {
                                    let mut st = state.lock_or_recover();
                                    st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: from });
                                }
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::Map { peer_id: from, data } if from != peer_id => {
                                let stale_same_sender = live_map_freshness
                                    .get(&from)
                                    .is_some_and(|&prev| {
                                        prev > 0 && (data.sent_ms == 0 || data.sent_ms < prev)
                                    });
                                // Consistent freshness check across BOTH live and snapshot Map
                                // messages (never allow older or undated Map to replace dated state!).
                                let stale_vs_cur = local_snapshot.map.as_ref().is_some_and(|cur| {
                                    cur.sent_ms > 0
                                        && (data.sent_ms == 0 || data.sent_ms < cur.sent_ms)
                                });
                                let older_than_intro = last_intro_ms > 0
                                    && (data.sent_ms == 0 || data.sent_ms < last_intro_ms);
                                if stale_same_sender || stale_vs_cur || older_than_intro {
                                    continue;
                                }
                                if local_snapshot
                                    .map
                                    .as_ref()
                                    .is_some_and(|cur| !super::same_pin_map_wire(cur, &data))
                                {
                                    peer_pins.clear();
                                }
                                if data.from_intro {
                                    let prev_map = local_snapshot.map.as_ref();
                                    let same_recent_intro = prev_map.is_some_and(|cur| {
                                        cur.from_intro
                                            && super::same_pin_map_wire(cur, &data)
                                            && last_intro_at.is_some_and(|at| {
                                                at.elapsed() < super::SAME_INTRO_WINDOW
                                            })
                                    });
                                    if !same_recent_intro {
                                        local_snapshot.perks = None;
                                        live_perks_freshness.clear();
                                        peer_pins.clear();
                                        if prev_map.is_some() {
                                            local_snapshot.hex = retain_peer_hexes_from_gen(
                                                &mut peer_hexes,
                                                &mut peer_hex_ts,
                                                &mut peer_hex_gen,
                                                &mut peer_hex_freshness,
                                                data.match_gen,
                                            );
                                            intro_filter_ms = intro_filter_ms.max(data.sent_ms);
                                            intro_filter_gen = intro_filter_gen.max(data.match_gen);
                                        }
                                        last_intro_at = Some(Instant::now());
                                        last_intro_ms = last_intro_ms.max(data.sent_ms);
                                        last_intro_gen = last_intro_gen.max(data.match_gen);
                                    }
                                }
                                bound_u64_map(&roster, &mut live_map_freshness, &from);
                                live_map_freshness.insert(from.clone(), data.sent_ms);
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
                                let stale_hex = peer_hex_freshness.get(&from).is_some_and(
                                    |&(seen_ts, seen_active)| {
                                        seen_ts > 0
                                            && (data.sent_ms == 0
                                                || data.sent_ms < seen_ts
                                                || (data.sent_ms == seen_ts
                                                    && data.active
                                                    && !seen_active))
                                    },
                                );
                                let older_than_intro = data.active
                                    && if data.match_gen > 0 && intro_filter_gen > 0 {
                                        data.match_gen < intro_filter_gen
                                    } else {
                                        intro_filter_ms > 0
                                            && (data.sent_ms == 0 || data.sent_ms < intro_filter_ms)
                                    };
                                if stale_hex || older_than_intro {
                                    continue;
                                }
                                bound_hex_map(&roster, &mut peer_hex_freshness, &from);
                                peer_hex_freshness
                                    .insert(from.clone(), (data.sent_ms, data.active));
                                if data.active {
                                    bound_u64_map(&roster, &mut peer_hex_ts, &from);
                                    peer_hex_ts.insert(from.clone(), data.sent_ms);
                                    bound_u64_map(&roster, &mut peer_hex_gen, &from);
                                    peer_hex_gen.insert(from.clone(), data.match_gen);
                                } else {
                                    peer_hex_ts.remove(&from);
                                    peer_hex_gen.remove(&from);
                                }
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
                                let stale_same_sender = live_perks_freshness
                                    .get(&from)
                                    .is_some_and(|&prev| {
                                        prev > 0 && (data.sent_ms == 0 || data.sent_ms < prev)
                                    });
                                let undated_vs_dated = local_snapshot
                                    .perks
                                    .as_ref()
                                    .is_some_and(|cur| cur.sent_ms > 0 && data.sent_ms == 0);
                                let older_than_intro = last_intro_ms > 0
                                    && (data.sent_ms == 0 || data.sent_ms < last_intro_ms);
                                if stale_same_sender || undated_vs_dated || older_than_intro {
                                    continue;
                                }
                                bound_u64_map(&roster, &mut live_perks_freshness, &from);
                                live_perks_freshness.insert(from.clone(), data.sent_ms);
                                // NEW-11a: Within the same match (`!older_than_intro`), strictly
                                // richer concurrent Perks from a slower-clock peer ALWAYS upgrade
                                // `local_snapshot.perks` (preserving `max(sent_ms)`), while weaker
                                // concurrent partial Perks never downgrade the cached snapshot yet
                                // still forward to `st.inbound` so disjoint rows can merge locally!
                                let cur_ts = local_snapshot.perks.as_ref().map_or(0, |c| c.sent_ms);
                                if local_snapshot
                                    .perks
                                    .as_ref()
                                    .is_none_or(|cur| perks_replaces_cached(cur, &data))
                                {
                                    let mut stored = data.clone();
                                    stored.sent_ms = stored.sent_ms.max(cur_ts);
                                    local_snapshot.perks = Some(stored);
                                } else if let Some(cur) = local_snapshot.perks.as_mut() {
                                    cur.sent_ms = cur.sent_ms.max(data.sent_ms);
                                }
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                let from_nick = st.nick_for(&from);
                                st.inbound.push(SwfInboundEvent::Perks {
                                    from_peer_id: from,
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
                                if !in_chase
                                    && !is_any_member_active(
                                        &roster,
                                        &peer_hexes,
                                        in_match,
                                        local_in_chase,
                                    )
                                {
                                    local_snapshot = SwfRoomSnapshotWire::default();
                                    peer_hexes.clear();
                                    peer_hex_ts.clear();
                                    peer_hex_gen.clear();
                                    peer_hex_freshness.clear();
                                    peer_pins.clear();
                                    pin_delete_tombstones.clear();
                                    pin_clear_all_tombstones.clear();
                                    peer_max_pin_sent_ms.clear();
                                    live_map_freshness.clear();
                                    live_perks_freshness.clear();
                                    last_intro_ms = 0;
                                    intro_filter_ms = 0;
                                    last_intro_gen = 0;
                                    intro_filter_gen = 0;
                                    last_intro_at = None;
                                }
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.apply_member_chase(&from, in_chase, elapsed_ms, last_sec);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::MapPin { peer_id: from, mut pin } if from != peer_id => {
                                // Finding #11: Validate active roster membership AND cryptographic
                                // ECDSA P-256 signature under the sender's pinned `auth_pk`!
                                let Some((member, _, _)) = roster.get(&from) else {
                                    continue;
                                };
                                let Some(sender_pk) = peer_auth_keys.get(&from) else {
                                    continue;
                                };
                                if !pin.peer_id.is_empty() && pin.peer_id != from {
                                    continue;
                                }
                                pin.peer_id = from.clone();
                                if !super::codec::sanitize_map_pin(&mut pin) {
                                    continue;
                                }
                                if !verify_ecdsa_p256_sig(
                                    sender_pk,
                                    &cloud_pin_sign_payload(&room_topic, &pin),
                                    &pin.auth_sig,
                                ) {
                                    continue;
                                }
                                let pin_gen_floor = last_intro_gen.max(intro_filter_gen);
                                if !super::pin_matches_room_context(
                                    &pin,
                                    pin_gen_floor,
                                    local_snapshot.map.as_ref(),
                                ) {
                                    continue;
                                }
                                if pin.match_gen == 0
                                    && last_intro_ms > 0
                                    && (pin.sent_ms == 0 || pin.sent_ms < last_intro_ms)
                                {
                                    continue;
                                }
                                let now_pin = Instant::now();
                                let age = Duration::from_millis(u64::from(pin.age_ms));
                                let created_at = now_pin.checked_sub(age).unwrap_or(now_pin);
                                if is_pin_tombstoned(
                                    &pin_delete_tombstones,
                                    &pin_clear_all_tombstones,
                                    &from,
                                    &pin.id,
                                    pin.sent_ms,
                                    created_at,
                                    now_pin,
                                ) {
                                    continue;
                                }
                                let nick = member.nick.clone();
                                if let Some(clean_pin) = super::upsert_peer_pin(
                                    &mut peer_pins,
                                    pin,
                                    &from,
                                    &nick,
                                    now_pin,
                                ) {
                                    if clean_pin.sent_ms > 0 {
                                        peer_max_pin_sent_ms
                                            .entry(from.clone())
                                            .and_modify(|m| *m = (*m).max(clean_pin.sent_ms))
                                            .or_insert(clean_pin.sent_ms);
                                    }
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    let from_nick = nick;
                                    st.inbound.push(SwfInboundEvent::MapPin {
                                        from_peer_id: from,
                                        from_nick,
                                        pin: clean_pin,
                                        from_snapshot: false,
                                    });
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::MapPinRemove {
                                peer_id: from,
                                pin_id,
                                sent_ms,
                                auth_sig,
                            } if from != peer_id => {
                                // Finding #11: Require active roster membership, valid ECDSA P-256
                                // signature under `from`'s pinned key, and monotonic `sent_ms`!
                                if !roster.contains_key(&from) {
                                    continue;
                                }
                                let Some(sender_pk) = peer_auth_keys.get(&from) else {
                                    continue;
                                };
                                let clean_id: String = pin_id
                                    .trim()
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .take(48)
                                    .collect();
                                let prev_rm_ms = peer_last_pin_rm_ms.get(&from).copied().unwrap_or(0);
                                if sent_ms == 0 || sent_ms <= prev_rm_ms {
                                    continue;
                                }
                                if !verify_ecdsa_p256_sig(
                                    sender_pk,
                                    &cloud_pin_remove_sign_payload(
                                        &room_topic,
                                        &from,
                                        &clean_id,
                                        sent_ms,
                                    ),
                                    &auth_sig,
                                ) {
                                    continue;
                                }
                                if !clean_id.is_empty()
                                    && peer_pins
                                        .iter()
                                        .any(|(p, _)| p.id == clean_id && p.peer_id != from)
                                {
                                    continue;
                                }
                                peer_last_pin_rm_ms.insert(from.clone(), sent_ms);
                                peer_max_pin_sent_ms
                                    .entry(from.clone())
                                    .and_modify(|m| *m = (*m).max(sent_ms))
                                    .or_insert(sent_ms);
                                super::remove_peer_pin(&mut peer_pins, &from, &clean_id);
                                record_pin_tombstone(
                                    &mut pin_delete_tombstones,
                                    &mut pin_clear_all_tombstones,
                                    &from,
                                    &clean_id,
                                    sent_ms,
                                    Instant::now(),
                                );
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.inbound.push(SwfInboundEvent::MapPinRemove {
                                    from_peer_id: from,
                                    pin_id: clean_id,
                                });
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
            if room_full_abort || stop.load(Ordering::Acquire) {
                break;
            }
            {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.rtt_ms = None;
                st.error = Some("Связь с облаком потеряна — переподключение…".into());
                st.push_diag(SwfDiagDir::Warn, "conn", "cloud link lost — reconnecting");
            }
            crate::ui::notify_ui_repaint_if_visible();
            sleep_stoppable(&stop, backoff_ms);
            backoff_ms = (backoff_ms * 2).min(5000);
        }
    })
}
