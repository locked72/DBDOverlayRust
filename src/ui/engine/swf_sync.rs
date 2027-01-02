use std::time::{Duration, Instant};

use super::super::*;
use super::EngineState;
use crate::map_overlay::fold;
use crate::swf::{SwfDiagDir, SwfHexWire, SwfInboundEvent, SwfMapWire, SwfPerkRowWire, SwfPerksWire};

const DEFERRED_HEX_TTL: Duration = Duration::from_secs(90);
const DEFERRED_PERKS_TTL: Duration = Duration::from_secs(30);
const SYNC_REQ_SEND_COOLDOWN: Duration = Duration::from_secs(3);
const SYNC_REQ_BURST_FLOOR: Duration = Duration::from_millis(300);
const SYNC_REQ_REPLY_COOLDOWN: Duration = Duration::from_secs(2);
const SYNC_RETRY_FIRST_DELAY: Duration = Duration::from_millis(2500);
const SYNC_RETRY_SECOND_DELAY: Duration = Duration::from_millis(4500);
const SCANNER_FG_RECENT_WINDOW: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
struct SyncRetryState {
    reason: &'static str,
    next_at: Instant,
    retries_left: u8,
    need_map: bool,
    need_hex: bool,
    need_perks: bool,
}

#[derive(Default)]
pub(in crate::ui) struct SwfSyncTracker {
    was_connected: bool,
    last_session_id: u64,
    last_conn_gen: u64,
    known_member_ids: Vec<String>,
    known_member_in_match: HashMap<String, bool>,
    was_confirmed_lobby: bool,
    saw_match_hud_this_match: bool,
    last_epoch: u64,
    published_intro_epoch: Option<u64>,
    reconnected_this_match: bool,
    last_pub_map_id: Option<(String, String)>,
    last_pub_unavail_map: Option<String>,
    last_pub_hex: Option<(bool, Vec<String>)>,
    last_pub_hex_was_local: bool,
    last_pub_hex_gen: u64,
    pending_hex_clear: bool,
    seen_room_map_gen: u64,
    new_match_before_map: bool,
    last_room_map_rx_at: Option<Instant>,
    last_remote_intro_rx_at: Option<Instant>,
    pending_intro_snapshot_cleanup: bool,
    last_pub_perks_sig: Option<u64>,
    last_checked_tp_rev: Option<(u64, u64)>,
    last_checked_map_path: Option<String>,
    last_checked_unavail_map: Option<String>,
    last_pub_chase: Option<(bool, u64, Option<u64>)>,
    pending_chase_clear: bool,
    last_chase_heartbeat: Option<Instant>,
    prev_recv_enabled: (bool, bool, bool),
    prev_sync_pins: bool,
    deferred_remote_hexes: Vec<(String, String, Vec<String>, Instant)>,
    deferred_remote_perks: Vec<(String, String, SwfPerksWire, Instant)>,
    pending_swf_perks_from: Option<(String, String, usize, u64)>,
    last_sync_req_sent: Option<(&'static str, Instant)>,
    pending_sync_retry: Option<SyncRetryState>,
    last_sync_reply_by_peer: Vec<(String, Instant)>,
}

fn map_identity(realm: &str, name_en: &str) -> (String, String) {
    (fold(realm), fold(name_en))
}

fn perk_row_is_subset(er: &SwfPerkRowWire, ir: &SwfPerkRowWire) -> bool {
    er.perk_ids
        .iter()
        .enumerate()
        .all(|(i, ep)| ep.is_none() || ir.perk_ids[i] == *ep)
        && er.tab_names.iter().all(|n| ir.tab_names.contains(n))
        && (!er.is_obsession || ir.is_obsession)
        && (er.portrait_q.is_none() || ir.portrait_q == er.portrait_q)
}

fn swf_perks_wire_is_subset(exported: &SwfPerksWire, incoming: &SwfPerksWire) -> bool {
    fn match_rows(
        exp: &[SwfPerkRowWire],
        inc: &[SwfPerkRowWire],
        idx: usize,
        used_mask: u8,
    ) -> bool {
        if idx >= exp.len() {
            return true;
        }
        for (j, ir) in inc.iter().enumerate() {
            if j < 8 && (used_mask & (1 << j)) == 0 && perk_row_is_subset(&exp[idx], ir)
                && match_rows(exp, inc, idx + 1, used_mask | (1 << j))
            {
                return true;
            }
        }
        false
    }
    if exported.rows.len() > incoming.rows.len() {
        return false;
    }
    match_rows(&exported.rows, &incoming.rows, 0, 0)
}

fn swf_perks_richness(wire: &SwfPerksWire) -> (usize, usize) {
    let perks: usize = wire
        .rows
        .iter()
        .flat_map(|r| r.perk_ids.iter().flatten())
        .count();
    (wire.rows.len(), perks)
}

impl SwfSyncTracker {
    #[cfg(test)]
    pub(in crate::ui) fn advance_sync_retry_for_test(&mut self, by: Duration) {
        if let Some(retry) = self.pending_sync_retry.as_mut() {
            retry.next_at = retry.next_at.checked_sub(by).unwrap_or(retry.next_at);
        }
        if let Some((_, at)) = self.last_sync_req_sent.as_mut() {
            *at = at.checked_sub(by).unwrap_or(*at);
        }
    }

    fn reset_connection(&mut self) {
        self.was_connected = false;
        self.last_conn_gen = 0;
        self.known_member_ids.clear();
        self.known_member_in_match.clear();
        self.was_confirmed_lobby = false;
        // Preserve `saw_match_hud_this_match` across same-match reconnects (NEW-08b);
        // only match boundaries and Lobby transitions clear match-HUD evidence!
        self.last_pub_map_id = None;
        self.last_pub_unavail_map = None;
        self.last_pub_hex = None;
        self.last_pub_hex_was_local = false;
        self.last_pub_hex_gen = 0;
        self.last_pub_perks_sig = None;
        self.last_checked_tp_rev = None;
        self.last_checked_map_path = None;
        self.last_checked_unavail_map = None;
        self.last_pub_chase = None;
        self.last_chase_heartbeat = None;
        self.deferred_remote_hexes.clear();
        self.deferred_remote_perks.clear();
        self.pending_swf_perks_from = None;
        self.last_sync_req_sent = None;
        self.pending_sync_retry = None;
        self.last_sync_reply_by_peer.clear();
    }

    fn reset_match_boundary(&mut self) {
        self.saw_match_hud_this_match = false;
        self.published_intro_epoch = None;
        self.reconnected_this_match = false;
        self.last_pub_map_id = None;
        self.last_pub_unavail_map = None;
        self.last_pub_hex = None;
        self.last_pub_hex_was_local = false;
        self.last_pub_hex_gen = 0;
        self.last_pub_perks_sig = None;
        self.last_checked_tp_rev = None;
        self.last_checked_map_path = None;
        self.last_checked_unavail_map = None;
        self.deferred_remote_hexes.clear();
        self.deferred_remote_perks.clear();
        self.pending_swf_perks_from = None;
        self.last_sync_req_sent = None;
        self.pending_sync_retry = None;
    }

    fn arm_sync_retry(&mut self, reason: &'static str, s: &SharedRuntime) {
        let need_map = s.cfg.swf_sync_map
            && s.wants_map_acquisition()
            && !s.match_state.map_read_for_match;
        let need_hex = s.cfg.swf_sync_hex && s.cfg.pablo_hex_tracker && !s.hex.is_active();
        let need_perks = s.cfg.swf_sync_perks && s.cfg.tp_enabled && !s.tp.has_match_perks();
        if !need_map && !need_hex && !need_perks {
            self.pending_sync_retry = None;
            return;
        }
        self.pending_sync_retry = Some(SyncRetryState {
            reason,
            next_at: Instant::now() + SYNC_RETRY_FIRST_DELAY,
            retries_left: 2,
            need_map,
            need_hex,
            need_perks,
        });
    }

    fn note_sync_category_received(&mut self, kind: &str) {
        if let Some(retry) = self.pending_sync_retry.as_mut() {
            match kind {
                "map" => retry.need_map = false,
                "hex" => retry.need_hex = false,
                "perks" => retry.need_perks = false,
                _ => {}
            }
            if !retry.need_map && !retry.need_hex && !retry.need_perks {
                self.pending_sync_retry = None;
            }
        }
    }

    fn maybe_send_sync_req(&mut self, swf: &crate::swf::SwfManager, reason: &'static str) -> bool {
        if let Some((prev_reason, at)) = self.last_sync_req_sent {
            let min_gap = if prev_reason == reason {
                SYNC_REQ_SEND_COOLDOWN
            } else {
                SYNC_REQ_BURST_FLOOR
            };
            if at.elapsed() < min_gap {
                return false;
            }
        }
        if swf.request_room_sync(reason) {
            self.last_sync_req_sent = Some((reason, Instant::now()));
            true
        } else {
            false
        }
    }

    fn current_hex_match_gen(&self, s: &SharedRuntime, now: Instant) -> u64 {
        let gap_after_room_map = s
            .match_state
            .recent_gap_start(now)
            .is_some_and(|gs| self.last_room_map_rx_at.is_none_or(|rx| rx < gs));
        if self.seen_room_map_gen == 0 || self.new_match_before_map || gap_after_room_map {
            self.seen_room_map_gen.saturating_add(1)
        } else {
            self.seen_room_map_gen
        }
    }

    fn room_intro_active_for_current_match(&self, s: &SharedRuntime, now: Instant) -> bool {
        let gap_after_intro = s
            .match_state
            .recent_gap_start(now)
            .is_some_and(|gs| self.last_remote_intro_rx_at.is_none_or(|rx| rx < gs));
        !self.new_match_before_map
            && !gap_after_intro
            && self.seen_room_map_gen > 0
            && self
                .last_remote_intro_rx_at
                .is_some_and(|at| now.saturating_duration_since(at) < crate::swf::SAME_INTRO_WINDOW)
    }

    fn is_active_in_current_match(&self, s: &SharedRuntime, now: Instant) -> bool {
        s.match_state.in_match_hud_visible()
            || ((self.saw_match_hud_this_match || s.match_state.hud_absent_since().is_some())
                && !s.match_state.is_confirmed_lobby()
                && !s.match_state.hud_absent_for(Duration::from_secs(6), now))
    }

    fn maybe_confirm_missed_endgame_intro(
        &mut self,
        s: &mut SharedRuntime,
        from_snapshot: bool,
        from_intro: bool,
    ) -> bool {
        let now = Instant::now();
        // Never wipe an active mid-match player's DS/Hex/Perks/Pablo on a `SyncReq` reply,
        // manual Lobby map pick, or brief Esc/Tab HUD pause (`is_active_in_current_match`).
        // Only allow missed-endgame cleanup for freshly detected match-intro maps
        // (`from_intro == true`) when the peer is NOT actively in-match AND either
        // `map_read_for_match` is false OR gameplay HUD has been absent >= 6s.
        // In `MatchPhase::Unknown` (before any HUD has been seen), a freshly detected/received
        // pre-map Hex is NOT stale Match 1 state — never wipe it or broadcast `active: false`!
        let has_stale = if matches!(s.match_state.phase, crate::match_state::MatchPhase::Unknown) {
            s.has_non_hex_stale_match_state_for_intro()
        } else {
            s.has_stale_match_state_for_intro()
        };
        let missed_endgame_gap = s.has_recent_new_match_gap(now);
        if !from_snapshot
            && from_intro
            && (missed_endgame_gap
                || (!self.is_active_in_current_match(s, now)
                    && (!s.match_state.map_read_for_match
                        || s.match_state.hud_absent_for(Duration::from_secs(6), now))))
            && has_stale
        {
            let was_lobby = s.match_state.is_confirmed_lobby();
            let prev_hex_release = self.last_pub_hex_was_local || self.pending_hex_clear;
            let saved_hexes = was_lobby.then(|| std::mem::take(&mut self.deferred_remote_hexes));
            let saved_perks = was_lobby.then(|| std::mem::take(&mut self.deferred_remote_perks));
            s.confirm_new_map_intro(now);
            let need_hex_release = prev_hex_release && !s.hex.is_locally_active();
            let hex_released = !need_hex_release
                || s.swf.publish_hex(SwfHexWire {
                    active: false,
                    names: Vec::new(),
                    sent_ms: 0,
                    match_gen: 0,
                });
            // Stale previous-match Perks & Hexes were already cleared synchronously by the
            // transport when `Map { from_intro: true }` arrived — do NOT enqueue a delayed
            // clear here, which could race with fresh Match 2 Perks/Hex arriving before this tick.
            // Consume the epoch bump before seeding the map deduplication key.
            self.last_epoch = s.match_state.epoch;
            self.reset_match_boundary();
            self.saw_match_hud_this_match = s.match_state.in_match_hud_visible();
            if let Some(hexes) = saved_hexes {
                self.deferred_remote_hexes = hexes;
            }
            if let Some(perks) = saved_perks {
                self.deferred_remote_perks = perks;
            }
            if !hex_released {
                self.pending_hex_clear = true;
            }
            return true;
        }
        false
    }

    fn apply_inbound_map(
        &mut self,
        shared: &Arc<RwLock<SharedRuntime>>,
        s: &mut SharedRuntime,
        from_nick: &str,
        data: SwfMapWire,
        from_snapshot: bool,
        advanced_gen: bool,
    ) -> bool {
        let diag_on = s.cfg.diag_log_enabled;
        let epoch = s.match_state.epoch;
        let mini_overlay_on = s.cfg.map.enabled;
        let matched = s
            .map_catalog
            .match_swf_map(
                &data.name_en,
                &data.name_ru,
                &data.realm,
                &data.file_path,
                &s.cfg.map_creator,
                &s.cfg.map_autodetect_creators,
            )
            .cloned();
        if let Some(entry) = matched {
            let incoming_id = map_identity(&entry.realm, &entry.name_en);
            let current_id = s.loaded_map.as_ref().map(|m| {
                let cur_e = s.map_catalog.by_file_path(&m.file_path);
                map_identity(
                    cur_e.map_or("", |e| e.realm.as_str()),
                    cur_e.map_or(m.title.as_str(), |e| e.name_en.as_str()),
                )
            });
            let same_map = current_id.as_ref() == Some(&incoming_id);
            let same_loaded = s
                .loaded_map
                .as_ref()
                .is_some_and(|m| m.file_path == entry.file_path);
            // Prevent live non-intro map updates (e.g. `SyncReq` reply) from undoing
            // `map_auto_hidden` while sitting in confirmed Lobby!
            let in_lobby_auto_hidden = s.match_state.is_confirmed_lobby()
                && !s.match_state.has_strong_match_hud()
                && s.cfg.map_auto_hidden;
            let allow_auto_unhide = mini_overlay_on && (!in_lobby_auto_hidden || data.from_intro);
            // Never force-unhide a map the user explicitly hid manually (`Ctrl+H`)
            // if the incoming update is for the exact same map!
            let should_unhide = mini_overlay_on
                && s.cfg.map_hidden
                && s.cfg.map_auto_show_on_detect
                && allow_auto_unhide
                && (s.cfg.map_auto_hidden || !same_map);
            let now_map = Instant::now();
            let map_source = if data.from_intro && !from_snapshot {
                MatchMapSource::Confirmed
            } else {
                MatchMapSource::SwfUnconfirmed
            };
            // Always run missed-endgame cleanup BEFORE checking `same_loaded` so consecutive
            // matches on the exact same map still wipe Match 1's stale Hex/DS/Perks/Pablo!
            let confirmed_intro =
                self.maybe_confirm_missed_endgame_intro(s, from_snapshot, data.from_intro);
            let pending_gap = s.is_new_match_intro(now_map);
            if (!s.match_state.is_confirmed_lobby() || map_source == MatchMapSource::Confirmed)
                && (map_source == MatchMapSource::Confirmed
                    || !(pending_gap && s.has_stale_match_state_for_intro()))
            {
                let detected_map = s.map_catalog.match_map_name_from_entry(&entry);
                let _ = s.set_current_match_map_with_source(detected_map, map_source);
            }
            if advanced_gen || confirmed_intro {
                s.map_pins.clear_all();
                s.pending_pin_removes.clear();
            }
            if !same_loaded || should_unhide {
                if should_unhide {
                    s.cfg.map_hidden = false;
                    s.cfg.map_auto_hidden = false;
                    s.match_state.hidden_by_endgame_at = None;
                }
                s.match_state.map_read_for_match = true;
                if map_source == MatchMapSource::Confirmed || !pending_gap {
                    s.match_state.map_observed_at = Some(now_map);
                }
                s.map_from_startup = false;
                s.map_from_intro = false;
                s.unavailable_map_name = None;
                self.last_pub_map_id = Some(incoming_id);
                self.last_pub_unavail_map = None;
                self.last_checked_unavail_map = None;
                s.ocr_status = format!(
                    "SWF ({from_nick}): {}",
                    entry.display_title_for(s.cfg.ui_lang)
                );
                if mini_overlay_on {
                    let ov_title = entry.overlay_title_for(s.cfg.ui_lang);
                    s.swf.last_event_note = format!("{from_nick} → {ov_title}");
                }
                s.swf.record_diag(
                    SwfDiagDir::Rx,
                    "map",
                    format!(
                        "Map [{}] ({from_nick}) → applied{}",
                        entry.name_en,
                        if mini_overlay_on { "" } else { " (tactical only)" }
                    ),
                );
                s.diag_log.record_swf(diag_on, epoch, "rx", "map", "applied", 1);
                if !same_loaded {
                    request_map(shared, s, entry);
                }
                s.overlays_dirty = true;
                true
            } else {
                s.match_state.map_read_for_match = true;
                if map_source == MatchMapSource::Confirmed || !pending_gap {
                    s.match_state.map_observed_at = Some(now_map);
                }
                s.map_from_startup = false;
                s.map_from_intro = false;
                self.last_pub_map_id = Some(incoming_id);
                s.swf.record_diag(
                    SwfDiagDir::Rx,
                    "map",
                    format!("Map [{}] ({from_nick}) → already loaded", entry.name_en),
                );
                if confirmed_intro || advanced_gen {
                    s.overlays_dirty = true;
                    true
                } else {
                    false
                }
            }
        } else if let Some(unavail) = data.unavailable_name {
            let now_map = Instant::now();
            let map_source = if data.from_intro && !from_snapshot {
                MatchMapSource::Confirmed
            } else {
                MatchMapSource::SwfUnconfirmed
            };
            let _ = self.maybe_confirm_missed_endgame_intro(s, from_snapshot, data.from_intro);
            let pending_gap = s.is_new_match_intro(now_map);
            if (!s.match_state.is_confirmed_lobby() || map_source == MatchMapSource::Confirmed)
                && (map_source == MatchMapSource::Confirmed
                    || !(pending_gap && s.has_stale_match_state_for_intro()))
            {
                let detected_map = s.map_catalog.match_map_name_from_key(&unavail);
                let _ = s.set_current_match_map_with_source(detected_map, map_source);
            }
            if advanced_gen {
                s.map_pins.clear_all();
                s.pending_pin_removes.clear();
            }
            s.match_state.map_read_for_match = true;
            if map_source == MatchMapSource::Confirmed || !pending_gap {
                s.match_state.map_observed_at = Some(now_map);
            }
            s.map_from_startup = false;
            s.map_from_intro = false;
            self.last_pub_map_id = None;
            self.last_pub_unavail_map = Some(fold(&unavail));
            self.last_checked_unavail_map = Some(unavail.clone());
            s.show_map_unavailable(&unavail);
            if mini_overlay_on {
                s.swf.last_event_note = format!("{from_nick} → {unavail}");
            }
            s.swf.record_diag(
                SwfDiagDir::Rx,
                "map",
                format!("Map [{unavail}] ({from_nick}) → unavailable for local creator"),
            );
            s.diag_log
                .record_swf(diag_on, epoch, "rx", "map", "unavailable", 1);
            true
        } else {
            s.swf.note_rx_filtered(
                "map",
                format!("Map [{}] ({from_nick}) → no catalog match", data.name_en),
            );
            s.diag_log
                .record_swf(diag_on, epoch, "rx", "map", "unmatched", 0);
            false
        }
    }

    fn apply_inbound_hex(
        &mut self,
        s: &mut SharedRuntime,
        from_peer_id: &str,
        from_nick: &str,
        active: bool,
        names: &[String],
        from_snapshot: bool,
    ) -> bool {
        let diag_on = s.cfg.diag_log_enabled;
        let epoch = s.match_state.epoch;
        let label = if active {
            if names.is_empty() {
                "Hex".to_string()
            } else {
                names.join(", ")
            }
        } else {
            "Hex cleared".to_string()
        };
        if s.hex.apply_remote_hex_state_from(from_peer_id, active, names) {
            s.swf.last_event_note = format!("{from_nick} → {label}");
            s.swf.record_diag(
                SwfDiagDir::Rx,
                "hex",
                format!(
                    "{label} ({from_nick}{}) → applied",
                    if from_snapshot { ", snap" } else { "" }
                ),
            );
            s.diag_log.record_swf(
                diag_on,
                epoch,
                "rx",
                "hex",
                if active { "applied" } else { "cleared" },
                names.len(),
            );
            s.overlays_dirty = true;
            true
        } else {
            s.swf.record_diag(
                SwfDiagDir::Rx,
                "hex",
                format!("{label} ({from_nick}) → unchanged/already active"),
            );
            false
        }
    }

    fn apply_inbound_perks(
        &mut self,
        s: &mut SharedRuntime,
        from_peer_id: &str,
        from_nick: &str,
        data: &SwfPerksWire,
        from_snapshot: bool,
    ) -> bool {
        let diag_on = s.cfg.diag_log_enabled;
        let epoch = s.match_state.epoch;
        let rows_in = data.rows.len();
        let (before_perks, before_teammates, _) = s.tp.hud_summary();
        if s.tp.apply_swf_perks(data, from_nick) {
            if let Some((sig, exported)) = s.tp.export_swf_perks() {
                // Only suppress Step 3 re-publish when the merged local state contains no extra
                // unpublished local rows/perks/names beyond what the teammate just sent!
                if swf_perks_wire_is_subset(&exported, data) {
                    self.last_pub_perks_sig = Some(sig);
                    self.last_checked_tp_rev = Some((s.tp.generation(), s.tp.swf_revision()));
                }
            }
            let (assigned_perks, assigned_teammates, hud_slots) = s.tp.hud_summary();
            let tp_swf_rev = s.tp.swf_revision();
            let prev_other_sender = self.pending_swf_perks_from.as_ref().is_some_and(
                |(prev_pid, prev_nick, _, _)| {
                    if !from_peer_id.is_empty() && !prev_pid.is_empty() {
                        prev_pid != from_peer_id
                    } else {
                        prev_nick != from_nick
                    }
                },
            );
            let (pending_pid, pending_label) = if prev_other_sender {
                (String::new(), "SWF".to_string())
            } else {
                (from_peer_id.to_string(), from_nick.to_string())
            };
            let newly_bound =
                assigned_perks > before_perks || assigned_teammates > before_teammates;
            if newly_bound {
                s.swf.last_event_note = format!("{from_nick} → Perks ({assigned_teammates}/3)");
                if !s.tp.all_teammates_assigned() && rows_in > assigned_teammates {
                    self.pending_swf_perks_from =
                        Some((pending_pid, pending_label, assigned_perks, tp_swf_rev));
                } else {
                    self.pending_swf_perks_from = None;
                }
            } else {
                self.pending_swf_perks_from =
                    Some((pending_pid, pending_label, assigned_perks, tp_swf_rev));
                s.swf.last_event_note = format!(
                    "{from_nick} → {}",
                    s.cfg.ui_lang.t("Перки (ожидание HUD)", "Perks (waiting HUD)")
                );
            }
            let detail = if newly_bound {
                format!(
                    "Perks {rows_in}r ({from_nick}{}) → bound {assigned_perks} ({assigned_teammates}/3, hud={hud_slots}/4)",
                    if from_snapshot { ", snap" } else { "" }
                )
            } else {
                format!(
                    "Perks {rows_in}r ({from_nick}{}) → queued, waiting for HUD portraits (hud={hud_slots}/4)",
                    if from_snapshot { ", snap" } else { "" }
                )
            };
            s.swf.record_diag(SwfDiagDir::Rx, "perks", detail);
            s.diag_log.record_swf(
                diag_on,
                epoch,
                "rx",
                "perks",
                if newly_bound { "bound" } else { "pending_hud" },
                assigned_perks,
            );
            s.overlays_dirty = true;
            true
        } else {
            let (assigned_perks, assigned_teammates, _) = s.tp.hud_summary();
            s.swf.record_diag(
                SwfDiagDir::Rx,
                "perks",
                format!(
                    "Perks {rows_in}r ({from_nick}) → unchanged ({assigned_perks} perks, {assigned_teammates}/3)"
                ),
            );
            false
        }
    }
}

impl EngineState {
    pub(super) fn tick_swf_sync(&mut self) {
        self.swf_sync.tick(&self.shared, &self.egui_ctx);
    }
}

impl SwfSyncTracker {
    pub(in crate::ui) fn tick(
        &mut self,
        shared: &Arc<RwLock<SharedRuntime>>,
        egui_ctx: &egui::Context,
    ) {
        // Read-first check: 0 write locks and 0 heap allocations in steady-state disconnected OR
        // connected gameplay! Only acquires `write_or_recover()` when capability flags actually changed.
        let (caps_need_update, can_scan_map, can_scan_hex, in_match_presence, is_connected, session_id, conn_gen, inbound) = {
            let s = shared.read_or_recover();
            let ocr_ready = !s.ocr_initialized
                || !s.ocr_languages.is_empty()
                || (s.ocr_using_builtin
                    && matches!(s.ocr_builtin_status, crate::vision::BuiltinOcrStatus::Ready));
            let now_caps = Instant::now();
            let unfocused_too_long = !s.dbd_foreground
                && (s
                    .dbd_unfocused_since
                    .is_some_and(|at| now_caps.saturating_duration_since(at) > SCANNER_FG_RECENT_WINDOW)
                    || s.match_state.unfocused_for(SCANNER_FG_RECENT_WINDOW, now_caps));
            let dbd_fg_recent = !unfocused_too_long;
            // Time-sensitive Map Intro (~10–18s) requires immediate foreground availability so
            // Economy Mode guests never delegate Map Intro to an Alt-Tabbed teammate.
            let can_scan_map = s.wants_map_acquisition()
                && s.cfg.map_auto_detect
                && s.cfg.swf_sync_map
                && !s.cfg.swf_economy_mode
                && s.dbd_running
                && s.dbd_foreground
                && ocr_ready;
            let can_scan_hex = s.cfg.pablo_hex_tracker
                && s.cfg.swf_sync_hex
                && !s.cfg.swf_economy_mode
                && s.dbd_running
                && dbd_fg_recent
                && !s.match_state.is_confirmed_lobby()
                && ocr_ready;
            let in_match_presence = !s.match_state.is_confirmed_lobby();
            let caps_changed =
                s.swf.local_presence() != (can_scan_map, can_scan_hex, in_match_presence);
            let connected = s.swf.is_connected();
            let sid = s.swf.session_id();
            let cgen = s.swf.connection_gen();
            let inbound = if connected || self.was_connected {
                s.swf.poll_inbound()
            } else {
                Vec::new()
            };
            (
                caps_changed,
                can_scan_map,
                can_scan_hex,
                in_match_presence,
                connected,
                sid,
                cgen,
                inbound,
            )
        };
        if caps_need_update {
            shared.write_or_recover().swf.set_local_presence(
                can_scan_map,
                can_scan_hex,
                in_match_presence,
            );
        }

        if !is_connected {
            if self.was_connected {
                self.reset_connection();
                let mut s = shared.write_or_recover();
                s.hex.clear_remote_hexes();
                if s.swf.is_connecting_or_reconnecting() {
                    // Preserve local pins, pending delete retries, and room generation across a
                    // transient reconnect in the SAME room; only clear remote pins until resync.
                    s.map_pins.clear_remote();
                } else {
                    // Findings #6 & #7: Clear live room pins on disconnect so they never leak to a new room!
                    s.map_pins.clear_all();
                    s.pending_pin_removes.clear();
                    s.swf_room_map_gen = 0;
                    self.seen_room_map_gen = 0;
                }
                s.overlays_dirty = true;
            } else if self.last_session_id != 0 {
                let left_after_reconnect = {
                    let s = shared.read_or_recover();
                    !s.swf.is_connecting_or_reconnecting()
                        && (s.swf.session_id() != self.last_session_id
                            || !s.pending_pin_removes.is_empty()
                            || s.swf_room_map_gen != 0)
                };
                if left_after_reconnect {
                    let mut s = shared.write_or_recover();
                    s.map_pins.clear_all();
                    s.pending_pin_removes.clear();
                    s.swf_room_map_gen = 0;
                    s.overlays_dirty = true;
                    self.seen_room_map_gen = 0;
                    self.published_intro_epoch = None;
                    self.reconnected_this_match = false;
                    self.pending_hex_clear = false;
                    self.pending_chase_clear = false;
                    self.new_match_before_map = false;
                    self.last_room_map_rx_at = None;
                    self.last_remote_intro_rx_at = None;
                    self.pending_intro_snapshot_cleanup = false;
                    self.last_session_id = 0;
                }
            }
            return;
        }

        // Any `conn_gen > 1` proves a reconnect inside the same room session, even if the link
        // spent several ticks in `SwfConnState::Reconnecting` (which cleared `self.was_connected`)!
        let session_changed = self.last_session_id != 0 && session_id != self.last_session_id;
        let reconnected_same_room = !session_changed
            && (conn_gen > 1
                || (self.was_connected
                    && session_id == self.last_session_id
                    && conn_gen != self.last_conn_gen));
        if session_changed {
            self.published_intro_epoch = None;
            self.reconnected_this_match = false;
            self.pending_hex_clear = false;
            self.pending_chase_clear = false;
            self.seen_room_map_gen = 0;
            self.new_match_before_map = false;
            self.last_room_map_rx_at = None;
            self.last_remote_intro_rx_at = None;
            self.pending_intro_snapshot_cleanup = false;
        }
        if self.was_connected && (session_id != self.last_session_id || conn_gen != self.last_conn_gen) {
            self.reset_connection();
            let mut s = shared.write_or_recover();
            s.hex.clear_remote_hexes();
            if session_changed {
                s.map_pins.clear_all();
                s.pending_pin_removes.clear();
                s.swf_room_map_gen = 0;
            } else {
                s.map_pins.clear_remote();
            }
            s.overlays_dirty = true;
        }

        let just_connected = !self.was_connected;
        self.was_connected = true;
        self.last_session_id = session_id;
        self.last_conn_gen = conn_gen;
        if just_connected {
            // Seed pre-existing stale saved map so joining a lobby doesn't blast yesterday's map
            // to the whole party unless this map was actually recognized during the current match!
            // IMPORTANT: Acquire a single write lock (NEVER hold a read lock while calling write_or_recover!).
            let mut s = shared.write_or_recover();
            let same_match_epoch = self.last_epoch != 0 && self.last_epoch == s.match_state.epoch;
            let now_conn = Instant::now();
            let recent_hud_pause = s.match_state.hud_absent_since().is_some()
                && !s.match_state.hud_absent_for(Duration::from_secs(6), now_conn);
            self.last_epoch = s.match_state.epoch;
            self.was_confirmed_lobby = s.match_state.is_confirmed_lobby();
            self.saw_match_hud_this_match = s.match_state.in_match_hud_visible()
                || recent_hud_pause
                || (same_match_epoch
                    && self.saw_match_hud_this_match
                    && !s.match_state.is_confirmed_lobby());
            self.prev_recv_enabled = (
                s.cfg.swf_sync_map && s.wants_map_acquisition(),
                s.cfg.swf_sync_hex && s.cfg.pablo_hex_tracker,
                s.cfg.swf_sync_perks && s.cfg.tp_enabled,
            );
            self.prev_sync_pins = s.cfg.swf_sync_pins;
            let snap_members = s.swf.snapshot().members;
            self.known_member_ids = snap_members
                .iter()
                .filter(|m| !m.is_local)
                .map(|m| m.peer_id.clone())
                .collect();
            self.known_member_in_match = snap_members
                .into_iter()
                .filter(|m| !m.is_local)
                .map(|m| (m.peer_id, m.in_match))
                .collect();
            if self.was_confirmed_lobby {
                s.swf.release_lobby_snapshot();
            }
            if !s.match_state.map_read_for_match && !s.map_from_startup {
                self.last_pub_map_id = s.loaded_map.as_ref().map(|m| {
                    let entry = s.map_catalog.by_file_path(&m.file_path);
                    map_identity(
                        entry.map_or("", |e| e.realm.as_str()),
                        entry.map_or(m.title.as_str(), |e| e.name_en.as_str()),
                    )
                });
            }
            if reconnected_same_room {
                self.reconnected_this_match = true;
                if s.match_state.map_read_for_match {
                    self.published_intro_epoch = Some(s.match_state.epoch);
                }
                // Reconcile Hex/Chase that may have cleansed, stopped, or had sharing disabled
                // while offline — independent of current sharing toggles, retried until queued!
                if !s.cfg.swf_sync_hex || !s.cfg.pablo_hex_tracker || !s.hex.is_locally_active() {
                    self.pending_hex_clear = true;
                }
                if !s.cfg.swf_sync_chase || !s.cfg.chase_timer.enabled || !s.chase_timer.running {
                    self.pending_chase_clear = true;
                }
                if !self.was_confirmed_lobby {
                    self.maybe_send_sync_req(&s.swf, "reconnect");
                    self.arm_sync_retry("reconnect_retry", &s);
                    if s.cfg.swf_sync_pins && s.loaded_map.is_some() {
                        // Worker/Host cleared our pins while offline; republish surviving
                        // local pins (especially permanent pins) after flushing any pending removes!
                        s.pending_pin_republish = true;
                    }
                }
            } else {
                // Finding #7: On joining a brand-new room session, purge any pre-existing offline
                // or previous-room pins so they can NEVER be reassigned or broadcast in SyncReq!
                s.map_pins.retain_session(session_id);
                s.pending_pin_removes.clear();
                s.pending_pin_republish = false;
                self.seen_room_map_gen = 0;
                s.swf_room_map_gen = 0;
                self.new_match_before_map = self.was_confirmed_lobby;
                self.last_room_map_rx_at = None;
                self.last_remote_intro_rx_at = None;
                self.pending_intro_snapshot_cleanup = false;
                if s.match_state.map_read_for_match {
                    self.published_intro_epoch = Some(s.match_state.epoch);
                }
                if s.match_state.in_match_hud_visible() {
                    self.maybe_send_sync_req(&s.swf, "late_join_in_match");
                    self.arm_sync_retry("late_join_retry", &s);
                }
            }
            s.overlays_dirty = true;
        }

        // 0.5. Handle match-boundary and Lobby transitions BEFORE applying inbound events so
        //      Match 1 deferred buffers never leak into Match 2 while fresh inbound Lobby events
        //      received on the same tick after entering Lobby are preserved cleanly!
        let (pre_epoch, pre_confirmed_lobby, pre_map_from_intro) = {
            let s = shared.read_or_recover();
            (
                s.match_state.epoch,
                s.match_state.is_confirmed_lobby(),
                s.map_from_intro,
            )
        };
        let entered_lobby = pre_confirmed_lobby && !self.was_confirmed_lobby;
        self.was_confirmed_lobby = pre_confirmed_lobby;

        // Capture whether we held a published local Hex BEFORE `reset_match_boundary()` clears it
        // so returning to Lobby (e.g. dying early in a 3-4 player SWF) can still release our own
        // per-peer Hex entry when teammates remain in-match!
        let prev_pub_hex_was_local = self.last_pub_hex_was_local;
        let epoch_changed = pre_epoch != self.last_epoch;
        if epoch_changed {
            self.last_epoch = pre_epoch;
            self.reset_match_boundary();
        } else if entered_lobby {
            self.saw_match_hud_this_match = false;
            self.last_pub_map_id = None;
            self.last_pub_unavail_map = None;
            self.last_checked_map_path = None;
            self.last_checked_unavail_map = None;
            self.deferred_remote_hexes.clear();
            self.deferred_remote_perks.clear();
            self.pending_swf_perks_from = None;
            self.pending_sync_retry = None;
        }

        // Entering Lobby releases only our own Hex/Chase contribution so an early-dying Host never
        // wipes live teammates' Hexes/Map/Perks. On a local Map Intro epoch bump (`pre_map_from_intro`),
        // arm `pending_intro_snapshot_cleanup` so snapshot cleanup is deferred ONLY when a synced
        // `publish_map(from_intro: true)` is actually queued (otherwise Step 2/3 clears stale
        // Match 1 Map/Perks immediately while preserving current-match Hexes!).
        if entered_lobby {
            self.new_match_before_map = true;
            self.last_remote_intro_rx_at = None;
            self.pending_intro_snapshot_cleanup = false;
            shared.read_or_recover().swf.release_lobby_snapshot();
        } else if epoch_changed && !pre_confirmed_lobby {
            if pre_map_from_intro {
                self.pending_intro_snapshot_cleanup = true;
            } else {
                self.new_match_before_map = true;
                self.last_remote_intro_rx_at = None;
                self.pending_intro_snapshot_cleanup = false;
                shared.read_or_recover().swf.clear_local_snapshot();
            }
        }

        let mut sync_requesters: Vec<String> = Vec::new();

        // 1. Apply all inbound SWF events from teammates.
        if !inbound.is_empty() {
            let mut needs_ui_repaint = false;
            for ev in inbound {
                match ev {
                    SwfInboundEvent::PeerLeft { peer_id } => {
                        self.known_member_ids.retain(|id| id != &peer_id);
                        self.known_member_in_match.remove(&peer_id);
                        self.deferred_remote_hexes.retain(|(id, ..)| id != &peer_id);
                        let mut s = shared.write_or_recover();
                        let changed = s.hex.remove_remote_peer(&peer_id)
                            | s.map_pins.remove_peer(&peer_id);
                        let (roster_ids, _) = s.swf_roster_ids_and_legend();
                        let roster_refs: Vec<&str> = roster_ids.iter().map(String::as_str).collect();
                        let recolored = s.map_pins.recompute_colors(&roster_refs);
                        if changed || recolored {
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::MembersChanged => {
                        let mut s = shared.write_or_recover();
                        let remote_members: Vec<(String, bool)> = s
                            .swf
                            .snapshot()
                            .members
                            .into_iter()
                            .filter(|m| !m.is_local)
                            .map(|m| (m.peer_id, m.in_match))
                            .collect();
                        let cur_ids: Vec<String> =
                            remote_members.iter().map(|(id, _)| id.clone()).collect();
                        for prev_id in &self.known_member_ids {
                            if !cur_ids.iter().any(|c| c == prev_id) {
                                s.hex.remove_remote_peer(prev_id);
                                s.map_pins.remove_peer(prev_id);
                                self.known_member_in_match.remove(prev_id);
                                self.deferred_remote_hexes.retain(|(id, ..)| id != prev_id);
                            }
                        }
                        // Finding #10: Clear a remote peer's pins immediately when that peer
                        // transitions `in_match: true -> false` (returned to Lobby while staying in roster).
                        for (pid, cur_in_match) in &remote_members {
                            let was_in_match =
                                self.known_member_in_match.get(pid).copied().unwrap_or(true);
                            if was_in_match && !*cur_in_match {
                                s.map_pins.remove_peer(pid);
                            }
                            self.known_member_in_match.insert(pid.clone(), *cur_in_match);
                        }
                        self.known_member_ids = cur_ids;
                        let (roster_ids, _) = s.swf_roster_ids_and_legend();
                        let roster_refs: Vec<&str> = roster_ids.iter().map(String::as_str).collect();
                        s.map_pins.recompute_colors(&roster_refs);
                        s.overlays_dirty = true;
                        needs_ui_repaint = true;
                    }
                    SwfInboundEvent::SyncRequested { from_peer_id } => {
                        if !sync_requesters.iter().any(|p| p == &from_peer_id) {
                            sync_requesters.push(from_peer_id);
                        }
                    }
                    SwfInboundEvent::Map {
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        let diag_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        let prev_gen = self.seen_room_map_gen;
                        let incoming_gen = data.match_gen.max(1);
                        let advanced_gen = incoming_gen > prev_gen;
                        // Initial non-intro map sync (0 -> 1) on the same map must NOT wipe pins
                        // placed just before the map broadcast; new match intros or gen > 1 always clear!
                        let clear_pins_for_gen =
                            advanced_gen && (data.from_intro || prev_gen > 0 || incoming_gen > 1);
                        let now_map_rx = Instant::now();
                        self.seen_room_map_gen = prev_gen.max(incoming_gen);
                        s.swf_room_map_gen = self.seen_room_map_gen;
                        if clear_pins_for_gen {
                            s.map_pins.clear_all();
                            s.pending_pin_removes.clear();
                        }
                        self.last_room_map_rx_at = Some(now_map_rx);
                        if !from_snapshot && data.from_intro {
                            self.last_remote_intro_rx_at = Some(now_map_rx);
                            self.new_match_before_map = false;
                        } else if advanced_gen && !s.match_state.is_confirmed_lobby() {
                            self.new_match_before_map = false;
                        }
                        // NEW-08 / NEW-08a: A live `from_intro` Map clears older-generation Hexes
                        // and Perks on the transport. If this peer is ALREADY actively playing the
                        // current match, invalidate Perks dedup and (if our published Hex did not
                        // already carry `>= data.match_gen`) Hex dedup immediately — even when Map
                        // overlay/sync is OFF locally — so Step 3 republishes live Match 2 data!
                        if !from_snapshot && data.from_intro {
                            let active_in_match =
                                self.is_active_in_current_match(&s, Instant::now());
                            if active_in_match
                                || (matches!(
                                    s.match_state.phase,
                                    crate::match_state::MatchPhase::Unknown
                                ) && s.hex.is_locally_active())
                            {
                                if data.match_gen == 0 || self.last_pub_hex_gen < data.match_gen {
                                    self.last_pub_hex = None;
                                    self.last_pub_hex_gen = 0;
                                }
                                if active_in_match {
                                    self.last_pub_perks_sig = None;
                                    self.last_checked_tp_rev = None;
                                }
                            }
                        }
                        if !s.cfg.swf_sync_map {
                            s.swf.note_rx_filtered(
                                "map",
                                format!("Map [{}] ({from_nick}) skipped: SWF map sync OFF", data.name_en),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "map", "skip_sync_off", 0);
                            continue;
                        }
                        if !s.cfg.map.enabled {
                            s.swf.note_rx_overlay_off(
                                "map",
                                format!("Map [{}] ({from_nick}) skipped: Map overlay OFF", data.name_en),
                            );
                            s.swf.last_event_note = format!(
                                "{from_nick} → {}",
                                s.cfg
                                    .ui_lang
                                    .t("Карта (оверлей Карты выкл.)", "Map (Map overlay OFF)")
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "map", "skip_overlay_off", 0);
                            needs_ui_repaint = true;
                            // Finding #5: When tactical map pins are enabled, still acquire the
                            // real match map in the background for Alt+M tactical display WITHOUT
                            // turning on the mini-map HUD overlay!
                            if !s.cfg.swf_sync_pins {
                                let map_source = if data.from_intro && !from_snapshot {
                                    MatchMapSource::Confirmed
                                } else {
                                    MatchMapSource::SwfUnconfirmed
                                };
                                let lobby_non_intro = s.match_state.is_confirmed_lobby()
                                    && map_source != MatchMapSource::Confirmed;
                                if s.cfg.chase_timer.enabled && !lobby_non_intro {
                                    let confirmed_intro = self.maybe_confirm_missed_endgame_intro(
                                        &mut s,
                                        from_snapshot,
                                        data.from_intro,
                                    );
                                    let pending_gap = s.is_new_match_intro(now_map_rx);
                                    if map_source == MatchMapSource::Confirmed
                                        || !(pending_gap && s.has_stale_match_state_for_intro())
                                    {
                                        let detected = s.map_catalog.match_map_name_from_swf(
                                            &data.name_en,
                                            &data.name_ru,
                                            &data.realm,
                                            &data.file_path,
                                            data.unavailable_name.as_deref(),
                                        );
                                        if s.set_current_match_map_with_source(detected, map_source)
                                            && map_source == MatchMapSource::Confirmed
                                        {
                                            s.match_state.map_observed_at = Some(now_map_rx);
                                        }
                                    }
                                    if confirmed_intro {
                                        s.overlays_dirty = true;
                                    }
                                }
                                continue;
                            }
                        }
                        if from_snapshot
                            && s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud()
                        {
                            // Ignore cached welcome-snapshot map while sitting in Lobby (prevents
                            // stale previous-match maps from flashing); when entering a live match
                            // `SyncReq("entered_match")` pulls authoritative in-match state.
                            s.swf.note_rx_filtered(
                                "map",
                                format!("Map [{}] ({from_nick}, snap) skipped in Lobby", data.name_en),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "map", "skip_snap_lobby", 0);
                            continue;
                        }
                        // NEW-09: If a genuine local Match Intro is still pending publication
                        // (e.g. outbound queue was full on the prior tick or async map load is
                        // still in flight), do NOT let an inbound non-intro / snapshot Map clear
                        // `s.map_from_intro` or seed dedup keys before we publish our intro!
                        let local_intro_pending = s.map_from_intro
                            && !s.match_state.is_confirmed_lobby()
                            && !self.reconnected_this_match
                            && self.published_intro_epoch != Some(epoch)
                            && (s.loaded_map.is_some()
                                || s.unavailable_map_name.is_some()
                                || s.map_requests.pending);
                        if local_intro_pending && (from_snapshot || !data.from_intro) {
                            s.swf.note_rx_filtered(
                                "map",
                                format!(
                                    "Map [{}] ({from_nick}) skipped: local match intro pending",
                                    data.name_en
                                ),
                            );
                            s.diag_log.record_swf(
                                diag_on,
                                epoch,
                                "rx",
                                "map",
                                "skip_local_intro_pending",
                                0,
                            );
                            continue;
                        }
                        let applied = self.apply_inbound_map(
                            shared,
                            &mut s,
                            &from_nick,
                            data,
                            from_snapshot,
                            clear_pins_for_gen,
                        );
                        if applied {
                            if !from_snapshot && !s.match_state.is_confirmed_lobby() {
                                self.note_sync_category_received("map");
                            }
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::Hex {
                        from_peer_id,
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        // Always clear stale buffered Hex for this sender on ANY non-snapshot
                        // inbound Hex OR authoritative recovery snapshot cleanse (`!data.active`)!
                        if !from_snapshot || !data.active {
                            let before = self.deferred_remote_hexes.len();
                            self.deferred_remote_hexes
                                .retain(|(id, ..)| id != &from_peer_id);
                            if self.deferred_remote_hexes.len() == before
                                && !data.active
                            {
                                if from_peer_id.is_empty() {
                                    self.deferred_remote_hexes.clear();
                                } else {
                                    self.deferred_remote_hexes
                                        .retain(|(id, ..)| !id.is_empty());
                                }
                            }
                        }
                        let mut s = shared.write_or_recover();
                        let diag_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        if !s.cfg.swf_sync_hex {
                            s.swf.note_rx_filtered(
                                "hex",
                                format!(
                                    "Hex [{}] ({from_nick}) skipped: SWF hex sync OFF",
                                    if data.names.is_empty() { "icon".to_string() } else { data.names.join(", ") }
                                ),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "hex", "skip_sync_off", data.names.len());
                            continue;
                        }
                        if !s.cfg.pablo_hex_tracker {
                            let detail = format!(
                                "Hex [{}] ({from_nick}) skipped: Hex overlay OFF in Pablo",
                                if data.names.is_empty() {
                                    "icon".to_string()
                                } else {
                                    data.names.join(", ")
                                }
                            );
                            if data.active {
                                s.swf.note_rx_overlay_off("hex", detail);
                                s.swf.last_event_note = format!(
                                    "{from_nick} → {}",
                                    s.cfg
                                        .ui_lang
                                        .t("Порча (оверлей Порч выкл.)", "Hex (Hex overlay OFF)")
                                );
                                needs_ui_repaint = true;
                            } else {
                                s.swf.note_rx_filtered("hex", detail);
                            }
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "hex", "skip_overlay_off", data.names.len());
                            continue;
                        }
                        let in_lobby_no_hud = s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud();
                        if in_lobby_no_hud {
                            if from_snapshot {
                                // Skip stale welcome-snapshot Hexes in Lobby; live match spawn
                                // sends `SyncReq("entered_match")` to pull active Hexes cleanly.
                                s.swf.note_rx_filtered(
                                    "hex",
                                    format!(
                                        "Hex [{}] ({from_nick}, snap) skipped in Lobby",
                                        if data.names.is_empty() {
                                            "icon".to_string()
                                        } else {
                                            data.names.join(", ")
                                        }
                                    ),
                                );
                                s.diag_log.record_swf(
                                    diag_on,
                                    epoch,
                                    "rx",
                                    "hex",
                                    "skip_snap_lobby",
                                    0,
                                );
                                continue;
                            }
                            if data.active {
                                // Keep Lobby clean (no Hex flash while in Lobby!), but BUFFER the
                                // teammate's live Hex so if we are on the loading screen / camera
                                // pan and finish loading seconds later, it appears immediately on spawn!
                                let now = Instant::now();
                                if self.deferred_remote_hexes.len() >= 8 {
                                    if let Some((oldest_idx, _)) = self
                                        .deferred_remote_hexes
                                        .iter()
                                        .enumerate()
                                        .min_by_key(|(_, (_, _, _, at))| *at)
                                    {
                                        self.deferred_remote_hexes.remove(oldest_idx);
                                    }
                                }
                                self.deferred_remote_hexes.push((
                                    from_peer_id.clone(),
                                    from_nick.clone(),
                                    data.names.clone(),
                                    now,
                                ));
                                let label = if data.names.is_empty() {
                                    "icon".to_string()
                                } else {
                                    data.names.join(", ")
                                };
                                s.swf.note_rx_buffered(
                                    "hex",
                                    format!("Hex [{label}] ({from_nick}) buffered in Lobby"),
                                );
                                s.diag_log.record_swf(
                                    diag_on,
                                    epoch,
                                    "rx",
                                    "hex",
                                    "buffered_lobby",
                                    data.names.len(),
                                );
                                continue;
                            }
                        }
                        if !from_snapshot && data.active && !s.match_state.is_confirmed_lobby() {
                            self.note_sync_category_received("hex");
                        }
                        if self.apply_inbound_hex(
                            &mut s,
                            &from_peer_id,
                            &from_nick,
                            data.active,
                            &data.names,
                            from_snapshot,
                        ) {
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::HexPruneExcept {
                        keep_peers,
                        republish_local_hex,
                        republish_local_perks,
                    } => {
                        self.deferred_remote_hexes.retain(|(id, ..)| {
                            !id.is_empty() && keep_peers.iter().any(|k| k == id)
                        });
                        let mut s = shared.write_or_recover();
                        // NEW-10: An authoritative DirectHost recovery snapshot means a congested
                        // guest may have missed a live `from_intro: true` Map whose host cleanup
                        // erased all peers' Hex/Perks. If actively in-match, invalidate dedup for
                        // missing local contributions so Step 3 restores them immediately.
                        if self.is_active_in_current_match(&s, Instant::now()) {
                            if republish_local_hex {
                                self.last_pub_hex = None;
                                self.last_pub_hex_gen = 0;
                            }
                            if republish_local_perks {
                                self.last_pub_perks_sig = None;
                                self.last_checked_tp_rev = None;
                            }
                        }
                        if s.hex.retain_remote_peers(&keep_peers) {
                            if !s.hex.is_active() {
                                s.swf.last_event_note = "SWF → Hex cleared".to_string();
                            }
                            s.swf.record_diag(
                                SwfDiagDir::Rx,
                                "hex",
                                format!(
                                    "Hex authoritative prune (keep={}) → updated",
                                    keep_peers.len()
                                ),
                            );
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::Perks {
                        from_peer_id,
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        let diag_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        let in_lobby_no_hud = s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud();
                        if !from_snapshot && !in_lobby_no_hud {
                            let incoming_richness = swf_perks_richness(&data);
                            self.deferred_remote_perks.retain(|(pid, nick, existing, _)| {
                                let same_sender = if !from_peer_id.is_empty() {
                                    pid == &from_peer_id
                                } else {
                                    nick == &from_nick
                                };
                                // Keep a strictly richer buffered scan from the same sender so a
                                // weaker partial scan arriving on the first InMatch tick never
                                // discards an earlier 4-row Lobby scan before Step 2 replays it!
                                !same_sender || swf_perks_richness(existing) > incoming_richness
                            });
                        }
                        if !s.cfg.swf_sync_perks {
                            s.swf.note_rx_filtered(
                                "perks",
                                format!("Perks ({from_nick}) skipped: SWF perks sync OFF"),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "perks", "skip_sync_off", 0);
                            continue;
                        }
                        if !s.cfg.tp_enabled {
                            s.swf.note_rx_overlay_off(
                                "perks",
                                format!("Perks ({from_nick}) skipped: Teammate Perks overlay OFF"),
                            );
                            s.swf.last_event_note = format!(
                                "{from_nick} → {}",
                                s.cfg
                                    .ui_lang
                                    .t("Перки (оверлей Перков выкл.)", "Perks (Perks overlay OFF)")
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "perks", "skip_overlay_off", 0);
                            needs_ui_repaint = true;
                            continue;
                        }
                        if in_lobby_no_hud {
                            if from_snapshot {
                                s.swf.note_rx_filtered(
                                    "perks",
                                    format!(
                                        "Perks {}r ({from_nick}, snap) skipped in Lobby",
                                        data.rows.len()
                                    ),
                                );
                                s.diag_log.record_swf(
                                    diag_on,
                                    epoch,
                                    "rx",
                                    "perks",
                                    "skip_snap_lobby",
                                    0,
                                );
                                continue;
                            }
                            // Purge expired buffered entries BEFORE richness comparison so an
                            // expired rich scan can never suppress a fresh partial scan!
                            self.deferred_remote_perks
                                .retain(|(_, _, _, at)| at.elapsed() <= DEFERRED_PERKS_TTL);
                            // Buffer live perks per sender while in Lobby/loading, preserving the
                            // richest scan from that sender so a weaker partial scan never overwrites
                            // an earlier 4-row scan before match spawn!
                            let same_sender_pos = self.deferred_remote_perks.iter().position(
                                |(pid, nick, ..)| {
                                    if !from_peer_id.is_empty() {
                                        pid == &from_peer_id
                                    } else {
                                        nick == &from_nick
                                    }
                                },
                            );
                            if let Some(idx) = same_sender_pos {
                                if swf_perks_richness(&self.deferred_remote_perks[idx].2)
                                    > swf_perks_richness(&data)
                                {
                                    // Preserve original timestamp so weaker scans cannot extend
                                    // the richer buffered payload's TTL indefinitely.
                                    s.swf.note_rx_buffered(
                                        "perks",
                                        format!(
                                            "Perks {}r ({from_nick}) kept richer buffered scan",
                                            data.rows.len()
                                        ),
                                    );
                                    continue;
                                }
                                self.deferred_remote_perks.remove(idx);
                            } else if self.deferred_remote_perks.len() >= 4 {
                                if let Some((oldest_idx, _)) = self
                                    .deferred_remote_perks
                                    .iter()
                                    .enumerate()
                                    .min_by_key(|(_, (_, _, _, at))| *at)
                                {
                                    self.deferred_remote_perks.remove(oldest_idx);
                                }
                            }
                            s.swf.note_rx_buffered(
                                "perks",
                                format!(
                                    "Perks {}r ({from_nick}) buffered in Lobby",
                                    data.rows.len()
                                ),
                            );
                            s.diag_log.record_swf(
                                diag_on,
                                epoch,
                                "rx",
                                "perks",
                                "buffered_lobby",
                                data.rows.len(),
                            );
                            self.deferred_remote_perks.push((
                                from_peer_id,
                                from_nick,
                                data,
                                Instant::now(),
                            ));
                            continue;
                        }
                        if self.apply_inbound_perks(
                            &mut s,
                            &from_peer_id,
                            &from_nick,
                            &data,
                            from_snapshot,
                        ) {
                            if !from_snapshot && !s.match_state.is_confirmed_lobby() {
                                self.note_sync_category_received("perks");
                            }
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::MapPin {
                        from_peer_id,
                        from_nick,
                        pin,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        let diag_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        if !s.cfg.swf_sync_pins {
                            s.swf.note_rx_filtered(
                                "pin",
                                format!("Pin [{:?}] ({from_nick}) skipped: SWF pin sync OFF", pin.kind),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "pin", "skip_sync_off", 0);
                            continue;
                        }
                        // Finding #6: Reject stale previous-match pins by room-scoped `match_gen`
                        // and canonical `map_id` BEFORE storing or displaying!
                        if self.seen_room_map_gen > 0 && pin.match_gen < self.seen_room_map_gen {
                            s.swf.note_rx_filtered(
                                "pin",
                                format!(
                                    "Pin [{:?}] ({from_nick}) skipped: stale match_gen {} < {}",
                                    pin.kind, pin.match_gen, self.seen_room_map_gen
                                ),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "pin", "skip_stale_gen", 0);
                            continue;
                        }
                        if !pin.map_id.is_empty() {
                            if let Some((local_map_id, _)) = s.loaded_map_pin_context() {
                                if !local_map_id.is_empty()
                                    && !crate::swf::pin_map_ids_compatible(
                                        &local_map_id,
                                        &pin.map_id,
                                    )
                                {
                                    s.swf.note_rx_filtered(
                                        "pin",
                                        format!(
                                            "Pin [{:?}] ({from_nick}) skipped: map_id mismatch ({} != {local_map_id})",
                                            pin.kind, pin.map_id
                                        ),
                                    );
                                    s.diag_log.record_swf(
                                        diag_on,
                                        epoch,
                                        "rx",
                                        "pin",
                                        "skip_wrong_map",
                                        0,
                                    );
                                    continue;
                                }
                            }
                        }
                        let kind = pin.kind;
                        let pin_diag_key = pin.diagram_key.clone();
                        let local_diag_key = s.loaded_diagram_key();
                        let (roster_ids, _) = s.swf_roster_ids_and_legend();
                        let roster_refs: Vec<&str> = roster_ids.iter().map(String::as_str).collect();
                        if s.map_pins.apply_remote_pin(
                            pin,
                            &from_peer_id,
                            &from_nick,
                            session_id,
                            Instant::now(),
                            &roster_refs,
                        ) {
                            let diag_compat = crate::swf::diagram_keys_compatible(
                                &local_diag_key,
                                &pin_diag_key,
                            );
                            s.swf.last_event_note = if diag_compat {
                                format!("{from_nick} → {}", kind.label(s.cfg.ui_lang))
                            } else {
                                format!(
                                    "{from_nick} → {} ({})",
                                    kind.label(s.cfg.ui_lang),
                                    s.cfg
                                        .ui_lang
                                        .t("другая схема карты", "different map layout")
                                )
                            };
                            s.swf.record_diag(
                                SwfDiagDir::Rx,
                                "pin",
                                format!(
                                    "Pin [{kind:?}] ({from_nick}{}) → {}",
                                    if from_snapshot { ", snap" } else { "" },
                                    if diag_compat { "applied" } else { "stored (different diagram)" }
                                ),
                            );
                            s.diag_log
                                .record_swf(diag_on, epoch, "rx", "pin", "applied", 1);
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::MapPinRemove {
                        from_peer_id,
                        pin_id,
                    } => {
                        let mut s = shared.write_or_recover();
                        if s.map_pins.remove_remote_pin(&from_peer_id, &pin_id) {
                            s.swf.record_diag(
                                SwfDiagDir::Rx,
                                "pin",
                                format!(
                                    "Pin remove ({}) → applied",
                                    if pin_id.is_empty() { "all" } else { pin_id.as_str() }
                                ),
                            );
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::MapPinsPruneExcept { keep_pins } => {
                        let mut s = shared.write_or_recover();
                        if s.map_pins.retain_remote_pins(&keep_pins) {
                            s.swf.record_diag(
                                SwfDiagDir::Rx,
                                "pin",
                                format!(
                                    "Pin authoritative prune (keep={}) → updated",
                                    keep_pins.len()
                                ),
                            );
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                }
            }
            if needs_ui_repaint {
                request_ui_repaint_if_visible(egui_ctx);
            }
        }

        // 2. Check Match HUD arrival, mid-match toggle re-enable, bounded SyncReq retry, and buffered replays.
        let (
            confirmed_lobby,
            in_match_hud,
            sync_map,
            sync_hex,
            sync_perks,
            sync_chase,
            sync_pins,
            cur_recv_enabled,
        ) = {
            let s = shared.read_or_recover();
            (
                s.match_state.is_confirmed_lobby(),
                s.match_state.in_match_hud_visible(),
                s.cfg.swf_sync_map,
                s.cfg.swf_sync_hex,
                s.cfg.swf_sync_perks,
                s.cfg.swf_sync_chase,
                s.cfg.swf_sync_pins,
                (
                    s.cfg.swf_sync_map && s.wants_map_acquisition(),
                    s.cfg.swf_sync_hex && s.cfg.pablo_hex_tracker,
                    s.cfg.swf_sync_perks && s.cfg.tp_enabled,
                ),
            )
        };

        let pins_enabled_edge = sync_pins && !self.prev_sync_pins;
        let pins_disabled_edge = !sync_pins && self.prev_sync_pins;
        self.prev_sync_pins = sync_pins;
        if pins_disabled_edge {
            let mut sw = shared.write_or_recover();
            sw.pending_pin_republish = false;
            if sw.map_pins.clear_remote() {
                sw.overlays_dirty = true;
            }
            if !sw.swf.publish_map_pin_remove(String::new()) {
                sw.enqueue_pin_remove_retry(String::new());
            }
        } else if pins_enabled_edge && !confirmed_lobby {
            let mut sw = shared.write_or_recover();
            if sw.loaded_map.is_some() {
                sw.pending_pin_republish = true;
            }
        }

        let recv_enabled_edge = !confirmed_lobby
            && ((cur_recv_enabled.0 && !self.prev_recv_enabled.0)
                || (cur_recv_enabled.1 && !self.prev_recv_enabled.1)
                || (cur_recv_enabled.2 && !self.prev_recv_enabled.2)
                || pins_enabled_edge);
        self.prev_recv_enabled = cur_recv_enabled;

        // Fires once per match upon first `InMatch` HUD arrival (handles `Lobby -> InMatch`,
        // `Lobby -> Unknown -> InMatch` after Map Intro, AND `Unknown -> InMatch` after fresh app
        // start during loading — without refiring on mid-match Esc-menu `HudAbsent -> InMatch`!).
        let entered_match_hud = in_match_hud && !self.saw_match_hud_this_match;
        if entered_match_hud {
            self.saw_match_hud_this_match = true;
            let deferred_hexes = std::mem::take(&mut self.deferred_remote_hexes);
            let mut deferred_perks = std::mem::take(&mut self.deferred_remote_perks);
            deferred_perks.sort_by(|a, b| {
                swf_perks_richness(&b.2)
                    .cmp(&swf_perks_richness(&a.2))
                    .then_with(|| b.3.cmp(&a.3))
            });
            let mut replayed_any = false;
            let mut replayed_hex_count = 0usize;
            {
                let mut s = shared.write_or_recover();
                if s.cfg.swf_sync_hex && s.cfg.pablo_hex_tracker {
                    for (pid, nick, names, at) in deferred_hexes {
                        if at.elapsed() <= DEFERRED_HEX_TTL
                            && self.apply_inbound_hex(&mut s, &pid, &nick, true, &names, false)
                        {
                            replayed_any = true;
                            replayed_hex_count += 1;
                        }
                    }
                }
                if s.cfg.swf_sync_perks && s.cfg.tp_enabled {
                    for (pid, nick, wire, at) in deferred_perks {
                        if at.elapsed() <= DEFERRED_PERKS_TTL
                            && self.apply_inbound_perks(&mut s, &pid, &nick, &wire, false)
                        {
                            replayed_any = true;
                        }
                    }
                }
                if replayed_hex_count > 0 {
                    s.swf.record_diag(
                        SwfDiagDir::Sys,
                        "sync",
                        format!("Lobby → Match: replayed {replayed_hex_count} buffered hex(es)"),
                    );
                }
                self.maybe_send_sync_req(&s.swf, "entered_match");
                self.arm_sync_retry("entered_match_retry", &s);
            }
            if replayed_any {
                request_ui_repaint_if_visible(egui_ctx);
            }
        } else if recv_enabled_edge {
            let s = shared.read_or_recover();
            self.maybe_send_sync_req(&s.swf, "toggle_enabled");
            self.arm_sync_retry("toggle_retry", &s);
        } else if !confirmed_lobby {
            if let Some(retry) = self.pending_sync_retry {
                if Instant::now() >= retry.next_at {
                    let s = shared.read_or_recover();
                    let _ = self.maybe_send_sync_req(&s.swf, retry.reason);
                    if retry.retries_left > 1 {
                        self.pending_sync_retry = Some(SyncRetryState {
                            next_at: Instant::now() + SYNC_RETRY_SECOND_DELAY,
                            retries_left: retry.retries_left - 1,
                            ..retry
                        });
                    } else {
                        self.pending_sync_retry = None;
                    }
                }
            }
        }

        // Update "Perks (waiting HUD)" note & diag log once HUD portraits warm up and bind slots!
        // Verify `swf_revision()` matches so a later local Tab scan clears attribution cleanly.
        if let Some((_, _, baseline_perks, expected_swf_rev)) = self.pending_swf_perks_from.as_ref() {
            let baseline = *baseline_perks;
            let expected_rev = *expected_swf_rev;
            let status_now = {
                let s = shared.read_or_recover();
                if !s.tp.has_match_perks()
                    || confirmed_lobby
                    || s.tp.swf_revision() != expected_rev
                {
                    Some((None, true))
                } else {
                    let summary = s.tp.hud_summary();
                    (summary.0 > baseline)
                        .then_some((Some(summary), s.tp.all_teammates_assigned()))
                }
            };
            if let Some((opt_summary, done)) = status_now {
                if let Some((assigned_perks, assigned_teammates, hud_slots)) = opt_summary {
                    let from_nick = self
                        .pending_swf_perks_from
                        .as_ref()
                        .map(|(_, n, _, _)| n.clone())
                        .unwrap_or_default();
                    if done {
                        self.pending_swf_perks_from = None;
                    } else if let Some((_, _, base, _)) = self.pending_swf_perks_from.as_mut() {
                        *base = assigned_perks;
                    }
                    let mut s = shared.write_or_recover();
                    s.swf.last_event_note =
                        format!("{from_nick} → Perks ({assigned_teammates}/3)");
                    s.swf.record_diag(
                        SwfDiagDir::Rx,
                        "perks",
                        format!(
                            "Perks ({from_nick}) → bound {assigned_perks} ({assigned_teammates}/3, hud={hud_slots}/4) after HUD ready"
                        ),
                    );
                    drop(s);
                    request_ui_repaint_if_visible(egui_ctx);
                } else if done {
                    self.pending_swf_perks_from = None;
                }
            }
        }

        let s = shared.read_or_recover();

        // Publish a genuine fresh Match Intro (`from_intro: true`) BEFORE replying to any
        // simultaneous `SyncReq` on the same tick so transports clear Match 1 state BEFORE
        // sending Match 2 Hex/Perks replies (fixes NEW-06 ordering!).
        let fresh_intro_pending = s.map_from_intro
            && !confirmed_lobby
            && !self.reconnected_this_match
            && self.published_intro_epoch != Some(pre_epoch);
        let allow_map_publish = sync_map
            && s.wants_map_acquisition()
            && (!s.cfg.map_hidden || s.match_state.map_read_for_match || !s.cfg.map.enabled)
            && !s.map_from_startup
            && !s.map_requests.pending;
        let mut published_fresh_intro_this_tick = false;
        let mut fresh_intro_unsent = false;
        if fresh_intro_pending && allow_map_publish {
            let now_pub = Instant::now();
            let intro_gen = if self.room_intro_active_for_current_match(&s, now_pub) {
                self.seen_room_map_gen
            } else {
                self.seen_room_map_gen.saturating_add(1)
            };
            if let Some(m) = s.loaded_map.as_ref() {
                let entry = s.map_catalog.by_file_path(&m.file_path);
                let name_en = entry.map_or_else(|| m.title.clone(), |e| e.name_en.clone());
                let realm = entry.map_or_default(|e| e.realm.clone());
                let map_id = map_identity(&realm, &name_en);
                // NEW-09a: Genuine unpublished intro ALWAYS takes precedence over prior non-intro
                // identity dedup (`last_pub_map_id`), publishing once for `pre_epoch`.
                if s.swf.publish_map(SwfMapWire {
                    name_en,
                    name_ru: entry.map_or_default(|e| e.name_ru.clone()),
                    realm,
                    file_path: m.file_path.clone(),
                    unavailable_name: None,
                    sent_ms: 0,
                    from_intro: true,
                    match_gen: intro_gen,
                }) {
                    self.published_intro_epoch = Some(pre_epoch);
                    self.seen_room_map_gen = intro_gen;
                    self.last_room_map_rx_at = Some(now_pub);
                    self.last_remote_intro_rx_at = None;
                    self.new_match_before_map = false;
                    self.pending_intro_snapshot_cleanup = false;
                    self.last_pub_map_id = Some(map_id);
                    self.last_pub_unavail_map = None;
                    self.last_checked_map_path = Some(m.file_path.clone());
                    self.last_checked_unavail_map = None;
                    // Invalidate Hex/Perks dedup so any Match 2 Hex/Perks published earlier
                    // at an older generation are republished right after intro cleanup!
                    if self.last_pub_hex_gen < intro_gen {
                        self.last_pub_hex = None;
                        self.last_pub_hex_gen = 0;
                    }
                    self.last_pub_perks_sig = None;
                    self.last_checked_tp_rev = None;
                    published_fresh_intro_this_tick = true;
                } else {
                    // NEW-07: Queue full — block non-intro SyncReq replies until the genuine
                    // intro publishes so dedup keys are never poisoned with `from_intro: false`.
                    fresh_intro_unsent = true;
                }
            } else if let Some(unavail) = s.unavailable_map_name.as_ref() {
                let key = fold(unavail);
                if s.swf.publish_map(SwfMapWire {
                    name_en: unavail.clone(),
                    name_ru: String::new(),
                    realm: String::new(),
                    file_path: String::new(),
                    unavailable_name: Some(unavail.clone()),
                    sent_ms: 0,
                    from_intro: true,
                    match_gen: intro_gen,
                }) {
                    self.published_intro_epoch = Some(pre_epoch);
                    self.seen_room_map_gen = intro_gen;
                    self.last_room_map_rx_at = Some(now_pub);
                    self.last_remote_intro_rx_at = None;
                    self.new_match_before_map = false;
                    self.pending_intro_snapshot_cleanup = false;
                    self.last_pub_unavail_map = Some(key);
                    self.last_pub_map_id = None;
                    self.last_checked_unavail_map = Some(unavail.clone());
                    if self.last_pub_hex_gen < intro_gen {
                        self.last_pub_hex = None;
                        self.last_pub_hex_gen = 0;
                    }
                    self.last_pub_perks_sig = None;
                    self.last_checked_tp_rev = None;
                    published_fresh_intro_this_tick = true;
                } else {
                    fresh_intro_unsent = true;
                }
            }
        }

        // If a local Map Intro bumped `epoch` while SWF map sync (or Map overlay) is OFF or no
        // intro publish is actually pending/in-flight, perform snapshot cleanup NOW while
        // preserving current-match Hex contributions (`keep_hex_from_gen = next_gen`) so stale
        // previous-match Perks can never leak to late joiners!
        if self.pending_intro_snapshot_cleanup {
            let intro_publish_in_flight = fresh_intro_pending
                && sync_map
                && s.wants_map_acquisition()
                && (!s.cfg.map_hidden || s.match_state.map_read_for_match || !s.cfg.map.enabled)
                && !s.map_from_startup
                && (s.map_requests.pending || fresh_intro_unsent);
            if !intro_publish_in_flight {
                let now_clean = Instant::now();
                if self.room_intro_active_for_current_match(&s, now_clean) {
                    // A remote teammate already broadcast this match's `from_intro` map (which
                    // cleared stale previous-match state on the transport). Never wipe the active
                    // match's Map, Perks, or Hexes when our local intro OCR finishes afterward!
                    self.pending_intro_snapshot_cleanup = false;
                } else {
                    let next_gen = self.seen_room_map_gen.saturating_add(1);
                    s.swf.clear_local_snapshot_for_new_match(next_gen);
                    self.seen_room_map_gen = next_gen;
                    self.last_room_map_rx_at = Some(now_clean);
                    self.last_remote_intro_rx_at = None;
                    self.new_match_before_map = false;
                    self.pending_intro_snapshot_cleanup = false;
                    if self.last_pub_hex_gen < next_gen {
                        self.last_pub_hex = None;
                        self.last_pub_hex_gen = 0;
                    }
                    self.last_pub_perks_sig = None;
                    self.last_checked_tp_rev = None;
                }
            }
        }

        // Reply to teammates' `SyncReq` if we are actively in-match (never blast stale Lobby data!).
        // Cooldown is tracked PER requesting peer so 3rd/4th teammates spawning within 2s are never starved!
        let now_reply = Instant::now();
        self.last_sync_reply_by_peer
            .retain(|(_, at)| now_reply.saturating_duration_since(*at) < SYNC_REQ_REPLY_COOLDOWN);
        let should_reply = !confirmed_lobby
            && !fresh_intro_unsent
            && sync_requesters.iter().any(|req_id| {
                !self
                    .last_sync_reply_by_peer
                    .iter()
                    .any(|(seen, _)| seen == req_id)
            });
        let mut defer_sync_req_pins = false;
        if should_reply {
            for req_id in sync_requesters {
                if let Some(entry) = self
                    .last_sync_reply_by_peer
                    .iter_mut()
                    .find(|(seen, _)| seen == &req_id)
                {
                    entry.1 = now_reply;
                } else {
                    if self.last_sync_reply_by_peer.len() >= 8 {
                        self.last_sync_reply_by_peer.remove(0);
                    }
                    self.last_sync_reply_by_peer.push((req_id, now_reply));
                }
            }
            let mut replied_parts: Vec<&'static str> = Vec::with_capacity(4);
            if sync_map
                && s.wants_map_acquisition()
                && s.match_state.map_read_for_match
                && !s.map_from_startup
                && !s.map_requests.pending
                && !published_fresh_intro_this_tick
            {
                if let Some(m) = s.loaded_map.as_ref() {
                    let entry = s.map_catalog.by_file_path(&m.file_path);
                    let name_en = entry.map_or_else(|| m.title.clone(), |e| e.name_en.clone());
                    let realm = entry.map_or_default(|e| e.realm.clone());
                    let map_id = map_identity(&realm, &name_en);
                    // SyncReq replies are always catch-up publications (`from_intro: false`) so
                    // they never trigger missed-endgame cleanup on a teammate in a brief menu pause.
                    let reply_gen = self.seen_room_map_gen.max(1);
                    if s.swf.publish_map(SwfMapWire {
                        name_en,
                        name_ru: entry.map_or_default(|e| e.name_ru.clone()),
                        realm,
                        file_path: m.file_path.clone(),
                        unavailable_name: None,
                        sent_ms: 0,
                        from_intro: false,
                        match_gen: reply_gen,
                    }) {
                        // Deduplicate with Step 3 so a map is never published twice in the same tick!
                        self.seen_room_map_gen = self.seen_room_map_gen.max(reply_gen);
                        self.last_pub_map_id = Some(map_id);
                        self.last_pub_unavail_map = None;
                        self.last_checked_map_path = Some(m.file_path.clone());
                        self.last_checked_unavail_map = None;
                        replied_parts.push("map");
                    }
                } else if let Some(unavail) = s.unavailable_map_name.as_ref() {
                    let key = fold(unavail);
                    let reply_gen = self.seen_room_map_gen.max(1);
                    if s.swf.publish_map(SwfMapWire {
                        name_en: unavail.clone(),
                        name_ru: String::new(),
                        realm: String::new(),
                        file_path: String::new(),
                        unavailable_name: Some(unavail.clone()),
                        sent_ms: 0,
                        from_intro: false,
                        match_gen: reply_gen,
                    }) {
                        self.seen_room_map_gen = self.seen_room_map_gen.max(reply_gen);
                        self.last_pub_unavail_map = Some(key);
                        self.last_pub_map_id = None;
                        self.last_checked_unavail_map = Some(unavail.clone());
                        replied_parts.push("map");
                    }
                }
            }
            if sync_hex && s.cfg.pablo_hex_tracker && s.hex.is_locally_active() {
                let local_names: Vec<String> = s
                    .hex
                    .local_names_slice()
                    .iter()
                    .map(|&n| n.to_string())
                    .collect();
                let hex_gen = self.current_hex_match_gen(&s, now_reply);
                if s.swf.publish_hex(SwfHexWire {
                    active: true,
                    names: local_names.clone(),
                    sent_ms: 0,
                    match_gen: hex_gen,
                }) {
                    self.last_pub_hex = Some((true, local_names));
                    self.last_pub_hex_was_local = true;
                    self.last_pub_hex_gen = hex_gen;
                    replied_parts.push("hex");
                }
            }
            if sync_perks && s.cfg.tp_enabled {
                if let Some((sig, wire)) = s.tp.export_swf_perks() {
                    if s.swf.publish_perks(wire) {
                        self.last_pub_perks_sig = Some(sig);
                        self.last_checked_tp_rev = Some((s.tp.generation(), s.tp.swf_revision()));
                        replied_parts.push("perks");
                    }
                }
            }
            if sync_chase && s.cfg.chase_timer.enabled {
                let running = s.chase_timer.running && !confirmed_lobby;
                let last_sec = s.chase_timer.history.first().map(|r| r.total_sec);
                if running || last_sec.is_some() {
                    let elapsed_ms = if running {
                        (s.chase_timer.current_sec().max(0.0) * 1000.0).round() as u64
                    } else {
                        0
                    };
                    if s.swf.publish_chase(running, elapsed_ms, last_sec) {
                        let last_bits = last_sec.map(|v| (v * 10.0).round() as u64);
                        let run_seq = if running { s.chase_timer.session_seq() } else { 0 };
                        self.last_pub_chase = Some((running, run_seq, last_bits));
                        self.last_chase_heartbeat = running.then(Instant::now);
                        replied_parts.push("chase");
                    }
                }
            }
            if s.cfg.swf_sync_pins && s.loaded_map.is_some() {
                if s.pending_pin_removes.is_empty() {
                    let local_pid = s.swf.local_peer_id();
                    let local_pins = s.map_pins.export_local_pins(&local_pid, session_id, now_reply);
                    let mut sent_any_pin = false;
                    for pin in local_pins {
                        if s.swf.publish_map_pin(pin) {
                            sent_any_pin = true;
                        }
                    }
                    if sent_any_pin {
                        replied_parts.push("pins");
                    }
                } else {
                    // Never send newer pins ahead of a queued wildcard/pin removal; flush removes
                    // first in post-write and immediately republish surviving local pins after.
                    defer_sync_req_pins = true;
                }
            }
            if !replied_parts.is_empty() {
                s.swf.record_diag(
                    SwfDiagDir::Sys,
                    "sync",
                    format!("SyncReq reply → {}", replied_parts.join("+")),
                );
            }
        }

        // 3. Publish local state transitions (Map, Hex, Teammate Perks, Chase) without echo loops.
        //    Only commit `last_pub_*` when `publish_*` returns `true` so transient drops retry cleanly!
        if allow_map_publish {
            let send_from_intro = s.map_from_intro
                && !confirmed_lobby
                && !self.reconnected_this_match
                && self.published_intro_epoch != Some(pre_epoch);
            if let Some(m) = s.loaded_map.as_ref() {
                if send_from_intro || self.last_checked_map_path.as_deref() != Some(m.file_path.as_str()) {
                    let entry = s.map_catalog.by_file_path(&m.file_path);
                    let name_en = entry.map_or_else(|| m.title.clone(), |e| e.name_en.clone());
                    let realm = entry.map_or_default(|e| e.realm.clone());
                    let map_id = map_identity(&realm, &name_en);
                    let already_sent = !send_from_intro && self.last_pub_map_id.as_ref() == Some(&map_id);
                    // An incoming map already seeds last_pub_map_id. A later
                    // local selection supersedes it, including A -> B -> A.
                    let now_pub = Instant::now();
                    let map_gen = if send_from_intro {
                        if self.room_intro_active_for_current_match(&s, now_pub) {
                            self.seen_room_map_gen
                        } else {
                            self.seen_room_map_gen.saturating_add(1)
                        }
                    } else {
                        self.seen_room_map_gen.max(1)
                    };
                    if already_sent {
                        self.last_checked_map_path = Some(m.file_path.clone());
                    } else if s.swf.publish_map(SwfMapWire {
                        name_en,
                        name_ru: entry.map_or_default(|e| e.name_ru.clone()),
                        realm,
                        file_path: m.file_path.clone(),
                        unavailable_name: None,
                        sent_ms: 0,
                        from_intro: send_from_intro,
                        match_gen: map_gen,
                    }) {
                        self.seen_room_map_gen = self.seen_room_map_gen.max(map_gen);
                        if send_from_intro {
                            self.published_intro_epoch = Some(pre_epoch);
                            self.seen_room_map_gen = map_gen;
                            self.last_room_map_rx_at = Some(now_pub);
                            self.last_remote_intro_rx_at = None;
                            self.new_match_before_map = false;
                            self.pending_intro_snapshot_cleanup = false;
                            if self.last_pub_hex_gen < map_gen {
                                self.last_pub_hex = None;
                                self.last_pub_hex_gen = 0;
                            }
                            self.last_pub_perks_sig = None;
                            self.last_checked_tp_rev = None;
                        }
                        self.last_pub_map_id = Some(map_id);
                        self.last_pub_unavail_map = None;
                        self.last_checked_map_path = Some(m.file_path.clone());
                        self.last_checked_unavail_map = None;
                    }
                }
            } else {
                self.last_checked_map_path = None;
                if let Some(unavail) = s.unavailable_map_name.as_ref() {
                    if send_from_intro || self.last_checked_unavail_map.as_deref() != Some(unavail.as_str()) {
                        let key = fold(unavail);
                        let now_pub = Instant::now();
                        let map_gen = if send_from_intro {
                            if self.room_intro_active_for_current_match(&s, now_pub) {
                                self.seen_room_map_gen
                            } else {
                                self.seen_room_map_gen.saturating_add(1)
                            }
                        } else {
                            self.seen_room_map_gen.max(1)
                        };
                        if !send_from_intro && self.last_pub_unavail_map.as_deref() == Some(key.as_str()) {
                            self.last_checked_unavail_map = Some(unavail.clone());
                        } else if s.swf.publish_map(SwfMapWire {
                            name_en: unavail.clone(),
                            name_ru: String::new(),
                            realm: String::new(),
                            file_path: String::new(),
                            unavailable_name: Some(unavail.clone()),
                            sent_ms: 0,
                            from_intro: send_from_intro,
                            match_gen: map_gen,
                        }) {
                            self.seen_room_map_gen = self.seen_room_map_gen.max(map_gen);
                            if send_from_intro {
                                self.published_intro_epoch = Some(pre_epoch);
                                self.seen_room_map_gen = map_gen;
                                self.last_room_map_rx_at = Some(now_pub);
                                self.last_remote_intro_rx_at = None;
                                self.new_match_before_map = false;
                                self.pending_intro_snapshot_cleanup = false;
                                if self.last_pub_hex_gen < map_gen {
                                    self.last_pub_hex = None;
                                    self.last_pub_hex_gen = 0;
                                }
                                self.last_pub_perks_sig = None;
                                self.last_checked_tp_rev = None;
                            }
                            self.last_pub_unavail_map = Some(key);
                            self.last_pub_map_id = None;
                            self.last_checked_unavail_map = Some(unavail.clone());
                        }
                    }
                } else {
                    self.last_checked_unavail_map = None;
                }
            }
        } else {
            self.last_checked_map_path = None;
            self.last_checked_unavail_map = None;
        }

        if sync_hex && s.cfg.pablo_hex_tracker {
            // Publish ONLY locally confirmed Hex state (never echo or re-broadcast a
            // remote-only Hex from another teammate or a previous room!).
            // Compare borrowed `&[&'static str]` directly -> 0 heap allocations in steady state!
            let locally_active = s.hex.is_locally_active();
            let local_slice = s.hex.local_names_slice();
            let changed = match self.last_pub_hex.as_ref() {
                Some((prev_act, prev_names)) => {
                    *prev_act != locally_active
                        || prev_names.len() != local_slice.len()
                        || prev_names
                            .iter()
                            .zip(local_slice.iter())
                            .any(|(a, &b)| a.as_str() != b)
                }
                None => true,
            };
            // `local_active` only transitions `true -> false` on confirmed `AbsentWithHud` cleanse
            // or explicit clear/match boundary (never spuriously on `HudAbsent`), so any drop releases
            // our per-peer Hex slot cleanly instead of leaving `last_pub_hex` stuck!
            let local_cleanse = self.last_pub_hex_was_local && !locally_active && !confirmed_lobby;
            let boundary_release =
                prev_pub_hex_was_local && !locally_active && (confirmed_lobby || epoch_changed);
            if locally_active && changed {
                let local_names: Vec<String> = local_slice.iter().map(|&n| n.to_string()).collect();
                let hex_gen = self.current_hex_match_gen(&s, Instant::now());
                if s.swf.publish_hex(SwfHexWire {
                    active: true,
                    names: local_names.clone(),
                    sent_ms: 0,
                    match_gen: hex_gen,
                }) {
                    self.last_pub_hex = Some((true, local_names));
                    self.last_pub_hex_was_local = true;
                    self.last_pub_hex_gen = hex_gen;
                    self.pending_hex_clear = false;
                }
            } else if local_cleanse || boundary_release {
                self.pending_hex_clear = true;
            } else if !locally_active && confirmed_lobby {
                self.last_pub_hex = None;
                self.last_pub_hex_was_local = false;
                self.last_pub_hex_gen = 0;
            }
        } else if prev_pub_hex_was_local || self.last_pub_hex_was_local {
            // Hex Tracker or SWF Hex sync was disabled (or profile switched) mid-match:
            // schedule explicit release so teammates don't keep a stuck zombie Hex!
            self.pending_hex_clear = true;
        }
        if self.pending_hex_clear
            && !(sync_hex && s.cfg.pablo_hex_tracker && s.hex.is_locally_active())
        {
            if s.swf.publish_hex(SwfHexWire {
                active: false,
                names: Vec::new(),
                sent_ms: 0,
                match_gen: 0,
            }) {
                self.pending_hex_clear = false;
                self.last_pub_hex = None;
                self.last_pub_hex_was_local = false;
                self.last_pub_hex_gen = 0;
            }
        }

        if sync_perks && s.cfg.tp_enabled {
            let cur_tp_rev = (s.tp.generation(), s.tp.swf_revision());
            if self.last_checked_tp_rev != Some(cur_tp_rev) {
                if let Some((sig, wire)) = s.tp.export_swf_perks() {
                    if self.last_pub_perks_sig == Some(sig) {
                        self.last_checked_tp_rev = Some(cur_tp_rev);
                    } else if s.swf.publish_perks(wire) {
                        self.last_pub_perks_sig = Some(sig);
                        self.last_checked_tp_rev = Some(cur_tp_rev);
                    }
                } else {
                    self.last_checked_tp_rev = Some(cur_tp_rev);
                }
            }
        } else {
            self.last_checked_tp_rev = None;
        }

        let chase_running_active =
            sync_chase && s.cfg.chase_timer.enabled && s.chase_timer.running && !confirmed_lobby;
        if sync_chase && s.cfg.chase_timer.enabled {
            let running = s.chase_timer.running && !confirmed_lobby;
            let elapsed_ms = if running {
                (s.chase_timer.current_sec().max(0.0) * 1000.0).round() as u64
            } else {
                0
            };
            let last_sec = s.chase_timer.history.first().map(|r| r.total_sec);
            let last_bits = last_sec.map(|v| (v * 10.0).round() as u64);
            let run_seq = if running { s.chase_timer.session_seq() } else { 0 };
            let state_changed = self.last_pub_chase != Some((running, run_seq, last_bits));
            let heartbeat_due = running
                && self
                    .last_chase_heartbeat
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
            if (state_changed || heartbeat_due)
                && s.swf.publish_chase(running, elapsed_ms, last_sec)
            {
                self.last_pub_chase = Some((running, run_seq, last_bits));
                self.last_chase_heartbeat = running.then(Instant::now);
                self.pending_chase_clear = false;
            }
        } else if self.last_pub_chase.is_some_and(|(was_running, _, _)| was_running) {
            // Pablo or Chase sync toggle was switched OFF mid-chase: schedule explicit release!
            self.pending_chase_clear = true;
        }
        if self.pending_chase_clear && !chase_running_active {
            let last_sec = (sync_chase && s.cfg.chase_timer.enabled)
                .then(|| s.chase_timer.history.first().map(|r| r.total_sec))
                .flatten();
            if s.swf.publish_chase(false, 0, last_sec) {
                self.pending_chase_clear = false;
                self.last_pub_chase = if sync_chase && s.cfg.chase_timer.enabled {
                    Some((false, 0, last_sec.map(|v| (v * 10.0).round() as u64)))
                } else {
                    None
                };
                self.last_chase_heartbeat = None;
            }
        }

        // Sync room-scoped `seen_room_map_gen` to `SharedRuntime`, flush queued pin deletions in
        // strict FIFO order BEFORE republishing any surviving local pins (reconnect / backpressure).
        let need_post_write = s.swf_room_map_gen != self.seen_room_map_gen
            || !s.pending_pin_removes.is_empty()
            || s.pending_pin_republish
            || defer_sync_req_pins;
        drop(s);
        if need_post_write {
            let mut sw = shared.write_or_recover();
            sw.swf_room_map_gen = self.seen_room_map_gen;
            if defer_sync_req_pins {
                sw.pending_pin_republish = true;
            }
            if sw.swf.is_connected() {
                sw.flush_pending_pin_removes();
                if sw.pending_pin_republish && sw.pending_pin_removes.is_empty() {
                    if sw.cfg.swf_sync_pins
                        && sw.loaded_map.is_some()
                        && !sw.match_state.is_confirmed_lobby()
                    {
                        let local_pid = sw.swf.local_peer_id();
                        let local_pins =
                            sw.map_pins
                                .export_local_pins(&local_pid, session_id, Instant::now());
                        let mut all_sent = true;
                        for pin in local_pins {
                            if !sw.swf.publish_map_pin(pin) {
                                all_sent = false;
                                break;
                            }
                        }
                        if all_sent {
                            sw.pending_pin_republish = false;
                        }
                    } else {
                        sw.pending_pin_republish = false;
                    }
                }
            }
        }
    }
}
