use super::*;

mod center;
mod reward_modal;
mod rings;
mod scan;

pub(in crate::bloodweb) use center::{CenterTemplateEntry, PrestigeWreathTemplate};
#[cfg(test)]
pub(in crate::bloodweb) use reward_modal::{is_reward_modal_title, is_reward_ok_token};
pub(in crate::bloodweb) use rings::trig_table_64;
pub(in crate::bloodweb) use scan::match_single_node_icon;

pub struct BloodwebDetector {
    pub(in crate::bloodweb) center_templates: Vec<CenterTemplateEntry>,
    pub(in crate::bloodweb) outlined_inner_templates: Vec<CenterTemplateEntry>,
    pub(in crate::bloodweb) prestige_wreath: Option<PrestigeWreathTemplate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebLayout {
    Classic,
    Outlined,
}

impl BloodwebDetector {
    pub fn load(root: &Path) -> Self {
        let mut center_templates = Vec::new();
        let mut outlined_inner_templates = Vec::new();
        let mut prestige_wreath = None;
        let ref_dir = root.join("assets").join("bloodweb_refs");
        if let Ok(rd) = std::fs::read_dir(&ref_dir) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            // Sort deterministically so 100%-scale templates always load before any ui90 variants!
            paths.sort_by(|a, b| {
                let fa = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let fb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                fa.contains("ui90")
                    .cmp(&fb.contains("ui90"))
                    .then_with(|| fa.cmp(fb))
            });
            let mut seen_bytes: Vec<Vec<u8>> = Vec::new();
            for p in paths {
                if !p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) {
                    continue;
                }
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if fname.contains("prestige_wreath") {
                    prestige_wreath = PrestigeWreathTemplate::load(&p);
                    continue;
                }
                let Ok(bytes) = std::fs::read(&p) else {
                    continue;
                };
                // Skip byte-identical duplicates (e.g. ui90_center_level11.png == center_level11.png,
                // v56_early_center_glyph.png == glyph.png) which otherwise corrupt base_r or double NCC work!
                if seen_bytes.iter().any(|prev| prev == &bytes) {
                    continue;
                }
                seen_bytes.push(bytes.clone());
                let Ok(img) = image::load_from_memory(&bytes) else {
                    continue;
                };
                let luma = img.to_luma8();
                let g = GrayImage {
                    width: luma.width(),
                    height: luma.height(),
                    data: luma.into_raw(),
                };
                if fname == "v103_center.png" {
                    // The outer pixels change when connected branches turn gold or red.
                    // Match the emblem inside the frame across both fresh and active webs
                    // across the full 70..110% UI scale range in 5% steps!
                    let inset = (g.width / 12) as i32;
                    let size = g.width as i32 - 2 * inset;
                    let glyph = g.crop(inset, inset, size, size);
                    for scale in [1.0f32, 0.95, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05, 1.10] {
                        let radius = (40.0 * scale).round() as i32;
                        for (reference, templates) in [(&g, &mut center_templates), (&glyph, &mut outlined_inner_templates)] {
                            let dim = (reference.width as f32 * scale).round().max(18.0) as u32;
                            if let Some(entry) = CenterTemplateEntry::from_gray(&reference.resize(dim, dim), radius, WebLayout::Outlined) {
                                templates.push(entry);
                            }
                        }
                    }
                    continue;
                }
                // Real 100%-scale center glyphs are ~49x49 -> base_r = 40; real 90%-scale are <=45x45 -> base_r = 36
                let is_true_90 = g.width <= 45 && g.height <= 45;
                if let Some(entry) = CenterTemplateEntry::from_gray(&g, if is_true_90 { 36 } else { 40 }, WebLayout::Classic) {
                    center_templates.push(entry);
                }
                // Synthesize scaled Classic center templates across 70%..105% UI scales (5% steps)!
                if !is_true_90 && g.width >= 46 {
                    let mut seen_dims = vec![g.width];
                    for scale in [0.95f32, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05] {
                        let dim = ((g.width as f32 * scale).round() as u32).max(20);
                        if seen_dims.contains(&dim) {
                            continue;
                        }
                        seen_dims.push(dim);
                        let gs = g.resize(dim, dim);
                        let radius = (40.0 * scale).round() as i32;
                        if let Some(entry) = CenterTemplateEntry::from_gray(&gs, radius, WebLayout::Classic) {
                            center_templates.push(entry);
                        }
                    }
                }
            }
        }
        Self {
            center_templates,
            outlined_inner_templates,
            prestige_wreath,
        }
    }

    /// Scans the full Bloodweb: center, all rings' nodes (Available/Purchased/Locked),
    /// states, icon IDs, and graph edges via Gradient Circle Hough + AutoBloodWeb framing & edge validation.
    #[cfg(test)]
    pub fn scan(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
    ) -> BwScanSummary {
        self.scan_with_ui_scale(frame, catalog, role, character, hint, 100)
    }

    #[cfg(test)]
    pub fn scan_with_ui_scale(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        ui_scale_pct: i32,
    ) -> BwScanSummary {
        self.scan_with_layout_hint(frame, catalog, role, character, hint, None, ui_scale_pct).0
    }

    pub(crate) fn scan_with_layout_hint(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> (BwScanSummary, Option<WebLayout>) {
        self.scan_with_layout_hint_ex(frame, catalog, role, character, hint, hint_layout, ui_scale_pct, true)
    }

    /// Scans Bloodweb geometry and node ring states, optionally skipping catalog icon matching
    /// (`match_icons = false`) during rapid new-level fade-in settle probes (then matching icons
    /// once on the final settled frame for 3-4x faster level startup with zero accuracy loss!).
    pub(crate) fn scan_with_layout_hint_ex(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
        match_icons: bool,
    ) -> (BwScanSummary, Option<WebLayout>) {
        let view = if frame.viewport_size.is_some() {
            frame.clone()
        } else {
            frame.clone().into_game_view()
        };
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let ref_scale = crate::cv_util::ui_ref_scale(view.width as f32, view.height as f32);
        let normalized;
        let input = if ref_scale > 1.02 {
            let w = ((view.width as f32 / ref_scale).round() as u32).max(1);
            let h = ((view.height as f32 / ref_scale).round() as u32).max(1);
            normalized = resize_bgra(&view, w, h);
            &normalized
        } else {
            &view
        };
        let sx = view.width.max(1) as f32 / input.width.max(1) as f32;
        let sy = view.height.max(1) as f32 / input.height.max(1) as f32;
        let to_view = |x: i32, y: i32, r: i32| (
            (x as f32 * sx).round() as i32 + dx,
            (y as f32 * sy).round() as i32 + dy,
            (r as f32 * sy).round() as i32,
        );
        let (mut scan, layout) = self.scan_view(
            input,
            catalog,
            role,
            character,
            hint.map(|(x, y, r)| (
                ((x - dx) as f32 / sx).round() as i32,
                ((y - dy) as f32 / sy).round() as i32,
                (r as f32 / sy).round() as i32,
            )),
            hint_layout,
            ui_scale_pct,
            match_icons,
        );
        scan.center = scan.center.map(|(x, y, r)| to_view(x, y, r));
        for node in &mut scan.nodes {
            (node.x, node.y, node.radius) = to_view(node.x, node.y, node.radius);
        }
        (scan, layout)
    }

    /// Runs full catalog icon matching in-place on a geometry-only settled `BwScanSummary`.
    /// Uses `std::thread::scope` across up to 4 threads on large L49–50 webs (`>= 8` non-purchased nodes)
    /// for a ~3–4x speedup with identical deterministic results!
    pub(crate) fn match_icons_on_scan(
        frame: &Frame,
        scan: &mut BwScanSummary,
        layout: Option<WebLayout>,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
    ) {
        let Some((_, _, base_r)) = scan.center else { return };
        if scan.nodes.len() <= 1 || scan.nodes[0].state == BwNodeState::Prestige {
            return;
        }
        let eff_layout = layout.unwrap_or(WebLayout::Outlined);
        let feats = catalog.prepare_features(role, character);
        let br = base_r.max(16);
        let active_cnt = scan.nodes.iter().skip(1).filter(|n| n.state != BwNodeState::Purchased).count();
        if active_cnt >= 8 {
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4);
            let slice = &mut scan.nodes[1..];
            let chunk = slice.len().div_ceil(threads).max(1);
            std::thread::scope(|scope| {
                for part in slice.chunks_mut(chunk) {
                    let feats_ref = &feats;
                    scope.spawn(move || {
                        for node in part.iter_mut() {
                            if node.state != BwNodeState::Purchased {
                                match_single_node_icon(frame, node, br, eff_layout, feats_ref);
                            }
                        }
                    });
                }
            });
        } else {
            for node in scan.nodes.iter_mut().skip(1) {
                if node.state == BwNodeState::Purchased {
                    continue;
                }
                match_single_node_icon(frame, node, br, eff_layout, &feats);
            }
        }
    }

}
