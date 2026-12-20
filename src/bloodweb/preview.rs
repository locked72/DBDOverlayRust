use super::*;

/// Projects logical Bloodweb coordinates back to physical desktop viewport pixels for Debug Preview
/// when playing on a stretched custom resolution (e.g. 1440×1080 stretched to 1920×1080 or 1920×1200).
pub fn project_scan_to_viewport(scan: &BwScanSummary, vp: crate::capture::GameViewport) -> BwScanSummary {
    if !vp.is_stretched() {
        return scan.clone();
    }
    let sx = vp.scale_x();
    let sy = vp.scale_y();
    let sr = sx.min(sy);
    let mut out = scan.clone();
    if let Some((cx, cy, r)) = out.center {
        out.center = Some((
            (cx as f32 * sx).round() as i32,
            (cy as f32 * sy).round() as i32,
            (r as f32 * sr).round().max(12.0) as i32,
        ));
    }
    for n in &mut out.nodes {
        n.x = (n.x as f32 * sx).round() as i32;
        n.y = (n.y as f32 * sy).round() as i32;
        n.radius = (n.radius as f32 * sr).round().max(10.0) as i32;
    }
    out
}

/// Renders the Bloodweb Scanner Debug Preview overlay:
/// - Semi-transparent outer rings (at r * 1.28 so they NEVER overlap the 0.86..1.22*r detection annulus!)
/// - Green = target/chosen next step, Yellow = available, Red = purchased, Gray = locked, Indigo = center
/// - Bright emerald Dijkstra route line from owned root to priority target + compact top status bar
#[cfg(test)]
pub fn render_bloodweb_preview(
    scan: &BwScanSummary,
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
) -> Option<(Pixmap, i32, i32)> {
    render_bloodweb_preview_lang(scan, win_x, win_y, win_w, win_h, crate::config::UiLang::Ru)
}

pub fn render_bloodweb_preview_lang(
    scan: &BwScanSummary,
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
    lang: crate::config::UiLang,
) -> Option<(Pixmap, i32, i32)> {
    let (cx, cy, base_r) = scan.center?;
    if scan.nodes.is_empty() {
        return None;
    }

    // Tight bounding box covering all detected nodes + header pill
    let pad = (base_r * 2).max(64);
    let mut min_x = cx - pad;
    let mut max_x = cx + pad;
    let mut min_y = cy - pad;
    let mut max_y = cy + pad;
    for n in &scan.nodes {
        let nr = (n.radius as f32 * 1.5).ceil() as i32 + 12;
        min_x = min_x.min(n.x - nr);
        max_x = max_x.max(n.x + nr);
        min_y = min_y.min(n.y - nr);
        max_y = max_y.max(n.y + nr);
    }
    min_y -= 36; // space for top status banner

    // Ensure box is wide enough that the top status pill never clips
    let min_pill_w = 460.min(win_w.max(64));
    if max_x - min_x < min_pill_w {
        let mid = (min_x + max_x) / 2;
        min_x = mid - min_pill_w / 2;
        max_x = min_x + min_pill_w;
    }

    min_x = min_x.clamp(0, (win_w - min_pill_w).max(0));
    min_y = min_y.clamp(0, (win_h - 64).max(0));
    max_x = max_x.clamp(min_x + min_pill_w, win_w.max(min_x + min_pill_w));
    max_y = max_y.clamp(min_y + 64, win_h.max(min_y + 64));

    let bw = (max_x - min_x) as u32;
    let bh = (max_y - min_y) as u32;
    let mut pm = Pixmap::new(bw, bh)?;
    let ox = min_x as f32;
    let oy = min_y as f32;

    // 1. Subtle graph connectivity edges
    let mut edge_paint = Paint::default();
    edge_paint.set_color(Color::from_rgba8(200, 212, 235, 70));
    edge_paint.anti_alias = true;
    let edge_stroke = Stroke { width: 1.5, ..Default::default() };
    for &(a, b) in &scan.edges {
        if a < scan.nodes.len() && b < scan.nodes.len() {
            let na = &scan.nodes[a];
            let nb = &scan.nodes[b];
            let mut pb = PathBuilder::new();
            pb.move_to(na.x as f32 - ox, na.y as f32 - oy);
            pb.line_to(nb.x as f32 - ox, nb.y as f32 - oy);
            if let Some(p) = pb.finish() {
                pm.stroke_path(&p, &edge_paint, &edge_stroke, Transform::identity(), None);
            }
        }
    }

    // 2. Bright emerald Dijkstra route line
    if scan.route.len() >= 2 {
        let mut pb = PathBuilder::new();
        let mut started = false;
        for &nid in &scan.route {
            if let Some(n) = scan.nodes.get(nid) {
                let px = n.x as f32 - ox;
                let py = n.y as f32 - oy;
                if !started {
                    pb.move_to(px, py);
                    started = true;
                } else {
                    pb.line_to(px, py);
                }
            }
        }
        if let Some(p) = pb.finish() {
            let mut glow = Paint::default();
            glow.set_color(Color::from_rgba8(16, 185, 129, 95));
            glow.anti_alias = true;
            pm.stroke_path(&p, &glow, &Stroke { width: 7.0, ..Default::default() }, Transform::identity(), None);

            let mut route_paint = Paint::default();
            route_paint.set_color(Color::from_rgba8(52, 211, 153, 235));
            route_paint.anti_alias = true;
            pm.stroke_path(&p, &route_paint, &Stroke { width: 3.0, ..Default::default() }, Transform::identity(), None);
        }
    }

    let final_target_id = scan.route.last().copied();
    let fb = fonts();

    // 3. Semi-transparent rings around every detected node (drawn at 1.28*r outside the detector annulus!)
    for n in &scan.nodes {
        let nx = n.x as f32 - ox;
        let ny = n.y as f32 - oy;
        let is_chosen = scan.chosen_id == Some(n.id);
        let is_final_target = final_target_id == Some(n.id) && n.id != 0;
        let ring_r = n.radius as f32 * if is_chosen || is_final_target { 1.32 } else { 1.26 };

        let (col, width) = if is_chosen || is_final_target {
            (Color::from_rgba8(16, 220, 140, 235), 3.6)
        } else {
            match n.state {
                BwNodeState::Center | BwNodeState::Prestige => (Color::from_rgba8(129, 140, 248, 200), 2.6),
                BwNodeState::Available => (Color::from_rgba8(250, 204, 21, 215), 2.6),
                BwNodeState::Purchased => (Color::from_rgba8(239, 68, 68, 130), 1.8),
                BwNodeState::Locked => (Color::from_rgba8(148, 163, 184, 125), 1.6),
            }
        };

        if let Some(circle) = PathBuilder::from_circle(nx, ny, ring_r) {
            let mut paint = Paint::default();
            paint.set_color(col);
            paint.anti_alias = true;
            pm.stroke_path(&circle, &paint, &Stroke { width, ..Default::default() }, Transform::identity(), None);
        }

        // Small tag under target or identified priority node (pure ASCII/Cyrillic so Poppins never renders □)
        if is_chosen || is_final_target {
            let lbl = if is_chosen && !n.icon_name.is_empty() {
                format!(">> {}", n.icon_name)
            } else if is_chosen {
                ">> NEXT".to_string()
            } else if !n.icon_name.is_empty() {
                format!("GOAL: {}", n.icon_name)
            } else {
                "GOAL".to_string()
            };
            let lw = (lbl.chars().count() as f32 * 6.8 + 14.0).clamp(58.0, 175.0);
            let lx = (nx - lw * 0.5).clamp(2.0, (bw as f32 - lw - 2.0).max(2.0));
            let ly = (ny + ring_r + 3.0).clamp(2.0, (bh as f32 - 20.0).max(2.0));
            fill_round_rect(&mut pm, lx, ly, lw, 18.0, 4.0, [14, 18, 26, 220]);
            stroke_round_rect(&mut pm, lx, ly, lw, 18.0, 4.0, 1.0, [16, 185, 129, 240]);
            draw_text(&mut pm, &fb.ui_bold, &lbl, lx + 4.0, ly + 3.0, lw - 8.0, 10.5, [240, 253, 244, 255], TextAlign::Center, false);
        }
    }

    // 4. Compact header banner at top of preview box
    let avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
    let identified = scan.nodes.iter().filter(|n| n.icon_id.is_some() || n.is_perk).count();
    let reason = crate::i18n::localize_status(&scan.reason, lang);
    let header = if lang.is_en() {
        format!("Nodes {} · Available {} · Matched {}{}", scan.nodes.len(), avail_cnt, identified,
            if reason.is_empty() { String::new() } else { format!(" · {}", reason) })
    } else {
        format!("Узлов {} · Доступно {} · Опознано {}{}", scan.nodes.len(), avail_cnt, identified,
            if reason.is_empty() { String::new() } else { format!(" · {}", reason) })
    };
    let bar_w = (bw as f32 - 8.0).min(520.0).max(220.0);
    let bar_x = ((bw as f32 - bar_w) * 0.5).max(4.0);
    fill_round_rect(&mut pm, bar_x, 4.0, bar_w, 24.0, 6.0, [14, 16, 22, 228]);
    stroke_round_rect(&mut pm, bar_x, 4.0, bar_w, 24.0, 6.0, 1.0, [52, 211, 153, 210]);
    draw_text(&mut pm, &fb.ui_bold, &header, bar_x + 8.0, 9.0, bar_w - 16.0, 11.5, [235, 245, 248, 255], TextAlign::Center, false);

    Some((pm, win_x + min_x, win_y + min_y))
}

