use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const SWF_PROTOCOL_VERSION: u8 = 1;
pub const SWF_DEFAULT_PORT: u16 = 37420;
pub const MAX_SWF_PEERS: usize = 4;
pub const MAX_WIRE_FRAME_BYTES: usize = 96 * 1024;

const ROOM_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_entropy_u64() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let seq = ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let mut x = nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (pid << 17);
    // SplitMix64 avalanche
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    if len == 0 {
        return out;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        // SAFETY: `out` is a valid writable byte slice and BCRYPT_USE_SYSTEM_PREFERRED_RNG
        // uses the OS CSPRNG without requiring an open algorithm provider handle.
        if unsafe { BCryptGenRandom(None, &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG).is_ok() } {
            return out;
        }
    }
    let mut off = 0usize;
    while off < len {
        let chunk = next_entropy_u64().to_le_bytes();
        let take = (len - off).min(chunk.len());
        out[off..off + take].copy_from_slice(&chunk[..take]);
        off += take;
    }
    out
}

pub fn generate_room_code() -> String {
    let rnd = random_bytes(6);
    let mut code = String::with_capacity(6);
    for b in rnd {
        // ROOM_ALPHABET has length 32 (power of 2) => zero modulo bias.
        code.push(ROOM_ALPHABET[(b & 31) as usize] as char);
    }
    code
}

pub fn generate_peer_id() -> String {
    let rnd = random_bytes(4);
    format!(
        "{:08x}",
        u32::from_le_bytes([rnd[0], rnd[1], rnd[2], rnd[3]])
    )
}

/// Resolves all DNS addresses for `host:port`, trying up to 2 IPv4 addresses then 2 IPv6
/// within a strict overall `timeout` deadline so blackholed multi-IP hosts fail over promptly!
pub(super) fn connect_tcp_any(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let raw: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    if raw.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("no addresses resolved for {host}:{port}"),
        ));
    }
    let mut addrs: Vec<SocketAddr> = Vec::with_capacity(4);
    for a in raw.iter().filter(|a| a.is_ipv4()).take(2) {
        addrs.push(*a);
    }
    for a in raw.iter().filter(|a| a.is_ipv6()).take(2) {
        addrs.push(*a);
    }
    let deadline = Instant::now() + timeout;
    let total = addrs.len() as u32;
    let per_try = if total > 1 {
        (timeout / total).max(Duration::from_millis(900))
    } else {
        timeout
    };
    let mut last_err = None;
    for addr in addrs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&addr, per_try.min(remaining)) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::TimedOut, "tcp connect timed out")
    }))
}

pub fn default_swf_nick() -> String {
    let env_name = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    sanitize_nick(&env_name)
}

pub fn sanitize_nick(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(24)
        .collect();
    if cleaned.is_empty() {
        "Survivor".to_string()
    } else {
        cleaned
    }
}

pub fn sanitize_room_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_uppercase();
    // Preserve optional single-letter backup broker prefix like "H-K7M9P2".
    if let Some((prefix, rest)) = trimmed.split_once('-') {
        if prefix.len() == 1 && matches!(prefix, "H" | "E") {
            let body: String = rest
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            if (4..=12).contains(&body.len()) {
                return Some(format!("{prefix}-{body}"));
            }
        }
    }
    let code: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if (4..=12).contains(&code.len()) {
        Some(code)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteTarget {
    RelayCode(String),
    Direct {
        host: String,
        port: u16,
        code: String,
    },
}

pub fn format_direct_invite(host: &str, port: u16, code: &str) -> String {
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if port == SWF_DEFAULT_PORT {
        format!("dbdswf://{host_part}/{code}")
    } else {
        format!("dbdswf://{host_part}:{port}/{code}")
    }
}

/// Parses either a 6-char Relay room code (`K7M9P2`, `k7m-9p2`, `dbdswf://relay/K7M9P2`)
/// or a Direct invite (`dbdswf://26.10.20.30:37420/K7M9P2`, `26.10.20.30/K7M9P2`, `26.10.20.30:37420 K7M9P2`).
pub fn parse_invite(input: &str) -> Result<InviteTarget, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Введите код комнаты или приглашение".into());
    }

    let stripped = trimmed
        .strip_prefix("dbdswf://")
        .or_else(|| trimmed.strip_prefix("DBDSWF://"));

    if let Some(rest) = stripped {
        if let Some(relay_rest) = rest
            .strip_prefix("relay/")
            .or_else(|| rest.strip_prefix("RELAY/"))
        {
            let code = sanitize_room_code(relay_rest)
                .ok_or_else(|| "Некорректный код комнаты Relay".to_string())?;
            return Ok(InviteTarget::RelayCode(code));
        }
        return parse_direct_endpoint(rest);
    }

    // If the string contains a slash, colon, dot, or whitespace separating host + code, parse as Direct.
    let looks_direct = trimmed.contains('/')
        || trimmed.contains(':')
        || trimmed.contains('.')
        || trimmed.contains(' ');
    if looks_direct {
        // Also tolerate dash-grouped Relay codes like "K7M-9P2" (no dots/slashes/colons/spaces).
        return parse_direct_endpoint(trimmed);
    }

    let code = sanitize_room_code(trimmed)
        .ok_or_else(|| "Код комнаты должен содержать 4–12 латинских букв/цифр".to_string())?;
    Ok(InviteTarget::RelayCode(code))
}

fn parse_direct_endpoint(raw: &str) -> Result<InviteTarget, String> {
    let raw = raw.trim().trim_end_matches('/');
    let (addr_part, code_part) = if let Some((a, c)) = raw.rsplit_once('/') {
        (a.trim(), c.trim())
    } else if let Some((a, c)) = raw.split_once(char::is_whitespace) {
        (a.trim(), c.trim())
    } else {
        return Err("Укажите приглашение вида dbdswf://IP:ПОРТ/КОД или код комнаты".into());
    };

    let code = sanitize_room_code(code_part)
        .ok_or_else(|| "Некорректный код комнаты в приглашении".to_string())?;

    let (host, port) = if let Some(rest) = addr_part.strip_prefix('[') {
        let (h, tail) = rest
            .split_once(']')
            .ok_or_else(|| "Некорректный IPv6 адрес в приглашении".to_string())?;
        let port = if let Some(p_str) = tail.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| "Некорректный порт в приглашении".to_string())?
        } else if tail.is_empty() {
            SWF_DEFAULT_PORT
        } else {
            return Err("Некорректный формат адреса в приглашении".into());
        };
        (h.to_string(), port)
    } else if let Some((h, p_str)) = addr_part.rsplit_once(':') {
        let port = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "Некорректный порт в приглашении".to_string())?;
        (h.trim().to_string(), port)
    } else {
        (addr_part.to_string(), SWF_DEFAULT_PORT)
    };

    if host.is_empty()
        || host.chars().any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        return Err("Некорректный хост/IP в приглашении".into());
    }
    Ok(InviteTarget::Direct { host, port, code })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalIpCandidate {
    pub label_ru: &'static str,
    pub label_en: &'static str,
    pub ip: String,
}

fn probe_route_ipv4(target: &str) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(target).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() && !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// Zero-packet OS routing-table probes for Radmin VPN (26.x), Tailscale (100.64.x),
/// ZeroTier / private VPN subnets, and primary LAN IPv4 (<1 ms, sends 0 packets).
pub fn detect_local_ips() -> Vec<LocalIpCandidate> {
    let mut out: Vec<LocalIpCandidate> = Vec::new();
    let mut push_unique = |label_ru: &'static str, label_en: &'static str, ip: Ipv4Addr| {
        let s = ip.to_string();
        if !out.iter().any(|c| c.ip == s) {
            out.push(LocalIpCandidate {
                label_ru,
                label_en,
                ip: s,
            });
        }
    };

    if let Some(ip) = probe_route_ipv4("26.0.0.1:1") {
        if ip.octets()[0] == 26 {
            push_unique("Radmin VPN", "Radmin VPN", ip);
        }
    }
    if let Some(ip) = probe_route_ipv4("100.64.0.1:1") {
        let o = ip.octets();
        if o[0] == 100 && (64..=127).contains(&o[1]) {
            push_unique("Tailscale", "Tailscale", ip);
        }
    }
    for probe in ["10.147.0.1:1", "192.168.191.1:1", "172.22.0.1:1"] {
        if let Some(ip) = probe_route_ipv4(probe) {
            if ip.is_private() {
                push_unique("VPN / LAN", "VPN / LAN", ip);
            }
        }
    }
    if let Some(ip) = probe_route_ipv4("1.1.1.1:1") {
        push_unique("Локальная сеть", "Local LAN", ip);
    }
    drop(push_unique);
    if out.is_empty() {
        out.push(LocalIpCandidate {
            label_ru: "Локальный ПК",
            label_en: "Localhost",
            ip: Ipv4Addr::LOCALHOST.to_string(),
        });
    }
    out
}

// ── Wire Protocol (shared identically between Direct TCP NDJSON & WebSocket Relay) ──

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwfMemberWire {
    pub peer_id: String,
    pub nick: String,
    #[serde(default)]
    pub is_host: bool,
    #[serde(default)]
    pub in_chase: bool,
    #[serde(default)]
    pub chase_elapsed_ms: u64,
    #[serde(default)]
    pub last_chase_sec: Option<f64>,
    #[serde(default = "default_true")]
    pub can_scan_map: bool,
    #[serde(default = "default_true")]
    pub can_scan_hex: bool,
    #[serde(default = "default_true")]
    pub in_match: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfMapWire {
    pub name_en: String,
    #[serde(default)]
    pub name_ru: String,
    #[serde(default)]
    pub realm: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub unavailable_name: Option<String>,
    #[serde(default)]
    pub sent_ms: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub from_intro: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub match_gen: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfHexWire {
    pub active: bool,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub sent_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub match_gen: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfPerkRowWire {
    #[serde(default)]
    pub portrait_q: Option<String>,
    #[serde(default)]
    pub perk_ids: [Option<String>; 4],
    #[serde(default)]
    pub perk_bgs: [[u8; 3]; 4],
    #[serde(default)]
    pub tab_names: Vec<String>,
    #[serde(default)]
    pub is_obsession: bool,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn default_pin_ttl_sec() -> u16 {
    super::pins::DEFAULT_MAP_PIN_TTL_SEC
}

fn strip_map_variant_suffix(s: &str) -> &str {
    let mut t = s.trim();
    if let Some(idx) = t.find(" - ") {
        t = t[..idx].trim();
    }
    if let Some(idx) = t.find('(') {
        t = t[..idx].trim();
    }
    loop {
        let mut stripped = false;
        for suf in [" III", " II", " IV", " V", " I", " 1", " 2", " 3", " EU", " NA"] {
            if let Some(st) = t.strip_suffix(suf) {
                t = st.trim();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    t
}

fn fold_latin_diacritic(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ç' | 'Ç' => 'c',
        'ñ' | 'Ñ' => 'n',
        _ => ch,
    }
}

fn norm_map_token(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for raw_ch in s.chars() {
        // Ignore apostrophes so `Trickster's` == `Tricksters`, `Wreckers'` == `Wreckers`, `Léry's` == `Lerys`.
        if matches!(raw_ch, '\'' | '\u{2019}') {
            continue;
        }
        let ch = fold_latin_diacritic(raw_ch);
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn norm_realm_token(s: &str) -> String {
    let tok = norm_map_token(strip_map_variant_suffix(s));
    let trimmed = tok.strip_prefix("the ").unwrap_or(&tok);
    match trimmed {
        // KaiserAleex / SamoelColt store Crotus Prenn Asylum maps under folder `Disturbed Ward`.
        "disturbed ward" => "crotus prenn asylum".to_string(),
        "lery s memorial institute" => "lerys memorial institute".to_string(),
        other => other.to_string(),
    }
}

fn norm_map_name_token(s: &str, realm_norm: &str) -> String {
    let tok = norm_map_token(strip_map_variant_suffix(s));
    let trimmed = tok.strip_prefix("the ").unwrap_or(&tok);
    let aliased = match trimmed {
        "rancid abbatoir" => "rancid abattoir",
        "father cambells chapel" | "father campbell s chapel" | "father cambell s chapel" => {
            "father campbells chapel"
        }
        "undrground complex" => "underground complex",
        "badham preeschool" => "badham preschool",
        "midwich" => "midwich elementary school",
        "lake mine" => "ormond lake mine",
        "rpd east wing" | "raccoon city east" => "raccoon city police station east wing",
        "rpd west wing" | "raccoon city west" => "raccoon city police station west wing",
        "trickster s delusion" => "tricksters delusion",
        "azarov s resting place" => "azarovs resting place",
        "mother s dwelling" => "mothers dwelling",
        "freddy fazbear s pizza" => "freddy fazbears pizza",
        other => other,
    };
    if aliased == "gideon meat plant" && (realm_norm.is_empty() || realm_norm == "gideon meat plant")
    {
        return "game".to_string();
    }
    if aliased == "crotus prenn asylum"
        && (realm_norm.is_empty() || realm_norm == "crotus prenn asylum")
    {
        return "disturbed ward".to_string();
    }
    aliased.to_string()
}

/// Canonical room-wide map identity (`"realm|base_name"`) ignoring floor/variation suffixes
/// (`- Upper`, `(2F)`, `II`, `EU`/`NA`), leading `"The "`, apostrophes, Latin accents, and
/// cross-catalog creator aliases (`RPD East Wing` vs `Raccoon City Police Station East Wing`,
/// `Midwich` vs `Midwich Elementary School`, `Disturbed Ward` realm folder vs `Crotus Prenn Asylum`),
/// so all bundled creator catalogs & floor variants share one `map_id` across Rust & Worker.
pub fn canonical_pin_map_id(realm: &str, name_en: &str) -> String {
    let r = norm_realm_token(realm);
    let n = norm_map_name_token(name_en, &r);
    if r.is_empty() && n.is_empty() {
        String::new()
    } else {
        format!("{r}|{n}")
    }
}

/// Compares two canonical `map_id` strings (`"realm|base_name"`), tolerating legacy `"the "`
/// prefixes, missing realm metadata on one side, catalog realm aliases (`springwood` vs
/// `springwood preschool`), and combined RPD vs East/West Wing without merging East and West.
pub fn pin_map_ids_compatible(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let split_norm = |id: &str| -> (String, String) {
        let (raw_r, raw_n) = match id.split_once('|') {
            Some((r, n)) => (r, n),
            None => ("", id),
        };
        let r = norm_realm_token(raw_r);
        let n = norm_map_name_token(raw_n, &r);
        (r, n)
    };
    let (ra, na) = split_norm(a);
    let (rb, nb) = split_norm(b);
    if !na.is_empty() && !nb.is_empty() {
        let names_match = na == nb
            || (na == "raccoon city police station"
                && nb.starts_with("raccoon city police station "))
            || (nb == "raccoon city police station"
                && na.starts_with("raccoon city police station "));
        if !names_match {
            return false;
        }
        return ra.is_empty()
            || rb.is_empty()
            || ra == rb
            || ra.starts_with(&rb)
            || rb.starts_with(&ra);
    }
    ra == rb && na == nb
}

pub fn map_wire_id(map: &SwfMapWire) -> String {
    canonical_pin_map_id(&map.realm, &map.name_en)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwfMapPinWire {
    pub id: String,
    #[serde(default)]
    pub peer_id: String,
    #[serde(default)]
    pub nick: String,
    pub kind: super::pins::SwfMapPinKind,
    pub x: f32,
    pub y: f32,
    #[serde(default = "default_pin_ttl_sec")]
    pub ttl_sec: u16,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub age_ms: u32,
    #[serde(default)]
    pub sent_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub match_gen: u64,
    /// Canonical match map identity (`realm|base_name`) for stale-map rejection (v1-compatible).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub map_id: String,
    /// Diagram/floor layout key (catalog `file_path` or custom `md5:...`) so mismatched creator/floor
    /// diagrams never plot coordinates onto an incompatible image layout (v1-compatible).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diagram_key: String,
    /// Per-member ECDSA P-256 authorship signature for Cloud E2EE rooms (omitted on Direct/WS).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auth_sig: String,
}

pub fn sanitize_map_pin(pin: &mut SwfMapPinWire) -> bool {
    if !pin.x.is_finite() || !pin.y.is_finite() {
        return false;
    }
    pin.id = pin
        .id
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect();
    if pin.id.is_empty() {
        return false;
    }
    pin.peer_id = pin
        .peer_id
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(32)
        .collect();
    if !pin.nick.trim().is_empty() {
        pin.nick = sanitize_nick(&pin.nick);
    }
    pin.map_id = pin
        .map_id
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect::<String>()
        .to_lowercase();
    pin.diagram_key = pin
        .diagram_key
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(260)
        .collect::<String>()
        .to_lowercase();
    pin.auth_sig = pin
        .auth_sig
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .take(128)
        .collect();
    pin.x = pin.x.clamp(0.0, 1.0);
    pin.y = pin.y.clamp(0.0, 1.0);
    if !super::pins::is_permanent_pin_ttl(pin.ttl_sec) {
        pin.ttl_sec = pin
            .ttl_sec
            .clamp(super::pins::MIN_MAP_PIN_TTL_SEC, super::pins::MAX_MAP_PIN_TTL_SEC);
        if u64::from(pin.age_ms) >= u64::from(pin.ttl_sec) * 1000 {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfPerksWire {
    pub rows: Vec<SwfPerkRowWire>,
    #[serde(default)]
    pub sent_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwfRoomSnapshotWire {
    #[serde(default)]
    pub map: Option<SwfMapWire>,
    #[serde(default)]
    pub hex: Option<SwfHexWire>,
    /// Active owners and their names. Keep the aggregate above for older clients.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hex_by_peer: Vec<(String, Vec<String>)>,
    /// Per-owner sender timestamps for `hex_by_peer` (same-clock freshness checks across Cloud snapshots).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hex_ts_by_peer: Vec<(String, u64)>,
    /// Per-owner match generations for `hex_by_peer` so pre-map Hexes survive cached previous-map intros.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hex_gen_by_peer: Vec<(String, u64)>,
    /// When `true` (DirectHost backpressure recovery snapshot), `hex_by_peer` is the complete
    /// authoritative set of active Hex owners — receivers must clear any remote owner absent here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub authoritative_hex: bool,
    #[serde(default)]
    pub perks: Option<SwfPerksWire>,
    /// Active interactive map pins for late join / reconnect sync (omitted when empty for v1 compatibility).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub map_pins: Vec<SwfMapPinWire>,
    /// When `true` (DirectHost backpressure recovery snapshot), `map_pins` is the complete
    /// authoritative set of active pins — receivers must prune any remote pin absent here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub authoritative_pins: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwfWireMsg {
    Join {
        room: String,
        peer_id: String,
        nick: String,
        #[serde(default = "default_proto_ver")]
        protocol: u8,
        #[serde(default = "default_true")]
        can_scan_map: bool,
        #[serde(default = "default_true")]
        can_scan_hex: bool,
        #[serde(default = "default_true")]
        in_match: bool,
    },
    Welcome {
        room: String,
        members: Vec<SwfMemberWire>,
        #[serde(default)]
        snapshot: SwfRoomSnapshotWire,
    },
    Members {
        members: Vec<SwfMemberWire>,
    },
    Map {
        peer_id: String,
        data: SwfMapWire,
    },
    Hex {
        peer_id: String,
        data: SwfHexWire,
    },
    Perks {
        peer_id: String,
        data: SwfPerksWire,
    },
    Chase {
        peer_id: String,
        in_chase: bool,
        elapsed_ms: u64,
        #[serde(default)]
        last_sec: Option<f64>,
    },
    MapPin {
        peer_id: String,
        pin: SwfMapPinWire,
    },
    MapPinRemove {
        peer_id: String,
        #[serde(default)]
        pin_id: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        sent_ms: u64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_sig: String,
    },
    Ping {
        ts_ms: u64,
    },
    Pong {
        ts_ms: u64,
    },
    Error {
        #[serde(default)]
        code: String,
        message: String,
    },
    SyncReq {
        peer_id: String,
    },
    Hello {
        member: SwfMemberWire,
        #[serde(default)]
        want_reply: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_pk: Option<String>,
        #[serde(default, skip_serializing_if = "is_zero")]
        auth_epoch: u64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_sig: String,
    },
    Leave {
        peer_id: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        auth_epoch: u64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_sig: String,
    },
    Snapshot {
        peer_id: String,
        #[serde(default)]
        target_peer_id: Option<String>,
        snapshot: SwfRoomSnapshotWire,
    },
    ClearSnapshot {
        peer_id: String,
        #[serde(default, skip_serializing_if = "is_false")]
        lobby_only: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        keep_map: bool,
        #[serde(default, skip_serializing_if = "is_zero")]
        keep_hex_from_gen: u64,
    },
    Caps {
        peer_id: String,
        can_scan_map: bool,
        can_scan_hex: bool,
        #[serde(default = "default_true")]
        in_match: bool,
    },
}

fn default_proto_ver() -> u8 {
    SWF_PROTOCOL_VERSION
}

// ── Pure-Rust RFC 4648 Base64 & FIPS 180-4 SHA-1 (zero external Cargo crates!) ──

const B64_ENC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ENC[((n >> 18) & 63) as usize] as char);
        out.push(B64_ENC[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ENC[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ENC[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = u32::from(val(chunk[0])?);
        let b = u32::from(val(chunk[1])?);
        out.push(((a << 2) | (b >> 4)) as u8);
        if chunk[2] != b'=' {
            let c = u32::from(val(chunk[2])?);
            out.push((((b & 0xF) << 4) | (c >> 2)) as u8);
            if chunk[3] != b'=' {
                let d = u32::from(val(chunk[3])?);
                out.push((((c & 0x3) << 6) | d) as u8);
            }
        } else if chunk[3] != b'=' {
            return None;
        }
    }
    Some(out)
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut digest = [0u8; 20];
    for (i, word) in [h0, h1, h2, h3, h4].into_iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

pub fn ws_accept_key(sec_ws_key: &str) -> String {
    const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut combined = Vec::with_capacity(sec_ws_key.len() + GUID.len());
    combined.extend_from_slice(sec_ws_key.trim().as_bytes());
    combined.extend_from_slice(GUID.as_bytes());
    base64_encode(&sha1(&combined))
}

// ── Pure-Rust FIPS 180-4 SHA-256 & Authenticated Room E2EE (zero extra crates!) ──

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

const SHA256_IV: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

fn sha256_compress(h: &mut [u32; 8], chunk: &[u8]) {
    let mut w = [0u32; 64];
    for (i, word) in chunk.chunks_exact(4).take(16).enumerate() {
        w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *slot = slot.wrapping_add(delta);
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = SHA256_IV;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        sha256_compress(&mut h, chunk);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let digest = sha256(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    for &b in &key_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(data);
    let inner_hash = sha256(&inner);

    let mut outer = [0u8; 96];
    for i in 0..64 {
        outer[i] = key_block[i] ^ 0x5c;
    }
    outer[64..96].copy_from_slice(&inner_hash);
    sha256(&outer)
}

fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{
            BCryptDeriveKeyPBKDF2, BCRYPT_HMAC_SHA256_ALG_HANDLE,
        };
        let mut out = [0u8; 32];
        // SAFETY: `BCRYPT_HMAC_SHA256_ALG_HANDLE` is a Win10+ pseudo-handle requiring no
        // open/close, and `out` is a valid 32-byte writable buffer.
        let status = unsafe {
            BCryptDeriveKeyPBKDF2(
                BCRYPT_HMAC_SHA256_ALG_HANDLE,
                Some(password),
                Some(salt),
                u64::from(iterations),
                &mut out,
                0,
            )
        };
        if status.is_ok() {
            return out;
        }
    }
    pbkdf2_hmac_sha256_software(password, salt, iterations)
}

pub(super) fn pbkdf2_hmac_sha256_software(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if password.len() > 64 {
        let digest = sha256(password);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..password.len()].copy_from_slice(password);
    }
    // Precompute SHA-256 midstates for the constant ipad/opad key blocks so each PBKDF2
    // iteration performs 2 stack-only compressions with zero heap allocations.
    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }
    let mut ipad_state = SHA256_IV;
    sha256_compress(&mut ipad_state, &ipad);
    let mut opad_state = SHA256_IV;
    sha256_compress(&mut opad_state, &opad);

    let mut first = Vec::with_capacity(salt.len() + 4);
    first.extend_from_slice(salt);
    first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &first);
    let mut out = u;

    // 64B key pad + 32B digest = 96B = 768 bits, fitting in one padded SHA-256 block.
    let mut block = [0u8; 64];
    block[32] = 0x80;
    block[56..64].copy_from_slice(&(96u64 * 8).to_be_bytes());
    for _ in 1..iterations {
        block[..32].copy_from_slice(&u);
        let mut h = ipad_state;
        sha256_compress(&mut h, &block);
        for (i, word) in h.into_iter().enumerate() {
            block[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        let mut h = opad_state;
        sha256_compress(&mut h, &block);
        for (i, word) in h.into_iter().enumerate() {
            let bytes = word.to_be_bytes();
            u[i * 4..i * 4 + 4].copy_from_slice(&bytes);
        }
        for (o, &b) in out.iter_mut().zip(u.iter()) {
            *o ^= b;
        }
    }
    out
}

const SWF_KDF_ITERATIONS: u32 = 20_000;

pub fn room_topic_id(room_code: &str) -> String {
    let norm = room_code.trim().to_ascii_uppercase();
    let digest = pbkdf2_hmac_sha256(
        norm.as_bytes(),
        b"DBDOverlaySuite-SWF-Topic-v2",
        SWF_KDF_ITERATIONS,
    );
    let mut hex = String::with_capacity(24);
    for &b in &digest[..12] {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

pub fn room_cipher_key(room_code: &str) -> [u8; 32] {
    let norm = room_code.trim().to_ascii_uppercase();
    pbkdf2_hmac_sha256(
        norm.as_bytes(),
        b"DBDOverlaySuite-SWF-Key-v2",
        SWF_KDF_ITERATIONS,
    )
}

fn derive_subkeys(master: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let enc_key = hmac_sha256(master, b"SWF-ENC-v2");
    let mac_key = hmac_sha256(master, b"SWF-MAC-v2");
    (enc_key, mac_key)
}

fn xor_keystream(enc_key: &[u8; 32], nonce: &[u8; 12], data: &mut [u8]) {
    let mut block_in = [0u8; 16];
    block_in[..12].copy_from_slice(nonce);
    for (ctr, chunk) in data.chunks_mut(32).enumerate() {
        block_in[12..16].copy_from_slice(&(ctr as u32).to_be_bytes());
        let ks = hmac_sha256(enc_key, &block_in);
        for (b, k) in chunk.iter_mut().zip(ks.iter()) {
            *b ^= *k;
        }
    }
}

fn compute_mac(mac_key: &[u8; 32], nonce: &[u8; 12], ciphertext: &[u8]) -> [u8; 16] {
    let mut mac_in = Vec::with_capacity(4 + 12 + 4 + ciphertext.len());
    mac_in.extend_from_slice(b"MAC2");
    mac_in.extend_from_slice(nonce);
    mac_in.extend_from_slice(&(ciphertext.len() as u32).to_be_bytes());
    mac_in.extend_from_slice(ciphertext);
    let full = hmac_sha256(mac_key, &mac_in);
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&full[..16]);
    tag
}

/// Encrypts & authenticates a room payload (Encrypt-then-MAC): `[12B CSPRNG nonce][ciphertext][16B HMAC-SHA256]`.
pub fn seal_room_payload(key: &[u8; 32], plaintext: &[u8]) -> Vec<u8> {
    let (enc_key, mac_key) = derive_subkeys(key);
    let nonce_vec = random_bytes(12);
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&nonce_vec);
    let mut ct = plaintext.to_vec();
    xor_keystream(&enc_key, &nonce, &mut ct);
    let tag = compute_mac(&mac_key, &nonce, &ct);
    let mut out = Vec::with_capacity(12 + ct.len() + 16);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out.extend_from_slice(&tag);
    out
}

/// Authenticates & decrypts a room payload, returning `(nonce, plaintext)` so callers can enforce
/// replay protection on public brokers. Rejects tampered or wrong-room messages in constant time.
pub fn open_room_payload_with_nonce(key: &[u8; 32], sealed: &[u8]) -> Option<([u8; 12], Vec<u8>)> {
    if sealed.len() < 28 {
        return None;
    }
    let (enc_key, mac_key) = derive_subkeys(key);
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&sealed[..12]);
    let ct = &sealed[12..sealed.len() - 16];
    let recv_tag = &sealed[sealed.len() - 16..];
    let expected = compute_mac(&mac_key, &nonce, ct);
    let mut diff = 0u8;
    for (&a, &b) in recv_tag.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return None;
    }
    let mut pt = ct.to_vec();
    xor_keystream(&enc_key, &nonce, &mut pt);
    Some((nonce, pt))
}

/// Authenticates & decrypts a room payload; rejects tampered or wrong-room messages!
#[cfg(test)]
pub fn open_room_payload(key: &[u8; 32], sealed: &[u8]) -> Option<Vec<u8>> {
    open_room_payload_with_nonce(key, sealed).map(|(_, pt)| pt)
}

// ── Per-member Ephemeral ECDSA P-256 Auth for Cloud E2EE Rooms (Windows CNG, zero extra crates) ──

const BCRYPT_ECDSA_PUBLIC_P256_MAGIC: u32 = 0x3153_4345; // "ECS1"
const BCRYPT_ECDSA_P256_PUB_BLOB_LEN: usize = 8 + 64;
const BCRYPT_ECDSA_P256_SIG_LEN: usize = 64;

pub(super) fn validate_ecdsa_p256_public_key_b64(pk_b64: &str) -> Option<Vec<u8>> {
    let clean = pk_b64.trim();
    if clean.len() > 140 {
        return None;
    }
    let bytes = base64_decode(clean)?;
    if bytes.len() != BCRYPT_ECDSA_P256_PUB_BLOB_LEN {
        return None;
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let cb_key = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if magic != BCRYPT_ECDSA_PUBLIC_P256_MAGIC || cb_key != 32 {
        return None;
    }
    Some(bytes)
}

/// Canonical signing payload for a Cloud interactive map pin (excludes mutable `age_ms` so
/// Snapshot leaders can relay original author-signed pins with updated `age_ms` without being
/// able to forge or modify coordinates, kind, owner, TTL, generation, map, or diagram).
pub(super) fn cloud_pin_sign_payload(topic: &str, pin: &SwfMapPinWire) -> Vec<u8> {
    let x_u = (pin.x.clamp(0.0, 1.0) * 1_000_000.0).round() as u32;
    let y_u = (pin.y.clamp(0.0, 1.0) * 1_000_000.0).round() as u32;
    format!(
        "pin|v1|{topic}|{}|{}|{}|{x_u}|{y_u}|{}|{}|{}|{}|{}",
        pin.peer_id,
        pin.id,
        pin.kind.index(),
        pin.ttl_sec,
        pin.match_gen,
        pin.map_id,
        pin.diagram_key,
        pin.sent_ms
    )
    .into_bytes()
}

pub(super) fn cloud_pin_remove_sign_payload(
    topic: &str,
    peer_id: &str,
    pin_id: &str,
    sent_ms: u64,
) -> Vec<u8> {
    format!("pin_rm|v1|{topic}|{peer_id}|{pin_id}|{sent_ms}").into_bytes()
}

pub(super) fn cloud_hello_sign_payload(
    topic: &str,
    peer_id: &str,
    in_match: bool,
    want_reply: bool,
    auth_epoch: u64,
    auth_pk: &str,
) -> Vec<u8> {
    format!(
        "hello|v1|{topic}|{peer_id}|{}|{}|{auth_epoch}|{auth_pk}",
        u8::from(in_match),
        u8::from(want_reply)
    )
    .into_bytes()
}

pub(super) fn cloud_leave_sign_payload(
    topic: &str,
    peer_id: &str,
    auth_epoch: u64,
    auth_pk: &str,
) -> Vec<u8> {
    format!("leave|v1|{topic}|{peer_id}|{auth_epoch}|{auth_pk}").into_bytes()
}

#[cfg(windows)]
pub(super) struct CloudPinKeypair {
    alg: windows::Win32::Security::Cryptography::BCRYPT_ALG_HANDLE,
    key: windows::Win32::Security::Cryptography::BCRYPT_KEY_HANDLE,
    pub_b64: String,
}

#[cfg(windows)]
impl CloudPinKeypair {
    pub(super) fn generate() -> Option<Self> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Cryptography::{
            BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptExportKey,
            BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptOpenAlgorithmProvider,
            BCRYPT_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM,
            BCRYPT_KEY_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
        };
        unsafe {
            let mut alg = BCRYPT_ALG_HANDLE::default();
            if BCryptOpenAlgorithmProvider(
                &mut alg,
                BCRYPT_ECDSA_P256_ALGORITHM,
                PCWSTR::null(),
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
            .is_err()
            {
                return None;
            }
            let mut key = BCRYPT_KEY_HANDLE::default();
            if BCryptGenerateKeyPair(alg, &mut key, 256, 0).is_err() {
                let _ = BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            if BCryptFinalizeKeyPair(key, 0).is_err() {
                let _ = BCryptDestroyKey(key);
                let _ = BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            let mut blob = [0u8; BCRYPT_ECDSA_P256_PUB_BLOB_LEN];
            let mut out_len = 0u32;
            if BCryptExportKey(
                key,
                None,
                BCRYPT_ECCPUBLIC_BLOB,
                Some(&mut blob),
                &mut out_len,
                0,
            )
            .is_err()
                || out_len as usize != BCRYPT_ECDSA_P256_PUB_BLOB_LEN
            {
                let _ = BCryptDestroyKey(key);
                let _ = BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            Some(Self {
                alg,
                key,
                pub_b64: base64_encode(&blob),
            })
        }
    }

    pub(super) fn public_key_b64(&self) -> &str {
        &self.pub_b64
    }

    pub(super) fn sign(&self, msg: &[u8]) -> Option<String> {
        use windows::Win32::Security::Cryptography::{BCryptSignHash, BCRYPT_FLAGS};
        let hash = sha256(msg);
        let mut sig = [0u8; BCRYPT_ECDSA_P256_SIG_LEN];
        let mut out_len = 0u32;
        unsafe {
            if BCryptSignHash(
                self.key,
                None,
                &hash,
                Some(&mut sig),
                &mut out_len,
                BCRYPT_FLAGS(0),
            )
            .is_err()
                || out_len as usize != BCRYPT_ECDSA_P256_SIG_LEN
            {
                return None;
            }
        }
        Some(base64_encode(&sig))
    }
}

#[cfg(windows)]
impl Drop for CloudPinKeypair {
    fn drop(&mut self) {
        use windows::Win32::Security::Cryptography::{
            BCryptCloseAlgorithmProvider, BCryptDestroyKey,
        };
        unsafe {
            let _ = BCryptDestroyKey(self.key);
            let _ = BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

#[cfg(windows)]
pub(super) fn verify_ecdsa_p256_sig(public_key_b64: &str, msg: &[u8], sig_b64: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Cryptography::{
        BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptImportKeyPair,
        BCryptOpenAlgorithmProvider, BCryptVerifySignature, BCRYPT_ALG_HANDLE,
        BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
        BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
    };
    let Some(pub_blob) = validate_ecdsa_p256_public_key_b64(public_key_b64) else {
        return false;
    };
    let sig_clean = sig_b64.trim();
    if sig_clean.is_empty() || sig_clean.len() > 128 {
        return false;
    }
    let Some(sig_bytes) = base64_decode(sig_clean) else {
        return false;
    };
    if sig_bytes.len() != BCRYPT_ECDSA_P256_SIG_LEN {
        return false;
    }
    let hash = sha256(msg);
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        if BCryptOpenAlgorithmProvider(
            &mut alg,
            BCRYPT_ECDSA_P256_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
        .is_err()
        {
            return false;
        }
        let mut key = BCRYPT_KEY_HANDLE::default();
        let ok = if BCryptImportKeyPair(
            alg,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut key,
            &pub_blob,
            0,
        )
        .is_ok()
        {
            let verified =
                BCryptVerifySignature(key, None, &hash, &sig_bytes, BCRYPT_FLAGS(0)).is_ok();
            let _ = BCryptDestroyKey(key);
            verified
        } else {
            false
        };
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        ok
    }
}
