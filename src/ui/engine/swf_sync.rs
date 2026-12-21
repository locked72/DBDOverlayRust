use std::time::{Duration, Instant};

use super::super::*;
use super::EngineState;
use crate::swf::{SwfHexWire, SwfInboundEvent, SwfMapWire};

#[derive(Default)]
pub(in crate::ui) struct SwfSyncTracker {
    was_connected: bool,
    last_epoch: u64,
    last_pub_map_path: Option<String>,
    last_recv_map_path: Option<String>,
    last_pub_hex: Option<(bool, Vec<String>)>,
    last_pub_perks_sig: Option<u64>,
    last_pub_chase: Option<(bool, Option<u64>)>,
    last_chase_heartbeat: Option<Instant>,
}

impl SwfSyncTracker {
    fn reset_connection(&mut self) {
        self.was_connected = false;
        self.last_pub_map_path = None;
        self.last_recv_map_path = None;
        self.last_pub_hex = None;
        self.last_pub_perks_sig = None;
        self.last_pub_chase = None;
        self.last_chase_heartbeat = None;
    }

    fn reset_match_boundary(&mut self) {
        self.last_pub_hex = None;
        self.last_pub_perks_sig = None;
        self.last_recv_map_path = None;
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
        let (is_connected, inbound) = {
            let s = shared.read_or_recover();
            (s.swf.is_connected(), s.swf.poll_inbound())
        };

        if !is_connected {
            if self.was_connected {
                self.reset_connection();
                shared.write_or_recover().overlays_dirty = true;
            }
            return;
        }

        let just_connected = !self.was_connected;
        self.was_connected = true;
        if just_connected {
            // Seed pre-existing stale saved map so joining a lobby doesn't blast yesterday's map
            // to the whole party unless this map was actually recognized during the current match!
            // IMPORTANT: Acquire a single write lock (NEVER hold a read lock while calling write_or_recover!).
            let mut s = shared.write_or_recover();
            self.last_epoch = s.match_state.epoch;
            if !s.match_state.map_read_for_match {
                self.last_pub_map_path =
                    s.loaded_map.as_ref().map(|m| m.file_path.clone());
            }
            s.overlays_dirty = true;
        }

        // 1. Apply all inbound SWF events from teammates.
        if !inbound.is_empty() {
            let mut needs_ui_repaint = false;
            for ev in inbound {
                match ev {
                    SwfInboundEvent::MembersChanged => {
                        shared.write_or_recover().overlays_dirty = true;
                        needs_ui_repaint = true;
                    }
                    SwfInboundEvent::Map {
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        if !s.cfg.swf_sync_map {
                            continue;
                        }
                        if from_snapshot
                            && s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud()
                        {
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
                            let same_loaded = s
                                .loaded_map
                                .as_ref()
                                .is_some_and(|m| m.file_path == entry.file_path);
                            if !same_loaded || s.cfg.map_hidden {
                                let now = Instant::now();
                                if s.has_stale_match_state_for_intro()
                                    && !s.match_state.map_read_for_match
                                {
                                    s.confirm_new_map_intro(now);
                                }
                                if s.cfg.map_auto_show_on_detect && s.cfg.map_hidden {
                                    s.cfg.map_hidden = false;
                                    s.cfg.map_auto_hidden = false;
                                    s.match_state.hidden_by_endgame_at = None;
                                }
                                s.match_state.map_read_for_match = true;
                                self.last_recv_map_path = Some(entry.file_path.clone());
                                self.last_pub_map_path = Some(entry.file_path.clone());
                                s.ocr_status = format!(
                                    "SWF ({from_nick}): {}",
                                    entry.display_title_for(s.cfg.ui_lang)
                                );
                                s.swf.last_event_note = format!(
                                    "{from_nick} → {}",
                                    entry.overlay_title_for(s.cfg.ui_lang)
                                );
                                request_map(shared, &mut s, entry);
                                s.overlays_dirty = true;
                                needs_ui_repaint = true;
                            } else {
                                s.match_state.map_read_for_match = true;
                            }
                        } else if let Some(unavail) = data.unavailable_name {
                            s.match_state.map_read_for_match = true;
                            s.show_map_unavailable(&unavail);
                            s.swf.last_event_note = format!("{from_nick} → {unavail}");
                            needs_ui_repaint = true;
                        }
                    }
                    SwfInboundEvent::Hex {
                        from_nick,
                        data,
                        from_snapshot,
                    } => {
                        let mut s = shared.write_or_recover();
                        if !s.cfg.swf_sync_hex || !s.cfg.pablo_hex_tracker {
                            continue;
                        }
                        if from_snapshot
                            && s.match_state.is_confirmed_lobby()
                            && !s.match_state.has_strong_match_hud()
                        {
                            continue;
                        }
                        if s.hex.apply_remote_hex_state(data.active, &data.names) {
                            let cur = (s.hex.is_active(), s.hex.names_snapshot());
                            self.last_pub_hex = Some(cur);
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
                            continue;
                        }
                        if s.tp.apply_swf_perks(&data, &from_nick) {
                            if let Some((sig, _)) = s.tp.export_swf_perks() {
                                self.last_pub_perks_sig = Some(sig);
                            }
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
        let (
            epoch,
            sync_map,
            sync_hex,
            sync_perks,
            sync_chase,
            map_candidate,
            hex_candidate,
            perks_candidate,
            chase_state,
        ) = {
            let s = shared.read_or_recover();
            let map_cand = if s.cfg.swf_sync_map && s.cfg.map.enabled && !s.cfg.map_hidden {
                s.loaded_map.as_ref().map(|m| {
                    let entry = s.map_catalog.by_file_path(&m.file_path);
                    (
                        m.file_path.clone(),
                        SwfMapWire {
                            name_en: entry.map_or_else(|| m.title.clone(), |e| e.name_en.clone()),
                            name_ru: entry.map_or_default(|e| e.name_ru.clone()),
                            realm: entry.map_or_default(|e| e.realm.clone()),
                            file_path: m.file_path.clone(),
                            unavailable_name: None,
                            sent_ms: 0,
                        },
                    )
                })
            } else {
                None
            };
            let hex_cand = if s.cfg.swf_sync_hex && s.cfg.pablo_hex_tracker {
                Some((
                    s.hex.is_active(),
                    s.hex.names_snapshot(),
                    s.match_state.has_strong_match_hud(),
                ))
            } else {
                None
            };
            let perks_cand = if s.cfg.swf_sync_perks && s.cfg.tp_enabled {
                s.tp.export_swf_perks()
            } else {
                None
            };
            let chase = if s.cfg.swf_sync_chase && s.cfg.chase_timer.enabled {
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
            (
                s.match_state.epoch,
                s.cfg.swf_sync_map,
                s.cfg.swf_sync_hex,
                s.cfg.swf_sync_perks,
                s.cfg.swf_sync_chase,
                map_cand,
                hex_cand,
                perks_cand,
                chase,
            )
        };

        if epoch != self.last_epoch {
            self.last_epoch = epoch;
            self.reset_match_boundary();
        }

        let s = shared.read_or_recover();
        if sync_map {
            if let Some((fp, wire)) = map_candidate {
                let already_sent = self.last_pub_map_path.as_deref() == Some(fp.as_str());
                let came_from_peer = self.last_recv_map_path.as_deref() == Some(fp.as_str());
                if !already_sent && !came_from_peer {
                    self.last_pub_map_path = Some(fp);
                    s.swf.publish_map(wire);
                }
            }
        }

        if sync_hex {
            if let Some((active, names, strong_hud)) = hex_candidate {
                let cur = (active, names.clone());
                let changed = self.last_pub_hex.as_ref() != Some(&cur);
                if changed {
                    // Never broadcast Hex clear caused by returning to Lobby while friends may still be in match!
                    let allow_send = active || (self.last_pub_hex.is_some() && strong_hud);
                    if allow_send {
                        self.last_pub_hex = Some(cur);
                        s.swf.publish_hex(SwfHexWire {
                            active,
                            names,
                            sent_ms: 0,
                        });
                    } else if !active {
                        self.last_pub_hex = None;
                    }
                }
            }
        }

        if sync_perks {
            if let Some((sig, wire)) = perks_candidate {
                if self.last_pub_perks_sig != Some(sig) {
                    self.last_pub_perks_sig = Some(sig);
                    s.swf.publish_perks(wire);
                }
            }
        }

        if sync_chase {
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
            }
        }
    }
}
