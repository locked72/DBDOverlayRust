use super::super::*;
use super::map_already_selected;

/// Fast (<10 µs) strided brightness check: DBD's lower-left Map Intro banner sits on a dark
/// vignette (`mean luma ~ 15..85`, even under ReShade lifted-gamma). Bright sunlit gameplay
/// (`mean luma >= 120`) blows out to pure white under 5× `boost_map_text`, so skip the fallback.
fn frame_is_dim_for_intro_boost(frame: &Frame) -> bool {
    if !frame.is_valid() || frame.width < 16 || frame.height < 16 {
        return true;
    }
    let step_y = (frame.height / 24).max(1);
    let step_x = (frame.width / 32).max(1);
    let mut sum = 0u64;
    let mut cnt = 0u64;
    let mut y = 0u32;
    while y < frame.height {
        let row = frame.row_bytes(y);
        let mut x = 0u32;
        while x < frame.width {
            let off = (x as usize) * 4;
            let luma = (u32::from(row[off]) * 29 + u32::from(row[off + 1]) * 150 + u32::from(row[off + 2]) * 77) >> 8;
            sum += u64::from(luma);
            cnt += 1;
            x += step_x;
        }
        y += step_y;
    }
    cnt == 0 || (sum / cnt) < 120
}

pub(in crate::ui) enum OcrJob {
    Map {
        frame: Frame,
        lang_mode: i32,
        generation_before: u64,
        match_epoch: u64,
        vision_revision: u64,
        force_ocr: bool,
    },
    Endgame {
        frame: Frame,
        lang_mode: i32,
        match_epoch: u64,
        #[allow(dead_code)]
        vision_revision: u64,
    },
    Reload,
}

pub(in crate::ui) fn queue_map_ocr(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    frame: Frame,
    lang_mode: i32,
    generation_before: u64,
    (match_epoch, vision_revision): (u64, u64),
    manual_pending: &mut bool,
) -> Result<bool, ()> {
    let job = OcrJob::Map { frame, lang_mode, generation_before, match_epoch, vision_revision, force_ocr: *manual_pending };
    match tx.try_send(job) {
        Ok(()) => {
            *manual_pending = false;
            Ok(true)
        }
        Err(std::sync::mpsc::TrySendError::Full(_)) => Ok(false),
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
            *manual_pending = false;
            return Err(());
        }
    }
}

pub(in crate::ui) fn should_hide_map_at_end(cfg: &Config, has_map_selection: bool) -> bool {
    cfg.map_auto_hide_endgame && cfg.map.enabled && !cfg.map_hidden && has_map_selection
}

pub(in crate::ui) fn needs_endgame_ocr(hide_map: bool, clear_perks: bool, end_chase: bool) -> bool {
    hide_map || clear_perks || end_chase
}

pub(in crate::ui) fn queue_endgame_sample(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    frame: Frame,
    lang_mode: i32,
    (match_epoch, vision_revision): (u64, u64),
) {
    let _ = tx.try_send(OcrJob::Endgame {
        frame,
        lang_mode,
        match_epoch,
        vision_revision,
    });
}

#[cfg(test)]
pub(in crate::ui) fn queue_endgame_ocr(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    shared: &Arc<RwLock<SharedRuntime>>,
    frame: Frame,
    lang_mode: i32,
) {
    let s = shared.read_or_recover();
    queue_endgame_sample(tx, frame, lang_mode, (s.match_state.epoch, s.vision_revision));
}

pub(in crate::ui) fn apply_ocr_init_state(
    s: &mut SharedRuntime,
    native_langs: Vec<String>,
    effective_langs: Vec<String>,
    using_builtin: bool,
    builtin_supplement: bool,
    builtin_status: crate::vision::BuiltinOcrStatus,
) {
    let has_native = !native_langs.is_empty();
    s.ocr_native_languages = native_langs;
    s.ocr_languages = effective_langs;
    s.ocr_using_builtin = using_builtin;
    s.ocr_builtin_supplement = builtin_supplement;
    s.ocr_builtin_status = builtin_status;
    s.ocr_initialized = true;
    // Preserve active map recognition or user-action status across automatic supplemental reloads.
    if SharedRuntime::is_generic_ocr_status(&s.ocr_status) {
        s.ocr_status = if has_native && builtin_supplement {
            format!(
                "Готов (WinRT [{}] + Встроенный [ru, en])",
                s.ocr_native_languages.join(", ")
            )
        } else if has_native {
            format!("Готов (WinRT OCR: {})", s.ocr_native_languages.join(", "))
        } else if using_builtin {
            "Готов (Встроенный OCR: RU + EN)".into()
        } else if let crate::vision::BuiltinOcrStatus::Downloading { done_bytes, total_bytes } =
            &s.ocr_builtin_status
        {
            let done_mb = *done_bytes as f64 / (1024.0 * 1024.0);
            let total_mb = (*total_bytes).max(1) as f64 / (1024.0 * 1024.0);
            format!(
                "Загрузка встроенного OCR (RU+EN): {:.1} / {:.1} МБ…",
                done_mb, total_mb
            )
        } else if let crate::vision::BuiltinOcrStatus::Failed(err) = &s.ocr_builtin_status {
            format!("Ошибка загрузки встроенного OCR: {err}")
        } else {
            "Загрузка встроенного OCR (RU+EN)…".into()
        };
    }
}

pub(in crate::ui) fn spawn_ocr_worker(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
) -> std::sync::mpsc::SyncSender<OcrJob> {
    spawn_ocr_worker_inner(shared, egui_ctx, |shared, egui_ctx| {
        let win_ocr = WinOcr::new();
        let want_builtin_dl = win_ocr.wants_builtin_supplement();
        {
            let mut s = shared.write_or_recover();
            apply_ocr_init_state(
                &mut s,
                win_ocr.native_languages(),
                win_ocr.installed_languages(),
                win_ocr.is_using_builtin(),
                win_ocr.uses_builtin_supplement(),
                crate::vision::builtin_ocr_status(),
            );
        }
        if want_builtin_dl {
            SharedRuntime::start_builtin_ocr_download_bg(shared, egui_ctx, false);
        }
        egui_ctx.request_repaint();
        move |frame: &Frame, lang_mode: i32| win_ocr.recognize_frame_with_mode(frame, lang_mode)
    })
}

#[cfg(test)]
pub(in crate::ui) fn spawn_ocr_worker_reloadable<Init, Rec>(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
    init: Init,
) -> std::sync::mpsc::SyncSender<OcrJob>
where
    Init: FnMut(&Arc<RwLock<SharedRuntime>>, &egui::Context) -> Rec + Send + 'static,
    Rec: Fn(&Frame, i32) -> Vec<String>,
{
    spawn_ocr_worker_inner(shared, egui_ctx, init)
}

#[cfg(test)]
pub(in crate::ui) fn spawn_ocr_worker_with<Init, Rec>(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
    init: Init,
) -> std::sync::mpsc::SyncSender<OcrJob>
where
    Init: FnOnce(&Arc<RwLock<SharedRuntime>>, &egui::Context) -> Rec + Send + 'static,
    Rec: Fn(&Frame, i32) -> Vec<String>,
{
    let mut init_opt = Some(init);
    spawn_ocr_worker_inner(shared, egui_ctx, move |shared, egui_ctx| {
        init_opt.take().map(|f| f(shared, egui_ctx))
    })
}

fn spawn_ocr_worker_inner<Init, Rec>(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
    mut make_recognizer: Init,
) -> std::sync::mpsc::SyncSender<OcrJob>
where
    Init: FnMut(&Arc<RwLock<SharedRuntime>>, &egui::Context) -> Rec + Send + 'static,
    Rec: OcrRecognizer,
{
    let (tx, rx) = std::sync::mpsc::sync_channel::<OcrJob>(8);
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        let mut recognize = make_recognizer(&shared, &egui_ctx);
        // Bounded 3-slot coalescing queue: zero unbounded frame accumulation while keeping
        // manual Ctrl+F8 top priority and alternating Endgame <-> Auto-Map so neither starves the other!
        let mut pending_reload = false;
        let mut pending_manual: Option<OcrJob> = None;
        let mut pending_endgame: Option<OcrJob> = None;
        let mut pending_auto_map: Option<OcrJob> = None;
        let mut last_was_endgame = false;

        let ingest = |job: OcrJob,
                          pending_reload: &mut bool,
                          pending_manual: &mut Option<OcrJob>,
                          pending_endgame: &mut Option<OcrJob>,
                          pending_auto_map: &mut Option<OcrJob>| match job {
            OcrJob::Reload => *pending_reload = true,
            OcrJob::Map { force_ocr: true, .. } => *pending_manual = Some(job),
            OcrJob::Endgame { .. } => *pending_endgame = Some(job),
            OcrJob::Map { force_ocr: false, .. } => *pending_auto_map = Some(job),
        };

        loop {
            if !pending_reload
                && pending_manual.is_none()
                && pending_endgame.is_none()
                && pending_auto_map.is_none()
            {
                match rx.recv() {
                    Ok(job) => ingest(
                        job,
                        &mut pending_reload,
                        &mut pending_manual,
                        &mut pending_endgame,
                        &mut pending_auto_map,
                    ),
                    Err(_) => break,
                }
            }
            while let Ok(job) = rx.try_recv() {
                ingest(
                    job,
                    &mut pending_reload,
                    &mut pending_manual,
                    &mut pending_endgame,
                    &mut pending_auto_map,
                );
            }
            if pending_reload {
                pending_reload = false;
                recognize = make_recognizer(&shared, &egui_ctx);
                continue;
            }
            // Priority:
            // 1. Manual Ctrl+F8 Map ALWAYS runs first.
            // 2. When both Endgame and Auto-Map are queued, Endgame runs first (fast match-end cleanup),
            //    and if the previous job was already Endgame, Auto-Map gets a fair turn so multi-language
            //    Endgame OCR can NEVER starve a 3-second Map Intro banner!
            let job = if let Some(j) = pending_manual.take() {
                last_was_endgame = false;
                j
            } else if last_was_endgame && pending_auto_map.is_some() {
                last_was_endgame = false;
                pending_auto_map.take().unwrap()
            } else if let Some(j) = pending_endgame.take() {
                last_was_endgame = true;
                j
            } else if let Some(j) = pending_auto_map.take() {
                last_was_endgame = false;
                j
            } else {
                continue;
            };
            match job {
                OcrJob::Map {
                    frame,
                    lang_mode,
                    generation_before,
                    match_epoch,
                    vision_revision,
                    force_ocr,
                } => {
                    let ocr_t0 = crate::perf_diag::start();
                    let lines = recognize.recognize(&frame, lang_mode);
                    crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    let (pref, allowed, primary) = {
                        let mut s = shared.write_or_recover();
                        let wants_map = s.wants_map_acquisition() && s.cfg.map_auto_detect;
                        if generation_before != s.map_requests.generation {
                            // Re-arm manual Ctrl+F8 if a map load/selection bumped generation mid-OCR
                            // instead of silently dropping the user's manual detection request!
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        if (!force_ocr
                            && s.dbd_running
                            && !wants_map
                            && !s.wants_pablo_map_name_ocr_at(frame.captured_at)
                            && !s.needs_intro_cleanup_probe())
                            || (!force_ocr && s.match_state.map_observed_at.is_some_and(|at| frame.captured_at < at))
                            || !s.accepts_map_capture(match_epoch, &frame, force_ocr) {
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        if vision_revision != s.vision_revision {
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        let pref = &s.cfg.map_creator;
                        let allowed = &s.cfg.map_autodetect_creators;
                        let primary = s
                            .map_catalog
                            .match_ocr_filtered(&lines, pref, allowed)
                            .or_else(|| s.map_catalog.match_intro_realm(&lines, pref, allowed))
                            .cloned();
                        (pref.clone(), allowed.clone(), primary)
                    };
                    let fallback_lines = if primary.is_none() {
                        // `dim_map_intro_frame` applies a 5x dark-floor stretch meant for dim lower-left
                        // DBD map intros (mean luma ~15..85). On bright daytime gameplay (mean luma >= 120)
                        // stretching 5x saturates the entire frame to solid white (wasted 4x WinRT OCR!).
                        let worth_dim_boost = force_ocr || frame_is_dim_for_intro_boost(&frame);
                        let intro = if worth_dim_boost {
                            crate::map_overlay::dim_map_intro_frame(&frame)
                        } else {
                            Frame::empty()
                        };
                        if intro.is_valid() && crate::map_overlay::boosted_frame_has_ink(&intro) {
                            let ocr_t1 = crate::perf_diag::start();
                            let out = recognize.recognize(&intro, lang_mode);
                            crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t1);
                            out
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };
                    let mut s = shared.write_or_recover();
                    let wants_map = s.wants_map_acquisition() && s.cfg.map_auto_detect;
                    let cleanup_only = !force_ocr && !wants_map;
                    if generation_before != s.map_requests.generation {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    if (!force_ocr
                        && s.dbd_running
                        && !wants_map
                        && !s.wants_pablo_map_name_ocr_at(frame.captured_at)
                        && !s.needs_intro_cleanup_probe())
                        || (!force_ocr && s.match_state.map_observed_at.is_some_and(|at| frame.captured_at < at))
                        || !s.accepts_map_capture(match_epoch, &frame, force_ocr)
                        || pref != s.cfg.map_creator || allowed != s.cfg.map_autodetect_creators
                    {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    if vision_revision != s.vision_revision {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    let entry = primary.or_else(|| s.map_catalog.match_ocr_filtered(&fallback_lines, &pref, &allowed)
                        .or_else(|| s.map_catalog.match_intro_realm(&fallback_lines, &pref, &allowed))
                        .or_else(|| s.map_catalog.match_intro_realm(&lines, &pref, &allowed)).cloned());
                    let entry_found = entry.is_some();
                    let mut pablo_map_updated = false;
                    if cleanup_only {
                        let recognized_map = entry
                            .as_ref()
                            .and_then(|e| s.map_catalog.match_map_name_from_entry(e))
                            .or_else(|| {
                                s.map_catalog
                                    .match_ocr_name(&lines)
                                    .or_else(|| s.map_catalog.match_ocr_name(&fallback_lines))
                                    .and_then(|name| s.map_catalog.match_map_name_from_key(name))
                            });
                        if let Some(map_name) = recognized_map {
                            if s.is_new_match_intro(frame.captured_at) {
                                s.confirm_new_map_intro(frame.captured_at);
                                s.overlays_dirty = true;
                            }
                            if s.cfg.chase_timer.enabled {
                                let _ = s.set_current_match_map_with_source(
                                    Some(map_name),
                                    MatchMapSource::Confirmed,
                                );
                                s.match_state.map_observed_at = Some(frame.captured_at);
                                pablo_map_updated = true;
                            }
                        }
                    } else if let Some(e) = entry {
                        s.ocr_status = format!("OCR: найдена карта {} ({})", e.display_title(), e.creator);
                        let is_new = !map_already_selected(&s, &e);
                        let next_after_end = s.match_state.hidden_by_endgame_at.is_some_and(|ended| frame.captured_at >= ended)
                            || s.cfg.map_auto_hidden;
                        let unhide_same = (force_ocr && (!s.cfg.map.enabled || s.cfg.map_hidden))
                            || (s.cfg.map.enabled && s.cfg.map_hidden && s.cfg.map_auto_show_on_detect && next_after_end);
                        if !force_ocr && s.is_new_match_intro(frame.captured_at) {
                            s.confirm_new_map_intro(frame.captured_at);
                        }
                        if !force_ocr
                            || (!s.match_state.is_confirmed_lobby()
                                && (s.dbd_running || s.match_state.in_match_hud_visible()))
                        {
                            let detected_map = s.map_catalog.match_map_name_from_entry(&e);
                            let _ = s.set_current_match_map_with_source(
                                detected_map,
                                MatchMapSource::Confirmed,
                            );
                        }
                        s.match_state.map_observed_at = Some(frame.captured_at);
                        s.match_state.map_read_for_match = true;
                        s.map_from_startup = false;
                        if is_new {
                            s.match_state.hidden_by_endgame_at = None;
                            if force_ocr {
                                s.cfg.map.enabled = true;
                                s.cfg.map_hidden = false;
                                s.cfg.map_auto_hidden = false;
                            } else if s.cfg.map.enabled && s.cfg.map_auto_show_on_detect {
                                s.cfg.map_hidden = false;
                                s.cfg.map_auto_hidden = false;
                            }
                            // Preserve user's preferred `s.cfg.map_creator` even when fallback creator matched!
                            request_map(&shared, &mut s, e);
                            s.map_from_intro = !force_ocr;
                            s.save_config();
                        } else if unhide_same {
                            s.match_state.hidden_by_endgame_at = None;
                            if force_ocr {
                                s.cfg.map.enabled = true;
                            }
                            s.cfg.map_hidden = false;
                            s.cfg.map_auto_hidden = false;
                            s.map_from_intro = !force_ocr;
                            s.overlays_dirty = true;
                            s.save_config();
                        } else {
                            s.map_from_intro = !force_ocr;
                        }
                    } else if let Some(name) = s.map_catalog.match_ocr_name(&lines)
                        .or_else(|| s.map_catalog.match_ocr_name(&fallback_lines)).map(str::to_owned) {
                        if !force_ocr && s.is_new_match_intro(frame.captured_at) {
                            s.confirm_new_map_intro(frame.captured_at);
                        }
                        if !force_ocr
                            || (!s.match_state.is_confirmed_lobby()
                                && (s.dbd_running || s.match_state.in_match_hud_visible()))
                        {
                            let detected_map = s.map_catalog.match_map_name_from_key(&name);
                            let _ = s.set_current_match_map_with_source(
                                detected_map,
                                MatchMapSource::Confirmed,
                            );
                        }
                        s.match_state.map_observed_at = Some(frame.captured_at);
                        s.show_map_unavailable(&name);
                        s.match_state.map_read_for_match = true;
                        s.map_from_startup = false;
                        s.map_from_intro = !force_ocr;
                        pablo_map_updated = true;
                    } else if force_ocr {
                        let preview_txt = if lines.is_empty() {
                            "текст не распознан".to_string()
                        } else {
                            lines.iter().take(3).cloned().collect::<Vec<_>>().join(" | ")
                        };
                        s.ocr_status = format!("OCR: карта не найдена ({})", preview_txt);
                    }
                    let should_repaint = force_ocr || entry_found || pablo_map_updated;
                    drop(s);
                    if should_repaint {
                        crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                    }
                }
                OcrJob::Endgame {
                    frame,
                    lang_mode,
                    match_epoch,
                    vision_revision: _,
                } => {
                    let ocr_t0 = crate::perf_diag::start();
                    let lines = recognize.recognize(&frame, lang_mode);
                    crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    if is_endgame_ocr(&lines) {
                        let mut s = shared.write_or_recover();
                        if !s.match_state.accepts_endgame_ocr(match_epoch, frame.captured_at)
                            || (!s.tab_hides_perks
                                && !s.hud_self_occluded
                                && matches!(
                                    s.match_state.phase,
                                    crate::match_state::MatchPhase::InMatch {
                                        hud_kind: crate::match_state::MatchHudKind::StrongFourSurv,
                                        ..
                                    }
                                ))
                        {
                            continue;
                        }
                        let cleaned = s.enter_lobby_and_cleanup(
                            frame.captured_at,
                            LobbyReason::EndgameOcr,
                            "Обнаружен конец матча",
                        );
                        drop(s);
                        if cleaned {
                            crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                        }
                    } else {
                        let mut s = shared.write_or_recover();
                        s.match_state.note_lobby_ocr_clear(match_epoch, frame.captured_at);
                    }
                }
                OcrJob::Reload => {}
            }
        }
    });
    tx
}

trait OcrRecognizer {
    fn recognize(&self, frame: &Frame, lang_mode: i32) -> Vec<String>;
}

impl<F: Fn(&Frame, i32) -> Vec<String>> OcrRecognizer for F {
    fn recognize(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        self(frame, lang_mode)
    }
}

#[cfg(test)]
impl<F: Fn(&Frame, i32) -> Vec<String>> OcrRecognizer for Option<F> {
    fn recognize(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        self.as_ref().map_or_else(Vec::new, |f| f(frame, lang_mode))
    }
}

