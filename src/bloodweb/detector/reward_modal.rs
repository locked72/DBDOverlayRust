use super::super::*;
use super::BloodwebDetector;

impl BloodwebDetector {
    /// Detects the Prestige Reward / Unlock modal ("UNLOCKED" / "РАЗБЛОКИРОВАНО" / "НАВЫКИ РАЗБЛОКИРОВАНЫ"
    /// + bottom-right "OK" button) and returns the clickable `(x, y)` coordinates in window-local pixels!
    #[cfg(test)]
    pub fn find_reward_ok_button(frame: &Frame, ocr: &WinOcr) -> Option<(i32, i32)> {
        Self::find_reward_ok_button_ex(frame, ocr, false)
    }

    pub fn find_reward_ok_button_ex(
        frame: &Frame,
        ocr: &WinOcr,
        allow_titleless_ok: bool,
    ) -> Option<(i32, i32)> {
        if !frame.is_valid() {
            return None;
        }
        let view = if frame.viewport_size.is_some() {
            frame.clone()
        } else {
            frame.clone().into_game_view()
        };
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let frame = &view;
        let w = frame.width as i32;
        let h = frame.height as i32;
        // 1. Check bottom-right OK button zone (76%..95% x, 76%..94% y)
        let ok_roi = frame.crop(
            (w as f32 * 0.76) as i32,
            (h as f32 * 0.76) as i32,
            (w as f32 * 0.19) as i32,
            (h as f32 * 0.18) as i32,
        );
        let pages = ocr.recognize_positioned(&ok_roi, true);
        let button = pages.iter().flatten().find(|line| is_reward_ok_token(&line.text))?;
        let click_pt = {
            let (x1, y1, x2, y2) = button.bounds;
            (
                dx + ok_roi.origin_x - frame.origin_x + ((x1 + x2) * 0.5).round() as i32,
                dy + ok_roi.origin_y - frame.origin_y + ((y1 + y2) * 0.5).round() as i32,
            )
        };
        // 2. Confirm top-center reward banner using fast RU+EN mode (widened ROI for 70-100% UI scale
        //    and multi-line Russian titles like "ОБЩИЕ НАВЫКИ РАЗБЛОКИРОВАНЫ" / "АМУЛЕТ РАЗБЛОКИРОВАН").
        let title_roi = frame.crop(
            (w as f32 * 0.16) as i32,
            (h as f32 * 0.10) as i32,
            (w as f32 * 0.68) as i32,
            (h as f32 * 0.32) as i32,
        );
        let mut title_lines = ocr.recognize_frame_with_mode(&title_roi, 1);
        let mut has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        if !has_title {
            // Fall back to all installed Windows OCR languages (DE/FR/ES/PL/IT/PT/JA/KO/ZH/TH).
            title_lines = ocr.recognize_frame(&title_roi);
            has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        }
        if has_title {
            return Some(click_pt);
        }
        // Fallback while explicitly awaiting post-Prestige modal dismissal on systems where Windows lacks
        // the Russian OCR language pack (so Cyrillic title fails to OCR even though bottom-right "OK" reads cleanly!).
        if allow_titleless_ok && is_strict_ok_token(&button.text) {
            return Some(click_pt);
        }
        None
    }

}

pub(in crate::bloodweb) fn is_strict_ok_token(raw: &str) -> bool {
    let folded = crate::map_overlay::fold(raw);
    let toks: Vec<&str> = folded.split_whitespace().collect();
    match toks.as_slice() {
        ["ok"] | ["ок"] | ["oк"] | ["оk"] | ["0k"] | ["0к"] => true,
        // DBD draws a vertical red accent bar right next to the OK label that OCR often reads as `I` / `l` / `1`
        // (either separated by a space or merged into a single token like `oki`/`okl`/`ok1`/`ок1`).
        ["oki" | "okl" | "ok1" | "окі" | "ок1" | "окl" | "iok" | "lok" | "1ok"] => true,
        ["ok" | "ок" | "oк" | "оk" | "0k" | "0к", "i" | "l" | "1"]
        | ["i" | "l" | "1", "ok" | "ок" | "oк" | "оk" | "0k" | "0к"] => true,
        _ => false,
    }
}

pub(in crate::bloodweb) fn is_reward_ok_token(raw: &str) -> bool {
    if is_strict_ok_token(raw) {
        return true;
    }
    let folded = crate::map_overlay::fold(raw);
    matches!(
        folded.as_str(),
        "продолжить" | "continue" | "принять" | "закрыть" | "далее" | "подтвердить" | "accept" | "close" | "next"
    )
}

pub(in crate::bloodweb) fn is_reward_modal_title(raw: &str) -> bool {
    let f = crate::map_overlay::fold(raw);
    const STEMS: &[&str] = &[
        "unlocked",
        "unlock",
        "prestige",
        "reward",
        "perk",
        "charm",
        "blood soaked",
        "bloody",
        "outfit",
        "shared",
        "teachable",
        "level",
        "разблокиров",
        "получен",
        "открыт",
        "навык",
        "амулет",
        "общие",
        "окровавлен",
        "одежд",
        "костюм",
        "наград",
        "престиж",
        "уровень",
        "обучаем",
        "предмет",
        "подношен",
        "freigeschaltet",
        "debloque",
        "desbloqueado",
        "sbloccato",
        "odblokowano",
    ];
    STEMS.iter().any(|stem| f.contains(stem))
}

