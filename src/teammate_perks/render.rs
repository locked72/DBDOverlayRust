use super::*;

pub(super) fn blit_crisp_diamond_tile(pm: &mut Pixmap, tile: &CapturedTile, cx: f32, cy: f32, diameter: f32) {
    if tile.width < 4 || tile.height < 4 || diameter < 6.0 {
        return;
    }
    let target_u = diameter.round().max(6.0) as u32;
    let Some(sharp) = cached_sharpened_tile(tile, target_u) else {
        return;
    };
    let rw = target_u as i32;
    let rh = target_u as i32;

    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let dst = pm.data_mut();
    let ox = (cx - rw as f32 * 0.5).round() as i32;
    let oy = (cy - rh as f32 * 0.5).round() as i32;
    let clip_r = diameter * 0.485;

    for y in 0..rh {
        let py = oy + y;
        if py < 0 || py >= ph {
            continue;
        }
        let dy = (py as f32 + 0.5) - cy;
        for x in 0..rw {
            let px = ox + x;
            if px < 0 || px >= pw {
                continue;
            }
            let dx = (px as f32 + 0.5) - cx;
            let dist = dx.abs() + dy.abs();
            let cov = (clip_r + 0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.002 {
                continue;
            }
            let si = ((y * rw + x) * 4) as usize;
            let sr = sharp[si] as f32 / 255.0;
            let sg = sharp[si + 1] as f32 / 255.0;
            let sb = sharp[si + 2] as f32 / 255.0;

            let di = ((py * pw + px) * 4) as usize;
            let dr = dst[di] as f32 / 255.0;
            let dg = dst[di + 1] as f32 / 255.0;
            let db = dst[di + 2] as f32 / 255.0;
            let da = dst[di + 3] as f32 / 255.0;
            let inv = 1.0 - cov;

            dst[di] = ((sr * cov + dr * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 1] = ((sg * cov + dg * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 2] = ((sb * cov + db * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 3] = ((cov + da * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    draw_diamond_border(pm, cx, cy, diameter * 0.49);
}

pub(super) struct PerksLayout {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) scale: f32,
    pub(super) pitch: f32,
    pub(super) diamond: f32,
    pub(super) step_x: f32,
    pub(super) step_y: f32,
}

pub fn teammate_perks_bounds_vp(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<(i32, i32, u32, u32)> {
    let layout = teammate_perks_layout_vp(
        cfg,
        state,
        vp,
        hud_scale_pct,
        enabled_override,
        edit_override,
    )?;
    Some((layout.x, layout.y, layout.width, layout.height))
}

pub(super) fn teammate_perks_layout_vp(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<PerksLayout> {
    teammate_perks_layout_vp_impl(
        cfg,
        state,
        vp,
        hud_scale_pct,
        enabled_override,
        edit_override,
        false,
    )
}

fn teammate_perks_layout_vp_impl(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
    record_placement: bool,
) -> Option<PerksLayout> {
    if !enabled_override || !(state.any_assigned() || edit_override) {
        return None;
    }
    let (gx, gy, gw, sh, lw, lh) = if let Some(v) = vp {
        (v.phys.x, v.phys.y, v.phys.width, v.phys.height, v.logical_w, v.logical_h)
    } else {
        let (pw, ph) = crate::capture::primary_screen_size();
        (0, 0, pw, ph, pw, ph)
    };
    let game_win = vp.map(|v| v.phys);
    let sx = gw.max(1) as f32 / lw.max(1) as f32;
    let sy = sh.max(1) as f32 / lh.max(1) as f32;
    let res_k = crate::cv_util::ui_ref_scale(lw as f32, lh as f32);
    let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let k = res_k * hud_s * sy;
    let kx = res_k * hud_s * sx;
    let pitch = 88.5 * k;
    let horizontal_mode = cfg.tp_layout_mode == 0;

    let size = cfg.tp_size_mode.clamp(0, 2) as usize;
    let slot1_y = crate::cv_util::hud_y_px_for_size(HUD_PORTRAIT_Y[1], lw as f32, lh as f32, hud_scale_pct) * sy;

    let pad_y_2x2 = (7.0 * k).max(4.0);
    let (diamond, stack_x, stack_y, cluster_w, total_h, def_x, def_y) = if horizontal_mode {
        let (diamond, stack_x, stack_y) = perk_layout_metrics(true, size, k);
        let step_x = diamond + 4.0 * k;
        let cw = (step_x * 3.0 + diamond + 14.0 * k).ceil() as u32;
        let th = (pitch * 2.0 + diamond + 16.0 * k).ceil() as u32;
        let dx = if cfg.tp_position_mode == 1 || cw as f32 > (HUD_PORTRAIT_X - 42.0) * kx {
            (HUD_RIGHT_X * kx).round() as i32
        } else {
            ((HUD_PORTRAIT_X - 42.0) * kx - cw as f32).round().max(4.0) as i32
        };
        let dy = (slot1_y - diamond * 0.5 - 8.0 * k).round().max(2.0) as i32;
        (diamond, stack_x, stack_y, cw, th, dx, dy)
    } else {
        // Under vertical stretch (`sy > sx`, e.g. 1920x1080 -> 1920x1200) or horizontal squish,
        // left-of-portraits 2x2 width is bounded by `kx` while vertical `pitch` stays aligned to `k`.
        let mut k_2x2 = if cfg.tp_position_mode == 0 { k.min(kx) } else { k };
        let (mut diamond, mut stack_x, mut stack_y) = perk_layout_metrics(false, size, k_2x2);
        let mut pad_x = (6.0 * k_2x2).max(4.0);
        let portrait_clear_right = ((HUD_PORTRAIT_X - 28.0) * kx).floor() as i32 - 2;
        if cfg.tp_position_mode == 0 && portrait_clear_right > 16 {
            let raw_w = stack_x * 2.0 + diamond + pad_x;
            if raw_w.ceil() as i32 > portrait_clear_right {
                let avail = (portrait_clear_right as f32 - pad_x - 0.5).max(12.0);
                let shrink = (avail / (stack_x * 2.0 + diamond)).clamp(0.4, 1.0);
                k_2x2 *= shrink;
                (diamond, stack_x, stack_y) = perk_layout_metrics(false, size, k_2x2);
                pad_x = ((portrait_clear_right as f32 - (stack_x * 2.0 + diamond)).floor())
                    .clamp(0.0, (6.0 * k_2x2).max(2.0));
            }
        }
        let mut cw = (stack_x * 2.0 + diamond + pad_x).ceil() as u32;
        if cfg.tp_position_mode == 0 && portrait_clear_right > 16 {
            cw = cw.min(portrait_clear_right as u32);
        }
        let th = (pitch * 2.0 + stack_y * 2.0 + diamond + pad_y_2x2 * 2.0).ceil() as u32;
        let dx = if cfg.tp_position_mode == 1 {
            (HUD_RIGHT_X * kx).round() as i32
        } else {
            let max_left = (portrait_clear_right - cw as i32).max(0);
            let ideal = (HUD_CLUSTER_X * kx - cw as f32 * 0.5).round() as i32;
            ideal.clamp(0, max_left)
        };
        let dy = (slot1_y - (stack_y + diamond * 0.5 + pad_y_2x2)).round().max(2.0) as i32;
        (diamond, stack_x, stack_y, cw, th, dx, dy)
    };

    let custom = !(cfg.teammate_perks.x == -1 && cfg.teammate_perks.y == -1);
    let (ox, oy) = if custom {
        let saved_x = if cfg.teammate_perks.x != -1 {
            cfg.teammate_perks.x
        } else {
            gx + def_x
        };
        let saved_y = if cfg.teammate_perks.y != -1 {
            cfg.teammate_perks.y
        } else {
            gy + def_y
        };
        let res = crate::overlay::resolve_custom_overlay_position_live(
            record_placement.then_some(crate::overlay::OverlayId::TeammatePerks),
            (saved_x, saved_y),
            (cluster_w as i32, total_h as i32),
            crate::overlay::overlay_size_signature(cfg, crate::overlay::OverlayId::TeammatePerks),
            (gx, gy, gw, sh),
            game_win,
            edit_override,
        );
        (res.x, res.y)
    } else {
        if record_placement {
            crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::TeammatePerks);
        }
        crate::overlay::resolve_default_overlay_position(
            (gx + def_x, gy + def_y),
            (cluster_w as i32, total_h as i32),
            (gx, gy, gw, sh),
        )
    };

    Some(PerksLayout {
        x: ox, y: oy, width: cluster_w.max(16), height: total_h.max(16),
        scale: k, pitch, diamond, step_x: stack_x, step_y: stack_y,
    })
}

/// Renders the horizontal or diamond layout next to the portrait HUD.
#[cfg(test)]
pub fn render_teammate_perks_overlay(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
) -> Option<(Pixmap, i32, i32)> {
    render_teammate_perks_overlay_ex(
        cfg,
        state,
        game,
        cfg.hud_scale_pct,
        cfg.tp_enabled || cfg.teammate_perks.enabled,
        cfg.edit_mode,
    )
}

/// Zero-clone variant of `render_teammate_perks_overlay` taking explicit HUD scale / enable / edit overrides.
#[cfg_attr(not(test), allow(dead_code))]
pub fn render_teammate_perks_overlay_ex(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<(Pixmap, i32, i32)> {
    render_teammate_perks_overlay_vp(
        cfg,
        state,
        game.map(crate::capture::GameViewport::unstretched),
        hud_scale_pct,
        enabled_override,
        edit_override,
    )
}

/// Viewport-aware Teammate Perks overlay renderer supporting 16:9, 16:10 letterboxed, native 4:3/5:4, and stretched resolutions.
pub fn render_teammate_perks_overlay_vp(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<(Pixmap, i32, i32)> {
    render_teammate_perks_overlay_vp_impl(
        cfg,
        state,
        vp,
        hud_scale_pct,
        enabled_override,
        edit_override,
        true,
    )
}

/// Side-effect-free Teammate Perks renderer for Settings live preview (never modifies recorded live overlay placements).
pub fn render_teammate_perks_preview_vp(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
) -> Option<(Pixmap, i32, i32)> {
    render_teammate_perks_overlay_vp_impl(cfg, state, vp, hud_scale_pct, true, false, false)
}

fn render_teammate_perks_overlay_vp_impl(
    cfg: &Config,
    state: &TeammatePerksState,
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
    record_placement: bool,
) -> Option<(Pixmap, i32, i32)> {
    let PerksLayout { x: ox, y: oy, width: cluster_w, height: total_h,
        scale: k, pitch, diamond, step_x: stack_x, step_y: stack_y } =
        teammate_perks_layout_vp_impl(
            cfg,
            state,
            vp,
            hud_scale_pct,
            enabled_override,
            edit_override,
            record_placement,
        )?;
    let horizontal_mode = cfg.tp_layout_mode == 0;
    let mut pm = Pixmap::new(cluster_w.max(16), total_h.max(16))?;

    for slot in 1..4 {
        let positions: [(f32, f32); 4] = if horizontal_mode {
            let cy = diamond * 0.5 + 8.0 * k + (slot - 1) as f32 * pitch;
            let step_x = diamond + 4.0 * k;
            let x0 = diamond * 0.5 + 7.0 * k;
            [
                (x0, cy),
                (x0 + step_x, cy),
                (x0 + step_x * 2.0, cy),
                (x0 + step_x * 3.0, cy),
            ]
        } else {
            let cx = cluster_w as f32 * 0.5;
            let pad_y_2x2 = (7.0 * k).max(4.0);
            let cy = stack_y + diamond * 0.5 + pad_y_2x2 + (slot - 1) as f32 * pitch;
            [
                (cx, cy + stack_y),
                (cx + stack_x, cy),
                (cx - stack_x, cy),
                (cx, cy - stack_y),
            ]
        };

        if cfg.ui_theme.is_glass() && (state.slots[slot].is_some() || edit_override) {
            let half = diamond * 0.5 + (2.0 * k).clamp(0.8, 2.0);
            let top = positions.iter().map(|pos| pos.1).fold(f32::INFINITY, f32::min) - half;
            let bottom = positions.iter().map(|pos| pos.1).fold(f32::NEG_INFINITY, f32::max) + half;
            crate::overlay::glass_plate(&mut pm, 1.0, top, cluster_w as f32 - 2.0, bottom - top, 8.0 * k);
        }
        if let Some(ref sp) = state.slots[slot] {
            for (pi, &(px, py)) in positions.iter().enumerate() {
                if let Some(tile) = sp.tiles[pi].as_ref().filter(|tile| tile.demo || tile.catalog_id.is_some()) {
                    draw_diamond_backing(&mut pm, px, py, diamond * 0.50);
                    blit_crisp_diamond_tile(&mut pm, tile, px, py, diamond);
                } else {
                    draw_empty_diamond(&mut pm, px, py, diamond * 0.45, cfg.ui_theme.is_quiet());
                }
            }
        } else if edit_override {
            for &(px, py) in &positions {
                draw_empty_diamond(&mut pm, px, py, diamond * 0.45, cfg.ui_theme.is_quiet());
            }
        }
    }

    if edit_override {
        stroke_round_rect(&mut pm, 1.0, 1.0, cluster_w as f32 - 2.0, total_h as f32 - 2.0, 6.0, 2.0, [245, 158, 11, 255]);
    }
    Some((pm, ox, oy))
}

pub(super) fn draw_diamond_backing(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(10, 12, 16, 232));
        fill.anti_alias = true;
        pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
    }
}

pub(super) fn draw_diamond_border(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut outer = Paint::default();
        outer.set_color(Color::from_rgba8(8, 10, 14, 215));
        outer.anti_alias = true;
        pm.stroke_path(&p, &outer, &Stroke { width: 2.2, ..Default::default() }, Transform::identity(), None);

        let mut stroke = Paint::default();
        stroke.set_color(Color::from_rgba8(212, 220, 238, 210));
        stroke.anti_alias = true;
        pm.stroke_path(&p, &stroke, &Stroke { width: 1.15, ..Default::default() }, Transform::identity(), None);
    }
}

pub(super) fn draw_empty_diamond(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, quiet: bool) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut fill = Paint::default();
        let fc = if quiet { [18, 19, 22, 196] } else { [18, 20, 28, 200] };
        fill.set_color(Color::from_rgba8(fc[0], fc[1], fc[2], fc[3]));
        fill.anti_alias = true;
        pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
        let mut stroke = Paint::default();
        let sc = if quiet { [94, 98, 108, 210] } else { [70, 78, 98, 210] };
        stroke.set_color(Color::from_rgba8(sc[0], sc[1], sc[2], sc[3]));
        stroke.anti_alias = true;
        pm.stroke_path(&p, &stroke, &Stroke { width: 1.2, ..Default::default() }, Transform::identity(), None);
    }
}

