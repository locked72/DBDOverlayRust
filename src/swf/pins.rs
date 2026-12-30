use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::UiLang;

use super::codec::{now_epoch_ms, sanitize_nick, SwfMapPinWire};

pub const LOCAL_PREVIEW_PEER_ID: &str = "__local__";
pub const MAX_PINS_PER_PEER: usize = 6;
pub const MAX_PINS_TOTAL: usize = 24;
pub const PERMANENT_MAP_PIN_TTL_SEC: u16 = 0;
pub const DEFAULT_MAP_PIN_TTL_SEC: u16 = 15;
pub const MIN_MAP_PIN_TTL_SEC: u16 = 5;
pub const MAX_MAP_PIN_TTL_SEC: u16 = 120;
const PIN_FADE_OUT_SECS: f32 = 1.5;
pub const PIN_COUNTDOWN_TICK_MS: u64 = 250;

#[inline]
pub const fn is_permanent_pin_ttl(ttl_sec: u16) -> bool {
    ttl_sec == PERMANENT_MAP_PIN_TTL_SEC
}

static LOCAL_PIN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Single process-wide monotonic tick bucket (`250 ms` cadence -> max 4 Hz) shared by ALL active
/// pins so N staggered pins synchronize onto ONE animation schedule instead of N × 4 rebuilds/sec.
pub(crate) fn global_pin_tick_bucket(now: Instant) -> i64 {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let origin = *ORIGIN.get_or_init(|| now);
    if now >= origin {
        (now.saturating_duration_since(origin).as_millis() as i64) / (PIN_COUNTDOWN_TICK_MS as i64)
    } else {
        let delta = origin.saturating_duration_since(now).as_millis() as i64;
        -((delta + (PIN_COUNTDOWN_TICK_MS as i64) - 1) / (PIN_COUNTDOWN_TICK_MS as i64))
    }
}

/// Checks whether a pin's originating map diagram (`diagram_key`) matches the locally loaded map
/// diagram so teammates with different creators or single-floor vs combined-floor layouts never
/// plot mismatched normalized `(x, y)` coordinates on the wrong diagram.
pub fn diagram_keys_compatible(local_diagram_key: &str, pin_diagram_key: &str) -> bool {
    let pin_k = pin_diagram_key.trim();
    if pin_k.is_empty() {
        return true;
    }
    let loc_k = local_diagram_key.trim();
    !loc_k.is_empty() && loc_k.eq_ignore_ascii_case(pin_k)
}

/// Curated 4-player high-contrast palette (distinct from Killer crimson and crisp on dark & snow maps).
pub const PLAYER_PIN_PALETTE: [[u8; 3]; 4] = [
    [56, 189, 248],  // Sky Cyan
    [251, 191, 36],  // Amber Gold
    [52, 211, 153],  // Emerald Mint
    [192, 132, 252], // Orchid Violet
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwfMapPinKind {
    Killer,
    Generator,
    ThreeGen,
    Pallet,
    Totem,
    Danger,
    GoingHere,
}

impl SwfMapPinKind {
    pub const ALL: [Self; 7] = [
        Self::Killer,
        Self::Generator,
        Self::ThreeGen,
        Self::Pallet,
        Self::Totem,
        Self::Danger,
        Self::GoingHere,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Killer => 0,
            Self::Generator => 1,
            Self::ThreeGen => 2,
            Self::Pallet => 3,
            Self::Totem => 4,
            Self::Danger => 5,
            Self::GoingHere => 6,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Killer),
            1 => Some(Self::Generator),
            2 => Some(Self::ThreeGen),
            3 => Some(Self::Pallet),
            4 => Some(Self::Totem),
            5 => Some(Self::Danger),
            6 => Some(Self::GoingHere),
            _ => None,
        }
    }

    pub const fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub const fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Killer => lang.t("Убийца здесь", "Killer here"),
            Self::Generator => lang.t("Генератор", "Generator"),
            Self::ThreeGen => lang.t("Треугольник генераторов", "3-Gen"),
            Self::Pallet => lang.t("Паллета", "Pallet"),
            Self::Totem => lang.t("Тотем", "Totem"),
            Self::Danger => lang.t("Опасная зона", "Danger zone"),
            Self::GoingHere => lang.t("Иду сюда", "Going here"),
        }
    }

    pub fn short_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Killer => lang.t("Убийца", "Killer"),
            Self::Generator => lang.t("Ген", "Gen"),
            Self::ThreeGen => lang.t("3-ген", "3-Gen"),
            Self::Pallet => lang.t("Паллета", "Pallet"),
            Self::Totem => lang.t("Тотем", "Totem"),
            Self::Danger => lang.t("Опасно", "Danger"),
            Self::GoingHere => lang.t("Иду", "Going"),
        }
    }

    pub const fn accent_rgb(self) -> [u8; 3] {
        match self {
            Self::Killer => [248, 86, 104],    // Crimson
            Self::Generator => [250, 204, 21], // Warm Yellow
            Self::ThreeGen => [251, 146, 60],  // Orange
            Self::Pallet => [226, 180, 104],   // Timber Tan
            Self::Totem => [196, 132, 252],    // Hex Violet
            Self::Danger => [248, 113, 113],   // Coral Red
            Self::GoingHere => [56, 212, 244], // Waypoint Cyan
        }
    }
}

#[inline]
pub fn normalize_rotation_deg(deg: i32) -> i32 {
    match deg.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

/// Converts normalized canonical coordinates `(u, v)` in unrotated (`0°`) map image space
/// into normalized displayed coordinates after `image::imageops::rotate{90,180,270}` (clockwise).
#[inline]
pub fn canonical_to_rotated(u: f32, v: f32, rotation_deg: i32) -> (f32, f32) {
    let u = if u.is_finite() { u.clamp(0.0, 1.0) } else { 0.5 };
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
    match normalize_rotation_deg(rotation_deg) {
        90 => (1.0 - v, u),
        180 => (1.0 - u, 1.0 - v),
        270 => (v, 1.0 - u),
        _ => (u, v),
    }
}

/// Inverse of `canonical_to_rotated`: converts a click in displayed rotated map space `(u', v')`
/// back into canonical unrotated (`0°`) map image coordinates `[0.0, 1.0]`.
#[inline]
pub fn rotated_to_canonical(u_rot: f32, v_rot: f32, rotation_deg: i32) -> (f32, f32) {
    let u = if u_rot.is_finite() { u_rot.clamp(0.0, 1.0) } else { 0.5 };
    let v = if v_rot.is_finite() { v_rot.clamp(0.0, 1.0) } else { 0.5 };
    match normalize_rotation_deg(rotation_deg) {
        90 => (v, 1.0 - u),
        180 => (1.0 - u, 1.0 - v),
        270 => (1.0 - v, u),
        _ => (u, v),
    }
}

fn fnv1a_hash_str(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Deterministic, collision-free per-player color across all 4 party members.
/// Identical on every participant's PC regardless of join/message arrival order.
pub fn player_color_for_peer(peer_id: &str, roster_peer_ids: &[&str]) -> [u8; 3] {
    if peer_id.is_empty() || peer_id == LOCAL_PREVIEW_PEER_ID {
        return PLAYER_PIN_PALETTE[0];
    }
    let mut unique: Vec<&str> = Vec::with_capacity(roster_peer_ids.len() + 1);
    for &id in roster_peer_ids {
        if !id.is_empty() && !unique.contains(&id) {
            unique.push(id);
        }
    }
    if !unique.contains(&peer_id) {
        unique.push(peer_id);
    }
    unique.sort_unstable();

    let mut used = [false; 4];
    for id in unique {
        let preferred = (fnv1a_hash_str(id) as usize) % PLAYER_PIN_PALETTE.len();
        let slot = (0..PLAYER_PIN_PALETTE.len())
            .map(|off| (preferred + off) % PLAYER_PIN_PALETTE.len())
            .find(|&idx| !used[idx])
            .unwrap_or(preferred);
        used[slot] = true;
        if id == peer_id {
            return PLAYER_PIN_PALETTE[slot];
        }
    }
    PLAYER_PIN_PALETTE[(fnv1a_hash_str(peer_id) as usize) % PLAYER_PIN_PALETTE.len()]
}

#[derive(Debug, Clone)]
pub struct MapPin {
    pub id: String,
    pub peer_id: String,
    pub nick: String,
    pub kind: SwfMapPinKind,
    pub x: f32,
    pub y: f32,
    pub created_at: Instant,
    /// `0` (`PERMANENT_MAP_PIN_TTL_SEC`) = stays until manually cleared or match/map change;
    /// otherwise `MIN_MAP_PIN_TTL_SEC..=MAX_MAP_PIN_TTL_SEC`.
    pub ttl_sec: u16,
    pub expires_at: Option<Instant>,
    pub is_local: bool,
    pub color_rgb: [u8; 3],
    pub session_id: u64,
    pub match_gen: u64,
    pub map_id: String,
    pub diagram_key: String,
}

impl MapPin {
    #[inline]
    pub fn is_permanent(&self) -> bool {
        self.expires_at.is_none() || is_permanent_pin_ttl(self.ttl_sec)
    }

    #[inline]
    pub fn is_expired(&self, now: Instant) -> bool {
        self.expires_at.is_some_and(|exp| now >= exp)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActivePinView {
    pub id: String,
    pub peer_id: String,
    pub nick: String,
    pub kind: SwfMapPinKind,
    pub x: f32,
    pub y: f32,
    pub is_local: bool,
    pub is_permanent: bool,
    pub color_rgb: [u8; 3],
    pub remaining_frac: f32,
    pub fade_alpha: f32,
}

#[derive(Default)]
pub struct MapPinStore {
    pins: Vec<MapPin>,
}

impl MapPinStore {
    pub fn new() -> Self {
        Self { pins: Vec::new() }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_local_pin(
        &mut self,
        peer_id: &str,
        nick: &str,
        kind: SwfMapPinKind,
        x: f32,
        y: f32,
        ttl_sec: u16,
        session_id: u64,
        match_gen: u64,
        map_id: &str,
        diagram_key: &str,
        now: Instant,
        roster_peer_ids: &[&str],
    ) -> (MapPin, SwfMapPinWire) {
        let owner = if peer_id.trim().is_empty() {
            LOCAL_PREVIEW_PEER_ID.to_string()
        } else {
            peer_id.trim().to_string()
        };
        let clean_nick = sanitize_nick(nick);
        let cx = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.5 };
        let cy = if y.is_finite() { y.clamp(0.0, 1.0) } else { 0.5 };
        let (clamped_ttl, expires_at) = if is_permanent_pin_ttl(ttl_sec) {
            (PERMANENT_MAP_PIN_TTL_SEC, None)
        } else {
            let t = ttl_sec.clamp(MIN_MAP_PIN_TTL_SEC, MAX_MAP_PIN_TTL_SEC);
            (t, Some(now + Duration::from_secs(u64::from(t))))
        };
        let clean_map_id: String = map_id
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect::<String>()
            .to_lowercase();
        let clean_diagram: String = diagram_key
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(260)
            .collect::<String>()
            .to_lowercase();
        let seq = LOCAL_PIN_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("{}-{seq:x}", &owner[..owner.len().min(12)]);
        let color_rgb = player_color_for_peer(&owner, roster_peer_ids);

        self.prune_expired(now);
        self.enforce_peer_cap(&owner);
        self.enforce_total_cap();

        let pin = MapPin {
            id: id.clone(),
            peer_id: owner.clone(),
            nick: clean_nick.clone(),
            kind,
            x: cx,
            y: cy,
            created_at: now,
            ttl_sec: clamped_ttl,
            expires_at,
            is_local: true,
            color_rgb,
            session_id,
            match_gen,
            map_id: clean_map_id.clone(),
            diagram_key: clean_diagram.clone(),
        };
        self.pins.push(pin.clone());

        let wire = SwfMapPinWire {
            id,
            peer_id: owner,
            nick: clean_nick,
            kind,
            x: cx,
            y: cy,
            ttl_sec: clamped_ttl,
            age_ms: 0,
            sent_ms: now_epoch_ms(),
            match_gen,
            map_id: clean_map_id,
            diagram_key: clean_diagram,
            auth_sig: String::new(),
        };
        (pin, wire)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_remote_pin(
        &mut self,
        mut wire: SwfMapPinWire,
        from_peer_id: &str,
        from_nick: &str,
        session_id: u64,
        now: Instant,
        roster_peer_ids: &[&str],
    ) -> bool {
        if !super::codec::sanitize_map_pin(&mut wire) {
            return false;
        }
        let owner = if !from_peer_id.trim().is_empty() {
            from_peer_id.trim().to_string()
        } else if !wire.peer_id.trim().is_empty() {
            wire.peer_id.trim().to_string()
        } else {
            return false;
        };
        let age = Duration::from_millis(u64::from(wire.age_ms));
        let (pin_ttl_sec, expires_at) = if is_permanent_pin_ttl(wire.ttl_sec) {
            (PERMANENT_MAP_PIN_TTL_SEC, None)
        } else {
            let t = wire.ttl_sec.clamp(MIN_MAP_PIN_TTL_SEC, MAX_MAP_PIN_TTL_SEC);
            let pin_ttl = Duration::from_secs(u64::from(t));
            if age >= pin_ttl {
                return false;
            }
            (t, Some(now + pin_ttl.saturating_sub(age)))
        };
        let created_at = now.checked_sub(age).unwrap_or(now);
        let nick = if !from_nick.trim().is_empty() && from_nick != "SWF" {
            sanitize_nick(from_nick)
        } else if !wire.nick.trim().is_empty() {
            sanitize_nick(&wire.nick)
        } else {
            "SWF".to_string()
        };
        let color_rgb = player_color_for_peer(&owner, roster_peer_ids);

        if let Some(existing) = self
            .pins
            .iter_mut()
            .find(|p| p.id == wire.id && p.peer_id == owner)
        {
            existing.kind = wire.kind;
            existing.x = wire.x;
            existing.y = wire.y;
            existing.nick = nick;
            existing.color_rgb = color_rgb;
            existing.created_at = created_at;
            existing.ttl_sec = pin_ttl_sec;
            existing.expires_at = expires_at;
            existing.session_id = session_id;
            existing.match_gen = wire.match_gen;
            existing.map_id = wire.map_id;
            existing.diagram_key = wire.diagram_key;
            return true;
        }

        self.prune_expired(now);
        self.enforce_peer_cap(&owner);
        self.enforce_total_cap();
        self.pins.push(MapPin {
            id: wire.id,
            peer_id: owner,
            nick,
            kind: wire.kind,
            x: wire.x,
            y: wire.y,
            created_at,
            ttl_sec: pin_ttl_sec,
            expires_at,
            is_local: false,
            color_rgb,
            session_id,
            match_gen: wire.match_gen,
            map_id: wire.map_id,
            diagram_key: wire.diagram_key,
        });
        true
    }

    /// Removes a remote peer's pin (strictly verifying owner) or all pins of that owner when `pin_id` is empty.
    pub fn remove_remote_pin(&mut self, owner_peer_id: &str, pin_id: &str) -> bool {
        if owner_peer_id.trim().is_empty() {
            return false;
        }
        let before = self.pins.len();
        if pin_id.trim().is_empty() {
            self.pins.retain(|p| p.peer_id != owner_peer_id);
        } else {
            self.pins
                .retain(|p| !(p.peer_id == owner_peer_id && p.id == pin_id));
        }
        self.pins.len() != before
    }

    /// Authoritative snapshot reconciliation: removes every remote pin not listed in `keep`
    /// (`(peer_id, pin_id)` pairs), including pruning all remote pins when `keep` is empty.
    pub fn retain_remote_pins(&mut self, keep: &[(String, String)]) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| {
            p.is_local
                || keep
                    .iter()
                    .any(|(pid, id)| pid == &p.peer_id && id == &p.id)
        });
        self.pins.len() != before
    }

    /// Keeps only pins originating from `session_id` so markers can never leak across rooms.
    pub fn retain_session(&mut self, session_id: u64) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| p.session_id == session_id);
        self.pins.len() != before
    }

    /// Drops any pins whose originating `map_id` is incompatible with `target_map_id`.
    /// Returns `(removed_any, removed_local)`.
    pub fn retain_compatible_map(&mut self, target_map_id: &str) -> (bool, bool) {
        let target = target_map_id.trim();
        if target.is_empty() {
            return (false, false);
        }
        let mut removed_any = false;
        let mut removed_local = false;
        self.pins.retain(|p| {
            let keep = p.map_id.is_empty()
                || super::codec::pin_map_ids_compatible(&p.map_id, target);
            if !keep {
                removed_any = true;
                if p.is_local {
                    removed_local = true;
                }
            }
            keep
        });
        (removed_any, removed_local)
    }

    /// Removes a single local pin by `id`, returning its `id` when found & removed.
    pub fn remove_local_pin(&mut self, pin_id: &str) -> Option<String> {
        let pos = self
            .pins
            .iter()
            .position(|p| p.is_local && p.id == pin_id)?;
        Some(self.pins.remove(pos).id)
    }

    pub fn clear_local_pins(&mut self) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| !p.is_local);
        self.pins.len() != before
    }

    pub fn remove_peer(&mut self, peer_id: &str) -> bool {
        if peer_id.is_empty() {
            return false;
        }
        let before = self.pins.len();
        self.pins.retain(|p| p.peer_id != peer_id);
        self.pins.len() != before
    }

    pub fn clear_remote(&mut self) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| p.is_local);
        self.pins.len() != before
    }

    pub fn clear_all(&mut self) -> bool {
        let had = !self.pins.is_empty();
        self.pins.clear();
        had
    }

    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| !p.is_expired(now));
        self.pins.len() != before
    }

    /// Recomputes deterministic roster colors without ever reassigning a pin's originating `peer_id`.
    pub fn recompute_colors(&mut self, roster_peer_ids: &[&str]) -> bool {
        let mut changed = false;
        for p in &mut self.pins {
            let next = player_color_for_peer(&p.peer_id, roster_peer_ids);
            if p.color_rgb != next {
                p.color_rgb = next;
                changed = true;
            }
        }
        changed
    }

    /// Exports only active local pins strictly belonging to `(expected_session_id, local_peer_id)`,
    /// preserving each pin's originating `ttl_sec`, `match_gen`, `map_id`, and `diagram_key`.
    pub fn export_local_pins(
        &self,
        local_peer_id: &str,
        expected_session_id: u64,
        now: Instant,
    ) -> Vec<SwfMapPinWire> {
        if expected_session_id == 0
            || local_peer_id.trim().is_empty()
            || local_peer_id == LOCAL_PREVIEW_PEER_ID
        {
            return Vec::new();
        }
        self.pins
            .iter()
            .filter(|p| {
                p.is_local
                    && p.session_id == expected_session_id
                    && p.peer_id == local_peer_id
                    && p.peer_id != LOCAL_PREVIEW_PEER_ID
                    && !p.is_expired(now)
            })
            .map(|p| SwfMapPinWire {
                id: p.id.clone(),
                peer_id: p.peer_id.clone(),
                nick: p.nick.clone(),
                kind: p.kind,
                x: p.x,
                y: p.y,
                ttl_sec: if p.is_permanent() {
                    PERMANENT_MAP_PIN_TTL_SEC
                } else {
                    p.ttl_sec.clamp(MIN_MAP_PIN_TTL_SEC, MAX_MAP_PIN_TTL_SEC)
                },
                age_ms: now
                    .saturating_duration_since(p.created_at)
                    .as_millis()
                    .min(u32::MAX as u128) as u32,
                sent_ms: now_epoch_ms(),
                match_gen: p.match_gen,
                map_id: p.map_id.clone(),
                diagram_key: p.diagram_key.clone(),
                auth_sig: String::new(),
            })
            .collect()
    }

    fn pin_to_view(p: &MapPin, now: Instant) -> Option<ActivePinView> {
        if p.is_expired(now) {
            return None;
        }
        let is_permanent = p.is_permanent();
        let (remaining_frac, fade_alpha) = match p.expires_at {
            None => (1.0_f32, 1.0_f32),
            Some(exp) => {
                let ttl_secs = f32::from(p.ttl_sec.max(1));
                let rem_secs = exp.saturating_duration_since(now).as_secs_f32();
                let rem = (rem_secs / ttl_secs).clamp(0.0, 1.0);
                let fade = if rem_secs < PIN_FADE_OUT_SECS {
                    (rem_secs / PIN_FADE_OUT_SECS).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (rem, fade)
            }
        };
        Some(ActivePinView {
            id: p.id.clone(),
            peer_id: p.peer_id.clone(),
            nick: p.nick.clone(),
            kind: p.kind,
            x: p.x,
            y: p.y,
            is_local: p.is_local,
            is_permanent,
            color_rgb: p.color_rgb,
            remaining_frac,
            fade_alpha,
        })
    }

    pub fn active_pins(&self, now: Instant) -> Vec<ActivePinView> {
        self.pins
            .iter()
            .filter_map(|p| Self::pin_to_view(p, now))
            .collect()
    }

    /// Returns `(compatible_pins, incompatible_count)` against `local_diagram_key`.
    /// Applies uniformly to BOTH local and remote pins so switching floors (`Upper` -> `Lower`)
    /// or switching map creators never misplots pins onto an incompatible diagram layout while
    /// preserving them when switching back to the original floor/creator.
    pub fn active_pins_for_diagram(
        &self,
        now: Instant,
        local_diagram_key: &str,
    ) -> (Vec<ActivePinView>, usize) {
        let mut views = Vec::new();
        let mut incompatible = 0usize;
        for p in &self.pins {
            let Some(view) = Self::pin_to_view(p, now) else {
                continue;
            };
            if diagram_keys_compatible(local_diagram_key, &p.diagram_key) {
                views.push(view);
            } else {
                incompatible += 1;
            }
        }
        (views, incompatible)
    }

    pub fn has_expired_entries(&self, now: Instant) -> bool {
        self.pins.iter().any(|p| p.is_expired(now))
    }

    pub fn active_count(&self, now: Instant) -> usize {
        self.pins.iter().filter(|p| !p.is_expired(now)).count()
    }

    pub fn own_active_count(&self, now: Instant) -> usize {
        self.pins
            .iter()
            .filter(|p| p.is_local && !p.is_expired(now))
            .count()
    }

    /// Quantized render signature for caching mini-overlay / tactical pixmaps:
    /// returns `0` when empty (zero redraws), stays completely static when only permanent pins
    /// exist (zero 4 Hz redraws), and advances timed pins on ONE shared global 250ms cadence.
    pub fn render_signature(&self, now: Instant, local_diagram_key: &str) -> u64 {
        let mut compat_count = 0u64;
        let mut incompat_count = 0u64;
        let mut own_total_count = 0u64;
        let mut has_timed_pin = false;
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for p in &self.pins {
            if p.is_expired(now) {
                continue;
            }
            if p.is_local {
                own_total_count += 1;
            }
            if !diagram_keys_compatible(local_diagram_key, &p.diagram_key) {
                incompat_count += 1;
                continue;
            }
            compat_count += 1;
            if !p.is_permanent() {
                has_timed_pin = true;
            }
            mix(p.kind.index() as u64);
            mix((p.x * 10_000.0).round() as u64);
            mix((p.y * 10_000.0).round() as u64);
            mix(u64::from(p.is_local));
            mix(u64::from(p.ttl_sec));
            mix(u64::from(p.color_rgb[0])
                | (u64::from(p.color_rgb[1]) << 8)
                | (u64::from(p.color_rgb[2]) << 16));
            for &b in p.nick.as_bytes() {
                mix(u64::from(b));
            }
            for &b in p.id.as_bytes() {
                mix(u64::from(b));
            }
        }
        if compat_count == 0 && incompat_count == 0 {
            0
        } else {
            mix(compat_count);
            mix(incompat_count);
            mix(own_total_count);
            if has_timed_pin {
                mix(global_pin_tick_bucket(now) as u64);
            }
            h.max(1)
        }
    }

    fn enforce_peer_cap(&mut self, owner: &str) {
        while self.pins.iter().filter(|p| p.peer_id == owner).count() >= MAX_PINS_PER_PEER {
            if let Some(pos) = self.pins.iter().position(|p| p.peer_id == owner) {
                self.pins.remove(pos);
            } else {
                break;
            }
        }
    }

    fn enforce_total_cap(&mut self) {
        while self.pins.len() >= MAX_PINS_TOTAL {
            self.pins.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn rotation_transforms_match_imageops_rotate_on_asymmetric_image() {
        let w = 200u32;
        let h = 100u32;
        let mut base = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
        // Pick an asymmetric interior point (x=37, y=19) so 0/90/180/270 all map uniquely!
        let px = 37u32;
        let py = 19u32;
        base.put_pixel(px, py, Rgba([255, 0, 0, 255]));
        let u = (px as f32 + 0.5) / w as f32;
        let v = (py as f32 + 0.5) / h as f32;

        for rot in [0, 90, 180, 270] {
            let rotated = match rot {
                90 => image::imageops::rotate90(&base),
                180 => image::imageops::rotate180(&base),
                270 => image::imageops::rotate270(&base),
                _ => base.clone(),
            };
            let (ru, rv) = canonical_to_rotated(u, v, rot);
            let rx = (ru * rotated.width() as f32).floor() as u32;
            let ry = (rv * rotated.height() as f32).floor() as u32;
            assert_eq!(
                rotated.get_pixel(rx, ry).0,
                [255, 0, 0, 255],
                "canonical_to_rotated failed for rotation {rot}° at ({rx},{ry})"
            );
            let (cu, cv) = rotated_to_canonical(ru, rv, rot);
            assert!((cu - u).abs() < 1e-5, "inverse u mismatch for {rot}°");
            assert!((cv - v).abs() < 1e-5, "inverse v mismatch for {rot}°");
        }
    }

    #[test]
    fn player_colors_are_deterministic_order_independent_and_collision_free() {
        let r1 = ["peer_a", "peer_b", "peer_c", "peer_d"];
        let r2 = ["peer_d", "peer_b", "peer_a", "peer_c"];
        let c1: Vec<[u8; 3]> = r1.iter().map(|id| player_color_for_peer(id, &r1)).collect();
        let c2: Vec<[u8; 3]> = r1.iter().map(|id| player_color_for_peer(id, &r2)).collect();
        assert_eq!(c1, c2, "colors must be identical regardless of roster order");
        for i in 0..c1.len() {
            for j in (i + 1)..c1.len() {
                assert_ne!(c1[i], c1[j], "4 party members must all receive unique colors");
            }
        }
    }

    #[test]
    fn pin_store_lifecycle_expiration_ownership_and_caps() {
        let mut store = MapPinStore::new();
        let t0 = Instant::now();
        let roster = ["p1", "p2"];

        let (p1, wire1) = store.add_local_pin(
            "p1",
            "Alice",
            SwfMapPinKind::Killer,
            0.25,
            0.75,
            15,
            10,
            1,
            "macmillan estate|coal tower",
            "maps/hens333/coal.webp",
            t0,
            &roster,
        );
        assert!(p1.is_local);
        assert_eq!(store.active_count(t0), 1);
        assert_eq!(store.own_active_count(t0), 1);
        assert_ne!(store.render_signature(t0, "maps/hens333/coal.webp"), 0);

        // Remote pin from p2 with its OWN 5s TTL (receiver setting does not extend it!)
        let mut wire2 = wire1.clone();
        wire2.id = "p2-1".into();
        wire2.peer_id = "p2".into();
        wire2.kind = SwfMapPinKind::ThreeGen;
        wire2.ttl_sec = 5;
        assert!(store.apply_remote_pin(wire2, "p2", "Bob", 10, t0, &roster));
        assert_eq!(store.active_count(t0), 2);
        assert_eq!(store.own_active_count(t0), 1);

        // p2 cannot delete p1's pin, nor can remove_local_pin delete p2's pin
        assert!(!store.remove_remote_pin("p2", &p1.id));
        assert!(store.remove_local_pin("p2-1").is_none());
        assert_eq!(store.active_count(t0), 2);

        // Sender's 5s pin expires at +6s while Alice's 15s pin stays alive!
        assert_eq!(store.active_count(t0 + Duration::from_secs(6)), 1);
        assert_eq!(store.own_active_count(t0 + Duration::from_secs(6)), 1);

        // Local player deletes own pin
        assert_eq!(store.remove_local_pin(&p1.id).as_deref(), Some(p1.id.as_str()));
        assert_eq!(store.active_count(t0), 1);

        // Remote 5s pin expires cleanly after 5s
        assert_eq!(store.active_count(t0 + Duration::from_secs(6)), 0);
        assert_eq!(store.render_signature(t0 + Duration::from_secs(6), "maps/hens333/coal.webp"), 0);
        assert!(store.prune_expired(t0 + Duration::from_secs(6)));

        // Per-peer cap keeps latest MAX_PINS_PER_PEER pins
        for i in 0..(MAX_PINS_PER_PEER + 3) {
            store.add_local_pin(
                "p1",
                "Alice",
                SwfMapPinKind::Pallet,
                (i as f32) * 0.05,
                0.5,
                15,
                10,
                1,
                "macmillan estate|coal tower",
                "maps/hens333/coal.webp",
                t0,
                &roster,
            );
        }
        assert_eq!(store.own_active_count(t0), MAX_PINS_PER_PEER);
    }

    #[test]
    fn remote_pin_rejects_expired_snapshot_age_and_nan_coords() {
        let mut store = MapPinStore::new();
        let now = Instant::now();
        let roster = ["p2"];
        let expired = SwfMapPinWire {
            id: "old-1".into(),
            peer_id: "p2".into(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.5,
            y: 0.5,
            ttl_sec: 10,
            age_ms: 10_500,
            sent_ms: 0,
            match_gen: 0,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        };
        assert!(!store.apply_remote_pin(expired, "p2", "Bob", 1, now, &roster));

        let nan_pin = SwfMapPinWire {
            id: "nan-1".into(),
            peer_id: "p2".into(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Danger,
            x: f32::NAN,
            y: 0.5,
            ttl_sec: 10,
            age_ms: 0,
            sent_ms: 0,
            match_gen: 0,
            map_id: String::new(),
            diagram_key: String::new(),
            auth_sig: String::new(),
        };
        assert!(!store.apply_remote_pin(nan_pin, "p2", "Bob", 1, now, &roster));
    }

    #[test]
    fn session_isolation_blocks_room_and_preview_leaks_and_preserves_sender_ttl() {
        let mut store = MapPinStore::new();
        let now = Instant::now();
        // Place a Room 1 pin under session 1
        store.add_local_pin(
            "room1_me",
            "Alice",
            SwfMapPinKind::Killer,
            0.4,
            0.4,
            25,
            1,
            2,
            "macmillan estate|coal tower",
            "maps/hens333/coal.webp",
            now,
            &["room1_me", "room1_other"],
        );
        // Joining Room 2 (session 2, peer_id "room2_me"): recompute_colors NEVER rebinds peer_id,
        // and export_local_pins for session 2 MUST NOT export Room 1 pins!
        let room2_roster = ["room2_a", "room2_b", "room2_c", "room2_me"];
        let _ = store.recompute_colors(&room2_roster);
        assert!(
            store.export_local_pins("room2_me", 2, now).is_empty(),
            "Room 1 pin must NEVER be exported for Room 2"
        );
        // Retain session 2 clears Room 1 pins cleanly
        assert!(store.retain_session(2));
        assert_eq!(store.active_count(now), 0);

        // Preview pin (session 0 / LOCAL_PREVIEW_PEER_ID) is NEVER exported
        store.add_local_pin(
            LOCAL_PREVIEW_PEER_ID,
            "Alice",
            SwfMapPinKind::Generator,
            0.5,
            0.5,
            15,
            0,
            0,
            "",
            "",
            now,
            &[],
        );
        assert!(store.export_local_pins(LOCAL_PREVIEW_PEER_ID, 0, now).is_empty());
        assert!(store.export_local_pins("room2_me", 2, now).is_empty());
    }

    #[test]
    fn staggered_pins_share_single_global_cadence_and_filter_incompatible_diagrams() {
        let mut store = MapPinStore::new();
        let t0 = Instant::now();
        // Place 6 staggered pins 40ms apart (worst case for independent per-pin buckets -> 24 Hz before fix!)
        for i in 0..6 {
            store.add_local_pin(
                "p1",
                "Alice",
                SwfMapPinKind::Generator,
                0.1 + i as f32 * 0.1,
                0.5,
                30,
                7,
                1,
                "gideon meat plant|the game",
                "maps/hens333/the_game.webp",
                t0 + Duration::from_millis(i as u64 * 40),
                &["p1", "p2"],
            );
        }
        // Sample every 10ms for 1 second after all 6 pins are active -> MUST change <= 5 times (4 Hz), NOT 24!
        let sample_start = t0 + Duration::from_millis(300);
        let mut prev_sig = store.render_signature(sample_start, "maps/hens333/the_game.webp");
        let mut changes = 0usize;
        for step in 1..=100 {
            let sig = store.render_signature(
                sample_start + Duration::from_millis(step * 10),
                "maps/hens333/the_game.webp",
            );
            if sig != prev_sig {
                changes += 1;
                prev_sig = sig;
            }
        }
        assert!(
            changes <= 5,
            "6 staggered pins must share ONE 250ms cadence (<=5 changes/sec), observed {changes}"
        );

        // Remote pin from an incompatible floor diagram (KaiserAleex Upper vs Hens333 combined)
        let upper_pin = SwfMapPinWire {
            id: "p2-upper".into(),
            peer_id: "p2".into(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.5,
            y: 0.5,
            ttl_sec: 30,
            age_ms: 0,
            sent_ms: 1000,
            match_gen: 1,
            map_id: "gideon meat plant|the game".into(),
            diagram_key: "maps/kaiseraleex/the_game_upper.webp".into(),
            auth_sig: String::new(),
        };
        assert!(store.apply_remote_pin(upper_pin, "p2", "Bob", 7, sample_start, &["p1", "p2"]));
        let (compat, incompat) =
            store.active_pins_for_diagram(sample_start, "maps/hens333/the_game.webp");
        assert_eq!(compat.len(), 6, "incompatible diagram pin must NOT be plotted");
        assert_eq!(incompat, 1, "must report 1 incompatible diagram pin");

        // Switching to KaiserAleex upper diagram reveals Bob's pin cleanly AND hides Alice's 6
        // Hens333 combined-diagram local pins (instead of misplotting them onto the wrong layout)!
        let (compat2, incompat2) =
            store.active_pins_for_diagram(sample_start, "maps/kaiseraleex/the_game_upper.webp");
        assert_eq!(compat2.len(), 1);
        assert_eq!(compat2[0].id, "p2-upper");
        assert_eq!(incompat2, 6);
        assert_eq!(store.own_active_count(sample_start), 6);

        // Switching back to Hens333 combined diagram restores Alice's 6 local pins intact!
        let (compat3, incompat3) =
            store.active_pins_for_diagram(sample_start, "maps/hens333/the_game.webp");
        assert_eq!(compat3.len(), 6);
        assert_eq!(incompat3, 1);
    }

    #[test]
    fn permanent_pins_never_expire_have_static_signature_and_clear_only_explicitly() {
        let mut store = MapPinStore::new();
        let t0 = Instant::now();
        let roster = ["p1", "p2"];

        let (local_perm, wire_perm) = store.add_local_pin(
            "p1",
            "Alice",
            SwfMapPinKind::Totem,
            0.35,
            0.65,
            PERMANENT_MAP_PIN_TTL_SEC,
            42,
            3,
            "macmillan estate|coal tower",
            "maps/hens333/coal.webp",
            t0,
            &roster,
        );
        assert!(local_perm.is_permanent());
        assert_eq!(wire_perm.ttl_sec, PERMANENT_MAP_PIN_TTL_SEC);

        // Remote permanent pin already aged 5 minutes (> 120s max temporary TTL) MUST be accepted!
        let remote_perm = SwfMapPinWire {
            id: "p2-perm".into(),
            peer_id: "p2".into(),
            nick: "Bob".into(),
            kind: SwfMapPinKind::ThreeGen,
            x: 0.7,
            y: 0.25,
            ttl_sec: PERMANENT_MAP_PIN_TTL_SEC,
            age_ms: 300_000,
            sent_ms: 1234,
            match_gen: 3,
            map_id: "macmillan estate|coal tower".into(),
            diagram_key: "maps/hens333/coal.webp".into(),
            auth_sig: String::new(),
        };
        assert!(store.apply_remote_pin(remote_perm, "p2", "Bob", 42, t0, &roster));

        // 1 hour later: neither permanent pin has expired, both stay full alpha/ring, and
        // render_signature stays completely static (0 idle redraws when no timed pin exists)!
        let t_later = t0 + Duration::from_secs(3600);
        assert!(!store.has_expired_entries(t_later));
        assert!(!store.prune_expired(t_later));
        assert_eq!(store.active_count(t_later), 2);
        assert_eq!(store.own_active_count(t_later), 1);

        let views = store.active_pins(t_later);
        assert!(views.iter().all(|v| v.is_permanent && (v.remaining_frac - 1.0).abs() < 1e-6 && (v.fade_alpha - 1.0).abs() < 1e-6));

        let sig_a = store.render_signature(t0, "maps/hens333/coal.webp");
        let sig_b = store.render_signature(t0 + Duration::from_secs(5), "maps/hens333/coal.webp");
        let sig_c = store.render_signature(t_later, "maps/hens333/coal.webp");
        assert_ne!(sig_a, 0);
        assert_eq!(sig_a, sig_b, "permanent-only store must not tick render_signature");
        assert_eq!(sig_a, sig_c);

        // Export preserves ttl_sec == 0 (never clamped up to 5!)
        let exported = store.export_local_pins("p1", 42, t_later);
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0].ttl_sec, PERMANENT_MAP_PIN_TTL_SEC);

        // Clearing own pins removes ONLY local permanent pin, preserving teammate's permanent pin!
        assert!(store.clear_local_pins());
        assert_eq!(store.own_active_count(t_later), 0);
        assert_eq!(store.active_count(t_later), 1);
        assert_eq!(store.active_pins(t_later)[0].id, "p2-perm");

        // Expired temporary pins must be pruned BEFORE peer-cap eviction so adding a new pin
        // never evicts a live permanent pin!
        let mut cap_store = MapPinStore::new();
        let (perm_keep, _) = cap_store.add_local_pin(
            "p1",
            "Alice",
            SwfMapPinKind::Totem,
            0.2,
            0.2,
            PERMANENT_MAP_PIN_TTL_SEC,
            1,
            1,
            "gideon meat plant|the game",
            "maps/kaiseraleex/gideon/upper.webp",
            t0,
            &roster,
        );
        for i in 0..(MAX_PINS_PER_PEER - 1) {
            cap_store.add_local_pin(
                "p1",
                "Alice",
                SwfMapPinKind::Killer,
                0.3 + i as f32 * 0.05,
                0.5,
                5,
                1,
                1,
                "gideon meat plant|the game",
                "maps/kaiseraleex/gideon/upper.webp",
                t0,
                &roster,
            );
        }
        // At t0 + 10s, the 5 temporary pins are expired while `perm_keep` is still alive.
        let t_after_exp = t0 + Duration::from_secs(10);
        cap_store.add_local_pin(
            "p1",
            "Alice",
            SwfMapPinKind::Pallet,
            0.8,
            0.8,
            PERMANENT_MAP_PIN_TTL_SEC,
            1,
            1,
            "gideon meat plant|the game",
            "maps/kaiseraleex/gideon/upper.webp",
            t_after_exp,
            &roster,
        );
        let kept_ids: Vec<String> = cap_store
            .active_pins(t_after_exp)
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(kept_ids.len(), 2);
        assert!(
            kept_ids.contains(&perm_keep.id),
            "expired temporary pins must be pruned before enforcing peer cap so permanent pin survives"
        );
    }
}
