use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

use crate::capture::Frame;
use crate::config::Config;
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, stroke_round_rect, TextAlign};
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

#[derive(Debug, Clone, Copy)]
pub struct AccentDef {
    pub name: &'static str,
    pub c1: [u8; 3],
    pub c2: [u8; 3],
}

pub const PALETTE: &[AccentDef] = &[
    AccentDef { name: "Индиго (Default)", c1: [99, 102, 241], c2: [129, 140, 248] },
    AccentDef { name: "Синий (Classic)", c1: [39, 75, 144], c2: [59, 130, 246] },
    AccentDef { name: "Красный (Crimson)", c1: [225, 29, 72], c2: [244, 63, 94] },
    AccentDef { name: "Розовый (Rose)", c1: [236, 72, 153], c2: [244, 114, 182] },
    AccentDef { name: "Оранжевый (Amber)", c1: [249, 115, 22], c2: [251, 146, 60] },
    AccentDef { name: "Золотой (Gold)", c1: [212, 175, 55], c2: [240, 221, 140] },
    AccentDef { name: "Изумруд (Emerald)", c1: [16, 185, 129], c2: [52, 211, 153] },
    AccentDef { name: "Бирюзовый (Teal)", c1: [20, 184, 166], c2: [94, 234, 212] },
    AccentDef { name: "Голубой (Sky)", c1: [14, 165, 233], c2: [56, 189, 248] },
    AccentDef { name: "Фиолетовый (Violet)", c1: [139, 92, 246], c2: [167, 139, 250] },
    AccentDef { name: "Фуксия (Fuchsia)", c1: [217, 70, 239], c2: [240, 171, 252] },
    AccentDef { name: "Коралл (Coral)", c1: [255, 111, 97], c2: [255, 178, 166] },
    AccentDef { name: "Сталь (Slate)", c1: [100, 116, 139], c2: [148, 163, 184] },
    AccentDef { name: "Серебро (Silver)", c1: [189, 195, 199], c2: [226, 232, 240] },
];

pub fn accent(idx: usize) -> AccentDef {
    PALETTE[idx.min(PALETTE.len() - 1)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneVOneState {
    Idle,
    Armed, // AutoBloodWeb v1.1.0: armed when match starts; next Ctrl (surv) or LMB (killer) starts clock
    Running,
    Paused,
}

const HUD_FRESHNESS: Duration = Duration::from_millis(400);
const INPUT_SETTLE: Duration = Duration::from_millis(65);

/// The killer's hook counter can confirm a live HUD in a one-survivor match,
/// where the general HUD check sees only a single dim nickname.
pub fn killer_match_hud_visible(frame: &Frame, hud_scale_pct: i32) -> bool {
    static HOOK_COUNTER: LazyLock<Option<NccTemplate>> = LazyLock::new(|| {
        NccTemplate::from_png_bytes(include_bytes!("../assets/ui/hud/killer-hook-counter.png"))
    });
    let Some(template) = HOOK_COUNTER.as_ref() else { return false };
    let res_scale = frame.height as f32 / 1080.0;
    let hud_scale = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let scale = res_scale * hud_scale;
    let x = (125.0 * scale).round() as i32;
    let y = ((1075.0 - (1075.0 - 828.0) * hud_scale) * res_scale).round() as i32;
    let half_w = (26.0 * scale).round() as i32;
    let half_h = (30.0 * scale).round() as i32;
    let region = frame.crop(x - half_w, y - half_h, 2 * half_w, 2 * half_h);
    if !region.is_valid() {
        return false;
    }
    let region = resize_bgra(&region, 52, 60);
    let gray = GrayImage::from_bgra(&region);
    match_template_ncc(&gray, template, 2).0 >= 0.78
}

/// Instant (< 0.1 ms) zero-OCR detector for DBD's wide horizontal crimson/red Lobby action button
/// (`PLAY` / `READY` / `ИГРАТЬ` / `ГОТОВО`) in the bottom-right crop (`x = 70..100%, y = 82..100%`).
/// Guarantees 1v1 Auto-Start can NEVER arm or fire on frame 1 in a Killer/Survivor/Custom Lobby
/// even if Winter Event sidebar icons + snow noise appear on the left side of the screen, or
/// if the mouse cursor obscures a letter of `PLAY`!
/// Rejects in-match 4-perk diamonds (narrow rotated squares), solid red walls, and red floors/carpets
/// extending to the bottom screen edge (e.g. RPD red carpet).
pub fn is_lobby_play_button_bar(bottom_right: &Frame) -> bool {
    if !bottom_right.is_valid() || bottom_right.width < 80 || bottom_right.height < 40 {
        return false;
    }
    let w = bottom_right.width as usize;
    let h = bottom_right.height as usize;

    let is_crimson = |b: u8, g: u8, r: u8| -> bool {
        let rg = r.saturating_sub(g);
        let gb = g.saturating_sub(b);
        // Reject warm golden/orange straw & wood (`G >> B`, e.g. Rotten Fields) while keeping
        // genuine DBD crimson-red lobby buttons (`PLAY` / `READY` / `CANCEL`).
        r >= 68
            && rg >= 26
            && r >= b.saturating_add(26)
            && u32::from(gb) * 3 <= u32::from(rg)
    };
    let is_bright_label = |b: u8, g: u8, r: u8| -> bool {
        b >= 150 && g >= 150 && r >= 150 && r.abs_diff(b) <= 45 && r.abs_diff(g) <= 45
    };
    let is_dark_button = |b: u8, g: u8, r: u8| -> bool {
        b.max(g).max(r) <= 62
    };

    // 1. Reject solid red walls / red flashes above the button (`y = 0..22%`).
    let top_y1 = (h * 22) / 100;
    let mut top_red = 0u32;
    let mut top_tot = 0u32;
    for y in (0..top_y1).step_by(3) {
        let row = bottom_right.row_bytes(y as u32);
        for x in (0..w).step_by(4) {
            let i = x * 4;
            if is_crimson(row[i], row[i + 1], row[i + 2]) {
                top_red += 1;
            }
            top_tot += 1;
        }
    }
    if top_tot > 0 && (top_red as f32 / top_tot as f32) >= 0.25 {
        return false;
    }

    // 2. Reject red floors / carpets (e.g. RPD) that extend all the way to the bottom edge (`y = 93..100%`).
    //    DBD's floating Lobby `PLAY`/`READY` bar always leaves a dark margin along the very bottom edge.
    let bot_y0 = (h * 93) / 100;
    let mut bot_red = 0u32;
    let mut bot_tot = 0u32;
    for y in (bot_y0..h).step_by(2) {
        let row = bottom_right.row_bytes(y as u32);
        for x in (0..w).step_by(4) {
            let i = x * 4;
            if is_crimson(row[i], row[i + 1], row[i + 2]) {
                bot_red += 1;
            }
            bot_tot += 1;
        }
    }
    if bot_tot > 0 && (bot_red as f32 / bot_tot as f32) >= 0.35 {
        return false;
    }

    // 3. Scan horizontal candidate bands inside `y = 28%..86%` for a wide continuous crimson bar.
    //    Anchor the minimum bar width to crop height (`ref_w` ≈ 16:9 equivalent width) so 21:9/32:9
    //    ultrawide monitors at 70% UI scale still match while narrow perk diamonds stay rejected!
    let x0 = (w * 4) / 100;
    let x1 = (w * 96) / 100;
    let bar_h = ((h * 16) / 100).max(8);
    let y_start = (h * 28) / 100;
    let y_end = ((h * 86) / 100).saturating_sub(bar_h);
    let ref_w = ((h * 576) / 194).min(w);
    let min_run_classic = ((ref_w * 30) / 100).max(26);
    let min_run_split = ((ref_w * 15) / 100).max(20);
    let y_step = (bar_h / 3).max(4);
    let col_step = (ref_w / 140).max(1);

    let mut y0 = y_start;
    while y0 <= y_end {
        let mut best_run = 0usize;
        let mut best_start = 0usize;
        let mut best_end = 0usize;
        let mut cur_start = x0;
        let mut cur_run = 0usize;
        let mut gap = 0usize;
        let mut x = x0;
        while x < x1 {
            let mut col_red = 0u32;
            let mut col_white = 0u32;
            let mut col_tot = 0u32;
            let mut y = y0;
            while y < y0 + bar_h {
                let (b, g, r) = bottom_right.pixel_bgr(x as u32, y as u32);
                if is_crimson(b, g, r) {
                    col_red += 1;
                } else if is_bright_label(b, g, r) {
                    col_white += 1;
                }
                col_tot += 1;
                y += 2;
            }
            // Columns crossing a vertical letter stem inside the red bar still have red above/below
            // plus white text strokes, so count crimson + embedded white text as continuous bar fill.
            let is_bar_col = col_tot > 0
                && (col_red * 100 >= col_tot * 42
                    || (col_red * 100 >= col_tot * 24 && col_white >= 1));
            if is_bar_col {
                if cur_run == 0 {
                    cur_start = x;
                }
                cur_run += col_step;
                gap = 0;
                if cur_run > best_run {
                    best_run = cur_run;
                    best_start = cur_start;
                    best_end = x + col_step;
                }
            } else {
                gap += col_step;
                if gap > col_step * 2 {
                    cur_run = 0;
                }
            }
            x += col_step;
        }
        if best_run >= min_run_split {
            // Confirm crimson body inside `[best_start, best_end]`
            let mut inner_red = 0u32;
            let mut inner_white = 0u32;
            let mut inner_tot = 0u32;
            let pad = (best_run / 12).max(2);
            let ix0 = (best_start + pad).min(best_end);
            let ix1 = best_end.saturating_sub(pad).max(ix0);
            let mut ix = ix0;
            while ix < ix1 {
                let mut iy = y0;
                while iy < y0 + bar_h {
                    let (b, g, r) = bottom_right.pixel_bgr(ix as u32, iy as u32);
                    if is_crimson(b, g, r) {
                        inner_red += 1;
                    } else if is_bright_label(b, g, r) {
                        inner_white += 1;
                    }
                    inner_tot += 1;
                    iy += 2;
                }
                ix += col_step;
            }
            // Path A: Classic full-crimson Lobby button (white `PLAY`/`READY` letters inside crimson)
            if best_run >= min_run_classic
                && inner_tot >= 40
                && inner_red * 100 >= inner_tot * 42
                && inner_white >= 4
                && inner_white * 100 <= inner_tot * 38
            {
                return true;
            }
            // Path B: Modern DBD Lobby button (`PLAY` / `READY` / `CANCEL` white text over a dark
            // button box immediately to the left of the crimson brush stroke, cleanly bordered above & below).
            if inner_tot >= 28 && inner_red * 100 >= inner_tot * 40 {
                let box_x0 = best_start.saturating_sub(bar_h * 5).max(x0);
                let box_x1 = best_end;
                let mut box_dark = 0u32;
                let mut box_red = 0u32;
                let mut box_white = 0u32;
                let mut box_tot = 0u32;
                let mut bx = box_x0;
                while bx < box_x1 {
                    let mut by = y0;
                    while by < y0 + bar_h {
                        let (b, g, r) = bottom_right.pixel_bgr(bx as u32, by as u32);
                        if is_crimson(b, g, r) {
                            box_red += 1;
                        } else if is_bright_label(b, g, r) {
                            box_white += 1;
                        } else if is_dark_button(b, g, r) {
                            box_dark += 1;
                        }
                        box_tot += 1;
                        by += 2;
                    }
                    bx += col_step;
                }
                // Verify clean non-crimson margins above and below the bar so random red surfaces fail.
                let margin_red_low = |my: usize| -> bool {
                    if my >= h {
                        return true;
                    }
                    let mut mr = 0u32;
                    let mut mt = 0u32;
                    let mut mx = box_x0;
                    while mx < box_x1 {
                        let (b, g, r) = bottom_right.pixel_bgr(mx as u32, my as u32);
                        if is_crimson(b, g, r) {
                            mr += 1;
                        }
                        mt += 1;
                        mx += col_step;
                    }
                    mt == 0 || mr * 100 < mt * 15
                };
                let above_y = y0.saturating_sub((bar_h / 2).max(6));
                let below_y = (y0 + bar_h + (bar_h / 2).max(6)).min(h.saturating_sub(1));
                if box_tot >= 60
                    && box_dark * 100 >= box_tot * 28
                    && (box_dark + box_red) * 100 >= box_tot * 56
                    && box_white >= 6
                    && box_white * 100 <= box_tot * 32
                    && margin_red_low(above_y)
                    && margin_red_low(below_y)
                {
                    return true;
                }
            }
        }
        y0 += y_step;
    }
    false
}

/// Instant (< 0.05 ms) zero-OCR detector for DBD's unmistakable bottom-left `< QUIT [ESC]` /
/// `< BACK [ESC]` menu navigation pill present in the Main Menu, Play Submenu, Killer/Survivor
/// Lobbies, Custom Game, Bloodweb, Loadout, Store, and Pause Menu — NEVER in live gameplay!
/// Runs directly on the already-captured left HUD strip (works across all languages and 70..115% UI scales).
pub fn is_menu_esc_bar(left_hud: &Frame) -> bool {
    if !left_hud.is_valid() || left_hud.width < 120 || left_hud.height < 360 {
        return false;
    }
    let res_k = left_hud.height as f32 / 1080.0;
    let rx0 = (48.0 * res_k).round() as i32;
    let ry0 = (955.0 * res_k).round() as i32;
    let rw = (260.0 * res_k).round().max(40.0) as i32;
    let rh = (96.0 * res_k).round().max(24.0) as i32;
    let roi = left_hud.crop(rx0, ry0, rw, rh);
    if !roi.is_valid() || roi.width < 40 || roi.height < 20 {
        return false;
    }
    let w = roi.width as usize;
    let h = roi.height as usize;

    let is_chevron_red = |b: u8, g: u8, r: u8| -> bool {
        let rg = r.saturating_sub(g);
        let gb = g.saturating_sub(b);
        r >= 88 && rg >= 35 && r >= b.saturating_add(35) && u32::from(gb) * 3 <= u32::from(rg)
    };
    let is_bright_text = |b: u8, g: u8, r: u8| -> bool {
        let min_c = b.min(g).min(r);
        let max_c = b.max(g).max(r);
        min_c >= 160 && max_c - min_c <= 48
    };

    // 1. Reject red-flooded scenes (e.g. RPD red carpet / bright flames covering bottom-left).
    let mut total_red = 0u32;
    let mut chev_cnt = 0u32;
    let mut chev_x0 = w;
    let mut chev_x1 = 0usize;
    let mut chev_y0 = h;
    let mut chev_y1 = 0usize;
    let left_limit = (w * 42) / 100;
    for y in 0..h {
        let row = roi.row_bytes(y as u32);
        for x in 0..w {
            let off = x * 4;
            if is_chevron_red(row[off], row[off + 1], row[off + 2]) {
                total_red += 1;
                if x < left_limit {
                    chev_cnt += 1;
                    chev_x0 = chev_x0.min(x);
                    chev_x1 = chev_x1.max(x);
                    chev_y0 = chev_y0.min(y);
                    chev_y1 = chev_y1.max(y);
                }
            }
        }
    }
    let total_px = (w * h).max(1) as u32;
    if total_red * 100 > total_px * 14 {
        return false;
    }

    // 2. Verify a compact crimson `<` chevron cluster exists on the left side of the pill.
    let min_chev_px = (28.0 * res_k * res_k).round().max(10.0) as u32;
    let max_chev_w = (30.0 * res_k).round().max(10.0) as usize;
    let min_chev_h = (10.0 * res_k).round().max(5.0) as usize;
    let max_chev_h = (42.0 * res_k).round().max(16.0) as usize;
    if chev_cnt < min_chev_px || chev_x1 < chev_x0 || chev_y1 < chev_y0 {
        return false;
    }
    let cw = chev_x1 - chev_x0 + 1;
    let ch = chev_y1 - chev_y0 + 1;
    if cw < 3 || cw > max_chev_w || ch < min_chev_h || ch > max_chev_h {
        return false;
    }

    // 3. Immediately right of the `<` chevron (`QUIT [ESC]` / `BACK [ESC]` / `ВЫХОД [ESC]` / `НАЗАД [ESC]`):
    //    require BOTH a dark translucent pill backdrop AND crisp white UI text strokes!
    let pad_y = (5.0 * res_k).round().max(2.0) as usize;
    let pill_y0 = chev_y0.saturating_sub(pad_y);
    let pill_y1 = (chev_y1 + pad_y + 1).min(h);
    let pill_x0 = (chev_x1 + 2).min(w);
    let pill_x1 = (chev_x1 + (165.0 * res_k).round().max(48.0) as usize).min(w);
    if pill_x1 <= pill_x0 + 20 || pill_y1 <= pill_y0 + 8 {
        return false;
    }

    let mut pill_dark = 0u32;
    let mut pill_white = 0u32;
    let mut pill_tot = 0u32;
    let mut white_transitions = 0u32;
    for y in pill_y0..pill_y1 {
        let row = roi.row_bytes(y as u32);
        let mut prev_w = false;
        for x in pill_x0..pill_x1 {
            let off = x * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let is_w = is_bright_text(b, g, r);
            if is_w {
                pill_white += 1;
                if !prev_w {
                    white_transitions += 1;
                }
            } else if b.max(g).max(r) <= 72 {
                pill_dark += 1;
            }
            prev_w = is_w;
            pill_tot += 1;
        }
    }
    if pill_tot < 120 {
        return false;
    }
    pill_dark * 100 >= pill_tot * 38
        && pill_white * 1000 >= pill_tot * 35
        && pill_white * 100 <= pill_tot * 42
        && white_transitions >= 18
}

/// Accept input only between fresh gameplay frames in the same match.
#[derive(Default)]
pub struct AutoStartGate {
    last_ready_frame: Option<(u64, Instant)>,
    confirmed: bool,
    pending: Option<(u64, Instant)>,
}

impl AutoStartGate {
    pub fn can_queue(&self, epoch: u64, now: Instant) -> bool {
        self.confirmed && self.last_ready_frame.is_some_and(|(seen_epoch, at)| {
            seen_epoch == epoch && now.saturating_duration_since(at) <= HUD_FRESHNESS
        })
    }

    pub fn queue(&mut self, epoch: u64, now: Instant) {
        if self.can_queue(epoch, now) && self.pending.is_none() {
            self.pending = Some((epoch, now));
        }
    }

    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    pub fn observe(&mut self, epoch: u64, captured_at: Instant, ready: bool) -> Option<Instant> {
        if !ready {
            *self = Self::default();
            return None;
        }
        if self.last_ready_frame == Some((epoch, captured_at)) {
            return None;
        }
        self.confirmed = self.last_ready_frame.is_some_and(|(previous_epoch, at)| {
            previous_epoch == epoch && captured_at > at && captured_at - at <= HUD_FRESHNESS
        });
        self.last_ready_frame = Some((epoch, captured_at));

        let (input_epoch, input_at) = self.pending?;
        if input_epoch != epoch || captured_at.saturating_duration_since(input_at) > HUD_FRESHNESS {
            self.cancel_pending();
        } else if self.confirmed && captured_at >= input_at + INPUT_SETTLE {
            self.cancel_pending();
            return Some(input_at);
        }
        None
    }
}

#[cfg(test)]
mod auto_start_tests {
    use super::*;

    #[test]
    fn killer_hud_from_the_recording_unblocks_the_armed_timer() {
        use crate::ds_tracker::HudGlyphDetector;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = HudGlyphDetector::load(&root.join("assets"));
        let frame_from_image = |mut rgba: image::RgbaImage| {
            for px in rgba.pixels_mut() { px.0.swap(0, 2); }
            Frame::from_bgra(rgba.width(), rgba.height(), rgba.into_raw())
        };
        let make_frame = |name, hud_pct| {
            let src = image::open(root.join(format!("tests/fixtures/1v1/{name}.png"))).unwrap().into_rgba8();
            let scale = f64::from(hud_pct) / 100.0;
            let w = (52.0 * scale).round() as u32;
            let h = (60.0 * scale).round() as u32;
            let x = (125.0 * scale).round() as i64 - i64::from(w / 2);
            let y = (1075.0 - 247.0 * scale).round() as i64 - i64::from(h / 2);
            let mut rgba = image::RgbaImage::from_pixel(460, 1080, image::Rgba([20, 20, 20, 255]));
            let patch = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut rgba, &patch, x, y);
            frame_from_image(rgba)
        };
        let names = ["killer-idle", "killer-before-attack", "killer-after-attack"];
        for hud_pct in [70, 85, 100] {
            let base = Instant::now();
            let mut gate = AutoStartGate::default();
            let mut timer = OneVOneLogic::new();
            timer.arm();
            for (index, name) in names.into_iter().enumerate() {
                let frame = make_frame(name, hud_pct);
                let (_, _, generic_hud) = glyphs.scan_frame(&frame, hud_pct);
                assert!(!generic_hud, "the hook counter cannot be treated as a portrait or nickname");
                assert!(killer_match_hud_visible(&frame, hud_pct), "HUD missed on {name} ({hud_pct}%)");
                if index == 2 {
                    gate.queue(1, base + Duration::from_millis(300));
                }
                if let Some(pressed_at) = gate.observe(
                    1,
                    base + Duration::from_millis(index as u64 * 240),
                    killer_match_hud_visible(&frame, hud_pct),
                ) {
                    assert!(timer.trigger_auto_start_at(pressed_at));
                }
            }
            assert_eq!(timer.state, OneVOneState::Running);
        }
        for name in [
            "tests/fixtures/bloodweb/10_3_0_level14.png",
            "tests/fixtures/teammate-perks/live-tabslice.png",
        ] {
            let image = image::open(root.join(name)).unwrap().into_rgba8();
            assert!(!killer_match_hud_visible(&frame_from_image(image), 100), "non-match HUD on {name}");
        }
    }

    #[test]
    fn match_input_waits_for_a_new_gameplay_frame_and_keeps_its_timestamp() {
        let mut gate = AutoStartGate::default();
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);

        gate.queue(1, at(0)); // Lobby click.
        assert_eq!(gate.observe(1, at(100), true), None);
        assert_eq!(gate.observe(1, at(100), true), None); // Cached copy of the same frame.
        assert!(!gate.can_queue(1, at(100)));
        assert_eq!(gate.observe(1, at(340), true), None);
        assert!(gate.can_queue(1, at(390)));
        gate.queue(1, at(400));
        assert_eq!(gate.observe(1, at(430), true), None);
        assert_eq!(gate.observe(1, at(640), true), Some(at(400)));
        assert_eq!(gate.observe(1, at(880), true), None);
    }

    #[test]
    fn loss_of_playable_hud_and_match_change_discard_the_click() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut gate = AutoStartGate::default();
        for epoch in 1..=2 {
            gate.observe(epoch, at(0), true);
            gate.observe(epoch, at(240), true);
            gate.queue(epoch, at(300));
            if epoch == 1 {
                assert_eq!(gate.observe(epoch, at(480), false), None); // Mori or exit.
                assert_eq!(gate.observe(epoch, at(600), true), None);
                assert_eq!(gate.observe(epoch, at(840), true), None);
            } else {
                assert_eq!(gate.observe(epoch + 1, at(480), true), None);
                assert_eq!(gate.observe(epoch + 1, at(720), true), None);
                assert!(!gate.can_queue(epoch + 1, at(1121)));
            }
        }
    }

    #[test]
    fn menu_esc_bar_and_modern_split_play_bar_block_non_match_screens_but_reject_straw() {
        // 1. Main Menu bottom-left `< QUIT [ESC]` pill on 460x1080 left strip -> detected!
        let mut menu_left = Frame::from_bgra(460, 1080, vec![28; 460 * 1080 * 4]);
        {
            let raw = menu_left.bgra_mut();
            // Crimson `<` chevron at x = 100..111, y = 992..1016
            for y in 992..1016usize {
                for x in 100..111usize {
                    let off = (y * 460 + x) * 4;
                    raw[off] = 28;
                    raw[off + 1] = 24;
                    raw[off + 2] = 175;
                }
            }
            // Bright white `QUIT [ESC]` strokes inside dark pill to the right (x = 122..230)
            for y in 996..1012usize {
                for x in (122..230usize).step_by(4) {
                    let off = (y * 460 + x) * 4;
                    raw[off] = 235;
                    raw[off + 1] = 235;
                    raw[off + 2] = 235;
                }
            }
        }
        assert!(is_menu_esc_bar(&menu_left), "bottom-left < QUIT [ESC] pill must be detected");

        // 2. Empty dark gameplay corner & solid red RPD floor -> rejected!
        let dark_gameplay = Frame::from_bgra(460, 1080, vec![22; 460 * 1080 * 4]);
        assert!(!is_menu_esc_bar(&dark_gameplay));
        let mut red_floor = Frame::from_bgra(460, 1080, vec![0; 460 * 1080 * 4]);
        for px in red_floor.bgra_mut().chunks_exact_mut(4) {
            px[0] = 25;
            px[1] = 20;
            px[2] = 165;
            px[3] = 255;
        }
        assert!(!is_menu_esc_bar(&red_floor));

        // 3. Modern Survivor Lobby split PLAY bar (dark left with white text + crimson right smear)
        let mut split_lobby = Frame::from_bgra(576, 194, vec![24; 576 * 194 * 4]);
        {
            let raw = split_lobby.bgra_mut();
            // Dark bar + white PLAY text at x = 120..220, y = 78..112 (2px letter stems)
            for y in 84..106usize {
                for x in (130..210usize).step_by(6) {
                    for dx in 0..2usize {
                        let off = (y * 576 + x + dx) * 4;
                        raw[off] = 235;
                        raw[off + 1] = 235;
                        raw[off + 2] = 235;
                    }
                }
            }
            // Crimson smear at x = 230..360, y = 78..112
            for y in 78..112usize {
                for x in 230..360usize {
                    let off = (y * 576 + x) * 4;
                    raw[off] = 22;
                    raw[off + 1] = 18;
                    raw[off + 2] = 148;
                }
            }
        }
        assert!(is_lobby_play_button_bar(&split_lobby), "modern dark-left + crimson-right PLAY bar must match");

        // 4. Rotten Fields golden-orange straw + dark bottom taskbar must NOT falsely match PLAY bar!
        let mut straw = Frame::from_bgra(576, 194, vec![0; 576 * 194 * 4]);
        {
            let raw = straw.bgra_mut();
            for y in 0..154usize {
                for x in 0..576usize {
                    let off = (y * 576 + x) * 4;
                    raw[off] = 48;
                    raw[off + 1] = 104;
                    raw[off + 2] = 152;
                    raw[off + 3] = 255;
                }
            }
            for y in 154..194usize {
                for x in 0..576usize {
                    let off = (y * 576 + x) * 4;
                    raw[off..off + 3].fill(20);
                    raw[off + 3] = 255;
                }
            }
        }
        assert!(!is_lobby_play_button_bar(&straw), "golden-orange Rotten Fields straw must NOT match PLAY bar");
    }
}

#[derive(Debug, Clone)]
pub struct ChaseRound {
    pub survivor: usize, // 0 or 1
    pub seconds: f64,
}

pub struct OneVOneLogic {
    pub state: OneVOneState,
    pub survivor: usize,
    pub rounds: Vec<ChaseRound>,
    pub score: [i32; 2],
    started_at: Option<Instant>,
    accum: f64,
    round_started_automatically: bool,
    auto_rearm_at: Option<Instant>,
    pub last_stop_reason: String,
}

#[cfg(test)]
mod round_lifecycle_tests {
    use super::*;

    #[test]
    fn automatic_rounds_rearm_after_a_down_and_manual_stop() {
        let t0 = Instant::now();
        let mut timer = OneVOneLogic::new();
        assert!(timer.auto_arm_if_ready(t0));
        let started = t0 + Duration::from_secs(1);
        assert!(timer.trigger_auto_start_at(started));
        timer.arm();
        assert!(!timer.stop_on_down(true, 3, t0));
        let down = started + Duration::from_secs(5);
        assert!(timer.stop_on_down(true, 3, down));
        assert_eq!(timer.rounds[0].seconds, 5.0);
        assert!(!timer.auto_arm_if_ready(down + Duration::from_secs(1)));
        assert!(timer.auto_arm_if_ready(down + Duration::from_secs(2)));
        assert!(timer.trigger_auto_start_at(down + Duration::from_secs(3)));
        timer.stop_at(true, 3, "manual", down + Duration::from_secs(7));
        assert_eq!(timer.rounds[1].seconds, 4.0);
        assert!(timer.auto_arm_if_ready(down + Duration::from_secs(7)));
        assert!(timer.cancel_auto_round_on_match_end());
        assert_eq!(timer.state, OneVOneState::Idle);
        assert_eq!(timer.rounds.len(), 2);
    }
}

impl OneVOneLogic {
    pub fn new() -> Self {
        Self {
            state: OneVOneState::Idle,
            survivor: 0,
            rounds: Vec::new(),
            score: [0, 0],
            started_at: None,
            accum: 0.0,
            round_started_automatically: false,
            auto_rearm_at: None,
            last_stop_reason: String::new(),
        }
    }

    pub fn elapsed(&self) -> f64 {
        self.elapsed_at(Instant::now())
    }

    fn elapsed_at(&self, now: Instant) -> f64 {
        match self.state {
            OneVOneState::Running => {
                self.accum + self.started_at.map(|s| now.saturating_duration_since(s).as_secs_f64()).unwrap_or(0.0)
            }
            OneVOneState::Paused => self.accum,
            _ => 0.0,
        }
    }

    /// Arm for Auto-Start (next Ctrl / LMB triggers start)
    pub fn arm(&mut self) {
        if matches!(self.state, OneVOneState::Running | OneVOneState::Paused) {
            return;
        }
        self.reset_round(true);
        self.last_stop_reason.clear();
    }

    pub fn auto_arm_if_ready(&mut self, now: Instant) -> bool {
        if self.state != OneVOneState::Idle || self.auto_rearm_at.is_some_and(|at| now < at) {
            return false;
        }
        self.arm();
        true
    }

    /// Trigger start from Armed (called on Ctrl / LMB when auto_mode enabled)
    pub fn trigger_auto_start_at(&mut self, input_at: Instant) -> bool {
        if self.state != OneVOneState::Armed {
            return false;
        }
        self.accum = 0.0;
        self.started_at = Some(input_at);
        self.round_started_automatically = true;
        self.state = OneVOneState::Running;
        true
    }

    pub fn auto_round_in_progress(&self) -> bool {
        self.round_started_automatically
            && matches!(self.state, OneVOneState::Running | OneVOneState::Paused)
    }

    pub fn cancel_auto_round_on_match_end(&mut self) -> bool {
        if self.state != OneVOneState::Armed && !self.auto_round_in_progress() {
            self.auto_rearm_at = None;
            return false;
        }
        self.reset_round(false);
        self.last_stop_reason = "match_end".into();
        true
    }

    pub fn main_toggle(&mut self, auto_score: bool, min_sec: i32) {
        match self.state {
            OneVOneState::Idle | OneVOneState::Armed => {
                self.accum = 0.0;
                self.round_started_automatically = false;
                self.started_at = Some(Instant::now());
                self.state = OneVOneState::Running;
            }
            OneVOneState::Running | OneVOneState::Paused => {
                self.stop(auto_score, min_sec, "manual");
            }
        }
    }

    pub fn pause(&mut self) {
        match self.state {
            OneVOneState::Running => {
                self.accum = self.elapsed();
                self.started_at = None;
                self.state = OneVOneState::Paused;
            }
            OneVOneState::Paused => {
                self.started_at = Some(Instant::now());
                self.state = OneVOneState::Running;
            }
            _ => {}
        }
    }

    pub fn stop(&mut self, auto_score: bool, min_sec: i32, reason: &str) {
        self.stop_at(auto_score, min_sec, reason, Instant::now());
    }

    pub fn stop_on_down(&mut self, auto_score: bool, min_sec: i32, captured_at: Instant) -> bool {
        if self.state != OneVOneState::Running || self.started_at.is_none_or(|at| captured_at < at) {
            return false;
        }
        self.stop_at(auto_score, min_sec, "auto_down", captured_at);
        self.auto_rearm_at = Some(captured_at + Duration::from_secs(2));
        true
    }

    fn stop_at(&mut self, auto_score: bool, min_sec: i32, reason: &str, now: Instant) {
        if self.state != OneVOneState::Running && self.state != OneVOneState::Paused {
            return;
        }
        let t = self.elapsed_at(now).max(0.0);
        self.rounds.push(ChaseRound {
            survivor: self.survivor,
            seconds: t,
        });
        self.reset_round(false);
        self.last_stop_reason = reason.to_string();
        if auto_score {
            self.rescore(min_sec);
        }
        self.survivor = 1 - self.survivor;
    }

    pub fn reset_round(&mut self, auto_mode: bool) {
        self.started_at = None;
        self.accum = 0.0;
        self.round_started_automatically = false;
        self.auto_rearm_at = None;
        self.state = if auto_mode { OneVOneState::Armed } else { OneVOneState::Idle };
    }

    /// Starts the chase timer cleanly from Meme Chase detection (from `Idle` or `Armed`).
    /// Does nothing if already `Running` or `Paused` so it never conflicts with an active round!
    #[cfg(test)]
    pub fn start_from_chase(&mut self) -> bool {
        if matches!(self.state, OneVOneState::Idle | OneVOneState::Armed) {
            self.state = OneVOneState::Running;
            self.started_at = Some(Instant::now());
            self.accum = 0.0;
            self.round_started_automatically = false;
            self.last_stop_reason.clear();
            true
        } else {
            false
        }
    }

    pub fn undo(&mut self, auto_score: bool, min_sec: i32) {
        if self.state == OneVOneState::Running || self.state == OneVOneState::Paused {
            self.reset_round(false);
            return;
        }
        if let Some(last) = self.rounds.pop() {
            self.survivor = last.survivor;
            self.state = OneVOneState::Idle;
            if auto_score {
                self.rescore(min_sec);
            }
        }
    }

    pub fn swap(&mut self) {
        if matches!(self.state, OneVOneState::Idle | OneVOneState::Armed) {
            self.survivor = 1 - self.survivor;
        }
    }

    pub fn reset_match(&mut self) {
        self.rounds.clear();
        self.score = [0, 0];
        self.survivor = 0;
        self.reset_round(false);
        self.last_stop_reason.clear();
    }

    pub fn rescore(&mut self, min_sec: i32) {
        self.score = [0, 0];
        let mut pending: Option<&ChaseRound> = None;
        for r in &self.rounds {
            match pending {
                None => pending = Some(r),
                Some(p) if p.survivor == r.survivor => pending = Some(r),
                Some(p) => {
                    if p.seconds.min(r.seconds) >= min_sec as f64 {
                        // Use floor() consistently with format_time() so displayed centiseconds match scoring!
                        let a = (p.seconds * 100.0).floor() as i64;
                        let b = (r.seconds * 100.0).floor() as i64;
                        if a != b {
                            let winner = if a > b { p.survivor } else { r.survivor };
                            self.score[winner] += 1;
                        }
                    }
                    pending = None;
                }
            }
        }
    }

    /// Computes the exact currently-unpaired pending round using the same pairing rule as `rescore()`,
    /// so warning colors stay 100% in sync even after `swap()` or consecutive same-player rounds!
    pub fn pending_round(&self) -> Option<&ChaseRound> {
        let mut pending: Option<&ChaseRound> = None;
        for r in &self.rounds {
            match pending {
                None => pending = Some(r),
                Some(p) if p.survivor == r.survivor => pending = Some(r),
                Some(_) => pending = None,
            }
        }
        pending
    }

    /// Returns `(times [p0, p1], warn_state: 0=normal, 1=warn20s orange, 2=warn10s red, 3=winning green)`
    pub fn shown(&self) -> ([f64; 2], u8) {
        let mut times = [0.0f64; 2];
        for r in &self.rounds {
            times[r.survivor] = r.seconds;
        }
        if self.state == OneVOneState::Running || self.state == OneVOneState::Paused {
            times[self.survivor] = self.elapsed();
        }
        let mut warn = 0u8;
        if self.state == OneVOneState::Running {
            let other = 1 - self.survivor;
            if let Some(p) = self.pending_round() {
                if p.survivor == other && p.seconds > 0.5 {
                    let delta = p.seconds - times[self.survivor];
                    if delta <= 0.0 {
                        warn = 3; // winning
                    } else if delta <= 10.0 {
                        warn = 2; // <10s
                    } else if delta <= 20.0 {
                        warn = 1; // <20s
                    }
                }
            }
        }
        (times, warn)
    }

    pub fn format_time(secs: f64, show_ms: bool) -> String {
        let s = if secs.is_finite() && secs >= 0.0 { secs } else { 0.0 };
        let total_cs = (s * 100.0).floor() as u64;
        let m = total_cs / 6000;
        let rem = total_cs % 6000;
        if show_ms {
            format!("{}:{:02}.{:02}", m, rem / 100, rem % 100)
        } else {
            format!("{}:{:02}", m, rem / 100)
        }
    }
}

/// Crisp, flat modern dark 1v1 Timer renderer (large legible names & digits, ZERO Liquid Glass / blur!)
pub fn render_timer_overlay(cfg: &Config, logic: &OneVOneLogic) -> Pixmap {
    let scale = (cfg.timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let base_w = 560.0f32;
    let base_h = if cfg.timer_style == 1 { 108.0 } else { 114.0 };
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = if cfg.use_square_font || cfg.timer_style == 1 {
        &fb.square
    } else {
        &fb.ui_bold
    };

    let s = |v: f32| v * scale;
    let glass = cfg.ui_theme.is_glass();
    let radius = if glass { 15.0 } else { 10.0 };

    if glass {
        glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius));
    } else {
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), [14, 16, 22, 238]);
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(1.5), [44, 50, 66, 255]);
        fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), [acc.c1[0], acc.c1[1], acc.c1[2], 255]);
    }

    // Center score column
    let score_x = s(221.0);
    let score_w = s(118.0);
    if glass {
        for edge in [score_x, score_x + score_w] {
            fill_round_rect(&mut pm, edge, s(11.0), s(1.0), s(base_h - 22.0), s(0.5), [211, 224, 255, 52]);
        }
    } else {
        fill_round_rect(&mut pm, score_x, s(11.0), score_w, s(base_h - 22.0), s(8.0), [22, 26, 36, 255]);
        stroke_round_rect(&mut pm, score_x, s(11.0), score_w, s(base_h - 22.0), s(8.0), s(1.0), [52, 58, 76, 255]);
    }

    let score_txt = format!("{} : {}", logic.score[0], logic.score[1]);
    draw_text(&mut pm, digit_font, &score_txt, score_x, s(17.0), score_w, s(38.0), [245, 247, 252, 255], TextAlign::Center, true);

    let (badge_txt, badge_col) = match logic.state {
        OneVOneState::Running => (cfg.ui_lang.t("ИДЁТ", "LIVE"), [16, 185, 129, 255]),
        OneVOneState::Armed => (cfg.ui_lang.t("ВЗВЕДЁН", "ARMED"), [245, 158, 11, 255]),
        OneVOneState::Paused => (cfg.ui_lang.t("ПАУЗА", "PAUSED"), [234, 179, 8, 255]),
        OneVOneState::Idle => (cfg.ui_lang.t("ГОТОВ", "READY"), [140, 150, 170, 255]),
    };
    fill_round_rect(&mut pm, score_x + s(14.0), s(base_h - 36.0), score_w - s(28.0), s(20.0), s(5.0), [badge_col[0], badge_col[1], badge_col[2], 45]);
    draw_text(&mut pm, &fb.ui_bold, badge_txt, score_x, s(base_h - 33.5), score_w, s(13.5), badge_col, TextAlign::Center, false);

    // Player 1 (Left) & Player 2 (Right) — generous width for big bold names & 40px digits!
    let sides = [
        (0usize, s(11.0), s(202.0), &cfg.player1),
        (1usize, s(347.0), s(202.0), &cfg.player2),
    ];

    for (idx, sx, sw, name) in sides {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Armed | OneVOneState::Paused);
        let card_bg = if is_active {
            [24, 29, 42, 255]
        } else if is_selected {
            [20, 24, 34, 255]
        } else {
            [18, 21, 29, 255]
        };
        let border_col = if is_active {
            match warn {
                3 => [16, 185, 129, 255],
                2 => [239, 68, 68, 255],
                1 => [249, 115, 22, 255],
                _ => [acc.c1[0], acc.c1[1], acc.c1[2], 255],
            }
        } else if is_selected {
            // Subtle accent outline in Idle so Swap (F4) gives immediate visual feedback!
            [acc.c1[0], acc.c1[1], acc.c1[2], 145]
        } else {
            [36, 41, 56, 255]
        };

        if glass {
            if is_selected {
                let tint = [border_col[0], border_col[1], border_col[2], 34];
                fill_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(10.0), tint);
                fill_round_rect(&mut pm, sx + s(14.0), s(10.0), sw - s(28.0), s(1.5), s(1.0), border_col);
            }
        } else {
            fill_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(8.0), card_bg);
            stroke_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(8.0), if is_active { s(1.8) } else { s(1.0) }, border_col);
        }

        let name_col = if is_active { [248, 250, 255, 255] } else { [186, 194, 212, 255] };
        draw_text(&mut pm, &fb.ui_bold, &name.to_uppercase(), sx + s(8.0), s(16.0), sw - s(16.0), s(18.5), name_col, TextAlign::Center, false);

        let time_col = if is_active {
            match warn {
                3 => [52, 211, 153, 255],
                2 => [248, 113, 113, 255],
                1 => [251, 146, 60, 255],
                _ => [255, 255, 255, 255],
            }
        } else {
            [225, 230, 242, 255]
        };

        let t_str = OneVOneLogic::format_time(times[idx], cfg.timer_show_ms);
        draw_text(&mut pm, digit_font, &t_str, sx + s(4.0), s(44.0), sw - s(8.0), s(40.0), time_col, TextAlign::Center, true);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

#[cfg(test)]
mod lobby_bar_tests {
    use super::*;

    fn fill_rect(buf: &mut [u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, b: u8, g: u8, r: u8) {
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                buf[i] = b;
                buf[i + 1] = g;
                buf[i + 2] = r;
                buf[i + 3] = 255;
            }
        }
    }

    #[test]
    fn lobby_play_button_bar_detects_crimson_button_and_rejects_gameplay_and_red_carpet() {
        let (w, h) = (576usize, 194usize);

        // 1. DBD 100% UI scale Killer/Survivor Lobby crimson PLAY bar with white letters + dark top/bottom margins
        let mut play_100 = vec![22u8; w * h * 4];
        fill_rect(&mut play_100, w, 90, 74, 510, 134, 26, 24, 165); // crimson bar
        for gx in (240..360).step_by(24) {
            fill_rect(&mut play_100, w, gx, 90, gx + 6, 118, 240, 240, 240); // white "PLAY" stems
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, play_100)),
            "100% UI scale crimson PLAY button must be detected"
        );

        // 2. DBD 70% UI scale narrower crimson READY bar (width 240px = 41.7% of crop)
        let mut play_70 = vec![20u8; w * h * 4];
        fill_rect(&mut play_70, w, 250, 96, 490, 142, 24, 22, 150);
        for gx in (320..420).step_by(20) {
            fill_rect(&mut play_70, w, gx, 108, gx + 5, 130, 235, 235, 235);
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, play_70)),
            "70% UI scale crimson READY button must be detected"
        );

        // 3. RPD red carpet extending to bottom screen edge + white perk icon -> MUST reject!
        let mut rpd_carpet = vec![28u8; w * h * 4];
        fill_rect(&mut rpd_carpet, w, 40, 82, 540, h, 24, 24, 140); // hits y = 93..100%!
        fill_rect(&mut rpd_carpet, w, 410, 100, 445, 135, 230, 230, 230); // perk white icon
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, rpd_carpet)),
            "Red floor/carpet reaching bottom screen edge must NOT falsely match Lobby PLAY bar"
        );

        // 4. Solid red wall / screen flash -> MUST reject!
        let mut red_wall = vec![0u8; w * h * 4];
        fill_rect(&mut red_wall, w, 0, 0, w, h, 20, 20, 160);
        fill_rect(&mut red_wall, w, 250, 90, 320, 110, 240, 240, 240);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, red_wall)),
            "Solid red wall/flash must NOT falsely match Lobby PLAY bar"
        );

        // 5. In-match 4-perk diamond (including pink/red perk diamond, width ~76px << 36% of 576px) -> MUST reject!
        let mut perks = vec![24u8; w * h * 4];
        fill_rect(&mut perks, w, 390, 72, 466, 136, 30, 22, 155); // single narrow perk diamond
        fill_rect(&mut perks, w, 418, 92, 438, 116, 235, 235, 235);
        assert!(
            !is_lobby_play_button_bar(&Frame::from_bgra(w as u32, h as u32, perks)),
            "In-match perk diamond must NOT falsely match wide Lobby PLAY bar"
        );

        // 6. Dark blank frame -> MUST reject!
        assert!(!is_lobby_play_button_bar(&Frame::from_bgra(
            w as u32,
            h as u32,
            vec![12u8; w * h * 4]
        )));

        // 7. 32:9 ultrawide (`w = 1024, h = 194`) at 70% UI scale: button is still ~230px wide
        //    (height-scaled, only ~22% of ultrawide crop width) -> MUST still be detected!
        let uw_w = 1024usize;
        let mut uw_play_70 = vec![20u8; uw_w * h * 4];
        fill_rect(&mut uw_play_70, uw_w, 720, 96, 950, 142, 24, 22, 152);
        for gx in (780..890).step_by(20) {
            fill_rect(&mut uw_play_70, uw_w, gx, 108, gx + 5, 130, 235, 235, 235);
        }
        assert!(
            is_lobby_play_button_bar(&Frame::from_bgra(uw_w as u32, h as u32, uw_play_70)),
            "32:9 ultrawide 70% UI scale crimson PLAY bar must be detected"
        );
    }
}
