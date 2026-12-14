use std::path::Path;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::capture::Frame;
use crate::config::Config;
use crate::diag_log::{PabloDiagSample, PabloOutcome};

use crate::ds_tracker::{SurvivorHudStatus, REF_HEIGHT, REF_PORTRAIT_X, REF_PORTRAIT_Y};
use crate::onevone::{accent, OneVOneLogic};
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, measure_text, stroke_round_rect, TextAlign};
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChaseEvent {
    None,
    Started,
    Ended(ChaseResult),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChaseResult {
    pub total_sec: f64,
    pub breakdown: Option<ChaseBreakdown>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChaseBreakdown {
    FirstHit { before_sec: f64, after_sec: f64 },
    Down,
}

impl ChaseResult {
    fn elapsed(total_sec: f64) -> Self {
        Self { total_sec, breakdown: None }
    }

    #[allow(dead_code)]
    pub fn breakdown_label(self, show_ms: bool) -> Option<String> {
        self.breakdown_label_lang(show_ms, crate::config::UiLang::Ru)
    }

    pub fn breakdown_label_lang(self, show_ms: bool, lang: crate::config::UiLang) -> Option<String> {
        let time = |seconds| OneVOneLogic::format_time(seconds, show_ms);
        Some(match self.breakdown? {
            ChaseBreakdown::FirstHit { before_sec, after_sec } => {
                if lang.is_en() {
                    format!("Before hit {} · After hit {}", time(before_sec), time(after_sec))
                } else {
                    format!("До удара {} · После удара {}", time(before_sec), time(after_sec))
                }
            }
            ChaseBreakdown::Down => {
                if lang.is_en() {
                    format!("To down {}", time(self.total_sec))
                } else {
                    format!("До падения {}", time(self.total_sec))
                }
            }
        })
    }
}

/// Tracks manual or detected chases for the pablo tab.
/// Automatically starts when YOUR chase begins, stops when YOUR chase ends, and keeps up to 3 recent chases.
pub struct ChaseTimerState {
    pub running: bool,
    started_at: Option<Instant>,
    automatic: bool,
    last_result: ChaseResult,
    pub history: Vec<ChaseResult>, // newest first, max 3 entries
}

impl ChaseTimerState {
    pub fn new() -> Self {
        Self {
            running: false,
            started_at: None,
            automatic: false,
            last_result: ChaseResult::elapsed(0.0),
            history: Vec::new(),
        }
    }

    pub fn current_sec(&self) -> f64 {
        if self.running {
            self.started_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0)
        } else {
            self.last_result.total_sec
        }
    }

    #[cfg(test)]
    pub fn on_chase_started(&mut self) -> bool {
        self.on_chase_started_at(Instant::now())
    }

    pub fn on_chase_started_at(&mut self, at: Instant) -> bool {
        self.start(true, at)
    }

    fn start(&mut self, automatic: bool, at: Instant) -> bool {
        if self.running {
            return false;
        }
        self.running = true;
        self.automatic = automatic;
        self.started_at = Some(at);
        true
    }

    pub fn on_chase_ended(&mut self) -> bool {
        self.automatic && self.finish()
    }

    pub fn on_chase_ended_after(&mut self, result: ChaseResult) -> bool {
        if !self.automatic || !self.running {
            return false;
        }
        if result.total_sec.is_finite() && result.total_sec >= 0.0 {
            self.finish_with_result(result)
        } else {
            self.finish()
        }
    }

    pub fn finish(&mut self) -> bool {
        if !self.running {
            return false;
        }
        let dur = self
            .started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        self.finish_with_result(ChaseResult::elapsed(dur))
    }

    fn finish_with_result(&mut self, result: ChaseResult) -> bool {
        if !self.running {
            return false;
        }
        self.running = false;
        self.automatic = false;
        self.started_at = None;
        if result.total_sec >= 1.5 || result.breakdown.is_some() {
            self.last_result = result;
            self.history.insert(0, result);
            self.history.truncate(3);
        } else {
            // Rejected <1.5s false start: never display bogus `0:00.44` readout!
            self.last_result = ChaseResult::elapsed(0.0);
        }
        true
    }

    pub fn toggle_manual(&mut self) {
        if self.running {
            self.finish();
        } else {
            self.start(false, Instant::now());
        }
    }

    pub fn clear_history(&mut self) {
        self.last_result = ChaseResult::elapsed(0.0);
        self.history.clear();
    }

    pub fn has_recorded_data(&self) -> bool {
        self.last_result.total_sec > 0.0
            || self.last_result.breakdown.is_some()
            || !self.history.is_empty()
    }

    pub fn last_breakdown_label(&self, show_ms: bool) -> Option<String> {
        self.last_breakdown_label_lang(show_ms, crate::config::UiLang::Ru)
    }

    pub fn last_breakdown_label_lang(&self, show_ms: bool, lang: crate::config::UiLang) -> Option<String> {
        if self.running { None } else { self.last_result.breakdown_label_lang(show_ms, lang) }
    }
}

/// Renders the pablo chase overlay.
/// Left box = single live chase timer (big readable digits), Right box = up to 3 recent chases history.
pub fn render_chase_timer_overlay(cfg: &Config, ct: &ChaseTimerState) -> Pixmap {
    let scale = (cfg.chase_timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let base_w = 430.0f32;
    let base_h = 114.0f32;
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

    let acc = accent(cfg.accent_index);
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let s = |v: f32| v * scale;
    let glass = cfg.ui_theme.is_glass();
    let radius = if glass { 15.0 } else { 10.0 };

    if glass {
        glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius));
    } else {
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), [14, 16, 22, 238]);
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(1.5), [44, 50, 66, 255]);
        let top_bar_col = if ct.running { [16, 185, 129, 255] } else { [acc.c1[0], acc.c1[1], acc.c1[2], 255] };
        fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), top_bar_col);
    }

    // LEFT: Single Live Chase Timer Card
    let lx = s(11.0);
    let lw = s(248.0);
    let card_h = s(base_h - 22.0);
    if !glass {
        let left_bg = if ct.running { [22, 30, 38, 255] } else { [19, 22, 30, 255] };
        let left_border = if ct.running { [16, 185, 129, 255] } else { [42, 48, 64, 255] };
        fill_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(8.0), left_bg);
        stroke_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(8.0), if ct.running { s(1.8) } else { s(1.0) }, left_border);
    }

    let chase_title = match (cfg.ui_lang, glass) {
        (crate::config::UiLang::Ru, true) => "Погоня",
        (crate::config::UiLang::Ru, false) => "ПОГОНЯ",
        (crate::config::UiLang::En, true) => "Chase",
        (crate::config::UiLang::En, false) => "CHASE",
    };
    draw_text(&mut pm, &fb.ui_bold, chase_title, lx + s(14.0), s(17.0), s(120.0), s(17.0), [186, 194, 212, 255], TextAlign::Left, false);

    let (badge_txt, badge_col) = if ct.running {
        (cfg.ui_lang.t("ИДЁТ", "LIVE"), if glass { [159, 221, 197, 255] } else { [16, 185, 129, 255] })
    } else {
        (cfg.ui_lang.t("ЖДЁТ", "IDLE"), [135, 145, 165, 255])
    };
    let bx = lx + lw - s(66.0);
    fill_round_rect(&mut pm, bx, s(16.0), s(54.0), s(20.0), s(5.0), [badge_col[0], badge_col[1], badge_col[2], 45]);
    draw_text(&mut pm, &fb.ui_bold, badge_txt, bx, s(18.5), s(54.0), s(13.0), badge_col, TextAlign::Center, false);

    let t_str = OneVOneLogic::format_time(ct.current_sec(), cfg.timer_show_ms);
    let t_col = if ct.running { [255, 255, 255, 255] } else { [218, 224, 238, 255] };
    let breakdown = ct.last_breakdown_label_lang(cfg.timer_show_ms, cfg.ui_lang);
    let time_y = if breakdown.is_some() { 34.0 } else { 44.0 };
    draw_text(&mut pm, digit_font, &t_str, lx + s(6.0), s(time_y), lw - s(12.0), s(42.0), t_col, TextAlign::Center, true);
    if let Some(label) = breakdown {
        let max_label_w = lw - s(12.0);
        let mut label_px = s(13.0);
        let natural_w = measure_text(&fb.ui_bold, &label, label_px);
        if natural_w > max_label_w && natural_w > 0.0 {
            // Shrink slightly when milliseconds are shown so "После удара 0:17.00" is never ellipsized.
            label_px = (label_px * ((max_label_w - s(2.0)).max(1.0) / natural_w)).max(s(9.5));
        }
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &label,
            lx + s(6.0),
            s(80.0),
            max_label_w,
            label_px,
            [202, 214, 233, 255],
            TextAlign::Center,
            false,
        );
    }

    // RIGHT: Recent 3 Chases History Card
    let rx = s(267.0);
    let rw = s(152.0);
    if glass {
        fill_round_rect(&mut pm, rx, s(11.0), s(1.0), card_h, s(0.5), [211, 224, 255, 52]);
    } else {
        fill_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), [18, 21, 29, 255]);
        stroke_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), s(1.0), [38, 43, 58, 255]);
    }

    draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("ИСТОРИЯ", "HISTORY"), rx + s(8.0), s(15.0), rw - s(16.0), s(13.0), [138, 146, 166, 255], TextAlign::Center, false);

    for i in 0..3 {
        let ry = s(34.0 + i as f32 * 21.5);
        let idx_col = [110, 118, 138, 255];
        draw_text(&mut pm, &fb.ui_bold, &format!("#{}", i + 1), rx + s(12.0), ry + s(1.5), s(26.0), s(14.5), idx_col, TextAlign::Left, false);
        if let Some(result) = ct.history.get(i) {
            let h_str = OneVOneLogic::format_time(result.total_sec, cfg.timer_show_ms);
            let h_col = if i == 0 { [238, 242, 252, 255] } else { [172, 180, 198, 255] };
            draw_text(&mut pm, digit_font, &h_str, rx + s(38.0), ry, rw - s(48.0), s(17.5), h_col, TextAlign::Right, false);
        } else {
            draw_text(&mut pm, &fb.ui_regular, "—", rx + s(38.0), ry + s(1.0), rw - s(48.0), s(15.0), [86, 92, 110, 255], TextAlign::Right, false);
        }
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Exact DBD bottom-anchored HUD Y formula (matches `ds_tracker.rs` and `teammate_perks.rs` at 70%..100% HUD scale!)
fn hud_y_px(ref_y: f32, frame_h: f32, hud_scale_pct: i32) -> f32 {
    let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let res_k = frame_h / REF_HEIGHT;
    (1075.0 - hud_s * (1075.0 - ref_y)) * res_k
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LocalHealth {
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

fn local_survivor_health(frame: &Frame, hud_scale_pct: i32, glyph: SurvivorHudStatus) -> Option<LocalHealth> {
    match glyph {
        SurvivorHudStatus::Dying => return Some(LocalHealth::Dying),
        SurvivorHudStatus::Carried | SurvivorHudStatus::Hooked | SurvivorHudStatus::Dead => {
            return Some(LocalHealth::Unavailable);
        }
        SurvivorHudStatus::Other => {}
    }

    const SIZE: usize = 56;
    const CENTER: i32 = SIZE as i32 / 2;
    let k = frame.height as f32 / REF_HEIGHT * (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let cx = (REF_PORTRAIT_X * k).round() as i32;
    let cy = hud_y_px(REF_PORTRAIT_Y[0], frame.height as f32, hud_scale_pct).round() as i32;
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
    last_chase_evidence: Option<Instant>,
    last_strong_horns: Option<Instant>,
    last_continuing_at: Option<Instant>,
    first_horns_at: Option<Instant>,
    moving_hits: Vec<Instant>,
    active_horn_frames: u8,
    unmatched_frames: u8,
    hud_miss_streak: u8,
    steady_horns: Option<(Instant, Instant)>,
    last_horn_frame: Option<Instant>,
    pub status: String,
    hud_hidden_since: Option<Instant>,
    health: HealthConfirmation,
    start_health: Option<LocalHealth>,
    unreadable_streak: u8,
    uncertain_mid_chase: bool,
    first_hit_at: Option<Instant>,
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
            unreadable_streak: 0,
            uncertain_mid_chase: false,
            first_hit_at: None,
        }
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
        self.unreadable_streak = 0;
        self.uncertain_mid_chase = false;
        self.first_hit_at = None;
        result
    }

    // Template origins within the 144px patch around the local survivor.
    const HORN_X: [i32; 2] = [13, 102];
    const HORN_Y: i32 = 66;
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

    fn sample_own_horns(
        &mut self,
        frame: &Frame,
        hud_scale_pct: i32,
        k: f32,
    ) -> Option<(f32, f32, bool, bool, bool, GrayImage)> {
        let left = self.horn_left.as_ref()?;
        let right = self.horn_right.as_ref()?;
        let reach = (72.0 * k).round().max(20.0) as i32;
        let cx = (REF_PORTRAIT_X * k).round() as i32;
        let cy = hud_y_px(REF_PORTRAIT_Y[0], frame.height as f32, hud_scale_pct).round() as i32;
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
        let res_k = frame.height as f32 / REF_HEIGHT;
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
        // A strong live chase marker can overlap the health glyph matcher. Keep a
        // previously confirmed down, but require a clean sample to enter that state.
        let own_glyph = if strong_geometry && own_glyph == SurvivorHudStatus::Dying
            && self.health.current(now) != Some(LocalHealth::Dying)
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
            if health.is_none() {
                self.unreadable_streak = self.unreadable_streak.saturating_add(1);
                if self.unreadable_streak >= 3 {
                    // A wound visible after this gap cannot tell us when the player was hit.
                    self.uncertain_mid_chase = true;
                }
            } else {
                self.unreadable_streak = 0;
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
                self.unreadable_streak = 0;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_hud_horns_start_and_stop_the_pablo_timer() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });
        let mut idle = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        // Give the HUD detector realistic survivor nickname patches across slots 1 & 2.
        for &slot_y in &[553usize, 640usize] {
            for y in slot_y..(slot_y + 8) {
                for x in 190..220 {
                    let offset = (y * 1920 + x) * 4;
                    idle.bgra_mut()[offset..offset + 4].fill(255);
                }
            }
        }
        let frame_with_horns = |slots: &[usize], shift: u32| {
            let mut frame = idle.clone();
            let raw = frame.bgra_mut();
            for &slot in slots {
                let y0 = REF_PORTRAIT_Y[slot] as u32 - 72 + ChaseDetector::HORN_Y as u32;
                for ((i, template), x0) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                    let x0 = (56 + x0 + if i == 0 { -(shift as i32) } else { shift as i32 }) as u32;
                    for (x, y, pixel) in template.enumerate_pixels() {
                        let offset = (((y0 + y) * 1920 + x0 + x) * 4) as usize;
                        raw[offset..offset + 4].fill(112 + pixel[0] / 7);
                    }
                }
            }
            frame
        };

        let mut detector = ChaseDetector::load(root);
        for shift in [0, 4, 0, 4] {
            let frame = frame_with_horns(&[1], shift);
            let (_, _, hud_visible) = glyphs.scan_frame(&frame, 100);
            assert!(hud_visible);
            assert_eq!(detector.update(&frame, 100, hud_visible), ChaseEvent::None);
        }
        for slots in [&[0][..], &[0, 1][..]] {
            detector.reset();

            let mut timer = ChaseTimerState::new();
            let start = Instant::now() - Duration::from_secs(1);
            for (sample, shift) in [0, 4, 0].into_iter().enumerate() {
                let frame = frame_with_horns(slots, shift);
                let (_, _, hud_visible) = glyphs.scan_frame(&frame, 100);
                let (left, right, aligned, _, _, _) = detector.sample_own_horns(&frame, 100, 1.0).unwrap();
                let event = detector.update_with_health(
                    &frame, 100, hud_visible, SurvivorHudStatus::Other, start + Duration::from_millis(sample as u64 * 80),
                ).0;
                let evidence = (left, right, aligned, detector.moving_hits.len());
                if sample < 2 {
                    assert_eq!(event, ChaseEvent::None);
                } else {
                    assert_eq!(event, ChaseEvent::Started, "{evidence:?}");
                    assert!(timer.on_chase_started());
                }
            }

            // Brief loss of the horns must leave the timer running.
            assert_eq!(detector.update(&idle, 100, true), ChaseEvent::None);
            assert!(timer.running);
            detector.last_chase_evidence = Some(Instant::now() - (ChaseDetector::HORN_LOSS_TIMEOUT + Duration::from_millis(100)));
            timer.started_at = Some(Instant::now() - Duration::from_secs(3));
            assert!(matches!(detector.update(&idle, 100, true), ChaseEvent::Ended(_)));
            assert!(timer.on_chase_ended());
            assert!(!timer.running);
            assert_eq!(timer.history.len(), 1);
        }
    }

    #[test]
    fn strong_horns_start_pablo_when_hud_names_are_unreadable_or_animation_is_static() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut idle = hud_fixture(root, "live-hudslice.png");
        for row in idle.bgra_mut().chunks_exact_mut(4) {
            row[..3].fill(95);
        }
        let mut static_horns = idle.clone();
        let template_y = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as u32;
        for (side, template_x) in ["left", "right"].into_iter().zip(ChaseDetector::HORN_X) {
            let tpl = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap().to_luma8();
            let bgra = tpl.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            let patch = Frame::from_bgra(tpl.width(), tpl.height(), bgra);
            paste_hud_patch(&mut static_horns, &patch, (56 + template_x) as usize, template_y as usize);
        }
        let now = Instant::now();
        let mut probe = ChaseDetector::load(root);
        let (left, right, aligned, _, _, _) = probe.sample_own_horns(&static_horns, 100, 1.0).unwrap();
        assert!(aligned && left.min(right) >= 0.58, "test frame {left:.2} {right:.2}, aligned={aligned} {}x{}", idle.width, idle.height);
        for hud_visible in [false, true] {
            let mut detector = ChaseDetector::load(root);
            for ms in [0, 160, 320, 480] {
                let (event, _) = detector.update_with_health(
                    &idle, 100, hud_visible, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
                );
                assert_eq!(event, ChaseEvent::None);
            }
            for (ms, expected) in [(640, ChaseEvent::None), (800, ChaseEvent::Started), (960, ChaseEvent::None)] {
                let (event, sample) = detector.update_with_health(
                    &static_horns, 100, hud_visible, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
                );
                assert_eq!(event, expected, "{sample:?}");
            }
            assert_eq!(detector.chase_started_at, Some(now + Duration::from_millis(640)));
        }
        let obsession_hud = hud_fixture(root, "10_3_duplicate_portraits_hud.png");
        let mut detector = ChaseDetector::load(root);
        for ms in [0, 160, 320, 480] {
            assert_eq!(detector.update_with_health(
                &obsession_hud, 100, true, SurvivorHudStatus::Other, now + Duration::from_millis(ms),
            ).0, ChaseEvent::None, "the permanent white obsession ring is not a chase");
        }
    }

    #[test]
    fn detector_events_leave_manual_timing_alone() {
        let mut timer = ChaseTimerState::new();
        timer.toggle_manual();
        assert!(!timer.on_chase_started());
        assert!(!timer.on_chase_ended());
        assert!(!timer.on_chase_ended_after(ChaseResult {
            total_sec: 55.0,
            breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 38.0, after_sec: 17.0 }),
        }));
        timer.clear_history();
        assert!(timer.running);
        assert!(timer.finish());
        assert_eq!(timer.last_breakdown_label(false), None);
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended());
        assert!(!timer.running);
    }

    #[test]
    fn saves_only_the_three_latest_completed_chases() {
        let mut timer = ChaseTimerState::new();
        for seconds in 2..6 {
            assert!(timer.on_chase_started());
            timer.started_at = Some(Instant::now() - Duration::from_secs(seconds));
            assert!(timer.on_chase_ended());
        }
        let seconds: Vec<_> = timer.history.iter().map(|t| t.total_sec.round() as u64).collect();
        assert_eq!(seconds, [5, 4, 3]);
        assert!(timer.on_chase_started_at(Instant::now() - ChaseDetector::HORN_LOSS_TIMEOUT));
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(0.0)));
        assert_eq!(timer.current_sec(), 0.0);
        assert_eq!(timer.history[0].total_sec.round(), 5.0);
    }

    #[test]
    fn muted_hud_idle_to_chase_starts_within_130ms_at_fast_poll_rate() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        // Build realistic indoor HUD (`bg = 96`) with muted semi-transparent gray nicknames (`RGB = 136`)
        // that previously failed `hud_visible` (`< 145`) and stalled Pablo startup!
        let mut idle = Frame::from_bgra(500, 1080, vec![96u8; 500 * 1080 * 4]);
        for &py in &REF_PORTRAIT_Y[1..4] {
            let y_text = py as usize + 13;
            for x in (188..252).step_by(3) {
                for dy in 0..2usize {
                    let off = ((y_text + dy) * 500 + x) * 4;
                    idle.bgra_mut()[off..off + 3].fill(136);
                    idle.bgra_mut()[off + 3] = 255;
                }
            }
        }
        let make_chase = |shift: i32| -> Frame {
            let mut f = idle.clone();
            let raw = f.bgra_mut();
            let y0 = (REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y) as usize;
            for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                let x0 = (56 + base_x + if i == 0 { -shift } else { shift }) as usize;
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    let off = ((y0 + ty as usize) * 500 + (x0 + tx as usize)) * 4;
                    let v = 98 + (px[0] / 7); // modest horn score (~0.44 < 0.54) so motion path is exercised!
                    raw[off..off + 3].fill(v);
                    raw[off + 3] = 255;
                }
            }
            f
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        // Feed 4 idle frames first (`prev_horn_white` populated with zeros in horn area)
        for step in 0..4u64 {
            let (_, _, vis) = glyphs.scan_frame(&idle, 100);
            assert!(vis, "muted indoor nicknames must report HUD visible");
            let (ev, _) = det.update_with_health(&idle, 100, vis, SurvivorHudStatus::Other, t0 + Duration::from_millis(step * 65));
            assert_eq!(ev, ChaseEvent::None);
        }

        // Chase begins at +260ms: t=+260ms (appear), t=+325ms (+65ms), t=+390ms (+130ms -> Started!)
        let chase_t0 = t0 + Duration::from_millis(260);
        assert_eq!(det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, chase_t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&make_chase(4), 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(65)).0, ChaseEvent::None);
        let (ev, diag) = det.update_with_health(&make_chase(0), 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(130));
        assert_eq!(ev, ChaseEvent::Started, "Pablo must start within 130ms of chase onset: {diag:?}");
    }

    fn hud_fixture(root: &Path, name: &str) -> Frame {
        let mut rgba = image::open(root.join("tests/fixtures/teammate-perks").join(name))
            .unwrap().to_rgba8();
        let (w, h) = rgba.dimensions();
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Frame::from_bgra(w, h, rgba.into_raw())
    }

    fn paste_hud_patch(frame: &mut Frame, patch: &Frame, x: usize, y: usize) {
        let stride = frame.width as usize * 4;
        let bgra = frame.bgra_mut();
        for (dy, row) in patch.rows().enumerate() {
            let start = (y + dy) * stride + x * 4;
            bgra[start..start + row.len()].copy_from_slice(row);
        }
    }

    #[test]
    fn reads_wound_only_on_own_hud_slot_and_at_different_hud_scales() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let injured_teammates = hud_fixture(root, "live-hudslice-injured.png");
        assert_eq!(
            local_survivor_health(&injured_teammates, 100, SurvivorHudStatus::Other),
            Some(LocalHealth::Healthy)
        );
        for slot_y in [REF_PORTRAIT_Y[1], REF_PORTRAIT_Y[2]] {
            let portrait = injured_teammates.crop(100, slot_y as i32 - 28, 56, 56);
            for (height, hud_pct) in [(1080, 100), (1080, 90), (1080, 80), (1080, 70), (1440, 100)] {
                let k = height as f32 / REF_HEIGHT * (hud_pct as f32 / 100.0);
                let half = (28.0 * k).round() as usize;
                let cx = (REF_PORTRAIT_X * k).round() as usize;
                let cy = hud_y_px(REF_PORTRAIT_Y[0], height as f32, hud_pct).round() as usize;
                let mut frame = Frame::from_bgra(300, height, vec![85; 300 * height as usize * 4]);
                let patch = resize_bgra(&portrait, (2 * half) as u32, (2 * half) as u32);
                paste_hud_patch(&mut frame, &patch, cx - half, cy - half);
                assert_eq!(local_survivor_health(&frame, hud_pct, SurvivorHudStatus::Other),
                    Some(LocalHealth::Injured), "height={height}, HUD={hud_pct}, source slot y={slot_y}");
            }
        }
        let flat_flash = Frame::from_bgra(300, 1080, [10, 20, 250, 255].repeat(300 * 1080));
        assert_eq!(local_survivor_health(&flat_flash, 100, SurvivorHudStatus::Other), None);
    }

    #[test]
    fn tracks_first_hit_across_horn_loss_and_records_down_at_first_confirmed_sample() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let mut injured = healthy.clone();
        paste_hud_patch(&mut injured, &healthy.crop(100, 515, 56, 56), 100, 426);
        let mut down = healthy.clone();
        let glyph = image::open(root.join("assets/ui/killer_hud/dying.png")).unwrap().to_luma8();
        let data = glyph.pixels().flat_map(|p| [p[0], p[0], p[0], 255]).collect();
        let glyph = Frame::from_bgra(glyph.width(), glyph.height(), data);
        let empty = Frame::from_bgra(88, 88, vec![0; 88 * 88 * 4]);
        paste_hud_patch(&mut down, &empty, 84, 410);
        paste_hud_patch(&mut down, &glyph, 103, 444);

        let glyphs = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));
        let (statuses, _, visible) = glyphs.scan_frame(&down, 100);
        assert!(visible);
        assert_eq!(statuses[0], SurvivorHudStatus::Dying);

        // Teammate going down on slot 1 while local player stays healthy on slot 0:
        let mut teammate_down = healthy.clone();
        paste_hud_patch(&mut teammate_down, &empty, 84, 499);
        paste_hud_patch(&mut teammate_down, &glyph, 103, 533);
        let (tm_statuses, _, tm_vis) = glyphs.scan_frame(&teammate_down, 100);
        assert!(tm_vis);
        assert_eq!(tm_statuses[0], SurvivorHudStatus::Other);
        assert_eq!(tm_statuses[1], SurvivorHudStatus::Dying);

        let horns = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap().to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let with_horns = |portrait: &Frame, shift: usize| {
            let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            paste_hud_patch(&mut frame, &portrait.crop(100, 426, 56, 56), 100, 426);
            paste_hud_patch(&mut frame, &horns[0], 69 - shift, 448);
            paste_hud_patch(&mut frame, &horns[1], 158 + shift, 448);
            frame
        };

        for (initial, start_health) in [
            (&healthy, Some(LocalHealth::Healthy)),
            (&injured, Some(LocalHealth::Injured)),
        ] {
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            assert_eq!(get(&mut detector, &with_horns(initial, 0), 0, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(initial, 4), 80, SurvivorHudStatus::Other).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &with_horns(initial, 0), 160, SurvivorHudStatus::Other);
            assert_eq!(event, ChaseEvent::Started, "start_health={start_health:?}, {diag:?}");
            assert_eq!(detector.start_health, start_health);

            // Teammate hit & teammate down on slot 1..2 must neither end own chase nor record a hit.
            detector.last_chase_evidence = Some(start + Duration::from_millis(12_000));
            assert_eq!(get(&mut detector, &teammate_down, 12_160, tm_statuses[0]).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &teammate_down, 12_320, tm_statuses[0]).0, ChaseEvent::None);
            assert!(detector.in_chase && detector.first_hit_at.is_none());

            detector.last_chase_evidence = Some(start + Duration::from_millis(37_500));
            // A single red sample, a single bright red flash, or a brief missing HUD is insufficient to register a hit.
            let red_flash = Frame::from_bgra(1920, 1080, [10, 20, 250, 255].repeat(1920 * 1080));
            get(&mut detector, &red_flash, 37_580, SurvivorHudStatus::Other);
            get(&mut detector, &injured, 37_660, SurvivorHudStatus::Other);
            assert_eq!(detector.first_hit_at, None);
            detector.update_with_health(&healthy, 100, false, SurvivorHudStatus::Other,
                start + Duration::from_millis(37_820));
            get(&mut detector, &injured, 38_160, SurvivorHudStatus::Other);
            get(&mut detector, &injured, 38_320, SurvivorHudStatus::Other);
            assert!(detector.in_chase);
            assert_eq!(
                detector.first_hit_at,
                (start_health == Some(LocalHealth::Healthy)).then_some(start + Duration::from_millis(38_160))
            );

            detector.last_chase_evidence = Some(start + Duration::from_millis(54_900));
            assert_eq!(get(&mut detector, &down, 55_160, statuses[0]).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &down, 55_320, statuses[0]);
            let expected = ChaseResult {
                total_sec: 55.16,
                breakdown: Some(if start_health == Some(LocalHealth::Healthy) {
                    ChaseBreakdown::FirstHit { before_sec: 38.16, after_sec: 55.16 - 38.16 }
                } else { ChaseBreakdown::Down }),
            };
            assert_eq!(event, ChaseEvent::Ended(expected));
            assert_eq!(diag.outcome, PabloOutcome::EndedDown);
            assert!(!detector.in_chase);
            assert_eq!(get(&mut detector, &down, 55_480, statuses[0]).0, ChaseEvent::None);
            let mut timer = ChaseTimerState::new();
            assert!(timer.on_chase_started_at(start));
            assert!(timer.on_chase_ended_after(expected));
            assert_eq!(timer.history, [expected]);
            assert_eq!(timer.last_breakdown_label(false).as_deref(), if start_health == Some(LocalHealth::Healthy) {
                Some("До удара 0:38 · После удара 0:17")
            } else {
                Some("До падения 0:55")
            });
            for show_ms in [false, true] {
                let mut cfg = Config::default();
                cfg.timer_show_ms = show_ms;
                let mut check_timer = ChaseTimerState::new();
                assert!(check_timer.on_chase_started_at(start));
                assert!(check_timer.on_chase_ended_after(expected));
                let result_layer = render_chase_timer_overlay(&cfg, &check_timer);
                check_timer.last_result.breakdown = None;
                let total_only = render_chase_timer_overlay(&cfg, &check_timer);
                let (w, h) = (result_layer.width(), result_layer.height());
                assert!((82..96).any(|y| (20..249).any(|x| {
                    x < w && y < h && result_layer.pixel(x, y) != total_only.pixel(x, y)
                })), "the in-game result must render the breakdown below the total (show_ms={show_ms})");
            }
        }

        // Uncertain initial state (ambiguous dark portrait where `local_survivor_health` is `None`):
        // even if confirmed `Dying` ends the chase, breakdown must stay `None` (keep total duration only!).
        {
            let uncertain = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 0), 0, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 4), 80, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert_eq!(get(&mut detector, &with_horns(&uncertain, 0), 160, SurvivorHudStatus::Other).0, ChaseEvent::Started);
            assert_eq!(detector.start_health, None);

            detector.last_chase_evidence = Some(start + Duration::from_millis(29_900));
            assert_eq!(get(&mut detector, &down, 30_160, statuses[0]).0, ChaseEvent::None);
            let (event, diag) = get(&mut detector, &down, 30_320, statuses[0]);
            assert_eq!(event, ChaseEvent::Ended(ChaseResult { total_sec: 30.16, breakdown: None }));
            assert_eq!(diag.outcome, PabloOutcome::EndedDown);
        }

        // Hit-and-run: killer lands first hit at 38.0s and immediately breaks chase (horns vanish right on hit).
        // After 10s horn-loss timeout, total_sec excludes the 10s wait and preserves the FirstHit breakdown!
        {
            let mut detector = ChaseDetector::load(root);
            let start = Instant::now();
            let get = |detector: &mut ChaseDetector, frame: &Frame, millis: u64, glyph| {
                detector.update_with_health(frame, 100, true, glyph, start + Duration::from_millis(millis))
            };
            let _ = get(&mut detector, &with_horns(&healthy, 0), 0, SurvivorHudStatus::Other);
            let _ = get(&mut detector, &with_horns(&healthy, 4), 80, SurvivorHudStatus::Other);
            assert_eq!(get(&mut detector, &with_horns(&healthy, 0), 160, SurvivorHudStatus::Other).0, ChaseEvent::Started);
            detector.last_chase_evidence = Some(start + Duration::from_millis(38_000));
            let _ = get(&mut detector, &injured, 38_160, SurvivorHudStatus::Other);
            let _ = get(&mut detector, &injured, 38_320, SurvivorHudStatus::Other);
            assert_eq!(detector.first_hit_at, Some(start + Duration::from_millis(38_160)));
            // At +8.0s (46_160ms), chase must still stay alive inside the 10s window!
            assert_eq!(get(&mut detector, &injured, 46_160, SurvivorHudStatus::Other).0, ChaseEvent::None);
            assert!(detector.in_chase);
            // 10s+ after 38_160ms -> ends at 48_300ms with total_sec == 38.16s (not 48.3s!) and FirstHit { 38.16, 0.0 }
            let (ev, _) = get(&mut detector, &injured, 48_300, SurvivorHudStatus::Other);
            assert_eq!(
                ev,
                ChaseEvent::Ended(ChaseResult {
                    total_sec: 38.16,
                    breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 38.16, after_sec: 0.0 }),
                })
            );
        }
    }

    #[test]
    fn hud_gaps_do_not_guess_first_hit_or_erase_confirmed_time_to_down() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut injured = hud_fixture(root, "live-hudslice-injured.png");
        let wound = injured.crop(100, 515, 56, 56);
        paste_hud_patch(&mut injured, &wound, 100, 426);
        let obscured = Frame::from_bgra(300, 1080, [10, 20, 250, 255].repeat(300 * 1080));
        assert_eq!(local_survivor_health(&obscured, 100, SurvivorHudStatus::Other), None);
        assert_eq!(
            local_survivor_health(&injured, 100, SurvivorHudStatus::Other),
            Some(LocalHealth::Injured),
        );

        for hud_visible_during_gap in [true, false] {
            for (initial_health, expected_breakdown) in [
                (LocalHealth::Healthy, None),
                (LocalHealth::Injured, Some(ChaseBreakdown::Down)),
            ] {
                let start = Instant::now();
                let mut detector = ChaseDetector::load(root);
                detector.in_chase = true;
                detector.chase_started_at = Some(start);
                detector.start_health = Some(initial_health);
                detector.last_chase_evidence = Some(start + Duration::from_secs(4));

                let mut observe = |frame: &Frame, millis, glyph, hud_visible| {
                    detector.update_with_health(
                        frame, 100, hud_visible, glyph, start + Duration::from_millis(millis),
                    ).0
                };
                for millis in (4160..=5280).step_by(160) {
                    assert_eq!(
                        observe(&obscured, millis, SurvivorHudStatus::Other, hud_visible_during_gap),
                        ChaseEvent::None,
                    );
                }
                for millis in [5440, 5600] {
                    assert_eq!(observe(&injured, millis, SurvivorHudStatus::Other, true), ChaseEvent::None);
                }
                assert_eq!(observe(&obscured, 5800, SurvivorHudStatus::Dying, true), ChaseEvent::None);
                assert_eq!(
                    observe(&obscured, 5960, SurvivorHudStatus::Dying, true),
                    ChaseEvent::Ended(ChaseResult { total_sec: 5.8, breakdown: expected_breakdown }),
                    "initial health={initial_health:?}, HUD visible during gap={hud_visible_during_gap}",
                );
            }
        }
    }

    #[test]
    fn pablo_full_chase_and_breakdown_work_across_all_hud_scales_and_1440p() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let ref_frame = hud_fixture(root, "live-hudslice-injured.png");
        let healthy_portrait = ref_frame.crop(100, 426, 56, 56);
        let injured_portrait = ref_frame.crop(100, 515, 56, 56);
        let dying_png = image::open(root.join("assets/ui/killer_hud/dying.png")).unwrap().to_luma8();
        let dying_bgra: Vec<u8> = dying_png.pixels().flat_map(|p| [p[0], p[0], p[0], 255]).collect();
        let dying_tpl = Frame::from_bgra(dying_png.width(), dying_png.height(), dying_bgra);
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });

        for (width, height, hud_pct) in [(1920u32, 1080u32, 100), (1920, 1080, 90), (1920, 1080, 80), (1920, 1080, 70), (2560, 1440, 85)] {
            let res_k = height as f32 / REF_HEIGHT;
            let hud_s = hud_pct as f32 / 100.0;
            let k = res_k * hud_s;
            let cx = (REF_PORTRAIT_X * k).round() as i32;
            let cy = hud_y_px(REF_PORTRAIT_Y[0], height as f32, hud_pct).round() as i32;
            let half_p = (28.0 * k).round() as u32;

            let stamp_nick = |frame: &mut Frame| {
                let nx0 = (195.0 * k).round() as usize;
                let nx1 = (230.0 * k).round() as usize;
                let raw = frame.bgra_mut();
                for &ref_y in &REF_PORTRAIT_Y[1..=2] {
                    let ny = hud_y_px(ref_y, height as f32, hud_pct) + 13.0 * k;
                    let ny0 = (ny - 4.0 * k).round().max(1.0) as usize;
                    let ny1 = (ny + 4.0 * k).round().max((ny0 + 2) as f32) as usize;
                    for y in ny0..ny1 {
                        for x in nx0..nx1 {
                            let off = (y * width as usize + x) * 4;
                            raw[off..off + 3].fill(250);
                            raw[off + 3] = 255;
                        }
                    }
                }
            };

            let build = |portrait: &Frame, shift_1080: Option<i32>| -> Frame {
                let mut frame = Frame::from_bgra(width, height, vec![95; (width * height * 4) as usize]);
                stamp_nick(&mut frame);
                let scaled_p = resize_bgra(portrait, half_p * 2, half_p * 2);
                paste_hud_patch(&mut frame, &scaled_p, (cx - half_p as i32) as usize, (cy - half_p as i32) as usize);
                if let Some(shift) = shift_1080 {
                    let reach = (72.0 * k).round();
                    let top_y = cy as f32 - reach;
                    let left_x = cx as f32 - reach;
                    for ((i, tpl), hx) in horn_pngs.iter().enumerate().zip(ChaseDetector::HORN_X) {
                        let s_x = hx + if i == 0 { -shift } else { shift };
                        let dst_x = (left_x + (s_x as f32 / 144.0) * (2.0 * reach)).round() as usize;
                        let dst_y = (top_y + (ChaseDetector::HORN_Y as f32 / 144.0) * (2.0 * reach)).round() as usize;
                        let tw = ((tpl.width as f32 * k).round() as u32).max(8);
                        let th = ((tpl.height as f32 * k).round() as u32).max(8);
                        let scaled_h = resize_bgra(tpl, tw, th);
                        paste_hud_patch(&mut frame, &scaled_h, dst_x, dst_y);
                    }
                }
                frame
            };

            let build_down = || -> Frame {
                let mut frame = Frame::from_bgra(width, height, vec![95; (width * height * 4) as usize]);
                stamp_nick(&mut frame);
                let half_patch = (44.0 * k).round() as i32;
                let patch_sz = (half_patch * 2) as u32;
                let empty = Frame::from_bgra(patch_sz, patch_sz, vec![0; (patch_sz * patch_sz * 4) as usize]);
                paste_hud_patch(&mut frame, &empty, (cx - half_patch) as usize, (cy - half_patch) as usize);
                let gw = ((dying_tpl.width as f32 * k).round() as u32).max(8);
                let gh = ((dying_tpl.height as f32 * k).round() as u32).max(8);
                let scaled_g = resize_bgra(&dying_tpl, gw, gh);
                let gx = (cx as f32 - (25.0 * k)).round() as usize;
                let gy = (cy as f32 - (10.0 * k)).round() as usize;
                paste_hud_patch(&mut frame, &scaled_g, gx, gy);
                frame
            };

            let down_frame = build_down();
            let (down_statuses, _, down_vis) = glyphs.scan_frame(&down_frame, hud_pct);
            assert!(down_vis, "HUD must be visible on down frame at scale={hud_pct}% {width}x{height}");
            assert_eq!(down_statuses[0], SurvivorHudStatus::Dying, "dying glyph must match at scale={hud_pct}% {width}x{height}");

            // Case A: Started Healthy -> Hit -> Down ("До удара 0:20 · После удара 0:15")
            let mut det = ChaseDetector::load(root);
            let start = Instant::now();
            let f_h0 = build(&healthy_portrait, Some(0));
            let (_, _, vis_h0) = glyphs.scan_frame(&f_h0, hud_pct);
            assert!(vis_h0, "HUD must be visible at scale={hud_pct}% {width}x{height}");
            let _ = det.update_with_health(&f_h0, hud_pct, vis_h0, SurvivorHudStatus::Other, start);
            let _ = det.update_with_health(&build(&healthy_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(120));
            let (ev_start, diag) = det.update_with_health(&f_h0, hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(240));
            assert_eq!(ev_start, ChaseEvent::Started, "scale={hud_pct}% {width}x{height}: {diag:?}");
            assert_eq!(det.start_health, Some(LocalHealth::Healthy), "scale={hud_pct}% {width}x{height}");
            let detected_at = det.chase_started_at.unwrap();

            det.last_chase_evidence = Some(start + Duration::from_millis(20_000));
            let _ = det.update_with_health(&build(&injured_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(20_240));
            let _ = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(20_400));
            assert_eq!(det.first_hit_at, Some(start + Duration::from_millis(20_240)), "scale={hud_pct}% {width}x{height}");

            det.last_chase_evidence = Some(start + Duration::from_millis(35_000));
            let _ = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(35_240));
            let (ev_end, _) = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(35_400));
            let total_sec = (start + Duration::from_millis(35_240)).duration_since(detected_at).as_secs_f64();
            let before_sec = (start + Duration::from_millis(20_240)).duration_since(detected_at).as_secs_f64();
            assert_eq!(
                ev_end,
                ChaseEvent::Ended(ChaseResult {
                    total_sec,
                    breakdown: Some(ChaseBreakdown::FirstHit { before_sec, after_sec: total_sec - before_sec }),
                }),
                "healthy chase breakdown failed at scale={hud_pct}% {width}x{height}"
            );

            // Case B: Started Injured -> Down ("До падения 0:18")
            det.reset();
            let _ = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start);
            let _ = det.update_with_health(&build(&injured_portrait, Some(4)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(120));
            let (ev_inj_start, _) = det.update_with_health(&build(&injured_portrait, Some(0)), hud_pct, true, SurvivorHudStatus::Other, start + Duration::from_millis(240));
            assert_eq!(ev_inj_start, ChaseEvent::Started, "injured start failed at scale={hud_pct}% {width}x{height}");
            assert_eq!(det.start_health, Some(LocalHealth::Injured), "scale={hud_pct}% {width}x{height}");
            let detected_at = det.chase_started_at.unwrap();

            det.last_chase_evidence = Some(start + Duration::from_millis(18_000));
            let _ = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(18_240));
            let (ev_inj_end, _) = det.update_with_health(&down_frame, hud_pct, down_vis, down_statuses[0], start + Duration::from_millis(18_400));
            assert_eq!(
                ev_inj_end,
                ChaseEvent::Ended(ChaseResult {
                    total_sec: (start + Duration::from_millis(18_240)).duration_since(detected_at).as_secs_f64(),
                    breakdown: Some(ChaseBreakdown::Down),
                }),
                "injured chase breakdown failed at scale={hud_pct}% {width}x{height}"
            );
        }
    }

    #[test]
    fn active_chase_survives_bright_snow_backdrop_and_hit_flash_without_resetting() {
        use crate::ds_tracker::HudGlyphDetector;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        let make_scene = |bg_val: u8, shift: i32, draw_horns: bool| -> Frame {
            let mut frame = Frame::from_bgra(1920, 1080, vec![bg_val; 1920 * 1080 * 4]);
            let raw = frame.bgra_mut();
            // Survivor nicknames on slots 1 & 2 with realistic 1px dark drop-shadow so they're readable on both dark & snow maps
            for &y_base in &[552usize, 639usize] {
                for y in y_base..(y_base + 10) {
                    for x in 189..221 {
                        let off = (y * 1920 + x) * 4;
                        let is_text = (y_base + 1..y_base + 9).contains(&y) && (190..220).contains(&x);
                        let v = if is_text { 252 } else { 32 };
                        raw[off..off + 3].fill(v);
                        raw[off + 3] = 255;
                    }
                }
            }
            if draw_horns {
                let y0 = REF_PORTRAIT_Y[0] as i32 - 72 + ChaseDetector::HORN_Y;
                for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                    let x0 = 56 + base_x + if i == 0 { -shift } else { shift };
                    // First pass: dark HUD drop-shadow around horn stroke
                    for (tx, ty, px) in tpl.enumerate_pixels() {
                        if px[0] >= 90 {
                            for dy in -1i32..=1 {
                                for dx in -1i32..=1 {
                                    let sx = (x0 + tx as i32 + dx) as usize;
                                    let sy = (y0 + ty as i32 + dy) as usize;
                                    let off = (sy * 1920 + sx) * 4;
                                    raw[off..off + 3].fill(38);
                                }
                            }
                        }
                    }
                    // Second pass: bright white horn stroke
                    for (tx, ty, px) in tpl.enumerate_pixels() {
                        if px[0] >= 75 {
                            let sx = (x0 + tx as i32) as usize;
                            let sy = (y0 + ty as i32) as usize;
                            let off = (sy * 1920 + sx) * 4;
                            let v = 185 + (px[0] / 4);
                            raw[off..off + 3].fill(v);
                        }
                    }
                }
            }
            frame
        };

        let mut det = ChaseDetector::load(root);
        let mut timer = ChaseTimerState::new();

        // 1. Start chase on normal map (`bg = 95`)
        let start = Instant::now() - Duration::from_secs(1);
        for (idx, shift) in [0, 4, 0].into_iter().enumerate() {
            let f = make_scene(95, shift, true);
            let (_, _, hud_vis) = glyphs.scan_frame(&f, 100);
            assert!(hud_vis);
            let ev = det.update_with_health(
                &f, 100, hud_vis, SurvivorHudStatus::Other, start + Duration::from_millis(idx as u64 * 80),
            ).0;
            if idx == 2 {
                assert_eq!(ev, ChaseEvent::Started);
                assert!(timer.on_chase_started());
            }
        }

        // 2. Player turns camera into bright Ormond snow (`bg = 240`) for > 3.5 seconds while still in chase!
        det.last_chase_evidence = Some(Instant::now() - Duration::from_millis(1700));
        det.hud_hidden_since = Some(Instant::now() - Duration::from_millis(3200));
        for shift in [4, 0, 4, 0] {
            let snow = make_scene(240, shift, true);
            let (_, _, hud_vis) = glyphs.scan_frame(&snow, 100);
            assert!(hud_vis, "HUD must remain detected on bright snow maps!");
            let ev = det.update(&snow, 100, hud_vis);
            assert_eq!(ev, ChaseEvent::None, "chase must NOT stop or reset on bright snow!");
            assert!(det.in_chase && timer.running);
        }

        // 3. Hit-flash / 8.5s horn occlusion behind high walls/rocks must NOT drop the active chase!
        let flash = make_scene(120, 0, false);
        det.last_chase_evidence = Some(Instant::now() - Duration::from_millis(8500));
        assert_eq!(det.update(&flash, 100, true), ChaseEvent::None, "8.5s LoS break must not prematurely kill chase!");
        assert!(det.in_chase && timer.running);

        // 4. Pure uniform white flashbang screen (zero dark outline) still reports hud_vis == false.
        let whiteout = Frame::from_bgra(1920, 1080, vec![250; 1920 * 1080 * 4]);
        let (_, _, whiteout_hud) = glyphs.scan_frame(&whiteout, 100);
        assert!(!whiteout_hud, "pure flat white screen without HUD shadows must not report HUD visible");

        // 5. When chase genuinely ends after 10s HORN_LOSS_TIMEOUT, recorded history duration excludes the 10s wait!
        let base_now = Instant::now();
        det.chase_started_at = Some(base_now - Duration::from_millis(18_100));
        det.last_chase_evidence = Some(base_now - Duration::from_millis(10_200)); // real chase lasted ~7.9s
        let ChaseEvent::Ended(result) = det.update(&flash, 100, true) else {
            panic!("chase must end once HORN_LOSS_TIMEOUT elapses");
        };
        assert!((7.7..=8.2).contains(&result.total_sec), "expected ~7.9s real duration without timeout inflation, got {result:?}");
        assert!(timer.on_chase_ended_after(result));
        assert!(!timer.running);
        assert!((7.7..=8.2).contains(&timer.history[0].total_sec));

        // Resume in the same match after the first chase, without resetting the detector.
        let next = Instant::now();
        let scene = make_scene(95, 0, true);
        assert_eq!(det.update_with_health(
            &scene, 100, true, SurvivorHudStatus::Dying, next,
        ).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(
            &Frame::empty(), 100, false, SurvivorHudStatus::Other, next + Duration::from_millis(160),
        ).0, ChaseEvent::None);
        let (event, sample) = det.update_with_health(
            &scene, 100, true, SurvivorHudStatus::Other, next + Duration::from_millis(320),
        );
        assert_eq!(event, ChaseEvent::Started, "{sample:?}");
        assert!(timer.on_chase_started_at(det.chase_started_at.unwrap()));
        let (event, _) = det.update_with_health(
            &Frame::empty(), 100, false, SurvivorHudStatus::Other, next + Duration::from_millis(10_400),
        );
        assert!(matches!(event, ChaseEvent::Ended(_)), "{event:?}");
    }

    #[test]
    fn real_video_chases_obsession_stalk_ring_and_endgame_regression() {
        use crate::ds_tracker::HudGlyphDetector;
        use crate::map_overlay::is_endgame_ocr;
        use crate::vision::WinOcr;

        assert_eq!(ChaseDetector::HORN_LOSS_TIMEOUT, Duration::from_secs(10));

        // Verify synthetic Ghost Face stalk / inner hexagon ring at r=35px around slot 0
        // NEVER hijacks or blocks outer chase claws!
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let healthy = hud_fixture(root, "live-hudslice-injured.png");
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [108 + p[0] / 3; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });
        let make_stalk_ring_frame = |with_chase_shift: Option<i32>| -> Frame {
            let mut f = Frame::from_bgra(1920, 1080, vec![90; 1920 * 1080 * 4]);
            paste_hud_patch(&mut f, &healthy.crop(100, 426, 56, 56), 100, 426);
            // Draw bright white static stalk/obsession ring at radius 34..37px around (128, 454)
            let raw = f.bgra_mut();
            for y in (454 - 38)..=(454 + 38) {
                for x in (128 - 38)..=(128 + 38) {
                    let dx = x - 128;
                    let dy = y - 454;
                    let r2 = dx * dx + dy * dy;
                    if (34 * 34..=36 * 36).contains(&r2) {
                        let off = (y as usize * 1920 + x as usize) * 4;
                        raw[off..off + 3].fill(238);
                        raw[off + 3] = 255;
                    }
                }
            }
            if let Some(shift) = with_chase_shift {
                paste_hud_patch(&mut f, &horn_pngs[0], (69 - shift) as usize, 448);
                paste_hud_patch(&mut f, &horn_pngs[1], (158 + shift) as usize, 448);
            }
            f
        };

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        // Idle survivor with white stalk ring must NEVER false-start even if background moves
        for i in 0..8u64 {
            let idle_ring = make_stalk_ring_frame(None);
            let (ev, _) = det.update_with_health(&idle_ring, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(i * 160));
            assert_eq!(ev, ChaseEvent::None, "static stalk/obsession ring must never start chase");
        }
        // Entering chase WITH the white stalk ring present must start promptly on 2nd moving hit!
        let _ = det.update_with_health(&make_stalk_ring_frame(Some(0)), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1500));
        let (ev_start, diag) = det.update_with_health(&make_stalk_ring_frame(Some(4)), 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(1660));
        assert_eq!(ev_start, ChaseEvent::Started, "chase with stalk ring must start promptly: {diag:?}");

        // If extracted frames from the user's real gameplay videos are present locally, verify full end-to-end timelines!
        let scratch = Path::new(r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\scratch\video_frames");
        if !scratch.exists() {
            return;
        }
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let load_png = |p: &Path| -> Frame {
            let mut rgba = image::open(p).unwrap().to_rgba8();
            let (w, h) = rgba.dimensions();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            Frame::from_bgra(w, h, rgba.into_raw())
        };

        let ex_dir = scratch.join("v1_exact");
        let mut ex_files: Vec<_> = std::fs::read_dir(&ex_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        ex_files.sort();

        // 1. Real Video Chase 1 (354.0s .. 380.0s): starts at 355.2s..355.6s, survives 7.8s rock LoS break (366.4s..374.2s),
        //    and ends as ONE continuous ~20.6s chase on confirmed Dying at 376.0s!
        det.reset();
        let mut c1_started_at = None;
        let mut c1_ended: Vec<(u64, ChaseResult)> = Vec::new();
        for p in &ex_files {
            let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
            let in_c1 = if cfg!(debug_assertions) {
                (354_800..=356_200).contains(&ms)
                    || (365_000..=366_800).contains(&ms)
                    || (374_000..=376_400).contains(&ms)
            } else {
                (354_000..=380_000).contains(&ms)
            };
            if !in_c1 { continue; }
            let f = load_png(p);
            let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
            let (ev, _) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
            match ev {
                ChaseEvent::Started => {
                    assert!(c1_started_at.is_none(), "Chase 1 must not split and restart at {ms}ms!");
                    c1_started_at = Some(det.chase_started_at.unwrap().duration_since(t0).as_millis() as u64);
                }
                ChaseEvent::Ended(res) => c1_ended.push((ms, res)),
                ChaseEvent::None => {}
            }
        }
        assert_eq!(c1_started_at, Some(355_200), "Chase 1 should backdate start to 355.2s");
        assert_eq!(c1_ended.len(), 1, "10s timeout must keep Chase 1 as a single unbroken chase: {c1_ended:?}");
        assert!((20.4..=20.8).contains(&c1_ended[0].1.total_sec), "unexpected Chase 1 total: {:?}", c1_ended[0]);
        assert_eq!(c1_ended[0].1.breakdown, Some(ChaseBreakdown::Down));

        // 2. Real Video Chase 2 (486.0s .. 512.0s, Obsession bone brackets -> outer chase horns -> hit -> escape!):
        //    Must stay idle on 486..492.2s, start right at 492.4s..492.6s,
        //    confirm Healthy -> Injured hit at 494.8s, and end after 10s timeout with false wait subtracted!
        det.reset();
        let mut c2_started_at = None;
        let mut c2_ended: Vec<(u64, ChaseResult)> = Vec::new();
        for p in &ex_files {
            let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
            let in_c2 = if cfg!(debug_assertions) {
                (491_800..=495_400).contains(&ms)
                    || (500_000..=500_800).contains(&ms)
                    || (510_400..=511_200).contains(&ms)
            } else {
                (486_000..=512_000).contains(&ms)
            };
            if !in_c2 { continue; }
            let f = load_png(p);
            let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
            let (ev, _) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
            match ev {
                ChaseEvent::Started => {
                    assert!(ms >= 492_400, "must not false-start before chase at {ms}ms");
                    assert!(c2_started_at.is_none(), "must not false-restart on static Obsession claws at {ms}ms");
                    c2_started_at = Some(det.chase_started_at.unwrap().duration_since(t0).as_millis() as u64);
                }
                ChaseEvent::Ended(res) => c2_ended.push((ms, res)),
                ChaseEvent::None => {}
            }
        }
        assert!(
            matches!(c2_started_at, Some(492_400 | 492_600)),
            "Obsession Chase 2 must start promptly at 492.4s..492.6s, got {c2_started_at:?}"
        );
        assert_eq!(c2_ended.len(), 1, "Chase 2 must end cleanly via 10s timeout: {c2_ended:?}");
        let res2 = c2_ended[0].1;
        assert!((7.6..=8.2).contains(&res2.total_sec), "10s wait must be excluded from Chase 2 duration: {res2:?}");
        assert!(
            matches!(res2.breakdown, Some(ChaseBreakdown::FirstHit { before_sec, after_sec }) if (2.0..=2.6).contains(&before_sec) && (5.3..=6.0).contains(&after_sec)),
            "expected FirstHit breakdown ~2.2..2.4s / ~5.6s on Chase 2, got {res2:?}"
        );

        // 3. Verify ZERO false chases across all non-chase gameplay windows (`v1_exact` continuous 200ms running + `overview5s/v1`)!
        for &(w_start, w_end) in &[
            (354_000u64, 355_000u64),
            (486_000, 492_200),
            (500_800, 512_000),
            (544_000, 552_000),
            (579_000, 602_000),
        ] {
            if cfg!(debug_assertions) && w_start == 579_000 {
                continue;
            }
            det.reset();
            for p in &ex_files {
                let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
                if !(w_start..=w_end).contains(&ms) { continue; }
                if cfg!(debug_assertions) && (ms / 200) % 4 != 0 && w_start != 500_800 {
                    continue;
                }
                let f = load_png(p);
                let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
                let (ev, sample) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
                assert_eq!(ev, ChaseEvent::None, "false chase on real non-chase frame {ms}ms: {sample:?}");
            }
        }
        det.reset();
        let ov_dir = scratch.join("overview5s").join("v1");
        if ov_dir.exists() {
            let mut ov_files: Vec<_> = std::fs::read_dir(&ov_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
            ov_files.sort();
            for p in &ov_files {
                let ms: u64 = p.file_stem().unwrap().to_string_lossy().trim_start_matches("t_").trim_end_matches("ms").parse().unwrap();
                if (355_000..=377_000).contains(&ms) || (490_000..=502_000).contains(&ms) {
                    continue;
                }
                if cfg!(debug_assertions) && ms % 15_000 != 0 {
                    continue;
                }
                let f = load_png(p);
                let (st, _, hud_vis) = glyphs.scan_frame(&f, 100);
                let _ = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms));
                let (ev, sample) = det.update_with_health(&f, 100, hud_vis, st[0], t0 + Duration::from_millis(ms + 120));
                assert_eq!(ev, ChaseEvent::None, "false chase on non-chase overview frame {ms}ms: {sample:?}");
            }
        }

        // 4. Verify real endgame scoreboard OCR triggers match-end detection cleanly!
        let end_frame = load_png(&ex_dir.join("t_0595000ms.png"));
        let end_roi = end_frame.crop(
            (end_frame.width as f32 * 0.70) as i32,
            (end_frame.height as f32 * 0.82) as i32,
            (end_frame.width as f32 * 0.30) as i32,
            (end_frame.height as f32 * 0.18) as i32,
        );
        let ocr = WinOcr::new();
        if !ocr.installed_languages().is_empty() {
            let lines = ocr.recognize_frame_with_mode(&end_roi, 0);
            assert!(is_endgame_ocr(&lines), "real post-match scoreboard must trigger endgame cleanup, got {lines:?}");
        }
    }

    #[test]
    fn obsession_chase_starts_fast_continues_over_bright_walls_and_rejects_moving_planks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let obsession_idle = hud_fixture(root, "10_3_duplicate_portraits_hud.png");
        let horn_pngs = ["left", "right"].map(|side| {
            let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8();
            let data = png.pixels().flat_map(|p| [108 + p[0] / 2; 4]).collect();
            Frame::from_bgra(png.width(), png.height(), data)
        });

        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();

        // 1. Panning camera across high-contrast wood planks / vertical fence slats behind an Obsession portrait
        //    must NEVER trigger a false chase!
        for step in 0..30u64 {
            let mut moving_bg = obsession_idle.clone();
            let w = moving_bg.width as usize;
            let raw = moving_bg.bgra_mut();
            let phase = (step * 7) as usize;
            for y in 390..520usize {
                for x in 56..200usize {
                    let dx = x as i32 - 128;
                    let dy = y as i32 - 454;
                    let r2 = dx * dx + dy * dy;
                    if r2 > 68 * 68 || r2 < 36 * 36 {
                        continue;
                    }
                    let (b, g, r) = obsession_idle.pixel_bgr(x as u32, y as u32);
                    if r.max(g).max(b) >= 105 {
                        continue; // keep static Obsession bone bracket
                    }
                    let plank = if ((y + phase) / 9 + (x + phase) / 23) % 2 == 0 { 165u8 } else { 62u8 };
                    let off = (y * w + x) * 4;
                    raw[off..off + 3].fill(plank);
                }
            }
            let (ev, sample) = det.update_with_health(
                &moving_bg, 100, true, SurvivorHudStatus::Other, t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "moving planks behind Obsession idle portrait false-started at step {step}: {sample:?}");
        }

        // 2. When the Obsession enters a real chase (outer chase horns oscillate outside the Obsession brackets),
        //    Pablo must start within 130ms WITHOUT any Obsession-peeling stencil!
        let make_obsession_chase = |outward_shift: usize, dim_right_wall: bool| -> Frame {
            let mut f = obsession_idle.clone();
            let left_horn = &horn_pngs[0];
            let right_horn = if dim_right_wall {
                let png = image::open(root.join("assets/ui/hud/chase_horn_right.png")).unwrap().to_luma8();
                let data = png.pixels().flat_map(|p| [102 + p[0] / 6; 4]).collect();
                Frame::from_bgra(png.width(), png.height(), data)
            } else {
                horn_pngs[1].clone()
            };
            let blend_horn = |dst: &mut Frame, patch: &Frame, px: usize, py: usize| {
                let stride = dst.width as usize * 4;
                let bgra = dst.bgra_mut();
                for (dy, row) in patch.rows().enumerate() {
                    for (dx, src) in row.chunks_exact(4).enumerate() {
                        if src[0] <= 112 {
                            continue;
                        }
                        let off = (py + dy) * stride + (px + dx) * 4;
                        for c in 0..3 {
                            bgra[off + c] = bgra[off + c].max(src[c]);
                        }
                    }
                }
            };
            blend_horn(&mut f, left_horn, 69 - outward_shift, 448);
            blend_horn(&mut f, &right_horn, 158 + outward_shift, 448);
            f
        };

        let chase_t0 = t0 + Duration::from_millis(2500);
        let f_in = make_obsession_chase(5, false);
        let f_out = make_obsession_chase(9, false);
        let (ls_obs, rs_obs, aligned_obs, _, _, _) = det.sample_own_horns(&f_in, 100, 1.0).unwrap();
        assert!(aligned_obs && ls_obs.min(rs_obs) >= 0.42, "outer Obsession horns must match cleanly without peeling: L={ls_obs:.2} R={rs_obs:.2}");

        assert_eq!(det.update_with_health(&f_in, 100, true, SurvivorHudStatus::Other, chase_t0).0, ChaseEvent::None);
        assert_eq!(det.update_with_health(&f_out, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(65)).0, ChaseEvent::None);
        let (ev_start, diag_start) = det.update_with_health(&f_in, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(130));
        assert_eq!(ev_start, ChaseEvent::Started, "Obsession chase must start within 130ms: {diag_start:?}");

        // 3. Looping next to a bright wall for 12 seconds (well past 10s HORN_LOSS_TIMEOUT and 900ms WEAK_HORNS_GRACE)
        //    where one horn stays dimmed must KEEP refreshing `last_chase_evidence` and NEVER drop the chase!
        for step in 3..=190u64 {
            let shift = if step % 2 == 0 { 5 } else { 9 };
            let f_wall = make_obsession_chase(shift, true);
            let (ev, sample) = det.update_with_health(
                &f_wall, 100, true, SurvivorHudStatus::Other, chase_t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "active chase must not drop over bright wall at step {step}: {sample:?}");
            assert!(det.in_chase);
        }
    }

    #[test]
    fn real_asymmetric_claws_start_promptly_without_discarding_the_first_evidence() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for (first, last, onset) in [(36_700u64, 37_500u64, 36_900u64), (93_000, 93_800, 93_200)] {
            let mut detector = ChaseDetector::load(root);
            let base = Instant::now();
            let mut detected_at = None;
            for ms in (first..=last).step_by(100) {
                let path = root.join(format!("tests/fixtures/pablo/2026-11-28/t_{ms:07}ms.png"));
                let image = image::open(path).unwrap().to_rgba8();
                let (w, h) = image.dimensions();
                let mut pixels = image.into_raw();
                for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2); }
                let patch = Frame::from_bgra(w, h, pixels);
                let mut frame = Frame::from_bgra(460, 1080, vec![0; 460 * 1080 * 4]);
                paste_hud_patch(&mut frame, &patch, 56, 382);
                let (event, _) = detector.update_with_health(
                    &frame, 100, true, SurvivorHudStatus::Other, base + Duration::from_millis(ms),
                );
                if event == ChaseEvent::Started {
                    assert!(detected_at.is_none(), "one chase must produce a single start");
                    detected_at = Some(ms);
                    assert_eq!(detector.chase_started_at, Some(base + Duration::from_millis(onset)));
                }
                assert!(ms >= onset || !detector.in_chase, "idle portrait must not start a chase");
            }
            let detected_at = detected_at.expect("visible asymmetric claws must start Pablo");
            assert!(detected_at <= onset + 300, "late detection at {detected_at} after onset {onset}");
        }
    }

    #[test]
    fn bright_dead_sands_reshade_horns_and_smooth_65ms_motion_detect_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let templates = ["left", "right"].map(|side| {
            image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
                .unwrap()
                .to_luma8()
        });

        // Build a sunlit Dead Sands + lifted-gamma warm ReShade frame:
        // - Sunlit sand background BGR=(178, 222, 245)
        // - Dark survivor portrait circle (r < 34, V=62) right next to the horns!
        // - Lifted ReShade drop-shadow around horns BGR=(120, 145, 160)
        // - Warm-tinted white chase claws BGR=(218, 238, 252)
        let make_dead_sands_frame = |shift: i32| -> Frame {
            let mut raw = vec![0u8; 460 * 1080 * 4];
            for px in raw.chunks_exact_mut(4) {
                px[0] = 178;
                px[1] = 222;
                px[2] = 245;
                px[3] = 255;
            }
            let cx = REF_PORTRAIT_X as i32;
            let cy = REF_PORTRAIT_Y[0] as i32;
            for dy in -34..=34 {
                for dx in -34..=34 {
                    if dx * dx + dy * dy <= 34 * 34 {
                        let off = ((cy + dy) as usize * 460 + (cx + dx) as usize) * 4;
                        raw[off] = 58;
                        raw[off + 1] = 62;
                        raw[off + 2] = 68;
                    }
                }
            }
            let y0 = cy - 72 + ChaseDetector::HORN_Y;
            for ((i, tpl), base_x) in templates.iter().enumerate().zip(ChaseDetector::HORN_X) {
                let x0 = 56 + base_x + if i == 0 { -shift } else { shift };
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if px[0] >= 85 {
                        for dy in -2i32..=2 {
                            for dx in -2i32..=2 {
                                let sx = (x0 + tx as i32 + dx) as usize;
                                let sy = (y0 + ty as i32 + dy) as usize;
                                let off = (sy * 460 + sx) * 4;
                                raw[off] = 120;
                                raw[off + 1] = 145;
                                raw[off + 2] = 160;
                            }
                        }
                    }
                }
                for (tx, ty, px) in tpl.enumerate_pixels() {
                    if px[0] >= 75 {
                        let sx = (x0 + tx as i32) as usize;
                        let sy = (y0 + ty as i32) as usize;
                        let off = (sy * 460 + sx) * 4;
                        raw[off] = 218;
                        raw[off + 1] = 238;
                        raw[off + 2] = 252;
                    }
                }
            }
            Frame::from_bgra(460, 1080, raw)
        };

        let mut det = ChaseDetector::load(root);
        let f0 = make_dead_sands_frame(0);
        let (ls, rs, aligned, _, _, _) = det.sample_own_horns(&f0, 100, 1.0).unwrap();
        assert!(
            aligned && ls >= 0.45 && rs >= 0.45,
            "sunlit Dead Sands + ReShade horns must stay aligned with positive NCC (got L={ls:.2} R={rs:.2} aligned={aligned})"
        );

        // Smooth 1px-per-65ms sinusoidal sweep: lagged 120..360ms motion buffer must confirm chase cleanly!
        let t0 = Instant::now();
        let mut started = false;
        for (idx, shift) in [0, 1, 2, 3, 2, 1, 0, 1].into_iter().enumerate() {
            let f = make_dead_sands_frame(shift);
            let (ev, _) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(idx as u64 * 65),
            );
            if ev == ChaseEvent::Started {
                started = true;
                break;
            }
        }
        assert!(started, "smooth 65ms chase sweep on sunlit Dead Sands must trigger ChaseEvent::Started");
    }

    #[test]
    fn ormond_snow_gameplay_never_false_starts_chase_and_micro_chase_never_shows_044() {
        // 1. Rejected <1.5s false start must NEVER display `0:00.44` or pollute history!
        let mut timer = ChaseTimerState::new();
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(66.88)));
        assert_eq!(timer.history.len(), 1);
        assert!(timer.on_chase_started());
        assert!(timer.on_chase_ended_after(ChaseResult::elapsed(0.44)));
        assert_eq!(timer.current_sec(), 0.0, "micro-chase 0.44s must reset readout to 0.00, not 0:00.44");
        assert_eq!(timer.history.len(), 1, "micro-chase must not enter history");

        // 2. Real Ormond snow gameplay screenshot (Dwight repairing gen on snow) must NEVER false-start chase!
        let up_dir = Path::new(
            r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
        );
        let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
        if !hud_path.exists() {
            return;
        }
        let mut img = image::open(&hud_path).unwrap().to_rgba8();
        if (img.width(), img.height()) != (1920, 1080) {
            img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
        }
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let base = Frame::from_bgra(w, h, bgra);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut det = ChaseDetector::load(root);
        let t0 = Instant::now();
        for step in 0..20u64 {
            let mut f = base.clone();
            // Simulate subtle snow particle / camera lighting shimmer across frames
            let delta = ((step % 3) as i16 - 1) * 6;
            if delta != 0 {
                for px in f.bgra_mut().chunks_exact_mut(4) {
                    for c in 0..3 {
                        px[c] = (px[c] as i16 + delta).clamp(0, 255) as u8;
                    }
                }
            }
            let (ev, diag) = det.update_with_health(
                &f,
                100,
                true,
                SurvivorHudStatus::Other,
                t0 + Duration::from_millis(step * 65),
            );
            assert_eq!(ev, ChaseEvent::None, "Ormond snow gen-repair must NOT false-start chase at step {step}: {diag:?}");
        }
    }
}
