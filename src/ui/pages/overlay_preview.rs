use crate::ds_tracker::{DsSlotDisplay, SurvivorHudStatus};
use crate::memes::{render_chase_timer_backdrop_ex, draw_chase_timer_digits_ex, ChaseBreakdown, ChaseResult, ChaseTimerState};
use crate::ui::*;
use tiny_skia::Pixmap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum PreviewScene {
    Amethyst,
    #[default]
    Midwich,
    Ormond,
}

fn current_scene(ctx: &egui::Context, default_amethyst: bool) -> PreviewScene {
    ctx.data(|d| {
        d.get_temp::<PreviewScene>(egui::Id::new("qg_overlay_preview_scene"))
            .unwrap_or(if default_amethyst {
                PreviewScene::Amethyst
            } else {
                PreviewScene::Midwich
            })
    })
}

fn set_scene(ctx: &egui::Context, scene: PreviewScene) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("qg_overlay_preview_scene"), scene));
}

fn pixmap_to_color_image(pm: &Pixmap) -> egui::ColorImage {
    egui::ColorImage::from_rgba_premultiplied(
        [pm.width() as usize, pm.height() as usize],
        pm.data(),
    )
}

/// Crops a transparent-padded overlay pixmap (such as 4-slot DS) to its tight opaque bounding box
/// plus `pad` pixels on each side so mini-previews stay crisp at ~1:1 scale.
fn crop_pixmap_opaque(pm: &Pixmap, pad: u32) -> Pixmap {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let data = pm.data();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            if row[x * 4 + 3] > 6 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return pm.clone();
    }
    let p = pad as usize;
    let x0 = min_x.saturating_sub(p);
    let y0 = min_y.saturating_sub(p);
    let x1 = (max_x + 1 + p).min(w);
    let y1 = (max_y + 1 + p).min(h);
    let cw = (x1 - x0).max(1) as u32;
    let ch = (y1 - y0).max(1) as u32;
    let mut out = Pixmap::new(cw, ch).unwrap();
    let dst = out.data_mut();
    for y in 0..ch as usize {
        let src_row = &data[((y0 + y) * w + x0) * 4..((y0 + y) * w + x1) * 4];
        let dst_row = &mut dst[y * cw as usize * 4..(y + 1) * cw as usize * 4];
        dst_row.copy_from_slice(src_row);
    }
    out
}

fn update_cached_tex<K: PartialEq + Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    cache_id: &'static str,
    key: K,
    build: impl FnOnce() -> Pixmap,
) -> TextureHandle {
    let id = egui::Id::new(cache_id);
    let cached: Option<(K, TextureHandle)> = ctx.data(|d| d.get_temp(id));
    if let Some((old_key, mut handle)) = cached {
        if old_key == key {
            return handle;
        }
        let pm = build();
        let ci = pixmap_to_color_image(&pm);
        // Intel Xe OpenGL (`igxelpicd64.dll`) can fault on in-place `glTexImage2D` dimension
        // reallocations during `wglMakeCurrent` churn; allocate a fresh texture on size changes.
        if handle.size() == ci.size {
            handle.set(ci, egui::TextureOptions::LINEAR);
        } else {
            handle = ctx.load_texture(cache_id, ci, egui::TextureOptions::LINEAR);
        }
        ctx.data_mut(|d| d.insert_temp(id, (key, handle.clone())));
        return handle;
    }
    let pm = build();
    let handle = ctx.load_texture(cache_id, pixmap_to_color_image(&pm), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, (key, handle.clone())));
    handle
}

fn build_scene_backdrop_image(scene: PreviewScene) -> egui::ColorImage {
    const W: usize = 256;
    const H: usize = 64;
    let mut pixels = Vec::with_capacity(W * H);
    for y in 0..H {
        let fy = y as f32 / (H - 1) as f32;
        for x in 0..W {
            let fx = x as f32 / (W - 1) as f32;
            let px = match scene {
                PreviewScene::Amethyst => {
                    // OverlayTools signature #160D24 deep amethyst preview studio with soft center glow
                    let d_glow = ((fx - 0.50).powi(2) * 0.75 + (fy - 0.50).powi(2)).sqrt();
                    let glow = (1.0 - d_glow / 0.68).clamp(0.0, 1.0).powi(2);
                    Color32::from_rgb(
                        (20.0 + glow * 22.0).clamp(0.0, 255.0) as u8,
                        (12.0 + glow * 10.0).clamp(0.0, 255.0) as u8,
                        (34.0 + glow * 34.0).clamp(0.0, 255.0) as u8,
                    )
                }
                PreviewScene::Midwich => {
                    // Silky smooth dark Midwich fog atmosphere (no hard geometric shapes!)
                    let base_r = 15.0 + 6.0 * (1.0 - (fy - 0.5).abs() * 2.0).max(0.0);
                    let base_g = 18.0 + 7.0 * (1.0 - (fy - 0.5).abs() * 2.0).max(0.0);
                    let base_b = 19.0 + 7.0 * (1.0 - (fy - 0.5).abs() * 2.0).max(0.0);
                    let d_warm = ((fx - 0.24).powi(2) + (fy - 0.72).powi(2)).sqrt();
                    let warm = (1.0 - d_warm / 0.55).clamp(0.0, 1.0).powi(2);
                    let d_cool = ((fx - 0.72).powi(2) + (fy - 0.34).powi(2)).sqrt();
                    let cool = (1.0 - d_cool / 0.52).clamp(0.0, 1.0).powi(2);
                    Color32::from_rgb(
                        (base_r + warm * 24.0 + cool * 10.0).clamp(0.0, 255.0) as u8,
                        (base_g + warm * 12.0 + cool * 16.0).clamp(0.0, 255.0) as u8,
                        (base_b + warm * 6.0 + cool * 13.0).clamp(0.0, 255.0) as u8,
                    )
                }
                PreviewScene::Ormond => {
                    // Silky bright white Mount Ormond snow gradient reaching pure #FFFFFF
                    let snow_band = (1.0 - (fy - 0.40).abs() * 1.6).clamp(0.0, 1.0);
                    let drift = (1.0 - ((fx - 0.58).powi(2) + (fy - 0.28).powi(2)).sqrt() / 0.62)
                        .clamp(0.0, 1.0)
                        .powi(2);
                    let boost = (snow_band * 20.0 + drift * 34.0).min(38.0);
                    Color32::from_rgb(
                        (224.0 + boost).clamp(0.0, 255.0) as u8,
                        (232.0 + boost).clamp(0.0, 255.0) as u8,
                        (242.0 + boost).clamp(0.0, 255.0) as u8,
                    )
                }
            };
            pixels.push(px);
        }
    }
    egui::ColorImage {
        size: [W, H],
        pixels,
    }
}

fn scene_backdrop_tex(ctx: &egui::Context, scene: PreviewScene) -> TextureHandle {
    let key = match scene {
        PreviewScene::Amethyst => "qg_preview_bg_amethyst",
        PreviewScene::Midwich => "qg_preview_bg_midwich",
        PreviewScene::Ormond => "qg_preview_bg_ormond",
    };
    let id = egui::Id::new(key);
    if let Some(h) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return h;
    }
    let h = ctx.load_texture(key, build_scene_backdrop_image(scene), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, h.clone()));
    h
}

fn paint_scene_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    scene: PreviewScene,
    round_bottom: bool,
) {
    let tex = scene_backdrop_tex(ctx, scene);
    let br = if round_bottom { R_CONTAINER } else { 0 };
    let r = CornerRadius { nw: 0, ne: 0, sw: br, se: br };
    painter.rect_filled(
        rect,
        r,
        match scene {
            PreviewScene::Amethyst => Color32::from_rgb(22, 13, 36),
            PreviewScene::Midwich => Color32::from_rgb(16, 19, 20),
            PreviewScene::Ormond => Color32::from_rgb(234, 240, 246),
        },
    );
    let inner = rect.shrink2(Vec2::new(1.0, 1.0));
    painter.image(
        tex.id(),
        inner,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn render_preview_stage(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lang: UiLang,
    stage_h: f32,
    hint: Option<&str>,
    draw_overlays: impl FnOnce(&egui::Painter, egui::Rect),
) {
    render_preview_stage_with_footer(
        ui,
        palette,
        lang,
        stage_h,
        hint,
        draw_overlays,
        None::<fn(&mut egui::Ui)>,
    );
}

fn render_preview_stage_with_footer(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lang: UiLang,
    stage_h: f32,
    hint: Option<&str>,
    draw_overlays: impl FnOnce(&egui::Painter, egui::Rect),
    draw_footer: Option<impl FnOnce(&mut egui::Ui)>,
) {
    let has_footer = draw_footer.is_some();
    let mut scene = current_scene(ui.ctx(), palette.overlay_tools);
    if !palette.overlay_tools && scene == PreviewScene::Amethyst {
        scene = PreviewScene::Midwich;
    }
    let card_r = if palette.overlay_tools { R_OT_CARD } else { R_CONTAINER };
    egui::Frame::new()
        .fill(palette.card)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(card_r))
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            // Header bar with Amethyst / Midwich / Ormond backdrop switcher
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(12, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(text_medium(
                            lang.t("Живой вид в игре", "Live HUD Preview"),
                            11.5,
                            palette.secondary,
                        ));
                        if let Some(h) = hint {
                            ui.label(RichText::new(format!("· {h}")).size(11.0).color(palette.muted));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let changed_scene = if palette.overlay_tools {
                                compact_segmented(
                                    ui,
                                    &mut scene,
                                    &[
                                        ("Amethyst", PreviewScene::Amethyst),
                                        ("Midwich", PreviewScene::Midwich),
                                        ("Ormond", PreviewScene::Ormond),
                                    ],
                                )
                            } else {
                                compact_segmented(
                                    ui,
                                    &mut scene,
                                    &[
                                        ("Midwich", PreviewScene::Midwich),
                                        (lang.t("Ormond (снег)", "Ormond (snow)"), PreviewScene::Ormond),
                                    ],
                                )
                            };
                            if changed_scene {
                                set_scene(ui.ctx(), scene);
                                ui.ctx().request_repaint();
                            }
                        });
                    });
                });

            let avail_w = ui.available_width().max(120.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, stage_h), egui::Sense::hover());
            if ui.is_rect_visible(rect) {
                let p = ui.painter();
                p.line_segment(
                    [egui::pos2(rect.left(), rect.top()), egui::pos2(rect.right(), rect.top())],
                    Stroke::new(1.0_f32, palette.divider),
                );
                paint_scene_backdrop(ui.ctx(), p, rect, scene, !has_footer);
                draw_overlays(p, rect);
            }
            if let Some(footer) = draw_footer {
                let sep_w = ui.available_width().max(120.0);
                let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(sep_w, 1.0), egui::Sense::hover());
                if ui.is_rect_visible(sep_rect) {
                    ui.painter().line_segment(
                        [
                            egui::pos2(sep_rect.left(), sep_rect.top()),
                            egui::pos2(sep_rect.right(), sep_rect.top()),
                        ],
                        Stroke::new(1.0_f32, palette.divider),
                    );
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, footer);
            }
        });
}

fn draw_tex_fitted(painter: &egui::Painter, tex: &TextureHandle, bounds: egui::Rect) {
    let [tw, th] = tex.size();
    let sw = tw.max(1) as f32;
    let sh = th.max(1) as f32;
    let k = (bounds.width() / sw).min(bounds.height() / sh).min(1.0);
    let draw_sz = Vec2::new(sw * k, sh * k);
    let dst = egui::Rect::from_center_size(bounds.center(), draw_sz);
    painter.image(
        tex.id(),
        dst,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

#[derive(Clone, PartialEq, Eq)]
struct PabloPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    show_ms: bool,
    square: bool,
    dim_idle: bool,
    running: bool,
    time_str: String,
    breakdown: Option<String>,
    hist_bits: [Option<u64>; 3],
    sample: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct HexPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    font_style: crate::config::HexFontStyle,
    hex_sig: u64,
}

/// Live `tiny-skia` mini-preview for Pablo (+ revealed Hexes when enabled) on the Pablo tab.
pub(super) fn draw_pablo_live_preview(
    ui: &mut egui::Ui,
    s: &SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let use_live = s.chase_timer.running || s.chase_timer.has_recorded_data();
    let (time_str, running, breakdown, hist_bits) = if use_live {
        let t = OneVOneLogic::format_time(s.chase_timer.current_sec(), s.cfg.timer_show_ms);
        let bd = s.chase_timer.last_breakdown_label_lang(s.cfg.timer_show_ms, lang);
        let hb = std::array::from_fn(|i| s.chase_timer.history.get(i).map(|r| r.total_sec.to_bits()));
        (t, s.chase_timer.running, bd, hb)
    } else {
        let t = OneVOneLogic::format_time(24.82, s.cfg.timer_show_ms);
        (t, false, Some("sample_first_hit".into()), [Some(24.82f64.to_bits()), Some(41.0f64.to_bits()), Some(18.0f64.to_bits())])
    };
    let pkey = PabloPreviewKey {
        theme: s.cfg.ui_theme,
        lang,
        show_ms: s.cfg.timer_show_ms,
        square: s.cfg.use_square_font,
        dim_idle: s.cfg.pablo_dim_idle,
        running,
        time_str: time_str.clone(),
        breakdown,
        hist_bits,
        sample: !use_live,
    };
    let pablo_tex = update_cached_tex(ui.ctx(), "qg_pablo_preview_tex", pkey, || {
        let mut preview_cfg = s.cfg.clone();
        preview_cfg.chase_timer.scale = 100;
        preview_cfg.edit_mode = false;
        if use_live {
            // Use `preview = false` on finished live chases so toggling `pablo_dim_idle` reflects immediately!
            let full_clarity = s.chase_timer.running;
            let mut pm = render_chase_timer_backdrop_ex(&preview_cfg, &s.chase_timer, full_clarity);
            let has_bd = s.chase_timer.last_breakdown_label_lang(preview_cfg.timer_show_ms, lang).is_some();
            draw_chase_timer_digits_ex(&mut pm, &preview_cfg, s.chase_timer.running, has_bd, &time_str, full_clarity);
            pm
        } else {
            let mut sample_ct = ChaseTimerState::new();
            let r1 = ChaseResult {
                total_sec: 24.82,
                breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 11.2, after_sec: 13.62 }),
            };
            let _ = sample_ct.on_chase_started_at(Instant::now());
            let _ = sample_ct.on_chase_ended_after(r1);
            sample_ct.history.push(ChaseResult { total_sec: 41.0, breakdown: None });
            sample_ct.history.push(ChaseResult { total_sec: 18.0, breakdown: None });
            let mut pm = render_chase_timer_backdrop_ex(&preview_cfg, &sample_ct, true);
            draw_chase_timer_digits_ex(&mut pm, &preview_cfg, true, true, &time_str, true);
            pm
        }
    });

    let hex_tex = s.cfg.pablo_hex_tracker.then(|| {
        let hkey = HexPreviewKey {
            theme: s.cfg.ui_theme,
            lang,
            font_style: s.cfg.hex_font_style,
            hex_sig: s.hex.render_signature(),
        };
        update_cached_tex(ui.ctx(), "qg_hex_preview_tex", hkey, || {
            s.hex
                .render_preview_in_lang_styled(s.cfg.ui_theme, lang, s.cfg.hex_font_style, 260, 140)
                .unwrap_or_else(|| Pixmap::new(16, 16).unwrap())
        })
    });

    let hint = if use_live {
        (palette.quiet && !s.chase_timer.running && s.cfg.pablo_dim_idle)
            .then(|| lang.t("приглушён вне погони", "dimmed while idle"))
    } else if palette.quiet && s.cfg.pablo_dim_idle {
        Some(lang.t("скрыт в покое", "hidden when idle"))
    } else {
        Some(lang.t("образец", "sample"))
    };
    render_preview_stage(ui, palette, lang, 94.0, hint, |p, rect| {
        let inner = rect.shrink2(Vec2::new(14.0, 8.0));
        if let Some(ref htex) = hex_tex {
            let split_x = inner.left() + inner.width() * 0.58;
            let left_r = egui::Rect::from_min_max(inner.min, egui::pos2(split_x - 8.0, inner.max.y));
            let right_r = egui::Rect::from_min_max(egui::pos2(split_x + 8.0, inner.min.y), inner.max);
            draw_tex_fitted(p, &pablo_tex, left_r);
            draw_tex_fitted(p, htex, right_r);
        } else {
            draw_tex_fitted(p, &pablo_tex, inner);
        }
    });
}

#[derive(Clone, PartialEq, Eq)]
struct TimerPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    style: i32,
    ot_timer_theme: i32,
    timer_name_bg: i32,
    sub60_compact: bool,
    show_history: bool,
    rounds_sig: u64,
    accent_index: usize,
    show_ms: bool,
    square: bool,
    p1: String,
    p2: String,
    score: [i32; 2],
    state: OneVOneState,
    survivor: usize,
    warn: u8,
    times_bucket: [u64; 2],
    sample: bool,
}

/// Live `tiny-skia` mini-preview for the 1v1 Timer tab.
pub(super) fn draw_timer_live_preview(
    ui: &mut egui::Ui,
    s: &SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let (live_times, live_warn) = s.timer.shown();
    let use_live = s.timer.state != OneVOneState::Idle
        || live_times[0] > 0.0
        || live_times[1] > 0.0
        || s.timer.score != [0, 0];
    let mult = if s.cfg.timer_show_ms { 100.0 } else { 1.0 };
    let tkey = TimerPreviewKey {
        theme: s.cfg.ui_theme,
        lang,
        style: s.cfg.timer_style,
        ot_timer_theme: s.cfg.ot_timer_theme,
        timer_name_bg: s.cfg.timer_name_bg,
        sub60_compact: s.cfg.timer_sub60_compact,
        show_history: s.cfg.timer_show_history,
        rounds_sig: s.timer.rounds_signature(),
        accent_index: s.cfg.accent_index,
        show_ms: s.cfg.timer_show_ms,
        square: s.cfg.use_square_font,
        p1: s.cfg.player1.clone(),
        p2: s.cfg.player2.clone(),
        score: if use_live { s.timer.score } else if palette.overlay_tools { [2, 1] } else { [1, 0] },
        state: if use_live { s.timer.state } else { OneVOneState::Running },
        survivor: if use_live { s.timer.survivor } else if palette.overlay_tools { 1 } else { 0 },
        warn: if use_live { live_warn } else { 0 },
        times_bucket: if use_live {
            [(live_times[0].max(0.0) * mult).floor() as u64, (live_times[1].max(0.0) * mult).floor() as u64]
        } else if palette.overlay_tools {
            [4512, 3046]
        } else {
            [7245, 0]
        },
        sample: !use_live,
    };
    let tex = update_cached_tex(ui.ctx(), "qg_1v1_preview_tex", tkey, || {
        let mut preview_cfg = s.cfg.clone();
        preview_cfg.timer.scale = 100;
        preview_cfg.edit_mode = false;
        if use_live {
            render_timer_overlay(&preview_cfg, &s.timer)
        } else if palette.overlay_tools {
            let sample = OneVOneLogic::sample_preview_duel(45.12, 30.46, [2, 1]);
            render_timer_overlay(&preview_cfg, &sample)
        } else {
            let sample = OneVOneLogic::sample_preview(72.45, [1, 0]);
            render_timer_overlay(&preview_cfg, &sample)
        }
    });
    let hint = (!use_live).then(|| lang.t("образец", "sample"));
    let stage_h = if palette.overlay_tools {
        (match s.cfg.ot_timer_theme {
            2 => 154.0,
            4 | 1 => 126.0,
            5 => 72.0,
            _ => 112.0,
        }) + if s.cfg.timer_show_history { 22.0 } else { 0.0 }
    } else {
        78.0
    };
    render_preview_stage(ui, palette, lang, stage_h, hint, |p, rect| {
        draw_tex_fitted(p, &tex, rect.shrink2(Vec2::new(14.0, 8.0)));
    });
}

#[derive(Clone, PartialEq, Eq)]
struct DsPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    ds_style: i32,
    square: bool,
    slots: [(bool, bool, bool, u8, u16, u16); 4],
    sample: bool,
}

fn ds_status_code(st: SurvivorHudStatus) -> u8 {
    match st {
        SurvivorHudStatus::Other => 0,
        SurvivorHudStatus::Hooked => 1,
        SurvivorHudStatus::Carried => 2,
        SurvivorHudStatus::Dying => 3,
        SurvivorHudStatus::Dead => 4,
    }
}

/// Live `tiny-skia` mini-preview for the Decisive Strike tab (shows calm `48s` + urgent `8s` or all active live slots `S1..S4`).
pub(super) fn draw_ds_live_preview(
    ui: &mut egui::Ui,
    s: &SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let dur = s.cfg.ds_duration_sec.max(1);
    let live_disp = s.ds.display_readonly(dur);
    let slot_visible = |d: &DsSlotDisplay| d.active;
    let use_live = live_disp.iter().any(slot_visible);
    let disp = if use_live {
        live_disp
    } else {
        let mut slots = [DsSlotDisplay::default(); 4];
        slots[0] = DsSlotDisplay {
            active: true,
            remaining_sec: 48.0,
            progress_fraction: 1.0 - (48.0 / dur as f64).clamp(0.0, 1.0),
            expired: false,
            ds_used: false,
            last_status: SurvivorHudStatus::Other,
            ..DsSlotDisplay::default()
        };
        slots[1] = DsSlotDisplay {
            active: true,
            remaining_sec: 8.0,
            progress_fraction: 1.0 - (8.0 / dur as f64).clamp(0.0, 1.0),
            expired: false,
            ds_used: false,
            last_status: SurvivorHudStatus::Other,
            ..DsSlotDisplay::default()
        };
        slots
    };
    let dkey = DsPreviewKey {
        theme: s.cfg.ui_theme,
        lang,
        ds_style: s.cfg.ds_style,
        square: s.cfg.use_square_font,
        slots: std::array::from_fn(|i| {
            let d = &disp[i];
            (
                d.active,
                d.expired,
                d.ds_used,
                ds_status_code(d.last_status),
                d.remaining_sec.max(0.0).ceil() as u16,
                (d.progress_fraction.clamp(0.0, 1.0) * 200.0) as u16,
            )
        }),
        sample: !use_live,
    };
    let tex = update_cached_tex(ui.ctx(), "qg_ds_preview_tex", dkey, || {
        let mut preview_cfg = s.cfg.clone();
        preview_cfg.ds.scale = 100;
        preview_cfg.ds_position_mode = 0;
        preview_cfg.edit_mode = false;
        let vp = crate::capture::GameViewport::unstretched(WindowRect {
            hwnd: 0,
            pid: 0,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        });
        // Render every visible slot (0..4) at its true survivor index `i` so S3/S4 triggers and 4-slot Demo
        // never render blank or mislabeled as S1!
        let mut crops: Vec<Pixmap> = Vec::with_capacity(4);
        for (i, d) in disp.iter().enumerate() {
            if !slot_visible(d) {
                continue;
            }
            let mut one = [DsSlotDisplay::default(); 4];
            one[i] = *d;
            if let Some((pm, _, _)) =
                crate::ds_tracker::render_ds_overlay_vp(&preview_cfg, &one, Some(vp), 100, false, false)
            {
                crops.push(crop_pixmap_opaque(&pm, 6));
            }
        }
        if crops.is_empty() {
            return Pixmap::new(16, 16).unwrap();
        }
        let paint = tiny_skia::PixmapPaint::default();
        if preview_cfg.ds_style == 0 || crops.len() == 1 {
            // Horizontal row for 1..4 diamonds (or single capsule)
            let gap = 18u32;
            let w: u32 = crops.iter().map(Pixmap::width).sum::<u32>()
                + gap * (crops.len().saturating_sub(1) as u32);
            let h: u32 = crops.iter().map(Pixmap::height).max().unwrap_or(16);
            let mut out = Pixmap::new(w.max(16), h.max(16)).unwrap();
            let mut x = 0i32;
            for c in &crops {
                out.draw_pixmap(x, ((h - c.height()) / 2) as i32, c.as_ref(), &paint, tiny_skia::Transform::identity(), None);
                x += (c.width() + gap) as i32;
            }
            out
        } else if crops.len() == 2 {
            // Clean 2-row stack for 2 capsules
            let gap_y = 8u32;
            let w = crops.iter().map(Pixmap::width).max().unwrap_or(16);
            let h = crops[0].height() + gap_y + crops[1].height();
            let mut out = Pixmap::new(w.max(16), h.max(16)).unwrap();
            out.draw_pixmap(((w - crops[0].width()) / 2) as i32, 0, crops[0].as_ref(), &paint, tiny_skia::Transform::identity(), None);
            out.draw_pixmap(((w - crops[1].width()) / 2) as i32, (crops[0].height() + gap_y) as i32, crops[1].as_ref(), &paint, tiny_skia::Transform::identity(), None);
            out
        } else {
            // Clean 2x2 grid for 3..4 active capsules (e.g., Demo 4 Slots) so digits stay crisp!
            let gap_x = 14u32;
            let gap_y = 8u32;
            let cell_w = crops.iter().map(Pixmap::width).max().unwrap_or(16);
            let cell_h = crops.iter().map(Pixmap::height).max().unwrap_or(16);
            let w = cell_w * 2 + gap_x;
            let h = cell_h * 2 + gap_y;
            let mut out = Pixmap::new(w.max(16), h.max(16)).unwrap();
            for (idx, c) in crops.iter().enumerate() {
                let col = (idx % 2) as u32;
                let row = (idx / 2) as u32;
                let ox = (col * (cell_w + gap_x) + (cell_w - c.width()) / 2) as i32;
                let oy = (row * (cell_h + gap_y) + (cell_h - c.height()) / 2) as i32;
                out.draw_pixmap(ox, oy, c.as_ref(), &paint, tiny_skia::Transform::identity(), None);
            }
            out
        }
    });
    let hint = (!use_live).then(|| lang.t("48с и <=10с", "48s & <=10s"));
    let stage_h = if s.cfg.ds_style == 0 { 96.0 } else { 112.0 };
    render_preview_stage(ui, palette, lang, stage_h, hint, |p, rect| {
        draw_tex_fitted(p, &tex, rect.shrink2(Vec2::new(14.0, 8.0)));
    });
}

#[derive(Clone, PartialEq, Eq)]
struct StreakPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    ot_streak_theme: i32,
    streak_mode: crate::config::StreakMode,
    all_killers_count: usize,
    all_killers_best: i32,
    all_killers_runs: i32,
    accent_index: usize,
    compact: bool,
    square: bool,
    title: String,
    character: String,
    current: i32,
    best: i32,
    world_record: i32,
    wins: i32,
    losses: i32,
    portrait_gen: u64,
}

/// Live `tiny-skia` mini-preview for the Winstreak section on the Streak & Crosshair tab.
pub(super) fn draw_streak_live_preview(
    ui: &mut egui::Ui,
    s: &SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let skey = StreakPreviewKey {
        theme: s.cfg.ui_theme,
        lang,
        ot_streak_theme: s.cfg.ot_streak_theme,
        streak_mode: s.cfg.streak_mode,
        all_killers_count: s.cfg.all_killers_completed.len(),
        all_killers_best: s.cfg.all_killers_best,
        all_killers_runs: s.cfg.all_killers_runs,
        accent_index: s.cfg.accent_index,
        compact: s.cfg.streak_compact,
        square: s.cfg.use_square_font,
        title: s.cfg.streak_title.clone(),
        character: s.cfg.streak_character.clone(),
        current: s.cfg.streak_current,
        best: s.cfg.streak_best,
        world_record: s.cfg.streak_world_record,
        wins: s.cfg.session_wins,
        losses: s.cfg.session_losses,
        portrait_gen: s.portrait_gen,
    };
    let tex = update_cached_tex(ui.ctx(), "qg_streak_preview_tex", skey, || {
        let mut preview_cfg = s.cfg.clone();
        preview_cfg.streak.scale = 100;
        preview_cfg.edit_mode = false;
        let game = WindowRect {
            hwnd: 0,
            pid: 0,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let (pm, _, _) = render_streak_overlay(&preview_cfg, s.loaded_portrait.as_ref(), Some(game));
        pm
    });
    let stage_h = if palette.overlay_tools {
        match s.cfg.ot_streak_theme {
            0 | 1 => 152.0,
            6 => 76.0,
            _ => 126.0,
        }
    } else if s.cfg.streak_compact {
        66.0
    } else {
        112.0
    };
    render_preview_stage(ui, palette, lang, stage_h, None, |p, rect| {
        draw_tex_fitted(p, &tex, rect.shrink2(Vec2::new(14.0, 8.0)));
    });
}

/// Shared Live HUD Preview studio (`Amethyst / Midwich / Ormond`) for Wave 2 OverlayTools modules.
pub(super) fn draw_custom_pixmap_preview<K: PartialEq + Clone + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lang: UiLang,
    cache_id: &'static str,
    stage_h: f32,
    hint: Option<&str>,
    key: K,
    build: impl FnOnce() -> Pixmap,
) {
    let tex = update_cached_tex(ui.ctx(), cache_id, key, build);
    render_preview_stage(ui, palette, lang, stage_h, hint, |p, rect| {
        draw_tex_fitted(p, &tex, rect.shrink2(Vec2::new(14.0, 8.0)));
    });
}

#[derive(Clone, PartialEq, Eq)]
struct TeammatePerksPreviewKey {
    theme: UiTheme,
    lang: UiLang,
    size_mode: i32,
    position_mode: i32,
    live_sig: Option<u64>,
}

fn cached_sample_teammate_perks() -> &'static TeammatePerksState {
    static SAMPLE: std::sync::OnceLock<TeammatePerksState> = std::sync::OnceLock::new();
    SAMPLE.get_or_init(TeammatePerksState::sample_preview_state)
}

/// Renders a fixed-coordinate 1080p HUD slice (`436×292`) showing the 3 teammate portrait/name rows
/// together with the real `render_teammate_perks_preview_vp` overlay so 2×2 diamond icon size and
/// left/right placement can be previewed accurately even when Dead by Daylight is not running.
pub(in crate::ui) fn build_teammate_perks_preview_pixmap(
    cfg: &Config,
    tp: &TeammatePerksState,
    lang: UiLang,
) -> Pixmap {
    const SLICE_X: i32 = 0;
    const SLICE_Y: i32 = 486;
    const SLICE_W: u32 = 436;
    const SLICE_H: u32 = 292;

    let mut pm = Pixmap::new(SLICE_W, SLICE_H).expect("teammate perks preview canvas");
    let fb = crate::overlay::fonts();
    let cx = crate::cv_util::HUD_PORTRAIT_X - SLICE_X as f32;

    for slot_idx in 0..3usize {
        let cy = (crate::cv_util::HUD_PORTRAIT_Y[1] + slot_idx as f32 * 88.5) - SLICE_Y as f32;
        // Soft scrim behind portrait + name so mock HUD stays crisp on both dark Midwich and white Ormond snow,
        // while staying strictly right of left-placed 2x2 perks (`portrait_clear_right = 98`).
        crate::overlay::fill_soft_scrim_pill(&mut pm, 99.0, cy - 32.0, 217.0, 64.0, 14.0, 128);

        if let Some(ring) = tiny_skia::PathBuilder::from_circle(cx, cy, 28.0) {
            let mut fill = tiny_skia::Paint::default();
            fill.set_color(tiny_skia::Color::from_rgba8(24, 28, 36, 228));
            fill.anti_alias = true;
            pm.fill_path(&ring, &fill, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);

            // Stylized survivor portrait silhouette (head + shoulders) kept strictly inside circle.
            let mut sil = tiny_skia::Paint::default();
            sil.set_color(tiny_skia::Color::from_rgba8(152, 162, 180, 198));
            sil.anti_alias = true;
            if let Some(head) = tiny_skia::PathBuilder::from_circle(cx, cy - 6.5, 7.8) {
                pm.fill_path(&head, &sil, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
            }
            crate::overlay::fill_round_rect(
                &mut pm,
                cx - 13.0,
                cy + 4.0,
                26.0,
                13.0,
                6.5,
                [152, 162, 180, 188],
            );

            let mut stroke = tiny_skia::Paint::default();
            stroke.set_color(tiny_skia::Color::from_rgba8(216, 222, 234, 160));
            stroke.anti_alias = true;
            pm.stroke_path(
                &ring,
                &stroke,
                &tiny_skia::Stroke { width: 1.6, ..Default::default() },
                tiny_skia::Transform::identity(),
                None,
            );
        }

        let name = format!("{} {}", lang.t("Тиммейт", "Teammate"), slot_idx + 1);
        crate::overlay::draw_text_outlined(
            &mut pm,
            &fb.ui_bold,
            &name,
            170.0,
            cy - 15.0,
            142.0,
            20.0,
            [240, 243, 248, 245],
            [8, 10, 14, 228],
            crate::overlay::TextAlign::Left,
        );
        crate::overlay::fill_round_rect(
            &mut pm,
            170.0,
            cy + 12.0,
            88.0,
            3.5,
            1.75,
            [196, 206, 224, 128],
        );
    }

    let mut preview_cfg = cfg.clone();
    preview_cfg.teammate_perks.x = -1;
    preview_cfg.teammate_perks.y = -1;
    preview_cfg.tp_enabled = true;
    preview_cfg.teammate_perks.enabled = true;
    preview_cfg.edit_mode = false;
    let vp = crate::capture::GameViewport::unstretched(WindowRect {
        hwnd: 0,
        pid: 0,
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    });
    let sample = cached_sample_teammate_perks();
    let merged_preview = (tp.any_assigned() && !tp.all_assigned())
        .then(|| tp.with_sample_fallback_slots(sample));
    let state_ref = merged_preview
        .as_ref()
        .unwrap_or_else(|| if tp.all_assigned() { tp } else { sample });
    if let Some((perks_pm, ox, oy)) =
        crate::teammate_perks::render_teammate_perks_preview_vp(&preview_cfg, state_ref, Some(vp), 100)
    {
        pm.draw_pixmap(
            ox - SLICE_X,
            oy - SLICE_Y,
            perks_pm.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }
    pm
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TpOverlayLiveTone {
    Ok,
    Warn,
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TpOverlayLiveState {
    Disabled,
    CompositorOccluded,
    CompositorUnhealthy,
    OverlayWindowHidden { cloaked: bool },
    ZeroRenderedLayers,
    HiddenTabOpen,
    EditMode,
    DemoVisible,
    VisibleOverGame { assigned_teammates: usize },
    HiddenDbdNotRunning,
    HiddenDbdUnfocused { ready_teammates: usize, demo: bool },
    HiddenLobby,
    HiddenCaptureIssue,
    HiddenWaitingHudBind,
    HiddenHudAbsent { prolonged: bool },
    HiddenWaitingTab,
    HiddenNoHudYet,
}

impl TpOverlayLiveState {
    pub(in crate::ui) fn tone(self) -> TpOverlayLiveTone {
        match self {
            Self::EditMode | Self::DemoVisible | Self::VisibleOverGame { .. } => {
                TpOverlayLiveTone::Ok
            }
            Self::CompositorOccluded
            | Self::CompositorUnhealthy
            | Self::OverlayWindowHidden { .. }
            | Self::ZeroRenderedLayers
            | Self::HiddenCaptureIssue
            | Self::HiddenWaitingHudBind
            | Self::HiddenHudAbsent { prolonged: true } => TpOverlayLiveTone::Warn,
            Self::Disabled
            | Self::HiddenTabOpen
            | Self::HiddenDbdNotRunning
            | Self::HiddenDbdUnfocused { .. }
            | Self::HiddenLobby
            | Self::HiddenHudAbsent { prolonged: false }
            | Self::HiddenWaitingTab
            | Self::HiddenNoHudYet => TpOverlayLiveTone::Idle,
        }
    }

    pub(in crate::ui) fn label(self, lang: UiLang) -> String {
        match self {
            Self::Disabled => lang
                .t("Скрыто · оверлей выключен", "Hidden · overlay disabled")
                .to_owned(),
            Self::CompositorOccluded => lang
                .t(
                    "Скрыто · полноэкранная игра перекрыла оверлей",
                    "Hidden · fullscreen game occluded overlay",
                )
                .to_owned(),
            Self::CompositorUnhealthy => lang
                .t(
                    "Скрыто · сбой композитора (перезапустите оверлеи)",
                    "Hidden · compositor error (restart overlays)",
                )
                .to_owned(),
            Self::OverlayWindowHidden { cloaked: true } => lang
                .t(
                    "Скрыто · окно оверлея на другом рабочем столе",
                    "Hidden · overlay window DWM-cloaked",
                )
                .to_owned(),
            Self::OverlayWindowHidden { cloaked: false } => lang
                .t(
                    "Скрыто · окно оверлея потеряло статус поверх окон",
                    "Hidden · overlay window lost Topmost state",
                )
                .to_owned(),
            Self::ZeroRenderedLayers => lang
                .t(
                    "Не отрисовано · слой перков не выведен",
                    "Not rendered · perks layer not drawn",
                )
                .to_owned(),
            Self::HiddenTabOpen => lang
                .t("Скрыто · открыта таблица Tab", "Hidden · Tab scoreboard open")
                .to_owned(),
            Self::EditMode => lang
                .t(
                    "Поверх игры · режим настройки позиции",
                    "Shown over game · layout edit mode",
                )
                .to_owned(),
            Self::DemoVisible => lang
                .t("Поверх игры · демо-режим", "Shown over game · demo active")
                .to_owned(),
            Self::VisibleOverGame { assigned_teammates } => {
                if lang.is_en() {
                    format!("Shown over game · {assigned_teammates} active")
                } else {
                    format!("Поверх игры · активных слотов: {assigned_teammates}")
                }
            }
            Self::HiddenDbdNotRunning => lang
                .t("Скрыто · DBD не запущена", "Hidden · DBD not running")
                .to_owned(),
            Self::HiddenDbdUnfocused { ready_teammates, demo } => {
                if demo {
                    lang.t(
                        "Скрыто · окно DBD не в фокусе (демо готово)",
                        "Hidden · DBD unfocused (demo ready)",
                    )
                    .to_owned()
                } else if lang.is_en() {
                    format!("Hidden · DBD unfocused ({ready_teammates} ready)")
                } else {
                    format!("Скрыто · окно DBD не в фокусе (готово: {ready_teammates})")
                }
            }
            Self::HiddenLobby => lang
                .t("Скрыто · лобби или меню DBD", "Hidden · DBD lobby or menu")
                .to_owned(),
            Self::HiddenCaptureIssue => lang
                .t("Скрыто · проблема захвата экрана", "Hidden · screen capture issue")
                .to_owned(),
            Self::HiddenWaitingHudBind => lang
                .t(
                    "Скрыто · нет привязки к портретам HUD",
                    "Hidden · waiting for HUD portraits",
                )
                .to_owned(),
            Self::HiddenHudAbsent { .. } => lang
                .t("Скрыто · игровой HUD не виден", "Hidden · gameplay HUD not visible")
                .to_owned(),
            Self::HiddenWaitingTab => lang
                .t("Скрыто · нажмите Tab в матче", "Hidden · press Tab in match")
                .to_owned(),
            Self::HiddenNoHudYet => lang
                .t("Скрыто · ожидание игрового HUD", "Hidden · waiting for match HUD")
                .to_owned(),
        }
    }

    pub(in crate::ui) fn tooltip(self, lang: UiLang) -> &'static str {
        match self {
            Self::Disabled => lang.t(
                "Включите переключатель «Включить оверлей перков тиммейтов» ниже.",
                "Turn on 'Enable Teammate Perks Overlay' below.",
            ),
            Self::CompositorOccluded => lang.t(
                "Игра заняла экран в Fullscreen Exclusive без DWM. Проверьте Windows FSO или откройте Диагностику в Настройках.",
                "The game took exclusive fullscreen without DWM. Verify Windows FSO or open Diagnostics in Settings.",
            ),
            Self::CompositorUnhealthy => lang.t(
                "Поверхность DirectComposition была сброшена драйвером. Нажмите «Перезапустить оверлеи» в Диагностике.",
                "DirectComposition surface was reset by the GPU driver. Click 'Restart Overlays' in Diagnostics.",
            ),
            Self::OverlayWindowHidden { cloaked: true } => lang.t(
                "Windows скрыла окно оверлея (DWM-cloak, например на другом виртуальном рабочем столе). Нажмите «Перезапустить оверлеи» в Диагностике.",
                "Windows DWM-cloaked the overlay window (e.g. another virtual desktop). Click 'Restart Overlays' in Diagnostics.",
            ),
            Self::OverlayWindowHidden { cloaked: false } => lang.t(
                "Окно оверлея потеряло статус «Поверх всех окон» или видимость ОС. Нажмите «Перезапустить оверлеи» в Диагностике.",
                "The overlay window lost Topmost status or OS visibility. Click 'Restart Overlays' in Diagnostics.",
            ),
            Self::ZeroRenderedLayers => lang.t(
                "Перки готовы к показу, но хост оверлеев сейчас не рисует слой перков. Откройте Диагностику и нажмите «Перезапустить оверлеи».",
                "Perks should be visible, but the overlay host is not currently drawing the perks layer. Open Diagnostics and click 'Restart Overlays'.",
            ),
            Self::HiddenTabOpen => lang.t(
                "Перки автоматически скрываются при открытом Tab, чтобы не перекрывать таблицу. Закройте Tab — они сразу появятся.",
                "Perks hide automatically while Tab is open so they don't cover the scoreboard. Close Tab to restore them.",
            ),
            Self::EditMode => lang.t(
                "Оверлей отображается для настройки позиции поверх экрана.",
                "Overlay is currently displayed on-screen for position adjustment.",
            ),
            Self::DemoVisible => lang.t(
                "Включён демо-режим 3 тиммейтов — перки отображаются поверх экрана для проверки стиля и позиции.",
                "Demo 3 Teammates mode is active — perks are drawn over screen to test layout and style.",
            ),
            Self::VisibleOverGame { .. } => lang.t(
                "Перки тиммейтов сейчас активно отображаются поверх игрового HUD.",
                "Teammate perks are actively rendered over the gameplay HUD right now.",
            ),
            Self::HiddenDbdNotRunning => lang.t(
                "Запустите Dead by Daylight — перки появятся в матче после нажатия Tab.",
                "Launch Dead by Daylight — perks will appear in-match after tapping Tab.",
            ),
            Self::HiddenDbdUnfocused { .. } => lang.t(
                "Включена опция «Показывать только в окне DBD». Перки готовы и появятся сразу после переключения в игру.",
                "'Only show when DBD is active' is enabled. Perks are ready and will appear as soon as you switch back to DBD.",
            ),
            Self::HiddenLobby => lang.t(
                "В лобби, меню и на экране итогов перки автоматически скрываются до старта нового матча.",
                "Perks stay hidden in lobby, menus, and tally screens until the next match begins.",
            ),
            Self::HiddenCaptureIssue => lang.t(
                "Захват экрана DXGI или последний снимок Tab завершился ошибкой. Откройте Диагностику в Настройках и нажмите «Перезапустить оверлеи».",
                "DXGI screen capture or the last Tab frame capture failed. Open Diagnostics in Settings and click 'Restart Overlays'.",
            ),
            Self::HiddenWaitingHudBind => lang.t(
                "Перки из таблицы Tab уже считаны, но портреты на левом HUD ещё не распознаны. Проверьте масштаб HUD в Настройках.",
                "Tab perks were read, but left-side HUD portraits haven't matched yet. Verify HUD scale in Settings.",
            ),
            Self::HiddenHudAbsent { .. } => lang.t(
                "Игровой HUD исчез (меню Esc, анимация, загрузка или неверный масштаб HUD) — перки скрываются через 1.5с без HUD.",
                "Gameplay HUD disappeared (Esc menu, cutscene, loading, or HUD scale mismatch) — perks hide after 1.5s without HUD.",
            ),
            Self::HiddenWaitingTab => lang.t(
                "Игровой HUD обнаружен. Нажмите Tab в матче на мгновение, чтобы считать перки тиммейтов.",
                "Gameplay HUD is active. Tap Tab briefly during the match to read teammate perks.",
            ),
            Self::HiddenNoHudYet => lang.t(
                "Игровой HUD пока не найден (меню/загрузка, либо проверьте масштаб HUD и захват в Диагностике).",
                "Gameplay HUD hasn't been detected yet (menu/loading, or verify HUD scale & capture in Diagnostics).",
            ),
        }
    }
}

pub(in crate::ui) fn evaluate_tp_overlay_live_state(
    s: &SharedRuntime,
    now: Instant,
) -> TpOverlayLiveState {
    let studio = s.layout_studio_mode;
    let edit = s.any_edit_mode();
    if !s.cfg.tp_enabled && !studio {
        return TpOverlayLiveState::Disabled;
    }
    if s.diag_host_telemetry.dcomp_occluded && s.diag_host_telemetry.occluded_for_ms >= 2000 {
        return TpOverlayLiveState::CompositorOccluded;
    }
    if !s.diag_host_telemetry.dcomp_healthy
        && s.diag_host_telemetry.backend == crate::overlay::OverlayBackendKind::UnifiedDComp
    {
        return TpOverlayLiveState::CompositorUnhealthy;
    }
    if s.diag_host_telemetry.visible_gameplay_count > 0
        && s.diag_host_telemetry.unhealthy_hwnd_count > 0
    {
        return TpOverlayLiveState::OverlayWindowHidden {
            cloaked: s.diag_host_telemetry.os_hwnd_cloaked,
        };
    }
    if s.tab_hides_perks && !studio {
        return TpOverlayLiveState::HiddenTabOpen;
    }
    if edit {
        return TpOverlayLiveState::EditMode;
    }

    let (_, assigned_teammates, _) = s.tp.hud_summary();
    let allow_vis = !s.cfg.only_when_dbd_active || s.dbd_foreground;
    let tp_rendered_by_host = s.diag_host_telemetry.visible_gameplay_count > 0
        && s.diag_host_telemetry.tp_layer_visible;
    if s.tp.is_demo() {
        if allow_vis {
            return if tp_rendered_by_host {
                TpOverlayLiveState::DemoVisible
            } else {
                TpOverlayLiveState::ZeroRenderedLayers
            };
        }
        return if !s.dbd_running {
            TpOverlayLiveState::HiddenDbdNotRunning
        } else {
            TpOverlayLiveState::HiddenDbdUnfocused {
                ready_teammates: assigned_teammates,
                demo: true,
            }
        };
    }

    let hud_absent_hidden = s.match_state.hud_absent_for(MatchState::ESC_HUD_GRACE, now);
    let hud_absent_over_grace = s
        .match_state
        .effective_hud_absent_for(MatchState::ESC_HUD_GRACE, now);
    let hud_absent_prolonged = s
        .match_state
        .effective_hud_absent_for(Duration::from_secs(4), now);

    if s.tp.any_assigned() {
        if s.match_state.is_confirmed_lobby() {
            return TpOverlayLiveState::HiddenLobby;
        }
        if !allow_vis {
            if hud_absent_over_grace {
                return TpOverlayLiveState::HiddenHudAbsent {
                    prolonged: hud_absent_prolonged,
                };
            }
            return if !s.dbd_running {
                TpOverlayLiveState::HiddenDbdNotRunning
            } else {
                TpOverlayLiveState::HiddenDbdUnfocused {
                    ready_teammates: assigned_teammates,
                    demo: false,
                }
            };
        }
        if hud_absent_hidden {
            return TpOverlayLiveState::HiddenHudAbsent {
                prolonged: hud_absent_prolonged,
            };
        }
        return if tp_rendered_by_host {
            TpOverlayLiveState::VisibleOverGame { assigned_teammates }
        } else {
            TpOverlayLiveState::ZeroRenderedLayers
        };
    }

    if !s.dbd_running {
        return TpOverlayLiveState::HiddenDbdNotRunning;
    }
    if s.match_state.is_confirmed_lobby() {
        return TpOverlayLiveState::HiddenLobby;
    }
    let cap = &s.diag_capture;
    let dxgi_currently_stalled = cap.consecutive_timeouts > 0
        || cap.last_live_frame_age_ms.is_none_or(|ms| ms >= 4000);
    let capture_issue = s.last_tab_capture_failed
        || (!s.using_dxgi
            && (cap.dxgi_init_failures >= 2 || cap.dxgi_access_lost_streak >= 2))
        || (s.using_dxgi
            && ((cap.watchdog_resets >= 2 && dxgi_currently_stalled)
                || (s.dbd_foreground
                    && cap.consecutive_timeouts >= 8
                    && cap.last_live_frame_age_ms.is_some_and(|ms| ms >= 4000))));
    if capture_issue {
        return TpOverlayLiveState::HiddenCaptureIssue;
    }
    if s.tp.has_match_perks() {
        return TpOverlayLiveState::HiddenWaitingHudBind;
    }
    if hud_absent_over_grace {
        return TpOverlayLiveState::HiddenHudAbsent {
            prolonged: hud_absent_prolonged,
        };
    }
    if matches!(s.match_state.phase, crate::match_state::MatchPhase::InMatch { .. }) {
        return TpOverlayLiveState::HiddenWaitingTab;
    }
    TpOverlayLiveState::HiddenNoHudYet
}

/// Live `tiny-skia` 3-slot preview for the Teammate Perks settings tab (works in all themes without DBD running).
pub(super) fn draw_teammate_perks_live_preview(
    ui: &mut egui::Ui,
    s: &SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let any_live = s.tp.any_assigned();
    let all_live = s.tp.all_assigned();
    let key = TeammatePerksPreviewKey {
        theme: s.cfg.ui_theme,
        lang,
        size_mode: s.cfg.tp_size_mode,
        position_mode: s.cfg.tp_position_mode,
        live_sig: any_live.then(|| s.tp.render_signature()),
    };
    let tex = update_cached_tex(ui.ctx(), "qg_tp_preview_tex", key, || {
        build_teammate_perks_preview_pixmap(&s.cfg, &s.tp, lang)
    });
    let hint = if all_live && !s.tp.is_demo() {
        None
    } else if s.tp.is_demo() {
        Some(lang.t("демо · 3 слота", "demo · 3 slots"))
    } else if any_live {
        Some(lang.t("матч + образец · 3 слота", "live + sample · 3 slots"))
    } else {
        Some(lang.t("образец · 3 слота", "sample · 3 slots"))
    };
    let live_state = evaluate_tp_overlay_live_state(s, Instant::now());
    let dot_col = match live_state.tone() {
        TpOverlayLiveTone::Ok => palette.status_ok,
        TpOverlayLiveTone::Warn => palette.status_warn,
        TpOverlayLiveTone::Idle => palette.status_idle,
    };
    let status_lbl = live_state.label(lang);
    let status_tip = live_state.tooltip(lang);
    let prefix = lang.t("Оверлей:", "Overlay:");
    render_preview_stage_with_footer(
        ui,
        palette,
        lang,
        184.0,
        hint,
        |p, rect| {
            draw_tex_fitted(p, &tex, rect.shrink2(Vec2::new(14.0, 8.0)));
        },
        Some(|ui: &mut egui::Ui| {
            let text_col = match live_state.tone() {
                TpOverlayLiveTone::Ok => palette.text,
                TpOverlayLiveTone::Warn => palette.status_warn,
                TpOverlayLiveTone::Idle => palette.secondary,
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                status_dot(ui, dot_col);
                ui.label(RichText::new(prefix).size(11.0).color(palette.muted))
                    .on_hover_text(status_tip);
                ui.label(text_medium(status_lbl, 11.2, text_col))
                    .on_hover_text(status_tip);
            });
        }),
    );
}
