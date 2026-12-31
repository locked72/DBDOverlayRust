mod cloud;
mod codec;
mod direct;
mod pins;
mod render;
mod ws;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_SWF_DIAG_EVENTS: usize = 32;
const MAX_SWF_DIAG_DETAIL_CHARS: usize = 160;
pub(super) const REMOTE_CHASE_STALE: Duration = Duration::from_secs(45);
pub(super) const SAME_INTRO_WINDOW: Duration = Duration::from_secs(25);

pub(super) fn same_map_wire(a: &SwfMapWire, b: &SwfMapWire) -> bool {
    a.name_en.eq_ignore_ascii_case(&b.name_en) && a.realm.eq_ignore_ascii_case(&b.realm)
}

/// Canonical map identity check for room-scoped pin retention so switching floors
/// (`The Game - Upper` → `Lower`) or map variants (`Coal Tower I` → `Coal Tower`) does not wipe pins.
pub(super) fn same_pin_map_wire(a: &SwfMapWire, b: &SwfMapWire) -> bool {
    let id_a = codec::map_wire_id(a);
    let id_b = codec::map_wire_id(b);
    if !id_a.is_empty() && !id_b.is_empty() {
        codec::pin_map_ids_compatible(&id_a, &id_b)
    } else {
        same_map_wire(a, b)
    }
}

use crate::sync_util::MutexExt;

pub use codec::{
    base64_decode, base64_encode, canonical_pin_map_id, default_swf_nick, detect_local_ips,
    format_direct_invite, generate_peer_id, generate_room_code, now_epoch_ms,
    parse_invite, pin_map_ids_compatible, sanitize_nick, sanitize_room_code, InviteTarget,
    LocalIpCandidate, SwfHexWire, SwfMapPinWire, SwfMapWire, SwfMemberWire, SwfPerkRowWire,
    SwfPerksWire, SwfRoomSnapshotWire, SwfWireMsg, SWF_DEFAULT_PORT,
};
pub use pins::{
    canonical_to_rotated, diagram_keys_compatible, is_permanent_pin_ttl, player_color_for_peer,
    rotated_to_canonical, ActivePinView, MapPinStore, SwfMapPinKind, DEFAULT_MAP_PIN_TTL_SEC,
    LOCAL_PREVIEW_PEER_ID, MAX_MAP_PIN_TTL_SEC, MIN_MAP_PIN_TTL_SEC, PERMANENT_MAP_PIN_TTL_SEC,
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
    ClearSnapshot {
        keep_map: bool,
        keep_hex_from_gen: u64,
    },
    ReleaseLobbySnapshot,
    RequestSync,
    UpdateCaps {
        can_scan_map: bool,
        can_scan_hex: bool,
        in_match: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwfDiagDir {
    Tx,
    Rx,
    Sys,
    Skip,
    Warn,
}

impl SwfDiagDir {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Tx => "TX",
            Self::Rx => "RX",
            Self::Sys => "SYS",
            Self::Skip => "SKIP",
            Self::Warn => "WARN",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SwfDiagEvent {
    pub elapsed_ms: u64,
    pub dir: SwfDiagDir,
    pub kind: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwfDiagSummary {
    pub reconnect_count: u32,
    pub tx_dropped: u64,
    pub rx_filtered: u64,
    pub rx_overlay_off: u64,
    pub rx_buffered: u64,
    pub sync_req_sent: u64,
    pub sync_req_rx: u64,
}

#[derive(Debug, Clone)]
pub struct SwfDiagnosticsSnapshot {
    pub endpoint_label: String,
    pub summary: SwfDiagSummary,
    pub events: Vec<SwfDiagEvent>,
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
    pub in_match: bool,
}

impl SwfMemberView {
    pub fn is_active_chase(&self, now: Instant) -> bool {
        self.in_chase
            && (self.is_local
                || now.saturating_duration_since(self.chase_updated_at) < REMOTE_CHASE_STALE)
    }

    pub fn live_chase_sec(&self, now: Instant) -> f64 {
        let base = self.chase_elapsed_ms as f64 / 1000.0;
        if self.is_active_chase(now) {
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

fn compute_swf_render_signature(
    state: SwfConnState,
    mode: SwfMode,
    room_code: &str,
    rtt_ms: Option<u32>,
    members: &[SwfMemberView],
    now: Instant,
    preview: bool,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64
        ^ ((state as u64) << 8)
        ^ ((mode as u64) << 16)
        ^ (u64::from(preview) << 1);
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(room_code.len() as u64);
    for &b in room_code.as_bytes() {
        mix(u64::from(b));
    }
    mix(rtt_ms.map_or(u64::MAX, u64::from));
    mix(members.len() as u64);
    for m in members {
        let active_chase = m.is_active_chase(now);
        mix(m.nick.len() as u64);
        for &b in m.nick.as_bytes() {
            mix(u64::from(b));
        }
        if active_chase {
            mix(2);
            mix(m.live_chase_sec(now).max(0.0).floor() as u64);
        } else if let Some(last) = m.last_chase_sec {
            mix(1);
            mix(last.max(0.0).floor() as u64);
        } else {
            mix(0);
        }
        mix((u64::from(m.is_local) << 1) | u64::from(m.is_host));
    }
    h
}

impl SwfStatusSnapshot {
    pub fn is_connected(&self) -> bool {
        self.state == SwfConnState::Connected
    }

    pub fn render_signature(&self, now: Instant, preview: bool) -> u64 {
        compute_swf_render_signature(
            self.state,
            self.mode,
            &self.room_code,
            self.rtt_ms,
            &self.members,
            now,
            preview,
        )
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
    /// Authoritative recovery snapshot prune: remove every tracked remote Hex owner not listed here,
    /// independent of whether that owner was present in the local roster. When `republish_local_*`
    /// is set, an actively in-match peer invalidates local publish dedup so contributions erased
    /// by a dropped live intro are immediately restored (NEW-10).
    HexPruneExcept {
        keep_peers: Vec<String>,
        republish_local_hex: bool,
        republish_local_perks: bool,
    },
    Perks {
        from_peer_id: String,
        from_nick: String,
        data: SwfPerksWire,
        from_snapshot: bool,
    },
    MapPin {
        from_peer_id: String,
        from_nick: String,
        pin: SwfMapPinWire,
        from_snapshot: bool,
    },
    MapPinRemove {
        from_peer_id: String,
        pin_id: String,
    },
    /// Authoritative recovery snapshot prune: remove every remote pin not listed in `keep_pins`
    /// (`(peer_id, pin_id)` pairs), including pruning all remote pins when `keep_pins` is empty.
    MapPinsPruneExcept {
        keep_pins: Vec<(String, String)>,
    },
    MembersChanged,
    PeerLeft {
        peer_id: String,
    },
    SyncRequested {
        from_peer_id: String,
    },
}

pub(super) struct SwfManagerState {
    pub(super) mode: SwfMode,
    pub(super) state: SwfConnState,
    pub(super) conn_gen: u64,
    pub(super) room_code: String,
    pub(super) peer_id: String,
    pub(super) host_port: u16,
    pub(super) invite_text: String,
    pub(super) endpoint_label: String,
    pub(super) rtt_ms: Option<u32>,
    pub(super) error: Option<String>,
    pub(super) members: Vec<SwfMemberView>,
    pub(super) local_chase_override: Option<(bool, u64, Instant, Option<f64>)>,
    pub(super) last_roster_rev: u64,
    pub(super) inbound: Vec<SwfInboundEvent>,
    pub(super) tx_count: u64,
    pub(super) rx_count: u64,
    pub(super) failover_used: bool,
    pub(super) diag_started_at: Instant,
    pub(super) diag_summary: SwfDiagSummary,
    pub(super) diag_events: VecDeque<SwfDiagEvent>,
}

impl SwfManagerState {
    fn disconnected() -> Self {
        Self {
            mode: SwfMode::Disconnected,
            state: SwfConnState::Disconnected,
            conn_gen: 0,
            room_code: String::new(),
            peer_id: String::new(),
            host_port: SWF_DEFAULT_PORT,
            invite_text: String::new(),
            endpoint_label: String::new(),
            rtt_ms: None,
            error: None,
            members: Vec::new(),
            local_chase_override: None,
            last_roster_rev: 0,
            inbound: Vec::new(),
            tx_count: 0,
            rx_count: 0,
            failover_used: false,
            diag_started_at: Instant::now(),
            diag_summary: SwfDiagSummary::default(),
            diag_events: VecDeque::with_capacity(MAX_SWF_DIAG_EVENTS),
        }
    }

    pub(super) fn push_diag(&mut self, dir: SwfDiagDir, kind: &'static str, detail: impl Into<String>) {
        if self.diag_events.len() >= MAX_SWF_DIAG_EVENTS {
            self.diag_events.pop_front();
        }
        let mut detail = detail.into();
        if detail.chars().count() > MAX_SWF_DIAG_DETAIL_CHARS {
            let truncated: String = detail
                .chars()
                .take(MAX_SWF_DIAG_DETAIL_CHARS.saturating_sub(1))
                .collect();
            detail = format!("{truncated}…");
        }
        self.diag_events.push_back(SwfDiagEvent {
            elapsed_ms: self.diag_started_at.elapsed().as_millis() as u64,
            dir,
            kind,
            detail,
        });
    }

    pub(super) fn mark_connected(&mut self) -> bool {
        let is_reconnect = self.conn_gen > 0;
        self.conn_gen = self.conn_gen.wrapping_add(1);
        if is_reconnect {
            self.diag_summary.reconnect_count = self.diag_summary.reconnect_count.saturating_add(1);
        }
        self.state = SwfConnState::Connected;
        self.error = None;
        self.local_chase_override = None;
        is_reconnect
    }

    /// Replaces `self.members` only if `rev` is strictly newer than `self.last_roster_rev`,
    /// preventing concurrent DirectHost client threads from overwriting a newer roster with an older one.
    pub(super) fn set_members_from_wire_rev(
        &mut self,
        rev: u64,
        wire: Vec<SwfMemberWire>,
    ) -> Option<Vec<String>> {
        if rev <= self.last_roster_rev {
            return None;
        }
        self.last_roster_rev = rev;
        Some(self.set_members_from_wire(wire))
    }

    /// Applies an authoritative `Welcome` roster on a fresh connection / reconnect, explicitly
    /// clearing any prior locally-authoritative chase override so stale pre-disconnect chase state
    /// resets cleanly before `SwfSyncTracker` republishes any currently live chase.
    pub(super) fn set_members_from_welcome(&mut self, wire: Vec<SwfMemberWire>) -> Vec<String> {
        self.set_members_from_welcome_at(wire, Instant::now())
    }

    pub(super) fn set_members_from_welcome_at(
        &mut self,
        wire: Vec<SwfMemberWire>,
        now: Instant,
    ) -> Vec<String> {
        self.local_chase_override = None;
        self.set_members_from_wire_inner(wire, now, true)
    }

    /// Replaces `self.members` from wire data and returns non-local `peer_id`s that disappeared
    /// from the roster so callers can emit ordered `SwfInboundEvent::PeerLeft` events.
    pub(super) fn set_members_from_wire(&mut self, wire: Vec<SwfMemberWire>) -> Vec<String> {
        self.set_members_from_wire_at(wire, Instant::now())
    }

    pub(super) fn set_members_from_wire_at(
        &mut self,
        wire: Vec<SwfMemberWire>,
        now: Instant,
    ) -> Vec<String> {
        self.set_members_from_wire_inner(wire, now, false)
    }

    fn set_members_from_wire_inner(
        &mut self,
        wire: Vec<SwfMemberWire>,
        now: Instant,
        is_welcome: bool,
    ) -> Vec<String> {
        let local_id = self.peer_id.clone();
        let prev_members = std::mem::take(&mut self.members);
        let local_override = (!is_welcome).then_some(self.local_chase_override).flatten();
        self.members = wire
            .into_iter()
            .map(|m| {
                let is_local = !local_id.is_empty() && m.peer_id == local_id;
                let prev = prev_members.iter().find(|p| p.peer_id == m.peer_id);
                // Finding #12: preserve locally authoritative chase fields across ordinary roster
                // updates (`Members` triggered by `Caps` queued ahead of a local `Chase` stop)
                // so a pre-stop roster echo can never resurrect a stopped local chase indefinitely.
                let (in_chase, chase_elapsed_ms, chase_updated_at, last_chase_sec) =
                    if is_local {
                        if let Some((lc_in, lc_ms, lc_at, lc_last)) = local_override {
                            (lc_in, lc_ms, lc_at, lc_last)
                        } else if !is_welcome {
                            if let Some(p) = prev {
                                (
                                    p.in_chase,
                                    p.chase_elapsed_ms,
                                    p.chase_updated_at,
                                    p.last_chase_sec,
                                )
                            } else {
                                (m.in_chase, m.chase_elapsed_ms, now, m.last_chase_sec)
                            }
                        } else {
                            (m.in_chase, m.chase_elapsed_ms, now, m.last_chase_sec)
                        }
                    } else if !is_welcome {
                        // Finding #13: roster snapshots extrapolate `chase_elapsed_ms` from the
                        // server's last chase timestamp without receiving any new heartbeat from
                        // that peer. Never refresh `chase_updated_at` on `true -> true` roster
                        // merges (even delayed rosters) so only real `Chase` messages/heartbeats
                        // via `apply_member_chase_at` (or fresh `Welcome`) can refresh freshness!
                        match prev {
                            Some(p) if p.in_chase && m.in_chase => (
                                true,
                                p.chase_elapsed_ms,
                                p.chase_updated_at,
                                m.last_chase_sec.or(p.last_chase_sec),
                            ),
                            Some(p) if !p.in_chase && !m.in_chase => (
                                false,
                                m.chase_elapsed_ms,
                                p.chase_updated_at,
                                m.last_chase_sec,
                            ),
                            _ => (m.in_chase, m.chase_elapsed_ms, now, m.last_chase_sec),
                        }
                    } else {
                        (m.in_chase, m.chase_elapsed_ms, now, m.last_chase_sec)
                    };
                SwfMemberView {
                    is_local,
                    peer_id: m.peer_id,
                    nick: m.nick,
                    is_host: m.is_host,
                    in_chase,
                    chase_elapsed_ms,
                    chase_updated_at,
                    last_chase_sec,
                    can_scan_map: m.can_scan_map,
                    can_scan_hex: m.can_scan_hex,
                    in_match: m.in_match,
                }
            })
            .collect();
        prev_members
            .into_iter()
            .filter(|p| {
                !p.is_local && !self.members.iter().any(|cur| cur.peer_id == p.peer_id)
            })
            .map(|p| p.peer_id)
            .collect()
    }

    pub(super) fn apply_member_chase(
        &mut self,
        peer_id: &str,
        in_chase: bool,
        elapsed_ms: u64,
        last_sec: Option<f64>,
    ) {
        self.apply_member_chase_at(peer_id, in_chase, elapsed_ms, last_sec, Instant::now());
    }

    pub(super) fn apply_member_chase_at(
        &mut self,
        peer_id: &str,
        in_chase: bool,
        elapsed_ms: u64,
        last_sec: Option<f64>,
        now: Instant,
    ) {
        let mut resolved_last_sec = last_sec;
        if let Some(m) = self.members.iter_mut().find(|m| m.peer_id == peer_id) {
            m.in_chase = in_chase;
            m.chase_elapsed_ms = elapsed_ms;
            m.chase_updated_at = now;
            if !in_chase || last_sec.is_some() {
                m.last_chase_sec = last_sec;
            }
            resolved_last_sec = m.last_chase_sec;
        }
        if !self.peer_id.is_empty() && peer_id == self.peer_id {
            self.local_chase_override = Some((in_chase, elapsed_ms, now, resolved_last_sec));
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
        if snap.authoritative_hex {
            // Authoritative recovery snapshot: prune EVERY tracked remote owner not listed in
            // `snap.hex_by_peer` (including owners absent from a stale local roster and `""`),
            // then deliver any remaining active remote owners below!
            let keep_peers: Vec<String> = snap
                .hex_by_peer
                .iter()
                .take(8)
                .filter(|(id, _)| id != &self.peer_id && !id.is_empty())
                .map(|(id, _)| id.clone())
                .collect();
            let republish_local_hex = !snap.hex_by_peer.iter().any(|(id, _)| id == &self.peer_id);
            let republish_local_perks = true;
            self.inbound.push(SwfInboundEvent::HexPruneExcept {
                keep_peers,
                republish_local_hex,
                republish_local_perks,
            });
        }
        if !snap.hex_by_peer.is_empty() {
            let sent_ms = snap.hex.as_ref().map_or(0, |h| h.sent_ms);
            for (id, names) in snap.hex_by_peer.into_iter().take(8) {
                if id == self.peer_id {
                    continue;
                }
                let match_gen = snap
                    .hex_gen_by_peer
                    .iter()
                    .find(|(k, _)| k == &id)
                    .map_or(0, |(_, g)| *g);
                self.inbound.push(SwfInboundEvent::Hex {
                    from_nick: self.nick_for(&id),
                    from_peer_id: id,
                    data: SwfHexWire { active: true, names, sent_ms, match_gen },
                    from_snapshot: true,
                });
            }
        } else if !snap.authoritative_hex {
            if let Some(hex) = snap.hex.filter(|h| h.active) {
                self.inbound.push(SwfInboundEvent::Hex {
                    from_peer_id: String::new(),
                    from_nick: "SWF".to_string(),
                    data: hex,
                    from_snapshot: true,
                });
            }
        }
        if let Some(perks) = snap.perks {
            self.inbound.push(SwfInboundEvent::Perks {
                from_peer_id: String::new(),
                from_nick: "SWF".to_string(),
                data: perks,
                from_snapshot: true,
            });
        }
        let mut sanitized_pins: Vec<SwfMapPinWire> = Vec::new();
        for mut pin in snap.map_pins.into_iter().take(pins::MAX_PINS_TOTAL) {
            if !codec::sanitize_map_pin(&mut pin) {
                continue;
            }
            if pin.peer_id == self.peer_id {
                continue;
            }
            sanitized_pins.push(pin);
        }
        if snap.authoritative_pins {
            let keep_pins: Vec<(String, String)> = sanitized_pins
                .iter()
                .map(|p| (p.peer_id.clone(), p.id.clone()))
                .collect();
            self.inbound
                .push(SwfInboundEvent::MapPinsPruneExcept { keep_pins });
        }
        for pin in sanitized_pins {
            let from_peer_id = pin.peer_id.clone();
            let from_nick = if !pin.nick.trim().is_empty() {
                pin.nick.clone()
            } else {
                self.nick_for(&from_peer_id)
            };
            self.inbound.push(SwfInboundEvent::MapPin {
                from_peer_id,
                from_nick,
                pin,
                from_snapshot: true,
            });
        }
    }

    fn to_snapshot(&self) -> SwfStatusSnapshot {
        let now = Instant::now();
        let members = self
            .members
            .iter()
            .map(|m| {
                let mut out = m.clone();
                if !out.is_active_chase(now) {
                    out.in_chase = false;
                }
                out
            })
            .collect();
        SwfStatusSnapshot {
            mode: self.mode,
            state: self.state,
            room_code: self.room_code.clone(),
            host_port: self.host_port,
            invite_text: self.invite_text.clone(),
            rtt_ms: self.rtt_ms,
            error: self.error.clone(),
            members,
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
        match_gen: 0,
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

pub(super) fn prune_peer_pins(pins: &mut Vec<(SwfMapPinWire, Instant)>, now: Instant) {
    pins.retain(|(pin, at)| {
        if is_permanent_pin_ttl(pin.ttl_sec) {
            return true;
        }
        let ttl = Duration::from_secs(u64::from(
            pin.ttl_sec.clamp(MIN_MAP_PIN_TTL_SEC, MAX_MAP_PIN_TTL_SEC),
        ));
        now.saturating_duration_since(*at) < ttl
    });
}

pub(super) fn pin_matches_room_context(
    pin: &SwfMapPinWire,
    min_pin_gen: u64,
    cur_map: Option<&SwfMapWire>,
) -> bool {
    if min_pin_gen > 0 && pin.match_gen < min_pin_gen {
        return false;
    }
    if !pin.map_id.is_empty() {
        if let Some(m) = cur_map {
            let cur_id = codec::map_wire_id(m);
            if !cur_id.is_empty() && !codec::pin_map_ids_compatible(&cur_id, &pin.map_id) {
                return false;
            }
        }
    }
    true
}

pub(super) fn upsert_peer_pin(
    pins: &mut Vec<(SwfMapPinWire, Instant)>,
    mut pin: SwfMapPinWire,
    owner_peer_id: &str,
    owner_nick: &str,
    now: Instant,
) -> Option<SwfMapPinWire> {
    if owner_peer_id.is_empty() {
        return None;
    }
    pin.peer_id = owner_peer_id.to_string();
    if !owner_nick.trim().is_empty() && owner_nick != "SWF" {
        pin.nick = sanitize_nick(owner_nick);
    }
    if !codec::sanitize_map_pin(&mut pin) {
        return None;
    }
    let age = Duration::from_millis(u64::from(pin.age_ms));
    if !is_permanent_pin_ttl(pin.ttl_sec) {
        let ttl = Duration::from_secs(u64::from(pin.ttl_sec));
        if age >= ttl {
            return None;
        }
    }
    let created_at = now.checked_sub(age).unwrap_or(now);
    prune_peer_pins(pins, now);
    // Prevent a different peer from colliding with or overwriting another owner's pin id.
    if pins
        .iter()
        .any(|(p, _)| p.id == pin.id && p.peer_id != pin.peer_id)
    {
        return None;
    }
    if let Some((existing, at)) = pins
        .iter_mut()
        .find(|(p, _)| p.id == pin.id && p.peer_id == pin.peer_id)
    {
        *existing = pin.clone();
        *at = created_at;
        return Some(pin);
    }
    while pins
        .iter()
        .filter(|(p, _)| p.peer_id == pin.peer_id)
        .count()
        >= pins::MAX_PINS_PER_PEER
    {
        if let Some(pos) = pins.iter().position(|(p, _)| p.peer_id == pin.peer_id) {
            pins.remove(pos);
        } else {
            break;
        }
    }
    while pins.len() >= pins::MAX_PINS_TOTAL {
        pins.remove(0);
    }
    pins.push((pin.clone(), created_at));
    Some(pin)
}

pub(super) fn remove_peer_pin(
    pins: &mut Vec<(SwfMapPinWire, Instant)>,
    owner_peer_id: &str,
    pin_id: &str,
) -> bool {
    if owner_peer_id.is_empty() {
        return false;
    }
    let before = pins.len();
    if pin_id.trim().is_empty() {
        pins.retain(|(p, _)| p.peer_id != owner_peer_id);
    } else {
        pins.retain(|(p, _)| !(p.peer_id == owner_peer_id && p.id == pin_id));
    }
    pins.len() != before
}

pub(super) fn snapshot_peer_pins(
    pins: &mut Vec<(SwfMapPinWire, Instant)>,
    now: Instant,
) -> Vec<SwfMapPinWire> {
    prune_peer_pins(pins, now);
    pins.iter()
        .map(|(p, at)| {
            let mut out = p.clone();
            out.age_ms = now
                .saturating_duration_since(*at)
                .as_millis()
                .min(u32::MAX as u128) as u32;
            out
        })
        .collect()
}

pub struct SwfManager {
    state: Arc<Mutex<SwfManagerState>>,
    stop: Option<Arc<AtomicBool>>,
    out_tx: Option<mpsc::SyncSender<SwfOutboundCmd>>,
    worker: Option<thread::JoinHandle<()>>,
    peer_id: String,
    session_id: u64,
    local_caps: (bool, bool, bool),
    local_caps_bits: Arc<AtomicU8>,
    #[cfg(test)]
    fail_next_map_sends: std::sync::atomic::AtomicUsize,
    pub last_event_note: String,
}

pub(super) fn encode_caps_bits(can_scan_map: bool, can_scan_hex: bool, in_match: bool) -> u8 {
    u8::from(can_scan_map) | (u8::from(can_scan_hex) << 1) | (u8::from(in_match) << 2)
}

pub(super) fn decode_caps_bits(bits: u8) -> (bool, bool, bool) {
    ((bits & 1) != 0, (bits & 2) != 0, (bits & 4) != 0)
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
            local_caps: (true, true, true),
            local_caps_bits: Arc::new(AtomicU8::new(encode_caps_bits(true, true, true))),
            #[cfg(test)]
            fail_next_map_sends: std::sync::atomic::AtomicUsize::new(0),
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

    pub fn local_peer_id(&self) -> String {
        self.peer_id.clone()
    }

    pub fn connection_gen(&self) -> u64 {
        if self.out_tx.is_none() {
            return 0;
        }
        self.state.lock_or_recover().conn_gen
    }

    pub fn diag_summary(&self) -> SwfDiagSummary {
        self.state.lock_or_recover().diag_summary
    }

    pub fn has_diag_events(&self) -> bool {
        !self.state.lock_or_recover().diag_events.is_empty()
    }

    pub fn diagnostics(&self) -> SwfDiagnosticsSnapshot {
        let st = self.state.lock_or_recover();
        SwfDiagnosticsSnapshot {
            endpoint_label: st.endpoint_label.clone(),
            summary: st.diag_summary,
            events: st.diag_events.iter().cloned().collect(),
        }
    }

    pub fn record_diag(&self, dir: SwfDiagDir, kind: &'static str, detail: impl Into<String>) {
        self.state.lock_or_recover().push_diag(dir, kind, detail);
    }

    pub fn note_rx_filtered(&self, kind: &'static str, detail: impl Into<String>) {
        let mut st = self.state.lock_or_recover();
        st.diag_summary.rx_filtered = st.diag_summary.rx_filtered.saturating_add(1);
        st.push_diag(SwfDiagDir::Skip, kind, detail);
    }

    pub fn note_rx_overlay_off(&self, kind: &'static str, detail: impl Into<String>) {
        let mut st = self.state.lock_or_recover();
        st.diag_summary.rx_filtered = st.diag_summary.rx_filtered.saturating_add(1);
        st.diag_summary.rx_overlay_off = st.diag_summary.rx_overlay_off.saturating_add(1);
        st.push_diag(SwfDiagDir::Skip, kind, detail);
    }

    pub fn note_rx_buffered(&self, kind: &'static str, detail: impl Into<String>) {
        let mut st = self.state.lock_or_recover();
        st.diag_summary.rx_buffered = st.diag_summary.rx_buffered.saturating_add(1);
        st.push_diag(SwfDiagDir::Sys, kind, detail);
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

    pub fn is_reconnecting(&self) -> bool {
        if self.out_tx.is_none() {
            return false;
        }
        self.state.lock_or_recover().state == SwfConnState::Reconnecting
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
        let now = Instant::now();
        let st = self.state.lock_or_recover();
        st.state == SwfConnState::Connected && st.members.iter().any(|m| m.is_active_chase(now))
    }

    /// Zero-allocation signature matching `SwfStatusSnapshot::render_signature`, used by the
    /// engine loop to refresh the SWF Party overlay immediately on ANY chase/last-chase/roster change.
    pub fn render_signature(&self, now: Instant, preview: bool) -> u64 {
        let st = self.state.lock_or_recover();
        compute_swf_render_signature(
            st.state,
            st.mode,
            &st.room_code,
            st.rtt_ms,
            &st.members,
            now,
            preview,
        )
    }

    pub fn local_capabilities(&self) -> (bool, bool) {
        (self.local_caps.0, self.local_caps.1)
    }

    pub fn local_presence(&self) -> (bool, bool, bool) {
        self.local_caps
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_local_capabilities(&mut self, can_scan_map: bool, can_scan_hex: bool) {
        let in_match = self.local_caps.2;
        self.set_local_presence(can_scan_map, can_scan_hex, in_match);
    }

    pub fn set_local_presence(&mut self, can_scan_map: bool, can_scan_hex: bool, in_match: bool) {
        let next = (can_scan_map, can_scan_hex, in_match);
        if self.local_caps == next {
            return;
        }
        let committed = if let Some(tx) = &self.out_tx {
            tx.try_send(SwfOutboundCmd::UpdateCaps {
                can_scan_map,
                can_scan_hex,
                in_match,
            })
            .is_ok()
        } else {
            true
        };
        if committed {
            self.local_caps = next;
            self.local_caps_bits.store(
                encode_caps_bits(can_scan_map, can_scan_hex, in_match),
                Ordering::Release,
            );
        }
    }

    pub fn clear_local_snapshot(&self) {
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::ClearSnapshot {
                keep_map: false,
                keep_hex_from_gen: 0,
            });
        }
    }

    /// Clears stale previous-match Map/Perks and older-generation Hexes while preserving
    /// current-match pre-map Hex contributions (`match_gen >= keep_hex_from_gen`).
    pub fn clear_local_snapshot_for_new_match(&self, keep_hex_from_gen: u64) {
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::ClearSnapshot {
                keep_map: false,
                keep_hex_from_gen,
            });
        }
    }

    /// Releases only the local peer's own Hex/Chase contribution on returning to Lobby without
    /// wiping live remote teammates' Hexes/Map/Perks while other peers still have active state.
    pub fn release_lobby_snapshot(&self) {
        if let Some(tx) = &self.out_tx {
            let _ = tx.try_send(SwfOutboundCmd::ReleaseLobbySnapshot);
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
            Arc::clone(&self.local_caps_bits),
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
                st.push_diag(SwfDiagDir::Warn, "conn", format!("direct host bind failed: {e}"));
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
                #[cfg(test)]
                backup_override: None,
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
                #[cfg(test)]
                backup_override: None,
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
                backup_override: None,
            },
            room_code,
            nick,
            is_host,
        );
    }

    #[cfg(test)]
    pub(super) fn create_cloud_endpoint_with_backup(
        &mut self,
        host: &str,
        port: u16,
        backup_host: &str,
        backup_port: u16,
        room_code: String,
        nick: String,
    ) {
        self.start_cloud_internal(
            cloud::CloudEndpoint {
                host: host.to_string(),
                port,
                use_tls: false,
                allow_backup_failover: true,
                backup_override: Some((backup_host.to_string(), backup_port)),
            },
            room_code,
            nick,
            true,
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

    fn send_outbound(&self, kind: &'static str, msg: SwfWireMsg) -> bool {
        if let Some(tx) = &self.out_tx {
            if tx.try_send(SwfOutboundCmd::Send(Box::new(msg))).is_ok() {
                return true;
            }
            let mut st = self.state.lock_or_recover();
            st.diag_summary.tx_dropped = st.diag_summary.tx_dropped.saturating_add(1);
            st.push_diag(
                SwfDiagDir::Warn,
                kind,
                format!("outbound queue full/closed ({kind})"),
            );
        }
        false
    }

    pub fn request_room_sync(&self, reason: &str) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        if let Some(tx) = &self.out_tx {
            if tx.try_send(SwfOutboundCmd::RequestSync).is_ok() {
                let mut st = self.state.lock_or_recover();
                st.diag_summary.sync_req_sent = st.diag_summary.sync_req_sent.saturating_add(1);
                st.push_diag(SwfDiagDir::Tx, "sync", format!("SyncReq ({reason})"));
                return true;
            }
            let mut st = self.state.lock_or_recover();
            st.diag_summary.tx_dropped = st.diag_summary.tx_dropped.saturating_add(1);
            st.push_diag(SwfDiagDir::Warn, "sync", "SyncReq dropped (queue full)");
        }
        false
    }

    pub fn publish_map(&self, mut data: SwfMapWire) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        #[cfg(test)]
        if self.fail_next_map_sends.load(Ordering::Acquire) > 0 {
            self.fail_next_map_sends.fetch_sub(1, Ordering::AcqRel);
            return false;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        let label = if let Some(ref unavail) = data.unavailable_name {
            format!("Map [{}] (no local PNG)", unavail)
        } else {
            format!("Map [{}]", data.name_en)
        };
        let ok = self.send_outbound(
            "map",
            SwfWireMsg::Map {
                peer_id: self.peer_id.clone(),
                data,
            },
        );
        if ok {
            self.record_diag(SwfDiagDir::Tx, "map", label);
        }
        ok
    }

    pub fn publish_hex(&self, mut data: SwfHexWire) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        let label = if data.active {
            if data.names.is_empty() {
                "Hex [icon only]".to_string()
            } else {
                format!("Hex [{}]", data.names.join(", "))
            }
        } else {
            "Hex cleared".to_string()
        };
        let ok = self.send_outbound(
            "hex",
            SwfWireMsg::Hex {
                peer_id: self.peer_id.clone(),
                data,
            },
        );
        if ok {
            self.record_diag(SwfDiagDir::Tx, "hex", label);
        }
        ok
    }

    pub fn publish_perks(&self, mut data: SwfPerksWire) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        if data.sent_ms == 0 {
            data.sent_ms = now_epoch_ms();
        }
        if data.rows.len() > 4 {
            data.rows.truncate(4);
        }
        let rows_len = data.rows.len();
        let perks_cnt: usize = data
            .rows
            .iter()
            .flat_map(|r| r.perk_ids.iter().flatten())
            .count();
        let ok = self.send_outbound(
            "perks",
            SwfWireMsg::Perks {
                peer_id: self.peer_id.clone(),
                data,
            },
        );
        if ok {
            self.record_diag(
                SwfDiagDir::Tx,
                "perks",
                format!("Perks ({rows_len} rows, {perks_cnt} perks)"),
            );
        }
        ok
    }

    pub fn publish_chase(&self, in_chase: bool, elapsed_ms: u64, last_sec: Option<f64>) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        {
            let mut st = self.state.lock_or_recover();
            let pid = st.peer_id.clone();
            st.apply_member_chase(&pid, in_chase, elapsed_ms, last_sec);
        }
        self.send_outbound(
            "chase",
            SwfWireMsg::Chase {
                peer_id: self.peer_id.clone(),
                in_chase,
                elapsed_ms,
                last_sec,
            },
        )
    }

    pub fn publish_map_pin(&self, mut pin: SwfMapPinWire) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        pin.peer_id = self.peer_id.clone();
        if pin.sent_ms == 0 {
            pin.sent_ms = now_epoch_ms();
        }
        if !codec::sanitize_map_pin(&mut pin) {
            return false;
        }
        let kind = pin.kind;
        let ok = self.send_outbound(
            "map_pin",
            SwfWireMsg::MapPin {
                peer_id: self.peer_id.clone(),
                pin,
            },
        );
        if ok {
            self.record_diag(SwfDiagDir::Tx, "pin", format!("Pin [{kind:?}]"));
        }
        ok
    }

    pub fn publish_map_pin_remove(&self, pin_id: String) -> bool {
        if self.peer_id.is_empty() || !self.is_connected() {
            return false;
        }
        let label = if pin_id.trim().is_empty() {
            "Pin clear (own)".to_string()
        } else {
            format!("Pin remove [{pin_id}]")
        };
        let ok = self.send_outbound(
            "map_pin_remove",
            SwfWireMsg::MapPinRemove {
                peer_id: self.peer_id.clone(),
                pin_id,
                sent_ms: now_epoch_ms(),
                auth_sig: String::new(),
            },
        );
        if ok {
            self.record_diag(SwfDiagDir::Tx, "pin", label);
        }
        ok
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
    pub fn set_fail_next_map_sends(&self, count: usize) {
        self.fail_next_map_sends.store(count, Ordering::Release);
    }

    #[cfg(test)]
    pub fn push_test_inbound(&self, ev: SwfInboundEvent) {
        self.state.lock_or_recover().inbound.push(ev);
    }

    #[cfg(test)]
    pub fn set_test_conn_state(&self, next: SwfConnState, conn_gen: u64) {
        let mut st = self.state.lock_or_recover();
        st.state = next;
        st.conn_gen = conn_gen;
    }

    #[cfg(test)]
    pub fn attach_test_connected_queue(&mut self, cap: usize) -> TestSwfOutboundRx {
        self.leave();
        self.session_id = self.session_id.wrapping_add(1).max(1);
        self.peer_id = "test-peer".to_string();
        let (out_tx, out_rx) = mpsc::sync_channel::<SwfOutboundCmd>(cap);
        self.out_tx = Some(out_tx);
        {
            let mut st = self.state.lock_or_recover();
            st.mode = SwfMode::DirectHost;
            st.state = SwfConnState::Connected;
            st.conn_gen = 1;
            st.peer_id = self.peer_id.clone();
            st.room_code = "TSTQ01".to_string();
        }
        TestSwfOutboundRx(out_rx)
    }
}

#[cfg(test)]
pub struct TestSwfOutboundRx(mpsc::Receiver<SwfOutboundCmd>);

#[cfg(test)]
impl TestSwfOutboundRx {
    pub fn drain_all(&self) -> Vec<SwfMapWire> {
        let mut maps = Vec::new();
        while let Ok(cmd) = self.0.try_recv() {
            if let SwfOutboundCmd::Send(msg) = cmd {
                if let SwfWireMsg::Map { data, .. } = *msg {
                    maps.push(data);
                }
            }
        }
        maps
    }

    pub fn drain_pin_removes(&self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(cmd) = self.0.try_recv() {
            if let SwfOutboundCmd::Send(msg) = cmd {
                if let SwfWireMsg::MapPinRemove { pin_id, .. } = *msg {
                    out.push(pin_id);
                }
            }
        }
        out
    }

    pub fn drain_pins(&self) -> Vec<SwfMapPinWire> {
        let mut out = Vec::new();
        while let Ok(cmd) = self.0.try_recv() {
            if let SwfOutboundCmd::Send(msg) = cmd {
                if let SwfWireMsg::MapPin { pin, .. } = *msg {
                    out.push(pin);
                }
            }
        }
        out
    }

    pub fn drain_pin_ops(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        while let Ok(cmd) = self.0.try_recv() {
            if let SwfOutboundCmd::Send(msg) = cmd {
                match *msg {
                    SwfWireMsg::MapPinRemove { pin_id, .. } => out.push(("rm", pin_id)),
                    SwfWireMsg::MapPin { pin, .. } => out.push(("pin", pin.id)),
                    _ => {}
                }
            }
        }
        out
    }
}
