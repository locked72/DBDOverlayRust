use super::*;


pub(super) fn ds_perk_icon() -> Option<&'static Pixmap> {
    static ICON: OnceLock<Option<Pixmap>> = OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../../assets/ui/hud/ds_perk_icon.png");
        let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
        let (w, h) = rgba.dimensions();
        let mut pm = Pixmap::new(w, h)?;
        for (src, dst) in rgba.as_raw().chunks_exact(4).zip(pm.data_mut().chunks_exact_mut(4)) {
            let a = u16::from(src[3]);
            // Premultiply RGBA for tiny-skia
            dst[0] = ((u16::from(src[0]) * a + 127) / 255) as u8;
            dst[1] = ((u16::from(src[1]) * a + 127) / 255) as u8;
            dst[2] = ((u16::from(src[2]) * a + 127) / 255) as u8;
            dst[3] = src[3];
        }
        Some(pm)
    })
    .as_ref()
}

pub(super) fn rounded_diamond_path(cx: f32, cy: f32, rad: f32, corner_r: f32) -> Option<SkiaPath> {
    let cr = corner_r.clamp(0.0, rad * 0.25);
    if cr <= 0.4 {
        return diamond_path(cx, cy, rad);
    }
    // Distance along each diamond edge from the sharp vertex (each edge is at 45° so dx = dy = d)
    let d = cr * 0.70710677;
    let mut pb = PathBuilder::new();
    // Top corner
    pb.move_to(cx - d, cy - rad + d);
    pb.quad_to(cx, cy - rad, cx + d, cy - rad + d);
    // Right corner
    pb.line_to(cx + rad - d, cy - d);
    pb.quad_to(cx + rad, cy, cx + rad - d, cy + d);
    // Bottom corner
    pb.line_to(cx + d, cy + rad - d);
    pb.quad_to(cx, cy + rad, cx - d, cy + rad - d);
    // Left corner
    pb.line_to(cx - rad + d, cy + d);
    pb.quad_to(cx - rad, cy, cx - rad + d, cy - d);
    pb.close();
    pb.finish()
}

pub(super) fn diamond_path(cx: f32, cy: f32, rad: f32) -> Option<SkiaPath> {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - rad);
    pb.line_to(cx + rad, cy);
    pb.line_to(cx, cy + rad);
    pb.line_to(cx - rad, cy);
    pb.close();
    pb.finish()
}

/// Builds a clockwise perimeter path starting at top vertex `(cx, cy - rad)` covering `fraction` (0..=1)
/// of all 4 edges of the diamond, so the remaining DS time traces cleanly around the perk border.
pub(super) fn diamond_perimeter_path(cx: f32, cy: f32, rad: f32, fraction: f32) -> Option<SkiaPath> {
    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.002 {
        return None;
    }
    let verts = [
        (cx, cy - rad),
        (cx + rad, cy),
        (cx, cy + rad),
        (cx - rad, cy),
        (cx, cy - rad),
    ];
    let total_edges = frac * 4.0;
    let mut pb = PathBuilder::new();
    pb.move_to(verts[0].0, verts[0].1);
    for edge in 0..4 {
        let edge_start = edge as f32;
        if total_edges <= edge_start {
            break;
        }
        let t = (total_edges - edge_start).clamp(0.0, 1.0);
        let (x0, y0) = verts[edge];
        let (x1, y1) = verts[edge + 1];
        pb.line_to(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        if t < 1.0 {
            break;
        }
    }
    if frac >= 0.998 {
        pb.close();
    }
    pb.finish()
}

/// Builds a clockwise interior wedge inside the 45° diamond whose end ray matches `diamond_perimeter_path`
/// at every fraction (0..=1) with zero angular drift.
pub(super) fn diamond_remaining_wedge(cx: f32, cy: f32, inner_rad: f32, remaining_frac: f32) -> Option<SkiaPath> {
    let rem = remaining_frac.clamp(0.0, 1.0);
    if rem <= 0.004 {
        return None;
    }
    if rem >= 0.996 {
        return diamond_path(cx, cy, inner_rad);
    }
    let verts = [
        (cx, cy - inner_rad),
        (cx + inner_rad, cy),
        (cx, cy + inner_rad),
        (cx - inner_rad, cy),
        (cx, cy - inner_rad),
    ];
    let total_edges = rem * 4.0;
    let mut sp = PathBuilder::new();
    sp.move_to(cx, cy);
    sp.line_to(verts[0].0, verts[0].1);
    for edge in 0..4 {
        let edge_start = edge as f32;
        if total_edges <= edge_start {
            break;
        }
        let t = (total_edges - edge_start).clamp(0.0, 1.0);
        let (x0, y0) = verts[edge];
        let (x1, y1) = verts[edge + 1];
        sp.line_to(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        if t < 1.0 {
            break;
        }
    }
    sp.close();
    sp.finish()
}

pub(super) fn fill_diamond_gradient(
    pm: &mut Pixmap,
    path: &SkiaPath,
    cx: f32,
    cy: f32,
    rad: f32,
    top_col: [u8; 4],
    bot_col: [u8; 4],
) {
    let mut paint = Paint::default();
    paint.anti_alias = true;
    let stops = vec![
        GradientStop::new(0.0, Color::from_rgba8(top_col[0], top_col[1], top_col[2], top_col[3])),
        GradientStop::new(1.0, Color::from_rgba8(bot_col[0], bot_col[1], bot_col[2], bot_col[3])),
    ];
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(cx - rad * 0.55, cy - rad * 0.85),
        Point::from_xy(cx + rad * 0.55, cy + rad * 0.85),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(bot_col[0], bot_col[1], bot_col[2], bot_col[3]));
    }
    pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Draws the official Decisive Strike perk icon centered at `(cx, cy)` scaled to `icon_size`
/// with optional soft white/violet glow behind it (matching dbdoverlaytools.com).
pub(super) fn draw_ds_icon_centered(pm: &mut Pixmap, cx: f32, cy: f32, icon_size: f32, opacity: f32, glow: bool) {
    let Some(icon) = ds_perk_icon() else { return };
    let scale = icon_size / (icon.width().max(icon.height()).max(1) as f32);
    let draw_w = icon.width() as f32 * scale;
    let draw_h = icon.height() as f32 * scale;
    let tx = cx - draw_w * 0.5;
    let ty = cy - draw_h * 0.5;
    if glow {
        let g = (1.3 * (icon_size / 44.0)).clamp(0.7, 2.4);
        let glow_paint = PixmapPaint {
            opacity: (opacity * 0.24).clamp(0.0, 1.0),
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        for &(dx, dy) in &[(-g, 0.0), (g, 0.0), (0.0, -g), (0.0, g)] {
            pm.draw_pixmap(
                0,
                0,
                icon.as_ref(),
                &glow_paint,
                Transform::from_scale(scale, scale).post_translate(tx + dx, ty + dy),
                None,
            );
        }
    }
    let main_paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    pm.draw_pixmap(
        0,
        0,
        icon.as_ref(),
        &main_paint,
        Transform::from_scale(scale, scale).post_translate(tx, ty),
        None,
    );
}

/// Draws vibrant neon magenta countdown numerals with layered outer glow + crisp dark readability backing,
/// matching the dbdoverlaytools.com DS timer aesthetic.
pub(super) fn draw_neon_ds_text(
    pm: &mut Pixmap,
    font: &ab_glyph::FontArc,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    core_rgba: [u8; 4],
    glow_rgb: [u8; 3],
    draw_k: f32,
) {
    let a_scale = core_rgba[3] as f32 / 255.0;
    let g_outer = (2.8 * draw_k).clamp(1.4, 5.0);
    let g_mid = (1.45 * draw_k).clamp(0.8, 2.8);
    let dark_o = (1.15 * draw_k).clamp(0.7, 2.2);

    // 1. Wide soft neon outer bloom
    let outer_col = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (64.0 * a_scale) as u8];
    for &(dx, dy) in &[
        (-g_outer, 0.0), (g_outer, 0.0), (0.0, -g_outer), (0.0, g_outer),
        (-g_outer * 0.72, -g_outer * 0.72), (g_outer * 0.72, -g_outer * 0.72),
        (-g_outer * 0.72, g_outer * 0.72), (g_outer * 0.72, g_outer * 0.72),
    ] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, outer_col, TextAlign::Center, false);
    }

    // 2. Inner rich neon halo
    let mid_col = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (152.0 * a_scale) as u8];
    for &(dx, dy) in &[(-g_mid, 0.0), (g_mid, 0.0), (0.0, -g_mid), (0.0, g_mid)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, mid_col, TextAlign::Center, false);
    }

    // 3. Soft deep-plum contrast edge so bright snow maps never wash out the timer while preserving neon softness
    let dark_col = [24, 4, 34, (118.0 * a_scale) as u8];
    for &(dx, dy) in &[(-dark_o, dark_o), (dark_o, dark_o), (0.0, dark_o * 1.1)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, dark_col, TextAlign::Center, false);
    }

    // 4. Crisp luminous foreground glyph
    draw_text(pm, font, text, x, y, max_w, px, core_rgba, TextAlign::Center, false);
}

/// Renders the Decisive Strike 60s overlay (dbdoverlaytools.com Perk Diamond + Conic Sweep OR Modern Purple Capsules)
#[cfg(test)]
pub fn render_ds_overlay(cfg: &Config, slots: &[DsSlotDisplay; 4], game: Option<crate::capture::WindowRect>) -> Option<(Pixmap, i32, i32)> {
    render_ds_overlay_ex(cfg, slots, game, cfg.hud_scale_pct, cfg.edit_mode, cfg.ds_always_show_slots)
}

/// Zero-clone variant of `render_ds_overlay` taking explicit HUD scale / edit / always-show overrides.
#[cfg_attr(not(test), allow(dead_code))]
pub fn render_ds_overlay_ex(
    cfg: &Config,
    slots: &[DsSlotDisplay; 4],
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    edit_override: bool,
    always_show_slots: bool,
) -> Option<(Pixmap, i32, i32)> {
    render_ds_overlay_vp(
        cfg,
        slots,
        game.map(crate::capture::GameViewport::unstretched),
        hud_scale_pct,
        edit_override,
        always_show_slots,
    )
}

/// Viewport-aware DS overlay renderer supporting 16:9, 16:10 letterboxed, native 4:3/5:4, and stretched resolutions.
pub fn render_ds_overlay_vp(
    cfg: &Config,
    slots: &[DsSlotDisplay; 4],
    vp: Option<crate::capture::GameViewport>,
    hud_scale_pct: i32,
    edit_override: bool,
    always_show_slots: bool,
) -> Option<(Pixmap, i32, i32)> {
    let any_show = always_show_slots
        || edit_override
        || slots.iter().any(|s| s.active || (s.last_status == SurvivorHudStatus::Hooked && !s.ds_used));
    if !any_show {
        return None;
    }

    let (gx, gy, gw, sh, lw, lh) = if let Some(v) = vp {
        (v.phys.x, v.phys.y, v.phys.width, v.phys.height, v.logical_w, v.logical_h)
    } else {
        let (x, y, w, h) = crate::capture::game_bounds(None);
        (x, y, w, h, w, h)
    };
    let (vx, vy, vw, vh) = crate::capture::virtual_screen_bounds();
    let sx = gw.max(1) as f32 / lw.max(1) as f32;
    let sy = sh.max(1) as f32 / lh.max(1) as f32;
    let res_k = crate::cv_util::ui_ref_scale(lw as f32, lh as f32);
    let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let hud_k = res_k * hud_s * sy;
    let hud_kx = res_k * hud_s * sx;
    let user_k = (cfg.ds.scale as f32 / 100.0).clamp(0.6, 1.8);
    let pitch = 88.5 * hud_k;
    let slot0_y = crate::cv_util::hud_y_px_for_size(REF_PORTRAIT_Y[0], lw as f32, lh as f32, hud_scale_pct) * sy;

    let base_rad = (31.0 * hud_k * user_k).min(pitch * 0.44);
    let eff_rad = if cfg.ds_style == 0 && cfg.ds_position_mode == 0 {
        // Keep left-of-portraits diamond cleanly to the left of the survivor portrait circle (`x = 84..172`)
        // even when DS scale is boosted to 140-180% so it never overlaps portraits or self-occludes HUD scans.
        base_rad.min(34.0 * hud_kx)
    } else {
        base_rad
    };
    let draw_k_global = (eff_rad / 30.0).clamp(0.45, 2.6);
    let diamond_margin_top = (eff_rad + 10.0 * draw_k_global).ceil();
    let diamond_margin_bot = (eff_rad + 20.0 * draw_k_global).ceil();
    let cap_h = (34.0 * hud_k * user_k).min(pitch * 0.78);
    let cap_margin = (cap_h * 0.5 + 10.0).ceil();

    let (w, h, ox, oy) = if cfg.ds_style == 0 {
        // dbdoverlaytools.com style: Standalone Perk Diamond + Conic Magenta Sweep + Bottom Neon Countdown
        let w = (eff_rad * 2.0 + 14.0 * draw_k_global).ceil().max(56.0) as u32;
        let h = (pitch * 3.0 + diamond_margin_top + diamond_margin_bot).ceil() as u32;
        let default_x = match cfg.ds_position_mode {
            1 => (REF_RIGHT_X * hud_kx - w as f32 * 0.5).round() as i32,
            _ => {
                let left_x = (REF_LEFT_X * hud_kx - w as f32 * 0.5).round().max(3.0) as i32;
                let max_right = (85.0 * hud_kx).round() as i32;
                if left_x + w as i32 > max_right {
                    (max_right - w as i32).max(2)
                } else {
                    left_x
                }
            }
        };
        let default_y = (slot0_y - diamond_margin_top).round().max(4.0) as i32;
        let custom = cfg.ds_position_mode == 2 && !(cfg.ds.x == -1 && cfg.ds.y == -1);
        let x = if custom { cfg.ds.x } else { gx + default_x };
        let y = if custom { cfg.ds.y } else { gy + default_y };
        (w, h, x.clamp(vx, (vx + vw - w as i32).max(vx)), y.clamp(vy, (vy + vh - h as i32).max(vy)))
    } else {
        // Modern HUD Capsules with embedded Decisive Strike icon (keep clear of survivor nicknames `x=178..286`!)
        let w = (192.0 * hud_k * user_k).ceil().max(134.0) as u32;
        let h = (pitch * 3.0 + cap_margin * 2.0).ceil() as u32;
        let default_x = match cfg.ds_position_mode {
            1 => (REF_RIGHT_X * hud_kx).round() as i32,
            _ => (REF_RIGHT_X * hud_kx).round() as i32,
        };
        let default_y = (slot0_y - cap_margin).round().max(4.0) as i32;
        let custom = cfg.ds_position_mode == 2 && !(cfg.ds.x == -1 && cfg.ds.y == -1);
        let x = if custom { cfg.ds.x } else { gx + default_x };
        let y = if custom { cfg.ds.y } else { gy + default_y };
        (w, h, x.clamp(vx, (vx + vw - w as i32).max(vx)), y.clamp(vy, (vy + vh - h as i32).max(vy)))
    };

    let mut pm = Pixmap::new(w.max(16), h.max(16))?;
    let fb = fonts();
    let glass = cfg.ui_theme.is_glass();
    let quiet = cfg.ui_theme.is_quiet();
    let digit_font = if cfg.use_square_font {
        &fb.square
    } else if quiet {
        &fb.ui_bold
    } else {
        &fb.ds_heavy
    };
    let cap_digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };

    for i in 0..4 {
        let s = slots[i];
        let show_hooked = s.last_status == SurvivorHudStatus::Hooked && !s.ds_used;
        if !s.active && !always_show_slots && !edit_override && !show_hooked {
            continue;
        }
        let cy = if cfg.ds_style == 0 {
            diamond_margin_top + i as f32 * pitch
        } else {
            cap_margin + i as f32 * pitch
        };

        let urgent = s.active && !s.expired && s.remaining_sec <= 10.0;
        let rem_frac = (1.0 - s.progress_fraction as f32).clamp(0.0, 1.0);

        if cfg.ds_style == 0 && quiet {
            // ── Quiet Graphite: calm DBD Tier-3 purple perk diamond (#7A3C9E) + crisp outlined bone digits ──
            let cx = w as f32 * 0.5;
            let rad = eff_rad;
            let draw_k = draw_k_global;
            let corner_r = rad * 0.11;

            if let Some(sh_outer) = rounded_diamond_path(cx, cy + 1.2 * draw_k, rad + 2.4 * draw_k, corner_r) {
                let mut sp = Paint::default();
                let a = if s.expired { (54.0 * s.progress_fraction as f32) as u8 } else { 78 };
                sp.set_color(Color::from_rgba8(6, 6, 8, a));
                sp.anti_alias = true;
                pm.fill_path(&sh_outer, &sp, FillRule::Winding, Transform::identity(), None);
            }

            if let Some(diamond) = rounded_diamond_path(cx, cy, rad, corner_r) {
                // Calm Tier-3 Very Rare DBD Purple (#7A3C9E -> #3C1D52), zero neon magenta bloom
                let (top_c, bot_c) = if s.expired {
                    let a = (200.0 * s.progress_fraction as f32) as u8;
                    ([74, 38, 96, a], [38, 20, 52, a])
                } else if s.active {
                    ([122, 60, 158, 242], [60, 29, 82, 248])
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([92, 46, 120, 232], [46, 22, 64, 240])
                } else {
                    ([52, 28, 68, 206], [28, 16, 38, 218])
                };
                fill_diamond_gradient(&mut pm, &diamond, cx, cy, rad, top_c, bot_c);

                // Dim the elapsed sector cleanly under the white perk icon
                if s.active && !s.expired && rem_frac < 0.996 {
                    if let Some(el_wedge) = diamond_elapsed_wedge(cx, cy, rad * 0.96, rem_frac) {
                        let mut ep = Paint::default();
                        ep.set_color(Color::from_rgba8(10, 8, 14, 174));
                        ep.anti_alias = true;
                        pm.fill_path(&el_wedge, &ep, FillRule::Winding, Transform::identity(), None);
                    }
                }

                // Crisp official white DS perk icon (no neon glow)
                let icon_opacity = if s.active && !s.expired {
                    0.96
                } else if s.expired {
                    (0.68 * s.progress_fraction as f32).clamp(0.0, 1.0)
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    0.82
                } else {
                    0.46
                };
                draw_ds_icon_centered(
                    &mut pm,
                    cx,
                    cy - 0.5 * draw_k,
                    rad * 1.44,
                    icon_opacity,
                    false,
                );

                // Subtle DBD-native outer bone rim with dark shadow backing for Ormond snow legibility
                let mut dark_rim = Paint::default();
                let rim_a = if s.expired { (190.0 * s.progress_fraction as f32) as u8 } else { 225 };
                dark_rim.set_color(Color::from_rgba8(10, 8, 12, rim_a));
                dark_rim.anti_alias = true;
                pm.stroke_path(
                    &diamond,
                    &dark_rim,
                    &Stroke {
                        width: (2.6 * draw_k).max(1.6),
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );

                let mut bone_rim = Paint::default();
                let bone_a = if s.expired {
                    (130.0 * s.progress_fraction as f32) as u8
                } else if s.active || s.last_status == SurvivorHudStatus::Hooked {
                    155
                } else {
                    95
                };
                bone_rim.set_color(Color::from_rgba8(236, 233, 226, bone_a));
                bone_rim.anti_alias = true;
                pm.stroke_path(
                    &diamond,
                    &bone_rim,
                    &Stroke {
                        width: (1.25 * draw_k).max(0.95),
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );

                // Clean perimeter progress trace (bone white, warm amber only at <= 10s)
                if s.active && !s.expired {
                    if let Some(arc) = diamond_perimeter_path(cx, cy, rad, rem_frac) {
                        let mut ap = Paint::default();
                        let col = if urgent {
                            Color::from_rgba8(240, 184, 96, 245)
                        } else {
                            Color::from_rgba8(242, 239, 232, 235)
                        };
                        ap.set_color(col);
                        ap.anti_alias = true;
                        pm.stroke_path(
                            &arc,
                            &ap,
                            &Stroke {
                                width: (1.85 * draw_k).max(1.2),
                                line_cap: LineCap::Round,
                                line_join: LineJoin::Round,
                                ..Default::default()
                            },
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }

            // Crisp outlined white/bone countdown digits (warm highlight strictly at <= 10s)
            let num_sz = (19.5 * draw_k).clamp(11.0, 44.0);
            let bottom_y = cy + rad - num_sz * 0.56;
            let out_col = [8, 8, 10, 242];
            if s.active && !s.expired {
                let sec_txt = format!("{:.0}", s.remaining_sec.ceil());
                let core = if urgent {
                    [240, 184, 96, 255] // warm highlight <= 10s
                } else {
                    [242, 239, 232, 255] // crisp bone white
                };
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    digit_font,
                    &sec_txt,
                    cx - rad * 1.1,
                    bottom_y,
                    rad * 2.2,
                    num_sz,
                    core,
                    out_col,
                    TextAlign::Center,
                );
            } else if s.expired {
                let a = (225.0 * s.progress_fraction as f32) as u8;
                let sz = (11.5 * draw_k).clamp(8.5, 26.0);
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("НЕТ", "OFF"),
                    cx - rad,
                    cy + rad - sz * 0.56,
                    rad * 2.0,
                    sz,
                    [196, 198, 204, a],
                    [8, 8, 10, a],
                    TextAlign::Center,
                );
            } else if s.last_status == SurvivorHudStatus::Hooked {
                let sz = (11.0 * draw_k).clamp(8.0, 24.0);
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("КРЮК", "HOOK"),
                    cx - rad * 1.05,
                    cy + rad - sz * 0.56,
                    rad * 2.1,
                    sz,
                    [236, 233, 226, 245],
                    out_col,
                    TextAlign::Center,
                );
            } else {
                let sz = (11.5 * draw_k).clamp(8.5, 26.0);
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}", i + 1),
                    cx - rad * 0.9,
                    cy + rad - sz * 0.58,
                    rad * 1.8,
                    sz,
                    [202, 206, 214, 220],
                    [8, 8, 10, 215],
                    TextAlign::Center,
                );
            }
        } else if cfg.ds_style == 0 {
            // ── dbdoverlaytools.com Decisive Strike Perk Diamond ──
            let cx = w as f32 * 0.5;
            let rad = eff_rad;
            let draw_k = draw_k_global;
            let corner_r = rad * 0.11;

            // 1. Soft dark ambient drop shadow behind the perk silhouette
            if let Some(sh_outer) = rounded_diamond_path(cx, cy + 1.2 * draw_k, rad + 2.8 * draw_k, corner_r) {
                let mut sp = Paint::default();
                let a = if s.expired { (56.0 * s.progress_fraction as f32) as u8 } else { 62 };
                sp.set_color(Color::from_rgba8(6, 2, 10, a));
                sp.anti_alias = true;
                pm.fill_path(&sh_outer, &sp, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(sh_inner) = rounded_diamond_path(cx, cy + 0.8 * draw_k, rad + 1.1 * draw_k, corner_r) {
                let mut sp = Paint::default();
                let a = if s.expired { (110.0 * s.progress_fraction as f32) as u8 } else { 132 };
                sp.set_color(Color::from_rgba8(8, 3, 14, a));
                sp.anti_alias = true;
                pm.fill_path(&sh_inner, &sp, FillRule::Winding, Transform::identity(), None);
            }

            if let Some(diamond) = rounded_diamond_path(cx, cy, rad, corner_r) {
                // 2. Tier 3 Very Rare DBD Purple perk base surface
                let (top_c, bot_c) = if s.expired {
                    let a = (205.0 * s.progress_fraction as f32) as u8;
                    ([64, 24, 78, a], [32, 12, 42, a])
                } else if s.active {
                    if glass {
                        ([104, 34, 128, 226], [56, 16, 74, 236])
                    } else {
                        ([108, 34, 134, 248], [54, 14, 72, 252])
                    }
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([74, 24, 90, 234], [36, 12, 48, 242])
                } else {
                    ([46, 20, 58, if glass { 166 } else { 198 }], [24, 10, 32, if glass { 184 } else { 214 }])
                };
                fill_diamond_gradient(&mut pm, &diamond, cx, cy, rad, top_c, bot_c);

                // Subtle DBD perk cloudy inner texture highlight
                if s.active && !s.expired {
                    if let Some(inner_mist) = rounded_diamond_path(cx, cy, rad * 0.78, corner_r * 0.8) {
                        fill_diamond_gradient(
                            &mut pm,
                            &inner_mist,
                            cx,
                            cy,
                            rad * 0.78,
                            [184, 86, 214, 48],
                            [82, 22, 104, 10],
                        );
                    }
                }

                // Thin dark charcoal DBD perk inner border (just like dbdoverlaytools.com)
                let mut rim = Paint::default();
                let rim_a = if s.expired {
                    (200.0 * s.progress_fraction as f32) as u8
                } else if s.active || s.last_status == SurvivorHudStatus::Hooked {
                    236
                } else {
                    168
                };
                rim.set_color(Color::from_rgba8(14, 6, 20, rim_a));
                rim.anti_alias = true;
                pm.stroke_path(
                    &diamond,
                    &rim,
                    &Stroke {
                        width: (2.2 * draw_k).max(1.3),
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );

                // 3. Dim the elapsed (expired) sector UNDER the white perk icon so the hand+shard
                //    remains bright crisp white on dark purple in the elapsed half!
                if s.active && !s.expired && rem_frac < 0.996 {
                    // Full dark veil first, then punch back? Simpler: draw elapsed wedge directly!
                    // Remaining is clockwise from 12 o'clock [0..rem_frac]; elapsed is [rem_frac..1.0].
                    if let Some(el_wedge) = diamond_elapsed_wedge(cx, cy, rad * 0.96, rem_frac) {
                        let mut ep = Paint::default();
                        ep.set_color(Color::from_rgba8(10, 4, 16, 178));
                        ep.anti_alias = true;
                        pm.fill_path(&el_wedge, &ep, FillRule::Winding, Transform::identity(), None);
                    }
                }

                // 4. Official white Decisive Strike perk icon centered inside the diamond
                let icon_opacity = if s.active && !s.expired {
                    0.98
                } else if s.expired {
                    (0.70 * s.progress_fraction as f32).clamp(0.0, 1.0)
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    0.82
                } else {
                    0.46
                };
                draw_ds_icon_centered(
                    &mut pm,
                    cx,
                    cy - 0.5 * draw_k,
                    rad * 1.46,
                    icon_opacity,
                    s.active && !s.expired,
                );

                // 5. Vibrant semi-opaque magenta-purple conic sweep OVER the remaining sector
                //    (tinting both the perk body, icon, and diamond edge just like dbdoverlaytools.com!)
                if s.active && !s.expired {
                    if let Some(rem_wedge) = diamond_remaining_wedge(cx, cy, rad * 1.01, rem_frac) {
                        let (w_top, w_bot) = if urgent {
                            ([226, 48, 224, 152], [178, 28, 196, 134])
                        } else {
                            ([198, 42, 232, 144], [148, 24, 190, 128])
                        };
                        fill_diamond_gradient(&mut pm, &rem_wedge, cx, cy, rad, w_top, w_bot);
                    }
                    // Luminous magenta rim highlight along the remaining perimeter
                    if let Some(arc) = diamond_perimeter_path(cx, cy, rad, rem_frac) {
                        let mut ap = Paint::default();
                        ap.set_color(Color::from_rgba8(226, 84, 255, 225));
                        ap.anti_alias = true;
                        pm.stroke_path(
                            &arc,
                            &ap,
                            &Stroke {
                                width: (1.7 * draw_k).max(1.1),
                                line_cap: LineCap::Round,
                                line_join: LineJoin::Round,
                                ..Default::default()
                            },
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }

            // 6. Glowing neon magenta integer countdown centered on the bottom tip of the diamond!
            let num_sz = (20.5 * draw_k).clamp(11.0, 48.0);
            let bottom_y = cy + rad - num_sz * 0.54;
            if s.active && !s.expired {
                let sec_txt = format!("{:.0}", s.remaining_sec.ceil());
                let (core, glow) = if urgent {
                    ([255, 118, 248, 255], [255, 56, 224])
                } else {
                    ([246, 84, 255, 255], [218, 38, 255])
                };
                draw_neon_ds_text(
                    &mut pm,
                    digit_font,
                    &sec_txt,
                    cx - rad * 1.15,
                    bottom_y,
                    rad * 2.30,
                    num_sz,
                    core,
                    glow,
                    draw_k,
                );
            } else if s.expired {
                let a = (235.0 * s.progress_fraction as f32) as u8;
                let sz = (12.5 * draw_k).clamp(8.5, 28.0);
                draw_neon_ds_text(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("НЕТ", "OFF"),
                    cx - rad * 1.0,
                    cy + rad - sz * 0.56,
                    rad * 2.0,
                    sz,
                    [236, 178, 248, a],
                    [170, 56, 210],
                    draw_k,
                );
            } else if s.last_status == SurvivorHudStatus::Hooked {
                let sz = (11.5 * draw_k).clamp(8.0, 26.0);
                draw_neon_ds_text(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("КРЮК", "HOOK"),
                    cx - rad * 1.05,
                    cy + rad - sz * 0.56,
                    rad * 2.1,
                    sz,
                    [246, 172, 255, 245],
                    [196, 44, 232],
                    draw_k,
                );
            } else {
                let sz = (12.0 * draw_k).clamp(8.5, 28.0);
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}", i + 1),
                    cx - rad * 0.9,
                    cy + rad - sz * 0.58,
                    rad * 1.8,
                    sz,
                    [214, 192, 228, 215],
                    TextAlign::Center,
                    true,
                );
            }
        } else if quiet {
            // ── Quiet Graphite: clean frameless-style capsule (Tier-3 purple icon, no loud neon magenta) ──
            let ch = cap_h;
            let cap_k = (ch / 34.0).clamp(0.45, 2.6);
            let cw = w as f32 - 4.0;
            let x0 = 2.0_f32;
            let y0 = cy - ch * 0.5;
            let out_col = [8, 8, 10, 236];
            let fade_a = if s.expired { (144.0 * s.progress_fraction as f32) as u8 } else { 146 };
            crate::overlay::fill_soft_scrim_pill(&mut pm, x0, y0, cw, ch, (12.0 * cap_k).max(4.0), fade_a);

            let content_cy = y0 + ch * if s.active && !s.expired { 0.42 } else { 0.50 };
            let mini_cx = x0 + 19.0 * cap_k;
            let mini_rad = 10.5 * cap_k;
            if let Some(mini_d) = rounded_diamond_path(mini_cx, content_cy, mini_rad, 1.4 * cap_k) {
                let (mt, mb) = if s.active && !s.expired {
                    ([122, 60, 158, 242], [60, 29, 82, 248])
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([92, 46, 120, 228], [46, 22, 64, 236])
                } else {
                    ([52, 28, 68, 196], [28, 16, 38, 208])
                };
                fill_diamond_gradient(&mut pm, &mini_d, mini_cx, content_cy, mini_rad, mt, mb);
                let mut rim = Paint::default();
                rim.set_color(Color::from_rgba8(236, 233, 226, 145));
                rim.anti_alias = true;
                pm.stroke_path(
                    &mini_d,
                    &rim,
                    &Stroke { width: (1.05 * cap_k).max(0.9), ..Default::default() },
                    Transform::identity(),
                    None,
                );
                draw_ds_icon_centered(
                    &mut pm,
                    mini_cx,
                    content_cy,
                    mini_rad * 1.44,
                    if s.active && !s.expired { 0.96 } else { 0.68 },
                    false,
                );
            }

            let mid_x = mini_cx + mini_rad + 8.0 * cap_k;
            let right_pad = 15.0 * cap_k;
            let avail_w = (x0 + cw - right_pad - mid_x).max(24.0);
            if s.active && !s.expired {
                let lbl_sz = (12.0 * cap_k).clamp(8.0, 26.0);
                let num_sz = (14.5 * cap_k).clamp(9.0, 32.0);
                let num_col = if urgent { [240, 184, 96, 255] } else { [242, 239, 232, 255] };
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}  DS", i + 1),
                    mid_x,
                    content_cy - lbl_sz * 0.54,
                    avail_w * 0.58,
                    lbl_sz,
                    [206, 210, 218, 245],
                    out_col,
                    TextAlign::Left,
                );
                let time_txt = format!("{:.0}{}", s.remaining_sec.ceil(), cfg.ui_lang.t("с", "s"));
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    cap_digit_font,
                    &time_txt,
                    mid_x,
                    content_cy - num_sz * 0.56,
                    avail_w,
                    num_sz,
                    num_col,
                    out_col,
                    TextAlign::Right,
                );

                let track_h = (2.8 * cap_k).clamp(2.0, 5.0);
                let track_x = mid_x;
                let track_w = avail_w;
                let track_y = y0 + ch - track_h - 4.5 * cap_k;
                fill_round_rect(&mut pm, track_x, track_y, track_w, track_h, track_h * 0.5, [12, 12, 15, 195]);
                let fill_w = (track_w * rem_frac).max(if rem_frac > 0.01 { track_h } else { 0.0 });
                if fill_w > 0.5 {
                    let bar_col = if urgent {
                        [224, 172, 82, 245]
                    } else {
                        [156, 98, 196, 240]
                    };
                    fill_round_rect(&mut pm, track_x, track_y, fill_w, track_h, track_h * 0.5, bar_col);
                }
            } else {
                let status_txt = if s.expired {
                    format!("S{}  {}", i + 1, cfg.ui_lang.t("DS истёк", "DS expired"))
                } else {
                    format!("S{}  {}", i + 1, s.last_status.label_lang(cfg.ui_lang))
                };
                let font_sz = (12.0 * cap_k).clamp(8.0, 28.0);
                let txt_col = if s.last_status == SurvivorHudStatus::Hooked {
                    [236, 233, 226, 245]
                } else if s.expired {
                    [188, 192, 200, (220.0 * s.progress_fraction as f32) as u8]
                } else {
                    [186, 192, 202, 225]
                };
                crate::overlay::draw_text_outlined(
                    &mut pm,
                    &fb.ui_bold,
                    &status_txt,
                    mid_x,
                    content_cy - font_sz * 0.54,
                    avail_w,
                    font_sz,
                    txt_col,
                    out_col,
                    TextAlign::Left,
                );
            }
        } else {
            // ── Modern Purple/Magenta HUD Capsule with official DS perk icon ──
            let ch = cap_h;
            let cap_k = (ch / 34.0).clamp(0.45, 2.6);
            let cw = w as f32 - 8.0;
            let x0 = 4.0_f32;
            let y0 = cy - ch * 0.5;
            let radius = (if glass { 11.0 } else { 9.0 }) * cap_k;
            let (accent_rgb, accent_light) = if urgent {
                ([255u8, 86, 228], [255u8, 198, 250])
            } else {
                ([214u8, 66, 248], [244u8, 182, 255])
            };

            if glass {
                glass_plate(&mut pm, x0, y0, cw, ch, radius);
                if s.active && !s.expired {
                    fill_round_rect(
                        &mut pm,
                        x0 + 1.0,
                        y0 + 1.0,
                        cw - 2.0,
                        ch - 2.0,
                        (radius - 1.0).max(2.0),
                        [184, 42, 224, 34],
                    );
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    fill_round_rect(
                        &mut pm,
                        x0 + 1.0,
                        y0 + 1.0,
                        cw - 2.0,
                        ch - 2.0,
                        (radius - 1.0).max(2.0),
                        [134, 34, 168, 34],
                    );
                }
            } else {
                fill_round_rect(&mut pm, x0, y0 + 1.2 * cap_k, cw, ch, radius, [4, 4, 10, 134]);
                let fill_col = if s.active && !s.expired {
                    [24, 16, 34, 244]
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    [30, 16, 38, 240]
                } else if s.expired {
                    [26, 16, 32, (215.0 * s.progress_fraction as f32) as u8]
                } else {
                    [16, 18, 27, 226]
                };
                fill_round_rect(&mut pm, x0, y0, cw, ch, radius, fill_col);
                let border_col = if s.active && !s.expired {
                    [accent_rgb[0], accent_rgb[1], accent_rgb[2], 205]
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    [172, 74, 210, 200]
                } else if s.expired {
                    [118, 72, 136, (180.0 * s.progress_fraction as f32) as u8]
                } else {
                    [58, 64, 86, 215]
                };
                stroke_round_rect(&mut pm, x0, y0, cw, ch, radius, (1.2 * cap_k).max(1.0), border_col);
            }

            let content_cy = y0 + ch * if s.active && !s.expired { 0.43 } else { 0.50 };
            // Mini DS perk diamond icon on the left
            let mini_cx = x0 + 17.5 * cap_k;
            let mini_rad = 10.5 * cap_k;
            if let Some(mini_d) = rounded_diamond_path(mini_cx, content_cy, mini_rad, 1.4 * cap_k) {
                let (mt, mb) = if s.active && !s.expired {
                    ([168, 42, 206, 240], [88, 20, 118, 245])
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([104, 30, 128, 225], [52, 14, 68, 232])
                } else {
                    ([52, 28, 66, 180], [28, 14, 38, 195])
                };
                fill_diamond_gradient(&mut pm, &mini_d, mini_cx, content_cy, mini_rad, mt, mb);
                draw_ds_icon_centered(
                    &mut pm,
                    mini_cx,
                    content_cy,
                    mini_rad * 1.48,
                    if s.active && !s.expired { 0.98 } else { 0.68 },
                    false,
                );
            }

            let mid_x = mini_cx + mini_rad + 7.5 * cap_k;
            let right_pad = 10.0 * cap_k;
            let avail_w = (x0 + cw - right_pad - mid_x).max(24.0);
            if s.active && !s.expired {
                let lbl_sz = (12.0 * cap_k).clamp(8.0, 26.0);
                let num_sz = (14.5 * cap_k).clamp(9.0, 32.0);
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}  DS", i + 1),
                    mid_x,
                    content_cy - lbl_sz * 0.54,
                    avail_w * 0.58,
                    lbl_sz,
                    [accent_light[0], accent_light[1], accent_light[2], 242],
                    TextAlign::Left,
                    true,
                );
                let time_txt = format!("{:.0}{}", s.remaining_sec.ceil(), cfg.ui_lang.t("с", "s"));
                draw_text(
                    &mut pm,
                    cap_digit_font,
                    &time_txt,
                    mid_x,
                    content_cy - num_sz * 0.56,
                    avail_w,
                    num_sz,
                    [252, 234, 255, 255],
                    TextAlign::Right,
                    true,
                );

                let track_h = (3.4 * cap_k).clamp(2.0, 6.0);
                let track_x = x0 + 9.0 * cap_k;
                let track_w = (cw - 18.0 * cap_k).max(16.0);
                let track_y = y0 + ch - track_h - 4.2 * cap_k;
                fill_round_rect(
                    &mut pm,
                    track_x,
                    track_y,
                    track_w,
                    track_h,
                    track_h * 0.5,
                    [255, 255, 255, if glass { 38 } else { 26 }],
                );
                let fill_w = (track_w * rem_frac).max(if rem_frac > 0.01 { track_h } else { 0.0 });
                if fill_w > 0.5 {
                    fill_round_rect(
                        &mut pm,
                        track_x,
                        track_y,
                        fill_w,
                        track_h,
                        track_h * 0.5,
                        [accent_rgb[0], accent_rgb[1], accent_rgb[2], 245],
                    );
                }
            } else {
                let status_txt = if s.expired {
                    format!("S{}  {}", i + 1, cfg.ui_lang.t("DS истёк", "DS expired"))
                } else {
                    format!("S{}  {}", i + 1, s.last_status.label_lang(cfg.ui_lang))
                };
                let font_sz = (12.0 * cap_k).clamp(8.0, 28.0);
                let txt_col = if s.last_status == SurvivorHudStatus::Hooked {
                    [246, 206, 255, 250]
                } else if s.expired {
                    [206, 172, 220, (235.0 * s.progress_fraction as f32) as u8]
                } else {
                    [198, 204, 222, 220]
                };
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &status_txt,
                    mid_x,
                    content_cy - font_sz * 0.54,
                    avail_w,
                    font_sz,
                    txt_col,
                    TextAlign::Left,
                    true,
                );
            }
        }
    }

    if edit_override {
        stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 8.0, 1.8, [245, 158, 11, 235]);
    }
    Some((pm, ox, oy))
}

/// Builds the complementary elapsed wedge inside the 45° diamond from `rem_frac` clockwise back to 12 o'clock.
pub(super) fn diamond_elapsed_wedge(cx: f32, cy: f32, inner_rad: f32, remaining_frac: f32) -> Option<SkiaPath> {
    let rem = remaining_frac.clamp(0.0, 1.0);
    if rem >= 0.996 {
        return None;
    }
    if rem <= 0.004 {
        return diamond_path(cx, cy, inner_rad);
    }
    let verts = [
        (cx, cy - inner_rad),
        (cx + inner_rad, cy),
        (cx, cy + inner_rad),
        (cx - inner_rad, cy),
        (cx, cy - inner_rad),
    ];
    let start_pos = rem * 4.0;
    let start_edge = (start_pos.floor() as usize).min(3);
    let t0 = (start_pos - start_edge as f32).clamp(0.0, 1.0);
    let (sx0, sy0) = verts[start_edge];
    let (sx1, sy1) = verts[start_edge + 1];
    let start_pt = (sx0 + (sx1 - sx0) * t0, sy0 + (sy1 - sy0) * t0);

    let mut sp = PathBuilder::new();
    sp.move_to(cx, cy);
    sp.line_to(start_pt.0, start_pt.1);
    for edge in start_edge..4 {
        let (_, _) = verts[edge];
        let (nx, ny) = verts[edge + 1];
        sp.line_to(nx, ny);
    }
    sp.close();
    sp.finish()
}

pub(crate) fn select_obsession_slot(scores: [f32; 4]) -> Option<usize> {
    let mut best_slot = 0usize;
    let mut best_score = scores[0];
    let mut second_score = 0.0f32;
    for slot in 1..4 {
        if scores[slot] > best_score {
            second_score = best_score;
            best_score = scores[slot];
            best_slot = slot;
        } else if scores[slot] > second_score {
            second_score = scores[slot];
        }
    }
    ((best_score >= 0.14 && best_score >= second_score + 0.08)
        || (best_score >= 0.085 && best_score >= second_score * 3.0 + 0.05))
        .then_some(best_slot)
}

pub(crate) fn obsession_bracket_score_masked(
    patch: &Frame,
    p_ox: i32,
    p_oy: i32,
    p_w: u32,
    p_h: u32,
    excluded_rects: &[(i32, i32, i32, i32)],
) -> f32 {
    const OBS_SIZE: u32 = 96;
    const OBS_HALF: i32 = 48;
    if patch.width != OBS_SIZE || patch.height != OBS_SIZE {
        return 0.0;
    }
    let has_occ = excluded_rects
        .iter()
        .any(|&(rx, ry, rw, rh)| p_ox < rx + rw && p_ox + p_w as i32 > rx && p_oy < ry + rh && p_oy + p_h as i32 > ry);
    let sx_k = p_w as f32 / OBS_SIZE as f32;
    let sy_k = p_h as f32 / OBS_SIZE as f32;
    let is_excluded = |x: u32, y: u32| -> bool {
        if !has_occ {
            return false;
        }
        let fx = p_ox + ((x as f32 + 0.5) * sx_k) as i32;
        let fy = p_oy + ((y as f32 + 0.5) * sy_k) as i32;
        excluded_rects
            .iter()
            .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
    };
    let mut luma_buf = [0u8; (OBS_SIZE * OBS_SIZE) as usize];
    let mut chroma_buf = [0u8; (OBS_SIZE * OBS_SIZE) as usize];
    for y in 0..OBS_SIZE {
        let base = (y * OBS_SIZE) as usize;
        for x in 0..OBS_SIZE {
            let (b, g, r) = patch.pixel_bgr(x, y);
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            luma_buf[base + x as usize] = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
            chroma_buf[base + x as usize] = max_c - min_c;
        }
    }
    let classify_bone = |x: u32, y: u32| -> (bool, bool, bool) {
        let idx = (y * OBS_SIZE + x) as usize;
        let luma = luma_buf[idx];
        let chroma = chroma_buf[idx];
        // 1. Standard bone-white (`luma >= 180`)
        let std_w = luma >= 180 && chroma <= 65;
        // 2. Strict pure-white core (`luma >= 216, chroma <= 36`) for bright snow
        let hi_w = luma >= 216 && chroma <= 36;
        // 3. Thin bright-ridge claw (`luma >= 142, chroma <= 55`) with horizontal dark drop-shadow
        //    within ±5 px (resilient to dimmed HUD, ReShade, and 720p/compressed scaling!)
        let ridge_w = if luma >= 142 && chroma <= 55 && x >= 5 && x + 5 < OBS_SIZE {
            let row_base = (y * OBS_SIZE) as usize;
            let mut lmin = 255u8;
            let mut rmin = 255u8;
            for d in 2..=5usize {
                lmin = lmin.min(luma_buf[row_base + x as usize - d]);
                rmin = rmin.min(luma_buf[row_base + x as usize + d]);
            }
            luma >= lmin.saturating_add(28) && luma >= rmin.saturating_add(24)
        } else {
            false
        };
        (std_w, hi_w, ridge_w)
    };

    let (mut left_w, mut left_hi, mut left_rg, mut left_n, mut left_tot) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut right_w, mut right_hi, mut right_rg, mut right_n, mut right_tot) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut bg_w, mut bg_hi, mut bg_rg, mut bg_n) = (0u32, 0u32, 0u32, 0u32);

    for y in 0..OBS_SIZE {
        let dy = y as i32 - OBS_HALF;
        for x in 0..OBS_SIZE {
            let dx = x as i32 - OBS_HALF;
            let r2 = dx * dx + dy * dy;
            // Real DBD Obsession bone claws span radius 35..47 px on both left and right sides
            if (35 * 35..=47 * 47).contains(&r2) && dy.abs() <= 29 {
                if dx <= -27 {
                    left_tot += 1;
                    if !is_excluded(x, y) {
                        left_n += 1;
                        let (std_w, hi_w, rg_w) = classify_bone(x, y);
                        if std_w { left_w += 1; }
                        if hi_w { left_hi += 1; }
                        if rg_w { left_rg += 1; }
                    }
                } else if dx >= 27 {
                    right_tot += 1;
                    if !is_excluded(x, y) {
                        right_n += 1;
                        let (std_w, hi_w, rg_w) = classify_bone(x, y);
                        if std_w { right_w += 1; }
                        if hi_w { right_hi += 1; }
                        if rg_w { right_rg += 1; }
                    }
                }
            } else if (37 * 37..=47 * 47).contains(&r2) && dx.abs() <= 16 && (dy > 0 || dx.abs() >= 7) {
                // Top/bottom rim reference outside the claws (eliminates bright snow/white walls)
                if !is_excluded(x, y) {
                    bg_n += 1;
                    let (std_w, hi_w, rg_w) = classify_bone(x, y);
                    if std_w { bg_w += 1; }
                    if hi_w { bg_hi += 1; }
                    if rg_w { bg_rg += 1; }
                }
            }
        }
    }
    let score_pair = |lw: u32, rw: u32, bw: u32| -> f32 {
        let bg = if bg_n > 0 { bw as f32 / bg_n as f32 } else { 0.0 };
        let left_ok = left_tot > 0 && left_n * 5 >= left_tot * 3;
        let right_ok = right_tot > 0 && right_n * 5 >= right_tot * 3;
        if left_ok && right_ok {
            let lf = lw as f32 / left_n as f32;
            let rf = rw as f32 / right_n as f32;
            (lf.min(rf) - bg * 0.75).max(0.0)
        } else if right_ok {
            let rf = rw as f32 / right_n as f32;
            ((rf - bg * 0.85).max(0.0)) * 0.85
        } else if left_ok {
            let lf = lw as f32 / left_n as f32;
            ((lf - bg * 0.85).max(0.0)) * 0.85
        } else {
            0.0
        }
    };
    score_pair(left_w, right_w, bg_w)
        .max(score_pair(left_hi, right_hi, bg_hi) * 1.15)
        .max(score_pair(left_rg, right_rg, bg_rg) * 1.25)
}

