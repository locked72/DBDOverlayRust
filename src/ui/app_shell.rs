use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct PendingScaleResize {
    pub(in crate::ui) target_zoom: f32,
    pub(in crate::ui) inner_size_pt: egui::Vec2,
    pub(in crate::ui) outer_pos_pt: Option<egui::Pos2>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PendingResizeSettle {
    expected_inner_pt: egui::Vec2,
    dispatched_at: f64,
    frames_waited: u8,
}

/// Manages in-app `egui` zoom scaling for the main desktop window (`Auto` or manual presets),
/// synchronizing `MinInnerSize`, proportional `InnerSize`, and work-area clamping strictly
/// inside the application without altering Windows settings or corrupting `window.json`.
#[derive(Clone, Debug)]
pub(in crate::ui) struct UiScaleController {
    pub(in crate::ui) applied_zoom: f32,
    last_monitor_key: Option<(i32, i32, i32, i32, u32)>,
    pub(in crate::ui) pending_dispatch: Option<PendingScaleResize>,
    pending_resize_settle: Option<PendingResizeSettle>,
    pending_unmaximize_resize: bool,
    suppress_record_frames: u8,
    preferred_inner_pt: Option<egui::Vec2>,
    clamped_inner_w: Option<f32>,
    clamped_inner_h: Option<f32>,
    last_stable_outer_px: Option<(i32, i32)>,
    rollback_reset: bool,
    pub(in crate::ui) last_metrics: Option<crate::glass_scene::MonitorMetrics>,
    #[cfg(test)]
    pub(in crate::ui) test_monitor_metrics: Option<crate::glass_scene::MonitorMetrics>,
    #[cfg(test)]
    pub(in crate::ui) test_in_movesize: Option<bool>,
}

impl Default for UiScaleController {
    fn default() -> Self {
        Self {
            applied_zoom: 1.0,
            last_monitor_key: None,
            pending_dispatch: None,
            pending_resize_settle: None,
            pending_unmaximize_resize: false,
            suppress_record_frames: 0,
            preferred_inner_pt: None,
            clamped_inner_w: None,
            clamped_inner_h: None,
            last_stable_outer_px: None,
            rollback_reset: false,
            last_metrics: None,
            #[cfg(test)]
            test_monitor_metrics: None,
            #[cfg(test)]
            test_in_movesize: None,
        }
    }
}

fn fit_inner_for_monitor(
    preferred: egui::Vec2,
    zoom: f32,
    metrics: Option<crate::glass_scene::MonitorMetrics>,
) -> (egui::Vec2, Option<f32>, Option<f32>) {
    let pref = egui::vec2(
        preferred.x.max(crate::glass_scene::MIN_WINDOW_INNER_W),
        preferred.y.max(crate::glass_scene::MIN_WINDOW_INNER_H),
    );
    let Some(m) = metrics else {
        return (pref, None, None);
    };
    let (max_w, max_h) = m.max_inner_points(zoom);
    let fit_w = pref.x.clamp(crate::glass_scene::MIN_WINDOW_INNER_W, max_w);
    let fit_h = pref.y.clamp(crate::glass_scene::MIN_WINDOW_INNER_H, max_h);
    let clamped_w = (pref.x > max_w + 0.5).then_some(fit_w);
    let clamped_h = (pref.y > max_h + 0.5).then_some(fit_h);
    (egui::vec2(fit_w, fit_h), clamped_w, clamped_h)
}

fn reconcile_preferred_axis(cur: f32, pref: f32, clamped: &mut Option<f32>) -> f32 {
    const CLAMP_RELEASE_SLACK: f32 = 8.0;
    match *clamped {
        None => cur,
        Some(clamped_val) => {
            if cur >= pref - 1.0 || cur < clamped_val - CLAMP_RELEASE_SLACK {
                *clamped = None;
                cur
            } else {
                pref
            }
        }
    }
}

impl UiScaleController {
    pub(in crate::ui) fn init_for_startup(
        ctx: &egui::Context,
        scale: AppUiScale,
        saved: Option<crate::glass_scene::WindowPlacementState>,
        metrics: Option<crate::glass_scene::MonitorMetrics>,
        initial_outer_px: Option<(i32, i32)>,
    ) -> Self {
        let loaded_zoom = ctx.zoom_factor();
        let target_zoom = crate::glass_scene::resolve_ui_zoom(scale, metrics);
        // Commit target zoom before Frame 0 so egui computes the very first frame's screen_rect
        // at the exact resolved scale (calling `set_zoom_factor` pre-Frame-0 would overwrite
        // Frame 0's `screen_rect` from an empty `InputState`).
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.zoom_factor = target_zoom;
        });
        let valid = saved.filter(crate::glass_scene::WindowPlacementState::is_valid_size);
        let valid_origin = valid
            .filter(|s| s.active_monitor().is_some())
            .map(|s| s.effective_phys_origin());
        let preferred = valid.map_or(
            egui::vec2(
                crate::glass_scene::DEFAULT_WINDOW_INNER_W,
                crate::glass_scene::DEFAULT_WINDOW_INNER_H,
            ),
            |s| egui::vec2(s.width, s.height),
        );
        let (inner, clamped_inner_w, clamped_inner_h) =
            fit_inner_for_monitor(preferred, target_zoom, metrics);
        let mut outer_pos_pt = None;
        if let Some(m) = metrics {
            if let Some(origin_px) = valid_origin.or(initial_outer_px) {
                let clamped_px = crate::glass_scene::clamp_outer_origin_for_inner_points(
                    origin_px,
                    inner,
                    target_zoom,
                    m,
                );
                if valid_origin.is_some() || clamped_px != origin_px {
                    let eff_ppp = m.effective_dpi() * target_zoom;
                    outer_pos_pt = Some(egui::pos2(
                        clamped_px.0 as f32 / eff_ppp,
                        clamped_px.1 as f32 / eff_ppp,
                    ));
                }
            }
        }
        let mismatch = (loaded_zoom - target_zoom).abs() > 0.002;
        let pending_dispatch = mismatch.then_some(PendingScaleResize {
            target_zoom,
            inner_size_pt: inner,
            outer_pos_pt,
        });
        Self {
            applied_zoom: target_zoom,
            last_monitor_key: metrics.map(crate::glass_scene::MonitorMetrics::key),
            pending_dispatch,
            pending_resize_settle: None,
            pending_unmaximize_resize: false,
            suppress_record_frames: if mismatch { 3 } else { 0 },
            preferred_inner_pt: Some(preferred),
            clamped_inner_w,
            clamped_inner_h,
            last_stable_outer_px: valid_origin.or(initial_outer_px),
            rollback_reset: false,
            last_metrics: metrics,
            #[cfg(test)]
            test_monitor_metrics: None,
            #[cfg(test)]
            test_in_movesize: None,
        }
    }

    /// Resets `egui`'s persisted zoom options back to defaults before exiting into a rolled-back
    /// binary that has no Smart Scale UI, and prevents closing frames from re-applying zoom.
    pub(in crate::ui) fn reset_for_rollback(&mut self, ctx: &egui::Context) {
        self.rollback_reset = true;
        self.applied_zoom = 1.0;
        self.pending_dispatch = None;
        self.pending_resize_settle = None;
        self.pending_unmaximize_resize = false;
        self.suppress_record_frames = self.suppress_record_frames.max(3);
        ctx.options_mut(|o| {
            o.zoom_factor = 1.0;
            o.zoom_with_keyboard = true;
        });
    }

    #[inline]
    pub(in crate::ui) fn is_in_movesize(&self) -> bool {
        #[cfg(test)]
        {
            self.test_in_movesize
                .unwrap_or_else(crate::glass_scene::is_menu_in_movesize)
        }
        #[cfg(not(test))]
        {
            crate::glass_scene::is_menu_in_movesize()
        }
    }

    /// Preserves the user's unclamped preferred axis length when persisting `window.json` while
    /// the live viewport is work-area-clamped by a large scale preset or tighter monitor.
    #[inline]
    pub(in crate::ui) fn effective_record_inner_size(&self, observed_inner: egui::Vec2) -> egui::Vec2 {
        let Some(pref) = self.preferred_inner_pt else {
            return observed_inner;
        };
        egui::vec2(
            if self.clamped_inner_w.is_some() {
                pref.x
            } else {
                observed_inner.x
            },
            if self.clamped_inner_h.is_some() {
                pref.y
            } else {
                observed_inner.y
            },
        )
    }

    #[inline]
    pub(in crate::ui) fn should_suppress_geometry_record(&self) -> bool {
        self.pending_dispatch.is_some()
            || self.pending_resize_settle.is_some()
            || self.suppress_record_frames > 0
    }

    #[inline]
    pub(in crate::ui) fn tick_suppress(&mut self) {
        if self.pending_dispatch.is_none()
            && self.pending_resize_settle.is_none()
            && self.suppress_record_frames > 0
        {
            self.suppress_record_frames -= 1;
        }
    }

    fn arm_resize_settle(&mut self, expected_inner_pt: egui::Vec2, now: f64) {
        self.pending_resize_settle = Some(PendingResizeSettle {
            expected_inner_pt,
            dispatched_at: now,
            frames_waited: 0,
        });
        self.suppress_record_frames = self.suppress_record_frames.max(2);
    }

    #[inline]
    pub(in crate::ui) fn effective_zoom_or(&self, fallback: f32) -> f32 {
        if self.applied_zoom.is_finite() && (0.5..=3.0).contains(&self.applied_zoom) {
            self.applied_zoom
        } else {
            fallback
        }
    }

    pub(in crate::ui) fn sync(&mut self, ctx: &egui::Context, scale: AppUiScale) {
        if self.rollback_reset {
            return;
        }
        if ctx.options(|o| o.zoom_with_keyboard) {
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
        }

        let (now, minimized, maximized, pointer_any_down, cur_inner_pt, cur_outer_px) =
            ctx.input(|i| {
                let vp = i.viewport();
                let ppp = i.pixels_per_point;
                let inner = vp.inner_rect.map(|r| r.size());
                let outer_px = vp
                    .outer_rect
                    .map(|r| ((r.min.x * ppp).round() as i32, (r.min.y * ppp).round() as i32));
                (
                    i.time,
                    vp.minimized == Some(true),
                    vp.maximized == Some(true),
                    i.pointer.any_down(),
                    inner,
                    outer_px,
                )
            });

        #[cfg(test)]
        let metrics = self
            .test_monitor_metrics
            .or_else(crate::glass_scene::menu_monitor_metrics);
        #[cfg(not(test))]
        let metrics = crate::glass_scene::menu_monitor_metrics();
        self.last_metrics = metrics;

        let in_movesize = self.is_in_movesize();

        // Wait for Win32's asynchronous `SWP_ASYNCWINDOWPOS` resize (`ViewportCommand::InnerSize`)
        // to land (or time out after 120ms) before letting live `cur_inner_pt` touch `preferred_inner_pt`.
        if let Some(mut settle) = self.pending_resize_settle {
            const SETTLE_TOL_PT: f32 = 2.5;
            const SETTLE_TIMEOUT_SECS: f64 = 0.12;
            const SETTLE_MAX_STALE_TIME_FRAMES: u8 = 4;
            let arrived = cur_inner_pt.is_some_and(|c| {
                (c.x - settle.expected_inner_pt.x).abs() <= SETTLE_TOL_PT
                    && (c.y - settle.expected_inner_pt.y).abs() <= SETTLE_TOL_PT
            });
            let timed_out = if now > settle.dispatched_at {
                now - settle.dispatched_at >= SETTLE_TIMEOUT_SECS
            } else {
                settle.frames_waited >= SETTLE_MAX_STALE_TIME_FRAMES
            };
            if arrived || timed_out || minimized || maximized || in_movesize {
                self.pending_resize_settle = None;
                if timed_out {
                    self.suppress_record_frames = 0;
                } else if arrived {
                    self.suppress_record_frames = self.suppress_record_frames.min(1);
                }
            } else {
                settle.frames_waited = settle.frames_waited.saturating_add(1);
                self.pending_resize_settle = Some(settle);
            }
        }

        const MIN_SIZE_QUANT_SLACK: f32 = 1.0;
        let clamp_stable_inner = |sz: egui::Vec2| -> Option<egui::Vec2> {
            (sz.x.is_finite()
                && sz.y.is_finite()
                && sz.x >= crate::glass_scene::MIN_WINDOW_INNER_W - MIN_SIZE_QUANT_SLACK
                && sz.y >= crate::glass_scene::MIN_WINDOW_INNER_H - MIN_SIZE_QUANT_SLACK)
                .then(|| {
                    egui::vec2(
                        sz.x.max(crate::glass_scene::MIN_WINDOW_INNER_W),
                        sz.y.max(crate::glass_scene::MIN_WINDOW_INNER_H),
                    )
                })
        };

        let live_zoom = ctx.zoom_factor();
        let target_zoom = crate::glass_scene::resolve_ui_zoom(scale, metrics);
        let mon_key = metrics.map(crate::glass_scene::MonitorMetrics::key);
        let monitor_changed = match (self.last_monitor_key, mon_key) {
            (Some(old), Some(new)) => old != new,
            _ => false,
        };
        let zoom_changed = (target_zoom - self.applied_zoom).abs() > 0.002
            || (self.pending_dispatch.is_none() && (live_zoom - target_zoom).abs() > 0.002);

        if !self.should_suppress_geometry_record() && !minimized && !maximized && !in_movesize {
            if !zoom_changed && !monitor_changed && !self.pending_unmaximize_resize {
                if let Some(sz) = cur_inner_pt.and_then(clamp_stable_inner) {
                    let next_pref = match self.preferred_inner_pt {
                        Some(prev) => egui::vec2(
                            reconcile_preferred_axis(sz.x, prev.x, &mut self.clamped_inner_w),
                            reconcile_preferred_axis(sz.y, prev.y, &mut self.clamped_inner_h),
                        ),
                        None => sz,
                    };
                    self.preferred_inner_pt = Some(next_pref);
                }
            }
            if let Some(px) = cur_outer_px {
                self.last_stable_outer_px = Some(px);
            }
        }

        // Phase 2: once egui has committed `target_zoom`, emit `MinInnerSize`, clamped
        // `OuterPosition` (before expanding so we never spill onto an adjacent monitor/taskbar),
        // and proportional `InnerSize` using the NEW `pixels_per_point = target_zoom * native_dpi`.
        if let Some(req) = self.pending_dispatch {
            if !minimized && (live_zoom - req.target_zoom).abs() < 0.002 {
                self.pending_dispatch = None;
                let superseded = !in_movesize
                    && !pointer_any_down
                    && (target_zoom - req.target_zoom).abs() > 0.002;
                if !superseded {
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                        crate::glass_scene::MIN_WINDOW_INNER_W,
                        crate::glass_scene::MIN_WINDOW_INNER_H,
                    )));
                    if !maximized {
                        self.pending_unmaximize_resize = false;
                        if let Some(pos_pt) = req.outer_pos_pt {
                            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos_pt));
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(req.inner_size_pt));
                        self.arm_resize_settle(req.inner_size_pt, now);
                    } else {
                        self.pending_unmaximize_resize = true;
                        self.pending_resize_settle = None;
                        self.suppress_record_frames = 0;
                    }
                }
            }
        }

        // Phase 1: detect config scale change, active monitor change, or deferred unmaximize resize
        // (deferring while user holds a pointer button or drags so widgets/window never jump mid-gesture).
        if !minimized && !in_movesize && !pointer_any_down {
            let dpi_changed = match (self.last_monitor_key, mon_key) {
                (Some((_, _, _, _, old_dpi)), Some((_, _, _, _, new_dpi))) => old_dpi != new_dpi,
                _ => false,
            };
            self.last_monitor_key = mon_key;

            let clamped_outer_pos =
                |inner_pt: egui::Vec2, zoom: f32, m: crate::glass_scene::MonitorMetrics| {
                    let origin_px = crate::glass_scene::menu_outer_origin_px()
                        .or(self.last_stable_outer_px)
                        .or(cur_outer_px)?;
                    let clamped_px = crate::glass_scene::clamp_outer_origin_for_inner_points(
                        origin_px, inner_pt, zoom, m,
                    );
                    if clamped_px != origin_px {
                        let eff_ppp = m.effective_dpi() * zoom;
                        Some(egui::pos2(
                            clamped_px.0 as f32 / eff_ppp,
                            clamped_px.1 as f32 / eff_ppp,
                        ))
                    } else {
                        None
                    }
                };

            if zoom_changed {
                let preferred = self
                    .preferred_inner_pt
                    .or_else(|| cur_inner_pt.and_then(clamp_stable_inner))
                    .unwrap_or(egui::vec2(
                        crate::glass_scene::DEFAULT_WINDOW_INNER_W,
                        crate::glass_scene::DEFAULT_WINDOW_INNER_H,
                    ));
                self.preferred_inner_pt = Some(preferred);
                let (fit_inner, next_cw, next_ch) =
                    fit_inner_for_monitor(preferred, target_zoom, metrics);
                self.clamped_inner_w = next_cw;
                self.clamped_inner_h = next_ch;
                let outer_pos_pt =
                    metrics.and_then(|m| clamped_outer_pos(fit_inner, target_zoom, m));
                self.applied_zoom = target_zoom;
                self.pending_unmaximize_resize = false;
                self.pending_resize_settle = None;
                self.pending_dispatch = Some(PendingScaleResize {
                    target_zoom,
                    inner_size_pt: fit_inner,
                    outer_pos_pt,
                });
                self.suppress_record_frames = self.suppress_record_frames.max(3);
                if (live_zoom - target_zoom).abs() > 0.002 {
                    ctx.set_zoom_factor(target_zoom);
                } else {
                    ctx.request_repaint();
                }
            } else if monitor_changed {
                if dpi_changed {
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                        crate::glass_scene::MIN_WINDOW_INNER_W,
                        crate::glass_scene::MIN_WINDOW_INNER_H,
                    )));
                }
                if let Some(m) = metrics {
                    let preferred = self
                        .preferred_inner_pt
                        .or_else(|| cur_inner_pt.and_then(clamp_stable_inner))
                        .unwrap_or(egui::vec2(
                            crate::glass_scene::DEFAULT_WINDOW_INNER_W,
                            crate::glass_scene::DEFAULT_WINDOW_INNER_H,
                        ));
                    self.preferred_inner_pt = Some(preferred);
                    let was_clamped =
                        self.clamped_inner_w.is_some() || self.clamped_inner_h.is_some();
                    let (fit_inner, next_cw, next_ch) =
                        fit_inner_for_monitor(preferred, target_zoom, Some(m));
                    let now_clamped = next_cw.is_some() || next_ch.is_some();
                    self.clamped_inner_w = next_cw;
                    self.clamped_inner_h = next_ch;
                    let cur_differs = cur_inner_pt.is_some_and(|c| {
                        (c.x - fit_inner.x).abs() > 2.0 || (c.y - fit_inner.y).abs() > 2.0
                    });
                    if maximized {
                        if was_clamped || now_clamped {
                            self.pending_unmaximize_resize = true;
                        }
                    } else {
                        let had_pending_unmax = std::mem::take(&mut self.pending_unmaximize_resize);
                        if (was_clamped || now_clamped || had_pending_unmax) && cur_differs {
                            if let Some(pos_pt) = clamped_outer_pos(fit_inner, target_zoom, m) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos_pt));
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit_inner));
                            self.arm_resize_settle(fit_inner, now);
                        }
                    }
                }
            } else if !maximized && self.pending_unmaximize_resize && self.pending_dispatch.is_none()
            {
                self.pending_unmaximize_resize = false;
                if let Some(preferred) = self.preferred_inner_pt {
                    let (fit_inner, next_cw, next_ch) =
                        fit_inner_for_monitor(preferred, target_zoom, metrics);
                    self.clamped_inner_w = next_cw;
                    self.clamped_inner_h = next_ch;
                    let cur_differs = cur_inner_pt.is_none_or(|c| {
                        (c.x - fit_inner.x).abs() > 2.0 || (c.y - fit_inner.y).abs() > 2.0
                    });
                    if cur_differs {
                        if let Some(pos_pt) =
                            metrics.and_then(|m| clamped_outer_pos(fit_inner, target_zoom, m))
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos_pt));
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit_inner));
                        self.arm_resize_settle(fit_inner, now);
                    }
                }
            }
        } else if !minimized && !maximized && !in_movesize && self.pending_unmaximize_resize {
            // Pointer held on the exact frame the window unmaximizes: prevent recording the stale
            // restored frame before the deferred unmaximize resize can dispatch on pointer release.
            self.suppress_record_frames = self.suppress_record_frames.max(1);
        }
    }
}

pub(in crate::ui) fn viewport_geometry_for_record(
    ctx: &egui::Context,
    ui_scale: Option<&UiScaleController>,
) -> Option<(egui::Rect, egui::Rect, bool, f32)> {
    const MIN_SIZE_QUANT_SLACK: f32 = 1.0;
    // Read `i.pixels_per_point` directly from `InputState` — calling `ctx.pixels_per_point()`
    // inside `ctx.input(...)` re-enters `egui::Context`'s non-reentrant write lock and deadlocks
    // the UI thread on frame 0 before `eframe` ever shows the window!
    let (inner, outer, maximized, dpi_scale) = ctx.input(|i| {
        let vp = i.viewport();
        Some((
            vp.inner_rect?,
            vp.outer_rect?,
            vp.maximized == Some(true),
            i.pixels_per_point,
        ))
    })?;
    let valid_inner = inner.width().is_finite()
        && inner.height().is_finite()
        && inner.width() >= crate::glass_scene::MIN_WINDOW_INNER_W - MIN_SIZE_QUANT_SLACK
        && inner.height() >= crate::glass_scene::MIN_WINDOW_INNER_H - MIN_SIZE_QUANT_SLACK;
    let effective_inner = match (ui_scale, !maximized && valid_inner) {
        (Some(scale), true) => {
            egui::Rect::from_min_size(inner.min, scale.effective_record_inner_size(inner.size()))
        }
        _ => inner,
    };
    Some((effective_inner, outer, maximized, dpi_scale))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::ui) fn record_viewport_geometry(ctx: &egui::Context) {
    record_viewport_geometry_with_scale(ctx, None);
}

pub(in crate::ui) fn record_viewport_geometry_with_scale(
    ctx: &egui::Context,
    ui_scale: Option<&UiScaleController>,
) {
    if let Some((inner, outer, maximized, dpi_scale)) = viewport_geometry_for_record(ctx, ui_scale)
    {
        crate::glass_scene::record_normal_window_geometry(inner, outer, maximized, dpi_scale);
    }
}

impl eframe::App for DbdSuiteApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Keep solid themes' WGL framebuffer opaque matching their canvas color so resize edges
        // never flash pure black, while preserving 0-alpha transparency for Liquid Glass Acrylic.
        // Fall back to `menu_theme()` on transient lock contention so Liquid Glass never flashes dark.
        let theme = self
            .shared
            .try_read()
            .map(|s| s.cfg.ui_theme)
            .unwrap_or_else(|_| crate::glass_scene::menu_theme());
        match theme {
            UiTheme::LiquidGlass => [0.0; 4],
            UiTheme::QuietGraphite => [22.0 / 255.0, 23.0 / 255.0, 25.0 / 255.0, 1.0],
            UiTheme::Graphite => [13.0 / 255.0, 16.0 / 255.0, 21.0 / 255.0, 1.0],
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        crate::glass_scene::save_normal_window_geometry_if_dirty();
        crate::ui_lens_gl::shutdown(gl);
        self.bw_ctrl.lock_or_recover().shutdown();
        self.shared
            .write_or_recover()
            .swf
            .shutdown_graceful(Duration::from_millis(180));
        let (
            saver,
            cfg,
            needs_flush,
            hist_saver,
            hist_state,
            hist_path,
            hist_rev,
            hist_needs_flush,
        ) = {
            let mut s = self.shared.write_or_recover();
            s.tutorial_open = false;
            s.ui_search_open = false;
            s.stop_pablo_detection();
            s.chase_timer.finish();
            let finalized_pablo = s.finalize_current_pablo_match();
            s.sync_recovered_pablo_history();
            let marked_tutorial = if self.tutorial.was_shown && !s.cfg.tutorial_prompt_seen {
                s.cfg.tutorial_prompt_seen = true;
                true
            } else {
                false
            };
            let cur_tab_key = self.tab.as_key();
            let saved_last_tab = if s.cfg.last_tab != cur_tab_key {
                s.cfg.last_tab = cur_tab_key.to_owned();
                true
            } else {
                false
            };
            let pending = s.config_saver.has_pending_or_inflight();
            let (saver, cfg) = s.clone_saver_and_cfg();
            let needs_flush = marked_tutorial
                || saved_last_tab
                || self.dirty_cfg
                || pending
                || s.config_save_error.is_some()
                || s.config_saver.last_error().is_some();
            let hist_pending = s.pablo_history_saver.has_pending_or_inflight();
            let (hist_saver, hist_state, hist_path, hist_rev) =
                s.clone_pablo_history_saver_and_state();
            let hist_needs_flush = finalized_pablo
                || hist_pending
                || s.pablo_history_save_error.is_some()
                || s.pablo_history_saver.last_error().is_some();
            (
                saver,
                cfg,
                needs_flush,
                hist_saver,
                hist_state,
                hist_path,
                hist_rev,
                hist_needs_flush,
            )
        };
        if needs_flush {
            let _ = saver.flush_sync(cfg, true);
        } else {
            saver.wait_idle(true);
        }
        if hist_needs_flush {
            let _ = hist_saver.flush_sync_rev(hist_state, hist_rev, true, hist_path.as_deref());
        } else {
            hist_saver.wait_idle(true);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(startup) = self.update_startup.take() {
            startup.ready();
        }
        let (bg_err_update, hist_err_update, has_recovered_hist) = {
            let s = self.shared.read_or_recover();
            let bg_err = s.config_saver.last_error();
            let hist_err = s.pablo_history_saver.last_error();
            (
                (bg_err != s.config_save_error).then_some(bg_err),
                (hist_err != s.pablo_history_save_error).then_some(hist_err),
                s.pablo_history_saver.has_recovered_snapshot(),
            )
        };
        if bg_err_update.is_some() || hist_err_update.is_some() || has_recovered_hist {
            let mut s = self.shared.write_or_recover();
            if let Some(bg_err) = bg_err_update {
                s.config_save_error = bg_err;
            }
            if let Some(hist_err) = hist_err_update {
                s.pablo_history_save_error = hist_err;
            }
            if has_recovered_hist {
                s.sync_recovered_pablo_history();
            }
        }
        if self.updater.poll(|op| {
            let is_rollback = op == crate::updater::OperationKind::Rollback;
            let (saver, mut cfg, next_dismissed, needs_flush) = {
                let s = self.shared.read_or_recover();
                let next_dismissed = is_rollback
                    .then(|| {
                        crate::updater::rollback_dismissed_version(
                            &s.cfg.dismissed_update_version,
                            crate::updater::VERSION,
                        )
                    })
                    .flatten();
                let pending = s.config_saver.has_pending_or_inflight();
                let (saver, cfg) = s.clone_saver_and_cfg();
                let needs_flush = next_dismissed.is_some()
                    || self.dirty_cfg
                    || pending
                    || s.config_save_error.is_some()
                    || s.config_saver.last_error().is_some();
                (saver, cfg, next_dismissed, needs_flush)
            };
            if let Some(ref ver) = next_dismissed {
                // Suppress the startup update modal for the version we rolled back from without clobbering newer dismissals.
                cfg.dismissed_update_version = ver.clone();
            }
            if needs_flush {
                if let Err(error) = saver.flush_sync(cfg, false) {
                    self.shared.write_or_recover().config_save_error = Some(error.clone());
                    return Err(if is_rollback {
                        format!("Откат отложен до сохранения настроек ({error}).")
                    } else {
                        format!("Обновление отложено до сохранения настроек ({error}).")
                    });
                }
                let mut s = self.shared.write_or_recover();
                if let Some(ver) = next_dismissed {
                    s.cfg.dismissed_update_version = ver;
                }
                s.config_save_error = None;
                self.dirty_cfg = false;
                self.save_err_retries = 0;
            } else {
                saver.wait_idle(false);
            }
            let hist_saver = self.shared.read_or_recover().pablo_history_saver.clone();
            hist_saver.wait_idle(false);
            let (hist_state, hist_path, hist_rev, hist_needs_retry) = {
                let mut s = self.shared.write_or_recover();
                s.sync_recovered_pablo_history();
                let needs_retry = s.pablo_history_save_error.is_some()
                    || s.pablo_history_saver.last_error().is_some();
                let (_, hist_state, hist_path, hist_rev) =
                    s.clone_pablo_history_saver_and_state();
                (hist_state, hist_path, hist_rev, needs_retry)
            };
            if hist_needs_retry {
                if let Err(error) = hist_saver.flush_sync_rev(
                    hist_state,
                    hist_rev,
                    false,
                    hist_path.as_deref(),
                ) {
                    self.shared.write_or_recover().pablo_history_save_error = Some(error.clone());
                    return Err(if is_rollback {
                        format!("Откат отложен до сохранения истории матчей ({error}).")
                    } else {
                        format!("Обновление отложено до сохранения истории матчей ({error}).")
                    });
                }
                let mut s = self.shared.write_or_recover();
                s.sync_recovered_pablo_history();
                s.pablo_history_save_error = None;
            }
            Ok(())
        }) {
            if self.updater.is_rollback() {
                self.ui_scale.reset_for_rollback(ctx);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Advance LRU frame clock, trim stale off-screen icon textures between frames (never mid-frame!),
        // and reset per-frame decode budget so large Bloodweb grids load progressively without hitches.
        ICON_FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
        self.trim_icon_texture_cache();
        self.icon_decodes_this_frame = 0;
        // Event-driven repaint scheduling: 0 Hz when completely idle or hidden behind DBD/minimized;
        // smooth live ticks only while active timers, downloads, Auto Bloodweb, or debounced saves run!
        let bw_on = self.bw_ctrl.lock().map(|c| c.is_running()).unwrap_or(false);
        let dl_update = matches!(self.updater.status, crate::updater::Status::Downloading(..));
        let (fast_ui, dbd_fg_now, theme, lang, app_ui_scale, show_rec, has_save_err) = {
            let s = self.shared.read_or_recover();
            let live_1v1 = s.cfg.timer.enabled && s.timer.state == OneVOneState::Running && self.tab == Tab::Timer1v1;
            let live_pablo = s.cfg.chase_timer.enabled && s.chase_timer.running && self.tab == Tab::Pablo;
            let live_ds = s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec) && self.tab == Tab::Ds;
            let live_swf = self.tab == Tab::Swf
                && (s.swf.any_in_chase() || s.swf.is_connecting_or_reconnecting());
            (
                live_1v1
                    || live_pablo
                    || live_ds
                    || live_swf
                    || s.bulk_dl.active
                    || dl_update
                    || bw_on,
                s.dbd_foreground,
                s.cfg.ui_theme,
                s.cfg.ui_lang,
                s.cfg.app_ui_scale,
                s.cfg.show_recommendations,
                s.config_save_error.is_some(),
            )
        };
        let restarting = matches!(self.updater.status, crate::updater::Status::Restarting);
        if restarting {
            if self.updater.is_rollback() {
                self.ui_scale.reset_for_rollback(ctx);
            }
        } else {
            self.ui_scale.sync(ctx, app_ui_scale);
        }
        if configured_theme(ctx) != Some(theme) || ctx.theme() != egui::Theme::Dark {
            configure_theme(ctx, theme);
            crate::glass_scene::caption(theme);
            if !theme.is_glass() {
                crate::ui_lens_gl::schedule_release_backdrop(ctx);
            }
        }
        sync_frame_font_weights(ctx);
        if current_lang(ctx) != lang {
            set_lang(ctx, lang);
        }
        if show_recommendations(ctx) != show_rec {
            set_show_recommendations(ctx, show_rec);
        }
        let palette = theme_palette(theme);
        let ui_visible = UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));

        if !has_save_err {
            self.save_err_retries = 0;
        }
        let can_retry_err = has_save_err && self.save_err_retries < 3;
        let retry_after = if can_retry_err {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(450)
        };
        if (self.dirty_cfg || can_retry_err) && self.last_save.elapsed() > retry_after {
            let was_err_retry = !self.dirty_cfg && can_retry_err;
            {
                let mut s = self.shared.write_or_recover();
                s.save_config();
                self.dirty_cfg = false;
                if was_err_retry {
                    self.save_err_retries = self.save_err_retries.saturating_add(1);
                }
            }
            self.last_save = Instant::now();
        }
        let next_repaint_ms = if self.dirty_cfg {
            Some(460u64)
        } else if can_retry_err {
            Some(3000)
        } else if minimized || !ui_visible {
            None
        } else if fast_ui {
            Some(if dbd_fg_now { 600 } else { 120 })
        } else if self.confirm_profile_reset.is_some() || self.topbar_tools.has_active_feedback() {
            Some(500)
        } else {
            None
        };
        if let Some(delay_ms) = next_repaint_ms {
            ctx.request_repaint_after(Duration::from_millis(delay_ms));
        }
        let unfocused = ctx.input(|i| i.focused == false);
        if minimized || unfocused {
            self.topbar_tools.close_popovers();
            self.sync_ui_search_open_flag();
        }
        if minimized || unfocused {
            if self.editing_hotkey.is_some() {
                self.editing_hotkey = None;
                self.hotkey_just_opened = false;
                ctx.data_mut(|d| {
                    d.insert_temp(egui::Id::new("hk_manual_type_mode"), false);
                    d.remove::<(String, String)>(egui::Id::new("hk_pending_conflict"));
                });
            }
            if self.shared.read_or_recover().hotkey_editing {
                self.shared.write_or_recover().hotkey_editing = false;
            }
        }
        if minimized {
            crate::glass_scene::save_normal_window_geometry_if_dirty();
            if self.dirty_cfg {
                self.shared.write_or_recover().save_config();
                self.dirty_cfg = false;
                self.last_save = Instant::now();
            }
            return;
        }
        if restarting {
            // Preserve previously recorded normal bounds during update/rollback shutdown
            // (especially after rollback resets zoom_factor to 1.0 on the existing physical window).
        } else if self.ui_scale.should_suppress_geometry_record() {
            self.ui_scale.tick_suppress();
            ctx.request_repaint_after(Duration::from_millis(32));
        } else if !self.ui_scale.is_in_movesize() {
            record_viewport_geometry_with_scale(ctx, Some(&self.ui_scale));
        }

        // Global Ctrl+K shortcut & popover keyboard navigation (suppressed while modals/keybind edit are active)
        let dismissed_update = self
            .shared
            .read_or_recover()
            .cfg
            .dismissed_update_version
            .clone();
        let modal_active = self.tutorial.is_open()
            || self.should_show_update_modal(&dismissed_update)
            || self.editing_hotkey.is_some();
        let mut search_activate: Option<&'static FeatureEntry> = None;
        let mut search_kb_nav = false;
        if modal_active {
            self.topbar_tools.close_popovers();
        } else {
            let ctrl_k = ctx.input(|i| {
                i.events.iter().any(|ev| {
                    matches!(
                        ev,
                        egui::Event::Key {
                            key,
                            physical_key,
                            pressed: true,
                            modifiers,
                            ..
                        } if (modifiers.command || modifiers.ctrl)
                            && !modifiers.alt
                            && !modifiers.shift
                            && (*key == egui::Key::K || *physical_key == Some(egui::Key::K))
                    )
                })
            });
            if ctrl_k {
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::K);
                });
                self.topbar_tools.open_search();
                ctx.request_repaint();
            }

            // Ctrl+Z undoes recent widget moves (and layout resets in chronological order) while
            // HUD Editor / Move HUD is active (suppressed while typing or popovers/confirmations are open).
            let any_edit_mode_now = self.shared.read_or_recover().any_edit_mode();
            if any_edit_mode_now
                && !self.topbar_tools.search_open
                && !self.topbar_tools.reset_pos_open
                && self.topbar_tools.pending_reset_confirm.is_none()
                && !ctx.wants_keyboard_input()
            {
                let ctrl_z = ctx.input(|i| {
                    i.events.iter().any(|ev| {
                        matches!(
                            ev,
                            egui::Event::Key {
                                key,
                                physical_key,
                                pressed: true,
                                modifiers,
                                ..
                            } if (modifiers.command || modifiers.ctrl)
                                && !modifiers.alt
                                && !modifiers.shift
                                && (*key == egui::Key::Z || *physical_key == Some(egui::Key::Z))
                        )
                    })
                });
                if ctrl_z {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z);
                    });
                    if let Some(kind) = self
                        .shared
                        .write_or_recover()
                        .undo_last_position_action()
                    {
                        let msg = match kind {
                            super::runtime::PositionUndoKind::Move => {
                                lang.t("Перемещение отменено", "Widget move undone")
                            }
                            super::runtime::PositionUndoKind::Reset => {
                                lang.t("Предыдущая раскладка возвращена", "Previous layout restored")
                            }
                        };
                        self.topbar_tools.note_reset_feedback(msg.to_owned());
                        ctx.request_repaint();
                    }
                }
            }

            if self.topbar_tools.search_open {
                let preview_results = {
                    let s = self.shared.read_or_recover();
                    search_features_with_config(&self.topbar_tools.search_query, lang, &s.cfg)
                };
                if preview_results.is_empty() {
                    self.topbar_tools.search_selected = 0;
                } else {
                    self.topbar_tools.search_selected =
                        self.topbar_tools.search_selected.min(preview_results.len() - 1);
                }
                let (esc, down, up, enter) = ctx.input(|i| {
                    let unmodified = |target: egui::Key| {
                        !i.modifiers.any()
                            && i.events.iter().any(|ev| {
                                matches!(
                                    ev,
                                    egui::Event::Key {
                                        key,
                                        pressed: true,
                                        modifiers,
                                        ..
                                    } if *key == target && !modifiers.any()
                                )
                            })
                    };
                    (
                        unmodified(egui::Key::Escape),
                        unmodified(egui::Key::ArrowDown),
                        unmodified(egui::Key::ArrowUp),
                        unmodified(egui::Key::Enter),
                    )
                });
                if esc {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    });
                    self.topbar_tools.close_search(true);
                    surrender_topbar_search_focus(ctx);
                } else if down && !preview_results.is_empty() {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                    });
                    self.topbar_tools.search_selected =
                        (self.topbar_tools.search_selected + 1) % preview_results.len();
                    search_kb_nav = true;
                } else if up && !preview_results.is_empty() {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                    });
                    self.topbar_tools.search_selected = if self.topbar_tools.search_selected == 0 {
                        preview_results.len() - 1
                    } else {
                        self.topbar_tools.search_selected - 1
                    };
                    search_kb_nav = true;
                } else if enter {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                    });
                    if let Some(res) = preview_results.get(self.topbar_tools.search_selected) {
                        search_activate = Some(res.entry);
                    }
                }
            } else if (self.topbar_tools.reset_pos_open
                || self.topbar_tools.pending_reset_confirm.is_some())
                && ctx.input(|i| {
                    !i.modifiers.any()
                        && i.events.iter().any(|ev| {
                            matches!(
                                ev,
                                egui::Event::Key {
                                    key: egui::Key::Escape,
                                    pressed: true,
                                    modifiers,
                                    ..
                                } if !modifiers.any()
                            )
                        })
                })
            {
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
                if self.topbar_tools.pending_reset_confirm.is_some() {
                    self.topbar_tools.pending_reset_confirm = None;
                } else {
                    self.topbar_tools.reset_pos_open = false;
                }
            }
        }

        // Unified Top Command Bar (Brand + 1-click Mode Profiles + Feature Search + Quick Utility Pills)
        let mut topbar_changed = false;
        let mut tutorial_anchors = TutorialAnchors::default();
        let mut search_box_rect: Option<egui::Rect> = None;
        let mut reset_btn_rect: Option<egui::Rect> = None;
        let topbar_resp = egui::TopBottomPanel::top("top_command_bar")
            .resizable(false)
            .exact_height(46.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let full_w = ui.available_width();
                let compact = full_w < 980.0;
                let show_reset_label = full_w >= 1120.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(full_w, 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Left: Brand emblem + title + version badge
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (emblem_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        if ui.is_rect_visible(emblem_rect) {
                            draw_brand_emblem(ui.painter(), emblem_rect.center(), 22.0, palette);
                        }
                        ui.label(text_semibold("DBD Overlay", 14.5, palette.text));
                        let version = crate::updater::VERSION.split('-').next().unwrap_or(crate::updater::VERSION);
                        egui::Frame::new()
                            .fill(palette.track)
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(RichText::new(format!("v{version}")).monospace().size(10.0).color(palette.muted))
                                    .on_hover_text(crate::updater::VERSION);
                            });

                        let center_gap = ((full_w - 860.0) * 0.08).clamp(8.0, 20.0);
                        ui.add_space(center_gap);

                        // Center: 1-click Mode Profile Switcher pill (Public Surv / Public Killer / 1v1)
                        let (active_prof, prof_hk, summaries) = {
                            let s = self.shared.read_or_recover();
                            let summaries = ModeProfileId::ALL.map(|id| {
                                let snap = if s.cfg.active_profile == Some(id) {
                                    ModeProfileSnapshot::from_config(&s.cfg)
                                } else {
                                    s.cfg.mode_profiles.get(&id).cloned()
                                        .unwrap_or_else(|| ModeProfileSnapshot::preset(id))
                                };
                                snap.summary(lang)
                            });
                            (s.cfg.active_profile, s.cfg.hotkey("profile_next").map(str::to_owned), summaries)
                        };
                        if self.confirm_profile_reset.is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(3)) {
                            self.confirm_profile_reset = None;
                        }
                        let mut switch_to: Option<ModeProfileId> = None;
                        let mut reset_id: Option<ModeProfileId> = None;
                        let profiles_frame = egui::Frame::new()
                            .fill(palette.track)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::same(2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let prof_pad_x = if compact || (full_w < 1020.0 && self.confirm_profile_reset.is_some()) {
                                    7.5
                                } else {
                                    10.0
                                };
                                ui.spacing_mut().button_padding = Vec2::new(prof_pad_x, 3.0);
                                ui.horizontal(|ui| {
                                    for (idx, id) in ModeProfileId::ALL.into_iter().enumerate() {
                                        let selected = active_prof == Some(id);
                                        let armed_reset = self.confirm_profile_reset.is_some_and(|(rid, _)| rid == id);
                                        let label_txt = if armed_reset {
                                            lang.t("Сбросить?", "Reset?")
                                        } else if compact {
                                            id.short_label(lang)
                                        } else {
                                            id.full_label(lang)
                                        };
                                        let label_rt = if armed_reset {
                                            text_medium(label_txt, 11.4, palette.danger_text)
                                        } else if selected {
                                            text_medium(label_txt, 11.4, palette.accent_on_container)
                                        } else {
                                            RichText::new(label_txt).size(11.4).color(palette.secondary)
                                        };
                                        let btn = egui::Button::new(label_rt)
                                            .fill(if armed_reset {
                                                palette.danger_bg
                                            } else if selected {
                                                palette.active
                                            } else {
                                                Color32::TRANSPARENT
                                            })
                                            .stroke(if armed_reset {
                                                Stroke::new(1.0_f32, palette.danger_border)
                                            } else {
                                                Stroke::NONE
                                            })
                                            .corner_radius(CornerRadius::same(R_CONTROL))
                                            .min_size(Vec2::new(0.0, 22.0));
                                        let hk_line = prof_hk
                                            .as_deref()
                                            .map(|k| format!("\n{}: {k}", lang.t("Хоткей переключения", "Cycle hotkey")))
                                            .unwrap_or_default();
                                        let tip = format!(
                                            "{}\n{}{}\n{}",
                                            id.full_label(lang),
                                            summaries[idx],
                                            hk_line,
                                            if armed_reset {
                                                lang.t("ПКМ ещё раз — подтвердить сброс профиля", "Right-click again to confirm profile reset")
                                            } else {
                                                lang.t("ПКМ дважды — сбросить по умолчанию", "Right-click twice to reset to default")
                                            },
                                        );
                                        let resp = ui.add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(tip);
                                        if palette.glass {
                                            crate::glass_scene::control(ui, resp.rect, f32::from(R_CONTROL));
                                            if selected {
                                                ui.painter().add(crate::ui_kit::glass_surface(ui, resp.rect, f32::from(R_CONTROL)));
                                            }
                                        }
                                        if resp.clicked() {
                                            self.confirm_profile_reset = None;
                                            switch_to = Some(id);
                                        } else if resp.secondary_clicked() {
                                            if armed_reset {
                                                self.confirm_profile_reset = None;
                                                reset_id = Some(id);
                                            } else {
                                                self.confirm_profile_reset = Some((id, Instant::now()));
                                            }
                                        }
                                    }
                                });
                            });
                        tutorial_anchors.top_profiles = Some(profiles_frame.response.rect);
                        if let Some(id) = switch_to {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            self.apply_profile_action(ctx, id);
                        } else if let Some(id) = reset_id {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            self.shared.write_or_recover().reset_mode_profile(id);
                            topbar_changed = true;
                            ctx.request_repaint();
                        }

                        // Right: Quick utility pills (RU/EN, OBS, DBD Only, Reset Positions, Move Overlays, Layout HUD)
                        // plus the adaptive Top Feature Search input centered in the exact remaining span!
                        // Snapshot under a short shared read lock; only take a write lock if a pill is clicked.
                        let (
                            cur_lang_en,
                            cur_excl,
                            cur_dbd_only,
                            cur_edit,
                            cur_studio,
                            edit_hk,
                            custom_pos_count,
                            has_undo_pos,
                        ) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.cfg.ui_lang.is_en(),
                                s.cfg.exclude_from_capture,
                                s.cfg.only_when_dbd_active,
                                s.cfg.edit_mode,
                                s.layout_studio_mode,
                                s.cfg.hotkey("edit").map(str::to_owned),
                                s.cfg.custom_overlay_position_count(),
                                s.has_reset_undo_for(s.cfg.active_profile),
                            )
                        };
                        let mut toggle_lang = false;
                        let mut toggle_obs = false;
                        let mut toggle_dbd_only = false;
                        let mut toggle_reset_menu = false;
                        let mut toggle_edit = false;
                        let mut toggle_studio = false;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            let draw_flag_btn = |ui: &mut egui::Ui, label: &str, tone: SidebarBtnTone, mono: bool| {
                                if palette.quiet {
                                    topbar_ghost_button(ui, label, tone, 26.0, mono)
                                } else {
                                    topbar_pill_button(ui, label, tone, 26.0, mono)
                                }
                            };

                            // 1. Language toggle pill / quiet ghost flag (RU / EN)
                            let lang_code = if cur_lang_en { "EN" } else { "RU" };
                            let lang_resp = draw_flag_btn(ui, lang_code, SidebarBtnTone::Neutral, true)
                                .on_hover_text(lang.t(
                                    "Переключить язык интерфейса (RU / EN)",
                                    "Switch interface language (RU / EN)",
                                ));
                            if lang_resp.clicked() {
                                toggle_lang = true;
                            }

                            // 2. Hide from OBS toggle pill / quiet ghost flag
                            let obs_tone = if cur_excl {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let obs_resp = draw_flag_btn(ui, "OBS", obs_tone, false)
                                .on_hover_text(if cur_excl {
                                    lang.t("Скрытие от OBS / Discord: ВКЛ (нажмите, чтобы показать)", "Hide from OBS / Discord: ON (click to disable)")
                                } else {
                                    lang.t("Скрыть оверлеи от OBS / Discord (сейчас видны)", "Hide overlays from OBS / Discord (currently visible)")
                                });
                            if obs_resp.clicked() {
                                toggle_obs = true;
                            }

                            // 3. Only when DBD is active toggle pill / quiet ghost flag
                            let dbd_only_lbl = if compact || palette.quiet {
                                "DBD"
                            } else {
                                lang.t("Только DBD", "DBD Only")
                            };
                            let dbd_only_tone = if cur_dbd_only {
                                if palette.quiet {
                                    SidebarBtnTone::ActiveOk
                                } else {
                                    SidebarBtnTone::ActiveAccent
                                }
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let dbd_resp = draw_flag_btn(ui, dbd_only_lbl, dbd_only_tone, false)
                                .on_hover_text(if cur_dbd_only {
                                    if show_rec {
                                        lang.t("Показывать оверлеи только в DBD: ВКЛ (рекомендуется для игры)", "Show overlays only while DBD is focused: ON (recommended for gameplay)")
                                    } else {
                                        lang.t("Показывать оверлеи только в DBD: ВКЛ", "Show overlays only while DBD is focused: ON")
                                    }
                                } else if show_rec {
                                    lang.t("Показывать оверлеи только в DBD: ВЫКЛ · рекомендуем включить, чтобы оверлеи скрывались вне игры автоматически", "Show overlays only while DBD is focused: OFF · recommended ON to auto-hide overlays outside DBD")
                                } else {
                                    lang.t("Показывать оверлеи только в DBD: ВЫКЛ (нажмите, чтобы скрывать оверлеи вне игры)", "Show overlays only while DBD is focused: OFF (click to hide overlays outside DBD)")
                                });
                            if dbd_resp.clicked() {
                                toggle_dbd_only = true;
                            }

                            // In Quiet Graphite, separate quiet ghost state flags (DBD/OBS/RU) from HUD tools (Editor/Move/Reset)
                            if palette.quiet {
                                let (sep_r, _) = ui.allocate_exact_size(Vec2::new(7.0, 26.0), egui::Sense::hover());
                                if ui.is_rect_visible(sep_r) {
                                    let cx = sep_r.center().x;
                                    ui.painter().line_segment(
                                        [egui::pos2(cx, sep_r.top() + 5.0), egui::pos2(cx, sep_r.bottom() - 5.0)],
                                        Stroke::new(1.0_f32, palette.border),
                                    );
                                }
                            }

                            // 4. Reset Overlay Positions companion button right next to Move HUD / Позиции
                            let reset_lbl = show_reset_label.then(|| lang.t("Сброс", "Reset"));
                            let reset_tip = if custom_pos_count > 0 {
                                if lang.is_en() {
                                    format!("Reset overlay positions ({custom_pos_count} moved manually)")
                                } else {
                                    format!("Сброс позиций оверлеев (смещено вручную: {custom_pos_count})")
                                }
                            } else if has_undo_pos {
                                lang.t(
                                    "Позиции по умолчанию · можно вернуть предыдущую раскладку",
                                    "Positions at default · previous layout available to restore",
                                )
                                .to_owned()
                            } else {
                                lang.t(
                                    "Сброс позиций оверлеев (все по умолчанию)",
                                    "Reset overlay positions (all at default)",
                                )
                                .to_owned()
                            };
                            let reset_resp = topbar_reset_button(
                                ui,
                                reset_lbl,
                                self.topbar_tools.reset_pos_open,
                                custom_pos_count > 0 || has_undo_pos,
                                26.0,
                            )
                            .on_hover_text(reset_tip);
                            reset_btn_rect = Some(reset_resp.rect);
                            if reset_resp.clicked() {
                                toggle_reset_menu = true;
                            }

                            // 5. Move active overlays toggle pill
                            let edit_lbl = if compact {
                                lang.t("Позиции", "Move")
                            } else {
                                lang.t("Позиции", "Move HUD")
                            };
                            let edit_tone = if cur_edit {
                                SidebarBtnTone::ActiveWarn
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let edit_tip = format!(
                                "{}{}",
                                lang.t(
                                    "Разблокировать активные оверлеи поверх игры — перетаскивание с автовыравниванием (Alt — без привязки)",
                                    "Unlock active overlays over DBD — drag with smart alignment guides (hold Alt to disable snap)",
                                ),
                                edit_hk
                                    .as_deref()
                                    .map(|k| format!(" ({k})"))
                                    .unwrap_or_default(),
                            );
                            let edit_resp = topbar_pill_button(ui, edit_lbl, edit_tone, 26.0, false)
                                .on_hover_text(edit_tip);
                            if edit_resp.clicked() {
                                toggle_edit = true;
                            }

                            // 6. Visual HUD Editor (Редактор HUD) toggle pill
                            let studio_lbl = if compact {
                                lang.t("Редактор", "Editor")
                            } else {
                                lang.t("Редактор HUD", "HUD Editor")
                            };
                            let studio_tone = if cur_studio {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let studio_resp = topbar_pill_button(ui, studio_lbl, studio_tone, 26.0, false)
                                .on_hover_text(lang.t(
                                    "Показать все оверлеи сразу — ЛКМ двигает с автовыравниванием (Alt — без привязки), ПКМ включает/выключает",
                                    "Preview all overlays at once — LMB drags with smart guides (hold Alt for free move), RMB toggles ON/OFF",
                                ));
                            if studio_resp.clicked() {
                                toggle_studio = true;
                            }

                            tutorial_anchors.top_utilities = Some(
                                lang_resp
                                    .rect
                                    .union(obs_resp.rect)
                                    .union(dbd_resp.rect)
                                    .union(reset_resp.rect)
                                    .union(edit_resp.rect)
                                    .union(studio_resp.rect),
                            );

                            // 7. Adaptive Feature Search box centered in the exact remaining span
                            let rem_w = ui.available_width();
                            if rem_w >= 68.0 {
                                let search_w = (rem_w - 8.0).clamp(64.0, 240.0);
                                let side_pad = ((rem_w - search_w) * 0.5).max(4.0);
                                ui.add_space(side_pad);
                                let box_rect = self.draw_topbar_feature_search_box(ui, palette, lang, search_w);
                                search_box_rect = Some(box_rect);
                            }
                        });
                        if toggle_reset_menu {
                            surrender_topbar_search_focus(ctx);
                            if self.topbar_tools.reset_pos_open {
                                self.topbar_tools.reset_pos_open = false;
                                self.topbar_tools.pending_reset_confirm = None;
                            } else {
                                self.topbar_tools.open_reset_positions();
                            }
                            ctx.request_repaint();
                        }
                        if toggle_lang || toggle_obs || toggle_dbd_only || toggle_edit || toggle_studio {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            if toggle_lang {
                                self.toggle_ui_lang(ctx);
                            }
                            if toggle_obs {
                                self.toggle_obs_hide(ctx);
                            }
                            if toggle_dbd_only {
                                self.toggle_dbd_only(ctx);
                            }
                            if toggle_edit {
                                self.toggle_move_hud(ctx);
                            }
                            if toggle_studio {
                                self.toggle_hud_editor(ctx);
                            }
                        }
                    },
                );
            });
        {
            let tr = topbar_resp.response.rect;
            ctx.layer_painter(topbar_resp.response.layer_id).line_segment(
                [egui::Pos2::new(tr.left(), tr.bottom() - 0.5), egui::Pos2::new(tr.right(), tr.bottom() - 0.5)],
                Stroke::new(1.0_f32, palette.divider),
            );
        }
        let topbar_resp_rect = topbar_resp.response.rect;

        // Contextual HUD Editor / Positions bar (shown while either drag mode is active)
        let (layout_studio_active, edit_mode_active, any_custom_pos, banner_has_undo, banner_has_move_undo) = {
            let s = self.shared.read_or_recover();
            (
                s.layout_studio_mode,
                s.cfg.edit_mode,
                s.cfg.custom_overlay_position_count() > 0,
                s.has_reset_undo_for(s.cfg.active_profile),
                s.has_hud_move_undo(),
            )
        };
        let mut banner_req_reset = false;
        let mut banner_confirm_reset = false;
        let mut banner_cancel_reset = false;
        let mut banner_restore_undo = false;
        let mut banner_undo_move = false;
        let banner_confirming = !self.topbar_tools.reset_pos_open
            && self.topbar_tools.pending_reset_confirm == Some(PendingPositionReset::All);
        let banner_wide = ctx.screen_rect().width() >= 980.0;
        if layout_studio_active {
            let (fill, stroke) = if banner_confirming {
                (Color32::from_rgb(46, 28, 18), Color32::from_rgb(168, 92, 46))
            } else {
                (palette.success_bg, palette.success_border)
            };
            egui::TopBottomPanel::top("layout_studio_banner")
                .resizable(false)
                .exact_height(34.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, stroke))
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        if banner_confirming {
                            status_dot(ui, palette.status_warn);
                            let warn = if banner_wide {
                                lang.t(
                                    "Сбросить позиции всех оверлеев? Предыдущую раскладку можно вернуть в 1 клик.",
                                    "Reset all overlay positions? You can restore the previous layout in 1 click.",
                                )
                            } else {
                                lang.t(
                                    "Сбросить позиции всех оверлеев к стандартным?",
                                    "Reset all overlay positions to default?",
                                )
                            };
                            ui.label(text_medium(warn, 12.0, palette.status_warn));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if topbar_pill_button(ui, lang.t("Отмена", "Cancel"), SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                    banner_cancel_reset = true;
                                }
                                if danger_button(ui, lang.t("Подтвердить", "Confirm"), Vec2::new(0.0, 22.0)).clicked() {
                                    banner_confirm_reset = true;
                                }
                            });
                        } else {
                            status_dot(ui, palette.status_ok);
                            let studio_hint = if banner_wide {
                                lang.t(
                                    "Редактор HUD · ЛКМ — двигать · Alt — без привязки · ПКМ — вкл/выкл · Ctrl+Z — отмена",
                                    "HUD Editor · LMB drag · Alt free move · RMB toggle · Ctrl+Z undo",
                                )
                            } else {
                                lang.t(
                                    "Редактор HUD · ЛКМ · Alt — без привязки · ПКМ · Ctrl+Z",
                                    "HUD Editor · LMB · Alt free · RMB · Ctrl+Z",
                                )
                            };
                            ui.label(text_medium(studio_hint, 12.0, palette.success_text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if topbar_pill_button(ui, lang.t("Готово", "Done"), SidebarBtnTone::ActiveOk, 22.0, false).clicked() {
                                    let mut s = self.shared.write_or_recover();
                                    s.layout_studio_mode = false;
                                    s.overlays_dirty = true;
                                }
                                if banner_has_undo && !any_custom_pos {
                                    if topbar_pill_button(
                                        ui,
                                        lang.t("↩ Вернуть раскладку", "↩ Restore Layout"),
                                        SidebarBtnTone::ActiveAccent,
                                        22.0,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        banner_restore_undo = true;
                                    }
                                } else {
                                    let reset_lbl = lang.t("По умолчанию", "Reset Positions");
                                    ui.add_enabled_ui(any_custom_pos, |ui| {
                                        if topbar_pill_button(ui, reset_lbl, SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                            banner_req_reset = true;
                                        }
                                    });
                                    if banner_has_undo {
                                        if topbar_pill_button(
                                            ui,
                                            lang.t("↩ Вернуть", "↩ Undo"),
                                            SidebarBtnTone::ActiveAccent,
                                            22.0,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            banner_restore_undo = true;
                                        }
                                    }
                                }
                                if banner_has_move_undo && !banner_has_undo {
                                    if topbar_pill_button(ui, "↩ Ctrl+Z", SidebarBtnTone::ActiveAccent, 22.0, false)
                                        .on_hover_text(lang.t(
                                            "Отменить последнее перемещение виджета (Ctrl+Z)",
                                            "Undo last widget move (Ctrl+Z)",
                                        ))
                                        .clicked()
                                    {
                                        banner_undo_move = true;
                                    }
                                }
                            });
                        }
                    });
                });
        } else if edit_mode_active {
            let (fill, stroke) = if banner_confirming {
                (Color32::from_rgb(46, 28, 18), Color32::from_rgb(168, 92, 46))
            } else {
                (Color32::from_rgb(38, 30, 16), Color32::from_rgb(112, 82, 28))
            };
            egui::TopBottomPanel::top("edit_mode_banner")
                .resizable(false)
                .exact_height(34.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, stroke))
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        if banner_confirming {
                            status_dot(ui, palette.status_warn);
                            let warn = if banner_wide {
                                lang.t(
                                    "Сбросить позиции всех оверлеев? Предыдущую раскладку можно вернуть в 1 клик.",
                                    "Reset all overlay positions? You can restore the previous layout in 1 click.",
                                )
                            } else {
                                lang.t(
                                    "Сбросить позиции всех оверлеев к стандартным?",
                                    "Reset all overlay positions to default?",
                                )
                            };
                            ui.label(text_medium(warn, 12.0, palette.status_warn));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if topbar_pill_button(ui, lang.t("Отмена", "Cancel"), SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                    banner_cancel_reset = true;
                                }
                                if danger_button(ui, lang.t("Подтвердить", "Confirm"), Vec2::new(0.0, 22.0)).clicked() {
                                    banner_confirm_reset = true;
                                }
                            });
                        } else {
                            status_dot(ui, palette.status_warn);
                            let move_hint = if banner_wide {
                                lang.t(
                                    "Позиции · двигайте активные оверлеи · Alt — без привязки · Ctrl+Z — отмена",
                                    "Move HUD · drag active overlays · Hold Alt for free move · Ctrl+Z undo",
                                )
                            } else {
                                lang.t(
                                    "Позиции · двигайте оверлеи · Alt — без привязки · Ctrl+Z",
                                    "Move HUD · drag · Alt free · Ctrl+Z",
                                )
                            };
                            ui.label(text_medium(move_hint, 12.0, palette.status_warn));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if topbar_pill_button(ui, lang.t("Готово", "Done"), SidebarBtnTone::ActiveWarn, 22.0, false).clicked() {
                                    let mut s = self.shared.write_or_recover();
                                    s.cfg.edit_mode = false;
                                    s.overlays_dirty = true;
                                    topbar_changed = true;
                                }
                                if banner_has_undo && !any_custom_pos {
                                    if topbar_pill_button(
                                        ui,
                                        lang.t("↩ Вернуть раскладку", "↩ Restore Layout"),
                                        SidebarBtnTone::ActiveAccent,
                                        22.0,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        banner_restore_undo = true;
                                    }
                                } else {
                                    let reset_lbl = lang.t("По умолчанию", "Reset Positions");
                                    ui.add_enabled_ui(any_custom_pos, |ui| {
                                        if topbar_pill_button(ui, reset_lbl, SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                            banner_req_reset = true;
                                        }
                                    });
                                    if banner_has_undo {
                                        if topbar_pill_button(
                                            ui,
                                            lang.t("↩ Вернуть", "↩ Undo"),
                                            SidebarBtnTone::ActiveAccent,
                                            22.0,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            banner_restore_undo = true;
                                        }
                                    }
                                }
                                if banner_has_move_undo && !banner_has_undo {
                                    if topbar_pill_button(ui, "↩ Ctrl+Z", SidebarBtnTone::ActiveAccent, 22.0, false)
                                        .on_hover_text(lang.t(
                                            "Отменить последнее перемещение виджета (Ctrl+Z)",
                                            "Undo last widget move (Ctrl+Z)",
                                        ))
                                        .clicked()
                                    {
                                        banner_undo_move = true;
                                    }
                                }
                            });
                        }
                    });
                });
        }
        if banner_confirm_reset {
            self.confirm_position_reset(ctx, lang);
        } else if banner_cancel_reset {
            self.cancel_position_reset();
            ctx.request_repaint();
        } else if banner_undo_move {
            if let Some(kind) = self
                .shared
                .write_or_recover()
                .undo_last_position_action()
            {
                let msg = match kind {
                    super::runtime::PositionUndoKind::Move => {
                        lang.t("Перемещение отменено", "Widget move undone")
                    }
                    super::runtime::PositionUndoKind::Reset => {
                        lang.t("Предыдущая раскладка возвращена", "Previous layout restored")
                    }
                };
                self.topbar_tools.note_reset_feedback(msg.to_owned());
                ctx.request_repaint();
            }
        } else if banner_restore_undo {
            self.restore_previous_overlay_positions(ctx, lang);
        } else if banner_req_reset {
            self.request_position_reset(PendingPositionReset::All, lang);
            ctx.request_repaint();
        }
        if topbar_changed {
            self.mark_dirty();
        }

        if let Some(entry) = search_activate {
            self.execute_feature_target(ctx, entry.target, palette.glass);
        }

        // Clean Breathable Left Navigation Rail
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(214.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                // Pinned bottom compact live DBD telemetry card (replaces old crammed sidebar footer!)
                egui::TopBottomPanel::bottom("sidebar_status_footer")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        let (dbd_on, dbd_fg, dxgi, overlay_err, save_err) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.dbd_running,
                                s.dbd_foreground,
                                s.using_dxgi,
                                s.overlay_error.clone(),
                                s.config_save_error.clone(),
                            )
                        };
                        let diag_snap = self.ensure_diagnostics_report(ctx, Duration::from_secs(10), false);
                        let diag_issues = diag_snap.issue_count();
                        let diag_is_err = diag_snap.overall == crate::diagnostics::DiagSeverity::Error;
                        let mut open_diag_from_footer = false;
                        ui.add_space(6.0);
                        let mut glass_slot = None;
                        let card = egui::Frame::new()
                            .fill(palette.card)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                if palette.glass {
                                    glass_slot = Some(ui.painter().add(egui::Shape::Noop));
                                }
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let dot_col = if dbd_fg {
                                        palette.status_ok
                                    } else if dbd_on {
                                        palette.status_warn
                                    } else {
                                        palette.status_idle
                                    };
                                    status_dot(ui, dot_col);
                                    let lbl = if dbd_fg {
                                        lang.t("DBD в фокусе", "DBD Focused")
                                    } else if dbd_on {
                                        lang.t("DBD запущен", "DBD Running")
                                    } else {
                                        lang.t("Ожидание DBD", "Waiting DBD")
                                    };
                                    let backend = if dxgi { "DXGI" } else { "GDI" };
                                    ui.label(text_medium(lbl, 12.0, palette.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(backend).monospace().size(10.0).color(if dxgi { palette.status_ok } else { palette.muted }));
                                    });
                                });
                                if let Some(error) = overlay_err {
                                    ui.add_space(4.0);
                                    let msg = crate::i18n::localize_status(&error, lang);
                                    ui.label(RichText::new(msg).size(10.5).color(palette.status_warn));
                                }
                                if let Some(error) = save_err {
                                    ui.add_space(4.0);
                                    let prefix = lang.t("Настройки не сохранены", "Settings not saved");
                                    ui.label(RichText::new(format!("{prefix}: {error}")).size(10.5).color(palette.status_warn));
                                }
                                if diag_issues > 0 {
                                    ui.add_space(4.0);
                                    let link_col = if diag_is_err {
                                        palette.danger_text
                                    } else {
                                        palette.status_warn
                                    };
                                    let link_txt = if lang.is_en() {
                                        format!("Diagnostics ({diag_issues}) →")
                                    } else {
                                        format!("Диагностика ({diag_issues}) →")
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(text_medium(link_txt, 11.0, link_col))
                                                .frame(false),
                                        )
                                        .clicked()
                                    {
                                        open_diag_from_footer = true;
                                    }
                                }
                            });
                        if open_diag_from_footer {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            self.open_diagnostics_page(ctx, palette.glass);
                        }
                        if let Some(slot) = glass_slot {
                            if ui.is_rect_visible(card.response.rect) {
                                ui.painter().set(slot, crate::ui_kit::glass_surface(ui, card.response.rect, f32::from(R_CONTAINER)));
                            }
                        }
                        tutorial_anchors.sidebar_status = Some(card.response.rect);
                    });

                // Live status dots per module so users immediately see which overlays/tools are ON
                let bw_running = self.bw_ctrl.lock().is_ok_and(|c| c.is_running());
                let (active_profile, timer_on, map_on, ds_on, tp_on, swf_on, streak_on, pablo_on) = {
                    let s = self.shared.read_or_recover();
                    (
                        s.cfg.active_profile,
                        s.cfg.timer.enabled,
                        s.cfg.map.enabled,
                        s.cfg.ds.enabled,
                        s.cfg.tp_enabled,
                        s.swf.is_connected(),
                        s.cfg.streak.enabled || s.cfg.crosshair.enabled,
                        s.cfg.chase_timer.enabled || s.cfg.pablo_hex_tracker,
                    )
                };

                // Clean grouped icon + label navigation (works identically in Google UI & Liquid Glass!)
                let rec_label = lang.t("Рекомендуется", "Recommended");
                let nav_scroll = egui::ScrollArea::vertical()
                    .id_salt("sidebar_nav_scroll")
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let nav_items: Vec<SidebarNavItem<'_, Tab>> = NAV_TABS
                            .iter()
                            .map(|&(section, tab, label_ru, label_en, icon)| {
                                let live = match tab {
                                    Tab::Bloodweb => bw_running,
                                    Tab::Timer1v1 => timer_on,
                                    Tab::Map => map_on,
                                    Tab::Ds => ds_on,
                                    Tab::TeammatePerks => tp_on,
                                    Tab::Swf => swf_on,
                                    Tab::StreakCrosshair => streak_on,
                                    Tab::Pablo => pablo_on,
                                    Tab::Settings => false,
                                };
                                SidebarNavItem {
                                    section_header: section.map(|(ru, en)| lang.t(ru, en)),
                                    id: tab,
                                    live_dot: live,
                                    label: lang.t(label_ru, label_en),
                                    recommended_label: show_rec
                                        .then_some(active_profile)
                                        .flatten()
                                        .filter(|&profile| tab.is_recommended_for_profile(profile))
                                        .map(|_| rec_label),
                                    icon,
                                }
                            })
                            .collect();
                        let nav_resp = ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if let Some(next_tab) = sidebar_nav_grouped(ui, self.tab, &nav_items) {
                                self.topbar_tools.close_popovers();
                                surrender_topbar_search_focus(ctx);
                                self.select_tab(ctx, next_tab, palette.glass);
                            }
                        });
                        nav_resp.response.rect
                    });
                let clipped_nav = nav_scroll.inner.intersect(nav_scroll.inner_rect);
                if clipped_nav.is_positive() {
                    tutorial_anchors.sidebar_nav = Some(clipped_nav);
                }
            });

        // Main Content Canvas
        let central_resp = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                if palette.glass {
                    if let Some(started) = ctx.data(|data| data.get_temp::<Instant>(egui::Id::new("glass-page-transition"))) {
                        let fade = (started.elapsed().as_secs_f32() / 0.18).min(1.0);
                        if fade < 1.0 {
                            ui.multiply_opacity(0.82 + fade * 0.18);
                            ctx.request_repaint();
                        }
                    }
                }
                let central_inner_h = ui.available_height();
                egui::ScrollArea::vertical()
                    .id_salt(self.tab as u8)
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| match self.tab {
                        Tab::Bloodweb => self.ui_bloodweb(ctx, ui, central_inner_h),
                        Tab::Timer1v1 => self.ui_timer(ui),
                        Tab::Map => self.ui_map(ctx, ui),
                        Tab::Ds => self.ui_ds(ui),
                        Tab::TeammatePerks => self.ui_teammate_perks(ui),
                        Tab::Swf => self.ui_swf(ctx, ui),
                        Tab::StreakCrosshair => self.ui_streak_crosshair(ui),
                        Tab::Pablo => self.ui_pablo(ui),
                        Tab::Settings => self.ui_settings(ui),
                    });
            });
        tutorial_anchors.central_canvas = Some(central_resp.response.rect);
        if !modal_active {
            if self.topbar_tools.search_open {
                let fallback_anchor = egui::Rect::from_center_size(
                    topbar_resp_rect.center(),
                    Vec2::new(220.0, 26.0),
                );
                let anchor = search_box_rect.unwrap_or(fallback_anchor);
                if let Some(entry) = self.ui_feature_search_popup(ctx, palette, lang, anchor, search_kb_nav) {
                    self.execute_feature_target(ctx, entry.target, palette.glass);
                }
            }
            if self.topbar_tools.reset_pos_open {
                if let Some(anchor) = reset_btn_rect {
                    self.ui_reset_positions_popover(ctx, palette, lang, anchor);
                }
            }
        }
        self.topbar_tools.search_just_opened = false;
        self.topbar_tools.reset_pos_just_opened = false;
        if !self.ui_tutorial_overlay(ctx, palette, lang, &tutorial_anchors) {
            self.ui_update_prompt_modal(ctx, palette, lang);
        }
        self.sync_ui_search_open_flag();
        // Re-check post-interaction state (clicks on switches, sliders, or profile reset buttons
        // set `dirty_cfg` / `confirm_profile_reset` during this frame AFTER the top-of-frame check).
        if self.dirty_cfg {
            ctx.request_repaint_after(Duration::from_millis(460));
        } else if self.confirm_profile_reset.is_some() || self.topbar_tools.has_active_feedback() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn select_tab(&mut self, ctx: &egui::Context, tab: Tab, glass: bool) {
        if self.tab == tab {
            return;
        }
        self.topbar_tools.pending_reset_confirm = None;
        if self.editing_hotkey.take().is_some() {
            self.hotkey_just_opened = false;
        }
        if self.shared.read_or_recover().hotkey_editing {
            self.shared.write_or_recover().hotkey_editing = false;
        }
        self.tab = tab;
        {
            let mut s = self.shared.write_or_recover();
            let key = tab.as_key();
            if s.cfg.last_tab != key {
                s.cfg.last_tab = key.to_owned();
                self.dirty_cfg = true;
                self.save_err_retries = 0;
            }
        }
        if tab == Tab::Bloodweb {
            let (role, ch) = {
                let s = self.shared.read_or_recover();
                (s.cfg.bw_role.clone(), s.cfg.bw_character.clone())
            };
            self.bw_catalog.prewarm_features(role, ch);
        }
        ctx.data_mut(|data| {
            data.remove::<&'static str>(egui::Id::new("glass-section-request"));
            if glass {
                data.insert_temp(egui::Id::new("glass-page-transition"), Instant::now());
                data.remove::<&'static str>(egui::Id::new("glass-section-selected"));
            }
        });
    }
}
