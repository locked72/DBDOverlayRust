use std::path::Path;
use std::time::{Duration, Instant};

use crate::capture::Frame;
use crate::diag_log::{PabloDiagSample, PabloOutcome};
use crate::ds_tracker::{SurvivorHudStatus, REF_PORTRAIT_X, REF_PORTRAIT_Y};
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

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

pub(super) fn local_survivor_health(frame: &Frame, hud_scale_pct: i32, glyph: SurvivorHudStatus) -> Option<LocalHealth> {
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
    let cy = frame.hud_y_px(REF_PORTRAIT_Y[0], hud_scale_pct).round() as i32;
    let half = (CENTER as f32 * k).round().max(8.0) as i32;
    let patch = frame.crop(cx - half, cy - half, half * 2, half * 2);
    if patch.width as i32 != half * 2 || patch.height as i32 != half * 2 || !patch.is_valid() {
        return None;
    }
    let patch = if half == CENTER { patch } else { resize_bgra(&patch, SIZE as u32, SIZE as u32) };
    let mut red = [[false; SIZE]; SIZE];
    let mut bright = [[false; SIZE]; SIZE];
    let mut reds = 0;
    let mut dark_pixels = 0;
    let mut light_pixels = 0;
    for (y, row) in patch.rows().enumerate() {
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            let [b, g, r, _] = [pixel[0], pixel[1], pixel[2], pixel[3]];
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
                    if (3..SIZE as i32 - 3).contains(&y) && bright[y as usize][x]
                        && [-3, -2, -1, 1, 2, 3].into_iter().any(|dy| red[(y + dy) as usize][x])
                    {
                        *columns += 1;
                    }
                }
                strongest = strongest.max(*columns);
            }
            for (i, &columns) in support.iter().enumerate() {
                if columns >= 23 && support.iter().enumerate().any(|(j, &other)| {
                    (6..=12).contains(&i.abs_diff(j)) && other >= 10
                }) {
                    return Some(LocalHealth::Injured);
                }
            }
        }
    }
    (strongest < 12 && reds < 900 && dark_pixels >= 45 && light_pixels >= 45)
        .then_some(LocalHealth::Healthy)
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

pub struct ChaseDetector {
    horn_left: Option<NccTemplate>,
    horn_right: Option<NccTemplate>,
    prev_horn_white: Option<Vec<u8>>,
    horn_history: Vec<(Instant, Vec<u8>)>,
    scratch_bg_sum: Vec<u32>,
    scratch_bg_cnt: Vec<u32>,
    scratch_val_map: Vec<u8>,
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
    steady_horns: Option<(Instant, Instant)>,
    last_horn_frame: Option<Instant>,
    pub status: String,
    pub(super) hud_hidden_since: Option<Instant>,
    health: HealthConfirmation,
    pub(super) start_health: Option<LocalHealth>,
    unreadable_since: Option<Instant>,
    uncertain_mid_chase: bool,
    pub(super) first_hit_at: Option<Instant>,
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
            prev_horn_white: None,
            horn_history: Vec::new(),
            scratch_bg_sum: vec![0u32; 145 * 145],
            scratch_bg_cnt: vec![0u32; 145 * 145],
            scratch_val_map: vec![0u8; 144 * 144],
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
            steady_horns: None,
            last_horn_frame: None,
            status,
            hud_hidden_since: None,
            health: HealthConfirmation::default(),
            start_health: None,
            unreadable_since: None,
            uncertain_mid_chase: false,
            first_hit_at: None,
        }
    }

    pub fn wants_fast_poll(&self) -> bool {
        self.in_chase
            || self.active_horn_frames > 0
            || self.steady_horns.is_some()
            || !self.moving_hits.is_empty()
    }

    pub fn reset(&mut self) -> Option<ChaseResult> {
        let result = self.stop_chase(None);
        self.hud_hidden_since = None;
        self.hud_miss_streak = 0;
        self.health = HealthConfirmation::default();
        if self.horn_left.is_some() && self.horn_right.is_some() {
            self.status = "Детектор погони готов".into();
        }
        result
    }

    fn stop_chase(&mut self, down_at: Option<Instant>) -> Option<ChaseResult> {
        let result = if self.in_chase {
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
        self.steady_horns = None;
        self.last_horn_frame = None;
        self.prev_horn_white = None;
        self.horn_history.clear();
        self.prev_was_obsession = false;
        self.start_health = None;
        self.unreadable_since = None;
        self.uncertain_mid_chase = false;
        self.first_hit_at = None;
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

    pub(super) fn sample_own_horns(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        k: f32,
    ) -> Option<(f32, f32, bool, bool, bool, GrayImage)> {
        let left = self.horn_left.as_ref()?;
        let right = self.horn_right.as_ref()?;
        let reach = (72.0 * k).round().max(20.0) as i32;
        let cx = (REF_PORTRAIT_X * k).round() as i32;
        let cy = frame.hud_y_px(REF_PORTRAIT_Y[0], hud_scale_pct).round() as i32;
        let patch = frame.crop(cx - reach, cy - reach, reach * 2, reach * 2);
        if !patch.is_valid() { return None; }
        let norm = resize_bgra(&patch, 144, 144);

        // Portrait-masked dual-scale integral contrast (`43x43` + `25x25`, EXCLUDING the inner
        // survivor portrait `r < 36` so its dark shadow can NEVER drag down local means on sunlit
        // maps like Dead Sands and invert the horn mask!) plus relative dark-outline ray rescue.
        self.scratch_bg_sum.resize(145 * 145, 0);
        self.scratch_bg_cnt.resize(145 * 145, 0);
        self.scratch_val_map.resize(144 * 144, 0);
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
        for (y, row) in norm.rows().enumerate() {
            let dy = y as i32 - 72;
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

        let bounds = [
            (Self::HORN_X[0], Self::OUTWARD_X_MARGIN, Self::INWARD_X_MARGIN, left.width as i32),
            (Self::HORN_X[1], Self::INWARD_X_MARGIN, Self::OUTWARD_X_MARGIN, right.width as i32),
        ];
        let build_white_mask = |max_sat: u8, min_val: u8, bright_sat: u8, bright_val: u8, count_rs_extra: bool| -> (GrayImage, [u32; 2], [u32; 2]) {
            let mut white = GrayImage::new(144, 144);
            let mut nonzero = [0u32; 2];
            let mut rs_extra = [0u32; 2];
            for y in Self::HORN_TOP..Self::HORN_CUT {
                let top43 = y.saturating_sub(21) as usize;
                let bot43 = (y + 22).min(144) as usize;
                let top25 = y.saturating_sub(12) as usize;
                let bot25 = (y + 13).min(144) as usize;
                let dy = y as i32 - 72;
                for (side_idx, &(origin, left_pad, right_pad, tpl_w)) in bounds.iter().enumerate() {
                    let search_left = (origin - left_pad).max(0) as u32;
                    let search_right = (origin + tpl_w + right_pad).min(144) as u32;
                    for x in search_left..search_right {
                        let dx = x as i32 - 72;
                        // Mask out inner portrait + Ghost Face stalk / inner hexagon ring (`r < 38`)
                        // AND the start of the local survivor's nickname (`x >= 133, y = 74..94`),
                        // preserving outer Obsession chase horns at `x = 112..131`!
                        if dx * dx + dy * dy < Self::PORTRAIT_RING_MASK_R2
                            || (x >= 133 && (74..=94).contains(&y))
                        {
                            continue;
                        }
                        let (b, g, r) = norm.pixel_bgr(x, y);
                        let (sat, value) = bgr_sv(b, g, r);
                        let in_pass = sat < max_sat && value > min_val;
                        let in_rs_only = count_rs_extra && !in_pass && sat < 148 && value > 92;
                        if !in_pass && !in_rs_only { continue; }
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
                            if contrast > 0 || (eff_bg >= 155 && sat <= 118 && value >= 152) {
                                rs_extra[side_idx] += 1;
                            }
                            continue;
                        }
                        if contrast < 28 && eff_bg >= 155 {
                            if sat <= bright_sat && value >= bright_val {
                                let ix = x as i32;
                                let iy = y as i32;
                                let enclosed = (has_dark_ray(ix, iy, -1, 0, value, eff_bg) && has_dark_ray(ix, iy, 1, 0, value, eff_bg))
                                    || (has_dark_ray(ix, iy, 0, -1, value, eff_bg) && has_dark_ray(ix, iy, 0, 1, value, eff_bg))
                                    || (has_dark_ray(ix, iy, -1, -1, value, eff_bg) && has_dark_ray(ix, iy, 1, 1, value, eff_bg))
                                    || (has_dark_ray(ix, iy, -1, 1, value, eff_bg) && has_dark_ray(ix, iy, 1, -1, value, eff_bg));
                                if enclosed {
                                    contrast = contrast.max(36);
                                }
                            } else if count_rs_extra && sat <= 118 && value >= 152 {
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
            (white, nonzero, rs_extra)
        };

        let eval_mask = |white: &GrayImage, nonzero: [u32; 2]| {
            let locate = |side_idx: usize, origin: i32, x_min: i32, x_max: i32, template: &NccTemplate| {
                // Skip full GrayIntegral + sliding-window NCC on empty horn strips (<10 contrasting pixels).
                if nonzero[side_idx] < 10 {
                    return (0.0f32, 0i32, 0i32);
                }
                let ym = Self::SEARCH_Y_MARGIN;
                let crop_x = (origin + x_min).max(0);
                let actual_x_min = crop_x - origin;
                let crop_w = (origin + template.width as i32 + x_max).min(144) - crop_x;
                let crop = white.crop(
                    crop_x,
                    Self::HORN_Y - ym,
                    crop_w,
                    template.height as i32 + 2 * ym,
                );
                let (score, x, y) = match_template_ncc(&crop, template, 1);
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
        let (white, stock_nz, rs_extra) = build_white_mask(92, 102, 68, 160, true);
        let (ls, rs, aligned, aligned_cont) = eval_mask(&white, stock_nz);
        // ReShade warm/cool LUT fallback: skip completely when widened thresholds add <6 contrasting
        // pixels or either side still cannot form a bilateral claw (<12 pixels), avoiding 2x NCC work
        // on every non-chase stock DBD frame while keeping 100% identical ReShade detection!
        let worth_reshade = (!aligned || ls.min(rs) < 0.42)
            && (rs_extra[0] >= 6 || rs_extra[1] >= 6)
            && (stock_nz[0] + rs_extra[0] >= 12)
            && (stock_nz[1] + rs_extra[1] >= 12);
        if worth_reshade {
            let (rs_white, rs_nz, _) = build_white_mask(148, 92, 118, 152, false);
            let (rls, rrs, r_aligned, r_aligned_cont) = eval_mask(&rs_white, rs_nz);
            let r_min = rls.min(rrs);
            let s_min = ls.min(rs);
            let clearly_better = (!aligned && r_min >= 0.36)
                || (r_min >= 0.36 && (r_min > s_min + 0.04 || (rls + rrs > ls + rs + 0.08 && r_min >= s_min)));
            if r_aligned && clearly_better {
                return Some((rls, rrs, r_aligned, r_aligned_cont, false, rs_white));
            }
        }
        Some((ls, rs, aligned, aligned_cont, false, white))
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

    pub fn update_with_health(
        &mut self,
        frame: &Frame,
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
                self.prev_horn_white = None;
                self.horn_history.clear();
                self.prev_was_obsession = false;
                self.moving_hits.clear();
                self.active_horn_frames = 0;
                self.unmatched_frames = 0;
                self.hud_miss_streak = 0;
            }
            self.status = "Жду кадр игры".into();
            if self.in_chase && self.last_chase_evidence.is_some_and(|at| now.saturating_duration_since(at) >= Self::HORN_LOSS_TIMEOUT) {
                let result = self.stop_chase(None).unwrap();
                return (ChaseEvent::Ended(result), self.unsampled_diag(false, PabloOutcome::EndedHornsLost));
            }
            return (ChaseEvent::None, self.unsampled_diag(hud_visible, PabloOutcome::RejectedInvalidFrame));
        }
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let horns = self.sample_own_horns(frame, hud_scale_pct, res_k * hud_s);
        // A strong, aligned pair at the local survivor's slot (or continuing horns mid-chase) is itself HUD evidence.
        // The generic HUD check looks for nicknames and can miss muted or obscured text.
        let own_hud_visible = hud_visible || horns.as_ref().is_some_and(|&(left, right, aligned, aligned_cont, _, _)| {
            (aligned && (left.min(right) >= 0.42 || (left.min(right) >= 0.34 && left.max(right) >= 0.54)))
                || (self.in_chase && aligned_cont && left.max(right) >= 0.44 && left.min(right) >= 0.22)
        });
        let strong_geometry = horns.as_ref().is_some_and(|&(left, right, aligned, _, _, _)| {
            aligned && left.min(right) >= 0.52
        });
        // A strong live chase marker can overlap the health glyph matcher (or linger 0.5-1.5s
        // during a mid-chase grab/hook). Keep a previously confirmed out-of-chase state, but
        // wait for a clean post-claw sample before latching Dying/Unavailable so `health.observe`
        // does not swallow the one-shot Unavailable transition while `strong_geometry == true`!
        let own_glyph = if strong_geometry
            && matches!(
                own_glyph,
                SurvivorHudStatus::Dying
                    | SurvivorHudStatus::Carried
                    | SurvivorHudStatus::Hooked
                    | SurvivorHudStatus::Dead
            )
            && self.health.current(now).is_none_or(|h| !h.out_of_chase())
        {
            SurvivorHudStatus::Other
        } else {
            own_glyph
        };
        let health = if own_hud_visible { local_survivor_health(frame, hud_scale_pct, own_glyph) } else { None };
        let changed = self.health.observe(health, now);

        if let Some((confirmed, at)) = changed.filter(|&(_, at)| {
            self.in_chase && self.chase_started_at.is_some_and(|started| at >= started)
        }) {
            if confirmed == LocalHealth::Dying {
                let result = self.stop_chase(Some(at)).unwrap();
                self.status = format!("Падение — погоня завершена ({:.1}с)", result.total_sec);
                return (ChaseEvent::Ended(result), self.unsampled_diag(true, PabloOutcome::EndedDown));
            }
            if confirmed == LocalHealth::Unavailable && !strong_geometry {
                // Grabbed off pallet/window/locker/gen or Moried (`Carried`/`Hooked`/`Dead` without
                // seeing `Dying` first): end the chase immediately instead of counting 10s on shoulder!
                let result = self.stop_chase(None).unwrap();
                self.status = format!("Захват/крюк — погоня завершена ({:.1}с)", result.total_sec);
                return (ChaseEvent::Ended(result), self.unsampled_diag(true, PabloOutcome::EndedDown));
            }
            if confirmed == LocalHealth::Healthy {
                // Confirmed Healthy after an unreadable blink proves no hit happened during the gap.
                self.uncertain_mid_chase = false;
            }
            if confirmed == LocalHealth::Injured
                && self.start_health == Some(LocalHealth::Healthy)
                && self.first_hit_at.is_none()
                && !self.uncertain_mid_chase
            {
                self.first_hit_at = Some(at);
                self.last_chase_evidence = Some(self.last_chase_evidence.map_or(at, |prev| prev.max(at)));
            }
        }

        if self.in_chase && self.start_health == Some(LocalHealth::Healthy) && self.first_hit_at.is_none() {
            if self.health.current(now) == Some(LocalHealth::Healthy) {
                self.uncertain_mid_chase = false;
            }
            if health.is_none() {
                let since = *self.unreadable_since.get_or_insert(now);
                // Wall-clock >= 450ms gap (independent of 65ms vs 160ms poll rate so a brief
                // ~250ms hit-splash animation over the portrait never permanently wipes breakdowns!).
                if now.saturating_duration_since(since) >= Duration::from_millis(450) {
                    // A wound visible after this gap cannot tell us when the player was hit.
                    self.uncertain_mid_chase = true;
                }
            } else {
                self.unreadable_since = None;
            }
        }

        // Stop the detected chase once horns have been absent for HORN_LOSS_TIMEOUT or HUD disappears for 5s.
        if !own_hud_visible {
            self.hud_miss_streak = self.hud_miss_streak.saturating_add(1);
            // 1-frame grace prevents a single noisy/flash frame from wiping chase-start progress!
            if self.hud_miss_streak >= 2
                || self.last_horn_frame.is_none_or(|at| now.saturating_duration_since(at) > Self::STEADY_HORNS_MAX_GAP)
            {
                self.steady_horns = None;
                self.last_continuing_at = None;
                self.first_horns_at = None;
                self.prev_horn_white = None;
                self.horn_history.clear();
                self.prev_was_obsession = false;
                self.moving_hits.clear();
                self.active_horn_frames = 0;
                self.unmatched_frames = 0;
            }
            let since = *self.hud_hidden_since.get_or_insert(now);
            let horns_timed_out = self.in_chase
                && self
                    .last_chase_evidence
                    .is_some_and(|t| now.saturating_duration_since(t) > Self::HORN_LOSS_TIMEOUT);
            if horns_timed_out || now.saturating_duration_since(since) >= Self::HUD_HIDDEN_STOP_TIMEOUT {
                if let Some(result) = self.stop_chase(None) {
                    let outcome = if horns_timed_out {
                        self.status = format!("Погоня завершена ({:.1}с)", result.total_sec);
                        PabloOutcome::EndedHornsLost
                    } else {
                        self.status = format!("HUD скрыт — погоня остановлена ({:.1}с)", result.total_sec);
                        PabloOutcome::EndedHudHidden
                    };
                    return (ChaseEvent::Ended(result), self.unsampled_diag(false, outcome));
                }
            }
            if !self.in_chase && self.horn_left.is_some() && self.horn_right.is_some() {
                self.status = "Жду HUD выжившего".into();
            }
            return (ChaseEvent::None, self.unsampled_diag(false, PabloOutcome::RejectedHudHidden));
        }
        self.hud_hidden_since = None;
        self.hud_miss_streak = 0;
        let confirmed_health = self.health.current(now);
        let unavailable = confirmed_health.is_some_and(LocalHealth::out_of_chase)
            && (health.is_some_and(LocalHealth::out_of_chase) || !strong_geometry);

        let mut event = ChaseEvent::None;

        // The local portrait has its own horn regions even during a shared chase.
        if let Some((left_sc, right_sc, aligned, aligned_cont, obsession_peeled, white)) = horns {
            // Compare the local survivor's lower horn bands (`y = 72..114`) against BOTH the
            // previous frame and a lagged frame (`120..360ms` earlier) so smooth 65ms fast polling
            // always sees the full claw excursion while static Obsession claws stay at ~0 motion!
            let mut left_curr = 0u32;
            let mut right_curr = 0u32;
            let prev_frame_dt = self.last_horn_frame.map(|at| now.saturating_duration_since(at));
            let same_mode = self.prev_was_obsession == obsession_peeled;
            let recent_prev = same_mode && prev_frame_dt.is_some_and(|dt| dt <= Self::STEADY_HORNS_MAX_GAP);
            if !same_mode {
                self.horn_history.clear();
            }
            for y in 72usize..114usize {
                let row = y * 144;
                for x in 1usize..48usize {
                    left_curr += u32::from(white.data[row + x]);
                }
                for x in 96usize..143usize {
                    right_curr += u32::from(white.data[row + x]);
                }
            }
            let curr_active = left_curr + right_curr;
            let diff_against = |prev: &[u8]| -> (u32, u32, u32) {
                let mut ch = 0u32;
                let mut act = 0u32;
                let mut pact = 0u32;
                for y in 72usize..114usize {
                    let row = y * 144;
                    for &(x0, x1) in &[(1usize, 48usize), (96usize, 143usize)] {
                        for x in x0..x1 {
                            let i = row + x;
                            let a = white.data[i];
                            let b = prev[i];
                            pact += u32::from(b);
                            act += u32::from(a.max(b));
                            ch += u32::from(a.abs_diff(b));
                        }
                    }
                }
                (ch, act, pact)
            };
            let mut active = 0u32;
            let mut prev_active = 0u32;
            let mut motion_frac = 0.0f32;
            if let Some(prev) = self.prev_horn_white.as_ref().filter(|_| recent_prev) {
                let (ch, act, pact) = diff_against(prev);
                active = act;
                prev_active = pact;
                if act > 6 * 128 {
                    motion_frac = ch as f32 / act as f32;
                }
            }
            // Lagged ~120..360ms motion check rescues slow sinusoidal claw sweeps at 65ms fast polling.
            // Scan newest-to-oldest across all frames in [120, 360]ms and skip idle pre-chase frames
            // (`pact == 0`) so an older idle frame NEVER blinds onset rescue!
            if recent_prev {
                for (t, lagged) in self.horn_history.iter().rev() {
                    let dt = now.saturating_duration_since(*t);
                    if dt < Duration::from_millis(120) || dt > Duration::from_millis(360) {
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
            if let Some(prev) = self.prev_horn_white.replace(white.data) {
                if same_mode {
                    self.horn_history.push((now - prev_frame_dt.unwrap_or_default(), prev));
                    self.horn_history.retain(|(t, _)| now.saturating_duration_since(*t) <= Self::STEADY_HORNS_MAX_GAP);
                    while self.horn_history.len() > 6 {
                        self.horn_history.remove(0);
                    }
                }
            }

            let own_min_sc = left_sc.min(right_sc);
            let own_max_sc = left_sc.max(right_sc);
            let horns_visible = !unavailable
                && aligned
                && (own_min_sc >= 0.41 || (own_min_sc >= 0.39 && left_sc + right_sc >= 0.84));
            // One claw can blend into the portrait or background while the other
            // is clear. Confirm such starts through the same repeated motion checks.
            let start_horns_visible = horns_visible
                || (!unavailable && aligned && own_min_sc >= 0.31 && own_max_sc >= 0.52);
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
            let horns_moving = start_horns_visible
                && both_frames_have_horns
                && motion_frac >= 0.11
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
            let strong_pair = horns_visible && own_min_sc >= min_steady_score;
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

            // At live 65ms polling (`dt < 110ms`), require >= 3 active horn frames alongside >= 2 moving hits!
            let min_active_frames = if prev_frame_dt.is_some_and(|dt| dt < Duration::from_millis(110)) { 3 } else { 2 };
            let outcome;
            let mut start_at = steady_start;
            if !self.in_chase && start_at.is_none() && horns_moving
                && self.moving_hits.len() >= 2
                && self.active_horn_frames >= min_active_frames
            {
                start_at = self.first_horns_at.or_else(|| self.moving_hits.first().copied());
            }
            if let Some(start_at) = start_at.filter(|_| !self.in_chase) {
                self.in_chase = true;
                self.chase_started_at = Some(start_at);
                self.last_chase_evidence = Some(now);
                self.last_strong_horns = Some(now);
                self.chase_duration_sec = 0.0;
                self.start_health = confirmed_health
                    .filter(|&h| Some(h) == health && matches!(h, LocalHealth::Healthy | LocalHealth::Injured));
                self.unreadable_since = None;
                self.uncertain_mid_chase = false;
                self.first_hit_at = None;
                event = ChaseEvent::Started;
                outcome = PabloOutcome::Started;
                self.status = format!("CHASE! Погоня обнаружена (L:{:.2} R:{:.2})", left_sc, right_sc);
            } else if self.in_chase {
                if horns_visible {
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
                let gone = self
                    .last_chase_evidence
                    .is_none_or(|t| now.saturating_duration_since(t) > Self::HORN_LOSS_TIMEOUT);
                if gone {
                    let result = self.stop_chase(None).unwrap();
                    self.status = format!("Погоня завершена ({:.1}с)", result.total_sec);
                    event = ChaseEvent::Ended(result);
                    outcome = PabloOutcome::EndedHornsLost;
                } else {
                    outcome = PabloOutcome::Continuing;
                }
            } else if unavailable {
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
                self.status = format!("{waiting} (L:{left_sc:.2} R:{right_sc:.2})");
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
