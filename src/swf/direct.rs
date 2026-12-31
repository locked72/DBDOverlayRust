use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::sync_util::MutexExt;

use super::codec::{
    connect_tcp_any, now_epoch_ms, sanitize_nick, SwfHexWire, SwfMapPinWire, SwfMemberWire,
    SwfRoomSnapshotWire, SwfWireMsg, MAX_SWF_PEERS, MAX_WIRE_FRAME_BYTES, SWF_PROTOCOL_VERSION,
};
use super::{SwfConnState, SwfDiagDir, SwfInboundEvent, SwfManagerState, SwfOutboundCmd};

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
    needs_resync: bool,
    consecutive_crit_drops: u8,
    force_close: Arc<AtomicBool>,
}

fn is_critical_state_msg(msg: &SwfWireMsg) -> bool {
    matches!(
        msg,
        SwfWireMsg::Map { .. }
            | SwfWireMsg::Hex { .. }
            | SwfWireMsg::Perks { .. }
            | SwfWireMsg::Members { .. }
            | SwfWireMsg::MapPin { .. }
            | SwfWireMsg::MapPinRemove { .. }
    )
}

struct DirectHostHub {
    room_code: String,
    next_conn_id: u64,
    roster_rev: u64,
    host_member: SwfMemberWire,
    host_caps_bits: Arc<AtomicU8>,
    host_chase_updated_at: Instant,
    clients: Vec<DirectClientSlot>,
    snapshot: SwfRoomSnapshotWire,
    peer_hexes: Vec<(String, Vec<String>)>,
    peer_hex_gens: HashMap<String, u64>,
    peer_pins: Vec<(SwfMapPinWire, Instant)>,
    min_pin_gen: u64,
    last_intro_at: Option<Instant>,
}

impl DirectHostHub {
    fn live_member(
        member: &SwfMemberWire,
        chase_updated_at: Instant,
        expire_stale: bool,
    ) -> SwfMemberWire {
        let mut out = member.clone();
        if out.in_chase {
            let elapsed = chase_updated_at.elapsed();
            if expire_stale && elapsed >= super::REMOTE_CHASE_STALE {
                out.in_chase = false;
                out.chase_elapsed_ms = 0;
            } else {
                out.chase_elapsed_ms = out
                    .chase_elapsed_ms
                    .saturating_add(elapsed.as_millis() as u64);
            }
        }
        out
    }

    fn members_wire(&self) -> Vec<SwfMemberWire> {
        let mut out = Vec::with_capacity(1 + self.clients.len());
        let mut host = Self::live_member(&self.host_member, self.host_chase_updated_at, false);
        let (cm, ch, im) = super::decode_caps_bits(self.host_caps_bits.load(Ordering::Acquire));
        host.can_scan_map = cm;
        host.can_scan_hex = ch;
        host.in_match = im;
        out.push(host);
        for c in &self.clients {
            out.push(Self::live_member(&c.member, c.chase_updated_at, true));
        }
        out
    }

    fn is_active_conn(&self, conn_id: u64) -> bool {
        self.clients.iter().any(|c| c.conn_id == conn_id)
    }

    fn next_members_wire(&mut self) -> (u64, Vec<SwfMemberWire>) {
        self.roster_rev = self.roster_rev.wrapping_add(1).max(1);
        (self.roster_rev, self.members_wire())
    }

    fn hex_gen_by_peer(&self) -> Vec<(String, u64)> {
        self.peer_hexes
            .iter()
            .filter_map(|(id, _)| {
                self.peer_hex_gens
                    .get(id)
                    .copied()
                    .filter(|&g| g > 0)
                    .map(|g| (id.clone(), g))
            })
            .collect()
    }

    fn recovery_snapshot(&mut self) -> SwfRoomSnapshotWire {
        let map_pins = super::snapshot_peer_pins(&mut self.peer_pins, Instant::now());
        SwfRoomSnapshotWire {
            hex_by_peer: self.peer_hexes.clone(),
            hex_ts_by_peer: Vec::new(),
            hex_gen_by_peer: self.hex_gen_by_peer(),
            authoritative_hex: true,
            authoritative_pins: true,
            map_pins,
            ..self.snapshot.clone()
        }
    }

    fn flush_resync_clients(&mut self) -> u64 {
        if !self.clients.iter().any(|c| c.needs_resync) {
            return 0;
        }
        let host_pid = self.host_member.peer_id.clone();
        let snapshot = self.recovery_snapshot();
        let members_vec = self.members_wire();
        let mut dropped = 0u64;
        for c in &mut self.clients {
            if !c.needs_resync {
                continue;
            }
            // Send fresh `Members` BEFORE authoritative `Snapshot` so receiver nicknames & roster
            // are up-to-date when applying recovery snapshot events!
            match c.tx.try_send(SwfWireMsg::Members {
                members: members_vec.clone(),
            }) {
                Ok(()) => {
                    c.consecutive_crit_drops = 0;
                    match c.tx.try_send(SwfWireMsg::Snapshot {
                        peer_id: host_pid.clone(),
                        target_peer_id: Some(c.member.peer_id.clone()),
                        snapshot: snapshot.clone(),
                    }) {
                        Ok(()) => {
                            c.needs_resync = false;
                        }
                        Err(mpsc::TrySendError::Full(_)) => {
                            dropped += 1;
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => {
                            dropped += 1;
                            c.force_close.store(true, Ordering::Release);
                        }
                    }
                }
                Err(mpsc::TrySendError::Full(_)) => {
                    dropped += 1;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    dropped += 1;
                    c.force_close.store(true, Ordering::Release);
                }
            }
        }
        dropped
    }

    fn broadcast_except(&mut self, exclude_peer: Option<&str>, msg: &SwfWireMsg) -> u64 {
        // The connection's reader owns removal, including roster and Hex cleanup.
        // If a slow guest drops critical state frames, flag it for automatic authoritative
        // Members+Snapshot resync when its queue recovers (or on periodic flush), or force-close
        // after 4 consecutive critical drops so it reconnects cleanly and converges via Welcome!
        let critical = is_critical_state_msg(msg);
        let any_needs_resync = self.clients.iter().any(|c| c.needs_resync);
        let resync_bundle = any_needs_resync.then(|| {
            (
                self.host_member.peer_id.clone(),
                self.recovery_snapshot(),
                self.members_wire(),
            )
        });
        let mut dropped = 0u64;
        for c in &mut self.clients {
            if exclude_peer == Some(c.member.peer_id.as_str()) {
                continue;
            }
            match c.tx.try_send(msg.clone()) {
                Ok(()) => {
                    c.consecutive_crit_drops = 0;
                    if c.needs_resync {
                        if let Some((host_pid, snapshot, members_vec)) = &resync_bundle {
                            let mut synced = true;
                            if !matches!(msg, SwfWireMsg::Members { .. })
                                && c.tx
                                    .try_send(SwfWireMsg::Members {
                                        members: members_vec.clone(),
                                    })
                                    .is_err()
                            {
                                synced = false;
                            }
                            if synced
                                && c.tx
                                    .try_send(SwfWireMsg::Snapshot {
                                        peer_id: host_pid.clone(),
                                        target_peer_id: Some(c.member.peer_id.clone()),
                                        snapshot: snapshot.clone(),
                                    })
                                    .is_err()
                            {
                                synced = false;
                            }
                            if synced {
                                c.needs_resync = false;
                            }
                        }
                    }
                }
                Err(mpsc::TrySendError::Full(_)) => {
                    dropped += 1;
                    if critical {
                        c.needs_resync = true;
                        c.consecutive_crit_drops = c.consecutive_crit_drops.saturating_add(1);
                        if c.consecutive_crit_drops >= 4 {
                            c.force_close.store(true, Ordering::Release);
                        }
                    }
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    dropped += 1;
                    c.force_close.store(true, Ordering::Release);
                }
            }
        }
        dropped
    }

    fn clear_snapshot(&mut self) {
        self.snapshot = SwfRoomSnapshotWire::default();
        self.peer_hexes.clear();
        self.peer_hex_gens.clear();
        self.peer_pins.clear();
        self.min_pin_gen = 0;
        self.last_intro_at = None;
    }

    fn clear_snapshot_keep_map(&mut self) {
        let kept_map = self.snapshot.map.take();
        self.snapshot = SwfRoomSnapshotWire {
            map: kept_map,
            ..SwfRoomSnapshotWire::default()
        };
        self.peer_hexes.clear();
        self.peer_hex_gens.clear();
        self.peer_pins.clear();
    }

    fn retain_peer_hexes_from_gen(&mut self, min_gen: u64) {
        if min_gen > 0 {
            self.peer_hexes.retain(|(id, _)| {
                self.peer_hex_gens.get(id).copied().unwrap_or(0) >= min_gen
            });
            self.peer_hex_gens
                .retain(|id, gen| *gen >= min_gen && self.peer_hexes.iter().any(|(k, _)| k == id));
            self.snapshot.hex = super::recompute_peer_hex_snapshot(&self.peer_hexes, now_epoch_ms());
        } else {
            self.peer_hexes.clear();
            self.peer_hex_gens.clear();
            self.snapshot.hex = None;
        }
    }

    fn clear_snapshot_preserving_hex_from(&mut self, min_gen: u64) {
        self.snapshot.map = None;
        self.snapshot.perks = None;
        self.peer_pins.clear();
        if min_gen > 0 {
            self.min_pin_gen = self.min_pin_gen.max(min_gen);
        }
        self.last_intro_at = None;
        self.retain_peer_hexes_from_gen(min_gen);
    }

    /// Wipes the shared room snapshot once every connected peer (host + all guests) has left the
    /// match and holds neither active Hexes nor non-stale Chase state.
    fn clear_snapshot_if_all_idle(&mut self) {
        let now = Instant::now();
        let (_, _, host_in_match) = super::decode_caps_bits(self.host_caps_bits.load(Ordering::Acquire));
        let host_active = (host_in_match && self.host_member.in_match) || self.host_member.in_chase;
        let any_active = host_active
            || !self.peer_hexes.is_empty()
            || self.clients.iter().any(|c| {
                c.member.in_match
                    || (c.member.in_chase
                        && now.saturating_duration_since(c.chase_updated_at)
                            < super::REMOTE_CHASE_STALE)
            });
        if !any_active {
            self.clear_snapshot();
        }
    }

    /// Releases only the host's own Hex/Pin contribution on returning to Lobby; wipes the shared
    /// room snapshot only when no remote teammate is still in-match or holding active Hex/Chase state.
    /// Returns dropped frame count from notifying connected guests to clear host's pins.
    fn release_lobby_snapshot(&mut self) -> u64 {
        let was_in_match = self.host_member.in_match;
        self.host_member.in_match = false;
        let (cm, ch, _) = super::decode_caps_bits(self.host_caps_bits.load(Ordering::Acquire));
        self.host_caps_bits
            .store(super::encode_caps_bits(cm, ch, false), Ordering::Release);
        let host_id = self.host_member.peer_id.clone();
        self.peer_hex_gens.remove(&host_id);
        let had_pins = super::remove_peer_pin(&mut self.peer_pins, &host_id, "");
        self.snapshot.hex =
            super::remove_peer_hex_snapshot(&mut self.peer_hexes, &host_id, now_epoch_ms());
        self.clear_snapshot_if_all_idle();
        if was_in_match || had_pins {
            self.broadcast_except(
                None,
                &SwfWireMsg::MapPinRemove {
                    peer_id: host_id,
                    pin_id: String::new(),
                    sent_ms: 0,
                    auth_sig: String::new(),
                },
            )
        } else {
            0
        }
    }

    fn update_snapshot(&mut self, msg: &SwfWireMsg) -> bool {
        match msg {
            SwfWireMsg::Map { data, .. } => {
                if self
                    .snapshot
                    .map
                    .as_ref()
                    .is_some_and(|cur| !super::same_pin_map_wire(cur, data))
                {
                    self.peer_pins.clear();
                }
                if data.from_intro {
                    let prev_map = self.snapshot.map.as_ref();
                    let same_recent_intro = prev_map.is_some_and(|cur| {
                        cur.from_intro
                            && super::same_pin_map_wire(cur, data)
                            && self
                                .last_intro_at
                                .is_some_and(|at| at.elapsed() < super::SAME_INTRO_WINDOW)
                    });
                    if !same_recent_intro {
                        // Atomically clear stale previous-match Perks BEFORE installing the new Map.
                        // Preserve pre-map Hexes that belong to this match (`prev_map.is_none()`, or
                        // `entry_gen >= data.match_gen` when a previous match's map stayed cached).
                        self.snapshot.perks = None;
                        self.peer_pins.clear();
                        if data.match_gen > 0 {
                            self.min_pin_gen = self.min_pin_gen.max(data.match_gen);
                        }
                        if prev_map.is_some() {
                            self.retain_peer_hexes_from_gen(data.match_gen);
                        }
                        self.last_intro_at = Some(Instant::now());
                    }
                }
                self.snapshot.map = Some(data.clone());
                true
            }
            SwfWireMsg::MapPin { peer_id, pin } => {
                if !super::pin_matches_room_context(pin, self.min_pin_gen, self.snapshot.map.as_ref())
                {
                    return false;
                }
                let nick = if self.host_member.peer_id == *peer_id {
                    self.host_member.nick.clone()
                } else {
                    self.clients
                        .iter()
                        .find(|c| c.member.peer_id == *peer_id)
                        .map(|c| c.member.nick.clone())
                        .unwrap_or_else(|| pin.nick.clone())
                };
                super::upsert_peer_pin(
                    &mut self.peer_pins,
                    pin.clone(),
                    peer_id,
                    &nick,
                    Instant::now(),
                )
                .is_some()
            }
            SwfWireMsg::MapPinRemove { peer_id, pin_id, .. } => {
                super::remove_peer_pin(&mut self.peer_pins, peer_id, pin_id);
                true
            }
            SwfWireMsg::Hex { peer_id, data } => {
                if data.active {
                    self.peer_hex_gens.insert(peer_id.clone(), data.match_gen);
                } else {
                    self.peer_hex_gens.remove(peer_id);
                }
                self.snapshot.hex = super::update_peer_hex_snapshot(
                    &mut self.peer_hexes,
                    peer_id,
                    data.active,
                    &data.names,
                    data.sent_ms,
                );
                true
            }
            SwfWireMsg::Perks { data, .. } => {
                self.snapshot.perks = Some(data.clone());
                true
            }
            SwfWireMsg::ClearSnapshot { .. } => {
                self.clear_snapshot();
                true
            }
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
                if !*in_chase {
                    self.clear_snapshot_if_all_idle();
                }
                true
            }
            _ => true,
        }
    }
}

/// Starts a lightweight built-in Direct TCP host (0 external infrastructure, works over
/// Radmin VPN / Tailscale / ZeroTier / LAN / port-forward). Returns the actually bound port.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_direct_host(
        bind_host: &str,
        port: u16,
        room_code: String,
        host_peer_id: String,
        host_nick: String,
        init_caps: (bool, bool, bool),
        host_caps_bits: Arc<AtomicU8>,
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
        in_match: init_caps.2,
    };
    let hub = Arc::new(Mutex::new(DirectHostHub {
        room_code,
        next_conn_id: 0,
        roster_rev: 1,
        host_member: host_member.clone(),
        host_caps_bits,
        host_chase_updated_at: Instant::now(),
        clients: Vec::new(),
        snapshot: SwfRoomSnapshotWire::default(),
        peer_hexes: Vec::new(),
        peer_hex_gens: HashMap::new(),
        peer_pins: Vec::new(),
        min_pin_gen: 0,
        last_intro_at: None,
    }));

    {
        let mut st = state.lock_or_recover();
        let _ = st.mark_connected();
        st.host_port = bound_port;
        st.rtt_ms = Some(0);
        st.endpoint_label = format!("TCP host :{bound_port}");
        st.set_members_from_wire_rev(1, vec![host_member]);
        st.push_diag(
            SwfDiagDir::Sys,
            "conn",
            format!("direct host listening on {bind_host}:{bound_port}"),
        );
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
                    Ok(SwfOutboundCmd::ClearSnapshot {
                        keep_map,
                        keep_hex_from_gen,
                    }) => {
                        let mut h = hub_out.lock_or_recover();
                        if keep_map {
                            h.clear_snapshot_keep_map();
                        } else if keep_hex_from_gen > 0 {
                            h.clear_snapshot_preserving_hex_from(keep_hex_from_gen);
                        } else {
                            h.clear_snapshot();
                        }
                    }
                    Ok(SwfOutboundCmd::ReleaseLobbySnapshot) => {
                        let dropped = hub_out.lock_or_recover().release_lobby_snapshot();
                        if dropped > 0 && !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            st.diag_summary.tx_dropped =
                                st.diag_summary.tx_dropped.saturating_add(dropped);
                        }
                    }
                    Ok(SwfOutboundCmd::RequestSync) => {
                        let dropped = {
                            let mut h = hub_out.lock_or_recover();
                            let pid = h.host_member.peer_id.clone();
                            h.broadcast_except(None, &SwfWireMsg::SyncReq { peer_id: pid })
                        };
                        if !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            st.tx_count = st.tx_count.saturating_add(1);
                            if dropped > 0 {
                                st.diag_summary.tx_dropped =
                                    st.diag_summary.tx_dropped.saturating_add(dropped);
                            }
                        }
                    }
                    Ok(SwfOutboundCmd::UpdateCaps {
                        can_scan_map,
                        can_scan_hex,
                        in_match,
                    }) => {
                        let (rev, members, dropped) = {
                            let mut h = hub_out.lock_or_recover();
                            let was_in_match = h.host_member.in_match;
                            h.host_member.can_scan_map = can_scan_map;
                            h.host_member.can_scan_hex = can_scan_hex;
                            h.host_member.in_match = in_match;
                            // Update atomic bits directly on the consumer side before building
                            // `members_wire()` so `UpdateCaps` can never race with the producer store.
                            h.host_caps_bits.store(
                                super::encode_caps_bits(can_scan_map, can_scan_hex, in_match),
                                Ordering::Release,
                            );
                            let mut dropped = 0u64;
                            if was_in_match && !in_match {
                                let host_id = h.host_member.peer_id.clone();
                                super::remove_peer_pin(&mut h.peer_pins, &host_id, "");
                                dropped += h.broadcast_except(
                                    None,
                                    &SwfWireMsg::MapPinRemove {
                                        peer_id: host_id,
                                        pin_id: String::new(),
                                        sent_ms: 0,
                                        auth_sig: String::new(),
                                    },
                                );
                            }
                            let (rev, m) = h.next_members_wire();
                            dropped +=
                                h.broadcast_except(None, &SwfWireMsg::Members { members: m.clone() });
                            (rev, m, dropped)
                        };
                        if !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            if dropped > 0 {
                                st.diag_summary.tx_dropped =
                                    st.diag_summary.tx_dropped.saturating_add(dropped);
                            }
                            let _ = st.set_members_from_wire_rev(rev, members);
                        }
                    }
                    Ok(SwfOutboundCmd::Send(msg)) => {
                        let mut h = hub_out.lock_or_recover();
                        if !h.update_snapshot(&msg) {
                            continue;
                        }
                        let local_chase_update = match *msg {
                            SwfWireMsg::Chase {
                                ref peer_id,
                                in_chase,
                                elapsed_ms,
                                last_sec,
                            } => Some((peer_id.clone(), in_chase, elapsed_ms, last_sec)),
                            _ => None,
                        };
                        let members_rev = local_chase_update
                            .is_some()
                            .then(|| h.next_members_wire());
                        let dropped = h.broadcast_except(None, &msg);
                        drop(h);
                        if !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            st.tx_count = st.tx_count.saturating_add(1);
                            if dropped > 0 {
                                st.diag_summary.tx_dropped =
                                    st.diag_summary.tx_dropped.saturating_add(dropped);
                                st.push_diag(
                                    SwfDiagDir::Warn,
                                    "tx",
                                    format!("slow peer queue dropped {dropped} frame(s)"),
                                );
                            }
                            if let Some((pid, in_c, ms, last)) = local_chase_update {
                                st.apply_member_chase(&pid, in_c, ms, last);
                            }
                            if let Some((rev, m)) = members_rev {
                                let _ = st.set_members_from_wire_rev(rev, m);
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let dropped = hub_out.lock_or_recover().flush_resync_clients();
                        if dropped > 0 && !stop_out.load(Ordering::Acquire) {
                            let mut st = state_out.lock_or_recover();
                            st.diag_summary.tx_dropped =
                                st.diag_summary.tx_dropped.saturating_add(dropped);
                        }
                    }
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
    let (req_room, peer_id, nick, proto, can_scan_map, can_scan_hex, in_match) = match join_msg {
        SwfWireMsg::Join {
            room,
            peer_id,
            nick,
            protocol,
            can_scan_map,
            can_scan_hex,
            in_match,
        } => (
            room,
            peer_id,
            sanitize_nick(&nick),
            protocol,
            can_scan_map,
            can_scan_hex,
            in_match,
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
    let force_close = Arc::new(AtomicBool::new(false));
    let (conn_id, welcome) = {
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
        for old in h.clients.iter().filter(|c| c.member.peer_id == peer_id) {
            old.force_close.store(true, Ordering::Release);
        }
        h.clients.retain(|c| c.member.peer_id != peer_id);
        let mut dropped = 0u64;
        let cleared_stale_hex = if had_stale && h.peer_hexes.iter().any(|(id, _)| id == &peer_id) {
            let sent_ms = now_epoch_ms();
            h.peer_hex_gens.remove(&peer_id);
            h.snapshot.hex = super::remove_peer_hex_snapshot(&mut h.peer_hexes, &peer_id, sent_ms);
            dropped += h.broadcast_except(
                Some(&peer_id),
                &SwfWireMsg::Hex {
                    peer_id: peer_id.clone(),
                    data: SwfHexWire {
                        active: false,
                        names: Vec::new(),
                        sent_ms,
                        match_gen: 0,
                    },
                },
            );
            true
        } else {
            false
        };
        let cleared_stale_pins = if had_stale {
            let had_p = super::remove_peer_pin(&mut h.peer_pins, &peer_id, "");
            if had_p {
                dropped += h.broadcast_except(
                    Some(&peer_id),
                    &SwfWireMsg::MapPinRemove {
                        peer_id: peer_id.clone(),
                        pin_id: String::new(),
                        sent_ms: 0,
                        auth_sig: String::new(),
                    },
                );
            }
            had_p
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
            in_match,
        };
        h.clients.push(DirectClientSlot {
            conn_id,
            member,
            chase_updated_at: Instant::now(),
            tx: client_tx.clone(),
            needs_resync: false,
            consecutive_crit_drops: 0,
            force_close: Arc::clone(&force_close),
        });
        // Reevaluate idle cleanup after duplicate replacement (e.g. final active guest rejoining
        // in Lobby while all remaining members are already in Lobby) BEFORE building Welcome!
        if had_stale {
            h.clear_snapshot_if_all_idle();
        }
        let (rev, members) = h.next_members_wire();
        let map_pins = super::snapshot_peer_pins(&mut h.peer_pins, Instant::now());
        let welcome = SwfWireMsg::Welcome {
            room: h.room_code.clone(),
            members: members.clone(),
            snapshot: SwfRoomSnapshotWire {
                hex_by_peer: h.peer_hexes.clone(),
                hex_gen_by_peer: h.hex_gen_by_peer(),
                map_pins,
                ..h.snapshot.clone()
            },
        };
        dropped += h.broadcast_except(
            Some(&peer_id),
            &SwfWireMsg::Members {
                members: members.clone(),
            },
        );
        // Serialize host-local `state` update under the `hub` lock (strict lock hierarchy:
        // `hub` -> `state`, never reversed) so replacement connections can never reorder
        // `hub` mutations relative to `state.inbound`!
        {
            let mut st = state.lock_or_recover();
            if dropped > 0 {
                st.diag_summary.tx_dropped = st.diag_summary.tx_dropped.saturating_add(dropped);
            }
            if st.set_members_from_wire_rev(rev, members).is_some() {
                if cleared_stale_hex {
                    st.inbound.push(SwfInboundEvent::Hex {
                        from_peer_id: peer_id.clone(),
                        from_nick: nick.clone(),
                        data: SwfHexWire {
                            active: false,
                            names: Vec::new(),
                            sent_ms: now_epoch_ms(),
                            match_gen: 0,
                        },
                        from_snapshot: false,
                    });
                }
                if cleared_stale_pins {
                    st.inbound.push(SwfInboundEvent::MapPinRemove {
                        from_peer_id: peer_id.clone(),
                        pin_id: String::new(),
                    });
                }
                st.inbound.push(SwfInboundEvent::MembersChanged);
            }
        }
        (conn_id, welcome)
    };

    if write_ndjson_line(&mut writer_stream, &welcome).is_err() {
        remove_direct_host_client(&hub, &state, conn_id);
        return;
    }
    crate::ui::notify_ui_repaint_if_visible();

    // Dedicated writer thread for this client so slow sockets never stall other peers!
    let stop_w = Arc::clone(&stop);
    let force_close_w = Arc::clone(&force_close);
    let writer_handle = thread::spawn(move || {
        crate::set_background_thread_priority(false);
        while !stop_w.load(Ordering::Acquire) && !force_close_w.load(Ordering::Acquire) {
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
    while !stop.load(Ordering::Acquire) && !force_close.load(Ordering::Acquire) {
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
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                h.update_snapshot(&wire);
                                let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                st.inbound.push(SwfInboundEvent::Map {
                                    from_nick: nick.clone(),
                                    data,
                                    from_snapshot: false,
                                });
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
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
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                h.update_snapshot(&wire);
                                let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                st.inbound.push(SwfInboundEvent::Hex {
                                    from_peer_id: peer_id.clone(),
                                    from_nick: nick.clone(),
                                    data,
                                    from_snapshot: false,
                                });
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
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
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                h.update_snapshot(&wire);
                                let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                st.inbound.push(SwfInboundEvent::Perks {
                                    from_peer_id: peer_id.clone(),
                                    from_nick: nick.clone(),
                                    data,
                                    from_snapshot: false,
                                });
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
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
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                h.update_snapshot(&wire);
                                let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                let (rev, members) = h.next_members_wire();
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                if st.set_members_from_wire_rev(rev, members).is_some() {
                                    st.apply_member_chase(&peer_id, in_chase, elapsed_ms, last_sec);
                                    st.inbound.push(SwfInboundEvent::MembersChanged);
                                }
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::MapPin { mut pin, .. } => {
                        pin.peer_id = peer_id.clone();
                        pin.nick = nick.clone();
                        if pin.sent_ms == 0 {
                            pin.sent_ms = now_epoch_ms();
                        }
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                if super::pin_matches_room_context(
                                    &pin,
                                    h.min_pin_gen,
                                    h.snapshot.map.as_ref(),
                                ) {
                                    if let Some(clean_pin) = super::upsert_peer_pin(
                                        &mut h.peer_pins,
                                        pin,
                                        &peer_id,
                                        &nick,
                                        Instant::now(),
                                    ) {
                                        let wire = SwfWireMsg::MapPin {
                                            peer_id: peer_id.clone(),
                                            pin: clean_pin.clone(),
                                        };
                                        let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                        let mut st = state.lock_or_recover();
                                        st.rx_count = st.rx_count.saturating_add(1);
                                        if dropped > 0 {
                                            st.diag_summary.tx_dropped =
                                                st.diag_summary.tx_dropped.saturating_add(dropped);
                                        }
                                        st.inbound.push(SwfInboundEvent::MapPin {
                                            from_peer_id: peer_id.clone(),
                                            from_nick: nick.clone(),
                                            pin: clean_pin,
                                            from_snapshot: false,
                                        });
                                    }
                                }
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::MapPinRemove { pin_id, .. } => {
                        let clean_id: String = pin_id
                            .trim()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(48)
                            .collect();
                        let wire = SwfWireMsg::MapPinRemove {
                            peer_id: peer_id.clone(),
                            pin_id: clean_id.clone(),
                            sent_ms: 0,
                            auth_sig: String::new(),
                        };
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                super::remove_peer_pin(&mut h.peer_pins, &peer_id, &clean_id);
                                let dropped = h.broadcast_except(Some(&peer_id), &wire);
                                let mut st = state.lock_or_recover();
                                st.rx_count = st.rx_count.saturating_add(1);
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                st.inbound.push(SwfInboundEvent::MapPinRemove {
                                    from_peer_id: peer_id.clone(),
                                    pin_id: clean_id,
                                });
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::Caps {
                        can_scan_map,
                        can_scan_hex,
                        in_match,
                        ..
                    } => {
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if let Some(c) =
                                h.clients.iter_mut().find(|c| c.conn_id == conn_id)
                            {
                                let was_in_match = c.member.in_match;
                                c.member.can_scan_map = can_scan_map;
                                c.member.can_scan_hex = can_scan_hex;
                                c.member.in_match = in_match;
                                let mut dropped = 0u64;
                                let exited_match = was_in_match && !in_match;
                                if exited_match {
                                    h.peer_hex_gens.remove(&peer_id);
                                    super::remove_peer_pin(&mut h.peer_pins, &peer_id, "");
                                    h.snapshot.hex = super::remove_peer_hex_snapshot(
                                        &mut h.peer_hexes,
                                        &peer_id,
                                        now_epoch_ms(),
                                    );
                                    h.clear_snapshot_if_all_idle();
                                    dropped += h.broadcast_except(
                                        Some(&peer_id),
                                        &SwfWireMsg::MapPinRemove {
                                            peer_id: peer_id.clone(),
                                            pin_id: String::new(),
                                            sent_ms: 0,
                                            auth_sig: String::new(),
                                        },
                                    );
                                }
                                let (rev, members) = h.next_members_wire();
                                dropped += h.broadcast_except(
                                    None,
                                    &SwfWireMsg::Members {
                                        members: members.clone(),
                                    },
                                );
                                let mut st = state.lock_or_recover();
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                if exited_match {
                                    st.inbound.push(SwfInboundEvent::MapPinRemove {
                                        from_peer_id: peer_id.clone(),
                                        pin_id: String::new(),
                                    });
                                }
                                if st.set_members_from_wire_rev(rev, members).is_some() {
                                    st.inbound.push(SwfInboundEvent::MembersChanged);
                                }
                                true
                            } else {
                                false
                            }
                        };
                        if !accepted {
                            break;
                        }
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                    SwfWireMsg::SyncReq { .. } => {
                        // Queue the authoritative targeted Snapshot INSIDE the hub lock so a
                        // concurrent Hex cleanse can NEVER be queued ahead of an older Snapshot,
                        // and mark `needs_resync` if the client queue is transiently saturated.
                        let accepted = {
                            let mut h = hub.lock_or_recover();
                            if !h.is_active_conn(conn_id) {
                                false
                            } else {
                                let hpid = h.host_member.peer_id.clone();
                                let snapshot = h.recovery_snapshot();
                                let mut dropped = 0u64;
                                if client_tx
                                    .try_send(SwfWireMsg::Snapshot {
                                        peer_id: hpid,
                                        target_peer_id: Some(peer_id.clone()),
                                        snapshot,
                                    })
                                    .is_err()
                                {
                                    dropped += 1;
                                    if let Some(c) =
                                        h.clients.iter_mut().find(|c| c.conn_id == conn_id)
                                    {
                                        c.needs_resync = true;
                                    }
                                }
                                dropped += h.broadcast_except(
                                    Some(&peer_id),
                                    &SwfWireMsg::SyncReq {
                                        peer_id: peer_id.clone(),
                                    },
                                );
                                let mut st = state.lock_or_recover();
                                if dropped > 0 {
                                    st.diag_summary.tx_dropped =
                                        st.diag_summary.tx_dropped.saturating_add(dropped);
                                }
                                st.diag_summary.sync_req_rx =
                                    st.diag_summary.sync_req_rx.saturating_add(1);
                                st.inbound.push(SwfInboundEvent::SyncRequested {
                                    from_peer_id: peer_id.clone(),
                                });
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                    }
                    // Guests cannot wipe the host's room snapshot (an early-dying guest returning
                    // to Lobby must not clear active match data for teammates still playing!).
                    SwfWireMsg::ClearSnapshot { .. } => {}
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
    let removed = {
        let mut h = hub.lock_or_recover();
        let departed_id = h
            .clients
            .iter()
            .find(|c| c.conn_id == conn_id)
            .map(|c| c.member.peer_id.clone());
        let before = h.clients.len();
        h.clients.retain(|c| c.conn_id != conn_id);
        if h.clients.len() == before {
            false
        } else {
            if let Some(ref pid) = departed_id {
                h.peer_hex_gens.remove(pid);
                super::remove_peer_pin(&mut h.peer_pins, pid, "");
                h.snapshot.hex =
                    super::remove_peer_hex_snapshot(&mut h.peer_hexes, pid, now_epoch_ms());
            }
            // R01: If the last active in-match guest disconnects while the host is already in
            // Lobby, wipe shared Map/Perks immediately so they cannot leak into the next match!
            h.clear_snapshot_if_all_idle();
            let (rev, members) = h.next_members_wire();
            let dropped = h.broadcast_except(
                None,
                &SwfWireMsg::Members {
                    members: members.clone(),
                },
            );
            let mut st = state.lock_or_recover();
            if dropped > 0 {
                st.diag_summary.tx_dropped = st.diag_summary.tx_dropped.saturating_add(dropped);
            }
            if let Some(departed) = st.set_members_from_wire_rev(rev, members) {
                if let Some(pid) = departed_id {
                    if !st.members.iter().any(|m| m.peer_id == pid) {
                        st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: pid });
                    }
                }
                for pid in departed {
                    if !st.members.iter().any(|m| m.peer_id == pid)
                        && !st.inbound.iter().any(|ev| {
                            matches!(ev, SwfInboundEvent::PeerLeft { peer_id } if peer_id == &pid)
                        })
                    {
                        st.inbound.push(SwfInboundEvent::PeerLeft { peer_id: pid });
                    }
                }
                st.inbound.push(SwfInboundEvent::MembersChanged);
            }
            true
        }
    };
    if removed {
        crate::ui::notify_ui_repaint_if_visible();
    }
}

/// Runs Direct TCP client worker with keepalive Ping/Pong RTT tracking and clean auto-reconnect.
pub(super) fn spawn_direct_client(
    host: String,
    port: u16,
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

            let stream = match connect_tcp_any(&host, port, Duration::from_secs(4)) {
                Ok(s) => s,
                Err(e) => {
                    let mut st = state.lock_or_recover();
                    st.state = SwfConnState::Reconnecting;
                    let msg = format!("Нет связи с {host}:{port} ({e})");
                    st.error = Some(msg.clone());
                    st.push_diag(SwfDiagDir::Warn, "conn", msg);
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
                in_match,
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
                // Drain outbound publishes only after Welcome completes so handshake ordering is strict.
                let mut send_failed = false;
                if welcomed {
                    while let Ok(cmd) = out_rx.try_recv() {
                        match cmd {
                            SwfOutboundCmd::Send(msg) => {
                                if write_ndjson_line(&mut writer, &msg).is_err() {
                                    send_failed = true;
                                    break;
                                }
                                let mut st = state.lock_or_recover();
                                st.tx_count = st.tx_count.saturating_add(1);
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
                                if write_ndjson_line(
                                    &mut writer,
                                    &SwfWireMsg::Caps {
                                        peer_id: peer_id.clone(),
                                        can_scan_map,
                                        can_scan_hex,
                                        in_match,
                                    },
                                )
                                .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                            }
                            SwfOutboundCmd::RequestSync => {
                                if write_ndjson_line(
                                    &mut writer,
                                    &SwfWireMsg::SyncReq {
                                        peer_id: peer_id.clone(),
                                    },
                                )
                                .is_err()
                                {
                                    send_failed = true;
                                    break;
                                }
                                state.lock_or_recover().tx_count += 1;
                            }
                            SwfOutboundCmd::ClearSnapshot { .. }
                            | SwfOutboundCmd::ReleaseLobbySnapshot => {}
                        }
                    }
                }
                if send_failed {
                    break;
                }

                if !welcomed && connected_at.elapsed() >= Duration::from_secs(6) {
                    break;
                }

                // 10s keepalive Ping + RTT measurement; 24s timeout detects silent WiFi drops promptly.
                if welcomed && last_ping.elapsed() >= Duration::from_secs(10) {
                    let ts = now_epoch_ms();
                    if write_ndjson_line(&mut writer, &SwfWireMsg::Ping { ts_ms: ts }).is_err() {
                        break;
                    }
                    last_ping = Instant::now();
                    last_ping_sent = Some((ts, Instant::now()));
                }
                if welcomed && last_pong.elapsed() >= Duration::from_secs(24) {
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
                                let is_reconnect = st.mark_connected();
                                st.endpoint_label = format!("TCP {host}:{port}");
                                let generation = st.conn_gen;
                                st.set_members_from_welcome(members);
                                st.push_welcome_snapshot(snapshot);
                                st.inbound.push(SwfInboundEvent::MembersChanged);
                                st.push_diag(
                                    SwfDiagDir::Sys,
                                    "conn",
                                    if is_reconnect {
                                        format!("reconnected (#{generation}) to {host}:{port}")
                                    } else {
                                        format!("connected to {host}:{port}")
                                    },
                                );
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
                                st.push_diag(
                                    SwfDiagDir::Warn,
                                    "conn",
                                    format!("direct error ({code}): {message}"),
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
                st.push_diag(SwfDiagDir::Warn, "conn", "direct tcp link lost — reconnecting");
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

#[cfg(test)]
pub(super) fn verify_hub_backpressure_convergence() {
    let mk_member = |id: &str, is_host: bool| SwfMemberWire {
        peer_id: id.into(),
        nick: id.into(),
        is_host,
        in_chase: false,
        chase_elapsed_ms: 0,
        last_chase_sec: None,
        can_scan_map: true,
        can_scan_hex: true,
        in_match: true,
    };

    // 1. Transient full queue on critical Hex frame -> sets needs_resync, counts drop, and
    //    once the guest drains its channel, the next broadcast automatically pushes catch-up Snapshot + Members!
    let (tx1, rx1) = mpsc::sync_channel::<SwfWireMsg>(3);
    let fc1 = Arc::new(AtomicBool::new(false));
    let mut hub = DirectHostHub {
        room_code: "BP0001".into(),
        next_conn_id: 1,
        roster_rev: 1,
        host_member: mk_member("host", true),
        host_caps_bits: Arc::new(AtomicU8::new(super::encode_caps_bits(true, true, true))),
        host_chase_updated_at: Instant::now(),
        clients: vec![DirectClientSlot {
            conn_id: 1,
            member: mk_member("guest1", false),
            chase_updated_at: Instant::now(),
            tx: tx1,
            needs_resync: false,
            consecutive_crit_drops: 0,
            force_close: Arc::clone(&fc1),
        }],
        snapshot: SwfRoomSnapshotWire::default(),
        peer_hexes: Vec::new(),
        peer_hex_gens: HashMap::new(),
        peer_pins: Vec::new(),
        min_pin_gen: 0,
        last_intro_at: None,
    };

    let ping = SwfWireMsg::Ping { ts_ms: 1 };
    assert_eq!(hub.broadcast_except(None, &ping), 0);
    assert_eq!(hub.broadcast_except(None, &ping), 0);
    assert_eq!(hub.broadcast_except(None, &ping), 0);
    // Queue is now full (3/3). Critical Hex frame drops -> needs_resync = true, not force-closed yet!
    let hex_msg = SwfWireMsg::Hex {
        peer_id: "host".into(),
        data: SwfHexWire {
            active: true,
            names: vec!["Ruin".into()],
            sent_ms: 100,
            match_gen: 0,
        },
    };
    hub.update_snapshot(&hex_msg);
    assert_eq!(hub.broadcast_except(None, &hex_msg), 1);
    assert!(hub.clients[0].needs_resync);
    assert!(!fc1.load(Ordering::Acquire));

    // Guest drains all 3 buffered frames -> next broadcast recovers & queues catch-up Snapshot + Members!
    for _ in 0..3 {
        let _ = rx1.try_recv().unwrap();
    }
    assert_eq!(hub.broadcast_except(None, &ping), 0);
    assert!(!hub.clients[0].needs_resync, "recovery must clear needs_resync after flushing catch-up");
    let mut saw_snap_hex = false;
    let mut saw_members = false;
    while let Ok(msg) = rx1.try_recv() {
        match msg {
            SwfWireMsg::Snapshot { snapshot, .. }
                if snapshot.hex.as_ref().is_some_and(|h| h.names == ["Ruin"]) =>
            {
                saw_snap_hex = true;
            }
            SwfWireMsg::Members { .. } => saw_members = true,
            _ => {}
        }
    }
    assert!(saw_snap_hex && saw_members, "H08: recovery must push catch-up Snapshot ({saw_snap_hex}) + Members ({saw_members})");

    // 2. Persistently wedged guest hitting 4 consecutive critical drops sets force_close = true!
    let (tx2, _rx2) = mpsc::sync_channel::<SwfWireMsg>(1);
    let fc2 = Arc::new(AtomicBool::new(false));
    hub.clients[0] = DirectClientSlot {
        conn_id: 2,
        member: mk_member("guest2", false),
        chase_updated_at: Instant::now(),
        tx: tx2,
        needs_resync: false,
        consecutive_crit_drops: 0,
        force_close: Arc::clone(&fc2),
    };
    assert_eq!(hub.broadcast_except(None, &ping), 0); // fills the 1 slot
    for attempt in 1..=4 {
        assert_eq!(hub.broadcast_except(None, &hex_msg), 1);
        if attempt < 4 {
            assert!(!fc2.load(Ordering::Acquire));
        }
    }
    assert!(
        fc2.load(Ordering::Acquire),
        "H08: 4 consecutive critical drops must set force_close so wedged guest disconnects & reconnects cleanly"
    );

    // 3. R02 + R14: Guest misses the FINAL Hex cleanse (`active: false`) while its queue is full,
    //    leaving `peer_hexes` completely empty and the room quiet (zero further broadcasts).
    //    Once the guest drains its channel, `flush_resync_clients()` MUST push an authoritative
    //    empty Hex snapshot (`authoritative_hex: true`) that clears the receiver's stale Hex!
    let (tx3, rx3) = mpsc::sync_channel::<SwfWireMsg>(3);
    let fc3 = Arc::new(AtomicBool::new(false));
    hub.clients[0] = DirectClientSlot {
        conn_id: 3,
        member: mk_member("guest3", false),
        chase_updated_at: Instant::now(),
        tx: tx3,
        needs_resync: false,
        consecutive_crit_drops: 0,
        force_close: Arc::clone(&fc3),
    };
    hub.clear_snapshot();
    hub.update_snapshot(&hex_msg);
    assert_eq!(hub.broadcast_except(None, &hex_msg), 0);
    let _ = rx3.try_recv().unwrap(); // guest3 received Ruin
    // Fill guest3's queue (3/3), then Host cleanses Ruin -> dropped!
    for _ in 0..3 {
        assert_eq!(hub.broadcast_except(None, &ping), 0);
    }
    let cleanse_msg = SwfWireMsg::Hex {
        peer_id: "host".into(),
        data: SwfHexWire {
            active: false,
            names: Vec::new(),
            sent_ms: 200,
            match_gen: 0,
        },
    };
    hub.update_snapshot(&cleanse_msg);
    assert!(hub.peer_hexes.is_empty());
    assert_eq!(hub.broadcast_except(None, &cleanse_msg), 1);
    assert!(hub.clients[0].needs_resync);
    for _ in 0..3 {
        let _ = rx3.try_recv().unwrap();
    }
    // Quiet room: NO subsequent broadcast — periodic `flush_resync_clients()` must converge!
    assert_eq!(hub.flush_resync_clients(), 0);
    assert!(
        !hub.clients[0].needs_resync,
        "R02/R14: quiet-room flush_resync_clients must recover & clear needs_resync"
    );
    let mut recovery_snap = None;
    let mut saw_flush_members = false;
    while let Ok(msg) = rx3.try_recv() {
        match msg {
            SwfWireMsg::Snapshot { snapshot, .. } => recovery_snap = Some(snapshot),
            SwfWireMsg::Members { .. } => saw_flush_members = true,
            _ => {}
        }
    }
    let snap = recovery_snap.expect("R02/R14: flush_resync_clients must send authoritative Snapshot");
    assert!(snap.authoritative_hex && snap.hex_by_peer.is_empty());
    assert!(saw_flush_members);

    // Feed that authoritative empty snapshot into guest3's `SwfManagerState::push_welcome_snapshot`
    // WITHOUT `"host"` even present in guest3's local roster (R02 congested missed-Members race):
    // it MUST emit `HexPruneExcept { keep_peers: [] }` which clears `"host"` directly in `HexTracker`!
    let mut guest_st = SwfManagerState::disconnected();
    guest_st.peer_id = "guest3".into();
    // Intentionally omit `"host"` from `guest_st.members` to prove roster-independent pruning!
    guest_st.set_members_from_wire(vec![mk_member("guest3", false)]);
    guest_st.push_welcome_snapshot(snap);
    let (keep, repub_hex, repub_perks) = guest_st
        .inbound
        .iter()
        .find_map(|ev| match ev {
            SwfInboundEvent::HexPruneExcept {
                keep_peers,
                republish_local_hex,
                republish_local_perks,
            } => Some((keep_peers.clone(), *republish_local_hex, *republish_local_perks)),
            _ => None,
        })
        .expect("R02/NEW-10: authoritative recovery snapshot must emit HexPruneExcept");
    assert!(keep.is_empty());
    assert!(
        repub_hex && repub_perks,
        "NEW-10: empty authoritative recovery snapshot must signal local Hex & Perks republish"
    );
    let mut tracker = crate::hex_tracker::HexTracker::default();
    assert!(tracker.apply_remote_hex_state_from("host", true, &["Ruin".into()]));
    assert!(tracker.retain_remote_peers(&keep));
    assert!(
        !tracker.is_active(),
        "R02: HexPruneExcept must clear stale remote owner even when absent from receiver roster"
    );

    // 4. Finding #9: Guest misses the FINAL MapPinRemove while its queue is full, leaving
    //    `peer_pins` empty. Periodic `flush_resync_clients()` MUST push `authoritative_pins: true`
    //    so guest emits `MapPinsPruneExcept { keep_pins: [] }` and removes the stale remote pin!
    let (tx4, rx4) = mpsc::sync_channel::<SwfWireMsg>(3);
    let fc4 = Arc::new(AtomicBool::new(false));
    hub.clients[0] = DirectClientSlot {
        conn_id: 4,
        member: mk_member("guest4", false),
        chase_updated_at: Instant::now(),
        tx: tx4,
        needs_resync: false,
        consecutive_crit_drops: 0,
        force_close: Arc::clone(&fc4),
    };
    hub.clear_snapshot();
    let pin_msg = SwfWireMsg::MapPin {
        peer_id: "host".into(),
        pin: SwfMapPinWire {
            id: "host-bp-1".into(),
            peer_id: "host".into(),
            nick: "host".into(),
            kind: super::SwfMapPinKind::Killer,
            x: 0.4,
            y: 0.6,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 100,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        },
    };
    assert!(hub.update_snapshot(&pin_msg));
    assert_eq!(hub.broadcast_except(None, &pin_msg), 0);
    let _ = rx4.try_recv().unwrap();
    for _ in 0..3 {
        assert_eq!(hub.broadcast_except(None, &ping), 0);
    }
    let del_msg = SwfWireMsg::MapPinRemove {
        peer_id: "host".into(),
        pin_id: "host-bp-1".into(),
        sent_ms: 0,
        auth_sig: String::new(),
    };
    assert!(hub.update_snapshot(&del_msg));
    assert!(hub.peer_pins.is_empty());
    assert_eq!(hub.broadcast_except(None, &del_msg), 1);
    assert!(hub.clients[0].needs_resync);
    for _ in 0..3 {
        let _ = rx4.try_recv().unwrap();
    }
    assert_eq!(hub.flush_resync_clients(), 0);
    let mut pin_rec_snap = None;
    while let Ok(msg) = rx4.try_recv() {
        if let SwfWireMsg::Snapshot { snapshot, .. } = msg {
            pin_rec_snap = Some(snapshot);
        }
    }
    let pin_snap = pin_rec_snap.expect("Finding #9: flush_resync_clients must push authoritative pin Snapshot");
    assert!(pin_snap.authoritative_pins && pin_snap.map_pins.is_empty());
    let mut guest4_st = SwfManagerState::disconnected();
    guest4_st.peer_id = "guest4".into();
    guest4_st.push_welcome_snapshot(pin_snap);
    let keep_pins = guest4_st
        .inbound
        .iter()
        .find_map(|ev| match ev {
            SwfInboundEvent::MapPinsPruneExcept { keep_pins } => Some(keep_pins.clone()),
            _ => None,
        })
        .expect("Finding #9: authoritative pin recovery snapshot must emit MapPinsPruneExcept");
    assert!(keep_pins.is_empty());
    let mut pin_store = super::MapPinStore::new();
    let now = Instant::now();
    assert!(pin_store.apply_remote_pin(
        SwfMapPinWire {
            id: "host-bp-1".into(),
            peer_id: "host".into(),
            nick: "host".into(),
            kind: super::SwfMapPinKind::Killer,
            x: 0.4,
            y: 0.6,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 100,
            match_gen: 1,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        },
        "host",
        "host",
        1,
        now,
        &["host", "guest4"],
    ));
    assert!(pin_store.retain_remote_pins(&keep_pins));
    assert_eq!(pin_store.active_count(now), 0);

    // 5. R05: Replaced connection ID fails `is_active_conn(old_id)` immediately.
    assert!(hub.is_active_conn(4));
    assert!(!hub.is_active_conn(1));
}
