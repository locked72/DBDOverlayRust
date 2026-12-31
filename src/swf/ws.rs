use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use native_tls::{TlsConnector, TlsStream};

use crate::sync_util::MutexExt;

use super::codec::{
    base64_encode, connect_tcp_any, now_epoch_ms, random_bytes, sanitize_nick, ws_accept_key,
    SwfWireMsg, MAX_WIRE_FRAME_BYTES, SWF_PROTOCOL_VERSION,
};
use super::direct::sleep_stoppable;
use super::{SwfConnState, SwfDiagDir, SwfInboundEvent, SwfManagerState, SwfOutboundCmd};

enum WsTransport {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl WsTransport {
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

impl Read for WsTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for WsTransport {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedWsUrl {
    pub(super) tls: bool,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) path: String,
}

/// Parses `ws://` or `wss://` (also accepts `https://`/`http://` and upgrades cleanly)
/// and appends `/ws/<ROOM_CODE>` when not already parameterized.
pub(super) fn parse_relay_ws_url(base_url: &str, room_code: &str) -> Result<ParsedWsUrl, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Укажите адрес Relay-сервера в настройках SWF".into());
    }
    let (tls, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        (false, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        (true, trimmed)
    };

    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let (h, tail) = r
            .split_once(']')
            .ok_or_else(|| "Некорректный IPv6 адрес Relay".to_string())?;
        let p = if let Some(ps) = tail.strip_prefix(':') {
            ps.parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| "Некорректный порт Relay".to_string())?
        } else if tail.is_empty() {
            if tls { 443 } else { 80 }
        } else {
            return Err("Некорректный адрес Relay".into());
        };
        (h.to_string(), p)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        let p = ps
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "Некорректный порт Relay".to_string())?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), if tls { 443 } else { 80 })
    };

    if host.is_empty() {
        return Err("Пустой хост Relay-сервера".into());
    }
    let path = if base_path.ends_with("/ws") {
        format!("{base_path}/{room_code}")
    } else if base_path.is_empty() {
        format!("/ws/{room_code}")
    } else {
        format!("{}/ws/{room_code}", base_path.trim_end_matches('/'))
    };
    Ok(ParsedWsUrl {
        tls,
        host,
        port,
        path,
    })
}

pub(super) struct WsClient {
    io: WsTransport,
    read_buf: Vec<u8>,
    frag_buf: Vec<u8>,
    in_fragment: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum WsFrame {
    Text(String),
    Ping(Vec<u8>),
    Pong,
    Close,
}

impl WsClient {
    #[cfg(test)]
    pub(super) fn from_plain_stream(stream: TcpStream) -> Self {
        Self {
            io: WsTransport::Plain(stream),
            read_buf: Vec::new(),
            frag_buf: Vec::new(),
            in_fragment: false,
        }
    }

    pub(super) fn connect(url: &ParsedWsUrl) -> Result<Self, String> {
        let tcp = connect_tcp_any(&url.host, url.port, Duration::from_secs(5))
            .map_err(|e| format!("Не удалось подключиться к Relay ({}): {e}", url.host))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));

        let mut io = if url.tls {
            let connector = TlsConnector::new().map_err(|e| format!("TLS ошибка: {e}"))?;
            let tls = connector
                .connect(&url.host, tcp)
                .map_err(|e| format!("TLS рукопожатие с Relay: {e}"))?;
            WsTransport::Tls(Box::new(tls))
        } else {
            WsTransport::Plain(tcp)
        };

        let key = base64_encode(&random_bytes(16));
        let host_hdr = if (url.tls && url.port == 443) || (!url.tls && url.port == 80) {
            url.host.clone()
        } else {
            format!("{}:{}", url.host, url.port)
        };
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: DBDOverlaySuite-SWF/1\r\n\r\n",
            url.path, host_hdr, key
        );
        io.write_all(req.as_bytes())
            .and_then(|()| io.flush())
            .map_err(|e| format!("Ошибка отправки WS handshake: {e}"))?;

        let mut hdr_buf = Vec::with_capacity(512);
        let mut tmp = [0u8; 512];
        let header_end = loop {
            if let Some(pos) = hdr_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if hdr_buf.len() > 8192 {
                return Err("Слишком большой HTTP-ответ Relay".into());
            }
            let n = io
                .read(&mut tmp)
                .map_err(|e| format!("Ошибка чтения WS handshake: {e}"))?;
            if n == 0 {
                return Err("Relay закрыл соединение при рукопожатии".into());
            }
            hdr_buf.extend_from_slice(&tmp[..n]);
        };

        let header_str = std::str::from_utf8(&hdr_buf[..header_end])
            .map_err(|_| "Некорректный HTTP-ответ Relay".to_string())?;
        let status_line = header_str.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            return Err(format!("Relay отклонил подключение ({status_line})"));
        }
        let expected_accept = ws_accept_key(&key);
        let accept_ok = header_str.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("sec-websocket-accept")
                    && v.trim() == expected_accept
            })
        });
        if !accept_ok {
            return Err("Неверный Sec-WebSocket-Accept от Relay".into());
        }

        let leftover = hdr_buf[header_end..].to_vec();
        io.set_read_timeout(Some(Duration::from_millis(80)));
        Ok(Self {
            io,
            read_buf: leftover,
            frag_buf: Vec::new(),
            in_fragment: false,
        })
    }

    pub(super) fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
        let mask = random_bytes(4);
        let mask_arr = [mask[0], mask[1], mask[2], mask[3]];
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | (opcode & 0x0F));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask_arr);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask_arr[i & 3]);
        }
        self.io.write_all(&frame)?;
        self.io.flush()
    }

    pub(super) fn send_json(&mut self, msg: &SwfWireMsg) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(msg)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        self.send_frame(0x1, &bytes)
    }

    fn ensure_bytes(&mut self, need: usize) -> std::io::Result<bool> {
        let mut tmp = [0u8; 4096];
        while self.read_buf.len() < need {
            match self.io.read(&mut tmp) {
                Ok(0) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "ws eof",
                    ));
                }
                Ok(n) => self.read_buf.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Ok(false);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    /// Reads one complete WebSocket message (reassembling fragmented text frames cleanly across
    /// short read timeouts and interleaved RFC 6455 Ping/Pong control frames).
    /// Returns `Ok(None)` on short read timeout so caller can flush outbound messages.
    pub(super) fn poll_frame(&mut self) -> std::io::Result<Option<WsFrame>> {
        loop {
            if !self.ensure_bytes(2)? {
                return Ok(None);
            }
            let b0 = self.read_buf[0];
            let b1 = self.read_buf[1];
            let fin = (b0 & 0x80) != 0;
            let opcode = b0 & 0x0F;
            let masked = (b1 & 0x80) != 0;
            let len_code = (b1 & 0x7F) as usize;

            let mut header_len = 2usize;
            let payload_len = match len_code {
                0..=125 => len_code,
                126 => {
                    header_len += 2;
                    if !self.ensure_bytes(header_len)? {
                        return Ok(None);
                    }
                    u16::from_be_bytes([self.read_buf[2], self.read_buf[3]]) as usize
                }
                127 => {
                    header_len += 8;
                    if !self.ensure_bytes(header_len)? {
                        return Ok(None);
                    }
                    let raw = u64::from_be_bytes([
                        self.read_buf[2],
                        self.read_buf[3],
                        self.read_buf[4],
                        self.read_buf[5],
                        self.read_buf[6],
                        self.read_buf[7],
                        self.read_buf[8],
                        self.read_buf[9],
                    ]);
                    if raw > MAX_WIRE_FRAME_BYTES as u64 {
                        self.frag_buf.clear();
                        self.in_fragment = false;
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "ws frame too large",
                        ));
                    }
                    raw as usize
                }
                _ => unreachable!(),
            };
            let is_control = opcode >= 0x8;
            let frag_base = if is_control { 0 } else { self.frag_buf.len() };
            if payload_len > MAX_WIRE_FRAME_BYTES || frag_base + payload_len > MAX_WIRE_FRAME_BYTES {
                self.frag_buf.clear();
                self.in_fragment = false;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "ws payload exceeds limit",
                ));
            }
            let mask_off = header_len;
            if masked {
                header_len += 4;
            }
            let total_len = header_len + payload_len;
            if !self.ensure_bytes(total_len)? {
                return Ok(None);
            }
            let mut payload = self.read_buf[header_len..total_len].to_vec();
            if masked {
                let m = [
                    self.read_buf[mask_off],
                    self.read_buf[mask_off + 1],
                    self.read_buf[mask_off + 2],
                    self.read_buf[mask_off + 3],
                ];
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }
            self.read_buf.drain(..total_len);

            match opcode {
                0x8 => return Ok(Some(WsFrame::Close)),
                0x9 => return Ok(Some(WsFrame::Ping(payload))),
                0xA => return Ok(Some(WsFrame::Pong)),
                0x1 => {
                    if fin {
                        self.frag_buf.clear();
                        self.in_fragment = false;
                        let text = String::from_utf8(payload).map_err(|e| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, e)
                        })?;
                        return Ok(Some(WsFrame::Text(text)));
                    }
                    self.frag_buf.clear();
                    self.frag_buf.extend_from_slice(&payload);
                    self.in_fragment = true;
                }
                0x0 if self.in_fragment => {
                    self.frag_buf.extend_from_slice(&payload);
                    if fin {
                        self.in_fragment = false;
                        let data = std::mem::take(&mut self.frag_buf);
                        let text = String::from_utf8(data).map_err(|e| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, e)
                        })?;
                        return Ok(Some(WsFrame::Text(text)));
                    }
                }
                _ => {
                    // Ignore binary or unsolicited continuation frames.
                    if !self.in_fragment {
                        return Ok(None);
                    }
                }
            }
        }
    }

    pub(super) fn close(&mut self) {
        let _ = self.send_frame(0x8, &[]);
        self.io.shutdown();
    }
}

/// Runs Relay WebSocket client worker (RFC 6455 `ws://` / `wss://`) speaking the exact same
/// `SwfWireMsg` protocol as Direct TCP, with automatic reconnect & RTT tracking.
pub(super) fn spawn_relay_client(
    relay_url: String,
    room_code: String,
    peer_id: String,
    nick: String,
    initial_caps: (bool, bool, bool),
    stop: Arc<AtomicBool>,
    out_rx: mpsc::Receiver<SwfOutboundCmd>,
    state: Arc<Mutex<SwfManagerState>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        crate::set_background_thread_priority(false);
        let (mut can_scan_map, mut can_scan_hex, mut in_match) = initial_caps;
        let parsed_url = match parse_relay_ws_url(&relay_url, &room_code) {
            Ok(u) => u,
            Err(err) => {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Error;
                st.push_diag(SwfDiagDir::Warn, "conn", format!("relay url error: {err}"));
                st.error = Some(err);
                drop(st);
                crate::ui::notify_ui_repaint_if_visible();
                return;
            }
        };

        let endpoint_desc = format!(
            "{}://{}:{}",
            if parsed_url.tls { "wss" } else { "ws" },
            parsed_url.host,
            parsed_url.port
        );
        let mut backoff_ms = 1000u64;
        while !stop.load(Ordering::Acquire) {
            while let Ok(cmd) = out_rx.try_recv() {
                if let SwfOutboundCmd::UpdateCaps {
                    can_scan_map: m,
                    can_scan_hex: h,
                    in_match: im,
                } = cmd
                {
                    can_scan_map = m;
                    can_scan_hex = h;
                    in_match = im;
                }
            }

            let mut ws = match WsClient::connect(&parsed_url) {
                Ok(c) => c,
                Err(err) => {
                    let mut st = state.lock_or_recover();
                    st.state = SwfConnState::Reconnecting;
                    st.error = Some(err.clone());
                    st.push_diag(SwfDiagDir::Warn, "conn", format!("relay connect failed: {err}"));
                    drop(st);
                    crate::ui::notify_ui_repaint_if_visible();
                    sleep_stoppable(&stop, backoff_ms);
                    backoff_ms = (backoff_ms * 2).min(5000);
                    continue;
                }
            };

            let join = SwfWireMsg::Join {
                room: room_code.clone(),
                peer_id: peer_id.clone(),
                nick: sanitize_nick(&nick),
                protocol: SWF_PROTOCOL_VERSION,
                can_scan_map,
                can_scan_hex,
                in_match,
            };
            if ws.send_json(&join).is_err() {
                ws.close();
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
                let mut send_failed = false;
                if welcomed {
                    while let Ok(cmd) = out_rx.try_recv() {
                        match cmd {
                            SwfOutboundCmd::Send(msg) => {
                                if ws.send_json(&msg).is_err() {
                                    send_failed = true;
                                    break;
                                }
                                let mut st = state.lock_or_recover();
                                st.tx_count += 1;
                                if let SwfWireMsg::Chase {
                                    in_chase,
                                    elapsed_ms,
                                    last_sec,
                                    ..
                                } = *msg
                                {
                                    st.apply_member_chase(&peer_id, in_chase, elapsed_ms, last_sec);
                                }
                            }
                            SwfOutboundCmd::UpdateCaps {
                                can_scan_map: m,
                                can_scan_hex: h,
                                in_match: im,
                            } => {
                                can_scan_map = m;
                                can_scan_hex = h;
                                in_match = im;
                                if ws
                                    .send_json(&SwfWireMsg::Caps {
                                        peer_id: peer_id.clone(),
                                        can_scan_map,
                                        can_scan_hex,
                                        in_match,
                                    })
                                    .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                            }
                            SwfOutboundCmd::RequestSync => {
                                if ws
                                    .send_json(&SwfWireMsg::SyncReq {
                                        peer_id: peer_id.clone(),
                                    })
                                    .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                                state.lock_or_recover().tx_count += 1;
                            }
                            SwfOutboundCmd::ClearSnapshot {
                                keep_map,
                                keep_hex_from_gen,
                            } => {
                                if ws
                                    .send_json(&SwfWireMsg::ClearSnapshot {
                                        peer_id: peer_id.clone(),
                                        lobby_only: false,
                                        keep_map,
                                        keep_hex_from_gen,
                                    })
                                    .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                            }
                            SwfOutboundCmd::ReleaseLobbySnapshot => {
                                if ws
                                    .send_json(&SwfWireMsg::ClearSnapshot {
                                        peer_id: peer_id.clone(),
                                        lobby_only: true,
                                        keep_map: false,
                                        keep_hex_from_gen: 0,
                                    })
                                    .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                            }
                        }
                    }
                }
                if send_failed {
                    break;
                }

                if !welcomed && connected_at.elapsed() >= Duration::from_secs(6) {
                    break;
                }

                if welcomed && last_ping.elapsed() >= Duration::from_secs(10) {
                    let ts = now_epoch_ms();
                    if ws.send_json(&SwfWireMsg::Ping { ts_ms: ts }).is_err() {
                        break;
                    }
                    last_ping = Instant::now();
                    last_ping_sent = Some((ts, Instant::now()));
                }
                if welcomed && last_pong.elapsed() >= Duration::from_secs(24) {
                    break;
                }

                match ws.poll_frame() {
                    Ok(None) => {}
                    Ok(Some(WsFrame::Ping(data))) => {
                        last_pong = Instant::now();
                        if ws.send_frame(0xA, &data).is_err() {
                            break;
                        }
                    }
                    Ok(Some(WsFrame::Pong)) => {
                        last_pong = Instant::now();
                    }
                    Ok(Some(WsFrame::Close)) => break,
                    Ok(Some(WsFrame::Text(text))) => {
                        last_pong = Instant::now();
                        let Ok(msg) = serde_json::from_str::<SwfWireMsg>(&text) else {
                            continue;
                        };
                        match msg {
                            SwfWireMsg::Welcome {
                                members, snapshot, ..
                            } => {
                                welcomed = true;
                                backoff_ms = 1000;
                                let mut st = state.lock_or_recover();
                                let is_reconnect = st.mark_connected();
                                st.endpoint_label = endpoint_desc.clone();
                                let generation = st.conn_gen;
                                st.set_members_from_welcome(members);
                                st.push_welcome_snapshot(snapshot);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                st.push_diag(
                                    SwfDiagDir::Sys,
                                    "conn",
                                    if is_reconnect {
                                        format!("reconnected (#{generation}) via {endpoint_desc}")
                                    } else {
                                        format!("connected via {endpoint_desc}")
                                    },
                                );
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                                let ts = now_epoch_ms();
                                if ws.send_json(&SwfWireMsg::Ping { ts_ms: ts }).is_ok() {
                                    last_ping = Instant::now();
                                    last_ping_sent = Some((ts, Instant::now()));
                                }
                            }
                            SwfWireMsg::Members { members } => {
                                let mut st = state.lock_or_recover();
                                let departed = st.set_members_from_wire(members);
                                for pid in departed {
                                    st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: pid });
                                }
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
                                        from_peer_id: from,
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
                            SwfWireMsg::MapPin { peer_id: from, mut pin } => {
                                if from != peer_id {
                                    pin.peer_id = from.clone();
                                    if super::codec::sanitize_map_pin(&mut pin) {
                                        let mut st = state.lock_or_recover();
                                        st.rx_count = st.rx_count.saturating_add(1);
                                        let from_nick = if !pin.nick.trim().is_empty() {
                                            pin.nick.clone()
                                        } else {
                                            st.nick_for(&from)
                                        };
                                        st.inbound.push(SwfInboundEvent::MapPin {
                                            from_peer_id: from,
                                            from_nick,
                                            pin,
                                            from_snapshot: false,
                                        });
                                        drop(st);
                                        crate::ui::notify_ui_repaint_if_visible();
                                    }
                                }
                            }
                            SwfWireMsg::MapPinRemove { peer_id: from, pin_id, .. } => {
                                if from != peer_id {
                                    let mut st = state.lock_or_recover();
                                    st.rx_count = st.rx_count.saturating_add(1);
                                    st.inbound.push(SwfInboundEvent::MapPinRemove {
                                        from_peer_id: from,
                                        pin_id,
                                    });
                                    drop(st);
                                    crate::ui::notify_ui_repaint_if_visible();
                                }
                            }
                            SwfWireMsg::Ping { ts_ms } => {
                                let _ = ws.send_json(&SwfWireMsg::Pong { ts_ms });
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
                                st.push_diag(
                                    SwfDiagDir::Warn,
                                    "conn",
                                    format!("relay error ({code}): {message}"),
                                );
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
                            SwfWireMsg::Snapshot {
                                peer_id: from,
                                target_peer_id,
                                snapshot,
                            } if from != peer_id
                                && target_peer_id
                                    .as_deref()
                                    .is_none_or(|t| t == peer_id) =>
                            {
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                st.push_welcome_snapshot(snapshot);
                                drop(st);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                            SwfWireMsg::SyncReq { peer_id: from } if from != peer_id => {
                                let mut st = state.lock_or_recover();
                                st.diag_summary.sync_req_rx =
                                    st.diag_summary.sync_req_rx.saturating_add(1);
                                st.inbound.push(SwfInboundEvent::SyncRequested {
                                    from_peer_id: from,
                                });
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
                    Err(_) => break,
                }
            }

            ws.close();
            if fatal_err || stop.load(Ordering::Acquire) {
                break;
            }
            {
                let mut st = state.lock_or_recover();
                st.state = SwfConnState::Reconnecting;
                st.rtt_ms = None;
                st.error = Some("Relay отключился — переподключение…".into());
                st.push_diag(SwfDiagDir::Warn, "conn", "relay link lost — reconnecting");
            }
            crate::ui::notify_ui_repaint_if_visible();
            sleep_stoppable(&stop, backoff_ms);
            backoff_ms = (backoff_ms * 2).min(5000);
        }
    })
}
