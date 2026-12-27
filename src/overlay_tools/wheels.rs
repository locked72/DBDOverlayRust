use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineJoin, LinearGradient, Mask, Paint,
    Path as SkiaPath, PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::config::{is_individual_killer, Config};
use crate::overlay::{draw_text, fonts, stroke_round_rect, TextAlign};
use crate::small_overlays::POPULAR_CHARACTERS;

use super::config::{KillerWheelMode, WheelKind, DEFAULT_1V1_WHEEL_KILLERS};
use super::{
    cached_character_portrait, circle_path, clean_character_display, compact_character_label,
    draw_neon_text, draw_portrait_with_shadow, fill_linear_round_rect,
};

const SPIN_DURATION_SECS: f32 = 3.4;

/// Returns all 45 individual Killers from the master roster.
pub fn all_killer_roster() -> Vec<&'static str> {
    POPULAR_CHARACTERS
        .iter()
        .copied()
        .filter(|name| is_individual_killer(name))
        .collect()
}

/// Returns all 55 individual Survivors from the master roster.
pub fn all_survivor_roster() -> Vec<&'static str> {
    POPULAR_CHARACTERS
        .iter()
        .copied()
        .filter(|name| name.starts_with("Surv: "))
        .collect()
}

/// Computes the currently eligible Spin Wheel pool honoring mode (Full 45 vs 1v1 12-Killer preset),
/// manual exclusions, no-repeats rolled history, and optional shared All-Killers Streak pool.
pub fn compute_eligible_pool(cfg: &Config, kind: WheelKind) -> Vec<String> {
    let sw = &cfg.ot_suite.spin_wheel;
    match kind {
        WheelKind::Killer => {
            let is_full = sw.killer_mode == KillerWheelMode::FullRoster;
            let base: Vec<String> = match sw.killer_mode {
                KillerWheelMode::FullRoster => {
                    all_killer_roster().into_iter().map(str::to_owned).collect()
                }
                KillerWheelMode::OneVOnePreset => {
                    if sw.killer_1v1_preset.is_empty() {
                        DEFAULT_1V1_WHEEL_KILLERS
                            .iter()
                            .map(|s| (*s).to_owned())
                            .collect()
                    } else {
                        sw.killer_1v1_preset.clone()
                    }
                }
            };
            base.into_iter()
                // In 1v1 Preset mode, `killer_1v1_preset` itself IS the explicit roster selection.
                .filter(|k| !is_full || !sw.killer_excluded.iter().any(|ex| ex == k))
                .filter(|k| !sw.killer_no_repeats || !sw.killer_rolled.iter().any(|r| r == k))
                .filter(|k| {
                    !sw.killer_share_all_killers_pool
                        || !cfg.all_killers_completed.iter().any(|done| done == k)
                })
                .collect()
        }
        WheelKind::Survivor => all_survivor_roster()
            .into_iter()
            .map(str::to_owned)
            .filter(|s| !sw.survivor_excluded.iter().any(|ex| ex == s))
            .filter(|s| !sw.survivor_no_repeats || !sw.survivor_rolled.iter().any(|r| r == s))
            .collect(),
    }
}

/// Returns the wedge index currently sitting beneath the 12 o'clock (`-FRAC_PI_2`) pointer.
pub fn winner_index_at_angle(count: usize, angle_rad: f32) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let slice = std::f32::consts::TAU / count as f32;
    let rel = (-std::f32::consts::FRAC_PI_2 - angle_rad).rem_euclid(std::f32::consts::TAU);
    Some(((rel / slice).floor() as usize) % count)
}

#[derive(Debug, Clone)]
struct ActiveSpin {
    kind: WheelKind,
    pool: Vec<String>,
    winner_name: String,
    start_angle: f32,
    end_angle: f32,
    started_at: Instant,
    duration: Duration,
    committed: bool,
}

impl ActiveSpin {
    fn progress(&self, now: Instant) -> f32 {
        let dur = self.duration.as_secs_f32().max(0.05);
        (now.saturating_duration_since(self.started_at).as_secs_f32() / dur).clamp(0.0, 1.0)
    }

    fn eased_angle(&self, now: Instant) -> f32 {
        let t = self.progress(now);
        // Smooth quartic ease-out for thrilling slow-down across the last 2 wedges
        let ease = 1.0 - (1.0 - t).powi(4);
        self.start_angle + (self.end_angle - self.start_angle) * ease
    }
}

/// Live animation & landing state for the Killer / Survivor Spin Wheel.
#[derive(Debug, Default, Clone)]
pub struct SpinWheelRuntime {
    angle_rad: f32,
    active_spin: Option<ActiveSpin>,
    pub last_winner: Option<(WheelKind, String)>,
    spin_seq: u64,
}

impl SpinWheelRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_spinning(&self, now: Instant) -> bool {
        self.active_spin
            .as_ref()
            .is_some_and(|s| s.progress(now) < 1.0)
    }

    /// Pure read-only check so the 60 Hz engine loop avoids taking a write lock when idle.
    pub fn has_uncommitted_finish(&self, now: Instant) -> bool {
        self.active_spin
            .as_ref()
            .is_some_and(|s| !s.committed && s.progress(now) >= 1.0)
    }

    /// Clears the frozen spin snapshot (called when switching wheel kind, mode, or editing pool/resets).
    pub fn clear_active_spin(&mut self) {
        self.active_spin = None;
    }

    /// Centered resting angle so the 12 o'clock pointer sits squarely on wedge 0 instead of a spoke seam.
    fn idle_centered_angle(count: usize) -> f32 {
        if count == 0 {
            0.0
        } else {
            let slice = std::f32::consts::TAU / count as f32;
            (-std::f32::consts::FRAC_PI_2 - slice * 0.5).rem_euclid(std::f32::consts::TAU)
        }
    }

    #[cfg(test)]
    pub fn current_angle(&self, now: Instant) -> f32 {
        self.active_spin
            .as_ref()
            .map_or(self.angle_rad, |s| s.eased_angle(now))
    }

    pub(crate) fn display_angle(&self, kind: WheelKind, count: usize, now: Instant) -> f32 {
        if let Some(spin) = self.active_spin.as_ref().filter(|s| s.kind == kind) {
            spin.eased_angle(now)
        } else {
            Self::idle_centered_angle(count)
        }
    }

    /// Starts an animated ease-out spin using system entropy + monotonic sequence.
    pub fn trigger_spin(
        &mut self,
        kind: WheelKind,
        pool: &[String],
        now: Instant,
    ) -> Option<String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        self.spin_seq = self.spin_seq.wrapping_add(1);
        let seed = nanos ^ self.spin_seq.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        self.trigger_spin_seeded(kind, pool, seed, now)
    }

    /// Starts an animated ease-out spin using an explicit deterministic `seed` (ideal for tests).
    pub fn trigger_spin_seeded(
        &mut self,
        kind: WheelKind,
        pool: &[String],
        seed: u64,
        now: Instant,
    ) -> Option<String> {
        if pool.is_empty() {
            return None;
        }
        // SplitMix64 mixing for clean uniform distribution across any pool size
        let mix = |mut x: u64| -> u64 {
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };
        let r0 = mix(seed);
        let r1 = mix(r0);
        let r2 = mix(r1);

        let n = pool.len();
        let winner_idx = (r0 as usize) % n;
        let winner_name = pool[winner_idx].clone();

        let cur = self.display_angle(kind, n, now);
        let slice = std::f32::consts::TAU / n as f32;
        // Safe interior landing offset within ±22% of wedge width so pointer never sits on a seam
        let jitter_unit = ((r1 % 1001) as f32 / 1000.0) * 2.0 - 1.0;
        let jitter = jitter_unit * slice * 0.22;
        let target_mod = (-std::f32::consts::FRAC_PI_2
            - (winner_idx as f32 + 0.5) * slice
            + jitter)
            .rem_euclid(std::f32::consts::TAU);
        let cur_mod = cur.rem_euclid(std::f32::consts::TAU);
        let delta_mod = (target_mod - cur_mod).rem_euclid(std::f32::consts::TAU);
        let full_turns = 5 + (r2 % 3) as i32; // 5..=7 exciting full rotations
        let end_angle = cur + full_turns as f32 * std::f32::consts::TAU + delta_mod;

        self.active_spin = Some(ActiveSpin {
            kind,
            pool: pool.to_vec(),
            winner_name: winner_name.clone(),
            start_angle: cur,
            end_angle,
            started_at: now,
            duration: Duration::from_secs_f32(SPIN_DURATION_SECS),
            committed: false,
        });
        Some(winner_name)
    }

    /// Commits a finished spin exactly once, returning `(kind, winner_name)` so caller can record history.
    pub fn tick_finish(&mut self, now: Instant) -> Option<(WheelKind, String)> {
        let spin = self.active_spin.as_mut()?;
        if spin.committed || spin.progress(now) < 1.0 {
            return None;
        }
        spin.committed = true;
        self.angle_rad = spin.end_angle.rem_euclid(std::f32::consts::TAU);
        let out = (spin.kind, spin.winner_name.clone());
        self.last_winner = Some(out.clone());
        Some(out)
    }

    /// Pool to draw on the wheel: freezes the active/landed spin's pool for the matching `WheelKind`
    /// so wedges never jump mid-spin AND the wheel remains resting squarely on the winner after
    /// `no_repeats` removes it from `live_pool` (until the next spin, mode switch, or pool edit).
    pub fn display_pool<'a>(
        &'a self,
        kind: WheelKind,
        live_pool: &'a [String],
        _now: Instant,
    ) -> &'a [String] {
        if let Some(spin) = self.active_spin.as_ref() {
            if spin.kind == kind && !spin.pool.is_empty() {
                return &spin.pool;
            }
        }
        live_pool
    }

    pub fn render_signature(&self, cfg: &Config, now: Instant) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let sw = &cfg.ot_suite.spin_wheel;
        sw.active_kind.hash(&mut h);
        sw.killer_mode.hash(&mut h);
        sw.pos.scale.hash(&mut h);
        cfg.ui_lang.hash(&mut h);
        cfg.accent_index.hash(&mut h);
        let live_pool = compute_eligible_pool(cfg, sw.active_kind);
        live_pool.len().hash(&mut h);
        let shown = self.display_pool(sw.active_kind, &live_pool, now);
        shown.hash(&mut h);
        self.last_winner.hash(&mut h);
        let angle_bucket =
            (self.display_angle(sw.active_kind, shown.len(), now) * 400.0).round() as i64;
        angle_bucket.hash(&mut h);
        self.is_spinning(now).hash(&mut h);
        h.finish()
    }
}

fn wedge_path(cx: f32, cy: f32, r_inner: f32, r_outer: f32, a0: f32, a1: f32) -> Option<SkiaPath> {
    let sweep = a1 - a0;
    if r_outer <= r_inner || sweep.abs() < 0.001 {
        return None;
    }
    let steps = ((sweep.abs() * r_outer / 10.0).ceil() as usize).clamp(3, 28);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = a0 + sweep * (i as f32 / steps as f32);
        let px = cx + r_outer * a.cos();
        let py = cy + r_outer * a.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    for i in (0..=steps).rev() {
        let a = a0 + sweep * (i as f32 / steps as f32);
        pb.line_to(cx + r_inner * a.cos(), cy + r_inner * a.sin());
    }
    pb.close();
    pb.finish()
}

const WEDGE_PALETTE: [[u8; 4]; 6] = [
    [34, 22, 54, 244],  // Deep Amethyst
    [22, 26, 46, 244],  // Midnight Indigo
    [46, 20, 44, 244],  // Velvet Plum
    [20, 32, 48, 244],  // Cobalt Slate
    [42, 22, 34, 244],  // Crimson Dusk
    [26, 24, 42, 244],  // Smoked Obsidian
];

/// Renders the animated Killer (45 / 1v1 12-preset) or Survivor (55) portrait Spin Wheel overlay.
pub fn render_spin_wheel(
    root: &Path,
    cfg: &Config,
    runtime: &SpinWheelRuntime,
    now: Instant,
    _preview: bool,
) -> Pixmap {
    let sw = &cfg.ot_suite.spin_wheel;
    let scale = (sw.pos.scale.clamp(50, 180) as f32 / 100.0).clamp(0.5, 1.8);
    let fb = fonts();
    let kind = sw.active_kind;
    let live_pool = compute_eligible_pool(cfg, kind);
    let pool = runtime.display_pool(kind, &live_pool, now);
    let spinning = runtime.is_spinning(now)
        && runtime.active_spin.as_ref().is_some_and(|s| s.kind == kind);
    let angle = runtime.display_angle(kind, pool.len(), now);

    let w_px = (430.0 * scale).ceil() as u32;
    let h_px = (496.0 * scale).ceil() as u32;
    let mut pm = Pixmap::new(w_px, h_px).unwrap();

    let cx = w_px as f32 * 0.5;
    let cy = 220.0 * scale;
    let outer_r = 196.0 * scale;
    let hub_r = 66.0 * scale;

    // 1. Soft dark halo behind wheel
    if let Some(sh) = circle_path(cx, cy + 4.0 * scale, outer_r + 10.0 * scale) {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba8(4, 3, 10, 165));
        pm.fill_path(&sh, &p, FillRule::Winding, Transform::identity(), None);
    }

    // 2. Outer metallic bezel ring
    if let Some(bezel) = circle_path(cx, cy, outer_r + 5.5 * scale) {
        let mut bp = Paint::default();
        bp.anti_alias = true;
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(cx - outer_r, cy - outer_r),
            Point::from_xy(cx + outer_r, cy + outer_r),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(251, 122, 184, 245)),
                GradientStop::new(0.5, Color::from_rgba8(192, 118, 249, 245)),
                GradientStop::new(1.0, Color::from_rgba8(95, 173, 255, 245)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            bp.shader = grad;
        } else {
            bp.set_color(Color::from_rgba8(192, 118, 249, 245));
        }
        pm.fill_path(&bezel, &bp, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(inner_bg) = circle_path(cx, cy, outer_r) {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba8(12, 10, 18, 250));
        pm.fill_path(&inner_bg, &p, FillRule::Winding, Transform::identity(), None);
    }

    let n = pool.len();
    let pointed_idx = winner_index_at_angle(n, angle);

    if n == 0 {
        // Graceful empty-pool disk
        draw_text(
            &mut pm,
            &fb.ui_bold,
            cfg.ui_lang.t("ПУЛ ПУСТ", "POOL EXHAUSTED"),
            cx - 120.0 * scale,
            cy - 12.0 * scale,
            240.0 * scale,
            18.0 * scale,
            [248, 126, 146, 255],
            TextAlign::Center,
            false,
        );
        draw_text(
            &mut pm,
            &fb.ui_bold,
            cfg.ui_lang.t("Сбросьте выпавших в меню", "Reset rolled pool in panel"),
            cx - 140.0 * scale,
            cy + 14.0 * scale,
            280.0 * scale,
            11.5 * scale,
            [176, 176, 192, 235],
            TextAlign::Center,
            false,
        );
    } else {
        let slice = std::f32::consts::TAU / n as f32;

        // 3. Draw wedges + character portraits
        for (i, ch) in pool.iter().enumerate() {
            let a0 = angle + i as f32 * slice;
            let a1 = a0 + slice;
            let mid = (a0 + a1) * 0.5;
            let is_pointed = pointed_idx == Some(i);

            if let Some(wp) = wedge_path(cx, cy, hub_r - 2.0 * scale, outer_r - 1.5 * scale, a0, a1) {
                let mut p = Paint::default();
                p.anti_alias = true;
                let col = if is_pointed {
                    [78, 36, 114, 250]
                } else {
                    WEDGE_PALETTE[i % WEDGE_PALETTE.len()]
                };
                p.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
                pm.fill_path(&wp, &p, FillRule::Winding, Transform::identity(), None);

                // Crisp divider line along spoke
                let mut sp = Paint::default();
                sp.anti_alias = true;
                sp.set_color(Color::from_rgba8(
                    if is_pointed { 248 } else { 112 },
                    if is_pointed { 164 } else { 98 },
                    if is_pointed { 255 } else { 148 },
                    if is_pointed { 220 } else { 96 },
                ));
                pm.stroke_path(
                    &wp,
                    &sp,
                    &Stroke {
                        width: (if is_pointed { 1.8 } else { 0.9 }) * scale,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );
            }

            // Place character portrait neatly along outer band of each wedge!
            // Compute chord width at portrait ring so 12, 45, and 55 slices never overlap!
            let port_r = if n <= 16 {
                outer_r * 0.72
            } else {
                outer_r * 0.83
            };
            let chord = 2.0 * port_r * (slice * 0.44).sin();
            let port_box = chord.clamp(16.0 * scale, 56.0 * scale);
            let px = cx + port_r * mid.cos();
            let py = cy + port_r * mid.sin();

            if let Some(port) = cached_character_portrait(root, ch) {
                if let Some(clip_c) = circle_path(px, py, port_box * 0.48) {
                    if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                        mask.fill_path(&clip_c, FillRule::Winding, true, Transform::identity());
                        let pw = port.width().max(1) as f32;
                        let ph = port.height().max(1) as f32;
                        let s = (port_box / pw).max(port_box / ph);
                        let ox = px - pw * s * 0.5;
                        let oy = py - ph * s * 0.42;
                        pm.draw_pixmap(
                            0,
                            0,
                            (*port).as_ref(),
                            &PixmapPaint {
                                opacity: if is_pointed { 1.0 } else { 0.90 },
                                quality: FilterQuality::Bilinear,
                                ..Default::default()
                            },
                            Transform::from_scale(s, s).post_translate(ox, oy),
                            Some(&mask),
                        );
                    }
                    // Circular badge outline around wedge portrait
                    let mut ring_p = Paint::default();
                    ring_p.anti_alias = true;
                    ring_p.set_color(Color::from_rgba8(
                        if is_pointed { 255 } else { 220 },
                        if is_pointed { 224 } else { 205 },
                        if is_pointed { 140 } else { 242 },
                        if is_pointed { 240 } else { 110 },
                    ));
                    pm.stroke_path(
                        &clip_c,
                        &ring_p,
                        &Stroke {
                            width: (if is_pointed { 1.6 } else { 0.85 }) * scale,
                            ..Default::default()
                        },
                        Transform::identity(),
                        None,
                    );
                }
            } else {
                // Fallback initial badge if portrait missing
                let disp = clean_character_display(ch, cfg.ui_lang);
                let init: String = disp.chars().take(2).collect();
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &init,
                    px - 14.0 * scale,
                    py - 6.0 * scale,
                    28.0 * scale,
                    (port_box * 0.36).clamp(8.0 * scale, 13.0 * scale),
                    [236, 232, 248, 220],
                    TextAlign::Center,
                    false,
                );
            }

            // Compact short name inside inner ring when slice count <= 16 (e.g. 1v1 12-Killer Preset!)
            if n <= 16 {
                let short = compact_character_label(ch, cfg.ui_lang);
                let lbl_r = outer_r * 0.47;
                let lx = cx + lbl_r * mid.cos();
                let ly = cy + lbl_r * mid.sin();
                let lw = 56.0 * scale;
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &short,
                    lx - lw * 0.5,
                    ly - 5.0 * scale,
                    lw,
                    9.2 * scale,
                    if is_pointed {
                        [255, 248, 210, 255]
                    } else {
                        [218, 214, 232, 215]
                    },
                    TextAlign::Center,
                    false,
                );
            }
        }

        // 4. Center Hub Medallion with LARGE live/landed character portrait!
        if let Some(hub_c) = circle_path(cx, cy, hub_r) {
            let mut hp = Paint::default();
            hp.anti_alias = true;
            if let Some(grad) = LinearGradient::new(
                Point::from_xy(cx, cy - hub_r),
                Point::from_xy(cx, cy + hub_r),
                vec![
                    GradientStop::new(0.0, Color::from_rgba8(28, 20, 44, 252)),
                    GradientStop::new(1.0, Color::from_rgba8(11, 9, 18, 255)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                hp.shader = grad;
            } else {
                hp.set_color(Color::from_rgba8(16, 13, 26, 252));
            }
            pm.fill_path(&hub_c, &hp, FillRule::Winding, Transform::identity(), None);

            let spotlight_char = pointed_idx
                .and_then(|i| pool.get(i))
                .cloned()
                .or_else(|| {
                    runtime
                        .last_winner
                        .as_ref()
                        .filter(|(k, _)| *k == kind)
                        .map(|(_, c)| c.clone())
                });

            if let Some(ref ch) = spotlight_char {
                if let Some(port) = cached_character_portrait(root, ch) {
                    if let Some(inner_clip) = circle_path(cx, cy, hub_r - 3.5 * scale) {
                        if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                            mask.fill_path(&inner_clip, FillRule::Winding, true, Transform::identity());
                            let pw = port.width().max(1) as f32;
                            let ph = port.height().max(1) as f32;
                            let target = (hub_r - 3.0 * scale) * 2.02;
                            let s = (target / pw).max(target / ph);
                            let ox = cx - pw * s * 0.5;
                            let oy = cy - ph * s * 0.44;
                            pm.draw_pixmap(
                                0,
                                0,
                                (*port).as_ref(),
                                &PixmapPaint {
                                    opacity: 0.96,
                                    quality: FilterQuality::Bilinear,
                                    ..Default::default()
                                },
                                Transform::from_scale(s, s).post_translate(ox, oy),
                                Some(&mask),
                            );
                        }
                    }
                }
            }

            // Hub glowing metallic border
            let mut hrim = Paint::default();
            hrim.anti_alias = true;
            hrim.set_color(Color::from_rgba8(224, 178, 255, 240));
            pm.stroke_path(
                &hub_c,
                &hrim,
                &Stroke {
                    width: (2.6 * scale).max(1.5),
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
    }

    // 5. Top 12 o'clock Pointer Needle
    {
        let tip_y = cy - outer_r + 16.0 * scale;
        let top_y = cy - outer_r - 12.0 * scale;
        let half_w = 13.0 * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - half_w, top_y);
        pb.line_to(cx + half_w, top_y);
        pb.line_to(cx, tip_y);
        pb.close();
        if let Some(needle) = pb.finish() {
            let mut np = Paint::default();
            np.anti_alias = true;
            np.set_color(Color::from_rgba8(255, 76, 132, 255));
            pm.fill_path(&needle, &np, FillRule::Winding, Transform::identity(), None);
            let mut sp = Paint::default();
            sp.anti_alias = true;
            sp.set_color(Color::from_rgba8(255, 244, 248, 245));
            pm.stroke_path(
                &needle,
                &sp,
                &Stroke {
                    width: (1.6 * scale).max(1.0),
                    line_join: LineJoin::Round,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
    }

    // 6. Bottom Winner / Live Ticker Banner Card
    let bx = 18.0 * scale;
    let by = cy + outer_r + 14.0 * scale;
    let bw = w_px as f32 - 36.0 * scale;
    let bh = 58.0 * scale;
    fill_linear_round_rect(&mut pm, bx, by, bw, bh, 11.0 * scale, [22, 16, 34, 244], [11, 10, 18, 250], true);
    stroke_round_rect(
        &mut pm,
        bx,
        by,
        bw,
        bh,
        11.0 * scale,
        1.25 * scale,
        if spinning {
            [192, 118, 249, 235]
        } else {
            [95, 173, 255, 210]
        },
    );

    let rem_n = live_pool.len();
    let mode_tag = match kind {
        WheelKind::Killer => match sw.killer_mode {
            KillerWheelMode::FullRoster => format!("KILLER WHEEL · {rem_n}/45"),
            KillerWheelMode::OneVOnePreset => format!("1V1 PRESET · {rem_n}"),
        },
        WheelKind::Survivor => format!("SURVIVOR WHEEL · {rem_n}/55"),
    };
    let status_prefix = if spinning {
        cfg.ui_lang.t("КРУТИТСЯ", "SPINNING")
    } else if runtime.last_winner.as_ref().is_some_and(|(k, _)| *k == kind) {
        cfg.ui_lang.t("ВЫПАЛ", "SELECTED")
    } else {
        cfg.ui_lang.t("ГОТОВ", "READY")
    };
    draw_text(
        &mut pm,
        &fb.ui_bold,
        &format!("{status_prefix}  ·  {mode_tag}"),
        bx + 54.0 * scale,
        by + 7.0 * scale,
        bw - 68.0 * scale,
        11.6 * scale,
        [188, 166, 244, 245],
        TextAlign::Center,
        false,
    );

    let headline = pointed_idx
        .and_then(|i| pool.get(i))
        .map(|raw| clean_character_display(raw, cfg.ui_lang))
        .or_else(|| {
            runtime
                .last_winner
                .as_ref()
                .filter(|(k, _)| *k == kind)
                .map(|(_, raw)| clean_character_display(raw, cfg.ui_lang))
        })
        .unwrap_or_else(|| cfg.ui_lang.t("Нет персонажей", "No characters").to_owned());

    // Small crisp portrait preview on the left of the banner when landed!
    if let Some(raw_ch) = pointed_idx.and_then(|i| pool.get(i)) {
        if let Some(port) = cached_character_portrait(root, raw_ch) {
            draw_portrait_with_shadow(
                &mut pm,
                &port,
                bx + 10.0 * scale,
                by + 5.0 * scale,
                42.0 * scale,
                bh - 10.0 * scale,
                90,
            );
        }
    }

    draw_neon_text(
        &mut pm,
        &fb.ui_bold,
        &headline.to_uppercase(),
        bx + 54.0 * scale,
        by + 24.5 * scale,
        bw - 70.0 * scale,
        21.5 * scale,
        [255, 255, 255, 255],
        if spinning { [192, 118, 249] } else { [95, 173, 255] },
        TextAlign::Center,
        scale,
    );

    pm
}
