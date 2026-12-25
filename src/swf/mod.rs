mod cloud;
mod codec;
mod direct;
mod render;
mod ws;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::sync_util::MutexExt;

pub use codec::{
    base64_decode, base64_encode, default_swf_nick, detect_local_ips, format_direct_invite,
    generate_peer_id, generate_room_code, now_epoch_ms, parse_invite, sanitize_nick,
    sanitize_room_code, InviteTarget, LocalIpCandidate, SwfHexWire, SwfMapWire, SwfMemberWire,
    SwfPerkRowWire, SwfPerksWire, SwfRoomSnapshotWire, SwfWireMsg, SWF_DEFAULT_PORT,
};
pub use render::{render_swf_party_overlay, swf_party_default_position};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwfMode {
    Disconnected,
    Cloud,
    DirectHost,
    DirectClient,
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwfConnState {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Error,
}

pub(super) enum SwfOutboundCmd {
    Send(Box<SwfWireMsg>),
    ClearSnapshot,
    UpdateCaps {
        can_scan_map: bool,
        can_scan_hex: bool,
    },
}

#[derive(Debug, Clone)]
pub struct SwfMemberView {
    pub peer_id: String,
    pub nick: String,
    pub is_local: bool,
    pub is_host: bool,
    pub in_chase: bool,
    pub chase_elapsed_ms: u64,
    pub chase_updated_at: Instant,
    pub last_chase_sec: Option<f64>,
    pub can_scan_map: bool,
    pub can_scan_hex: bool,
}

impl SwfMemberView {
    pub fn live_chase_sec(&self, now: Instant) -> f64 {
        let base = self.chase_elapsed_ms as f64 / 1000.0;
        if self.in_chase {
            base + now.saturating_duration_since(self.chase_updated_at).as_secs_f64()
        } else {
            base
        }
    }
}

#[derive(Debug, Clone)]
pub struct SwfStatusSnapshot {
    pub mode: SwfMode,
    pub state: SwfConnState,
    pub room_code: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub host_port: u16,
    pub invite_text: String,
    pub rtt_ms: Option<u32>,
    pub error: Option<String>,
    pub members: Vec<SwfMemberView>,
    pub tx_count: u64,
    pub rx_count: u64,
    pub failover_used: bool,
}

impl SwfStatusSnapshot {
    pub fn is_connected(&self) -> bool {
        self.state == SwfConnState::Connected
    }

    pub fn render_signature(
        &self,
        now: Instant,
        only_in_chase: bool,
        pablo_enabled: bool,
        preview: bool,
    ) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64
            ^ ((self.state as u64) << 8)
            ^ u64::from(only_in_chase)
            ^ (u64::from(preview) << 1)
            ^ (u64::from(pablo_enabled) << 2);
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for &b in self.room_code.as_bytes() {
            mix(u64::from(b));
        }
        mix(self.rtt_ms.map_or(u64::MAX, u64::from));
        let suppress_solo_local = only_in_chase && !preview && (pablo_enabled || self.members.len() <= 1);
        for m in &self.members {
            if only_in_chase && !preview && (!m.in_chase || (suppress_solo_local && m.is_local)) {
                continue;
            }
            for &b in m.nick.as_bytes() {
                mix(u64::from(b));
            }
            mix(u64::from(m.in_chase));
            if m.in_chase {
                mix(m.live_chase_sec(now).max(0.0).floor() as u64);
            } else if let Some(last) = m.last_chase_sec {
                mix(last.max(0.0).floor() as u64);
            }
            mix(u64::from(m.is_local));
        }
        h
    }
}

#[derive(Debug, Clone)]
pub enum SwfInboundEvent {
    Map {
        from_nick: String,
        data: SwfMapWire,
        from_snapshot: bool,
    },
    Hex {
        from_peer_id: String,
        from_nick: String,
        data: SwfHexWire,
        from_snapshot: bool,
    },
    Perks {
        from_nick: String,
        data: SwfPerksWire,
        from_snapshot: bool,
    },
    MembersChanged,
}

pub(super) struct SwfManagerState {
    pub(super) mode: SwfMode,
    pub(super) state: SwfConnState,
    pub(super) room_code: String,
    pub(super) peer_id: String,
    pub(super) host_port: u16,
    pub(super) invite_text: String,
    pub(super) rtt_ms: Option<u32>,
    pub(super) error: Option<String>,
    pub(super) members: Vec<SwfMemberView>,
    pub(super) inbound: Vec<SwfInboundEvent>,
    pub(super) tx_count: u64,
    pub(super) rx_count: u64,
    pub(super) failover_used: bool,
}

impl SwfManagerState {
    fn disconnected() -> Self {
        Self {
            mode: SwfMode::Disconnected,
            state: SwfConnState::Disconnected,
            room_code: String::new(),
            peer_id: String::new(),
            host_port: SWF_DEFAULT_PORT,
            invite_text: String::new(),
            rtt_ms: None,
            error: None,
            members: Vec::new(),
            inbound: Vec::new(),
            tx_count: 0,
            rx_count: 0,
            failover_used: false,
        }
    }

    pub(super) fn set_members_from_wire(&mut self, wire: Vec<SwfMemberWire>) {
        let now = Instant::now();
        let local_id = self.peer_id.clone();
        let prev_members = std::mem::take(&mut self.members);
        self.members = wire
            .into_iter()
            .map(|m| {
                // Preserve existing `chase_updated_at` when `(in_chase, chase_elapsed_ms)` is
                // unchanged so `Members` / `Hello` heartbeats never jump a live chase timer backwards!
                let chase_updated_at = prev_members
                    .iter()
                    .find(|p| {
                        p.peer_id == m.peer_id
                            && p.in_chase == m.in_chase
                            && p.chase_elapsed_ms == m.chase_elapsed_ms
                    })
                    .map(|p| p.chase_updated_at)
                    .unwrap_or(now);
                SwfMemberView {
                    is_local: m.peer_id == local_id,
                    peer_id: m.peer_id,
                    nick: m.nick,
                    is_host: m.is_host,
                    in_chase: m.in_chase,
                    chase_elapsed_ms: m.chase_elapsed_ms,
                    chase_updated_at,
                    last_chase_sec: m.last_chase_sec,
                    can_scan_map: m.can_scan_map,
                    can_scan_hex: m.can_scan_hex,
                }
            })
            .collect();
    }

    pub(super) fn apply_member_chase(
        &mut self,
        peer_id: &str,
        in_chase: bool,
        elapsed_ms: u64,
        last_sec: Option<f64>,
    ) {
        let now = Instant::now();
        if let Some(m) = self.members.iter_mut().find(|m| m.peer_id == peer_id) {
            m.in_chase = in_chase;
            m.chase_elapsed_ms = elapsed_ms;
            m.chase_updated_at = now;
            if !in_chase || last_sec.is_some() {
                m.last_chase_sec = last_sec;
            }
        }
    }

    pub(super) fn nick_for(&self, peer_id: &str) -> String {
        self.members
            .iter()
            .find(|m| m.peer_id == peer_id)
            .map(|m| m.nick.clone())
            .unwrap_or_else(|| "SWF".to_string())
    }

    pub(super) fn push_welcome_snapshot(&mut self, snap: SwfRoomSnapshotWire) {
        if let Some(map) = snap.map {
            self.inbound.push(SwfInboundEvent::Map {
                from_nick: "SWF".to_string(),
                data: map,
                from_snapshot: true,
            });
        }
        if !snap.hex_by_peer.is_empty() {
            let sent_ms = snap.hex.as_ref().map_or(0, |h| h.sent_ms);
            for (id, names) in snap.hex_by_peer.into_iter().take(8) {
                if id == self.peer_id {
                    continue;
                }
                self.inbound.push(SwfInboundEvent::Hex {
                    from_nick: self.nick_for(&id),
                    from_peer_id: id,
                    data: SwfHexWire { active: true, names, sent_ms },
                    from_snapshot: true,
                });
            }
        } else if let Some(hex) = snap.hex {
            self.inbound.push(SwfInboundEvent::Hex {
                from_peer_id: String::new(),
                from_nick: "SWF".to_string(),
                data: hex,
                from_snapshot: true,
            });
        }
        if let Some(perks) = snap.perks {
            self.inbound.push(SwfInboundEvent::Perks {
                from_nick: "SWF".to_string(),
                data: perks,
                from_snapshot: true,
            });
        }
    }

    fn to_snapshot(&self) -> SwfStatusSnapshot {
        SwfStatusSnapshot {
            mode: self.mode,
            state: self.state,
            room_code: self.room_code.clone(),
            host_port: self.host_port,
            invite_text: self.invite_text.clone(),
            rtt_ms: self.rtt_ms,
            error: self.error.clone(),
            members: self.members.clone(),
            tx_count: self.tx_count,
            rx_count: self.rx_count,
            failover_used: self.failover_used,
        }
    }
}

fn hex_wire_names_match(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    match (
        crate::hex_tracker::canonical_hex_name(a),
        crate::hex_tracker::canonical_hex_name(b),
    ) {
        (Some(ca), Some(cb)) => ca == cb,
        _ => false,
    }
}

pub(super) fn recompute_peer_hex_snapshot(
    peer_hexes: &[(String, Vec<String>)],
    sent_ms: u64,
) -> Option<SwfHexWire> {
    if peer_hexes.is_empty() {
        return None;
    }
    let mut merged: Vec<String> = Vec::new();
    for (_, list) in peer_hexes {
        for n in list {
            if merged.len() < 8 && !merged.iter().any(|m| hex_wire_names_match(m, n)) {
                merged.push(n.clone());
            }
        }
    }
    Some(SwfHexWire {
        active: true,
        names: merged,
        sent_ms,
    })
}

/// Removes a departed peer from snapshot Hex tracking without touching other peers or `""`.
pub(super) fn remove_peer_hex_snapshot(
    peer_hexes: &mut Vec<(String, Vec<String>)>,
    peer_id: &str,
    sent_ms: u64,
) -> Option<SwfHexWire> {
    if !peer_id.is_empty() {
        peer_hexes.retain(|(id, _)| id != peer_id);
    }
    recompute_peer_hex_snapshot(peer_hexes, sent_ms)
}

/// Updates per-peer active Hex tracking for room snapshots and returns the merged active snapshot.
pub(super) fn update_peer_hex_snapshot(
    peer_hexes: &mut Vec<(String, Vec<String>)>,
    peer_id: &str,
    active: bool,
    names: &[String],
    sent_ms: u64,
) -> Option<SwfHexWire> {
    if active {
        if !peer_id.is_empty() {
            // Supersede anonymous welcome-snapshot entries once a live peer owns those Hex names
            // (or if the snapshot entry was icon-only `[]`) so `""` can never stay orphaned!
            let mut drop_anon = false;
            if let Some((_, anon)) = peer_hexes.iter_mut().find(|(id, _)| id.is_empty()) {
                anon.retain(|n| !names.iter().any(|inc| hex_wire_names_match(n, inc)));
                if anon.is_empty() {
                    drop_anon = true;
                }
            }
            if drop_anon {
                peer_hexes.retain(|(id, _)| !id.is_empty());
            }
        }
        if let Some((_, list)) = peer_hexes.iter_mut().find(|(id, _)| id == peer_id) {
            if peer_id.is_empty() {
                for n in names {
                    if list.len() < 8 && !list.iter().any(|x| hex_wire_names_match(x, n)) {
                        list.push(n.clone());
                    }
                }
            } else {
                list.clear();
                for n in names {
                    if list.len() < 8 && !list.iter().any(|x| hex_wire_names_match(x, n)) {
                        list.push(n.clone());
                    }
                }
            }
        } else if peer_hexes.len() < 8 {
            let mut list: Vec<String> = Vec::new();
            for n in names {
                if list.len() < 8 && !list.iter().any(|x| hex_wire_names_match(x, n)) {
                    list.push(n.clone());
                }
            }
            peer_hexes.push((peer_id.to_string(), list));
        }
    } else {
        let before = peer_hexes.len();
        peer_hexes.retain(|(id, _)| id != peer_id);
        if peer_hexes.len() == before && !peer_id.is_empty() {
            peer_hexes.retain(|(id, _)| !id.is_empty());
        }
    }
    recompute_peer_hex_snapshot(peer_hexes, sent_ms)
}

pub struct SwfManager {
    state: Arc<Mutex<SwfManagerState>>,
    stop: Option<Arc<AtomicBool>>,
    out_tx: Option<mpsc::SyncSender<SwfOutboundCmd>>,
    worker: Option<thread::JoinHandle<()>>,
    peer_id: String,
    session_id: u64,
    local_caps: (bool, bool),
    pub last_event_note: String,
}

impl Default for SwfManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SwfManager {
    fn drop(&mut self) {
        self.leave();
    }
}

impl SwfManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SwfManagerState::disconnected())),
            stop: None,
            out_tx: None,
            worker: None,
            peer_id: String::new(),
            session_id: 0,
            local_caps: (true, true),
            last_event_note: String::new(),
        }
    }

    /// Instant non-blocking disconnect: signals the old worker to stop and swaps `self.state`
    /// to a brand-new `Arc` so a slow old connect/reconnect thread can NEVER overwrite a new room!
    /// For a local `DirectHost`, waits briefly (<= 150ms, typically ~10ms) for the listening socket
    /// to close so immediate re-hosting on the same TCP port never fails with `WSAEADDRINUSE`.
    pub fn leave(&mut self) {
        let was_direct_host = self.state.lock_or_recover().mode == SwfMode::DirectHost;
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.out_tx = None;
        let old_worker = self.worker.take();
        self.peer_id.clear();
        self.session_id = self.session_id.wrapping_add(1);
        self.last_event_note.clear();
        self.state = Arc::new(Mutex::new(SwfManagerState::disconnected()));
        if was_direct_host {
            if let Some(handle) = old_worker {
                let started = Instant::now();
                while !handle.is_finished() && started.elapsed() < Duration::from_millis(150) {
                    thread::sleep(Duration::from_millis(10));
                }
                if handle.is_finished() {
                    let _ = handle.join();
                }
            }
        }
    }

    /// Graceful app-exit shutdown: signals `stop` and waits up to `max_wait` (e.g. 180 ms) so
    /// the worker flushes MQTT `Leave` + `DISCONNECT` before process exit instead of waiting for LWT!
    pub fn shutdown_graceful(&mut self, max_wait: Duration) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.out_tx = None;
        self.peer_id.clear();
        self.session_id = self.session_id.wrapping_add(1);
        self.state = Arc::new(Mutex::new(SwfManagerState::disconnected()));
        if let Some(handle) = self.worker.take() {
            let started = Instant::now();
            while !handle.is_finished() && started.elapsed() < max_wait {
                thread::sleep(Duration::from_millis(12));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }

    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn is_connected(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        self.state.lock_or_recover().state == SwfConnState::Connected
    }

    pub fn is_connecting_or_reconnecting(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        matches!(
            self.state.lock_or_recover().state,
            SwfConnState::Connecting | SwfConnState::Reconnecting
        )
    }

    pub fn has_remote_map_scanner(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        let st = self.state.lock_or_recover();
        st.state == SwfConnState::Connected
            && st
                .members
                .iter()
                .any(|m| !m.is_local && m.can_scan_map)
    }

    pub fn has_remote_hex_scanner(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        let st = self.state.lock_or_recover();
        st.state == SwfConnState::Connected
            && st
                .members
                .iter()
                .any(|m| !m.is_local && m.can_scan_hex)
    }

    pub fn any_in_chase(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        let st = self.state.lock_or_recover();
        st.state == SwfConnState::Connected && st.members.iter().any(|m| m.in_chase)
    }

    pub fn any_visible_chase_for_overlay(&self, only_in_chase: bool, pablo_enabled: bool) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        let st = self.state.lock_or_recover();
        if st.state != SwfConnState::Connected {
            return false;
        }
        let suppress_local = only_in_chase && (pablo_enabled || st.members.len() <= 1);
        st.members
            .iter()
            .any(|m| m.in_chase && (!suppress_local || !m.is_local))
    }

    pub fn local_capabilities(&self) -> (bool, bool) {
        self.local_caps
    }

    pub fn set_local_capabilities(&mut self, can_scan_map: bool, can_scan_hex: bool) {
        if self.local_caps == (can_scan_map, can_scan_hex) {
            return;
        }
        self.local_caps = (can_scan_map, can_scan_hex);
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::UpdateCaps {
                can_scan_map,
                can_scan_hex,
            });
        }
    }

    pub fn clear_local_snapshot(&self) {
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::ClearSnapshot);
        }
    }

    pub fn snapshot(&self) -> SwfStatusSnapshot {
        self.state.lock_or_recover().to_snapshot()
    }

    pub fn set_host_advertised_ip(&mut self, ip: &str) {
        let mut st = self.state.lock_or_recover();
        if st.mode == SwfMode::DirectHost && !st.room_code.is_empty() {
            st.invite_text = format_direct_invite(ip.trim(), st.host_port, &st.room_code);
        }
    }

    /// Creates a built-in Direct TCP room (works instantly over Radmin VPN / Tailscale / LAN).
    /// Returns the copy-ready invite string (`dbdswf://IP:PORT/CODE`).
    pub fn start_direct_host(
        &mut self,
        bind_host: &str,
        advertised_ip: &str,
        port: u16,
        nick: String,
        room_code: Option<String>,
    ) -> Result<String, String> {
        self.leave();
        let code = room_code
            .as_deref()
            .and_then(sanitize_room_code)
            .unwrap_or_else(generate_room_code);
        let peer_id = generate_peer_id();
        let stop = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::sync_channel::<SwfOutboundCmd>(64);

        {
            let mut st = self.state.lock_or_recover();
            st.mode = SwfMode::DirectHost;
            st.state = SwfConnState::Connecting;
            st.room_code = code.clone();
            st.peer_id = peer_id.clone();
            st.error = None;
        }

        let (bound_port, handle) = match direct::spawn_direct_host(
            bind_host,
            port,
            code.clone(),
            peer_id.clone(),
            nick,
            self.local_caps,
            Arc::clone(&stop),
            out_rx,
            Arc::clone(&self.state),
        ) {
            Ok(res) => res,
            Err(e) => {
                let mut st = self.state.lock_or_recover();
                st.mode = SwfMode::Disconnected;
                st.state = SwfConnState::Error;
                st.error = Some(e.clone());
                return Err(e);
            }
        };

        let invite = format_direct_invite(advertised_ip.trim(), bound_port, &code);
        self.state.lock_or_recover().invite_text = invite.clone();
        self.stop = Some(stop);
        self.out_tx = Some(out_tx);
        self.worker = Some(handle);
        self.peer_id = peer_id;
        Ok(invite)
    }

    /// Joins a friend's Direct TCP host (`dbdswf://IP:PORT/CODE`).
    pub fn join_direct(&mut self, host: String, port: u16, room_code: String, nick: String) {
        self.leave();
        let peer_id = generate_peer_id();
        let stop = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::sync_channel::<SwfOutboundCmd>(64);
        let invite = format_direct_invite(&host, port, &room_code);
        {
            let mut st = self.state.lock_or_recover();
            st.mode = SwfMode::DirectClient;
            st.state = SwfConnState::Connecting;
            st.room_code = room_code.clone();
            st.peer_id = peer_id.clone();
            st.host_port = port;
            st.invite_text = invite;
            st.error = None;
        }
        let handle = direct::spawn_direct_client(
            host,
            port,
            room_code,
            peer_id.clone(),
            nick,
            self.local_caps,
            Arc::clone(&stop),
            out_rx,
            Arc::clone(&self.state),
        );
        self.stop = Some(stop);
        self.out_tx = Some(out_tx);
        self.worker = Some(handle);
        self.peer_id = peer_id;
    }

    /// Joins or creates a 6-char Relay room over `ws://` / `wss://` (RFC 6455).
    pub fn join_relay(
        &mut self,
        relay_url: String,
        room_code: String,
        nick: String,
    ) -> Result<String, String> {
        let code = sanitize_room_code(&room_code)
            .ok_or_else(|| "Некорректный код комнаты Relay".to_string())?;
        if relay_url.trim().is_empty() {
            return Err("Укажите адрес Relay-сервера в разделе «Настройки подключения»".into());
        }
        // Validate URL upfront for instant UI feedback.
        let _ = ws::parse_relay_ws_url(&relay_url, &code)?;

        self.leave();
        let peer_id = generate_peer_id();
        let stop = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::sync_channel::<SwfOutboundCmd>(64);
        {
            let mut st = self.state.lock_or_recover();
            st.mode = SwfMode::Relay;
            st.state = SwfConnState::Connecting;
            st.room_code = code.clone();
            st.peer_id = peer_id.clone();
            st.invite_text = code.clone();
            st.error = None;
        }
        let handle = ws::spawn_relay_client(
            relay_url,
            code.clone(),
            peer_id.clone(),
            nick,
            self.local_caps,
            Arc::clone(&stop),
            out_rx,
            Arc::clone(&self.state),
        );
        self.stop = Some(stop);
        self.out_tx = Some(out_tx);
        self.worker = Some(handle);
        self.peer_id = peer_id;
        Ok(code)
    }

    /// Creates a zero-config encrypted 6-char Cloud room (works out of the box over the internet,
    /// like dbd-map-overlay: click Create Room -> share the 6-char code!).
    pub fn create_cloud_room(&mut self, nick: String, custom_code: Option<String>) -> String {
        let code = custom_code
            .as_deref()
            .and_then(sanitize_room_code)
            .unwrap_or_else(generate_room_code);
        let (host, port) = cloud::broker_for_room_code(&code);
        let allow_failover = !code.starts_with("H-");
        self.start_cloud_internal(
            cloud::CloudEndpoint {
                host: host.to_string(),
                port,
                use_tls: true,
                allow_backup_failover: allow_failover,
            },
            code.clone(),
            nick,
            true,
        );
        code
    }

    /// Joins an existing encrypted 6-char Cloud room by code (`K7M9P2` or `H-K7M9P2`).
    pub fn join_cloud_room(&mut self, room_code: String, nick: String) -> Result<String, String> {
        let code = sanitize_room_code(&room_code)
            .ok_or_else(|| "Код комнаты должен содержать 4–12 латинских букв/цифр".to_string())?;
        let (host, port) = cloud::broker_for_room_code(&code);
        self.start_cloud_internal(
            cloud::CloudEndpoint {
                host: host.to_string(),
                port,
                use_tls: true,
                allow_backup_failover: false,
            },
            code.clone(),
            nick,
            false,
        );
        Ok(code)
    }

    #[cfg(test)]
    pub(super) fn join_cloud_endpoint(
        &mut self,
        host: &str,
        port: u16,
        use_tls: bool,
        room_code: String,
        nick: String,
        is_host: bool,
    ) {
        self.start_cloud_internal(
            cloud::CloudEndpoint {
                host: host.to_string(),
                port,
                use_tls,
                allow_backup_failover: false,
            },
            room_code,
            nick,
            is_host,
        );
    }

    fn start_cloud_internal(
        &mut self,
        endpoint: cloud::CloudEndpoint,
        code: String,
        nick: String,
        is_host: bool,
    ) {
        self.leave();
        let peer_id = generate_peer_id();
        let stop = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::sync_channel::<SwfOutboundCmd>(64);
        {
            let mut st = self.state.lock_or_recover();
            st.mode = SwfMode::Cloud;
            st.state = SwfConnState::Connecting;
            st.room_code = code.clone();
            st.peer_id = peer_id.clone();
            st.invite_text = code.clone();
            st.error = None;
        }
        let handle = cloud::spawn_cloud_room(
            endpoint,
            code,
            peer_id.clone(),
            nick,
            is_host,
            self.local_caps,
            Arc::clone(&stop),
            out_rx,
            Arc::clone(&self.state),
        );
        self.stop = Some(stop);
        self.out_tx = Some(out_tx);
        self.worker = Some(handle);
        self.peer_id = peer_id;
    }

    /// 1-click room creation: uses custom Relay URL if configured, otherwise zero-config Cloud room!
    pub fn create_room(&mut self, relay_url: &str, nick: String) -> Result<String, String> {
        if relay_url.trim().is_empty() {
            Ok(self.create_cloud_room(nick, None))
        } else {
            let code = generate_room_code();
            self.join_relay(relay_url.to_string(), code, nick)
        }
    }

    /// Smart 1-field join: accepts a 6-char room code (`K7M9P2` -> Cloud or custom Relay)
    /// or an optional Direct invite (`dbdswf://IP:PORT/CODE`).
    pub fn join_auto(
        &mut self,
        raw_input: &str,
        relay_url: &str,
        nick: String,
    ) -> Result<SwfMode, String> {
        match parse_invite(raw_input)? {
            InviteTarget::Direct { host, port, code } => {
                self.join_direct(host, port, code, nick);
                Ok(SwfMode::DirectClient)
            }
            InviteTarget::RelayCode(code) => {
                if relay_url.trim().is_empty() {
                    self.join_cloud_room(code, nick)?;
                    Ok(SwfMode::Cloud)
                } else {
                    self.join_relay(relay_url.to_string(), code, nick)?;
                    Ok(SwfMode::Relay)
                }
            }
        }
    }

    fn send_outbound(&self, msg: SwfWireMsg) {
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::Send(Box::new(msg)));
        }
    }

    pub fn publish_map(&self, mut data: SwfMapWire) {
        if self.peer_id.is_empty() || !self.is_connected() {
            return;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        self.send_outbound(SwfWireMsg::Map {
            peer_id: self.peer_id.clone(),
            data,
        });
    }

    pub fn publish_hex(&self, mut data: SwfHexWire) {
        if self.peer_id.is_empty() || !self.is_connected() {
            return;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        self.send_outbound(SwfWireMsg::Hex {
            peer_id: self.peer_id.clone(),
            data,
        });
    }

    pub fn publish_perks(&self, mut data: SwfPerksWire) {
        if self.peer_id.is_empty() || !self.is_connected() {
            return;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        if data.rows.len() > 4 {
            data.rows.truncate(4);
        }
        self.send_outbound(SwfWireMsg::Perks {
            peer_id: self.peer_id.clone(),
            data,
        });
    }

    pub fn publish_chase(&self, in_chase: bool, elapsed_ms: u64, last_sec: Option<f64>) {
        if self.peer_id.is_empty() || !self.is_connected() {
            return;
        }
        {
            let mut st = self.state.lock_or_recover();
            let pid = st.peer_id.clone();
            st.apply_member_chase(&pid, in_chase, elapsed_ms, last_sec);
        }
        self.send_outbound(SwfWireMsg::Chase {
            peer_id: self.peer_id.clone(),
            in_chase,
            elapsed_ms,
            last_sec,
        });
    }

    pub fn poll_inbound(&self) -> Vec<SwfInboundEvent> {
        if self.out_tx.is_none() {
            return Vec::new();
        }
        let mut st = self.state.lock_or_recover();
        if st.inbound.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut st.inbound)
    }

    #[cfg(test)]
    pub fn push_test_inbound(&self, ev: SwfInboundEvent) {
        self.state.lock_or_recover().inbound.push(ev);
    }
}
