use super::*;

/// Decides whether a polled global hotkey should fire right now.
/// Emergency Bloodweb stop (`bw_stop`) ALWAYS fires; other hotkeys are suppressed while
/// editing keybinds or while the onboarding tutorial modal is open outside DBD so pressing
/// keys displayed inside the tour cannot spawn topmost overlays or mutate config mid-tour.
pub(in crate::ui) fn should_dispatch_hotkey(
    hk: &str,
    hk_editing: bool,
    tutorial_open: bool,
    only_when_dbd: bool,
    dbd_fg: bool,
    emergency_stop: bool,
) -> bool {
    if hk == "bw_stop" {
        return true;
    }
    if hk_editing || (tutorial_open && !dbd_fg) || (emergency_stop && hk == "bw_start_pause") {
        return false;
    }
    let always_allowed = matches!(hk, "edit" | "bw_start_pause");
    // `profile_next` defaults to Ctrl+Shift+P (VS Code Command Palette / browser print/private window);
    // require DBD focus so pressing Ctrl+Shift+P in another app NEVER silently swaps DBD profiles!
    let require_dbd = hk == "profile_next";
    (require_dbd && dbd_fg) || (!require_dbd && (always_allowed || !only_when_dbd || dbd_fg))
}

pub(in crate::ui) fn handle_hotkey(
    hk: &str,
    shared: &Arc<RwLock<SharedRuntime>>,
    bw_catalog: &Arc<IconCatalog>,
    bw_detector: &Arc<BloodwebDetector>,
    bw_ctrl: &Arc<Mutex<BloodwebController>>,
) {
    match hk {
        "bw_start_pause" => {
            let mut ctrl = bw_ctrl.lock_or_recover();
            if ctrl.is_running() {
                ctrl.stop("Пауза / Остановлено (F8)");
            } else {
                let sh = shared.clone();
                let provider: Arc<dyn Fn() -> Config + Send + Sync> =
                    Arc::new(move || sh.read_or_recover().cfg.clone());
                let sh_view = shared.clone();
                let view_hint: Arc<dyn Fn(WindowRect) -> Option<WindowRect> + Send + Sync> =
                    Arc::new(move |wr| {
                        sh_view.read_or_recover().hud_view.filter(|v| {
                            v.hwnd == wr.hwnd
                                && v.pid == wr.pid
                                && v.x >= wr.x
                                && v.y >= wr.y
                                && v.x + v.width <= wr.x + wr.width
                                && v.y + v.height <= wr.y + wr.height
                        })
                    });
                ctrl.start_with_view_hint(provider, Some(view_hint), bw_catalog.clone(), bw_detector.clone());
            }
        }
        "bw_stop" => {
            let mut ctrl = bw_ctrl.lock_or_recover();
            ctrl.stop("Экстренная остановка");
        }
        _ => {
            let mut s = shared.write_or_recover();
            let auto_sc = s.cfg.auto_score_enabled;
            let min_sc = s.cfg.auto_score_threshold_sec;
            let auto_m = s.cfg.timer_auto_mode;
            let dur = s.cfg.ds_duration_sec;
            let mut cfg_mutated = false;
            let mut reload_portrait = false;
            let mut handled = true;
            match hk {
                "edit" => {
                    if s.layout_studio_mode {
                        s.layout_studio_mode = false;
                        s.cfg.edit_mode = false;
                    } else {
                        s.cfg.edit_mode = !s.cfg.edit_mode;
                    }
                    cfg_mutated = true;
                }
                "profile_next" => {
                    let next = s.cfg.next_mode_profile_id();
                    reload_portrait = s.apply_mode_profile(next);
                    cfg_mutated = true;
                }
                "bw_preview" => {
                    s.cfg.bw_preview_enabled = !s.cfg.bw_preview_enabled;
                    if s.cfg.bw_preview_enabled {
                        bw_catalog.prewarm_features(s.cfg.bw_role.clone(), s.cfg.bw_character.clone());
                    }
                    cfg_mutated = true;
                }
                "map_toggle" => {
                    if !s.cfg.map.enabled {
                        s.cfg.map.enabled = true;
                        s.cfg.map_hidden = false;
                    } else {
                        s.cfg.map_hidden = !s.cfg.map_hidden;
                    }
                    s.cfg.map_auto_hidden = false;
                    s.match_state.hidden_by_endgame_at = None;
                    cfg_mutated = true;
                }
                "map_rotate" => {
                    s.cfg.map_rotation = (s.cfg.map_rotation + 90) % 360;
                    cfg_mutated = true;
                }
                "map_detect_now" => {
                    s.request_manual_ocr(Instant::now());
                }
                "map_next_creator" => {
                    if !s.map_catalog.creators.is_empty() {
                        let idx = s.map_catalog.creators.iter().position(|c| c == &s.cfg.map_creator).unwrap_or(0);
                        let new_cr = s.map_catalog.creators[(idx + 1) % s.map_catalog.creators.len()].clone();
                        select_map_creator(shared, &mut s, new_cr);
                        cfg_mutated = true;
                    }
                }
                "ds_toggle" => {
                    s.cfg.ds.enabled = !s.cfg.ds.enabled;
                    cfg_mutated = true;
                }
                "ds_test" => {
                    if !s.cfg.ds.enabled {
                        s.cfg.ds.enabled = true;
                        cfg_mutated = true;
                    }
                    s.ds.toggle_demo(dur);
                }
                "tp_toggle" => {
                    s.cfg.tp_enabled = !s.cfg.tp_enabled;
                    s.cfg.teammate_perks.enabled = s.cfg.tp_enabled;
                    if !s.cfg.tp_enabled {
                        s.tp.bump_generation();
                    }
                    cfg_mutated = true;
                }
                "t_toggle" => {
                    let enabled = !s.cfg.timer.enabled;
                    s.set_1v1_enabled(enabled);
                    cfg_mutated = true;
                }
                "t_main" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.main_toggle(auto_sc, min_sc),
                "t_pause" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.pause(),
                "t_reset_round" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.reset_round(auto_m),
                "t_undo" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.undo(auto_sc, min_sc),
                "t_swap" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.swap(),
                "t_reset_match" if s.cfg.timer.enabled && !s.cfg.chase_timer.enabled => s.timer.reset_match(),
                "s_toggle" => {
                    s.cfg.streak.enabled = !s.cfg.streak.enabled;
                    cfg_mutated = true;
                }
                "s_win" => {
                    reload_portrait = s.cfg.streak_win_and_cycle();
                    cfg_mutated = true;
                }
                "s_loss" => {
                    s.cfg.streak_loss();
                    cfg_mutated = true;
                }
                "s_undo" => {
                    handled = s.cfg.undo_streak_win();
                    cfg_mutated = handled;
                }
                "s_screenshot" => {
                    s.streak_screenshot_requested = true;
                }
                "c_toggle" => {
                    if !s.cfg.cross_hold_mode {
                        s.cfg.crosshair.enabled = !s.cfg.crosshair.enabled;
                        cfg_mutated = true;
                    } else {
                        handled = false;
                    }
                }
                key if key.starts_with("ot_et_b:") && s.cfg.ui_theme.is_overlay_tools() => {
                    let k = &key["ot_et_b:".len()..];
                    if let Some(id) = crate::overlay_tools::BuiltinEventTimerId::from_key(k) {
                        let dur = crate::overlay_tools::effective_builtin_duration(&s.cfg, id);
                        let slot = s.cfg.ot_suite.event_timers.slot_mut(id);
                        if !slot.enabled {
                            slot.enabled = true;
                            cfg_mutated = true;
                        }
                        if !s.cfg.ot_suite.event_timers.pos.enabled {
                            s.cfg.ot_suite.event_timers.pos.enabled = true;
                            cfg_mutated = true;
                        }
                        s.event_timers.start_builtin(id, dur, Instant::now());
                    } else {
                        handled = false;
                    }
                }
                key if key.starts_with("ot_et_c:") && s.cfg.ui_theme.is_overlay_tools() => {
                    let id_str = &key["ot_et_c:".len()..];
                    if let Ok(cid) = id_str.parse::<u64>() {
                        if let Some(c) = s.cfg.ot_suite.event_timers.custom.iter_mut().find(|c| c.id == cid) {
                            if !c.enabled {
                                c.enabled = true;
                                cfg_mutated = true;
                            }
                            let duration_sec = c.duration_sec;
                            let has_end = !c.end_text.trim().is_empty();
                            if !s.cfg.ot_suite.event_timers.pos.enabled {
                                s.cfg.ot_suite.event_timers.pos.enabled = true;
                                cfg_mutated = true;
                            }
                            s.event_timers.start_custom(cid, duration_sec, has_end, Instant::now());
                        } else {
                            handled = false;
                        }
                    } else {
                        handled = false;
                    }
                }
                _ => {
                    handled = false;
                }
            }
            if handled {
                s.overlays_dirty = true;
            }
            if cfg_mutated {
                s.save_config();
            }
            drop(s);
            if reload_portrait {
                reload_portrait_async(shared, crate::resolve_project_root());
            }
        }
    }
}
