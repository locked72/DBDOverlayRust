use super::*;

mod ocr_worker;
mod tab_worker;

pub(in crate::ui) use ocr_worker::{
    needs_endgame_ocr, queue_endgame_sample, queue_map_ocr, should_hide_map_at_end,
    spawn_ocr_worker, OcrJob,
};
#[cfg(test)]
pub(in crate::ui) use ocr_worker::{
    apply_ocr_init_state, queue_endgame_ocr, spawn_ocr_worker_reloadable, spawn_ocr_worker_with,
};
pub(in crate::ui) use tab_worker::{LazyHudNameJob, TabCapture, TabJob, TabRevision, TabWorker};
#[cfg(test)]
pub(in crate::ui) use tab_worker::{apply_tab_map, should_defer_slow_ocr};

pub(in crate::ui) fn hud_capture_width(window_width: i32, window_height: i32) -> i32 {
    // HUD name detection reaches x=398 at 1080p, and scales up to 115%.
    let scale = crate::cv_util::ui_ref_scale(window_width as f32, window_height as f32);
    ((460.0 * scale).ceil().max(160.0) as i32).min(window_width)
}

pub(in crate::ui) fn pablo_capture_width(window_width: i32, window_height: i32) -> i32 {
    // Intermediate Pablo ticks only inspect slot-0 horns/glyph (`x <= 210` at 1080p) and
    // bottom-left `< QUIT/BACK [ESC]` (`x <= 308` at 1080p), cutting PCIe copy bandwidth by ~31%.
    let scale = crate::cv_util::ui_ref_scale(window_width as f32, window_height as f32);
    ((316.0 * scale).ceil().max(160.0) as i32).min(window_width)
}

pub(in crate::ui) fn set_preview_route(scan: &mut BwScanSummary, cfg: &Config) {
    if scan.nodes.first().is_some_and(|n| n.state == BwNodeState::Prestige) {
        if !cfg.bw_auto_prestige {
            scan.chosen_id = None;
            scan.route.clear();
            scan.reason = "Престиж доступен, авто-престиж выключен".into();
        }
    } else if let Some((id, route, reason)) = choose_next_node(scan, cfg, &HashSet::new()) {
        scan.chosen_id = Some(id);
        scan.route = route;
        scan.reason = reason;
    } else if cfg.bw_use_center_node && cfg.bw_priority_mode != 2
        && scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
    {
        scan.chosen_id = Some(0);
        scan.route = vec![0];
        scan.reason = "Авто-покупка через центр".into();
    }
}

pub(in crate::ui) fn map_already_selected(s: &SharedRuntime, entry: &MapEntry) -> bool {
    let selected_path = if s.map_requests.pending {
        Some(s.cfg.map_last_key.as_str())
    } else {
        s.loaded_map.as_ref().map(|map| map.file_path.as_str())
    };
    selected_path.is_some_and(|path| {
        path == entry.file_path || s.map_catalog.by_file_path(path).is_some_and(|map| {
            map.same_map(entry) && (map.creator == entry.creator || entry.creator != s.cfg.map_creator)
        })
    })
}

