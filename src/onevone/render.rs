use tiny_skia::Pixmap;

use crate::config::Config;
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, stroke_round_rect, TextAlign};

use super::logic::{OneVOneLogic, OneVOneState};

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
