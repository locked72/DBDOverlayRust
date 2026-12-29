use std::path::{Path, PathBuf};
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, Transform,
};

use crate::config::Config;
use crate::onevone::accent;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, measure_text,
    streak_glass_plate, stroke_round_rect, TextAlign,
};

pub const POPULAR_CHARACTERS: &[&str] = &[
    // General
    "All Killers (Общий)",
    "Survivor (Escape Streak)",
    // All 45 Killers
    "The Slasher (Джейсон)",
    "The Terrifier (Арт Клоун)",
    "The Judgment (Суд)",
    "The First (Первый / Генри)",
    "The Krasue (Красуэ)",
    "The Animatronic (Спрингтрап)",
    "The Ghoul (Гуль / Канеки)",
    "The Houndmaster (Егерь)",
    "The Dark Lord (Дракула)",
    "The Lich (Векна)",
    "The Unknown (Неведомое)",
    "The Good Guy (Чаки)",
    "The Xenomorph (Чужой)",
    "The Singularity (Сингулярность)",
    "The Skull Merchant (Торговка)",
    "The Knight (Рыцарь)",
    "The Mastermind (Вескер)",
    "The Dredge (Грязь)",
    "The Onryo (Садако)",
    "The Artist (Художница)",
    "The Cenobite (Пинхед)",
    "The Nemesis (Немезис)",
    "The Trickster (Трюкач)",
    "The Twins (Близнецы)",
    "The Blight (Мор)",
    "The Executioner (Палач)",
    "The Deathslinger (Стрелок)",
    "The Oni (Они)",
    "The Demogorgon (Демогоргон)",
    "The Ghost Face (Гоуст Фейс)",
    "The Plague (Чума)",
    "The Legion (Легион)",
    "The Spirit (Дух)",
    "The Clown (Клоун)",
    "The Pig (Свинья)",
    "The Nightmare (Кошмар / Фредди)",
    "The Cannibal (Бубба)",
    "The Huntress (Охотница)",
    "The Doctor (Доктор)",
    "The Hag (Ведьма)",
    "The Shape (Майкл Майерс)",
    "The Nurse (Медсестра)",
    "The Hillbilly (Деревенщина)",
    "The Wraith (Призрак)",
    "The Trapper (Охотник)",
    // All 55 Survivors
    "Surv: Dwight Fairfield (Дуайт)",
    "Surv: Meg Thomas (Мэг)",
    "Surv: Claudette Morel (Клодетт)",
    "Surv: Jake Park (Джейк)",
    "Surv: Nea Karlsson (Нея)",
    "Surv: Laurie Strode (Лори Строуд)",
    "Surv: Ace Visconti (Эйс)",
    "Surv: Bill Overbeck (Билл)",
    "Surv: Feng Min (Фенг Мин)",
    "Surv: David King (Дэвид)",
    "Surv: Quentin Smith (Квентин)",
    "Surv: Detective Tapp (Тэпп)",
    "Surv: Kate Denson (Кейт)",
    "Surv: Adam Francis (Адам Фрэнсис)",
    "Surv: Jeff Johansen (Джефф)",
    "Surv: Jane Romero (Джейн Ромеро)",
    "Surv: Ash Williams (Эш Уильямс)",
    "Surv: Nancy Wheeler (Нэнси Уилер)",
    "Surv: Steve Harrington (Стив)",
    "Surv: Yui Kimura (Юи Кимура)",
    "Surv: Zarina Kassir (Зарина)",
    "Surv: Cheryl Mason (Шерил Мейсон)",
    "Surv: Felix Richter (Феликс)",
    "Surv: Elodie Rakoto (Элоди)",
    "Surv: Yun-Jin Lee (Юн-Джин Ли)",
    "Surv: Jill Valentine (Джилл)",
    "Surv: Leon S. Kennedy (Леон)",
    "Surv: Mikaela Reid (Микаэла)",
    "Surv: Jonah Vasquez (Джона)",
    "Surv: Yoichi Asakawa (Йоичи)",
    "Surv: Haddie Kaur (Хэдди Каур)",
    "Surv: Ada Wong (Ада Вонг)",
    "Surv: Rebecca Chambers (Ребекка)",
    "Surv: Vittorio Toscano (Витторио)",
    "Surv: Thalita Lyra (Талита Лира)",
    "Surv: Renato Lyra (Ренато Лира)",
    "Surv: Gabriel Soma (Габриэль Сома)",
    "Surv: Nicolas Cage (Николас Кейдж)",
    "Surv: Ellen Ripley (Эллен Рипли)",
    "Surv: Alan Wake (Алан Уэйк)",
    "Surv: Sable Ward (Сейбл)",
    "Surv: Aestri Yazar / The Troupe (Аэстри)",
    "Surv: Lara Croft (Лара Крофт)",
    "Surv: Trevor Belmont (Тревор Бельмонт)",
    "Surv: Taurie Cain (Тори Кейн)",
    "Surv: Orela Rose (Орела Роуз)",
    "Surv: Rick Grimes (Рик Граймс)",
    "Surv: Michonne Grimes (Мишонн)",
    "Surv: Vee Boonyasak (Ви Бунясак)",
    "Surv: Dustin Henderson (Дастин)",
    "Surv: Eleven (Одиннадцать / Оди)",
    "Surv: Kwon Tae-Young (Квон Тэ Ён)",
    "Surv: Sienna Shaw (Сиенна Шоу)",
    "Surv: Shane Wiigwaas (Шейн)",
    "Surv: Aurora Stardotter (Аврора)",
];

/// Returns only the characters matching the active Winstreak role (`Killer` or `Survivor`).
pub fn streak_characters_for_role(
    role: crate::config::StreakRole,
) -> impl Iterator<Item = &'static str> {
    POPULAR_CHARACTERS
        .iter()
        .copied()
        .filter(move |&ch| crate::config::StreakRole::for_character(ch) == role)
}

pub fn resolve_portrait_path(root: &Path, cfg: &Config) -> Option<PathBuf> {
    if !cfg.streak_portrait_path.is_empty() {
        let p = PathBuf::from(&cfg.streak_portrait_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let dir = root.join("assets").join("portraits");
    let low = cfg.streak_character.to_ascii_lowercase();
    let needle = if low.contains("slasher") {
        "theslasher"
    } else if low.contains("all killers") {
        "allkillers"
    } else if low.contains("survivor (escape") {
        "survivor_classic"
    } else if low.contains("leon") {
        "leonscottkennedy"
    } else if low.contains("tapp") {
        "davidtapp"
    } else if low.contains("troupe") || low.contains("aestri") {
        "thetroupe"
    } else if low.contains("yun-jin") || low.contains("yunjin") {
        "yunjinlee"
    } else if low.contains("michonne") {
        "michonnegrimes"
    } else if low.contains("eleven") {
        "eleven"
    } else {
        low.split('(')
            .next()
            .unwrap_or(&low)
            .trim()
            .trim_start_matches("surv:")
            .trim()
    };
    let clean: String = needle.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if !p.is_file() {
                continue;
            }
            let is_img = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp"))
                .unwrap_or(false);
            if !is_img {
                continue;
            }
            let fname = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let fclean: String = fname.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            if !clean.is_empty() && fclean.contains(&clean) {
                return Some(p);
            }
        }
    }
    None
}

pub struct StreakPortrait {
    silhouette: Option<Pixmap>,
    sampling: FilterQuality,
    fill_slot: bool,
}

impl StreakPortrait {
    pub fn new(original: image::RgbaImage) -> Self {
        let mut left = original.width();
        let mut top = original.height();
        let mut right = 0;
        let mut bottom = 0;
        for (x, y, pixel) in original.enumerate_pixels() {
            if pixel[3] != 0 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
        // Crop only empty space and prepare the premultiplied texture once.
        let silhouette = if right > left && bottom > top {
            Pixmap::new(right - left, bottom - top).map(|mut pixmap| {
                let width = pixmap.width() as usize;
                for (i, target) in pixmap.pixels_mut().iter_mut().enumerate() {
                    let [r, g, b, a] = original.get_pixel(left + (i % width) as u32, top + (i / width) as u32).0;
                    *target = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
                }
                pixmap
            })
        } else {
            None
        };
        Self { silhouette, sampling: FilterQuality::Bilinear, fill_slot: false }
    }

    pub(crate) fn competitive(original: image::RgbaImage, fill_slot: bool) -> Self {
        let mut portrait = Self::new(original);
        portrait.sampling = FilterQuality::Bicubic;
        portrait.fill_slot = fill_slot;
        portrait
    }

    fn draw(&self, target: &mut Pixmap, mut region: Rect, vertical_room: f32) {
        if let Some(silhouette) = &self.silhouette {
            if self.fill_slot {
                region = Rect::from_ltrb(
                    region.left(),
                    region.top() - vertical_room,
                    region.right(),
                    region.bottom() + vertical_room,
                )
                .unwrap_or(region);
            }
            let paint = PixmapPaint { quality: self.sampling, ..PixmapPaint::default() };
            target.draw_pixmap(0, 0, silhouette.as_ref(), &paint, portrait_contain_transform(silhouette, region), None);
        }
    }
}

const GLASS_PORTRAIT_HEIGHT: f32 = 115.0;
const GLASS_PORTRAIT_SLOT: f32 = 108.0;
const GLASS_PORTRAIT_GAP: f32 = 7.0;
const GLASS_PADDING: f32 = 11.0;
const GLASS_METRIC_GAP: f32 = 4.0;
const GLASS_METRIC_FONT: f32 = 25.0;
const GLASS_METRICS_RU: [&str; 3] = ["Серия", "Рекорд", "Мировой"];
const GLASS_METRICS_EN: [&str; 3] = ["Streak", "Best", "World"];

fn glass_metrics(lang: crate::config::UiLang) -> [&'static str; 3] {
    if lang.is_en() { GLASS_METRICS_EN } else { GLASS_METRICS_RU }
}

fn classic_glass_column(font: &ab_glyph::FontArc) -> f32 {
    static SQUARE_COLUMN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let compute = |f: &ab_glyph::FontArc| {
        let widest = ('0'..='9')
            .map(|digit| measure_text(f, &digit.to_string(), 22.0))
            .fold(0.0_f32, f32::max);
        let caption = GLASS_METRICS_RU
            .iter()
            .chain(GLASS_METRICS_EN.iter())
            .map(|label| measure_text(&fonts().ui_regular, label, 12.0))
            .fold(0.0_f32, f32::max);
        // Equal slots sized for the five-digit range in the settings. Wider saved
        // counters reduce their font locally instead of moving either neighbour.
        (widest * 5.0).max(caption).ceil() + 4.0
    };
    if std::ptr::eq(font, &fonts().square) {
        *SQUARE_COLUMN.get_or_init(|| compute(font))
    } else {
        compute(font)
    }
}

fn portrait_contain_transform(portrait: &Pixmap, region: Rect) -> Transform {
    let width = portrait.width() as f32;
    let height = portrait.height() as f32;
    let factor = (region.width() / width).min(region.height() / height);
    Transform::from_scale(factor, factor).post_translate(
        region.left() + (region.width() - width * factor) / 2.0,
        region.bottom() - height * factor,
    )
}

fn draw_classic_glass_contents(
    pm: &mut Pixmap,
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    digit_font: &ab_glyph::FontArc,
    scale: f32,
    column: f32,
    win_rate: u8,
) {
    let s = |v: f32| v * scale;
    let x = if portrait.is_some() { GLASS_PADDING + GLASS_PORTRAIT_SLOT + GLASS_PORTRAIT_GAP } else { GLASS_PADDING };
    let width = column * 3.0 + GLASS_METRIC_GAP * 2.0;
    let fb = fonts();
    let ink = [247, 249, 255, 255];
    let secondary = [195, 203, 224, 255];

    if let Some(portrait) = portrait {
        if let Some(region) = Rect::from_xywh(s(GLASS_PADDING), s(8.0), s(GLASS_PORTRAIT_SLOT), s(GLASS_PORTRAIT_HEIGHT - 16.0)) {
            portrait.draw(pm, region, s(6.0));
        }
    }

    let char_display = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
    draw_text(pm, &fb.ui_bold, &cfg.streak_title, s(x), s(10.0), s(width), s(15.0),
        ink, TextAlign::Left, false);
    draw_text(pm, &fb.ui_regular, char_display, s(x), s(28.0), s(width), s(12.0),
        secondary, TextAlign::Left, false);
    for (i, (label, value)) in glass_metrics(cfg.ui_lang).into_iter()
        .zip([cfg.streak_current, cfg.streak_best, cfg.streak_world_record]).enumerate()
    {
        let at = x + i as f32 * (column + GLASS_METRIC_GAP);
        draw_text(pm, &fb.ui_regular, label, s(at), s(46.0), s(column), s(12.0),
            secondary, TextAlign::Center, false);
        let value = value.to_string();
        let font_size = fitted_metric_size(digit_font, &value, column);
        draw_text(pm, digit_font, &value, s(at), s(59.0 + (GLASS_METRIC_FONT - font_size) / 2.0),
            s(column), s(font_size), ink, TextAlign::Center, false);
    }
    fill_round_rect(pm, s(x), s(86.0), s(width), s(1.0), s(0.5), [213, 224, 249, 41]);
    draw_text(pm, &fb.ui_regular, &format!("{}W · {}L · {}%", cfg.session_wins, cfg.session_losses, win_rate),
        s(x), s(93.0), s(width), s(13.0), [172, 219, 207, 255], TextAlign::Left, false);
}

fn fitted_metric_size(font: &ab_glyph::FontArc, value: &str, column: f32) -> f32 {
    let advance = measure_text(font, value, GLASS_METRIC_FONT);
    let usable = column - 4.0;
    if advance > usable { GLASS_METRIC_FONT * usable / advance } else { GLASS_METRIC_FONT }
}

#[cfg(test)]
mod streak_tests {
    use super::*;
    use crate::{capture::WindowRect, config::UiTheme};

    #[test]
    fn classic_glass_contains_every_killer_portrait_without_losing_visible_pixels() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/portraits");
        let mut count = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if !path.file_name().and_then(|f| f.to_str())
                .is_some_and(|name| name.starts_with('K') && name.ends_with("_Portrait.png"))
            {
                continue;
            }
            let original = image::open(&path).unwrap().into_rgba8();
            let original_pixels = original.pixels().filter(|pixel| pixel[3] > 0).count();
            let art = StreakPortrait::new(original);
            let silhouette = art.silhouette.as_ref().unwrap();
            let visible_pixels = silhouette.pixels().iter().filter(|pixel| pixel.alpha() > 0).count();
            assert_eq!(visible_pixels, original_pixels, "{path:?}");
            for scale in [0.5, 1.0, 1.3, 1.8] {
                let region = Rect::from_xywh(GLASS_PADDING * scale, 8.0 * scale,
                    GLASS_PORTRAIT_SLOT * scale, (GLASS_PORTRAIT_HEIGHT - 16.0) * scale).unwrap();
                let fit = portrait_contain_transform(silhouette, region);
                assert_eq!(fit.sx, fit.sy, "{path:?}");
                assert!(fit.tx + 0.01 >= region.left() && fit.ty + 0.01 >= region.top(), "{path:?}");
                assert!(fit.tx + silhouette.width() as f32 * fit.sx <= region.right() + 0.01, "{path:?}");
                assert!((fit.ty + silhouette.height() as f32 * fit.sy - region.bottom()).abs() < 0.01, "{path:?}");
            }
            count += 1;
        }
        assert!(count >= 3);
    }

    #[test]
    fn classic_glass_counters_keep_their_slots_and_fit_the_game_window() {
        let digit_font = &fonts().square;
        let column = classic_glass_column(digit_font);
        for value in [0, 42, 1992, 99999, i32::MAX] {
            let text = value.to_string();
            let size = fitted_metric_size(digit_font, &text, column);
            assert!(measure_text(digit_font, &text, size) <= column - 3.99);
            assert!(size > 10.0);
        }
        let mut cfg = Config { ui_theme: UiTheme::LiquidGlass, ..Config::default() };
        // Deliberately non-square custom art and a game window on a secondary display.
        let art = StreakPortrait::new(image::RgbaImage::from_pixel(200, 90, image::Rgba([90, 140, 190, 255])));
        for (width, height) in [(1920, 1080), (1280, 720), (380, 140), (197, 95)] {
            let game = WindowRect { hwnd: 0, pid: 0, x: -500, y: 70, width, height };
            for scale in [50, 100, 130, 180] {
                cfg.streak.scale = scale;
                let (small_values, x, y) = render_streak_overlay(&cfg, Some(&art), Some(game));
                let max_values = Config { streak_current: i32::MAX, streak_best: i32::MAX, streak_world_record: i32::MAX, ..cfg.clone() };
                let (large_values, lx, ly) = render_streak_overlay(&max_values, Some(&art), Some(game));
                assert_eq!((lx, ly, large_values.width(), large_values.height()), (x, y, small_values.width(), small_values.height()));
                assert!(x >= game.x && x + large_values.width() as i32 <= game.x + width, "{width} × {height} at {scale}%");
                assert!(y >= game.y && y + large_values.height() as i32 <= game.y + height, "{width} × {height} at {scale}%");
            }
        }
    }
}

mod ot_streak;
mod solo_q;
pub use ot_streak::OT_STREAK_THEMES;

pub(super) fn resolve_streak_position(
    cfg: &Config,
    size: (i32, i32),
    game_rect: (i32, i32, i32, i32),
    game_win: Option<crate::capture::WindowRect>,
    clamp_default_y: bool,
    allow_outside_game: bool,
    record_placement: bool,
) -> (i32, i32) {
    let (gx, gy, sw, sh) = game_rect;
    let (w, h) = size;
    let default_x = gx + (sw - w - 16).max(0);
    let default_y = gy + if clamp_default_y { (sh - h).clamp(0, 16) } else { 16 };
    if cfg.streak_anchor_right {
        if record_placement {
            crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Streak);
        }
        let ox = gx + (sw - w - cfg.streak_right_margin).max(0);
        let oy = if cfg.streak.y != -1 {
            cfg.streak.y.clamp(gy, (gy + sh - h).max(gy))
        } else {
            default_y
        };
        (ox, oy)
    } else if cfg.streak.x != -1 || cfg.streak.y != -1 {
        let saved_x = if cfg.streak.x != -1 { cfg.streak.x } else { default_x };
        let saved_y = if cfg.streak.y != -1 { cfg.streak.y } else { default_y };
        let res = crate::overlay::resolve_custom_overlay_position_live(
            record_placement.then_some(crate::overlay::OverlayId::Streak),
            (saved_x, saved_y),
            (w, h),
            crate::overlay::overlay_size_signature(cfg, crate::overlay::OverlayId::Streak),
            game_rect,
            game_win,
            allow_outside_game,
        );
        (res.x, res.y)
    } else {
        if record_placement {
            crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Streak);
        }
        (default_x, default_y)
    }
}

/// Renders the selected Winstreak widget and positions it on the game display.
pub fn render_streak_overlay(
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    game: Option<crate::capture::WindowRect>,
) -> (Pixmap, i32, i32) {
    render_streak_layer_ex(cfg, portrait, game, true, cfg.edit_mode, false)
}

/// Live overlay variant taking explicit `allow_outside_game` (`edit_mode || layout_studio_mode`)
/// and `record_placement` so UI previews never pollute Diagnostics placement records.
pub fn render_streak_overlay_ex(
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    game: Option<crate::capture::WindowRect>,
    allow_outside_game: bool,
    record_placement: bool,
) -> (Pixmap, i32, i32) {
    render_streak_layer_ex(cfg, portrait, game, true, allow_outside_game, record_placement)
}

fn render_streak_layer_ex(
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    game: Option<crate::capture::WindowRect>,
    draw_plate: bool,
    allow_outside_game: bool,
    record_placement: bool,
) -> (Pixmap, i32, i32) {
    let mut scale = (cfg.streak.scale as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let wr_pct = cfg.session_win_rate();
    let acc = accent(cfg.accent_index);
    let glass = cfg.ui_theme.is_glass();
    let quiet = cfg.ui_theme.is_quiet();
    let digit_font = if quiet {
        if cfg.use_square_font { &fb.square } else { &fb.ui_bold }
    } else if cfg.use_square_font || cfg.streak_theme == 2 {
        &fb.square
    } else {
        &fb.ui_bold
    };
    let solo = cfg.streak_theme == 3 && !quiet;
    let classic_glass = glass && cfg.streak_theme == 2;
    let portrait = portrait.filter(|portrait| portrait.silhouette.is_some());
    let (gx, gy, sw, sh) = crate::capture::game_bounds(game);
    let (_vx, _vy, vw, vh) = crate::capture::virtual_screen_bounds();
    let fit_w = if !cfg.streak_anchor_right && cfg.streak.x != -1 { vw } else { sw }.max(1);
    let fit_h = if cfg.streak.y != -1 { vh } else { sh }.max(1);

    if cfg.ui_theme.is_overlay_tools() {
        return ot_streak::render_overlay_tools_streak(
            cfg,
            portrait,
            scale,
            (gx, gy, sw, sh),
            game,
            (fit_w, fit_h),
            allow_outside_game,
            record_placement,
        );
    }
    if quiet {
        return render_quiet_streak_overlay(
            cfg,
            portrait,
            digit_font,
            wr_pct,
            scale,
            (gx, gy, sw, sh),
            game,
            (fit_w, fit_h),
            allow_outside_game,
            record_placement,
        );
    }
    let column = if classic_glass { classic_glass_column(digit_font) } else { 0.0 };
    let (base_w, base_h) = if solo {
        let (width, height) = solo_q::size(portrait.is_some());
        scale = scale.min(fit_w as f32 / width).min(fit_h as f32 / height);
        (width, height)
    } else if classic_glass {
        let width = 2.0 * GLASS_PADDING + 3.0 * column + 2.0 * GLASS_METRIC_GAP
            + if portrait.is_some() { GLASS_PORTRAIT_SLOT + GLASS_PORTRAIT_GAP } else { 0.0 };
        scale = scale.min(fit_w as f32 / width).min(fit_h as f32 / GLASS_PORTRAIT_HEIGHT);
        (width, GLASS_PORTRAIT_HEIGHT)
    } else if cfg.streak_theme == 2 {
        (370.0, 138.0)
    } else {
        (if glass { 304.0 } else { 348.0 }, 114.0)
    };
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let (w, h) = if classic_glass || solo {
        // Floating point rounding must not add a pixel beyond a tight viewport.
        (w.max(1).min(fit_w as u32), h.max(1).min(fit_h as u32))
    } else {
        (w, h)
    };
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    if glass && draw_plate && !solo {
        streak_glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(15.0));
    }
    if solo {
        solo_q::draw(&mut pm, cfg, portrait, scale);
    } else if classic_glass {
        draw_classic_glass_contents(&mut pm, cfg, portrait, digit_font, scale, column, wr_pct);
    } else if glass {
        let x = 17.0;
        let width = base_w - x - 16.0;
        let char_display = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
        draw_text(&mut pm, &fb.ui_bold, &cfg.streak_title, s(x), s(10.0), s(width), s(15.0),
            [244, 246, 255, 255], TextAlign::Left, false);
        draw_text(&mut pm, &fb.ui_regular, char_display, s(x), s(29.0), s(width), s(12.0),
            [195, 203, 224, 255], TextAlign::Left, false);
        let col = width / 3.0;
        let metrics = glass_metrics(cfg.ui_lang);
        for (i, (label, value)) in [
            (metrics[0], cfg.streak_current), (metrics[1], cfg.streak_best), (metrics[2], cfg.streak_world_record),
        ].into_iter().enumerate() {
            let at = x + i as f32 * col;
            draw_text(&mut pm, &fb.ui_regular, label, s(at), s(47.0), s(col - 5.0), s(12.0),
                [195, 203, 224, 255], TextAlign::Left, false);
            let value = value.to_string();
            let size = fitted_metric_size(digit_font, &value, col - 5.0);
            let color = if cfg.streak_theme == 1 && i == 0 {
                [acc.c2[0], acc.c2[1], acc.c2[2], 255]
            } else {
                [247, 249, 255, 255]
            };
            draw_text(&mut pm, digit_font, &value, s(at), s(60.0 + (25.0 - size) / 2.0),
                s(col - 5.0), s(size), color, TextAlign::Left, false);
        }
        draw_text(&mut pm, &fb.ui_regular, &format!("{}W · {}L · {}%", cfg.session_wins, cfg.session_losses, wr_pct),
            s(x), s(base_h - 23.0), s(width), s(13.0), [172, 219, 207, 255], TextAlign::Left, false);
    } else if cfg.streak_theme == 2 {
        // Classic Portrait + Crisp Badges Theme (clean flat obsidian card, zero blur)
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), [14, 16, 22, 238]);
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), s(1.4), [44, 50, 66, 255]);

        if let Some(portrait) = portrait {
            if let Some(region) = Rect::from_xywh(s(6.0), s(6.0), s(124.0), s(126.0)) {
                portrait.draw(&mut pm, region, s(4.0));
            }
        }

        let rx = s(136.0);
        let rw = s(base_w - 146.0);
        let char_display = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
        draw_text(&mut pm, &fb.ui_bold, &cfg.streak_title.to_uppercase(), rx, s(10.0), rw, s(12.5), [acc.c2[0], acc.c2[1], acc.c2[2], 255], TextAlign::Left, false);
        draw_text(&mut pm, &fb.ui_regular, char_display, rx, s(26.0), rw, s(11.0), [160, 168, 186, 255], TextAlign::Left, false);

        // Big current streak badge
        fill_round_rect(&mut pm, rx, s(46.0), s(94.0), s(44.0), s(7.0), [24, 28, 40, 255]);
        stroke_round_rect(&mut pm, rx, s(46.0), s(94.0), s(44.0), s(7.0), s(1.2), [acc.c1[0], acc.c1[1], acc.c1[2], 255]);
        draw_text(&mut pm, digit_font, &cfg.streak_current.to_string(), rx, s(51.0), s(94.0), s(32.0), [255, 255, 255, 255], TextAlign::Center, true);

        // PB & WR badges
        let bx = rx + s(102.0);
        let bw = rw - s(102.0);
        fill_round_rect(&mut pm, bx, s(46.0), bw, s(20.0), s(5.0), [22, 25, 35, 255]);
        draw_text(&mut pm, &fb.ui_bold, &format!("{}: {}", cfg.ui_lang.t("РЕК", "PB"), cfg.streak_best), bx + s(6.0), s(48.0), bw - s(12.0), s(11.5), [250, 204, 21, 255], TextAlign::Left, false);

        fill_round_rect(&mut pm, bx, s(70.0), bw, s(20.0), s(5.0), [22, 25, 35, 255]);
        draw_text(&mut pm, &fb.ui_bold, &format!("{}: {}", cfg.ui_lang.t("МИР", "WR"), cfg.streak_world_record), bx + s(6.0), s(72.0), bw - s(12.0), s(11.5), [56, 189, 248, 255], TextAlign::Left, false);

        // Session row
        fill_round_rect(&mut pm, rx, s(98.0), rw, s(28.0), s(6.0), [20, 23, 32, 255]);
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &format!("{}: {}W - {}L ({}%)", cfg.ui_lang.t("СЕССИЯ", "SESSION"), cfg.session_wins, cfg.session_losses, wr_pct),
            rx + s(8.0),
            s(104.0),
            rw - s(16.0),
            s(11.5),
            [52, 211, 153, 255],
            TextAlign::Left,
            false,
        );
    } else {
        // Flat Dark (0) or Neon Border (1)
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), [14, 16, 22, 240]);
        let border = if cfg.streak_theme == 1 {
            [acc.c1[0], acc.c1[1], acc.c1[2], 255]
        } else {
            [44, 50, 66, 255]
        };
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), if cfg.streak_theme == 1 { s(2.0) } else { s(1.2) }, border);
        fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), [acc.c1[0], acc.c1[1], acc.c1[2], 255]);

        let char_display = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
        fill_round_rect(&mut pm, s(12.0), s(10.0), s(210.0), s(20.0), s(5.0), [acc.c1[0], acc.c1[1], acc.c1[2], 50]);
        draw_text(&mut pm, &fb.ui_bold, &char_display.to_uppercase(), s(14.0), s(13.0), s(206.0), s(10.5), [240, 244, 255, 255], TextAlign::Center, false);
        draw_text(&mut pm, &fb.ui_bold, &cfg.streak_title.to_uppercase(), s(14.0), s(34.0), s(124.0), s(11.0), [175, 182, 200, 255], TextAlign::Left, false);
        draw_text(&mut pm, digit_font, &cfg.streak_current.to_string(), s(14.0), s(50.0), s(124.0), s(40.0), [255, 255, 255, 255], TextAlign::Left, true);

        // Mini stats
        fill_round_rect(&mut pm, s(144.0), s(36.0), s(94.0), s(32.0), s(6.0), [22, 25, 36, 255]);
        draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("РЕКОРД", "BEST"), s(150.0), s(38.0), s(82.0), s(9.0), [145, 154, 175, 255], TextAlign::Left, false);
        draw_text(&mut pm, &fb.ui_bold, &cfg.streak_best.to_string(), s(150.0), s(49.0), s(82.0), s(14.0), [250, 204, 21, 255], TextAlign::Left, false);

        fill_round_rect(&mut pm, s(244.0), s(36.0), s(92.0), s(32.0), s(6.0), [22, 25, 36, 255]);
        draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("МИРОВОЙ", "WORLD REC"), s(250.0), s(38.0), s(80.0), s(9.0), [145, 154, 175, 255], TextAlign::Left, false);
        draw_text(&mut pm, &fb.ui_bold, &cfg.streak_world_record.to_string(), s(250.0), s(49.0), s(80.0), s(14.0), [56, 189, 248, 255], TextAlign::Left, false);

        fill_round_rect(&mut pm, s(144.0), s(74.0), s(192.0), s(28.0), s(6.0), [22, 25, 36, 255]);
        draw_text(&mut pm, &fb.ui_bold, &format!("{}W - {}L ({}%)", cfg.session_wins, cfg.session_losses, wr_pct), s(150.0), s(80.0), s(180.0), s(12.5), [52, 211, 153, 255], TextAlign::Center, false);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(if glass { 15.0 } else { 10.0 }), s(2.0), [245, 158, 11, 255]);
    }

    let (ox, oy) = resolve_streak_position(
        cfg,
        (w as i32, h as i32),
        (gx, gy, sw, sh),
        game,
        classic_glass || solo,
        allow_outside_game,
        record_placement,
    );
    (pm, ox, oy)
}

#[allow(clippy::too_many_arguments)]
fn render_quiet_streak_overlay(
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    digit_font: &ab_glyph::FontArc,
    wr_pct: u8,
    mut scale: f32,
    (gx, gy, sw, sh): (i32, i32, i32, i32),
    game: Option<crate::capture::WindowRect>,
    (fit_w, fit_h): (i32, i32),
    allow_outside_game: bool,
    record_placement: bool,
) -> (Pixmap, i32, i32) {
    let fb = fonts();
    let out_col = [8, 8, 10, 238];

    if cfg.streak_compact {
        // Ultra-compact 1-line frameless pill: `42 · PB 57 · 92%`
        let cur_txt = cfg.streak_current.to_string();
        let mid_txt = format!(" · PB {} · ", cfg.streak_best);
        let rate_txt = format!("{wr_pct}%");
        let cur_w = measure_text(digit_font, &cur_txt, 20.0);
        let mid_w = measure_text(&fb.ui_regular, &mid_txt, 12.5);
        let rate_w = measure_text(&fb.ui_bold, &rate_txt, 13.0);
        let content_w = cur_w + mid_w + rate_w;
        let pad_x = 18.0_f32;
        let base_w = (content_w + pad_x * 2.0).ceil().max(112.0);
        let base_h = 38.0_f32;
        scale = scale.min(fit_w as f32 / base_w).min(fit_h as f32 / base_h);
        let w = ((base_w * scale).ceil() as u32).max(16).min(fit_w as u32);
        let h = ((base_h * scale).ceil() as u32).max(16).min(fit_h as u32);
        let mut pm = Pixmap::new(w, h).unwrap();
        let s = |v: f32| v * scale;

        fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(14.0), 156);
        let mut cx = s((base_w - content_w) * 0.5);
        draw_text_outlined(&mut pm, digit_font, &cur_txt, cx, s(8.0), s(cur_w + 4.0), s(20.0), [237, 239, 242, 255], out_col, TextAlign::Left);
        cx += s(cur_w);
        draw_text_outlined(&mut pm, &fb.ui_regular, &mid_txt, cx, s(13.0), s(mid_w + 4.0), s(12.5), [194, 199, 208, 245], out_col, TextAlign::Left);
        cx += s(mid_w);
        draw_text_outlined(&mut pm, &fb.ui_bold, &rate_txt, cx, s(12.5), s(rate_w + 6.0), s(13.0), [78, 196, 139, 255], out_col, TextAlign::Left);

        if cfg.edit_mode {
            stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), s(1.8), [224, 172, 82, 235]);
        }
        let (ox, oy) = resolve_streak_position(
            cfg,
            (w as i32, h as i32),
            (gx, gy, sw, sh),
            game,
            true,
            allow_outside_game,
            record_placement,
        );
        return (pm, ox, oy);
    }

    // Frameless Portrait + Tabular Metrics layout (clean monochrome + calm jade session %)
    let show_wr = cfg.streak_world_record > 0;
    let col_count = if show_wr { 4usize } else { 3usize };
    let col_w = if show_wr { 56.0_f32 } else { 62.0_f32 };
    let col_gap = 8.0_f32;
    let metrics_w = col_count as f32 * col_w + (col_count as f32 - 1.0) * col_gap;
    let pad_x = 16.0_f32;
    let portrait_w = if portrait.is_some() { 70.0_f32 } else { 0.0_f32 };
    let portrait_gap = if portrait.is_some() { 10.0_f32 } else { 0.0_f32 };
    let base_w = (pad_x * 2.0 + portrait_w + portrait_gap + metrics_w).ceil();
    let base_h = 94.0_f32;
    scale = scale.min(fit_w as f32 / base_w).min(fit_h as f32 / base_h);
    let w = ((base_w * scale).ceil() as u32).max(16).min(fit_w as u32);
    let h = ((base_h * scale).ceil() as u32).max(16).min(fit_h as u32);
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(22.0), 144);

    if let Some(portrait) = portrait {
        if let Some(region) = Rect::from_xywh(s(pad_x - 2.0), s(10.0), s(portrait_w), s(base_h - 18.0)) {
            portrait.draw(&mut pm, region, s(4.0));
        }
    }

    let rx = pad_x + portrait_w + portrait_gap;
    let char_display = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
    draw_text_outlined(&mut pm, &fb.ui_bold, &cfg.streak_title, s(rx), s(10.0), s(metrics_w), s(13.0), [237, 239, 242, 255], out_col, TextAlign::Left);
    draw_text_outlined(&mut pm, &fb.ui_regular, char_display, s(rx), s(26.5), s(metrics_w), s(11.2), [190, 196, 206, 242], out_col, TextAlign::Left);

    let fit_val = |font: &ab_glyph::FontArc, val: &str, max_px: f32| -> f32 {
        let adv = measure_text(font, val, max_px);
        let budget = (col_w - 2.0).max(18.0);
        if adv > budget && adv > 0.0 {
            (max_px * budget / adv).max(10.5)
        } else {
            max_px
        }
    };

    let lang = cfg.ui_lang;
    let mut entries: Vec<(&str, String, [u8; 4], f32, bool)> = Vec::with_capacity(4);
    entries.push((lang.t("Серия", "Streak"), cfg.streak_current.to_string(), [237, 239, 242, 255], 22.0, true));
    entries.push((lang.t("Рекорд", "Best"), cfg.streak_best.to_string(), [216, 220, 226, 255], 19.0, true));
    if show_wr {
        entries.push((lang.t("Мир", "WR"), cfg.streak_world_record.to_string(), [188, 194, 204, 245], 17.5, true));
    }
    entries.push((lang.t("Сессия", "Session"), format!("{wr_pct}%"), [78, 196, 139, 255], 17.5, false));

    for (i, (label, val, col, base_px, use_digit_font)) in entries.into_iter().enumerate() {
        let cx = rx + i as f32 * (col_w + col_gap);
        draw_text_outlined(&mut pm, &fb.ui_regular, label, s(cx), s(45.0), s(col_w), s(10.6), [176, 182, 192, 240], out_col, TextAlign::Left);
        let f = if use_digit_font { digit_font } else { &fb.ui_bold };
        let px = fit_val(f, &val, base_px);
        let y_off = 58.0 + (22.0 - px) * 0.55;
        draw_text_outlined(&mut pm, f, &val, s(cx), s(y_off), s(col_w + 4.0), s(px), col, out_col, TextAlign::Left);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), s(1.8), [224, 172, 82, 235]);
    }

    let (ox, oy) = resolve_streak_position(
        cfg,
        (w as i32, h as i32),
        (gx, gy, sw, sh),
        game,
        true,
        allow_outside_game,
        record_placement,
    );
    (pm, ox, oy)
}

/// Renders a pixel-exact centered Crosshair Overlay inside explicit physical target bounds `(gx, gy, sw, sh)`.
/// Styles:
/// - `0`: Cross (crisp rectangular arms + configurable center gap + optional center dot)
/// - `1`: Dot (precision sniper dot with crisp contrast rim & subtle core)
/// - `2`: Circle / Ring (tactical ring with subtle cardinal micro-ticks + optional center dot)
/// - `3`: Chevron (rounded apex seated strictly at `(cx, cy)` with zero upward miter spike)
/// - `4`: T-Cross (left/right/bottom arms with unobstructed top sightline for Huntress/Slinger)
/// - `5`: Tactical (translucent aperture ring + 4 crisp outer ticks + precision center dot)
pub fn render_crosshair_in_bounds(cfg: &Config, bounds: (i32, i32, i32, i32)) -> (Pixmap, i32, i32) {
    let size = cfg.cross_size.clamp(3, 60) as f32;
    let thick = cfg.cross_thickness.clamp(1, 8) as f32;
    let gap = cfg.cross_gap.clamp(0, 16) as f32;
    let (gx, gy, sw, sh) = bounds;
    let sw = sw.max(1);
    let sh = sh.max(1);

    let max_reach = (size + gap + thick + 10.0).max(size * 1.45 + 12.0);
    let base_sz = ((max_reach * 2.0).ceil() as u32).max(36);
    // Match parity INDEPENDENTLY for width and height so BOTH (sw - box_w) and (sh - box_h) are even:
    // ox + box_w/2 == gx + sw/2.0 AND oy + box_h/2 == gy + sh/2.0 with ZERO 0.5px drift on ANY monitor!
    let mut box_w = base_sz;
    if (box_w as i32 & 1) != (sw & 1) {
        box_w += 1;
    }
    let mut box_h = base_sz;
    if (box_h as i32 & 1) != (sh & 1) {
        box_h += 1;
    }

    let mut pm = Pixmap::new(box_w, box_h).unwrap();
    let cx = box_w as f32 * 0.5;
    let cy = box_h as f32 * 0.5;
    let [cr, cg, cb, ca] = cfg.cross_color;
    let col = Color::from_rgba8(cr, cg, cb, ca);
    let outline_on = cfg.cross_outline;
    let outline_alpha = ((ca as u16 * 220) / 255) as u8;
    let outline_col = Color::from_rgba8(0, 0, 0, outline_alpha);
    let out_pad = 1.0_f32;

    let fill_rect_c = |pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Color| {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let path = PathBuilder::from_rect(r);
            let mut p = Paint::default();
            p.set_color(c);
            p.anti_alias = true;
            pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
    };

    let fill_circle_c = |pm: &mut Pixmap, x: f32, y: f32, rad: f32, c: Color| {
        if rad <= 0.1 {
            return;
        }
        if let Some(path) = PathBuilder::from_circle(x, y, rad) {
            let mut p = Paint::default();
            p.set_color(c);
            p.anti_alias = true;
            pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
    };

    let stroke_path_c = |pm: &mut Pixmap, path: &tiny_skia::Path, width: f32, cap: LineCap, join: LineJoin, c: Color| {
        let mut p = Paint::default();
        p.set_color(c);
        p.anti_alias = true;
        // Guard against tiny-skia 0.11.4 hairline_aa bug on width <= 1.0 curves.
        pm.stroke_path(
            path,
            &p,
            &Stroke {
                width: width.max(1.05),
                line_cap: cap,
                line_join: join,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    };

    let fill_ring_c = |pm: &mut Pixmap, x: f32, y: f32, r_mid: f32, width: f32, c: Color| {
        let r_out = r_mid + width * 0.5;
        let r_in = (r_mid - width * 0.5).max(0.0);
        let mut pb = PathBuilder::new();
        pb.push_circle(x, y, r_out);
        if r_in > 0.1 {
            pb.push_circle(x, y, r_in);
        }
        if let Some(path) = pb.finish() {
            let mut p = Paint::default();
            p.set_color(c);
            p.anti_alias = true;
            pm.fill_path(&path, &p, FillRule::EvenOdd, Transform::identity(), None);
        }
    };

    let draw_center_dot = |pm: &mut Pixmap, dot_r: f32| {
        if outline_on {
            fill_circle_c(pm, cx, cy, dot_r + 1.05, outline_col);
        }
        fill_circle_c(pm, cx, cy, dot_r, col);
    };

    match cfg.cross_style {
        1 => {
            // Precision Sniper Dot: crisp contrast rim + subtle luminous core on larger dots
            let dot_r = (size * 0.16 + thick * 0.55).clamp(1.8, 12.0);
            if outline_on {
                fill_circle_c(&mut pm, cx, cy, dot_r + 1.25, outline_col);
            }
            fill_circle_c(&mut pm, cx, cy, dot_r, col);
            if dot_r >= 3.2 {
                let hi_r = cr.saturating_add((255 - cr) / 2);
                let hi_g = cg.saturating_add((255 - cg) / 2);
                let hi_b = cb.saturating_add((255 - cb) / 2);
                fill_circle_c(
                    &mut pm,
                    cx,
                    cy,
                    dot_r * 0.38,
                    Color::from_rgba8(hi_r, hi_g, hi_b, (ca as u16 * 150 / 255) as u8),
                );
            }
        }
        2 => {
            // Tactical Circle / Ring + optional crisp center dot & micro cardinal notches
            let ring_r = (size * 0.72 + gap * 0.40).max(4.5);
            let tick_len = if size >= 9.0 { (size * 0.22).clamp(2.5, 6.0) } else { 0.0 };
            let tick_w = (thick * 0.85).clamp(1.0, 4.0);

            if outline_on {
                fill_ring_c(&mut pm, cx, cy, ring_r, thick + 2.0, outline_col);
                if tick_len > 0.0 {
                    fill_rect_c(&mut pm, cx - ring_r - tick_len - out_pad, cy - tick_w * 0.5 - out_pad, tick_len + out_pad * 2.0, tick_w + out_pad * 2.0, outline_col);
                    fill_rect_c(&mut pm, cx + ring_r - out_pad, cy - tick_w * 0.5 - out_pad, tick_len + out_pad * 2.0, tick_w + out_pad * 2.0, outline_col);
                    fill_rect_c(&mut pm, cx - tick_w * 0.5 - out_pad, cy - ring_r - tick_len - out_pad, tick_w + out_pad * 2.0, tick_len + out_pad * 2.0, outline_col);
                    fill_rect_c(&mut pm, cx - tick_w * 0.5 - out_pad, cy + ring_r - out_pad, tick_w + out_pad * 2.0, tick_len + out_pad * 2.0, outline_col);
                }
            }
            fill_ring_c(&mut pm, cx, cy, ring_r, thick, col);
            if tick_len > 0.0 {
                fill_rect_c(&mut pm, cx - ring_r - tick_len, cy - tick_w * 0.5, tick_len, tick_w, col);
                fill_rect_c(&mut pm, cx + ring_r, cy - tick_w * 0.5, tick_len, tick_w, col);
                fill_rect_c(&mut pm, cx - tick_w * 0.5, cy - ring_r - tick_len, tick_w, tick_len, col);
                fill_rect_c(&mut pm, cx - tick_w * 0.5, cy + ring_r, tick_w, tick_len, col);
            }
            if cfg.cross_center_dot {
                draw_center_dot(&mut pm, (thick * 0.55 + 1.0).clamp(1.5, 3.6));
            }
        }
        3 => {
            // Precision Chevron: rounded join & caps so there is ZERO upward miter spike;
            // aiming apex sits right on `(cx, cy)`!
            let half_w = (size * 0.78).max(4.0);
            let drop_h = (size * 0.66).max(3.5);
            let apex_y = cy + thick * 0.45;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - half_w, apex_y + drop_h);
            pb.line_to(cx, apex_y);
            pb.line_to(cx + half_w, apex_y + drop_h);
            if let Some(p) = pb.finish() {
                if outline_on {
                    stroke_path_c(&mut pm, &p, thick + 2.0, LineCap::Round, LineJoin::Round, outline_col);
                }
                stroke_path_c(&mut pm, &p, thick, LineCap::Round, LineJoin::Round, col);
            }
            if cfg.cross_center_dot {
                draw_center_dot(&mut pm, (thick * 0.50 + 0.9).clamp(1.4, 3.0));
            }
        }
        4 => {
            // T-Cross (open top sightline — ideal for Huntress hatchets, Deathslinger, Trickster)
            let arm = (size - gap * 0.35).max(3.0);
            let arms = [
                (cx - gap - arm, cy - thick * 0.5, arm, thick), // Left
                (cx + gap, cy - thick * 0.5, arm, thick),       // Right
                (cx - thick * 0.5, cy + gap, thick, arm),       // Bottom
            ];
            if outline_on {
                for &(x, y, w, h) in &arms {
                    fill_rect_c(&mut pm, x - out_pad, y - out_pad, w + out_pad * 2.0, h + out_pad * 2.0, outline_col);
                }
            }
            for &(x, y, w, h) in &arms {
                fill_rect_c(&mut pm, x, y, w, h, col);
            }
            if cfg.cross_center_dot {
                draw_center_dot(&mut pm, (thick * 0.55 + 0.85).clamp(1.4, 3.4));
            }
        }
        5 => {
            // Tactical Aperture: subtle translucent ring + 4 crisp outer ticks + precision center dot
            let ring_r = (size * 0.78 + gap * 0.35).max(5.5);
            let ring_w = (thick * 0.65).clamp(1.1, 2.8);
            let ring_col = Color::from_rgba8(cr, cg, cb, ((ca as u16 * 165) / 255) as u8);
            let ring_out = Color::from_rgba8(0, 0, 0, ((ca as u16 * 150) / 255) as u8);
            let tick_len = (size * 0.34).clamp(3.0, 10.0);
            let tick_off = ring_r + 1.5;
            let ticks = [
                (cx - tick_off - tick_len, cy - thick * 0.5, tick_len, thick),
                (cx + tick_off, cy - thick * 0.5, tick_len, thick),
                (cx - thick * 0.5, cy - tick_off - tick_len, thick, tick_len),
                (cx - thick * 0.5, cy + tick_off, thick, tick_len),
            ];
            if outline_on {
                fill_ring_c(&mut pm, cx, cy, ring_r, ring_w + 1.6, ring_out);
            }
            fill_ring_c(&mut pm, cx, cy, ring_r, ring_w, ring_col);
            if outline_on {
                for &(x, y, w, h) in &ticks {
                    fill_rect_c(&mut pm, x - out_pad, y - out_pad, w + out_pad * 2.0, h + out_pad * 2.0, outline_col);
                }
            }
            for &(x, y, w, h) in &ticks {
                fill_rect_c(&mut pm, x, y, w, h, col);
            }
            if cfg.cross_center_dot {
                draw_center_dot(&mut pm, (thick * 0.55 + 1.0).clamp(1.6, 3.6));
            }
        }
        _ => {
            // Classic Crisp Cross: 4 pixel-sharp rectangular arms + configurable center gap + optional center dot
            let arm = (size - gap * 0.35).max(3.0);
            let arms = [
                (cx - gap - arm, cy - thick * 0.5, arm, thick), // Left
                (cx + gap, cy - thick * 0.5, arm, thick),       // Right
                (cx - thick * 0.5, cy - gap - arm, thick, arm), // Top
                (cx - thick * 0.5, cy + gap, thick, arm),       // Bottom
            ];
            if outline_on {
                for &(x, y, w, h) in &arms {
                    fill_rect_c(&mut pm, x - out_pad, y - out_pad, w + out_pad * 2.0, h + out_pad * 2.0, outline_col);
                }
            }
            for &(x, y, w, h) in &arms {
                fill_rect_c(&mut pm, x, y, w, h, col);
            }
            if cfg.cross_center_dot {
                draw_center_dot(&mut pm, (thick * 0.52 + 0.8).clamp(1.3, 3.2));
            }
        }
    }

    let ox = gx + (sw - box_w as i32) / 2;
    let oy = gy + (sh - box_h as i32) / 2;
    (pm, ox, oy)
}

/// Renders crisp centered Crosshair Overlay inside DBD's active game bounds (or primary monitor when game is None).
#[cfg(test)]
pub fn render_crosshair_overlay(cfg: &Config, game: Option<crate::capture::WindowRect>) -> (Pixmap, i32, i32) {
    render_crosshair_in_bounds(cfg, crate::capture::game_bounds(game))
}

/// Encodes all crosshair appearance settings into a compact shareable code (chat/clipboard safe).
pub fn encode_crosshair_preset(cfg: &Config) -> String {
    let [r, g, b, a] = cfg.cross_color;
    format!(
        "DBDCH1-S{}-SZ{}-T{}-G{}-D{}-O{}-OP{}-H{}-C{:02X}{:02X}{:02X}{:02X}",
        cfg.cross_style.clamp(0, 5),
        cfg.cross_size.clamp(3, 60),
        cfg.cross_thickness.clamp(1, 8),
        cfg.cross_gap.clamp(0, 16),
        u8::from(cfg.cross_center_dot),
        u8::from(cfg.cross_outline),
        cfg.crosshair.opacity.clamp(25, 100),
        u8::from(cfg.cross_hold_mode),
        r,
        g,
        b,
        a,
    )
}

/// Decodes and validates a shareable crosshair preset code (`DBDCH1-...`), updating `cfg` atomically.
pub fn decode_crosshair_preset(raw: &str, cfg: &mut Config) -> Result<(), String> {
    let code = raw.trim().to_ascii_uppercase();
    let mut parts = code.split('-');
    if parts.next() != Some("DBDCH1") {
        return Err("Unsupported crosshair code prefix (expected DBDCH1-...)".into());
    }
    let mut style: Option<i32> = None;
    let mut size: Option<i32> = None;
    let mut thick: Option<i32> = None;
    let mut gap: Option<i32> = None;
    let mut dot: Option<bool> = None;
    let mut outline: Option<bool> = None;
    let mut opacity: Option<i32> = None;
    let mut hold: Option<bool> = None;
    let mut color: Option<[u8; 4]> = None;

    for tok in parts {
        if let Some(v) = tok.strip_prefix("SZ") {
            let n: i32 = v.parse().map_err(|_| "Invalid size value")?;
            if !(3..=60).contains(&n) {
                return Err("Crosshair size out of range (3..60)".into());
            }
            size = Some(n);
        } else if let Some(v) = tok.strip_prefix("OP") {
            let n: i32 = v.parse().map_err(|_| "Invalid opacity value")?;
            if !(25..=100).contains(&n) {
                return Err("Crosshair opacity out of range (25..100)".into());
            }
            opacity = Some(n);
        } else if let Some(v) = tok.strip_prefix('S') {
            let n: i32 = v.parse().map_err(|_| "Invalid style value")?;
            if !(0..=5).contains(&n) {
                return Err("Crosshair style out of range (0..5)".into());
            }
            style = Some(n);
        } else if let Some(v) = tok.strip_prefix('T') {
            let n: i32 = v.parse().map_err(|_| "Invalid thickness value")?;
            if !(1..=8).contains(&n) {
                return Err("Crosshair thickness out of range (1..8)".into());
            }
            thick = Some(n);
        } else if let Some(v) = tok.strip_prefix('G') {
            let n: i32 = v.parse().map_err(|_| "Invalid gap value")?;
            if !(0..=16).contains(&n) {
                return Err("Crosshair gap out of range (0..16)".into());
            }
            gap = Some(n);
        } else if let Some(v) = tok.strip_prefix('D') {
            dot = Some(match v {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid center dot flag".into()),
            });
        } else if let Some(v) = tok.strip_prefix('O') {
            outline = Some(match v {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid outline flag".into()),
            });
        } else if let Some(v) = tok.strip_prefix('H') {
            hold = Some(match v {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid hold mode flag".into()),
            });
        } else if let Some(v) = tok.strip_prefix('C') {
            if v.len() != 8 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid RGBA hex color".into());
            }
            let r = u8::from_str_radix(&v[0..2], 16).map_err(|_| "Invalid hex R")?;
            let g = u8::from_str_radix(&v[2..4], 16).map_err(|_| "Invalid hex G")?;
            let b = u8::from_str_radix(&v[4..6], 16).map_err(|_| "Invalid hex B")?;
            let a = u8::from_str_radix(&v[6..8], 16).map_err(|_| "Invalid hex A")?;
            color = Some([r, g, b, a]);
        } else {
            return Err(format!("Unknown preset token: {tok}"));
        }
    }

    let style = style.ok_or("Missing style token")?;
    let size = size.ok_or("Missing size token")?;
    let thick = thick.ok_or("Missing thickness token")?;
    let gap = gap.ok_or("Missing gap token")?;
    let dot = dot.ok_or("Missing dot token")?;
    let outline = outline.ok_or("Missing outline token")?;
    let color = color.ok_or("Missing color token")?;

    cfg.cross_style = style;
    cfg.cross_size = size;
    cfg.cross_thickness = thick;
    cfg.cross_gap = gap;
    cfg.cross_center_dot = dot;
    cfg.cross_outline = outline;
    cfg.cross_color = color;
    if let Some(op) = opacity {
        cfg.crosshair.opacity = op;
    }
    if let Some(h) = hold {
        cfg.cross_hold_mode = h;
    }
    cfg.fix();
    Ok(())
}

#[cfg(test)]
mod crosshair_tests {
    use super::*;

    #[test]
    fn crosshair_is_mathematically_centered_on_every_monitor_and_aspect_ratio() {
        let monitors: &[(i32, i32, i32, i32)] = &[
            (0, 0, 1920, 1080),       // Primary 1080p
            (0, 0, 2560, 1440),       // Primary 1440p
            (0, 0, 3840, 2160),       // Primary 4K
            (-2560, 0, 2560, 1440),   // Left secondary monitor (negative X)
            (-1920, -1080, 1920, 1080), // Top-left monitor (negative X & Y)
            (1920, -360, 3840, 2160), // Right 4K offset vertically
            (0, 0, 3440, 1440),       // 21:9 ultrawide
            (0, 0, 5120, 1440),       // 32:9 super-ultrawide
            (0, 0, 1440, 1080),       // 4:3 stretched
            (0, 52, 1680, 945),       // Even W x Odd H (16:9 inside 16:10)
            (11, 29, 1365, 768),      // Odd W x Even H (windowed)
            (-1300, 17, 1281, 721),   // Odd W x Odd H on left monitor
        ];

        for &bounds in monitors {
            let (gx, gy, sw, sh) = bounds;
            let expected_cx = gx as f64 + sw as f64 * 0.5;
            let expected_cy = gy as f64 + sh as f64 * 0.5;
            for style in 0..=5 {
                for size in [6, 12, 24] {
                    for thick in [1, 2, 3] {
                        let mut cfg = Config::default();
                        cfg.cross_style = style;
                        cfg.cross_size = size;
                        cfg.cross_thickness = thick;
                        let (pm, ox, oy) = render_crosshair_in_bounds(&cfg, bounds);
                        // Parity must match independently along X and Y -> zero sub-pixel drift!
                        assert_eq!((pm.width() as i32 & 1), (sw & 1), "X parity mismatch for {bounds:?}");
                        assert_eq!((pm.height() as i32 & 1), (sh & 1), "Y parity mismatch for {bounds:?}");
                        let actual_cx = ox as f64 + pm.width() as f64 * 0.5;
                        let actual_cy = oy as f64 + pm.height() as f64 * 0.5;
                        assert!(
                            (actual_cx - expected_cx).abs() < 1e-6,
                            "X center drift on {bounds:?} style={style}: got {actual_cx}, expected {expected_cx}"
                        );
                        assert!(
                            (actual_cy - expected_cy).abs() < 1e-6,
                            "Y center drift on {bounds:?} style={style}: got {actual_cy}, expected {expected_cy}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn crosshair_pixels_are_perfectly_symmetric_around_screen_center() {
        for bounds in [(0, 0, 1920, 1080), (0, 52, 1680, 945), (0, 0, 1281, 721)] {
            for style in 0..=5 {
                let mut cfg = Config::default();
                cfg.cross_style = style;
                cfg.cross_size = 14;
                cfg.cross_thickness = 2;
                cfg.cross_gap = 4;
                cfg.cross_center_dot = true;
                cfg.cross_outline = true;
                let (pm, _, _) = render_crosshair_in_bounds(&cfg, bounds);
                let (w, h) = (pm.width() as f64, pm.height() as f64);
                let (mut sum_a, mut sum_x, mut sum_y) = (0.0_f64, 0.0_f64, 0.0_f64);
                for y in 0..pm.height() {
                    for x in 0..pm.width() {
                        let a = pm.data()[((y * pm.width() + x) * 4 + 3) as usize] as f64;
                        if a > 0.0 {
                            sum_a += a;
                            sum_x += (x as f64 + 0.5) * a;
                            sum_y += (y as f64 + 0.5) * a;
                        }
                    }
                }
                assert!(sum_a > 0.0, "style {style} rendered blank");
                let com_x = sum_x / sum_a;
                let com_y = sum_y / sum_a;
                // ALL 6 styles are strictly left-right symmetric around cx = w/2!
                assert!(
                    (com_x - w * 0.5).abs() < 0.02,
                    "style {style} horizontal asymmetry on {bounds:?}: com_x={com_x:.4} vs cx={:.4}",
                    w * 0.5
                );
                // Styles 0 (Cross), 1 (Dot), 2 (Circle), 5 (Tactical) are also strictly top-bottom symmetric!
                if matches!(style, 0 | 1 | 2 | 5) {
                    assert!(
                        (com_y - h * 0.5).abs() < 0.02,
                        "style {style} vertical asymmetry on {bounds:?}: com_y={com_y:.4} vs cy={:.4}",
                        h * 0.5
                    );
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn export_crosshair_previews() {
        let out_dir = PathBuf::from("target/qa/crosshairs");
        std::fs::create_dir_all(&out_dir).unwrap();
        let names = ["0-cross", "1-dot", "2-circle", "3-chevron", "4-tcross", "5-tactical"];
        for (style, name) in names.iter().enumerate() {
            let mut cfg = Config::default();
            cfg.cross_style = style as i32;
            cfg.cross_size = 16;
            cfg.cross_thickness = 2;
            cfg.cross_gap = 4;
            cfg.cross_center_dot = true;
            cfg.cross_outline = true;
            cfg.cross_color = [0, 255, 118, 255];
            let (pm, _, _) = render_crosshair_in_bounds(&cfg, (0, 0, 1920, 1080));
            // Composite onto a 128x128 dark/light split sheet with subtle 1px center crosshair guides
            let (cw, ch) = (128u32, 128u32);
            let mut canvas = Pixmap::new(cw, ch).unwrap();
            for y in 0..ch {
                for x in 0..cw {
                    let off = ((y * cw + x) * 4) as usize;
                    let is_right = x >= cw / 2;
                    let is_guide = x == cw / 2 || x == cw / 2 - 1 || y == ch / 2 || y == ch / 2 - 1;
                    let (r, g, b) = if is_right {
                        if is_guide { (180, 188, 200) } else { (222, 228, 236) }
                    } else if is_guide {
                        (44, 50, 64)
                    } else {
                        (20, 23, 31)
                    };
                    canvas.data_mut()[off] = r;
                    canvas.data_mut()[off + 1] = g;
                    canvas.data_mut()[off + 2] = b;
                    canvas.data_mut()[off + 3] = 255;
                }
            }
            let dx = (cw as i32 - pm.width() as i32) / 2;
            let dy = (ch as i32 - pm.height() as i32) / 2;
            canvas.draw_pixmap(dx, dy, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            canvas.save_png(out_dir.join(format!("{name}.png"))).unwrap();
        }
    }
}
