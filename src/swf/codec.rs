use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let chunk = next_entropy_u64().to_le_bytes();
        let take = (len - out.len()).min(chunk.len());
        out.extend_from_slice(&chunk[..take]);
    }
    out
}

pub fn generate_room_code() -> String {
    let mut val = next_entropy_u64();
    let mut code = String::with_capacity(6);
    for _ in 0..6 {
        let idx = (val as usize) % ROOM_ALPHABET.len();
        code.push(ROOM_ALPHABET[idx] as char);
        val = (val >> 5) ^ next_entropy_u64().rotate_left(7);
    }
    code
}

pub fn generate_peer_id() -> String {
    format!("{:08x}", (next_entropy_u64() & 0xFFFF_FFFF) as u32)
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
    let code: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfHexWire {
    pub active: bool,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub sent_ms: u64,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfPerksWire {
    pub rows: Vec<SwfPerkRowWire>,
    #[serde(default)]
    pub sent_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwfRoomSnapshotWire {
    #[serde(default)]
    pub map: Option<SwfMapWire>,
    #[serde(default)]
    pub hex: Option<SwfHexWire>,
    #[serde(default)]
    pub perks: Option<SwfPerksWire>,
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
