use super::*;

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
                    s.apply_mode_profile(next);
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
                    s.cfg.streak_current = s.cfg.streak_current.saturating_add(1);
                    s.cfg.session_wins = s.cfg.session_wins.saturating_add(1);
                    if s.cfg.streak_current > s.cfg.streak_best {
                        s.cfg.streak_best = s.cfg.streak_current;
                    }
                    cfg_mutated = true;
                }
                "s_loss" => {
                    s.cfg.streak_current = 0;
                    s.cfg.session_losses = s.cfg.session_losses.saturating_add(1);
                    cfg_mutated = true;
                }
                "s_undo" => {
                    if s.cfg.streak_current > 0 {
                        s.cfg.streak_current -= 1;
                        s.cfg.session_wins = (s.cfg.session_wins - 1).max(0);
                        cfg_mutated = true;
                    } else {
                        handled = false;
                    }
                }
                "c_toggle" => {
                    s.cfg.crosshair.enabled = !s.cfg.crosshair.enabled;
                    cfg_mutated = true;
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
        }
    }
}
