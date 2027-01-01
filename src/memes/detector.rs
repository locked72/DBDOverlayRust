use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::capture::Frame;
use crate::diag_log::{PabloDiagSample, PabloOutcome};
use crate::ds_tracker::{SurvivorHudStatus, REF_PORTRAIT_X, REF_PORTRAIT_Y};
use crate::vision::{
    match_template_ncc_with_scratch, resize_bgra, resize_bgra_into, GrayImage, GrayIntegral,
    NccTemplate,
};

use super::timer::{ChaseBreakdown, ChaseEvent, ChaseResult};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum LocalHealth {
    Healthy,
    Injured,
    Dying,
    Unavailable,
}

impl LocalHealth {
    fn out_of_chase(self) -> bool {
        matches!(self, Self::Dying | Self::Unavailable)
    }
}

#[derive(Default)]
struct HealthConfirmation {
    stable: Option<(LocalHealth, Instant)>,
    pending: Option<(LocalHealth, Instant)>,
}

impl HealthConfirmation {
    // At the Pablo scan interval, require two consecutive observations of a new state.
    const FRESHNESS: Duration = Duration::from_millis(450);

    fn observe(&mut self, sample: Option<LocalHealth>, now: Instant) -> Option<(LocalHealth, Instant)> {
        let pending = self.pending.take();
        let health = sample?;
        if self.current(now) == Some(health) {
            self.stable = Some((health, now));
            return None;
        }
        if let Some((_, first_seen)) = pending.filter(|&(previous, first_seen)| {
            previous == health && now.saturating_duration_since(first_seen) <= Self::FRESHNESS
        }) {
            self.stable = Some((health, now));
            return Some((health, first_seen));
        }
        self.pending = Some((health, now));
        None
    }

    fn current(&self, now: Instant) -> Option<LocalHealth> {
        self.stable.filter(|&(_, seen)| now.saturating_duration_since(seen) <= Self::FRESHNESS)
            .map(|(health, _)| health)
    }
}

fn classify_56x56_health_patch<'a>(mut row_at: impl FnMut(usize) -> &'a [u8]) -> Option<LocalHealth> {
    const SIZE: usize = 56;
    const CENTER: i32 = SIZE as i32 / 2;
    let mut red = [[false; SIZE]; SIZE];
    let mut bright = [[false; SIZE]; SIZE];
    let mut reds = 0;
    let mut dark_pixels = 0;
    let mut light_pixels = 0;
    for y in 0..SIZE {
        let row = row_at(y);
        for (x, pixel) in row[..SIZE * 4].chunks_exact(4).enumerate() {
            let [b, g, r] = [pixel[0], pixel[1], pixel[2]];
            red[y][x] = r >= 130 && r.saturating_sub(g.max(b)) >= 45;
            bright[y][x] = r >= 190 && g >= 130 && b >= 115;
            if (x as i32 - CENTER).pow(2) + (y as i32 - CENTER).pow(2) <= 22 * 22 {
                reds += usize::from(red[y][x]);
                dark_pixels += usize::from(r.max(g).max(b) < 115);
                light_pixels += usize::from(r.max(g).max(b) >= 115);
            }
        }
    }

    let mut strongest = 0;
    if reds >= 35 {
        // The wound has parallel bright diagonal scratches with red edges.
        // Isolated red pixels, even during a hit flash, are insufficient.
        for slope in [0.60f32, 0.68, 0.76, 0.84] {
            let mut support = [0; 31];
            for (idx, columns) in support.iter_mut().enumerate() {
                let intercept = idx as i32 - 15;
                for dx in -21..=21 {
                    let x = (CENTER + dx) as usize;
                    let y = CENTER + (intercept as f32 - slope * dx as f32).round() as i32;
                    if (3..SIZE as i32 - 3).contains(&y)
                        && bright[y as usize][x]
                        && [-3, -2, -1, 1, 2, 3].into_iter().any(|dy| red[(y + dy) as usize][x])
                    {
                        *columns += 1;
                    }
                }
                strongest = strongest.max(*columns);
            }
            for (i, &columns) in support.iter().enumerate() {
                if columns >= 23
                    && support.iter().enumerate().any(|(j, &other)| {
                        (6..=12).contains(&i.abs_diff(j)) && other >= 10
                    })
                {
                    return Some(LocalHealth::Injured);
                }
            }
        }
    }
    (strongest < 12 && reds < 900 && dark_pixels >= 45 && light_pixels >= 45)
        .then_some(LocalHealth::Healthy)
}

pub(super) fn local_survivor_health_slot(
    frame: &Frame,
    slot: usize,
    hud_scale_pct: i32,
    glyph: SurvivorHudStatus,
) -> Option<LocalHealth> {
    match glyph {
        SurvivorHudStatus::Dying => return Some(LocalHealth::Dying),
        SurvivorHudStatus::Carried | SurvivorHudStatus::Hooked | SurvivorHudStatus::Dead => {
            return Some(LocalHealth::Unavailable);
        }
        SurvivorHudStatus::Other => {}
    }

    const SIZE: usize = 56;
    const CENTER: i32 = SIZE as i32 / 2;
    let k = frame.ui_ref_scale() * (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let cx = (REF_PORTRAIT_X * k).round() as i32;
    let cy = frame
        .hud_y_px(REF_PORTRAIT_Y[slot.min(3)], hud_scale_pct)
        .round() as i32;
    let half = (CENTER as f32 * k).round().max(8.0) as i32;
    let patch = frame.crop(cx - half, cy - half, half * 2, half * 2);
    if patch.width as i32 != half * 2 || patch.height as i32 != half * 2 || !patch.is_valid() {
        return None;
    }
    let patch = if half == CENTER { patch } else { resize_bgra(&patch, SIZE as u32, SIZE as u32) };
    classify_56x56_health_patch(|y| patch.row_bytes(y as u32))
}

#[cfg(test)]
pub(super) fn local_survivor_health(frame: &Frame, hud_scale_pct: i32, glyph: SurvivorHudStatus) -> Option<LocalHealth> {
    local_survivor_health_slot(frame, 0, hud_scale_pct, glyph)
}

#[inline(always)]
fn bgr_sv(b: u8, g: u8, r: u8) -> (u8, u8) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let diff = max - min;
    if max == 0 || diff == 0 {
        return (0, max);
    }
    let s = ((u32::from(diff) * 255) / u32::from(max)) as u8;
    (s, max)
}

const LOWER_BAND_H: usize = 42;
const LOWER_BAND_SIDE_W: usize = 47;
const LOWER_BAND_LEN: usize = LOWER_BAND_H * LOWER_BAND_SIDE_W * 2; // 3,948 bytes

pub struct ChaseDetector {
    horn_left: Option<NccTemplate>,
    horn_right: Option<NccTemplate>,
    prev_horn_band: Option<Box<[u8; LOWER_BAND_LEN]>>,
    horn_history: Vec<(Instant, Box<[u8; LOWER_BAND_LEN]>)>,
    horn_band_pool: Vec<Box<[u8; LOWER_BAND_LEN]>>,
    scratch_norm_bgra: Vec<u8>,
    scratch_white: GrayImage,
    scratch_rs_white: GrayImage,
    scratch_crop: GrayImage,
    scratch_integral: GrayIntegral,
    scratch_bg_sum: Vec<u32>,
    scratch_bg_cnt: Vec<u32>,
    scratch_val_map: Vec<u8>,
    scratch_activity_bgra: Vec<u8>,
    prev_was_obsession: bool,
    pub in_chase: bool,
    pub chase_started_at: Option<Instant>,
    pub chase_duration_sec: f64,
    pub(super) last_chase_evidence: Option<Instant>,
    last_strong_horns: Option<Instant>,
    last_continuing_at: Option<Instant>,
    first_horns_at: Option<Instant>,
    pub(super) moving_hits: Vec<Instant>,
    active_horn_frames: u8,
    unmatched_frames: u8,
    hud_miss_streak: u8,
    static_hint_streak: u8,
    early_horn_hint: bool,
    steady_horns: Option<(Instant, Instant)>,
    last_horn_frame: Option<Instant>,
    pub status: String,
    pub(super) hud_hidden_since: Option<Instant>,
    health: HealthConfirmation,
    pub(super) start_health: Option<LocalHealth>,
    unreadable_since: Option<Instant>,
    uncertain_mid_chase: bool,
    pub(super) first_hit_at: Option<Instant>,
    last_health_geometry: Option<(usize, i32)>,
    last_confirmed_healthy_at: Option<Instant>,
    recent_hit: Option<(Instant, bool)>,
    currently_healthy_in_chase: bool,
    had_hit_or_down: bool,
    last_ended_had_hit_or_down: bool,
    activity_streak: u8,
    activity_miss_streak: u8,
    activity_since: Option<Instant>,
    prev_activity_mask: Option<[u32; 32]>,
    obs_bracket_history: Vec<(Instant, i32, i32)>,
    obs_wide_hits: Vec<Instant>,
    last_obs_wide_motion_at: Option<Instant>,
    obs_miss_streak: u8,
}

impl ChaseDetector {
    pub fn load(root: &Path) -> Self {
        let hud = root.join("assets").join("ui").join("hud");
        let horn_left = NccTemplate::from_png_path(&hud.join("chase_horn_left.png"));
        let horn_right = NccTemplate::from_png_path(&hud.join("chase_horn_right.png"));

        let status = if horn_left.is_none() || horn_right.is_none() {
            "Внимание: не найдены шаблоны рогов погони (assets/ui/hud)".into()
        } else {
            "Детектор погони готов".into()
        };

        Self {
            horn_left,
            horn_right,
            prev_horn_band: None,
            horn_history: Vec::with_capacity(8),
            horn_band_pool: Vec::with_capacity(8),
            scratch_norm_bgra: vec![0u8; 144 * 144 * 4],
            scratch_white: GrayImage::new(144, 144),
            scratch_rs_white: GrayImage::new(144, 144),
            scratch_crop: GrayImage::default(),
            scratch_integral: GrayIntegral::default(),
            scratch_bg_sum: vec![0u32; 145 * 145],
            scratch_bg_cnt: vec![0u32; 145 * 145],
            scratch_val_map: vec![0u8; 144 * 144],
            scratch_activity_bgra: vec![0u8; 48 * 48 * 4],
            prev_was_obsession: false,
            in_chase: false,
            chase_started_at: None,
            chase_duration_sec: 0.0,
            last_chase_evidence: None,
            last_strong_horns: None,
            last_continuing_at: None,
            first_horns_at: None,
            moving_hits: Vec::new(),
            active_horn_frames: 0,
            unmatched_frames: 0,
            hud_miss_streak: 0,
            static_hint_streak: 0,
            early_horn_hint: false,
            steady_horns: None,
            last_horn_frame: None,
            status,
            hud_hidden_since: None,
            health: HealthConfirmation::default(),
            start_health: None,
            unreadable_since: None,
            uncertain_mid_chase: false,
            first_hit_at: None,
            last_health_geometry: None,
            last_confirmed_healthy_at: None,
            recent_hit: None,
            currently_healthy_in_chase: false,
            had_hit_or_down: false,
            last_ended_had_hit_or_down: false,
            activity_streak: 0,
            activity_miss_streak: 0,
            activity_since: None,
            prev_activity_mask: None,
            obs_bracket_history: Vec::with_capacity(16),
            obs_wide_hits: Vec::with_capacity(16),
            last_obs_wide_motion_at: None,
            obs_miss_streak: 0,
        }
    }

    /// Whether the most recently completed chase had a confirmed hit, down, or grab/hook/mori.
    pub fn last_ended_had_hit_or_down(&self) -> bool {
        self.last_ended_had_hit_or_down
    }

    pub fn wants_fast_poll(&self) -> bool {
        self.in_chase
            || self.steady_horns.is_some()
            || !self.moving_hits.is_empty()
            || !self.obs_wide_hits.is_empty()
            || (self.static_hint_streak < 6 && (self.early_horn_hint || self.active_horn_frames > 0))
    }

    /// Clears transient chase-onset buildup without stopping an already-active chase or wiping
    /// confirmed health (called when post-match / menu / lobby UI or sustained HUD absence is seen).
    pub fn clear_pending_start(&mut self) {
        if self.in_chase {
            return;
        }
        self.early_horn_hint = false;
        self.steady_horns = None;
        self.last_continuing_at = None;
        self.first_horns_at = None;
        self.last_horn_frame = None;
        self.hud_hidden_since = None;
        self.moving_hits.clear();
        self.active_horn_frames = 0;
        self.unmatched_frames = 0;
        self.hud_miss_streak = 0;
        self.static_hint_streak = 0;
        self.prev_was_obsession = false;
        self.health.pending = None;
        self.activity_streak = 0;
        self.activity_miss_streak = 0;
        self.activity_since = None;
        self.prev_activity_mask = None;
        self.obs_bracket_history.clear();
        self.obs_wide_hits.clear();
        self.last_obs_wide_motion_at = None;
        self.obs_miss_streak = 0;
        self.clear_horn_history();
        if self.horn_left.is_some() && self.horn_right.is_some() {
            self.set_status_str("Жду HUD выжившего");
        }
    }

    /// Returns `true` if the detector holds any active chase or transient horn state worth resetting.
    pub fn needs_reset(&self) -> bool {
        self.in_chase
            || self.wants_fast_poll()
            || self.hud_hidden_since.is_some()
            || self.last_horn_frame.is_some()
            || self.prev_horn_band.is_some()
            || !self.horn_history.is_empty()
    }

    fn set_status_str(&mut self, text: &str) {
        self.status.clear();
        self.status.push_str(text);
    }

    fn recycle_band(&mut self, buf: Box<[u8; LOWER_BAND_LEN]>) {
        if self.horn_band_pool.len() < 8 {
            self.horn_band_pool.push(buf);
        }
    }

    fn take_band_buf(&mut self) -> Box<[u8; LOWER_BAND_LEN]> {
        self.horn_band_pool
            .pop()
            .unwrap_or_else(|| vec![0u8; LOWER_BAND_LEN].into_boxed_slice().try_into().unwrap())
    }

    fn clear_horn_history(&mut self) {
        if let Some(prev) = self.prev_horn_band.take() {
            self.recycle_band(prev);
        }
        while let Some((_, buf)) = self.horn_history.pop() {
            self.recycle_band(buf);
        }
    }

    pub fn reset(&mut self) -> Option<ChaseResult> {
        let result = self.stop_chase(None);
        self.hud_hidden_since = None;
        self.hud_miss_streak = 0;
        self.static_hint_streak = 0;
        self.health = HealthConfirmation::default();
        self.last_health_geometry = None;
        self.last_confirmed_healthy_at = None;
        self.recent_hit = None;
        self.activity_streak = 0;
        self.activity_miss_streak = 0;
        self.activity_since = None;
        self.prev_activity_mask = None;
        if self.horn_left.is_some() && self.horn_right.is_some() {
            self.set_status_str("Детектор погони готов");
        }
        result
    }

    fn stop_chase(&mut self, down_at: Option<Instant>) -> Option<ChaseResult> {
        let result = if self.in_chase {
            self.last_ended_had_hit_or_down = self.had_hit_or_down || down_at.is_some();
            let end = down_at.or(self.last_chase_evidence);
            let total_sec =
                match (self.chase_started_at, end) {
                    (Some(st), Some(ev)) if ev >= st => ev.duration_since(st).as_secs_f64(),
                    (Some(st), _) => st.elapsed().as_secs_f64(),
                    _ => self.chase_duration_sec,
                };
            let split = self.chase_started_at.zip(self.first_hit_at)
                .map(|(start, hit)| hit.saturating_duration_since(start).as_secs_f64())
                .filter(|&first_hit| first_hit > 0.0 && first_hit <= total_sec)
                .map(|before_sec| ChaseBreakdown::FirstHit { before_sec, after_sec: total_sec - before_sec });
            // For an injured start, only the confirmed start and down timestamps matter.
            let can_report_down = self.start_health == Some(LocalHealth::Injured)
                || (self.start_health == Some(LocalHealth::Healthy) && !self.uncertain_mid_chase);
            let breakdown = split.or_else(|| down_at.filter(|_| can_report_down).map(|_| ChaseBreakdown::Down));
            Some(ChaseResult { total_sec, breakdown })
        } else {
            self.last_ended_had_hit_or_down = false;
            None
        };
        self.in_chase = false;
        self.chase_started_at = None;
        self.last_chase_evidence = None;
        self.last_strong_horns = None;
        self.last_continuing_at = None;
        self.first_horns_at = None;
        self.moving_hits.clear();
        self.active_horn_frames = 0;
        self.unmatched_frames = 0;
        self.hud_miss_streak = 0;
        self.static_hint_streak = 0;
        self.early_horn_hint = false;
        self.steady_horns = None;
        self.last_horn_frame = None;
        self.clear_horn_history();
        self.prev_was_obsession = false;
        self.start_health = None;
        self.unreadable_since = None;
        self.uncertain_mid_chase = false;
        self.first_hit_at = None;
        self.currently_healthy_in_chase = false;
        self.had_hit_or_down = false;
        self.recent_hit = None;
        self.activity_streak = 0;
        self.activity_miss_streak = 0;
        self.activity_since = None;
        self.prev_activity_mask = None;
        self.obs_bracket_history.clear();
        self.obs_wide_hits.clear();
        self.last_obs_wide_motion_at = None;
        self.obs_miss_streak = 0;
        result
    }

    // Template origins within the 144px patch around the local survivor.
    pub(super) const HORN_X: [i32; 2] = [13, 102];
    pub(super) const HORN_Y: i32 = 66;
    const HORN_TOP: u32 = 56;
    const HORN_CUT: u32 = 118;
    const OUTWARD_X_MARGIN: i32 = 10;
    const INWARD_X_MARGIN: i32 = 4;
    const SEARCH_Y_MARGIN: i32 = 8;
    const PORTRAIT_RING_MASK_R2: i32 = 38 * 38;
    pub const HORN_LOSS_TIMEOUT: Duration = Duration::from_secs(10);
    const HUD_HIDDEN_STOP_TIMEOUT: Duration = Duration::from_secs(5);
    const STEADY_HORNS_MIN_AGE: Duration = Duration::from_millis(140);
    const STEADY_HORNS_MAX_GAP: Duration = Duration::from_millis(450);
    const WEAK_HORNS_GRACE: Duration = Duration::from_millis(900);
    const ACTIVITY_STOP_TIMEOUT: Duration = Duration::from_millis(1500);
    const ACTIVITY_CIRCLE_DX: f32 = 75.5;
    const ACTIVITY_CIRCLE_DY: f32 = -14.0;

    /// Detects an active DBD Survivor Activity Icon + circular progress badge (repairing a
    /// generator, healing, cleansing/blessing, opening an exit gate, searching a chest) right next
    /// to the local survivor's portrait (`dx = +75.5, dy = -14` in 1080p).
    /// Uses local percentile contrast (`bg_p30`) inside the circle so translucent dark backing over
    /// bright snow/sand (Ormond/Eyrie), warm/cool ReShade LUTs (`sat <= 155`), and 720p/low HUD
    /// scales all detect reliably while keeping empty circles at 0% false positives.
    /// Returns the inner-icon bitmask in patch-fixed `32x32` coordinates (`x=8..40, y=8..40`) so
    /// HUD-pinned icons stay bit-locked across consecutive frames even if the matched center jitters.
    pub(super) fn detect_local_activity_icon(
        &mut self,
        frame: &Frame,
        slot: usize,
        hud_scale_pct: i32,
        k: f32,
    ) -> Option<[u32; 32]> {
        let acx = ((REF_PORTRAIT_X + Self::ACTIVITY_CIRCLE_DX) * k).round() as i32;
        let acy = (frame
            .hud_y_px(REF_PORTRAIT_Y[slot.min(3)], hud_scale_pct)
            + Self::ACTIVITY_CIRCLE_DY * k)
            .round() as i32;
        let half = (24.0 * k).round().max(10.0) as i32;
        let patch = frame.crop(acx - half, acy - half, half * 2, half * 2);
        if patch.width as i32 != half * 2 || patch.height as i32 != half * 2 || !patch.is_valid() {
            return None;
        }
        if !resize_bgra_into(&patch, 48, 48, &mut self.scratch_activity_bgra) {
            return None;
        }
        let buf = &self.scratch_activity_bgra;
        let mut val = [0u8; 48 * 48];
        let mut sat = [0u8; 48 * 48];
        for (i, px) in buf.as_chunks::<4>().0.iter().enumerate() {
            let (s, v) = bgr_sv(px[0], px[1], px[2]);
            val[i] = v;
            sat[i] = s;
        }
        // At low effective scale (e.g. 720p + 75% HUD, `k < 0.72`), bilinear upscaling to 48x48
        // smears 1px icon edges over 2px; sampling a 2px step recovers full crisp edge contrast.
        let edge_step: usize = if k < 0.72 { 2 } else { 1 };
        let edge_thr: u8 = if k < 0.72 { 36 } else { 40 };

        // Check exact center first, then +-3px offsets to tolerate minor aspect/scale rounding.
        for (ox, oy) in [(0i32, 0i32), (-3, 0), (3, 0), (0, -3), (0, 3)] {
            let cx = 24 + ox;
            let cy = 24 + oy;
            // First pass over inner disc (`r <= 13`): estimate the translucent circle backing `bg_p30`.
            let mut hist = [0u32; 256];
            let mut in_total = 0u32;
            for dy in -13i32..=13 {
                let y = cy + dy;
                if !(1..47).contains(&y) {
                    continue;
                }
                let row = y as usize * 48;
                for dx in -13i32..=13 {
                    if dx * dx + dy * dy > 13 * 13 {
                        continue;
                    }
                    let x = cx + dx;
                    if !(1..47).contains(&x) {
                        continue;
                    }
                    hist[val[row + x as usize] as usize] += 1;
                    in_total += 1;
                }
            }
            if in_total < 300 {
                continue;
            }
            let bg_p30 = crate::cv_util::hist_percentile(&hist, in_total * 30 / 100, 128);
            // Solid bright white wall / flash has no translucent dark backing at all.
            if bg_p30 > 175 {
                continue;
            }
            let icon_thr = bg_p30.saturating_add(44).max(152);
            let bg_ceil = bg_p30.saturating_add(28).clamp(125, 182);

            let mut in_bright = 0u32;
            let mut in_dark = 0u32;
            let mut in_edges = 0u32;
            let mut in_quads = [0u32; 4];
            let mut moat_tot = 0u32;
            let mut moat_bright = 0u32;
            let mut icon_mask = [0u32; 32];
            let mut r_dark = 0u32;
            let mut r_arc = 0u32;
            let mut r_quad_tot = [0u32; 4];
            let mut r_quad_hit = [0u32; 4];

            for dy in -21i32..=21 {
                let y = cy + dy;
                if !(1..47).contains(&y) {
                    continue;
                }
                let row = y as usize * 48;
                for dx in -21i32..=21 {
                    let x = cx + dx;
                    if !(1..47).contains(&x) {
                        continue;
                    }
                    let r2 = dx * dx + dy * dy;
                    let idx = row + x as usize;
                    let v = val[idx];
                    let s = sat[idx];
                    let q = usize::from(dx >= 0) + usize::from(dy >= 0) * 2;
                    if (145..=240).contains(&r2) {
                        // Inner moat (`12 < r <= 15.5`) between a centered HUD icon and the outer
                        // progress ring stays predominantly dark; a half-plane bright snowbank /
                        // sunlit wall edge stays ~50% bright across the moat and is rejected.
                        moat_tot += 1;
                        if v >= icon_thr && s <= 155 {
                            moat_bright += 1;
                        }
                    }
                    if r2 <= 13 * 13 {
                        if v >= icon_thr && s <= 155 {
                            in_bright += 1;
                            in_quads[q] += 1;
                            if (8..40).contains(&x) && (8..40).contains(&y) {
                                icon_mask[(y - 8) as usize] |= 1u32 << (x - 8);
                            }
                        }
                        if v <= bg_ceil {
                            in_dark += 1;
                        }
                        if x + edge_step as i32 <= 46 && v.abs_diff(val[idx + edge_step]) >= edge_thr {
                            in_edges += 1;
                        }
                        if y + edge_step as i32 <= 46 && v.abs_diff(val[idx + 48 * edge_step]) >= edge_thr {
                            in_edges += 1;
                        }
                    } else if (15 * 15..=21 * 21).contains(&r2) {
                        r_quad_tot[q] += 1;
                        let off = idx * 4;
                        let (b, g, r) = (buf[off], buf[off + 1], buf[off + 2]);
                        let is_dark = v <= bg_ceil;
                        let is_arc = (v >= icon_thr && s <= 155)
                            || (r >= 155 && g >= 110 && r.saturating_sub(b) >= 40)
                            || (r >= 145 && r.saturating_sub(g.max(b)) >= 45);
                        if is_dark {
                            r_dark += 1;
                        }
                        if is_arc {
                            r_arc += 1;
                        }
                        if is_dark || is_arc {
                            r_quad_hit[q] += 1;
                        }
                    }
                }
            }

            let icon_quads = in_quads.iter().filter(|&&c| c >= 4).count();
            let ring_quads = (0..4)
                .filter(|&q| r_quad_tot[q] > 0 && r_quad_hit[q] * 100 >= r_quad_tot[q] * 35)
                .count();
            let icon_contained = moat_tot > 0 && moat_bright * 100 <= moat_tot * 28;
            if (30..=320).contains(&in_bright)
                && in_dark >= 130
                && icon_quads >= 3
                && icon_contained
                && in_edges >= 34
                && ring_quads >= 3
                && (r_dark >= 150 || r_arc >= 20)
            {
                return Some(icon_mask);
            }
        }
        None
    }

    #[cfg(test)]
    pub(super) fn sample_own_horns(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        k: f32,
    ) -> Option<(f32, f32, bool, bool, bool, GrayImage)> {
        let (ls, rs, aligned, aligned_cont, obsession, used_rs, _) =
            self.sample_own_horns_internal(frame, 0, hud_scale_pct, k, true)?;
        let img = if used_rs {
            self.scratch_rs_white.clone()
        } else {
            self.scratch_white.clone()
        };
        Some((ls, rs, aligned, aligned_cont, obsession, img))
    }

    /// Zero-allocation horn template matcher: fills `self.scratch_norm_bgra` and either
    /// `self.scratch_white` (`used_rs == false`) or `self.scratch_rs_white` (`used_rs == true`).
    /// Returns `(left_score, right_score, aligned, aligned_cont, obsession_peeled, used_rs, norm_exact)`.
    fn sample_own_horns_internal(
        &mut self,
        frame: &Frame,
        slot: usize,
        hud_scale_pct: i32,
        k: f32,
        hud_visible: bool,
    ) -> Option<(f32, f32, bool, bool, bool, bool, bool)> {
        let left = self.horn_left.as_ref()?;
        let right = self.horn_right.as_ref()?;
        let reach = (72.0 * k).round().max(20.0) as i32;
        let cx = (REF_PORTRAIT_X * k).round() as i32;
        let cy = frame
            .hud_y_px(REF_PORTRAIT_Y[slot.min(3)], hud_scale_pct)
            .round() as i32;
        let patch = frame.crop(cx - reach, cy - reach, reach * 2, reach * 2);
        if !patch.is_valid() {
            return None;
        }
        let norm_exact = patch.width as i32 == reach * 2 && patch.height as i32 == reach * 2;
        if !resize_bgra_into(&patch, 144, 144, &mut self.scratch_norm_bgra) {
            return None;
        }

        // Portrait-masked dual-scale integral contrast (`43x43` + `25x25`, EXCLUDING the inner
        // survivor portrait `r < 36` so its dark shadow can NEVER drag down local means on sunlit
        // maps like Dead Sands and invert the horn mask!) plus relative dark-outline ray rescue.
        self.scratch_bg_sum.resize(145 * 145, 0);
        self.scratch_bg_cnt.resize(145 * 145, 0);
        self.scratch_val_map.resize(144 * 144, 0);
        let norm_bgra: &[u8] = &self.scratch_norm_bgra;
        let bg_sum = &mut self.scratch_bg_sum;
        let bg_cnt = &mut self.scratch_bg_cnt;
        let val_map = &mut self.scratch_val_map;
        // Zero row 0 and col 0 of the integral tables; interior cells are overwritten below.
        bg_sum[..145].fill(0);
        bg_cnt[..145].fill(0);
        for y in 1..145 {
            bg_sum[y * 145] = 0;
            bg_cnt[y * 145] = 0;
        }
        const BG_PORTRAIT_EXCLUSION_R2: i32 = 36 * 36;
        for y in 0..144usize {
            let dy = y as i32 - 72;
            let row = &norm_bgra[y * 144 * 4..(y + 1) * 144 * 4];
            for (x, px) in row.chunks_exact(4).enumerate() {
                let v = px[0].max(px[1]).max(px[2]);
                val_map[y * 144 + x] = v;
                let dx = x as i32 - 72;
                let outside_portrait = dx * dx + dy * dy >= BG_PORTRAIT_EXCLUSION_R2;
                let j = (y + 1) * 145 + (x + 1);
                let add_v = if outside_portrait { u32::from(v) } else { 0 };
                let add_c = u32::from(outside_portrait);
                bg_sum[j] = bg_sum[j - 1] + bg_sum[j - 145] - bg_sum[j - 146] + add_v;
                bg_cnt[j] = bg_cnt[j - 1] + bg_cnt[j - 145] - bg_cnt[j - 146] + add_c;
            }
        }
        let bg_sum: &[u32] = bg_sum;
        let bg_cnt: &[u32] = bg_cnt;
        let val_map: &[u8] = val_map;
        let has_dark_ray = |cx: i32, cy: i32, dx: i32, dy: i32, ref_val: u8, bg: i32| -> bool {
            // Require a genuine tight dark drop-shadow outline around the thin white horn stroke
            // (<= 4px half-width, dark cap <= 145) so Ormond snow interlaced with dark grass blades
            // 5-6px apart never synthesizes solid white horn clutter!
            let rel_cap = ref_val
                .saturating_sub(40)
                .min((bg - 32).clamp(72, 145) as u8);
            let dark_cap = rel_cap.max(96);
            for step in 1..=4 {
                let nx = cx + dx * step;
                let ny = cy + dy * step;
                if !(0..144).contains(&nx) || !(0..144).contains(&ny) {
                    break;
                }
                if val_map[ny as usize * 144 + nx as usize] <= dark_cap {
                    return true;
                }
            }
            false
        };
        let is_enclosed = |ix: i32, iy: i32, value: u8, eff_bg: i32| -> bool {
            (has_dark_ray(ix, iy, -1, 0, value, eff_bg) && has_dark_ray(ix, iy, 1, 0, value, eff_bg))
                || (has_dark_ray(ix, iy, 0, -1, value, eff_bg) && has_dark_ray(ix, iy, 0, 1, value, eff_bg))
                || (has_dark_ray(ix, iy, -1, -1, value, eff_bg) && has_dark_ray(ix, iy, 1, 1, value, eff_bg))
                || (has_dark_ray(ix, iy, -1, 1, value, eff_bg) && has_dark_ray(ix, iy, 1, -1, value, eff_bg))
        };

        let bounds = [
            (Self::HORN_X[0], Self::OUTWARD_X_MARGIN, Self::INWARD_X_MARGIN, left.width as i32),
            (Self::HORN_X[1], Self::INWARD_X_MARGIN, Self::OUTWARD_X_MARGIN, right.width as i32),
        ];
        let build_white_mask_into = |white: &mut GrayImage,
                                     max_sat: u8,
                                     min_val: u8,
                                     bright_sat: u8,
                                     bright_val: u8,
                                     count_rs_extra: bool|
         -> ([u32; 2], [u32; 2]) {
            white.width = 144;
            white.height = 144;
            white.data.resize(144 * 144, 0);
            // Only the horn band rows `HORN_TOP..HORN_CUT` (56..118) are ever populated or read.
            white.data[Self::HORN_TOP as usize * 144..Self::HORN_CUT as usize * 144].fill(0);
            let mut nonzero = [0u32; 2];
            let mut rs_extra = [0u32; 2];
            for y in Self::HORN_TOP..Self::HORN_CUT {
                let top43 = y.saturating_sub(21) as usize;
                let bot43 = (y + 22).min(144) as usize;
                let top25 = y.saturating_sub(12) as usize;
                let bot25 = (y + 13).min(144) as usize;
                let dy = y as i32 - 72;
                let row_off = (y as usize) * 144 * 4;
                for (side_idx, &(origin, left_pad, right_pad, tpl_w)) in bounds.iter().enumerate() {
                    let search_left = (origin - left_pad).max(0) as u32;
                    let search_right = (origin + tpl_w + right_pad).min(144) as u32;
                    for x in search_left..search_right {
                        let dx = x as i32 - 72;
                        // Mask out inner portrait + Ghost Face stalk / inner hexagon ring (`r < 38`),
                        // the start of the local survivor's nickname (`x >= 133, y = 74..94`),
                        // AND the upper-right Survivor Activity Circle (generator repair / heal /
                        // totem progress ring at `(148, 58)`, `r <= 21`, strictly `y <= 76`) while
                        // preserving outer Obsession chase horns at `x = 112..131, y >= 77`!
                        let adx = x as i32 - 147;
                        let ady = y as i32 - 58;
                        if dx * dx + dy * dy < Self::PORTRAIT_RING_MASK_R2
                            || (x >= 133 && (74..=94).contains(&y))
                            || (y <= 76 && adx * adx + ady * ady <= 21 * 21)
                        {
                            continue;
                        }
                        let off = row_off + (x as usize) * 4;
                        let (sat, value) = bgr_sv(norm_bgra[off], norm_bgra[off + 1], norm_bgra[off + 2]);
                        let in_pass = sat < max_sat && value > min_val;
                        let in_rs_only = count_rs_extra && !in_pass && sat < 148 && value > 92;
                        if !in_pass && !in_rs_only {
                            continue;
                        }
                        let l43 = x.saturating_sub(21) as usize;
                        let r43 = (x + 22).min(144) as usize;
                        let sum43 = bg_sum[bot43 * 145 + r43] + bg_sum[top43 * 145 + l43]
                            - bg_sum[bot43 * 145 + l43] - bg_sum[top43 * 145 + r43];
                        let cnt43 = (bg_cnt[bot43 * 145 + r43] + bg_cnt[top43 * 145 + l43]
                            - bg_cnt[bot43 * 145 + l43] - bg_cnt[top43 * 145 + r43]).max(1);
                        let mean43 = (sum43 / cnt43) as i32;

                        let l25 = x.saturating_sub(12) as usize;
                        let r25 = (x + 13).min(144) as usize;
                        let sum25 = bg_sum[bot25 * 145 + r25] + bg_sum[top25 * 145 + l25]
                            - bg_sum[bot25 * 145 + l25] - bg_sum[top25 * 145 + r25];
                        let cnt25 = (bg_cnt[bot25 * 145 + r25] + bg_cnt[top25 * 145 + l25]
                            - bg_cnt[bot25 * 145 + l25] - bg_cnt[top25 * 145 + r25]).max(1);
                        let mean25 = (sum25 / cnt25) as i32;

                        let eff_bg = mean43.max(mean25 - 4);
                        let mut contrast = (i32::from(value) - eff_bg - 8).clamp(0, 40);
                        if in_rs_only {
                            // On bright open backgrounds (`eff_bg >= 155`), Pass 2 only rescues a
                            // pixel if it is enclosed by dark drop-shadow rays — gating `rs_extra`
                            // on `is_enclosed` avoids 2x double-pass on every idle sunlit frame!
                            if contrast > 0
                                || (eff_bg >= 155
                                    && sat <= 118
                                    && value >= 152
                                    && is_enclosed(x as i32, y as i32, value, eff_bg))
                            {
                                rs_extra[side_idx] += 1;
                            }
                            continue;
                        }
                        if contrast < 28 && eff_bg >= 155 {
                            if sat <= bright_sat && value >= bright_val {
                                if is_enclosed(x as i32, y as i32, value, eff_bg) {
                                    contrast = contrast.max(36);
                                }
                            } else if count_rs_extra
                                && sat <= 118
                                && value >= 152
                                && is_enclosed(x as i32, y as i32, value, eff_bg)
                            {
                                rs_extra[side_idx] += 1;
                            }
                        }
                        if contrast > 0 {
                            white.set(x, y, (contrast * 255 / 40) as u8);
                            nonzero[side_idx] += 1;
                        }
                    }
                }
            }
            (nonzero, rs_extra)
        };

        let scratch_crop = &mut self.scratch_crop;
        let scratch_integral = &mut self.scratch_integral;
        let mut eval_mask = |white: &GrayImage, nonzero: [u32; 2]| {
            let mut locate = |side_idx: usize, origin: i32, x_min: i32, x_max: i32, template: &NccTemplate| {
                // Skip full GrayIntegral + sliding-window NCC on empty horn strips (<10 contrasting pixels).
                if nonzero[side_idx] < 10 {
                    return (0.0f32, 0i32, 0i32);
                }
                let ym = Self::SEARCH_Y_MARGIN;
                let crop_x = (origin + x_min).max(0);
                let actual_x_min = crop_x - origin;
                let crop_w = (origin + template.width as i32 + x_max).min(144) - crop_x;
                white.crop_into(
                    crop_x,
                    Self::HORN_Y - ym,
                    crop_w,
                    template.height as i32 + 2 * ym,
                    scratch_crop,
                );
                let (score, x, y) = match_template_ncc_with_scratch(scratch_crop, scratch_integral, template, 1);
                (score, x as i32 + actual_x_min, y as i32 - ym)
            };
            let (ls, lx, ly) = locate(0, Self::HORN_X[0], -Self::OUTWARD_X_MARGIN, Self::INWARD_X_MARGIN, left);
            let (rs, rx, ry) = locate(1, Self::HORN_X[1], -Self::INWARD_X_MARGIN, Self::OUTWARD_X_MARGIN, right);
            let aligned = (-9..=4).contains(&lx)
                && (-4..=9).contains(&rx)
                && ly.abs() <= 7
                && ry.abs() <= 7
                && (lx + rx).abs() <= 8
                && (ly - ry).abs() <= 9;
            let aligned_cont = (-10..=4).contains(&lx)
                && (-4..=10).contains(&rx)
                && ly.abs() <= 7
                && ry.abs() <= 7
                && (lx + rx).abs() <= 10
                && (ly - ry).abs() <= 10;
            (ls, rs, aligned, aligned_cont)
        };

        // Primary stock pass (fast path on unmodded DBD frames)
        let (stock_nz, rs_extra) = build_white_mask_into(&mut self.scratch_white, 92, 102, 68, 160, true);
        let (ls, rs, aligned, aligned_cont) = eval_mask(&self.scratch_white, stock_nz);
        // ReShade warm/cool LUT fallback: skip completely when widened thresholds add <6 contrasting
        // pixels or either side still cannot form a bilateral claw (<12 pixels), avoiding 2x NCC work
        // on every non-chase stock DBD frame while keeping 100% identical ReShade detection!
        // When `hud_visible == false`, allow ReShade rescue up to `0.58` so tinted muted-HUD chases
        // aren't gated out below the `0.56` `own_hud_visible` threshold.
        let reshade_ceil = if hud_visible { 0.48 } else { 0.58 };
        let worth_reshade = (!aligned || ls.min(rs) < reshade_ceil)
            && (rs_extra[0] >= 6 || rs_extra[1] >= 6)
            && (stock_nz[0] + rs_extra[0] >= 12)
            && (stock_nz[1] + rs_extra[1] >= 12);
        if worth_reshade {
            let (rs_nz, _) = build_white_mask_into(&mut self.scratch_rs_white, 148, 92, 118, 152, false);
            let (rls, rrs, r_aligned, r_aligned_cont) = eval_mask(&self.scratch_rs_white, rs_nz);
            let r_min = rls.min(rrs);
            let s_min = ls.min(rs);
            let clearly_better = (!aligned && r_min >= 0.36)
                || (r_min >= 0.36 && (r_min > s_min + 0.04 || (rls + rrs > ls + rs + 0.08 && r_min >= s_min)));
            if r_aligned && clearly_better {
                return Some((rls, rrs, r_aligned, r_aligned_cont, false, true, norm_exact));
            }
        }
        Some((ls, rs, aligned, aligned_cont, false, false, norm_exact))
    }

    /// Measures bilateral DBD Obsession claw brackets on the normalized 144×144 portrait patch
    /// (`self.scratch_norm_bgra`). In real DBD Obsession chases, the Obsession's own curved white
    /// vertical brackets (`y = 46..92`) expand outward from idle `span ≈ 80..86` to `89..106` and
    /// oscillate symmetrically rather than spawning separate outer horns. Requiring BOTH inward AND
    /// outward dark contrast within `<= 7px` isolates thin white brackets while rejecting bright
    /// snow walls and wide moving planks.
    fn detect_obsession_brackets(&self) -> Option<(i32, i32, i32)> {
        let buf = &self.scratch_norm_bgra;
        if buf.len() != 144 * 144 * 4 {
            return None;
        }
        let px_sv = |x: i32, y: i32| -> (u8, u8) {
            let off = (y as usize * 144 + x as usize) * 4;
            bgr_sv(buf[off], buf[off + 1], buf[off + 2])
        };
        let is_bracket_px = |x: i32, y: i32, is_left: bool| -> u32 {
            // Exclude upper-right Survivor Activity Circle (`(147, 58), r <= 21, y <= 76`).
            if !is_left && y <= 76 {
                let adx = x - 147;
                let ady = y - 58;
                if adx * adx + ady * ady <= 21 * 21 {
                    return 0;
                }
            }
            let (sat, val) = px_sv(x, y);
            if sat > 145 || val < 152 {
                return 0;
            }
            let in_dir = if is_left { 1 } else { -1 };
            let mut in_min = 255u8;
            for step in 1..=7 {
                let nx = x + in_dir * step;
                if !(0..144).contains(&nx) {
                    break;
                }
                in_min = in_min.min(px_sv(nx, y).1);
            }
            if in_min > 168 || in_min.saturating_add(28) > val {
                return 0;
            }
            let mut out_min = 255u8;
            for step in 1..=7 {
                let nx = x - in_dir * step;
                if !(0..144).contains(&nx) {
                    break;
                }
                out_min = out_min.min(px_sv(nx, y).1);
            }
            if out_min > 168 || out_min.saturating_add(24) > val {
                return 0;
            }
            u32::from(val.saturating_sub(in_min.min(out_min)))
        };
        let best_side = |x_start: i32, x_end: i32, is_left: bool| -> Option<i32> {
            let mut best_x = None;
            let mut best_score = 0u32;
            for x in x_start..=x_end {
                let mut upper = 0u32;
                let mut lower = 0u32;
                let mut score = 0u32;
                for y in 46..=92 {
                    let row_sc = is_bracket_px(x - 1, y, is_left)
                        .max(is_bracket_px(x, y, is_left))
                        .max(is_bracket_px(x + 1, y, is_left));
                    if row_sc > 0 {
                        score += row_sc;
                        if y <= 68 {
                            upper += 1;
                        } else {
                            lower += 1;
                        }
                    }
                }
                if upper >= 8 && lower >= 8 && upper + lower >= 20 && score > best_score {
                    // Real DBD Obsession brackets terminate above `y = 39` and below `y = 112`;
                    // reject tall vertical railings, fence posts, doorways, and tree trunks!
                    let mut above = 0u32;
                    for y in 24..=39 {
                        if is_bracket_px(x - 1, y, is_left) > 0
                            || is_bracket_px(x, y, is_left) > 0
                            || is_bracket_px(x + 1, y, is_left) > 0
                        {
                            above += 1;
                        }
                    }
                    if above > 6 {
                        continue;
                    }
                    let mut below = 0u32;
                    for y in 112..=125 {
                        if is_bracket_px(x - 1, y, is_left) > 0
                            || is_bracket_px(x, y, is_left) > 0
                            || is_bracket_px(x + 1, y, is_left) > 0
                        {
                            below += 1;
                        }
                    }
                    if below > 6 {
                        continue;
                    }
                    best_score = score;
                    best_x = Some(x);
                }
            }
            best_x
        };
        let lx = best_side(15, 37, true)?;
        let rx = best_side(107, 129, false)?;
        if ((lx + rx) - 144).abs() > 12 {
            return None;
        }
        Some((lx, rx, rx - lx))
    }

    /// Updates chase detection for the local survivor.
    #[cfg(test)]
    pub fn update(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        hud_visible: bool,
    ) -> ChaseEvent {
        self.update_diag(frame, hud_scale_pct, hud_visible).0
    }

    #[cfg(test)]
    pub fn update_diag(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        hud_visible: bool,
    ) -> (ChaseEvent, PabloDiagSample) {
        self.update_with_health(frame, hud_scale_pct, hud_visible, SurvivorHudStatus::Other, Instant::now())
    }

    /// Records an explicit non-gameplay frame (menu/lobby/post-match bar visible) so an active chase
    /// advances `HUD_HIDDEN_STOP_TIMEOUT` (5s) and `HORN_LOSS_TIMEOUT` (10s) cleanly instead of
    /// feeding `Frame::empty()`, while immediately clearing any pending non-chase buildup.
    pub fn observe_hud_hidden(&mut self, now: Instant) -> (ChaseEvent, PabloDiagSample) {
        self.health.observe(None, now);
        self.static_hint_streak = 0;
        self.activity_streak = 0;
        self.activity_miss_streak = 0;
        self.activity_since = None;
        self.prev_activity_mask = None;
        if !self.in_chase {
            self.clear_pending_start();
            return (ChaseEvent::None, self.unsampled_diag(false, PabloOutcome::RejectedHudHidden));
        }
        self.update_mid_chase_readability(None, false, false, now);
        self.handle_hud_hidden(now)
    }

    fn update_mid_chase_readability(
        &mut self,
        health: Option<LocalHealth>,
        suppressed_healthy: bool,
        glyph_suppressed: bool,
        now: Instant,
    ) {
        if !self.in_chase
            || !(self.currently_healthy_in_chase
                || (self.start_health == Some(LocalHealth::Healthy) && self.first_hit_at.is_none()))
        {
            return;
        }
        if self.health.current(now) == Some(LocalHealth::Healthy) && !glyph_suppressed {
            self.uncertain_mid_chase = false;
        }
        if health.is_none() && !suppressed_healthy {
            let since = *self.unreadable_since.get_or_insert(now);
            // Wall-clock >= 450ms gap (independent of 65ms vs 160ms poll rate so a brief
            // ~250ms hit-splash animation over the portrait never permanently wipes breakdowns!).
            if now.saturating_duration_since(since) >= Duration::from_millis(450) {
                // A wound visible after this gap cannot tell us when the player was hit.
                self.uncertain_mid_chase = true;
            }
        } else if let Some(since) = self.unreadable_since.take() {
            // Check elapsed gap at the moment readability resumes so the 450ms boundary
            // does not depend on polling phase, while still allowing confirmed Healthy to clear.
            if now.saturating_duration_since(since) >= Duration::from_millis(450)
                && !(self.health.current(now) == Some(LocalHealth::Healthy) && !glyph_suppressed)
            {
                self.uncertain_mid_chase = true;
            }
        }
    }

    fn handle_hud_hidden(&mut self, now: Instant) -> (ChaseEvent, PabloDiagSample) {
        self.hud_miss_streak = self.hud_miss_streak.saturating_add(1);
        self.static_hint_streak = 0;
        // 1-frame grace prevents a single noisy/flash frame from wiping chase-start progress!
        if self.hud_miss_streak >= 2
            || self
                .last_horn_frame
                .is_none_or(|at| now.saturating_duration_since(at) > Self::STEADY_HORNS_MAX_GAP)
        {
            self.steady_horns = None;
            self.last_continuing_at = None;
            self.first_horns_at = None;
            self.clear_horn_history();
            self.prev_was_obsession = false;
            self.moving_hits.clear();
            self.active_horn_frames = 0;
            self.unmatched_frames = 0;
            self.early_horn_hint = false;
            self.obs_bracket_history.clear();
            self.obs_wide_hits.clear();
            self.last_obs_wide_motion_at = None;
            self.obs_miss_streak = 0;
        }
        let since = *self.hud_hidden_since.get_or_insert(now);
        let horns_timed_out = self.in_chase
            && self
                .last_chase_evidence
                .is_some_and(|t| now.saturating_duration_since(t) > Self::HORN_LOSS_TIMEOUT);
        if horns_timed_out || now.saturating_duration_since(since) >= Self::HUD_HIDDEN_STOP_TIMEOUT {
            if let Some(result) = self.stop_chase(None) {
                let outcome = if horns_timed_out {
                    self.status.clear();
                    let _ = write!(&mut self.status, "Погоня завершена ({:.1}с)", result.total_sec);
                    PabloOutcome::EndedHornsLost
                } else {
                    self.status.clear();
                    let _ = write!(
                        &mut self.status,
                        "HUD скрыт — погоня остановлена ({:.1}с)",
                        result.total_sec
                    );
                    PabloOutcome::EndedHudHidden
                };
                return (ChaseEvent::Ended(result), self.unsampled_diag(false, outcome));
            }
        }
        if !self.in_chase && self.horn_left.is_some() && self.horn_right.is_some() {
            self.set_status_str("Жду HUD выжившего");
        }
        (ChaseEvent::None, self.unsampled_diag(false, PabloOutcome::RejectedHudHidden))
    }

    #[cfg(test)]
    pub fn update_with_health(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        hud_visible: bool,
        own_glyph: SurvivorHudStatus,
        now: Instant,
    ) -> (ChaseEvent, PabloDiagSample) {
        self.update_with_health_slot(frame, 0, hud_scale_pct, hud_visible, own_glyph, now)
    }

    pub fn update_with_health_slot(
        &mut self,
        frame: &Frame,
        slot: usize,
        hud_scale_pct: i32,
        hud_visible: bool,
        own_glyph: SurvivorHudStatus,
        now: Instant,
    ) -> (ChaseEvent, PabloDiagSample) {
        if !frame.is_valid() {
            // A missed DXGI present is not evidence that the horns or health disappeared.
            if self.last_horn_frame.is_none_or(|at| now.saturating_duration_since(at) > Self::STEADY_HORNS_MAX_GAP) {
                self.health.observe(None, now);
                self.steady_horns = None;
                self.last_continuing_at = None;
                self.first_horns_at = None;
                self.clear_horn_history();
                self.prev_was_obsession = false;
                self.moving_hits.clear();
                self.active_horn_frames = 0;
                self.unmatched_frames = 0;
                self.hud_miss_streak = 0;
                self.static_hint_streak = 0;
                self.early_horn_hint = false;
                self.obs_bracket_history.clear();
                self.obs_wide_hits.clear();
                self.last_obs_wide_motion_at = None;
                self.obs_miss_streak = 0;
            }
            self.set_status_str("Жду кадр игры");
            if self.in_chase && self.last_chase_evidence.is_some_and(|at| now.saturating_duration_since(at) >= Self::HORN_LOSS_TIMEOUT) {
                let result = self.stop_chase(None).unwrap();
                return (ChaseEvent::Ended(result), self.unsampled_diag(false, PabloOutcome::EndedHornsLost));
            }
            return (ChaseEvent::None, self.unsampled_diag(hud_visible, PabloOutcome::RejectedInvalidFrame));
        }
        // Changing HUD scale or local slot shifts the sampled portrait patch; reset health
        // confirmation so readings from different regions cannot fabricate a Healthy->Injured hit.
        if self
            .last_health_geometry
            .replace((slot, hud_scale_pct))
            .is_some_and(|prev| prev != (slot, hud_scale_pct))
        {
            self.health = HealthConfirmation::default();
            self.last_confirmed_healthy_at = None;
            self.recent_hit = None;
            self.currently_healthy_in_chase = false;
            self.activity_streak = 0;
            self.activity_miss_streak = 0;
            self.activity_since = None;
            self.prev_activity_mask = None;
            self.obs_bracket_history.clear();
            self.obs_wide_hits.clear();
            self.last_obs_wide_motion_at = None;
            self.obs_miss_streak = 0;
            if self.in_chase && self.start_health == Some(LocalHealth::Healthy) && self.first_hit_at.is_none() {
                self.uncertain_mid_chase = true;
            }
        }
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let horns = self.sample_own_horns_internal(frame, slot, hud_scale_pct, res_k * hud_s, hud_visible);
        // When `hud_visible == false` and we are NOT already in a chase, require very strong
        // symmetric aligned claws (`>= 0.56`) before overriding HUD visibility. This prevents
        // post-match tally animations, sacrifice/escape camera glow, or lobby UI from starting
        // a false chase while preserving muted-HUD chase detection (`>= 0.58`) and mid-chase hysteresis.
        let own_hud_visible = hud_visible || horns.is_some_and(|(left, right, aligned, aligned_cont, _, _, _)| {
            (aligned && left.min(right) >= 0.56)
                || (self.in_chase && aligned_cont && left.max(right) >= 0.44 && left.min(right) >= 0.22)
        });
        let strong_geometry = horns.is_some_and(|(left, right, aligned, _, _, _, _)| {
            aligned && left.min(right) >= 0.52
        });
        // A strong live chase marker can overlap the health glyph matcher (or linger 0.5-1.5s
        // during a mid-chase grab/hook). Keep a previously confirmed out-of-chase state (even
        // across a brief >450ms HUD blink right after a grab/down), and wait for a clean
        // post-claw sample before latching a new Dying/Unavailable transition.
        let recently_out_of_chase = self.health.stable.is_some_and(|(h, seen)| {
            h.out_of_chase() && now.saturating_duration_since(seen) <= Duration::from_secs(5)
        });
        let raw_own_glyph = own_glyph;
        let own_glyph = if strong_geometry
            && matches!(
                own_glyph,
                SurvivorHudStatus::Dying
                    | SurvivorHudStatus::Carried
                    | SurvivorHudStatus::Hooked
                    | SurvivorHudStatus::Dead
            )
            && !recently_out_of_chase
        {
            SurvivorHudStatus::Other
        } else {
            own_glyph
        };
        let glyph_suppressed = raw_own_glyph != own_glyph;
        let norm_exact = horns.is_some_and(|(_, _, _, _, _, _, exact)| exact);
        let raw_health = if own_hud_visible {
            match own_glyph {
                SurvivorHudStatus::Dying => Some(LocalHealth::Dying),
                SurvivorHudStatus::Carried | SurvivorHudStatus::Hooked | SurvivorHudStatus::Dead => {
                    Some(LocalHealth::Unavailable)
                }
                SurvivorHudStatus::Other if norm_exact => {
                    // Reuse the already-resized centered 144x144 patch (`[44..100, 44..100]`)
                    // instead of performing a second `resize_bgra`!
                    let norm = &self.scratch_norm_bgra;
                    classify_56x56_health_patch(|y| {
                        let start = ((44 + y) * 144 + 44) * 4;
                        &norm[start..start + 56 * 4]
                    })
                }
                SurvivorHudStatus::Other => local_survivor_health_slot(frame, slot, hud_scale_pct, own_glyph),
            }
        } else {
            None
        };
        // A lingering-claw suppressed Dying/Carried/Hooked/Dead glyph renders white-on-dark and
        // can masquerade as Healthy; never let it enter health confirmation or forge FirstHit,
        // but keep it distinct from an occluded hit-splash so Healthy->Dying insta-downs do not
        // trip `uncertain_mid_chase` while claws linger.
        let suppressed_healthy = glyph_suppressed && raw_health == Some(LocalHealth::Healthy);
        let health = if suppressed_healthy { None } else { raw_health };
        let changed = self.health.observe(health, now);
        if health == Some(LocalHealth::Healthy)
            && self.health.current(now) == Some(LocalHealth::Healthy)
        {
            self.last_confirmed_healthy_at = Some(now);
            if self.in_chase {
                self.currently_healthy_in_chase = true;
            }
        }
        let mut transitioned_healthy_to_injured = false;
        if let Some((confirmed, at)) = changed {
            match confirmed {
                LocalHealth::Healthy => {
                    self.recent_hit = None;
                }
                LocalHealth::Injured => {
                    let onset_anchor = (!self.in_chase)
                        .then(|| self.first_horns_at.or(self.steady_horns.map(|(first, _)| first)))
                        .flatten();
                    if let Some(seen) = self.last_confirmed_healthy_at.take() {
                        let direct = at.saturating_duration_since(seen) <= HealthConfirmation::FRESHNESS;
                        let healthy_at_onset = onset_anchor.is_some_and(|anchor| {
                            seen >= anchor
                                || anchor.saturating_duration_since(seen)
                                    <= HealthConfirmation::FRESHNESS
                        });
                        if direct || healthy_at_onset {
                            self.recent_hit = Some((at, direct));
                            transitioned_healthy_to_injured = direct;
                        }
                    }
                }
                LocalHealth::Dying | LocalHealth::Unavailable => {
                    self.last_confirmed_healthy_at = None;
                    self.recent_hit = None;
                }
            }
        }

        // Update mid-chase readability BEFORE processing `changed` so a >=450ms unreadable gap
        // ending right on the first Injured sample is detected regardless of polling phase.
        self.update_mid_chase_readability(health, suppressed_healthy, glyph_suppressed, now);

        if let Some((confirmed, at)) = changed.filter(|&(_, at)| {
            self.in_chase && self.chase_started_at.is_some_and(|started| at >= started)
        }) {
            if confirmed == LocalHealth::Dying {
                self.had_hit_or_down = true;
                let result = self.stop_chase(Some(at)).unwrap();
                self.status.clear();
                let _ = write!(&mut self.status, "Падение — погоня завершена ({:.1}с)", result.total_sec);
                return (ChaseEvent::Ended(result), self.unsampled_diag(true, PabloOutcome::EndedDown));
            }
            if confirmed == LocalHealth::Unavailable && !strong_geometry {
                // Grabbed off pallet/window/locker/gen or Moried (`Carried`/`Hooked`/`Dead` without
                // seeing `Dying` first): end the chase immediately instead of counting 10s on shoulder!
                self.had_hit_or_down = true;
                let result = self.stop_chase(None).unwrap();
                self.status.clear();
                let _ = write!(&mut self.status, "Захват/крюк — погоня завершена ({:.1}с)", result.total_sec);
                return (ChaseEvent::Ended(result), self.unsampled_diag(true, PabloOutcome::EndedDown));
            }
            if confirmed == LocalHealth::Healthy && !glyph_suppressed {
                // Confirmed Healthy after an unreadable blink proves no hit happened during the gap.
                // Guard with `!glyph_suppressed` so a lingering-claw white Dying/Carried glyph can
                // never masquerade as Healthy and clear `uncertain_mid_chase`!
                self.uncertain_mid_chase = false;
            }
            let had_prior_contact = self.had_hit_or_down;
            let was_healthy = self.currently_healthy_in_chase
                || (self.start_health == Some(LocalHealth::Healthy)
                    && !had_prior_contact
                    && self.first_hit_at.is_none());
            if confirmed == LocalHealth::Injured && (was_healthy || transitioned_healthy_to_injured) {
                self.currently_healthy_in_chase = false;
                self.had_hit_or_down = true;
                if !self.uncertain_mid_chase {
                    self.last_chase_evidence =
                        Some(self.last_chase_evidence.map_or(at, |prev| prev.max(at)));
                }
            }
            if confirmed == LocalHealth::Injured
                && self.start_health == Some(LocalHealth::Healthy)
                && !had_prior_contact
                && self.first_hit_at.is_none()
                && !self.uncertain_mid_chase
            {
                self.first_hit_at = Some(at);
                self.last_chase_evidence = Some(self.last_chase_evidence.map_or(at, |prev| prev.max(at)));
            }
        }

        // Stop the detected chase once horns have been absent for HORN_LOSS_TIMEOUT or HUD disappears for 5s.
        if !own_hud_visible {
            return self.handle_hud_hidden(now);
        }
        self.hud_hidden_since = None;
        self.hud_miss_streak = 0;
        let confirmed_health = self.health.current(now);
        let unavailable = (confirmed_health.is_some_and(LocalHealth::out_of_chase)
            && (health.is_some_and(LocalHealth::out_of_chase) || !strong_geometry))
            || (recently_out_of_chase && health.is_some_and(LocalHealth::out_of_chase));
        let activity_mask = if !unavailable {
            self.detect_local_activity_icon(frame, slot, hud_scale_pct, res_k * hud_s)
        } else {
            None
        };
        if let Some(curr_mask) = activity_mask {
            self.activity_miss_streak = 0;
            let static_lock = self.prev_activity_mask.is_some_and(|prev| {
                let mut inter = 0u32;
                let mut union = 0u32;
                for (&a, &b) in curr_mask.iter().zip(prev.iter()) {
                    inter += (a & b).count_ones();
                    union += (a | b).count_ones();
                }
                union > 0 && inter * 100 >= union * 62
            });
            self.prev_activity_mask = Some(curr_mask);
            if static_lock {
                self.activity_streak = self.activity_streak.saturating_add(1).max(2);
                self.activity_since.get_or_insert(now);
            } else {
                // First appearance (or shifted moving background): wait for a matching static lock.
                self.activity_streak = 1;
                self.activity_since = None;
            }
        } else if self.in_chase && self.activity_streak >= 2 && self.activity_miss_streak == 0 {
            // While settling onto a gen after escaping a chase, tolerate a single 65ms spark/flash
            // frame without resetting the 1.5s settle clock (still resets at 0ms when not in chase!).
            self.activity_miss_streak = 1;
        } else {
            // Reset immediately on the first non-activity frame outside chase so letting go of a
            // generator to sprint into a chase has 0ms onset delay.
            self.activity_streak = 0;
            self.activity_miss_streak = 0;
            self.activity_since = None;
            self.prev_activity_mask = None;
        }
        let activity_active = self.activity_streak >= 2;
        if activity_active && !self.in_chase {
            self.early_horn_hint = false;
            self.steady_horns = None;
            self.last_continuing_at = None;
            self.first_horns_at = None;
            self.moving_hits.clear();
            self.active_horn_frames = 0;
            self.unmatched_frames = 0;
            self.static_hint_streak = 0;
            self.obs_wide_hits.clear();
            self.last_obs_wide_motion_at = None;
        }

        let mut event = ChaseEvent::None;

        // The local portrait has its own horn regions even during a shared chase.
        if let Some((left_sc, right_sc, aligned, aligned_cont, obsession_peeled, used_rs, _)) = horns {
            // Pack the local survivor's lower horn bands (`y = 72..114`, left `1..48` + right `96..143`)
            // into a compact 3,948-byte buffer and compare against BOTH the previous frame and a lagged
            // frame (`120..360ms` earlier) so smooth 65ms fast polling always sees the full claw
            // excursion while static Obsession claws stay at ~0 motion!
            let mut curr_band = self.take_band_buf();
            let mut left_curr = 0u32;
            let mut right_curr = 0u32;
            {
                let white = if used_rs {
                    &self.scratch_rs_white
                } else {
                    &self.scratch_white
                };
                for dy in 0..LOWER_BAND_H {
                    let src_row = (72 + dy) * 144;
                    let dst_row = dy * (LOWER_BAND_SIDE_W * 2);
                    let lsrc = &white.data[src_row + 1..src_row + 48];
                    let rsrc = &white.data[src_row + 96..src_row + 143];
                    curr_band[dst_row..dst_row + LOWER_BAND_SIDE_W].copy_from_slice(lsrc);
                    curr_band[dst_row + LOWER_BAND_SIDE_W..dst_row + LOWER_BAND_SIDE_W * 2].copy_from_slice(rsrc);
                    for &v in lsrc {
                        left_curr += u32::from(v);
                    }
                    for &v in rsrc {
                        right_curr += u32::from(v);
                    }
                }
            }
            let prev_frame_dt = self.last_horn_frame.map(|at| now.saturating_duration_since(at));
            let same_mode = self.prev_was_obsession == obsession_peeled;
            let recent_prev = same_mode && prev_frame_dt.is_some_and(|dt| dt <= Self::STEADY_HORNS_MAX_GAP);
            if !same_mode {
                while let Some((_, buf)) = self.horn_history.pop() {
                    self.recycle_band(buf);
                }
            }
            let curr_active = left_curr + right_curr;
            let diff_against = |prev: &[u8; LOWER_BAND_LEN]| -> (u32, u32, u32) {
                let mut ch = 0u32;
                let mut act = 0u32;
                let mut pact = 0u32;
                for (&a, &b) in curr_band.iter().zip(prev.iter()) {
                    pact += u32::from(b);
                    act += u32::from(a.max(b));
                    ch += u32::from(a.abs_diff(b));
                }
                (ch, act, pact)
            };
            let mut active = 0u32;
            let mut prev_active = 0u32;
            let mut motion_frac = 0.0f32;
            if let Some(prev) = self.prev_horn_band.as_ref().filter(|_| recent_prev) {
                let (ch, act, pact) = diff_against(prev);
                active = act;
                prev_active = pact;
                if act > 6 * 128 {
                    motion_frac = ch as f32 / act as f32;
                }
            }
            // Lagged ~95..380ms motion check rescues slow sinusoidal claw sweeps at 60ms fast polling
            // right from Frame 2 (previously 120ms missed 100..119ms spans by milliseconds!).
            // Scan newest-to-oldest and skip idle pre-chase frames (`pact == 0`) so an older idle
            // frame NEVER blinds onset rescue!
            if recent_prev {
                for (t, lagged) in self.horn_history.iter().rev() {
                    let dt = now.saturating_duration_since(*t);
                    if dt < Duration::from_millis(95) || dt > Duration::from_millis(380) {
                        continue;
                    }
                    let (ch, act, pact) = diff_against(lagged);
                    if pact > 3 * 128 && act > 6 * 128 {
                        let lag_frac = ch as f32 / act as f32;
                        if lag_frac < 0.985 && lag_frac > motion_frac {
                            motion_frac = lag_frac;
                            active = act;
                            prev_active = pact;
                        }
                    }
                }
            }
            self.last_horn_frame = Some(now);
            self.prev_was_obsession = obsession_peeled;
            if let Some(prev) = self.prev_horn_band.replace(curr_band) {
                if same_mode {
                    self.horn_history.push((now - prev_frame_dt.unwrap_or_default(), prev));
                    let mut i = 0;
                    while i < self.horn_history.len() {
                        if now.saturating_duration_since(self.horn_history[i].0) > Self::STEADY_HORNS_MAX_GAP {
                            let (_, old) = self.horn_history.remove(i);
                            self.recycle_band(old);
                        } else {
                            i += 1;
                        }
                    }
                    while self.horn_history.len() > 6 {
                        let (_, old) = self.horn_history.remove(0);
                        self.recycle_band(old);
                    }
                } else {
                    self.recycle_band(prev);
                }
            }

            let own_min_sc = left_sc.min(right_sc);
            let own_max_sc = left_sc.max(right_sc);
            let start_blocked = unavailable || activity_active;

            // Bilateral Obsession-bracket expansion & oscillation check (catches real DBD
            // Obsession chases where the Obsession's own claws oscillate outward to span 89..106
            // rather than spawning separate outer horns).
            let mut obs_wide_moving = false;
            let mut obs_continuing = false;
            let mut obs_start: Option<Instant> = None;
            let obs_brackets = if hud_visible && !unavailable {
                self.detect_obsession_brackets()
            } else {
                None
            };
            if let Some((lx, rx, span)) = obs_brackets {
                self.obs_miss_streak = 0;
                self.obs_bracket_history.push((now, lx, rx));
                self.obs_bracket_history
                    .retain(|&(t, _, _)| now.saturating_duration_since(t) <= Duration::from_millis(850));
                if self.obs_bracket_history.len() > 20 {
                    let excess = self.obs_bracket_history.len() - 20;
                    self.obs_bracket_history.drain(0..excess);
                }
                let mut lx_min = lx;
                let mut lx_max = lx;
                let mut rx_min = rx;
                let mut rx_max = rx;
                let mut span_min = span;
                let mut span_max = span;
                let mut bracket_moved = false;
                for &(t, old_lx, old_rx) in &self.obs_bracket_history {
                    let old_span = old_rx - old_lx;
                    lx_min = lx_min.min(old_lx);
                    lx_max = lx_max.max(old_lx);
                    rx_min = rx_min.min(old_rx);
                    rx_max = rx_max.max(old_rx);
                    span_min = span_min.min(old_span);
                    span_max = span_max.max(old_span);
                    let dt = now.saturating_duration_since(t);
                    if dt >= Duration::from_millis(60)
                        && dt <= Duration::from_millis(600)
                        && span.abs_diff(old_span) >= 3
                    {
                        bracket_moved = true;
                    }
                }
                let lx_range = lx_max - lx_min;
                let rx_range = rx_max - rx_min;
                let osc_range = span_max - span_min;
                // Require BOTH sides expanded past idle (`lx <= 29 && rx >= 117`, idle ≈ `31..33, 113..115`)
                // AND BOTH sides oscillating (`lx_range >= 3 && rx_range >= 3`) so a one-sided
                // pole/grass blade sliding past an idle Obsession can NEVER false-start a chase!
                let bilateral_wide = lx <= 29 && rx >= 117 && span >= 89;
                let obs_osc_moving = !activity_active
                    && lx <= 30
                    && rx >= 116
                    && span >= 89
                    && osc_range >= 4
                    && bracket_moved
                    && lx_range >= 2
                    && rx_range >= 2;
                obs_wide_moving = !activity_active && bilateral_wide && osc_range >= 4 && bracket_moved;
                if obs_wide_moving {
                    self.obs_wide_hits.push(now);
                }
                if obs_osc_moving {
                    self.last_obs_wide_motion_at = Some(now);
                }
                self.obs_wide_hits
                    .retain(|t| now.saturating_duration_since(*t) <= Duration::from_millis(850));
                // Bound stationary `span >= 93` continuation to a short 1.3s grace window after
                // verified bilateral bracket motion so stationary background clutter can NEVER
                // keep an Obsession (or non-Obsession) chase alive indefinitely!
                const OBS_STATIONARY_GRACE: Duration = Duration::from_millis(1300);
                let obs_stationary_grace = span >= 93
                    && self
                        .last_obs_wide_motion_at
                        .is_some_and(|at| now.saturating_duration_since(at) <= OBS_STATIONARY_GRACE);
                obs_continuing = !activity_active
                    && lx <= 30
                    && rx >= 116
                    && span >= 89
                    && (obs_osc_moving || obs_stationary_grace);
                obs_start = (!self.in_chase
                    && !start_blocked
                    && obs_wide_moving
                    && self.obs_wide_hits.len() >= 2
                    && self.obs_bracket_history.len() >= 3
                    && lx_range >= 3
                    && rx_range >= 3
                    && osc_range >= 5
                    && span_max >= 91)
                    .then(|| self.obs_wide_hits.first().copied())
                    .flatten();
            } else {
                self.obs_miss_streak = self.obs_miss_streak.saturating_add(1);
                if self.obs_miss_streak >= 4 {
                    self.obs_bracket_history.clear();
                    self.obs_wide_hits.clear();
                } else {
                    self.obs_bracket_history
                        .retain(|&(t, _, _)| now.saturating_duration_since(t) <= Duration::from_millis(850));
                    self.obs_wide_hits
                        .retain(|t| now.saturating_duration_since(*t) <= Duration::from_millis(850));
                }
            }

            // Accelerate to fast 60ms polling on the very first fade-in hint of aligned claws (or
            // bilaterally expanding Obsession brackets) so onset frames land immediately!
            let obs_expanding_hint = !start_blocked
                && obs_brackets.is_some_and(|(lx, rx, span)| lx <= 29 && rx >= 117 && span >= 89);
            self.early_horn_hint = obs_expanding_hint
                || (!start_blocked && aligned && own_min_sc >= 0.24 && own_max_sc >= 0.36);
            let horns_visible = !unavailable
                && aligned
                && (own_min_sc >= 0.41 || (own_min_sc >= 0.39 && left_sc + right_sc >= 0.84));
            // One claw can blend into the portrait or background while the other
            // is clear. Confirm such starts through the same repeated motion checks.
            let start_horns_visible = !activity_active
                && (horns_visible
                    || (!unavailable && aligned && own_min_sc >= 0.31 && own_max_sc >= 0.52));
            // Continuation hysteresis: once a chase is confirmed, keep it alive across bright walls,
            // blood/wound splashes, and wide claw oscillation when sustained across consecutive frames!
            let horns_continuing = !unavailable
                && aligned_cont
                && (own_min_sc >= 0.31 || (own_max_sc >= 0.44 && own_min_sc >= 0.22));
            // Real chase horns occupy ~5-26% of the 42x47px lower horn box; cap snow+grass clutter at 38%!
            const MAX_HORN_BOX_CLUTTER: u32 = (42 * 47 * 255 * 38) / 100;
            let both_frames_have_horns = prev_active > 3 * 128
                && curr_active > 3 * 128
                && left_curr > 128
                && right_curr > 128
                && left_curr < MAX_HORN_BOX_CLUTTER
                && right_curr < MAX_HORN_BOX_CLUTTER;
            // Clear bilateral claws (`>= 0.45`) accept smooth sinusoidal motion down to `0.095`
            // (well above static Obsession's `~0.00-0.04`), while weaker single-side candidates keep `0.11`.
            let min_start_motion = if horns_visible && own_min_sc >= 0.45 { 0.095 } else { 0.11 };
            let horns_moving = start_horns_visible
                && both_frames_have_horns
                && motion_frac >= min_start_motion
                && motion_frac < 0.985;
            let continuing_moving = horns_continuing
                && both_frames_have_horns
                && motion_frac >= 0.09
                && motion_frac < 0.985;
            let continuing_pair = continuing_moving
                && self.last_continuing_at.is_some_and(|at| {
                    now > at && now.saturating_duration_since(at) <= Duration::from_millis(650)
                });
            if continuing_moving {
                self.last_continuing_at = Some(now);
            }

            self.first_horns_at = if start_horns_visible {
                self.first_horns_at.filter(|_| recent_prev && self.unmatched_frames < 2).or(Some(now))
            } else if recent_prev && self.unmatched_frames == 0 {
                self.first_horns_at
            } else {
                None
            };

            if start_horns_visible || horns_continuing {
                if !recent_prev {
                    self.active_horn_frames = 1;
                    self.moving_hits.clear();
                } else {
                    self.active_horn_frames = self.active_horn_frames.saturating_add(1);
                }
                self.unmatched_frames = 0;
            } else {
                self.unmatched_frames = self.unmatched_frames.saturating_add(1);
                if self.unmatched_frames >= 2 {
                    // Reject scattered background flukes across moving walls/foliage.
                    self.active_horn_frames = 0;
                    self.moving_hits.clear();
                    self.first_horns_at = None;
                }
            }

            if horns_moving { self.moving_hits.push(now); }
            self.moving_hits.retain(|t| now.saturating_duration_since(*t) <= Duration::from_millis(850));
            let min_steady_score = if hud_visible { 0.66 } else { 0.68 };
            let strong_pair = !activity_active && horns_visible && own_min_sc >= min_steady_score;
            self.steady_horns = if strong_pair {
                let first = self.steady_horns
                    .filter(|&(_, last)| now.saturating_duration_since(last) <= Self::STEADY_HORNS_MAX_GAP)
                    .map_or(now, |(first, _)| first);
                Some((first, now))
            } else {
                self.steady_horns.filter(|&(_, last)| horns_continuing
                    && now.saturating_duration_since(last) <= Self::STEADY_HORNS_MAX_GAP)
            };
            let steady_start = self.steady_horns.filter(|_| strong_pair)
                .map(|(first, _)| first)
                .filter(|&first| now.saturating_duration_since(first) >= Self::STEADY_HORNS_MIN_AGE);

            // If static Obsession claws hold steady without any motion for >= 6 samples, relax
            // `wants_fast_poll()` back to calm 80ms polling instead of pinning 60ms all match!
            if !self.in_chase
                && (self.early_horn_hint || self.active_horn_frames > 0)
                && !horns_moving
                && !strong_pair
                && !obs_wide_moving
                && self.moving_hits.is_empty()
                && self.obs_wide_hits.is_empty()
                && motion_frac < 0.06
            {
                self.static_hint_streak = self.static_hint_streak.saturating_add(1);
            } else if horns_moving
                || strong_pair
                || obs_wide_moving
                || !self.moving_hits.is_empty()
                || !self.obs_wide_hits.is_empty()
                || (!self.early_horn_hint && self.active_horn_frames == 0)
            {
                self.static_hint_streak = 0;
            }

            // At live 65ms polling (`dt < 110ms`), require >= 3 active horn frames alongside >= 2 moving hits!
            let min_active_frames = if prev_frame_dt.is_some_and(|dt| dt < Duration::from_millis(110)) { 3 } else { 2 };
            let outcome;
            let motion_start = (!self.in_chase
                && horns_moving
                && self.moving_hits.len() >= 2
                && self.active_horn_frames >= min_active_frames)
                .then(|| self.first_horns_at.or_else(|| self.moving_hits.first().copied()))
                .flatten();
            let start_at = [steady_start, motion_start, obs_start]
                .into_iter()
                .flatten()
                .min();
            if let Some(start_at) = start_at.filter(|_| !self.in_chase) {
                self.in_chase = true;
                self.chase_started_at = Some(start_at);
                self.last_chase_evidence = Some(now);
                self.last_strong_horns = Some(now);
                self.chase_duration_sec = 0.0;
                let onset_hit = self.recent_hit.take().filter(|&(hit_at, _)| {
                    hit_at >= start_at
                        || start_at.saturating_duration_since(hit_at)
                            <= HealthConfirmation::FRESHNESS
                });
                if let Some((hit_at, true)) = onset_hit.filter(|&(hit_at, _)| hit_at > start_at) {
                    self.start_health = Some(LocalHealth::Healthy);
                    self.first_hit_at = Some(hit_at);
                    self.currently_healthy_in_chase = false;
                    self.had_hit_or_down = true;
                } else {
                    self.start_health = confirmed_health.filter(|&h| {
                        (Some(h) == health || (h == LocalHealth::Healthy && suppressed_healthy))
                            && matches!(h, LocalHealth::Healthy | LocalHealth::Injured)
                    });
                    self.first_hit_at = None;
                    self.currently_healthy_in_chase = self.start_health == Some(LocalHealth::Healthy)
                        || (self.start_health.is_none()
                            && self.last_confirmed_healthy_at.is_some_and(|seen| {
                                seen >= start_at
                                    || start_at.saturating_duration_since(seen)
                                        <= HealthConfirmation::FRESHNESS
                            }));
                    self.had_hit_or_down = onset_hit.is_some();
                }
                self.last_ended_had_hit_or_down = false;
                self.unreadable_since = (health.is_none() && !suppressed_healthy).then_some(now);
                self.uncertain_mid_chase = false;
                event = ChaseEvent::Started;
                outcome = PabloOutcome::Started;
                self.status.clear();
                let _ = write!(&mut self.status, "CHASE! Погоня обнаружена (L:{left_sc:.2} R:{right_sc:.2})");
            } else if self.in_chase {
                // Check expiration BEFORE updating `last_chase_evidence` so a long Tab/Alt-Tab pause
                // cannot merge an expired chase with fresh horns from a later chase!
                // Also end promptly once the survivor has been continuously repairing/interacting
                // (>= 1.5s) with no chase horns (>= 1.5s) so sitting down on a gen after escaping
                // or passing a killer does not keep the live timer ticking for 10 full seconds.
                let horns_timed_out = self
                    .last_chase_evidence
                    .is_none_or(|t| now.saturating_duration_since(t) > Self::HORN_LOSS_TIMEOUT);
                let settled_on_activity = activity_active
                    && self
                        .activity_since
                        .is_some_and(|s| now.saturating_duration_since(s) >= Self::ACTIVITY_STOP_TIMEOUT)
                    && self
                        .last_chase_evidence
                        .is_none_or(|t| now.saturating_duration_since(t) >= Self::ACTIVITY_STOP_TIMEOUT);
                if horns_timed_out || settled_on_activity {
                    let result = self.stop_chase(None).unwrap();
                    self.status.clear();
                    let _ = write!(&mut self.status, "Погоня завершена ({:.1}с)", result.total_sec);
                    event = ChaseEvent::Ended(result);
                    outcome = PabloOutcome::EndedHornsLost;
                } else {
                    if activity_active {
                        // While actively on a generator/heal/totem, only strong moving bilateral
                        // chase claws may refresh chase evidence (never static/weak noise).
                        let strong_moving_on_gen = horns_visible
                            && own_min_sc >= 0.45
                            && both_frames_have_horns
                            && motion_frac >= min_start_motion
                            && motion_frac < 0.985;
                        if strong_moving_on_gen {
                            self.last_strong_horns = Some(now);
                            self.last_chase_evidence = Some(now);
                        }
                    } else if horns_visible || obs_continuing {
                        self.last_strong_horns = Some(now);
                        self.last_chase_evidence = Some(now);
                    } else if continuing_pair
                        || (horns_continuing && self.last_strong_horns
                            .is_some_and(|at| now.saturating_duration_since(at) <= Self::WEAK_HORNS_GRACE))
                    {
                        self.last_chase_evidence = Some(now);
                    }
                    if let Some(st) = self.chase_started_at {
                        self.chase_duration_sec = now.saturating_duration_since(st).as_secs_f64();
                    }
                    outcome = PabloOutcome::Continuing;
                }
            } else if unavailable || activity_active {
                outcome = PabloOutcome::RejectedSurvivorState;
            } else if !aligned && own_min_sc >= 0.40 {
                outcome = PabloOutcome::RejectedUnalignedHorns;
            } else if !start_horns_visible {
                outcome = PabloOutcome::RejectedLowHornScore;
            } else if !horns_moving && !strong_pair {
                outcome = PabloOutcome::RejectedStaticHorns;
            } else {
                outcome = PabloOutcome::WaitingMoreHits;
            }
            if !self.in_chase && event == ChaseEvent::None {
                let waiting = match outcome {
                    PabloOutcome::WaitingMoreHits => "Проверяю значки погони",
                    PabloOutcome::RejectedSurvivorState => "Погоня недоступна в текущем состоянии",
                    _ => "Жду значки погони у твоего портрета",
                };
                self.status.clear();
                let _ = write!(&mut self.status, "{waiting} (L:{left_sc:.2} R:{right_sc:.2})");
            }

            return (
                event,
                PabloDiagSample {
                    hud_visible: own_hud_visible,
                    in_chase: self.in_chase,
                    left_ncc: left_sc,
                    right_ncc: right_sc,
                    aligned,
                    active_white: active,
                    motion_frac,
                    moving_hits: self.moving_hits.len(),
                    outcome,
                },
            );
        }

        (event, self.unsampled_diag(true, PabloOutcome::RejectedMissingTemplates))
    }

    fn unsampled_diag(&self, hud_visible: bool, outcome: PabloOutcome) -> PabloDiagSample {
        PabloDiagSample {
            hud_visible,
            in_chase: self.in_chase,
            left_ncc: 0.0,
            right_ncc: 0.0,
            aligned: false,
            active_white: 0,
            motion_frac: 0.0,
            moving_hits: self.moving_hits.len(),
            outcome,
        }
    }
}
