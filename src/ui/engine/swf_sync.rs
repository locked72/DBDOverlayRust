use std::time::{Duration, Instant};

use super::super::*;
use super::EngineState;
use crate::map_overlay::fold;
use crate::swf::{SwfHexWire, SwfInboundEvent, SwfMapWire};

#[derive(Default)]
pub(in crate::ui) struct SwfSyncTracker {
    was_connected: bool,
    last_session_id: u64,
    known_member_ids: Vec<String>,
    was_confirmed_lobby: bool,
    last_epoch: u64,
    last_pub_map_id: Option<(String, String)>,
    last_pub_hex: Option<(bool, Vec<String>)>,
    last_pub_hex_was_local: bool,
    last_pub_perks_sig: Option<u64>,
    last_checked_tp_rev: Option<(u64, u64)>,
    last_checked_map_path: Option<String>,
    last_pub_chase: Option<(bool, Option<u64>)>,
    last_chase_heartbeat: Option<Instant>,
}

fn map_identity(realm: &str, name_en: &str) -> (String, String) {
    (fold(realm), fold(name_en))
}

impl SwfSyncTracker {
    fn reset_connection(&mut self) {
        self.was_connected = false;
        self.known_member_ids.clear();
        self.was_confirmed_lobby = false;
        self.last_pub_map_id = None;
        self.last_pub_hex = None;
        self.last_pub_hex_was_local = false;
        self.last_pub_perks_sig = None;
        self.last_checked_tp_rev = None;
        self.last_checked_map_path = None;
        self.last_pub_chase = None;
        self.last_chase_heartbeat = None;
    }

    fn reset_match_boundary(&mut self) {
        self.last_pub_map_id = None;
        self.last_pub_hex = None;
        self.last_pub_hex_was_local = false;
        self.last_pub_perks_sig = None;
        self.last_checked_tp_rev = None;
        self.last_checked_map_path = None;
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
        let (caps_need_update, can_scan_map, can_scan_hex, is_connected, session_id, inbound) = {
            let s = shared.read_or_recover();
            let ocr_ready = !s.ocr_initialized
                || !s.ocr_languages.is_empty()
                || (s.ocr_using_builtin
                    && matches!(s.ocr_builtin_status, crate::vision::BuiltinOcrStatus::Ready));
            let can_scan_map = s.cfg.map.enabled
                && s.cfg.map_auto_detect
                && s.cfg.swf_sync_map
                && !s.cfg.swf_economy_mode
                && ocr_ready;
            let can_scan_hex = s.cfg.pablo_hex_tracker
                && s.cfg.swf_sync_hex
                && !s.cfg.swf_economy_mode
                && s.dbd_running
                && !s.match_state.is_confirmed_lobby()
                && ocr_ready;
            let caps_changed = s.swf.local_capabilities() != (can_scan_map, can_scan_hex);
            let connected = s.swf.is_connected();
            let sid = s.swf.session_id();
            let inbound = if connected || self.was_connected {
                s.swf.poll_inbound()
            } else {
                Vec::new()
            };
            (caps_changed, can_scan_map, can_scan_hex, connected, sid, inbound)
        };
        if caps_need_update {
            shared
                .write_or_recover()
                .swf
                .set_local_capabilities(can_scan_map, can_scan_hex);
        }

        if !is_connected {
            if self.was_connected {
                self.reset_connection();
                let mut s = shared.write_or_recover();
                s.hex.clear_remote_hexes();
                s.overlays_dirty = true;
            }
            return;
        }

        if self.was_connected && session_id != self.last_session_id {
            self.reset_connection();
            let mut s = shared.write_or_recover();
            s.hex.clear_remote_hexes();
            s.overlays_dirty = true;
        }

        let just_connected = !self.was_connected;
        self.was_connected = true;
        self.last_session_id = session_id;
        if just_connected {
            // Seed pre-existing stale saved map so joining a lobby doesn't blast yesterday's map
            // to the whole party unless this map was actually recognized during the current match!
            // IMPORTANT: Acquire a single write lock (NEVER hold a read lock while calling write_or_recover!).
            let mut s = shared.write_or_recover();
            self.last_epoch = s.match_state.epoch;
            self.was_confirmed_lobby = s.match_state.is_confirmed_lobby();
            self.known_member_ids = s
                .swf
                .snapshot()
                .members
                .into_iter()
                .filter(|m| !m.is_local)
                .map(|m| m.peer_id)
                .collect();
            if self.was_confirmed_lobby {
                s.swf.clear_local_snapshot();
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
            s.overlays_dirty = true;
        }

        // 1. Apply all inbound SWF events from teammates.
        if !inbound.is_empty() {
            let mut needs_ui_repaint = false;
            for ev in inbound {
                match ev {
                    SwfInboundEvent::MembersChanged => {
                        let mut s = shared.write_or_recover();
                        let cur_ids: Vec<String> = s
                            .swf
                            .snapshot()
                            .members
                            .into_iter()
                            .filter(|m| !m.is_local)
                            .map(|m| m.peer_id)
                            .collect();
                        for prev_id in &self.known_member_ids {
                            if !cur_ids.iter().any(|c| c == prev_id) {
                                s.hex.remove_remote_peer(prev_id);
                            }
                        }
                        self.known_member_ids = cur_ids;
                        s.overlays_dirty = true;
                        needs_ui_repaint = true;
                    }
                    SwfInboundEvent::Map {
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        // Respect both the SWF sync toggle AND the Map overlay master switch.
                        if !s.cfg.swf_sync_map || !s.cfg.map.enabled {
                            continue;
                        }
                        if from_snapshot
                            && s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud()
                        {
                            s.swf.clear_local_snapshot();
                            continue;
                        }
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
                            // Never force-unhide a map the user explicitly hid manually (`Ctrl+H`)
                            // if the incoming update is for the exact same map!
                            let should_unhide = s.cfg.map_hidden
                                && s.cfg.map_auto_show_on_detect
                                && (s.cfg.map_auto_hidden || !same_map);
                            if !same_loaded || should_unhide {
                                let now = Instant::now();
                                // Never wipe an active mid-match player's DS/Hex/Perks/Pablo if a
                                // teammate in Lobby clicked another map manually!
                                if !from_snapshot
                                    && !s.match_state.has_strong_match_hud()
                                    && !s.match_state.map_read_for_match
                                    && s.has_stale_match_state_for_intro()
                                {
                                    if self.last_pub_hex_was_local {
                                        s.swf.publish_hex(SwfHexWire {
                                            active: false,
                                            names: Vec::new(),
                                            sent_ms: 0,
                                        });
                                    }
                                    s.confirm_new_map_intro(now);
                                    // Consume the epoch bump before seeding the map deduplication key.
                                    self.last_epoch = s.match_state.epoch;
                                    self.reset_match_boundary();
                                }
                                if should_unhide {
                                    s.cfg.map_hidden = false;
                                    s.cfg.map_auto_hidden = false;
                                    s.match_state.hidden_by_endgame_at = None;
                                }
                                s.match_state.map_read_for_match = true;
                                s.map_from_startup = false;
                                self.last_pub_map_id = Some(incoming_id);
                                s.ocr_status = format!(
                                    "SWF ({from_nick}): {}",
                                    entry.display_title_for(s.cfg.ui_lang)
                                );
                                s.swf.last_event_note = format!(
                                    "{from_nick} → {}",
                                    entry.overlay_title_for(s.cfg.ui_lang)
                                );
                                if !same_loaded {
                                    request_map(shared, &mut s, entry);
                                }
                                s.overlays_dirty = true;
                                needs_ui_repaint = true;
                            } else {
                                s.match_state.map_read_for_match = true;
                                s.map_from_startup = false;
                                self.last_pub_map_id = Some(incoming_id);
                            }
                        } else if let Some(unavail) = data.unavailable_name {
                            s.match_state.map_read_for_match = true;
                            s.map_from_startup = false;
                            s.show_map_unavailable(&unavail);
                            s.swf.last_event_note = format!("{from_nick} → {unavail}");
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::Hex {
                        from_peer_id,
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        if !s.cfg.swf_sync_hex || !s.cfg.pablo_hex_tracker {
                            continue;
                        }
                        let in_lobby_no_hud = s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud();
                        if in_lobby_no_hud {
                            if from_snapshot {
                                s.swf.clear_local_snapshot();
                                continue;
                            }
                            if data.active {
                                // Ignore live active Hex events from teammates still finishing a match
                                // while we are already back in Lobby (prevents Lobby flash & cleanup spam).
                                continue;
                            }
                        }
                        if !from_snapshot
                            && !from_peer_id.is_empty()
                            && !self.known_member_ids.iter().any(|id| id == &from_peer_id)
                        {
                            self.known_member_ids.push(from_peer_id.clone());
                        }
                        if s.hex
                            .apply_remote_hex_state_from(&from_peer_id, data.active, &data.names)
                        {
                            s.swf.last_event_note = if data.active {
                                let label = if data.names.is_empty() {
                                    "Hex".to_string()
                                } else {
                                    data.names.join(", ")
                                };
                                format!("{from_nick} → {label}")
                            } else {
                                format!("{from_nick} → Hex cleared")
                            };
                            s.overlays_dirty = true;
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::Perks {
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        if !s.cfg.swf_sync_perks || !s.cfg.tp_enabled {
                            continue;
                        }
                        if from_snapshot
                            && s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud()
                        {
                            s.swf.clear_local_snapshot();
                            continue;
                        }
                        if s.tp.apply_swf_perks(&data, &from_nick) {
                            if let Some((sig, _)) = s.tp.export_swf_perks() {
                                self.last_pub_perks_sig = Some(sig);
                            }
                            self.last_checked_tp_rev = Some((s.tp.generation(), s.tp.swf_revision()));
                            s.swf.last_event_note = format!("{from_nick} → Perks");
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

        // 2. Publish local state transitions (Map, Hex, Teammate Perks, Chase) without echo loops.
        //    First check lightweight epoch/lobby/revisions under a read lock (0 heap allocs per tick!)
        //    and only construct wire payloads / base64 perk portraits when state actually changed!
        let (epoch, confirmed_lobby, sync_map, sync_hex, sync_perks, sync_chase) = {
            let s = shared.read_or_recover();
            (
                s.match_state.epoch,
                s.match_state.is_confirmed_lobby(),
                s.cfg.swf_sync_map,
                s.cfg.swf_sync_hex,
                s.cfg.swf_sync_perks,
                s.cfg.swf_sync_chase,
            )
        };

        let entered_lobby = confirmed_lobby && !self.was_confirmed_lobby;
        self.was_confirmed_lobby = confirmed_lobby;
        // Capture whether we held a published local Hex BEFORE `reset_match_boundary()` clears it
        // so returning to Lobby (e.g. dying early in a 3-4 player SWF) can still release our own
        // per-peer Hex entry when at least one remote teammate is actively scanning Hexes!
        let prev_pub_hex_was_local = self.last_pub_hex_was_local;
        let epoch_changed = epoch != self.last_epoch;
        if epoch_changed {
            self.last_epoch = epoch;
            self.reset_match_boundary();
        } else if entered_lobby {
            self.last_pub_map_id = None;
            self.last_checked_map_path = None;
        }

        let s = shared.read_or_recover();
        // Wipe host/peer cached room snapshot on Lobby return or match boundary so late joiners
        // or reconnecting teammates NEVER receive stale previous-match Map/Hex/Perks!
        if epoch_changed || entered_lobby {
            s.swf.clear_local_snapshot();
        }

        if sync_map
            && s.cfg.map.enabled
            && !s.cfg.map_hidden
            && !s.map_from_startup
            && !s.map_requests.pending
        {
            if let Some(m) = s.loaded_map.as_ref() {
                if self.last_checked_map_path.as_deref() != Some(m.file_path.as_str()) {
                    self.last_checked_map_path = Some(m.file_path.clone());
                    let entry = s.map_catalog.by_file_path(&m.file_path);
                    let name_en = entry.map_or_else(|| m.title.clone(), |e| e.name_en.clone());
                    let realm = entry.map_or_default(|e| e.realm.clone());
                    let map_id = map_identity(&realm, &name_en);
                    let already_sent = self.last_pub_map_id.as_ref() == Some(&map_id);
                    // An incoming map already seeds last_pub_map_id. A later
                    // local selection supersedes it, including A -> B -> A.
                    if !already_sent {
                        self.last_pub_map_id = Some(map_id);
                        s.swf.publish_map(SwfMapWire {
                            name_en,
                            name_ru: entry.map_or_default(|e| e.name_ru.clone()),
                            realm,
                            file_path: m.file_path.clone(),
                            unavailable_name: None,
                            sent_ms: 0,
                        });
                    }
                }
            } else {
                self.last_checked_map_path = None;
            }
        } else {
            self.last_checked_map_path = None;
        }

        if sync_hex && s.cfg.pablo_hex_tracker {
            // Publish ONLY locally confirmed Hex state (never echo or re-broadcast a
            // remote-only Hex from another teammate or a previous room!).
            // Compare borrowed `&[&'static str]` directly -> 0 heap allocations in steady state!
            let locally_active = s.hex.is_locally_active();
            let local_slice = s.hex.local_names_slice();
            let in_match_hud = s.match_state.in_match_hud_visible();
            let swf_skip_hex =
                s.cfg.swf_economy_mode && s.cfg.swf_sync_hex && s.swf.has_remote_hex_scanner();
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
            // Broadcast a Hex cleanse when our local Hex expired in-match (including portrait-backed
            // Wesker/Borgo HUD), when Economy Mode handed off scanning, OR when exiting to Lobby /
            // crossing a match boundary (`confirm_new_map_intro` epoch bump)!
            let local_cleanse = self.last_pub_hex_was_local
                && !locally_active
                && !confirmed_lobby
                && (in_match_hud || swf_skip_hex);
            let boundary_release =
                prev_pub_hex_was_local && !locally_active && (confirmed_lobby || epoch_changed);
            if locally_active && changed {
                let local_names: Vec<String> = local_slice.iter().map(|&n| n.to_string()).collect();
                self.last_pub_hex = Some((true, local_names.clone()));
                self.last_pub_hex_was_local = true;
                s.swf.publish_hex(SwfHexWire {
                    active: true,
                    names: local_names,
                    sent_ms: 0,
                });
            } else if local_cleanse || boundary_release {
                self.last_pub_hex = None;
                self.last_pub_hex_was_local = false;
                s.swf.publish_hex(SwfHexWire {
                    active: false,
                    names: Vec::new(),
                    sent_ms: 0,
                });
            } else if !locally_active && confirmed_lobby {
                self.last_pub_hex = None;
                self.last_pub_hex_was_local = false;
            }
        } else if prev_pub_hex_was_local || self.last_pub_hex_was_local {
            // Hex Tracker or SWF Hex sync was disabled (or profile switched) mid-match:
            // release our per-peer Hex slot so teammates don't keep a stuck zombie Hex!
            self.last_pub_hex = None;
            self.last_pub_hex_was_local = false;
            s.swf.publish_hex(SwfHexWire {
                active: false,
                names: Vec::new(),
                sent_ms: 0,
            });
        }

        if sync_perks && s.cfg.tp_enabled {
            let cur_tp_rev = (s.tp.generation(), s.tp.swf_revision());
            if self.last_checked_tp_rev != Some(cur_tp_rev) {
                self.last_checked_tp_rev = Some(cur_tp_rev);
                if let Some((sig, wire)) = s.tp.export_swf_perks() {
                    if self.last_pub_perks_sig != Some(sig) {
                        self.last_pub_perks_sig = Some(sig);
                        s.swf.publish_perks(wire);
                    }
                }
            }
        } else {
            self.last_checked_tp_rev = None;
        }

        if sync_chase {
            let chase_state = if s.cfg.chase_timer.enabled {
                let running = s.chase_timer.running;
                let elapsed_ms = if running {
                    (s.chase_timer.current_sec().max(0.0) * 1000.0).round() as u64
                } else {
                    0
                };
                let last_sec = s.chase_timer.history.first().map(|r| r.total_sec);
                Some((running, elapsed_ms, last_sec))
            } else {
                None
            };
            if let Some((running, elapsed_ms, last_sec)) = chase_state {
                let last_bits = last_sec.map(|v| (v * 10.0).round() as u64);
                let state_changed = self.last_pub_chase != Some((running, last_bits));
                let heartbeat_due = running
                    && self
                        .last_chase_heartbeat
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
                if state_changed || heartbeat_due {
                    self.last_pub_chase = Some((running, last_bits));
                    self.last_chase_heartbeat = running.then(Instant::now);
                    s.swf.publish_chase(running, elapsed_ms, last_sec);
                }
            } else if self.last_pub_chase.is_some_and(|(was_running, _)| was_running) {
                // Pablo was disabled mid-chase: clear remote chase indicator so teammates don't see a stuck timer!
                self.last_pub_chase = None;
                self.last_chase_heartbeat = None;
                s.swf.publish_chase(false, 0, None);
            }
        } else if self.last_pub_chase.is_some_and(|(was_running, _)| was_running) {
            // Chase sync toggle was switched OFF mid-chase: clear remote chase indicator!
            self.last_pub_chase = None;
            self.last_chase_heartbeat = None;
            s.swf.publish_chase(false, 0, None);
        }
    }
}
