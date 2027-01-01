use super::super::*;
use crate::match_state::MatchPhase;
use crate::swf::{
    detect_local_ips, player_color_for_peer, sanitize_nick, LocalIpCandidate, SwfConnState,
    SwfDiagDir, SwfMapPinKind, SwfMode, DEFAULT_MAP_PIN_TTL_SEC, SWF_DEFAULT_PORT,
};

fn format_chase_mm_ss(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn format_diag_elapsed(ms: u64) -> String {
    let sec = ms / 1000;
    format!("+{:02}:{:02}", sec / 60, sec % 60)
}

fn mask_room_code(code: &str) -> String {
    if code.trim().is_empty() {
        "-".to_string()
    } else {
        "******".to_string()
    }
}

fn is_builtin_cloud_broker(host: &str) -> bool {
    host.eq_ignore_ascii_case("broker.emqx.io") || host.eq_ignore_ascii_case("broker.hivemq.com")
}

fn looks_like_domain(host: &str) -> bool {
    if host.is_empty()
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    let mut parts = host.split('.');
    let mut count = 0usize;
    let mut last = "";
    for p in &mut parts {
        if p.is_empty() || p.starts_with('-') || p.ends_with('-') {
            return false;
        }
        count += 1;
        last = p;
    }
    count >= 2 && (2..=12).contains(&last.len()) && last.bytes().all(|b| b.is_ascii_alphabetic())
}

fn redact_url_token(core: &str) -> Option<String> {
    let lower = core.to_ascii_lowercase();
    if lower.starts_with("dbdswf://") {
        return Some("dbdswf://<redacted>".to_string());
    }
    let scheme_len = if lower.starts_with("wss://") {
        6
    } else if lower.starts_with("ws://") {
        5
    } else if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let scheme = &core[..scheme_len];
    let rest = &core[scheme_len..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, hp)| hp);
    let redacted_auth = if let Some(after_lb) = host_port.strip_prefix('[') {
        if let Some((ip_part, tail)) = after_lb.split_once(']') {
            if ip_part.parse::<std::net::Ipv6Addr>().is_ok() {
                format!("[<ip>]{tail}")
            } else {
                format!("<custom-relay>{tail}")
            }
        } else {
            "<custom-relay>".to_string()
        }
    } else if let Some((h, p)) = host_port.rsplit_once(':') {
        if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
            let masked_h = if h.parse::<std::net::Ipv4Addr>().is_ok() {
                "<ip>"
            } else if is_builtin_cloud_broker(h) {
                h
            } else {
                "<custom-relay>"
            };
            format!("{masked_h}:{p}")
        } else if host_port.parse::<std::net::Ipv6Addr>().is_ok() {
            "<ip>".to_string()
        } else if is_builtin_cloud_broker(host_port) {
            host_port.to_string()
        } else {
            "<custom-relay>".to_string()
        }
    } else if host_port.parse::<std::net::Ipv4Addr>().is_ok() {
        "<ip>".to_string()
    } else if is_builtin_cloud_broker(host_port) {
        host_port.to_string()
    } else {
        "<custom-relay>".to_string()
    };
    Some(format!("{scheme}{redacted_auth}"))
}

fn is_sensitive_key(k: &str) -> bool {
    let trimmed = k.trim_start_matches(['(', '"', '\'', '<', '[']);
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "token"
            | "auth"
            | "secret"
            | "password"
            | "passwd"
            | "pwd"
            | "key"
            | "api_key"
            | "apikey"
            | "sig"
            | "signature"
            | "room"
            | "code"
            | "invite"
            | "cookie"
            | "authorization"
            | "bearer"
    )
}

fn redact_host_or_endpoint(trimmed: &str) -> Option<String> {
    if trimmed.parse::<std::net::IpAddr>().is_ok() {
        // Parse full IPv4/IPv6 BEFORE splitting on `:` so bare IPv6 like `2001:db8::1` is caught!
        return Some("<ip>".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        return rest.split_once(']').and_then(|(ip_part, tail)| {
            ip_part
                .parse::<std::net::IpAddr>()
                .ok()
                .map(|_| format!("[<ip>]{tail}"))
        });
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            if host.parse::<std::net::Ipv4Addr>().is_ok() {
                return Some(format!("<ip>:{port}"));
            }
            if is_builtin_cloud_broker(host) {
                return None;
            }
            if looks_like_domain(host) {
                return Some(format!("<custom-relay>:{port}"));
            }
            return None;
        }
    }
    if !is_builtin_cloud_broker(trimmed) && looks_like_domain(trimmed) {
        return Some("<custom-relay>".to_string());
    }
    None
}

fn redact_value_core(tok: &str) -> String {
    let lead_len = tok
        .bytes()
        .take_while(|b| matches!(b, b'(' | b'"' | b'\'' | b'<'))
        .count();
    let prefix = &tok[..lead_len];
    let after_lead = &tok[lead_len..];
    let mut trimmed = after_lead;
    loop {
        let next = trimmed.trim_end_matches([',', '.', ';', ')', '"', '\'', '>']);
        if next.len() != trimmed.len() {
            trimmed = next;
            continue;
        }
        if trimmed.ends_with(':') && trimmed.parse::<std::net::Ipv6Addr>().is_err() {
            trimmed = trimmed.trim_end_matches(':');
            continue;
        }
        break;
    }
    let suffix = &after_lead[trimmed.len()..];

    let replaced = if let Some(u) = redact_url_token(trimmed) {
        Some(u)
    } else if trimmed.starts_with('/') || trimmed.contains('?') || trimmed.contains('/') {
        // Redact relative URL paths (`/ws/ROOM?token=secret`), schemeless `IP:port/ws/ROOM`,
        // `domain/ws/ROOM`, and bare `IP:port?query` / `[IPv6]:port?query` while leaving harmless
        // ratios like `3/3` or `4/4` untouched!
        let base = trimmed.split(['?', '#']).next().unwrap_or("");
        let has_query = trimmed.contains('?');
        let masked_base = if let Some(rest) = base.strip_prefix("/ws/") {
            if !rest.is_empty() {
                Some("/ws/<redacted>".to_string())
            } else {
                None
            }
        } else if let Some((host_part, path_part)) = base.split_once('/') {
            let host_opt = redact_host_or_endpoint(host_part);
            let is_ws_path = path_part.starts_with("ws/") && path_part.len() > 3;
            if host_opt.is_some() || is_ws_path || has_query {
                let host_redacted = host_opt.unwrap_or_else(|| host_part.to_string());
                let path_redacted = if is_ws_path { "ws/<redacted>" } else { path_part };
                Some(format!("{host_redacted}/{path_redacted}"))
            } else {
                None
            }
        } else {
            redact_host_or_endpoint(base)
        };
        if has_query {
            Some(format!(
                "{}?<redacted>",
                masked_base.as_deref().unwrap_or(base)
            ))
        } else {
            masked_base
        }
    } else {
        redact_host_or_endpoint(trimmed)
    };

    match replaced {
        Some(r) => format!("{prefix}{r}{suffix}"),
        None => tok.to_string(),
    }
}

fn redact_ips_for_report(text: &str) -> String {
    // Tokenize across ALL whitespace (`\n`, `\r`, `\t`, space) while preserving exact separators
    // so multiline logs, tab-separated errors, `Authorization:Bearer <secret>`, and multi-pair
    // `Cookie: session=abc; sid=private` headers are all fully redacted.
    let mut out = String::with_capacity(text.len());
    let mut idx = 0usize;
    let mut redact_next_secret = false;
    let mut redact_cookie_pairs = false;
    while idx < text.len() {
        let rest = &text[idx..];
        let ws_len = rest
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(rest.len());
        if ws_len > 0 {
            let ws = &rest[..ws_len];
            if ws.contains('\n') || ws.contains('\r') {
                redact_next_secret = false;
                redact_cookie_pairs = false;
            }
            out.push_str(ws);
            idx += ws_len;
            continue;
        }
        let tok_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let tok = &rest[..tok_len];
        idx += tok_len;

        if redact_cookie_pairs {
            if let Some((k, v)) = tok.split_once('=') {
                if !k.is_empty() && !v.is_empty() {
                    let core = v.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
                    let trail = &v[core.len()..];
                    out.push_str(k);
                    out.push_str("=<redacted>");
                    out.push_str(trail);
                    continue;
                }
            }
            redact_cookie_pairs = false;
        }

        if redact_next_secret {
            let clean = tok.trim_matches(['(', ')', '"', '\'', '<', '>', ',', ';', ':']);
            if clean.eq_ignore_ascii_case("bearer")
                || clean.eq_ignore_ascii_case("basic")
                || clean.eq_ignore_ascii_case("token")
            {
                out.push_str(tok);
                continue;
            }
            let lead_len = tok
                .bytes()
                .take_while(|b| matches!(b, b'(' | b'"' | b'\'' | b'<'))
                .count();
            let after_lead = &tok[lead_len..];
            let core = after_lead.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
            let trail = &after_lead[core.len()..];
            out.push_str(&tok[..lead_len]);
            out.push_str("<redacted>");
            out.push_str(trail);
            redact_next_secret = false;
            continue;
        }

        // Catch header/scheme prefixes BEFORE URL classification: both separated
        // (`Authorization: Bearer secret`, `Cookie: session=abc; sid=private`) and attached
        // (`Authorization:Bearer secret`, `Cookie:next=https://example.org/; sid=private`).
        if let Some((hdr, tail)) = tok.split_once(':') {
            let hdr_clean = hdr.trim_start_matches(['(', '"', '\'', '<', '[']);
            let hdr_lower = hdr_clean.to_ascii_lowercase();
            if matches!(hdr_lower.as_str(), "cookie" | "set-cookie") {
                out.push_str(hdr);
                out.push(':');
                redact_cookie_pairs = true;
                if !tail.is_empty() {
                    if let Some((ck, cv)) = tail.split_once('=') {
                        let core =
                            cv.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
                        let trail = &cv[core.len()..];
                        out.push_str(ck);
                        out.push_str("=<redacted>");
                        out.push_str(trail);
                    } else {
                        let core =
                            tail.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
                        let trail = &tail[core.len()..];
                        out.push_str("<redacted>");
                        out.push_str(trail);
                    }
                }
                continue;
            }
            if matches!(
                hdr_lower.as_str(),
                "authorization" | "proxy-authorization" | "bearer" | "token" | "x-api-key"
            ) {
                out.push_str(hdr);
                out.push(':');
                if tail.is_empty() {
                    redact_next_secret = true;
                } else if tail.eq_ignore_ascii_case("bearer")
                    || tail.eq_ignore_ascii_case("basic")
                    || tail.eq_ignore_ascii_case("token")
                {
                    out.push_str(tail);
                    redact_next_secret = true;
                } else {
                    let core = tail.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
                    let trail = &tail[core.len()..];
                    out.push_str("<redacted>");
                    out.push_str(trail);
                }
                continue;
            }
        } else {
            let bare_clean = tok.trim_matches(['(', ')', '"', '\'', '<', '>']);
            if bare_clean.eq_ignore_ascii_case("bearer") {
                out.push_str(tok);
                redact_next_secret = true;
                continue;
            }
        }

        if let Some((k, v)) = tok.split_once('=') {
            if !k.contains("://")
                && !k.contains('/')
                && !k.contains('?')
                && !k.is_empty()
                && !v.is_empty()
            {
                out.push_str(k);
                out.push('=');
                if is_sensitive_key(k) {
                    let core = v.trim_end_matches([',', '.', ';', ')', '"', '\'', '>', ']']);
                    let trail = &v[core.len()..];
                    out.push_str("<redacted>");
                    out.push_str(trail);
                } else {
                    out.push_str(&redact_value_core(v));
                }
                continue;
            }
        }
        out.push_str(&redact_value_core(tok));
    }
    out
}

fn replace_ascii_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || !needle.is_ascii() {
        return haystack.replace(needle, replacement);
    }
    let h_bytes = haystack.as_bytes();
    let n_bytes = needle.as_bytes();
    let n_len = n_bytes.len();
    if n_len > h_bytes.len() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut i = 0usize;
    while i < h_bytes.len() {
        if i + n_len <= h_bytes.len()
            && haystack.is_char_boundary(i)
            && haystack.is_char_boundary(i + n_len)
            && h_bytes[i..i + n_len].eq_ignore_ascii_case(n_bytes)
        {
            out.push_str(replacement);
            i += n_len;
        } else {
            let ch = haystack[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_report_text(text: &str, room_code: &str) -> String {
    let mut out = redact_ips_for_report(text);
    let code = room_code.trim();
    if !code.is_empty() {
        out = replace_ascii_case_insensitive(&out, code, "******");
        if let Some(body) = code
            .strip_prefix("H-")
            .or_else(|| code.strip_prefix("h-"))
            .or_else(|| code.strip_prefix("E-"))
            .or_else(|| code.strip_prefix("e-"))
        {
            if body.len() >= 4 {
                out = replace_ascii_case_insensitive(&out, body, "******");
            }
        }
    }
    out
}

pub(in crate::ui) fn swf_network_summary(
    mode: SwfMode,
    relay_url: &str,
    lang: UiLang,
) -> &'static str {
    match mode {
        SwfMode::DirectHost => lang.t("Прямой хост (LAN / VPN)", "Direct Host (LAN / VPN)"),
        SwfMode::DirectClient => {
            lang.t("Прямое подключение (LAN / VPN)", "Direct Client (LAN / VPN)")
        }
        SwfMode::Relay => lang.t("Свой Relay", "Custom Relay"),
        SwfMode::Cloud | SwfMode::Disconnected => {
            if !relay_url.trim().is_empty() {
                lang.t("Свой Relay указан", "Custom Relay set")
            } else {
                lang.t("Встроенное облако E2EE", "Built-in E2EE cloud")
            }
        }
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_swf(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let lang = current_lang(ctx);
        let palette = ui_palette(ui);

        let ips_id = egui::Id::new("swf_detected_local_ips");
        let ip_idx_id = egui::Id::new("swf_selected_ip_idx");
        let copied_id = egui::Id::new("swf_copied_at");
        let last_copied_code_id = egui::Id::new("swf_last_copied_code");
        let err_id = egui::Id::new("swf_action_err");
        let diag_id = egui::Id::new("swf_show_diag");
        let diag_copied_id = egui::Id::new("swf_diag_copied_at");
        let manual_resync_id = egui::Id::new("swf_manual_resync_at");

        let copied_recently = ctx
            .data(|d| d.get_temp::<Instant>(copied_id))
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        let diag_copied_recently = ctx
            .data(|d| d.get_temp::<Instant>(diag_copied_id))
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        let manual_resync_cooling = ctx
            .data(|d| d.get_temp::<Instant>(manual_resync_id))
            .is_some_and(|at| at.elapsed() < Duration::from_millis(1500));
        let mut action_err: Option<String> = ctx
            .data(|d| d.get_temp::<Option<String>>(err_id))
            .flatten();
        let mut show_diag: bool = ctx.data(|d| d.get_temp::<bool>(diag_id)).unwrap_or(false);

        page_header(
            ui,
            lang.t("SWF Пати", "SWF Party"),
            lang.t(
                "Нажмите «Создать комнату» и отправьте короткий код друзьям — карта, порчи, перки и погони синхронизируются автоматически",
                "Click 'Create Room' and share the short code with friends — Map, Hexes, Perks, and Chases sync automatically",
            ),
        );

        struct PinUiState {
            sync_pins: bool,
            hold_mode: bool,
            close_on_place: bool,
            permanent: bool,
            clear_on_open: bool,
            height_pct: i32,
            opacity: i32,
            ttl_sec: i32,
            show_mini: bool,
            selected_kind: SwfMapPinKind,
            tactical_open: bool,
            active_count: usize,
            own_count: usize,
            hotkey: Option<String>,
        }

        // Snapshot everything needed under a brief read lock so UI rendering, `detect_local_ips()`,
        // and clipboard operations NEVER hold `self.shared` write lock against the 60 Hz engine!
        let (
            snap,
            last_event_note,
            diag_summary,
            has_diag_events,
            diag_full,
            local_caps,
            has_map_peer,
            has_hex_peer,
            master_map_on,
            master_hex_on,
            master_tp_on,
            match_phase_code,
            match_phase_label,
            local_hex_active,
            remote_hex_active,
            tp_hud_summary,
            mut swf_nick,
            mut swf_last_invite,
            mut swf_relay_url,
            mut swf_direct_port,
            mut swf_sync_map,
            mut swf_sync_hex,
            mut swf_sync_perks,
            mut swf_sync_chase,
            mut swf_economy_mode,
            mut swf_party_enabled,
            mut swf_party_scale,
            mut swf_party_opacity,
            mut pin_ui,
        ) = {
            let s = self.shared.read_or_recover();
            let now_ui = Instant::now();
            let (phase_code, phase_label) = match s.match_state.phase {
                MatchPhase::Unknown => ("Unknown", lang.t("Неизвестно", "Unknown")),
                MatchPhase::Lobby { .. } => ("Lobby", lang.t("Лобби", "Lobby")),
                MatchPhase::InMatch { .. } => ("InMatch", lang.t("В матче", "InMatch")),
                MatchPhase::HudAbsent { .. } => ("HudAbsent", lang.t("Без HUD", "HudAbsent")),
            };
            let active_count = s.map_pins.active_count(now_ui) + s.preview_map_pins.active_count(now_ui);
            let own_count = s.map_pins.own_active_count(now_ui) + s.preview_map_pins.own_active_count(now_ui);
            let pin_snap = PinUiState {
                sync_pins: s.cfg.swf_sync_pins,
                hold_mode: s.cfg.swf_map_ping_hold_mode,
                close_on_place: s.cfg.swf_map_ping_close_on_place,
                permanent: s.cfg.swf_map_ping_permanent,
                clear_on_open: s.cfg.swf_map_ping_clear_on_open,
                height_pct: s.cfg.swf_map_ping_height_pct,
                opacity: s.cfg.swf_map_ping_opacity,
                ttl_sec: s.cfg.swf_map_ping_ttl_sec,
                show_mini: s.cfg.swf_map_ping_show_mini,
                selected_kind: s.tactical_pin_kind,
                tactical_open: s.tactical_map_open,
                active_count,
                own_count,
                hotkey: s.cfg.hotkey("swf_map_ping").map(str::to_owned),
            };
            (
                s.swf.snapshot(),
                s.swf.last_event_note.clone(),
                s.swf.diag_summary(),
                s.swf.has_diag_events(),
                show_diag.then(|| s.swf.diagnostics()),
                s.swf.local_capabilities(),
                s.swf.has_remote_map_scanner(),
                s.swf.has_remote_hex_scanner(),
                s.cfg.map.enabled,
                s.cfg.pablo_hex_tracker,
                s.cfg.tp_enabled,
                phase_code,
                phase_label,
                s.hex.is_locally_active(),
                s.hex.is_active(),
                s.tp.hud_summary(),
                s.cfg.swf_nick.clone(),
                s.cfg.swf_last_invite.clone(),
                s.cfg.swf_relay_url.clone(),
                s.cfg.swf_direct_port,
                s.cfg.swf_sync_map,
                s.cfg.swf_sync_hex,
                s.cfg.swf_sync_perks,
                s.cfg.swf_sync_chase,
                s.cfg.swf_economy_mode,
                s.cfg.swf_party.enabled,
                s.cfg.swf_party.scale,
                s.cfg.swf_party.opacity,
                pin_snap,
            )
        };

        enum SwfUiAction {
            Leave,
            CreateRoom,
            JoinAuto,
            StartDirectHost { adv_ip: String },
            SetAdvertisedIp(String),
            RequestResync,
            EnableMissingOverlays { map: bool, hex: bool, tp: bool },
            ToggleTacticalPreview,
            ClearOwnPins,
        }
        let mut pin_kind_changed = false;

        let mut changed_cfg = false;
        let mut overlays_dirty = false;
        let mut swf_pos_req = false;
        let mut swf_pos_confirm = false;
        let mut swf_pos_cancel = false;
        let mut swf_pos_restore = false;
        let mut pending_action: Option<SwfUiAction> = None;
        // On fatal room errors (`room_full` / `wrong_code` / `version_mismatch`), return to the
        // join/create form immediately alongside the error banner instead of trapping the user!
        let active = snap.mode != SwfMode::Disconnected && snap.state != SwfConnState::Error;

        // ── Card 1: Room Connection (Balanced Status + Nickname Header + Side-by-Side Pods) ──
        let force_open_swf_net = has_glass_section_request(ctx, &["swf_room"]);
        glass_section(ui, "swf_room");
        let pod_fill = if palette.glass {
            Color32::from_rgba_premultiplied(8, 11, 17, 138)
        } else if palette.quiet {
            palette.track
        } else {
            Color32::from_rgb(19, 23, 31)
        };
        let pod_stroke = Stroke::new(1.0_f32, palette.border);

        surface_card(ui, |ui| {
            let (dot_col, badge_text) = match snap.state {
                SwfConnState::Connected => {
                    let lbl = match snap.mode {
                        SwfMode::Cloud => lang.t("Комната активна", "Room Active"),
                        SwfMode::Relay => {
                            lang.t("Комната активна (Свой Relay)", "Room Active (Custom Relay)")
                        }
                        SwfMode::DirectHost => {
                            lang.t("Локальный хост (LAN / VPN)", "Direct Host (LAN / VPN)")
                        }
                        SwfMode::DirectClient => {
                            lang.t("Подключено (LAN / VPN)", "Connected (LAN / VPN)")
                        }
                        SwfMode::Disconnected => lang.t("Не в комнате", "Not in a room"),
                    };
                    (palette.status_ok, lbl)
                }
                SwfConnState::Connecting => {
                    (palette.status_warn, lang.t("Подключение к комнате…", "Connecting to room…"))
                }
                SwfConnState::Reconnecting => {
                    (palette.status_warn, lang.t("Переподключение…", "Reconnecting…"))
                }
                SwfConnState::Error => {
                    (palette.danger_text, lang.t("Ошибка подключения", "Connection Error"))
                }
                SwfConnState::Disconnected => (palette.status_idle, lang.t("Не в комнате", "Not in a room")),
            };

            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    status_dot(ui, dot_col);
                    ui.label(text_semibold(badge_text, 14.0, palette.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if snap.state == SwfConnState::Connected {
                            let is_local_host = snap.mode == SwfMode::DirectHost
                                || snap.members.iter().any(|m| m.is_local && m.is_host);
                            let rtt_txt = match snap.rtt_ms {
                                Some(0) if is_local_host => "HOST".to_string(),
                                Some(0) => "<1 ms".to_string(),
                                Some(ms) => format!("{ms} ms"),
                                None => "…".to_string(),
                            };
                            egui::Frame::new()
                                .fill(palette.track)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(R_MICRO))
                                .inner_margin(egui::Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("{}/4 · {}", snap.members.len(), rtt_txt))
                                            .monospace()
                                            .size(11.0)
                                            .color(palette.status_ok),
                                    );
                                });
                        } else if !active {
                            let nick_resp = styled_text_input(
                                ui,
                                &mut swf_nick,
                                "Survivor",
                                192.0,
                                30.0,
                                false,
                                Some(24),
                            );
                            if nick_resp.changed() {
                                changed_cfg = true;
                            }
                            ui.add_space(2.0);
                            ui.label(text_medium(
                                lang.t("Ваш ник", "Nickname"),
                                12.0,
                                palette.secondary,
                            ));
                        }
                    });
                },
            );

            if let Some(err) = action_err.as_deref().or(snap.error.as_deref()) {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(palette.danger_bg)
                    .stroke(Stroke::new(1.0_f32, palette.danger_border))
                    .corner_radius(CornerRadius::same(R_CONTROL))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(RichText::new(err).size(11.8).color(palette.danger_text));
                    });
            }

            row_divider(ui);

            if active {
                // If primary broker failed over to backup (`H-...`), auto-update clipboard so user
                // never pastes the stale pre-failover code into Discord!
                if snap.failover_used && !snap.invite_text.is_empty() {
                    let prev_copied: String = ctx
                        .data(|d| d.get_temp::<String>(last_copied_code_id))
                        .unwrap_or_default();
                    if prev_copied != snap.invite_text {
                        ctx.copy_text(snap.invite_text.clone());
                        ctx.data_mut(|d| {
                            d.insert_temp(last_copied_code_id, snap.invite_text.clone());
                            d.insert_temp(copied_id, Instant::now());
                        });
                    }
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 18))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(245, 158, 11, 96),
                        ))
                        .corner_radius(CornerRadius::same(R_CONTROL))
                        .inner_margin(egui::Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new(lang.t(
                                    "Основной сервер недоступен — комната открыта на резервном сервере (обновлённый код скопирован в буфер).",
                                    "Primary server unavailable — room opened on backup server (updated code copied to clipboard).",
                                ))
                                .size(11.2)
                                .color(palette.status_warn),
                            );
                        });
                    ui.add_space(8.0);
                }

                let is_direct = matches!(snap.mode, SwfMode::DirectHost | SwfMode::DirectClient);
                egui::Frame::new()
                    .fill(pod_fill)
                    .stroke(pod_stroke)
                    .corner_radius(CornerRadius::same(R_CONTAINER))
                    .inner_margin(egui::Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(if is_direct {
                                lang.t(
                                    "Приглашение для прямого подключения (VPN / LAN)",
                                    "Direct VPN / LAN invite",
                                )
                            } else {
                                lang.t(
                                    "Код комнаты — отправьте этот код друзьям (например, в Discord)",
                                    "Room Code — send this short code to your friends",
                                )
                            })
                            .size(11.8)
                            .color(palette.secondary),
                        );
                        ui.add_space(8.0);

                        let row_w = ui.available_width();
                        let copy_w = if is_direct {
                            if lang.is_en() { 86.0 } else { 104.0 }
                        } else if lang.is_en() {
                            112.0
                        } else {
                            132.0
                        };
                        let leave_w = if lang.is_en() { 80.0 } else { 86.0 };
                        let max_pill_inner_w = (row_w - copy_w - leave_w - 48.0).max(110.0);
                        let direct_font_size = if row_w < 580.0 { 12.2 } else { 13.5 };
                        let pill_pad_x: i8 = if is_direct && row_w < 580.0 { 10 } else { 14 };

                        ui.allocate_ui_with_layout(
                            Vec2::new(row_w, 34.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                egui::Frame::new()
                                    .fill(palette.track)
                                    .stroke(Stroke::new(1.0_f32, palette.accent))
                                    .corner_radius(CornerRadius::same(R_CONTROL))
                                    .inner_margin(egui::Margin::symmetric(pill_pad_x, 0))
                                    .show(ui, |ui| {
                                        ui.set_max_width(max_pill_inner_w);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(0.0, 32.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.set_max_width(max_pill_inner_w);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&snap.invite_text)
                                                            .monospace()
                                                            .strong()
                                                            .size(if is_direct {
                                                                direct_font_size
                                                            } else {
                                                                17.5
                                                            })
                                                            .color(palette.text),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&snap.invite_text);
                                            },
                                        );
                                    });
                                let copy_lbl = if copied_recently {
                                    lang.t("Скопировано!", "Copied!")
                                } else if is_direct {
                                    lang.t("Копировать", "Copy")
                                } else {
                                    lang.t("Копировать код", "Copy Code")
                                };
                                if primary_button(ui, copy_lbl, Vec2::new(copy_w, 34.0)).clicked() {
                                    ctx.copy_text(snap.invite_text.clone());
                                    ctx.data_mut(|d| {
                                        d.insert_temp(last_copied_code_id, snap.invite_text.clone());
                                        d.insert_temp(copied_id, Instant::now());
                                    });
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if danger_button(
                                            ui,
                                            lang.t("Выйти", "Leave"),
                                            Vec2::new(leave_w, 34.0),
                                        )
                                        .clicked()
                                        {
                                            pending_action = Some(SwfUiAction::Leave);
                                        }
                                    },
                                );
                            },
                        );
                    });

                // Footer + Diagnostics moved below `if active { ... } else { ... }` so Error
                // and post-disconnect diagnostic reports remain accessible!
            } else {
                // Disconnected state: two balanced equal-height action pods (Create Room | Join by Code)
                // Account for 1px Frame stroke on each side (+2px per pod) so pods align flush with the header input.
                let avail_w = ui.available_width().max(480.0);
                let gap = 12.0;
                let left_w = ((avail_w - gap) * 0.43).floor().clamp(210.0, 420.0);
                let right_w = (avail_w - gap - left_w).max(240.0);
                let pod_margin = egui::Margin::symmetric(14, 12);
                let left_inner_w = (left_w - 30.0).max(160.0);
                let right_inner_w = (right_w - 30.0).max(200.0);
                let join_w = if lang.is_en() { 84.0 } else { 116.0 };
                let field_w = (right_inner_w - join_w - 8.0).max(108.0);
                let has_code = !swf_last_invite.trim().is_empty();

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;

                    egui::Frame::new()
                        .fill(pod_fill)
                        .stroke(pod_stroke)
                        .corner_radius(CornerRadius::same(R_CONTAINER))
                        .inner_margin(pod_margin)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(left_inner_w);
                                ui.set_max_width(left_inner_w);
                                ui.label(text_semibold(
                                    lang.t("Новая комната", "New Room"),
                                    13.0,
                                    palette.text,
                                ));
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(lang.t(
                                        "Код скопируется в буфер сразу",
                                        "Code copies to clipboard right away",
                                    ))
                                    .size(11.5)
                                    .color(palette.muted),
                                );
                                ui.add_space(10.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(left_inner_w, 32.0),
                                    egui::Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    ),
                                    |ui| {
                                        if primary_button(
                                            ui,
                                            lang.t("Создать комнату", "Create Room"),
                                            Vec2::new(left_inner_w, 32.0),
                                        )
                                        .clicked()
                                        {
                                            pending_action = Some(SwfUiAction::CreateRoom);
                                        }
                                    },
                                );
                            });
                        });

                    egui::Frame::new()
                        .fill(pod_fill)
                        .stroke(pod_stroke)
                        .corner_radius(CornerRadius::same(R_CONTAINER))
                        .inner_margin(pod_margin)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(right_inner_w);
                                ui.set_max_width(right_inner_w);
                                ui.label(text_semibold(
                                    lang.t("Подключиться к другу", "Join a Friend"),
                                    13.0,
                                    palette.text,
                                ));
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(lang.t(
                                        "Введите 6-значный код комнаты",
                                        "Enter the 6-char room code",
                                    ))
                                    .size(11.5)
                                    .color(palette.muted),
                                );
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let resp = styled_text_input(
                                        ui,
                                        &mut swf_last_invite,
                                        lang.t("Например, K7M9P2", "e.g. K7M9P2"),
                                        field_w,
                                        32.0,
                                        true,
                                        None,
                                    );
                                    if resp.changed() {
                                        changed_cfg = true;
                                    }
                                    let enter_pressed = resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    let join_clicked = if has_code {
                                        primary_button(
                                            ui,
                                            lang.t("Подключиться", "Join"),
                                            Vec2::new(join_w, 32.0),
                                        )
                                        .clicked()
                                    } else {
                                        secondary_button(
                                            ui,
                                            lang.t("Подключиться", "Join"),
                                            Vec2::new(join_w, 32.0),
                                        )
                                        .clicked()
                                    };
                                    if join_clicked || enter_pressed {
                                        pending_action = Some(SwfUiAction::JoinAuto);
                                    }
                                });
                            });
                        });
                });
            }

            let has_diag_data = active
                || snap.state == SwfConnState::Error
                || snap.error.is_some()
                || action_err.is_some()
                || has_diag_events
                || diag_summary.reconnect_count > 0
                || diag_summary.tx_dropped > 0
                || diag_summary.rx_filtered > 0
                || diag_summary.rx_buffered > 0
                || diag_summary.sync_req_sent > 0
                || diag_summary.sync_req_rx > 0;

            if has_diag_data {
                let mut diag_copy_report: Option<String> = None;
                let missing_any_overlay = snap.state == SwfConnState::Connected
                    && ((swf_sync_map && !master_map_on)
                        || (swf_sync_hex && !master_hex_on)
                        || (swf_sync_perks && !master_tp_on));
                let has_diag_warn = diag_summary.tx_dropped > 0
                    || diag_summary.rx_overlay_off > 0
                    || snap.state == SwfConnState::Error
                    || snap.error.is_some()
                    || missing_any_overlay;

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if !last_event_note.is_empty() {
                        let note_max_w = (ui.available_width() - 210.0).max(80.0);
                        ui.add_sized(
                            [note_max_w, 18.0],
                            egui::Label::new(
                                RichText::new(format!(
                                    "{}: {}",
                                    lang.t("Последнее событие", "Last sync"),
                                    last_event_note
                                ))
                                .size(11.0)
                                .color(palette.secondary),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&last_event_note);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let diag_lbl = if show_diag {
                            lang.t("Скрыть лог", "Hide Log")
                        } else if has_diag_warn {
                            lang.t("Диагностика !", "Diagnostics !")
                        } else {
                            lang.t("Диагностика", "Diagnostics")
                        };
                        if secondary_button(ui, diag_lbl, Vec2::new(0.0, 22.0)).clicked() {
                            show_diag = !show_diag;
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("TX {} · RX {}", snap.tx_count, snap.rx_count))
                                .monospace()
                                .size(10.5)
                                .color(palette.muted),
                        );
                    });
                });

                if show_diag {
                    if let Some(ref diag) = diag_full {
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(pod_fill)
                            .stroke(pod_stroke)
                            .corner_radius(CornerRadius::same(R_CONTROL))
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let ep = if diag.endpoint_label.is_empty() {
                                        "—"
                                    } else {
                                        diag.endpoint_label.as_str()
                                    };
                                    let rtt = snap
                                        .rtt_ms
                                        .map_or_else(|| "—".to_string(), |ms| format!("{ms}ms"));
                                    ui.label(
                                        RichText::new(ep)
                                            .monospace()
                                            .size(10.4)
                                            .color(palette.text),
                                    );
                                    ui.label(
                                        RichText::new(format!("· RTT {rtt}"))
                                            .monospace()
                                            .size(10.4)
                                            .color(palette.text),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}: {match_phase_label}",
                                            lang.t("Фаза", "Phase")
                                        ))
                                        .monospace()
                                        .size(10.4)
                                        .color(palette.text),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}: {}",
                                            lang.t("Переподкл.", "Rec"),
                                            diag.summary.reconnect_count
                                        ))
                                        .monospace()
                                        .size(10.4)
                                        .color(palette.text),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let yn = |b: bool| if b { "ON" } else { "OFF" };
                                    ui.label(
                                        RichText::new(format!(
                                            "{}: {}(M:{} H:{}) {}(M:{} H:{})",
                                            lang.t("Сканирование", "Scan"),
                                            lang.t("лок.", "loc"),
                                            yn(local_caps.0),
                                            yn(local_caps.1),
                                            lang.t("тим.", "rem"),
                                            yn(has_map_peer),
                                            yn(has_hex_peer),
                                        ))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.muted),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}({}:{} {}:{})",
                                            lang.t("Порчи", "Hex"),
                                            lang.t("лок.", "loc"),
                                            yn(local_hex_active),
                                            lang.t("всего", "any"),
                                            yn(remote_hex_active),
                                        ))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.muted),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}({}/12, {}/3, HUD:{}/4)",
                                            lang.t("Перки", "Perks"),
                                            tp_hud_summary.0,
                                            tp_hud_summary.1,
                                            tp_hud_summary.2,
                                        ))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.muted),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}:{} {}:{} {}:{}",
                                            lang.t("Потери", "Drop"),
                                            diag.summary.tx_dropped,
                                            lang.t("Пропущено", "Skip"),
                                            diag.summary.rx_filtered,
                                            lang.t("Буфер", "Buf"),
                                            diag.summary.rx_buffered,
                                        ))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.muted),
                                    );
                                });
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    let resync_lbl = if manual_resync_cooling {
                                        lang.t("Запрос отправлен…", "Sync requested…")
                                    } else {
                                        lang.t("Пересинхронизировать", "Resync now")
                                    };
                                    let resync_clicked = ui
                                        .add_enabled_ui(
                                            snap.state == SwfConnState::Connected
                                                && !manual_resync_cooling,
                                            |ui| secondary_button(ui, resync_lbl, Vec2::new(0.0, 24.0)),
                                        )
                                        .inner
                                        .clicked();
                                    if resync_clicked {
                                        pending_action = Some(SwfUiAction::RequestResync);
                                    }
                                    let copy_diag_lbl = if diag_copied_recently {
                                        lang.t("Отчёт скопирован!", "Report Copied!")
                                    } else {
                                        lang.t("Скопировать отчёт", "Copy Report")
                                    };
                                    if secondary_button(ui, copy_diag_lbl, Vec2::new(0.0, 24.0))
                                        .clicked()
                                    {
                                        let in_match_members = snap.members.iter().filter(|m| m.in_match).count();
                                        let mut rep = String::with_capacity(1024);
                                        rep.push_str(&format!(
                                            "SWF Diagnostics | mode={:?} state={:?} room={} ep={} rtt={:?} members={}/4(m={})\n",
                                            snap.mode,
                                            snap.state,
                                            mask_room_code(&snap.room_code),
                                            redact_report_text(&diag.endpoint_label, &snap.room_code),
                                            snap.rtt_ms,
                                            snap.members.len(),
                                            in_match_members
                                        ));
                                        if let Some(ref err) = snap.error {
                                            rep.push_str(&format!(
                                                "error={}\n",
                                                redact_report_text(err, &snap.room_code)
                                            ));
                                        }
                                        rep.push_str(&format!(
                                            "phase={match_phase_code} overlays(map={},hex={},tp={}) sync(map={},hex={},perks={},chase={},pins={},econ={}) caps(loc={:?},rem=({},{}))\n",
                                            master_map_on,
                                            master_hex_on,
                                            master_tp_on,
                                            swf_sync_map,
                                            swf_sync_hex,
                                            swf_sync_perks,
                                            swf_sync_chase,
                                            pin_ui.sync_pins,
                                            swf_economy_mode,
                                            local_caps,
                                            has_map_peer,
                                            has_hex_peer
                                        ));
                                        rep.push_str(&format!(
                                            "counts: tx={} rx={} rec={} drop={} skip={} ov_off={} buf={} sync_tx={} sync_rx={} hex(loc={},any={}) perks({}/12,{}/3,hud={}/4)\n",
                                            snap.tx_count,
                                            snap.rx_count,
                                            diag.summary.reconnect_count,
                                            diag.summary.tx_dropped,
                                            diag.summary.rx_filtered,
                                            diag.summary.rx_overlay_off,
                                            diag.summary.rx_buffered,
                                            diag.summary.sync_req_sent,
                                            diag.summary.sync_req_rx,
                                            local_hex_active,
                                            remote_hex_active,
                                            tp_hud_summary.0,
                                            tp_hud_summary.1,
                                            tp_hud_summary.2
                                        ));
                                        for ev in &diag.events {
                                            rep.push_str(&format!(
                                                "{} [{}] {} · {}\n",
                                                format_diag_elapsed(ev.elapsed_ms),
                                                ev.dir.tag(),
                                                ev.kind,
                                                redact_report_text(&ev.detail, &snap.room_code)
                                            ));
                                        }
                                        diag_copy_report = Some(rep);
                                    }
                                });
                                if !diag.events.is_empty() {
                                    ui.add_space(6.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("swf_diag_events_scroll")
                                        .max_height(130.0)
                                        .stick_to_bottom(true)
                                        .show(ui, |ui| {
                                            for ev in &diag.events {
                                                let col = match ev.dir {
                                                    SwfDiagDir::Rx => palette.status_ok,
                                                    SwfDiagDir::Tx => palette.secondary,
                                                    SwfDiagDir::Sys => palette.muted,
                                                    SwfDiagDir::Skip => {
                                                        if ev.detail.contains("overlay OFF") {
                                                            palette.status_warn
                                                        } else {
                                                            palette.muted
                                                        }
                                                    }
                                                    SwfDiagDir::Warn => palette.status_warn,
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "{} [{}] {} · {}",
                                                            format_diag_elapsed(ev.elapsed_ms),
                                                            ev.dir.tag(),
                                                            ev.kind,
                                                            ev.detail
                                                        ))
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(col),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        });
                                } else {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(lang.t(
                                            "Событий пока нет — здесь появятся все TX/RX, переподключения и причины фильтрации.",
                                            "No events yet — all TX/RX, reconnects, and filter reasons will appear here.",
                                        ))
                                        .size(10.5)
                                        .color(palette.muted),
                                    );
                                }
                            });
                    }
                }
                if let Some(report) = diag_copy_report {
                    ctx.copy_text(report);
                    ctx.data_mut(|d| {
                        d.insert_temp(diag_copied_id, Instant::now());
                    });
                }
            }
        });

        // ── Card 2: Live Party Roster (when connected) ──
        if snap.state == SwfConnState::Connected {
            ui.add_space(14.0);
            section_label(ui, lang.t("УЧАСТНИКИ ПАТИ", "PARTY MEMBERS"));
            surface_card(ui, |ui| {
                let now = Instant::now();
                let roster_refs: Vec<&str> =
                    snap.members.iter().map(|m| m.peer_id.as_str()).collect();
                for (i, m) in snap.members.iter().enumerate() {
                    if i > 0 {
                        row_divider(ui);
                    }
                    ui.horizontal(|ui| {
                        let active_chase = m.is_active_chase(now);
                        let dot_col = if active_chase {
                            if palette.quiet {
                                palette.status_ok
                            } else {
                                Color32::from_rgb(255, 118, 86)
                            }
                        } else if palette.quiet {
                            palette.status_idle
                        } else {
                            palette.status_ok
                        };
                        status_dot(ui, dot_col);
                        let [pr, pg, pb] = player_color_for_peer(&m.peer_id, &roster_refs);
                        let (sw_rect, sw_resp) =
                            ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                        ui.painter().circle_filled(
                            sw_rect.center(),
                            4.0,
                            Color32::from_rgb(pr, pg, pb),
                        );
                        sw_resp.on_hover_text(lang.t(
                            "Цвет меток этого игрока на карте",
                            "This player's map marker color",
                        ));
                        let mut title = m.nick.clone();
                        if m.is_local {
                            title.push_str(lang.t(" (вы)", " (you)"));
                        }
                        if m.is_host {
                            title.push_str(lang.t(" · хост", " · host"));
                        }
                        ui.label(text_medium(&title, 12.8, palette.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if active_chase {
                                let txt = format!(
                                    "{} {}",
                                    lang.t("В ПОГОНЕ", "IN CHASE"),
                                    format_chase_mm_ss(m.live_chase_sec(now))
                                );
                                ui.label(
                                    RichText::new(txt)
                                        .monospace()
                                        .strong()
                                        .size(12.0)
                                        .color(if palette.quiet {
                                            palette.status_ok
                                        } else {
                                            Color32::from_rgb(255, 148, 112)
                                        }),
                                );
                            } else if let Some(last) = m.last_chase_sec {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        lang.t("Посл. погоня", "Last chase"),
                                        format_chase_mm_ss(last)
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.muted),
                                );
                            } else {
                                ui.label(
                                    RichText::new(lang.t("Готов", "Ready"))
                                        .size(11.5)
                                        .color(palette.muted),
                                );
                            }
                        });
                    });
                }
            });
        }

        // ── Card 3: Sync Subsystems & Performance (Compact toggle chip bar + Economy Mode) ──
        ui.add_space(14.0);
        section_label(
            ui,
            lang.t("СИНХРОНИЗАЦИЯ И ПРОИЗВОДИТЕЛЬНОСТЬ", "SYNC & PERFORMANCE"),
        );
        settings_group(ui, |ui| {
            let all_sync_on = swf_sync_map
                && swf_sync_hex
                && swf_sync_perks
                && swf_sync_chase
                && pin_ui.sync_pins;
            ui.horizontal(|ui| {
                ui.label(text_medium(
                    lang.t("Что синхронизируется с пати", "Synced with party"),
                    13.2,
                    palette.text,
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !all_sync_on
                        && reset_icon_button(
                            ui,
                            lang.t(
                                "Включить все 5 каналов синхронизации",
                                "Enable all 5 sync channels",
                            ),
                        )
                    {
                        swf_sync_map = true;
                        swf_sync_hex = true;
                        swf_sync_perks = true;
                        swf_sync_chase = true;
                        pin_ui.sync_pins = true;
                        changed_cfg = true;
                    }
                    let enabled_cnt = [
                        swf_sync_map,
                        swf_sync_hex,
                        swf_sync_perks,
                        swf_sync_chase,
                        pin_ui.sync_pins,
                    ]
                    .into_iter()
                    .filter(|&b| b)
                    .count();
                    ui.label(
                        RichText::new(format!("{enabled_cnt}/5"))
                            .monospace()
                            .size(11.5)
                            .color(palette.muted),
                    );
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                let sync_items: [(&str, &str, &mut bool); 5] = [
                    (
                        lang.t("Карта", "Map"),
                        lang.t(
                            "Кто первым задетектил карту — открывает её всем (у каждого схема его автора)",
                            "First teammate to detect the map shares it with everyone (using each player's own creator)",
                        ),
                        &mut swf_sync_map,
                    ),
                    (
                        lang.t("Порчи (Hex)", "Hexes"),
                        lang.t(
                            "Порча, замеченная одним игроком, мгновенно отображается у всей пати",
                            "Any Hex detected by one teammate appears immediately for the whole party",
                        ),
                        &mut swf_sync_hex,
                    ),
                    (
                        lang.t("Перки (Tab)", "Perks (Tab)"),
                        lang.t(
                            "Достаточно одному игроку нажать Tab — слоты автоматически разложатся у всех",
                            "Only one teammate needs to press Tab — perks remap onto everyone's HUD slots",
                        ),
                        &mut swf_sync_perks,
                    ),
                    (
                        lang.t("Погони (Pablo)", "Chases (Pablo)"),
                        lang.t(
                            "Отправляет начало/конец вашей погони и показывает, кто сейчас в погоне",
                            "Shares when your chase starts/ends and displays who is currently being chased",
                        ),
                        &mut swf_sync_chase,
                    ),
                    (
                        lang.t("Метки на карте", "Map Pins"),
                        lang.t(
                            "Мгновенно синхронизирует метки на карте между всеми участниками пати",
                            "Instantly syncs tactical map pins across all party members",
                        ),
                        &mut pin_ui.sync_pins,
                    ),
                ];
                for (name, tip, val) in sync_items {
                    let lbl = if *val {
                        format!("✓ {name}")
                    } else {
                        name.to_owned()
                    };
                    let full_tip = if *val {
                        tip.to_owned()
                    } else {
                        format!("{tip}{}", lang.t(" · По умолчанию: Вкл", " · Default: On"))
                    };
                    if filter_chip(ui, *val, &lbl).on_hover_text(full_tip).clicked() {
                        *val = !*val;
                        changed_cfg = true;
                    }
                }
            });
            row_divider(ui);
            if setting_toggle_row_reset(
                ui,
                lang.t(
                    "Эконом-режим гостя (меньше OCR Карты и Порч)",
                    "Guest Economy Mode (Reduced Map & Hex OCR)",
                ),
                Some(lang.t(
                    "Пропускает фоновый OCR карты и порч, пока сканирует тиммейт; личные порчи всё равно определяются",
                    "Skips background Map & Hex OCR while a teammate scans; personal Hexes are still detected",
                )),
                None,
                &mut swf_economy_mode,
                false,
            ) {
                changed_cfg = true;
            }
            if swf_economy_mode && snap.state == SwfConnState::Connected {
                let active_econ = (swf_sync_map && has_map_peer)
                    || (swf_sync_hex && has_hex_peer);
                ui.add_space(4.0);
                if active_econ {
                    ui.label(
                        RichText::new(lang.t(
                            "✓ Эконом-режим активен: OCR карты и фоновый OCR порч пропущены (персональные порчи отслеживаются).",
                            "✓ Economy Mode active: Map & idle Hex OCR skipped (personal Hexes still tracked).",
                        ))
                        .size(11.0)
                        .color(palette.status_ok),
                    );
                } else if snap.members.len() > 1 {
                    ui.label(
                        RichText::new(lang.t(
                            "⚠ У остальных в пати тоже включён эконом-режим (или выключен детектор) — локальный OCR остаётся активен автоматически.",
                            "⚠ All peers also have Economy Mode on (or detectors off) — local OCR stays active automatically.",
                        ))
                        .size(11.0)
                        .color(palette.status_warn),
                    );
                }
            }
            if snap.state == SwfConnState::Connected {
                let missing_map = swf_sync_map && !master_map_on;
                let missing_hex = swf_sync_hex && !master_hex_on;
                let missing_tp = swf_sync_perks && !master_tp_on;
                if missing_map || missing_hex || missing_tp {
                    let mut names: Vec<&str> = Vec::with_capacity(3);
                    if missing_map {
                        names.push(lang.t("Карта", "Map"));
                    }
                    if missing_hex {
                        names.push(lang.t("Порчи (Pablo)", "Hexes (Pablo)"));
                    }
                    if missing_tp {
                        names.push(lang.t("Перки тиммейтов", "Teammate Perks"));
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "⚠ {}: {}",
                                lang.t(
                                    "Входящие события не отобразятся — выключены оверлеи",
                                    "Incoming sync hidden — master overlays are OFF"
                                ),
                                names.join(", ")
                            ))
                            .size(11.0)
                            .color(palette.status_warn),
                        );
                        if secondary_button(ui, lang.t("Включить", "Enable"), Vec2::new(0.0, 22.0))
                            .clicked()
                        {
                            pending_action = Some(SwfUiAction::EnableMissingOverlays {
                                map: missing_map,
                                hex: missing_hex,
                                tp: missing_tp,
                            });
                            changed_cfg = true;
                            overlays_dirty = true;
                        }
                    });
                }
            }
        });

        // ── Card 4: Party Mini-Overlay Settings ──
        ui.add_space(14.0);
        let force_open_swf_ov = has_glass_section_request(ctx, &["swf_overlay"]);
        glass_section(ui, "swf_overlay");
        section_label(ui, lang.t("МИНИ-ОВЕРЛЕЙ ПАТИ", "PARTY MINI-OVERLAY"));
        settings_group(ui, |ui| {
            if setting_toggle_row(
                ui,
                lang.t(
                    "Показывать мини-оверлей пати поверх игры",
                    "Show Party mini-overlay over game",
                ),
                Some(lang.t(
                    "Компактная плашка пати и погонь тиммейтов (двигается в «Позиции» и «Редактор HUD»)",
                    "Compact party status & live chase pill (draggable in Move HUD / HUD Editor)",
                )),
                None,
                &mut swf_party_enabled,
            ) {
                overlays_dirty = true;
                changed_cfg = true;
            }
            row_divider(ui);
            let (swf_pos_custom, show_swf_undo) = {
                let s = self.shared.read_or_recover();
                (
                    s.cfg.is_overlay_position_custom(OverlayPosSlot::SwfParty),
                    s.reset_undo_restores_slot(s.cfg.active_profile, OverlayPosSlot::SwfParty),
                )
            };
            let confirming_swf_pos = !self.topbar_tools.reset_pos_open
                && self.topbar_tools.pending_reset_confirm
                    == Some(PendingPositionReset::Single(OverlayPosSlot::SwfParty));
            let swf_pos_hint = if confirming_swf_pos {
                Some(lang.t(
                    "Сбросить позицию мини-оверлея? Предыдущую раскладку можно вернуть в 1 клик.",
                    "Reset mini-overlay position? You can restore the previous layout in 1 click.",
                ))
            } else if !swf_pos_custom && show_swf_undo {
                Some(lang.t(
                    "Позиция сброшена — можно вернуть всю предыдущую раскладку",
                    "Position reset — you can restore the full previous layout",
                ))
            } else {
                None
            };
            setting_row(
                ui,
                lang.t("Позиция мини-оверлея", "Mini-Overlay Position"),
                swf_pos_hint,
                None,
                |ui| {
                    if confirming_swf_pos {
                        if secondary_button(ui, lang.t("Отмена", "Cancel"), Vec2::new(0.0, 26.0))
                            .clicked()
                        {
                            swf_pos_cancel = true;
                        }
                        if danger_button(ui, lang.t("Подтвердить", "Confirm"), Vec2::new(0.0, 26.0))
                            .clicked()
                        {
                            swf_pos_confirm = true;
                        }
                    } else if !swf_pos_custom && show_swf_undo {
                        if secondary_button(
                            ui,
                            lang.t("↩ Вернуть раскладку", "↩ Restore Layout"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                        {
                            swf_pos_restore = true;
                        }
                    } else {
                        ui.add_enabled_ui(swf_pos_custom, |ui| {
                            if secondary_button(
                                ui,
                                lang.t("Сбросить позицию", "Reset Pos"),
                                Vec2::new(0.0, 26.0),
                            )
                            .on_disabled_hover_text(lang.t(
                                "Позиция уже по умолчанию",
                                "Position is already at default",
                            ))
                            .clicked()
                            {
                                swf_pos_req = true;
                            }
                        });
                    }
                },
            );
            row_divider(ui);
            let swf_ov_summary = format!("{swf_party_scale}% · {swf_party_opacity}%");
            disclosure_row(
                ui,
                "swf_party_appearance",
                lang.t("Масштаб и прозрачность", "Scale & opacity"),
                Some(&swf_ov_summary),
                false,
                force_open_swf_ov,
                |ui| {
                    setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                        if clean_slider(ui, &mut swf_party_scale, 70..=160, "%", 160.0)
                            | reset_value_button(ui, &mut swf_party_scale, 100, "100%")
                        {
                            overlays_dirty = true;
                            changed_cfg = true;
                        }
                    });
                    row_divider(ui);
                    setting_row(ui, lang.t("Прозрачность", "Opacity"), None, None, |ui| {
                        if clean_slider(ui, &mut swf_party_opacity, 35..=100, "%", 160.0)
                            | reset_value_button(ui, &mut swf_party_opacity, 95, "95%")
                        {
                            overlays_dirty = true;
                            changed_cfg = true;
                        }
                    });
                },
            );
        });

        // ── Card 5: Interactive Tactical Map Pins ──
        ui.add_space(14.0);
        let force_open_swf_pins = has_glass_section_request(ctx, &["swf_map_pins"]);
        glass_section(ui, "swf_map_pins");
        section_label(
            ui,
            lang.t("ИНТЕРАКТИВНЫЕ МЕТКИ НА КАРТЕ", "INTERACTIVE MAP PINS"),
        );
        settings_group(ui, |ui| {
            let preview_hint = lang.t(
                "Открывает карту для установки меток (предпросмотр работает и без игры). Esc закрывает карту.",
                "Opens a tactical map to place pins (preview works without the game). Esc closes it.",
            );
            setting_row(
                ui,
                lang.t("Тактическая карта", "Tactical Map"),
                Some(preview_hint),
                pin_ui.hotkey.as_deref(),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if pin_ui.active_count > 0 {
                        egui::Frame::new()
                            .fill(palette.track)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(7, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        pin_ui.active_count,
                                        lang.t("акт.", "live")
                                    ))
                                    .monospace()
                                    .size(10.8)
                                    .color(palette.status_ok),
                                );
                            });
                    }
                    if pin_ui.own_count > 0
                        && secondary_button(
                            ui,
                            lang.t("Очистить свои", "Clear Mine"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                    {
                        pending_action = Some(SwfUiAction::ClearOwnPins);
                    }
                    let btn_lbl = if pin_ui.tactical_open {
                        lang.t("Закрыть карту", "Close Map")
                    } else {
                        lang.t("Предпросмотр карты", "Preview Map")
                    };
                    if primary_button(ui, btn_lbl, Vec2::new(0.0, 26.0)).clicked() {
                        pending_action = Some(SwfUiAction::ToggleTacticalPreview);
                    }
                },
            );
            row_divider(ui);
            ui.label(
                RichText::new(lang.t(
                    "Типы меток (клавиши 1–7 или колесо мыши)",
                    "Marker types (keys 1–7 or mouse wheel)",
                ))
                .size(11.8)
                .color(palette.secondary),
            );
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (idx, kind) in SwfMapPinKind::ALL.iter().enumerate() {
                    let lbl = format!("{} · {}", idx + 1, kind.label(lang));
                    if filter_chip(ui, pin_ui.selected_kind == *kind, &lbl).clicked() {
                        pin_ui.selected_kind = *kind;
                        pin_kind_changed = true;
                    }
                }
            });
            row_divider(ui);
            setting_row(
                ui,
                lang.t("Режим клавиши", "Hotkey Mode"),
                Some(if pin_ui.hold_mode {
                    lang.t(
                        "Карта открыта, пока зажата клавиша",
                        "Map stays open while holding the key",
                    )
                } else {
                    lang.t(
                        "Повторное нажатие или Esc закрывают карту",
                        "Press again or Esc to close",
                    )
                }),
                None,
                |ui| {
                    if segmented(
                        ui,
                        &mut pin_ui.hold_mode,
                        &[
                            (lang.t("Переключение", "Toggle"), false),
                            (lang.t("Удержание", "Hold"), true),
                        ],
                    ) | reset_value_button(
                        ui,
                        &mut pin_ui.hold_mode,
                        false,
                        lang.t("Переключение", "Toggle"),
                    ) {
                        changed_cfg = true;
                    }
                },
            );
            row_divider(ui);
            if setting_toggle_row_reset(
                ui,
                lang.t(
                    "Закрывать карту сразу после установки метки",
                    "Close map right after placing a pin",
                ),
                Some(lang.t(
                    "Выкл. — можно ставить несколько меток подряд; Вкл. — закрывает после клика",
                    "Off — place multiple pins; On — closes right after one click",
                )),
                None,
                &mut pin_ui.close_on_place,
                false,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row_reset(
                ui,
                lang.t(
                    "Очищать свои метки сразу при открытии карты",
                    "Clear own pins immediately when opening map",
                ),
                Some(lang.t(
                    "Удаляет ваши прошлые метки при нажатии бинда (метки тиммейтов остаются)",
                    "Clears your previous pins on open (teammate pins stay)",
                )),
                None,
                &mut pin_ui.clear_on_open,
                false,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            setting_row(
                ui,
                lang.t("Длительность новых меток", "New Pin Lifetime Mode"),
                Some(if pin_ui.permanent {
                    lang.t(
                        "Метки остаются до конца матча или ручной очистки (ПКМ по метке или «Очистить свои»)",
                        "Pins stay until match end or manual clear (RMB on pin or 'Clear mine')",
                    )
                } else {
                    lang.t(
                        "Исчезают по таймеру (переключается и под картой)",
                        "Expire after timer (also switchable under the map)",
                    )
                }),
                None,
                |ui| {
                    if segmented(
                        ui,
                        &mut pin_ui.permanent,
                        &[
                            (lang.t("Временная", "Temporary"), false),
                            (lang.t("Навсегда", "Permanent"), true),
                        ],
                    ) | reset_value_button(
                        ui,
                        &mut pin_ui.permanent,
                        false,
                        lang.t("Временная", "Temporary"),
                    ) {
                        changed_cfg = true;
                    }
                },
            );
            let sec_suffix = lang.t(" с", " s");
            let def_ttl_i32 = i32::from(DEFAULT_MAP_PIN_TTL_SEC);
            let def_ttl_lbl = lang.t("15 с", "15 s");
            if !pin_ui.permanent {
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Таймер временных меток", "Temporary Pin Timer"),
                    None,
                    None,
                    |ui| {
                        if clean_slider(ui, &mut pin_ui.ttl_sec, 5..=120, sec_suffix, 160.0)
                            | reset_value_button(ui, &mut pin_ui.ttl_sec, def_ttl_i32, def_ttl_lbl)
                        {
                            overlays_dirty = true;
                            changed_cfg = true;
                        }
                    },
                );
            }
            row_divider(ui);
            let pins_adv_summary = format!(
                "{}% · {}: {}% · {}: {}",
                pin_ui.height_pct,
                lang.t("Прозр.", "Opacity"),
                pin_ui.opacity,
                lang.t("Мини-карта", "Mini-map"),
                if pin_ui.show_mini {
                    lang.t("Вкл", "On")
                } else {
                    lang.t("Выкл", "Off")
                },
            );
            disclosure_row(
                ui,
                "swf_pins_advanced",
                lang.t("Размер, прозрачность и мини-карта", "Size, opacity & mini-map pins"),
                Some(&pins_adv_summary),
                false,
                force_open_swf_pins,
                |ui| {
                    if pin_ui.permanent {
                        setting_row(
                            ui,
                            lang.t("Таймер временных меток", "Temporary Pin Timer"),
                            Some(lang.t(
                                "Используется, когда выбран режим «Временная»",
                                "Used when 'Temporary' mode is selected",
                            )),
                            None,
                            |ui| {
                                if clean_slider(ui, &mut pin_ui.ttl_sec, 5..=120, sec_suffix, 160.0)
                                    | reset_value_button(ui, &mut pin_ui.ttl_sec, def_ttl_i32, def_ttl_lbl)
                                {
                                    overlays_dirty = true;
                                    changed_cfg = true;
                                }
                            },
                        );
                        row_divider(ui);
                    }
                    setting_row(
                        ui,
                        lang.t("Размер карты (высота экрана)", "Map Size (Screen Height)"),
                        None,
                        None,
                        |ui| {
                            if clean_slider(ui, &mut pin_ui.height_pct, 50..=95, "%", 160.0)
                                | reset_value_button(ui, &mut pin_ui.height_pct, 80, "80%")
                            {
                                changed_cfg = true;
                            }
                        },
                    );
                    row_divider(ui);
                    setting_row(
                        ui,
                        lang.t("Прозрачность карты", "Map Opacity"),
                        Some(lang.t(
                            "65% по умолчанию — чтобы замечать скиллчеки и убийцу",
                            "65% default — keeps skill checks and killer visible",
                        )),
                        None,
                        |ui| {
                            if clean_slider(ui, &mut pin_ui.opacity, 25..=100, "%", 160.0)
                                | reset_value_button(ui, &mut pin_ui.opacity, 65, "65%")
                            {
                                changed_cfg = true;
                            }
                        },
                    );
                    row_divider(ui);
                    if setting_toggle_row_reset(
                        ui,
                        lang.t(
                            "Показывать метки на мини-оверлее карты",
                            "Show Pins on Mini Map Overlay",
                        ),
                        Some(lang.t(
                            "Отображает активные метки пати на мини-оверлее карты с учётом поворота",
                            "Renders active party pins on the mini map overlay matching your rotation",
                        )),
                        None,
                        &mut pin_ui.show_mini,
                        true,
                    ) {
                        overlays_dirty = true;
                        changed_cfg = true;
                    }
                },
            );
        });

        // ── Card 6: Optional Advanced Settings (Custom Relay / Direct LAN Host) ──
        ui.add_space(14.0);
        settings_group(ui, |ui| {
            let adv_summary = swf_network_summary(snap.mode, &swf_relay_url, lang);
            disclosure_row(
                ui,
                "swf_advanced_network",
                lang.t(
                    "Дополнительно: свой Relay или прямой хост (LAN / VPN)",
                    "Advanced: custom Relay or Direct Host (LAN / VPN)",
                ),
                Some(adv_summary),
                !swf_relay_url.trim().is_empty() || snap.mode == SwfMode::DirectHost,
                force_open_swf_net,
                |ui| {
                    ui.label(
                        RichText::new(lang.t(
                            "По умолчанию комнаты работают автоматически через встроенный зашифрованный облачный канал (E2EE) по 6-значному коду — ничего настраивать не нужно.",
                            "By default rooms work automatically via built-in E2EE cloud sync using a 6-char code — zero setup required.",
                        ))
                        .size(11.2)
                        .color(palette.muted),
                    );
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(text_medium(
                                lang.t("Свой Relay URL (опционально):", "Custom Relay URL (optional):"),
                                12.0,
                                palette.secondary,
                            ));
                            let field_w = ui.available_width().max(160.0);
                            if styled_text_input(
                                ui,
                                &mut swf_relay_url,
                                "wss://dbd-swf-relay.your-name.workers.dev",
                                field_w,
                                30.0,
                                true,
                                None,
                            )
                            .changed()
                            {
                                changed_cfg = true;
                            }
                        },
                    );
                    ui.add_space(8.0);
                    let mut local_ips: Vec<LocalIpCandidate> = ctx
                        .data(|d| d.get_temp::<Vec<LocalIpCandidate>>(ips_id))
                        .unwrap_or_else(|| {
                            let detected = detect_local_ips();
                            ctx.data_mut(|d| d.insert_temp(ips_id, detected.clone()));
                            detected
                        });
                    let mut selected_ip_idx: usize = ctx
                        .data(|d| d.get_temp::<usize>(ip_idx_id))
                        .unwrap_or(0)
                        .min(local_ips.len().saturating_sub(1));

                    ui.horizontal_wrapped(|ui| {
                        ui.label(text_medium(
                            lang.t("Локальный TCP порт:", "Direct TCP Port:"),
                            12.0,
                            palette.secondary,
                        ));
                        let mut port_val = swf_direct_port as i32;
                        if ui
                            .add(egui::DragValue::new(&mut port_val).range(1024..=65535))
                            .changed()
                        {
                            swf_direct_port = port_val.clamp(1024, 65535) as u16;
                            changed_cfg = true;
                        }
                        if secondary_button(ui, lang.t("По умолчанию", "Default"), Vec2::new(0.0, 24.0))
                            .clicked()
                        {
                            swf_direct_port = SWF_DEFAULT_PORT;
                            changed_cfg = true;
                        }
                        if secondary_button(
                            ui,
                            lang.t("Прямой хост (Radmin / LAN)", "Start Direct Host (VPN / LAN)"),
                            Vec2::new(0.0, 24.0),
                        )
                        .clicked()
                        {
                            let adv_ip = local_ips
                                .get(selected_ip_idx)
                                .map(|c| c.ip.clone())
                                .unwrap_or_else(|| "127.0.0.1".to_string());
                            pending_action = Some(SwfUiAction::StartDirectHost { adv_ip });
                        }
                        if secondary_button(ui, lang.t("Обновить IP", "Refresh IPs"), Vec2::new(0.0, 24.0))
                            .clicked()
                        {
                            local_ips = detect_local_ips();
                            selected_ip_idx = selected_ip_idx.min(local_ips.len().saturating_sub(1));
                            ctx.data_mut(|d| d.insert_temp(ips_id, local_ips.clone()));
                        }
                    });
                    if snap.mode == SwfMode::DirectHost && !local_ips.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (idx, cand) in local_ips.iter().enumerate() {
                                let lbl = format!("{} ({})", lang.t(cand.label_ru, cand.label_en), cand.ip);
                                if filter_chip(ui, idx == selected_ip_idx, &lbl).clicked() {
                                    selected_ip_idx = idx;
                                    pending_action = Some(SwfUiAction::SetAdvertisedIp(cand.ip.clone()));
                                    ctx.data_mut(|d| d.insert_temp(ip_idx_id, idx));
                                }
                            }
                        });
                    }
                    ctx.data_mut(|d| d.insert_temp(ip_idx_id, selected_ip_idx));
                },
            );
        });

        let mut clipboard_copy: Option<(String, bool)> = None;
        let mut resync_sent = false;
        if changed_cfg || overlays_dirty || pin_kind_changed || pending_action.is_some() {
            let mut s = self.shared.write_or_recover();
            if changed_cfg {
                s.cfg.swf_nick = swf_nick;
                s.cfg.swf_last_invite = swf_last_invite;
                s.cfg.swf_relay_url = swf_relay_url;
                s.cfg.swf_direct_port = swf_direct_port;
                s.cfg.swf_sync_map = swf_sync_map;
                s.cfg.swf_sync_hex = swf_sync_hex;
                s.cfg.swf_sync_perks = swf_sync_perks;
                s.cfg.swf_sync_chase = swf_sync_chase;
                s.cfg.swf_sync_pins = pin_ui.sync_pins;
                s.cfg.swf_economy_mode = swf_economy_mode;
                s.cfg.swf_map_ping_hold_mode = pin_ui.hold_mode;
                s.cfg.swf_map_ping_close_on_place = pin_ui.close_on_place;
                s.cfg.swf_map_ping_permanent = pin_ui.permanent;
                s.cfg.swf_map_ping_clear_on_open = pin_ui.clear_on_open;
                s.cfg.swf_map_ping_height_pct = pin_ui.height_pct;
                s.cfg.swf_map_ping_opacity = pin_ui.opacity;
                s.cfg.swf_map_ping_ttl_sec = pin_ui.ttl_sec;
                s.cfg.swf_map_ping_show_mini = pin_ui.show_mini;
                s.cfg.swf_party.enabled = swf_party_enabled;
                s.cfg.swf_party.scale = swf_party_scale;
                s.cfg.swf_party.opacity = swf_party_opacity;
            }
            if pin_kind_changed {
                s.tactical_pin_kind = pin_ui.selected_kind;
            }
            if overlays_dirty {
                s.overlays_dirty = true;
            }
            if let Some(act) = pending_action {
                match act {
                    SwfUiAction::ToggleTacticalPreview => {
                        if s.tactical_map_open {
                            s.tactical_map_request_close = true;
                            s.tactical_map_request_open = None;
                        } else {
                            s.tactical_map_request_open = Some(true);
                            s.tactical_map_request_close = false;
                        }
                    }
                    SwfUiAction::ClearOwnPins => {
                        s.clear_local_map_pins();
                    }
                    SwfUiAction::Leave => {
                        s.swf.leave();
                        s.overlays_dirty = true;
                        action_err = None;
                    }
                    SwfUiAction::CreateRoom => {
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        let relay = s.cfg.swf_relay_url.clone();
                        match s.swf.create_room(&relay, nick) {
                            Ok(code) => {
                                clipboard_copy = Some((code, true));
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::JoinAuto => {
                        let input = s.cfg.swf_last_invite.clone();
                        let relay = s.cfg.swf_relay_url.clone();
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        match s.swf.join_auto(&input, &relay, nick) {
                            Ok(_) => {
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::StartDirectHost { adv_ip } => {
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        let port = s.cfg.swf_direct_port;
                        match s.swf.start_direct_host("0.0.0.0", &adv_ip, port, nick, None) {
                            Ok(invite) => {
                                clipboard_copy = Some((invite, false));
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::SetAdvertisedIp(ip) => {
                        s.swf.set_host_advertised_ip(&ip);
                    }
                    SwfUiAction::RequestResync => {
                        if s.swf.request_room_sync("manual") {
                            resync_sent = true;
                            action_err = None;
                        } else {
                            action_err = Some(
                                lang.t(
                                    "Не удалось отправить запрос синхронизации — проверьте подключение к комнате",
                                    "Failed to send resync request — check room connection",
                                )
                                .to_string(),
                            );
                        }
                    }
                    SwfUiAction::EnableMissingOverlays { map, hex, tp } => {
                        if map {
                            s.cfg.map.enabled = true;
                            s.cfg.map_hidden = false;
                            s.cfg.map_auto_hidden = false;
                            s.match_state.hidden_by_endgame_at = None;
                        }
                        if hex {
                            s.cfg.pablo_hex_tracker = true;
                        }
                        if tp {
                            s.cfg.tp_enabled = true;
                            s.cfg.teammate_perks.enabled = true;
                        }
                        s.overlays_dirty = true;
                    }
                }
            }
        }
        if resync_sent {
            ctx.data_mut(|d| {
                d.insert_temp(manual_resync_id, Instant::now());
            });
        }
        if let Some((text, track_code)) = clipboard_copy {
            ctx.copy_text(text.clone());
            ctx.data_mut(|d| {
                if track_code {
                    d.insert_temp(last_copied_code_id, text);
                }
                d.insert_temp(copied_id, Instant::now());
            });
        }
        ctx.data_mut(|d| {
            d.insert_temp(err_id, action_err);
            d.insert_temp(diag_id, show_diag);
        });
        if changed_cfg {
            self.mark_dirty();
        }
        if swf_pos_confirm {
            self.confirm_position_reset(ctx, lang);
        } else if swf_pos_cancel {
            self.cancel_position_reset();
            ctx.request_repaint();
        } else if swf_pos_restore {
            self.restore_previous_overlay_positions(ctx, lang);
        } else if swf_pos_req {
            self.request_position_reset(
                PendingPositionReset::Single(OverlayPosSlot::SwfParty),
                lang,
            );
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{mask_room_code, redact_ips_for_report, redact_report_text};

    #[test]
    fn swf_report_masks_room_codes_and_direct_ips_while_keeping_broker_hosts() {
        assert_eq!(mask_room_code("K7M9P2"), "******");
        assert_eq!(mask_room_code("H-K7M9P2"), "******");
        assert_eq!(mask_room_code("AB"), "******");
        assert_eq!(mask_room_code(""), "-");
        assert_eq!(
            redact_ips_for_report("TCP 26.10.20.30:37420"),
            "TCP <ip>:37420"
        );
        assert_eq!(
            redact_ips_for_report("connected to [fe80::1]:37420"),
            "connected to [<ip>]:37420"
        );
        assert_eq!(
            redact_ips_for_report("connect failed (26.10.20.30:37420)"),
            "connect failed (<ip>:37420)"
        );
        assert_eq!(
            redact_ips_for_report("peer=26.10.20.30:37420 url=wss://26.10.20.30:443/ws/K7M9P2?token=secret"),
            "peer=<ip>:37420 url=wss://<ip>:443"
        );
        assert_eq!(
            redact_ips_for_report("connected via wss://my-relay.workers.dev:443/ws/K7M9P2?token=abc"),
            "connected via wss://<custom-relay>:443"
        );
        assert_eq!(
            redact_ips_for_report("relay connect failed: Не удалось подключиться к Relay (my-relay.workers.dev): refused"),
            "relay connect failed: Не удалось подключиться к Relay (<custom-relay>): refused"
        );
        assert_eq!(
            redact_ips_for_report("dbdswf://26.10.20.30:37420/K7M9P2"),
            "dbdswf://<redacted>"
        );
        assert_eq!(
            redact_ips_for_report("broker.emqx.io:8883 (TLS)"),
            "broker.emqx.io:8883 (TLS)"
        );
        assert_eq!(
            redact_ips_for_report("broker.hivemq.com:8883 (TLS)"),
            "broker.hivemq.com:8883 (TLS)"
        );
        assert_eq!(
            redact_ips_for_report("Perks 4r (Alice) → bound 12 (3/3, hud=4/4)"),
            "Perks 4r (Alice) → bound 12 (3/3, hud=4/4)"
        );
        assert_eq!(
            redact_report_text("failed room K7M9P2 on my-relay.example.com:443", "K7M9P2"),
            "failed room ****** on <custom-relay>:443"
        );
        // R06: bare IPv6 (including trailing numeric segment & `::`), relative URL path/query
        // credentials, and differently cased / prefixed room codes must all be redacted.
        assert_eq!(
            redact_report_text("peer 2001:db8::1 failed at 2001:db8::", "K7M9P2"),
            "peer <ip> failed at <ip>"
        );
        assert_eq!(
            redact_report_text(
                "GET /ws/K7M9P2?token=secret path=/ws/k7m9p2?auth=12345 room=k7m9p2",
                "K7M9P2"
            ),
            "GET /ws/<redacted>?<redacted> path=/ws/<redacted>?<redacted> room=<redacted>"
        );
        assert_eq!(
            redact_report_text(
                "failover room k7m9p2 and h-k7m9p2 on my-relay.example.com/ws/K7M9P2?sig=xyz",
                "H-K7M9P2"
            ),
            "failover room ****** and ****** on <custom-relay>/ws/<redacted>?<redacted>"
        );
        // R06 round-4/5 edge cases: IP:port?query, standalone token=secret, Authorization: Bearer,
        // bracketed IPv4 `[10.0.0.1]`, schemeless `10.0.0.1:37420/ws/ROOM`, and multiline/tab tokens!
        assert_eq!(
            redact_report_text(
                "10.0.0.1:37420?token=secret\n[2001:db8::1]:37420?auth=abc\ttoken=supersecret (sig=deadbeef)",
                "K7M9P2"
            ),
            "<ip>:37420?<redacted>\n[<ip>]:37420?<redacted>\ttoken=<redacted> (sig=<redacted>)"
        );
        assert_eq!(
            redact_report_text(
                "Authorization: Bearer topsecret [10.0.0.1] 10.0.0.1:37420/ws/ROOM99",
                "K7M9P2"
            ),
            "Authorization: Bearer <redacted> [<ip>] <ip>:37420/ws/<redacted>"
        );
        assert_eq!(
            redact_report_text(
                "Authorization:Bearer topsecret\nCookie: session=abc; sid=private\nCookie:next=https://example.org/; sid=private",
                "K7M9P2"
            ),
            "Authorization:Bearer <redacted>\nCookie: session=<redacted>; sid=<redacted>\nCookie:next=<redacted>; sid=<redacted>"
        );
    }
}
