pub mod competitive;
pub mod config;
pub mod event_timers;
pub mod wheels;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Paint, Path as SkiaPath,
    PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::config::{Config, OverlayPos};
use crate::overlay::{draw_text, TextAlign};

pub use competitive::{
    render_broadcast_overlay, render_countdown_overlay, render_ladder_overlay,
    render_scoreboard_overlay, render_scrims_overlay, render_tournament_overlay,
    render_win_loss_overlay, OT_BROADCAST_THEMES, OT_COUNTDOWN_THEMES, OT_LADDER_THEMES,
    OT_SCOREBOARD_STYLES, OT_SCRIM_THEMES, OT_TOURNAMENT_THEMES, OT_WINLOSS_STYLES,
};
pub use config::{
    now_unix_sec, BuiltinEventTimerId, KillerWheelMode, OverlayToolsSuiteConfig,
    TournamentRoundEntry, WheelHistoryEntry, WheelKind, DEFAULT_1V1_WHEEL_KILLERS,
};
pub use event_timers::{
    effective_builtin_duration, format_countdown_digits, render_event_timers_overlay,
    EventTimersRuntime,
};
#[cfg(test)]
pub use event_timers::render_single_builtin_preview;
pub use wheels::{
    all_killer_roster, all_survivor_roster, compute_eligible_pool, render_spin_wheel,
    SpinWheelRuntime,
};
#[cfg(test)]
pub use wheels::winner_index_at_angle;

/// Converts an `image::RgbaImage` into a premultiplied `tiny_skia::Pixmap`.
pub(crate) fn rgba_to_premul_pixmap(img: &image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    for (src, dst) in img
        .as_raw()
        .chunks_exact(4)
        .zip(pm.data_mut().chunks_exact_mut(4))
    {
        let a = u16::from(src[3]);
        dst[0] = ((u16::from(src[0]) * a + 127) / 255) as u8;
        dst[1] = ((u16::from(src[1]) * a + 127) / 255) as u8;
        dst[2] = ((u16::from(src[2]) * a + 127) / 255) as u8;
        dst[3] = src[3];
    }
    Some(pm)
}

/// Converts a white-on-black HUD glyph (such as `hooked.png`) into a crisp white-with-alpha Pixmap.
pub(crate) fn luma_to_white_alpha_pixmap(img: &image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    for (src, dst) in img
        .as_raw()
        .chunks_exact(4)
        .zip(pm.data_mut().chunks_exact_mut(4))
    {
        let luma = ((u16::from(src[0]) + u16::from(src[1]) + u16::from(src[2])) / 3) as u8;
        let a = ((u16::from(luma) * u16::from(src[3]) + 127) / 255) as u8;
        dst[0] = a;
        dst[1] = a;
        dst[2] = a;
        dst[3] = a;
    }
    Some(pm)
}

#[derive(Deserialize)]
struct PerkAtlasManifest {
    tile_size: u32,
    columns: u32,
    records: Vec<PerkAtlasRec>,
}

#[derive(Deserialize)]
struct PerkAtlasRec {
    id: String,
}

/// Extracts and caches official 96×96 white DBD perk icons directly from bundled `teammate-perks.png`
/// plus `ds_perk_icon.png` and `hooked.png`.
pub(crate) fn bundled_perk_icon(id: &str) -> Option<&'static Pixmap> {
    static BANK: OnceLock<HashMap<String, Pixmap>> = OnceLock::new();
    let bank = BANK.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(ds_img) = image::load_from_memory(include_bytes!("../../assets/ui/hud/ds_perk_icon.png")) {
            if let Some(pm) = rgba_to_premul_pixmap(&ds_img.into_rgba8()) {
                map.insert("ds_perk_icon".to_owned(), pm);
            }
        }
        if let Ok(hook_img) = image::load_from_memory(include_bytes!("../../assets/ui/killer_hud/hooked.png")) {
            if let Some(pm) = luma_to_white_alpha_pixmap(&hook_img.into_rgba8()) {
                map.insert("hooked_icon".to_owned(), pm);
            }
        }
        if let Ok(carried_img) = image::load_from_memory(include_bytes!("../../assets/ui/killer_hud/carried.png")) {
            if let Some(pm) = luma_to_white_alpha_pixmap(&carried_img.into_rgba8()) {
                map.insert("carried_icon".to_owned(), pm);
            }
        }
        if let Ok(oni_img) = image::load_from_memory(include_bytes!("../../assets/portraits/K18_TheOni_Portrait.png")) {
            let rgba = oni_img.into_rgba8();
            let (w, h) = rgba.dimensions();
            // Frame the Oni's head/demon mask cleanly inside a square crop
            let crop_h = (h * 58 / 100).max(1).min(h);
            let crop_w = crop_h.min(w);
            let ox = (w.saturating_sub(crop_w)) / 2;
            let oy = (h * 4 / 100).min(h.saturating_sub(crop_h));
            let face = image::imageops::crop_imm(&rgba, ox, oy, crop_w, crop_h).to_image();
            let resized = image::imageops::resize(&face, 96, 96, image::imageops::FilterType::Triangle);
            if let Some(pm) = rgba_to_premul_pixmap(&resized) {
                map.insert("oni_portrait".to_owned(), pm);
            }
        }
        const NEEDED: &[&str] = &[
            "perk_survivor_borrowed_time",
            "perk_survivor_decisive_strike",
            "perk_survivor_off_the_record",
            "perk_survivor_made_for_this",
            "perk_survivor_we_re_gonna_live_forever",
            "perk_survivor_reassurance",
        ];
        if let Ok(manifest) = serde_json::from_str::<PerkAtlasManifest>(
            include_str!("../../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
        ) {
            if manifest.columns > 0 && manifest.tile_size > 0 {
                if let Ok(atlas_dyn) =
                    image::load_from_memory(include_bytes!("../../assets/ui/teammate-perks.png"))
                {
                    let atlas = atlas_dyn.into_rgba8();
                    for (idx, rec) in manifest.records.iter().enumerate() {
                        if !NEEDED.contains(&rec.id.as_str()) {
                            continue;
                        }
                        let x = (idx as u32 % manifest.columns) * manifest.tile_size;
                        let y = (idx as u32 / manifest.columns) * manifest.tile_size;
                        if x + manifest.tile_size <= atlas.width()
                            && y + manifest.tile_size <= atlas.height()
                        {
                            let tile = image::imageops::crop_imm(
                                &atlas,
                                x,
                                y,
                                manifest.tile_size,
                                manifest.tile_size,
                            )
                            .to_image();
                            if let Some(pm) = rgba_to_premul_pixmap(&tile) {
                                map.insert(rec.id.clone(), pm);
                            }
                        }
                    }
                }
            }
        }
        map
    });
    bank.get(id)
}

fn portrait_cache() -> &'static Mutex<HashMap<String, Option<Arc<Pixmap>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Pixmap>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolve_character_portrait_file(root: &Path, character: &str) -> Option<std::path::PathBuf> {
    let mut cfg = Config::default();
    cfg.streak_character = character.to_owned();
    cfg.streak_portrait_path.clear();
    crate::small_overlays::resolve_portrait_path(root, &cfg)
}

/// Loads & caches a trimmed, 192px-max premultiplied portrait `Pixmap` for any Killer or Survivor.
/// Safe to call from render functions without disk churn (each character is decoded at most once).
pub(crate) fn cached_character_portrait(root: &Path, character: &str) -> Option<Arc<Pixmap>> {
    let key = format!("{}::{}", root.display(), character);
    if let Ok(g) = portrait_cache().lock() {
        if let Some(cached) = g.get(&key) {
            return cached.clone();
        }
    }
    let loaded = resolve_character_portrait_file(root, character)
        .and_then(|p| image::open(p).ok())
        .and_then(|dyn_img| {
            let rgba = dyn_img.into_rgba8();
            let (w, h) = rgba.dimensions();
            // Crop tightly to opaque silhouette so portraits fill wheel wedges & Scrim/Tournament cards crisply
            let mut min_x = w;
            let mut min_y = h;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            for (x, y, px) in rgba.enumerate_pixels() {
                if px[3] > 12 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
            let cropped = if min_x <= max_x && min_y <= max_y {
                image::imageops::crop_imm(
                    &rgba,
                    min_x,
                    min_y,
                    max_x - min_x + 1,
                    max_y - min_y + 1,
                )
                .to_image()
            } else {
                rgba
            };
            let max_dim = 220u32;
            let resized = if cropped.width().max(cropped.height()) > max_dim {
                let scale = max_dim as f32 / cropped.width().max(cropped.height()) as f32;
                let nw = ((cropped.width() as f32 * scale).round() as u32).max(1);
                let nh = ((cropped.height() as f32 * scale).round() as u32).max(1);
                image::imageops::resize(&cropped, nw, nh, image::imageops::FilterType::Triangle)
            } else {
                cropped
            };
            rgba_to_premul_pixmap(&resized).map(Arc::new)
        });
    if let Ok(mut g) = portrait_cache().lock() {
        g.insert(key, loaded.clone());
    }
    loaded
}

/// Draws a portrait Pixmap inside `dst_rect` preserving aspect ratio with a soft dark drop shadow.
pub(crate) fn draw_portrait_with_shadow(
    pm: &mut Pixmap,
    portrait: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shadow_alpha: u8,
) {
    let pw = portrait.width().max(1) as f32;
    let ph = portrait.height().max(1) as f32;
    let scale = (w / pw).min(h / ph);
    let dw = pw * scale;
    let dh = ph * scale;
    let ox = x + (w - dw) * 0.5;
    let oy = y + (h - dh);

    if shadow_alpha > 0 {
        // Soft radial vignette drop shadow behind portrait
        let cx = ox + dw * 0.5;
        let cy = oy + dh * 0.55;
        let rx = dw * 0.54;
        let ry = dh * 0.52;
        for (k, mul) in [(1.12_f32, 0.25_f32), (0.94, 0.42), (0.76, 0.55)] {
            if let Some(oval) = oval_path(cx, cy, rx * k, ry * k) {
                let mut p = Paint::default();
                p.anti_alias = true;
                p.set_color(Color::from_rgba8(6, 5, 10, (shadow_alpha as f32 * mul) as u8));
                pm.fill_path(&oval, &p, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    let paint = PixmapPaint {
        opacity: 1.0,
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    pm.draw_pixmap(
        0,
        0,
        portrait.as_ref(),
        &paint,
        Transform::from_scale(scale, scale).post_translate(ox, oy),
        None,
    );
}

pub(crate) fn oval_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<SkiaPath> {
    if rx <= 0.1 || ry <= 0.1 {
        return None;
    }
    let k = 0.5522848_f32;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + rx * k, cy - ry, cx + rx, cy - ry * k, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ry * k, cx + rx * k, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - rx * k, cy + ry, cx - rx, cy + ry * k, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ry * k, cx - rx * k, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

pub(crate) fn circle_path(cx: f32, cy: f32, r: f32) -> Option<SkiaPath> {
    oval_path(cx, cy, r, r)
}

/// Builds a polyline arc from `start_rad` to `end_rad` (standard radians, `-FRAC_PI_2` = 12 o'clock).
pub(crate) fn arc_path(cx: f32, cy: f32, r: f32, start_rad: f32, end_rad: f32) -> Option<SkiaPath> {
    let sweep = end_rad - start_rad;
    if r <= 0.1 || sweep.abs() < 0.002 {
        return None;
    }
    let steps = ((sweep.abs() * r / 3.0).ceil() as usize).clamp(8, 128);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_rad + sweep * t;
        let px = cx + r * a.cos();
        let py = cy + r * a.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.finish()
}

pub(crate) fn stroke_arc(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    start_rad: f32,
    end_rad: f32,
    width: f32,
    col: [u8; 4],
    cap: LineCap,
) {
    let Some(path) = arc_path(cx, cy, r, start_rad, end_rad) else {
        return;
    };
    let mut p = Paint::default();
    p.anti_alias = true;
    p.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
    pm.stroke_path(
        &path,
        &p,
        &Stroke {
            width,
            line_cap: cap,
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
}

pub(crate) fn fill_linear_round_rect(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    c0: [u8; 4],
    c1: [u8; 4],
    vertical: bool,
) {
    let Some(path) = crate::overlay::rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    let p1 = if vertical {
        Point::from_xy(x, y + h)
    } else {
        Point::from_xy(x + w, y)
    };
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x, y),
        p1,
        vec![
            GradientStop::new(0.0, Color::from_rgba8(c0[0], c0[1], c0[2], c0[3])),
            GradientStop::new(1.0, Color::from_rgba8(c1[0], c1[1], c1[2], c1[3])),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(c0[0], c0[1], c0[2], c0[3]));
    }
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Draws glowing neon digits (used by Event Timers, Wiggle, Hook Stage, etc.).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_neon_text(
    pm: &mut Pixmap,
    font: &ab_glyph::FontArc,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    core_rgba: [u8; 4],
    glow_rgb: [u8; 3],
    align: TextAlign,
    scale: f32,
) {
    let a_scale = core_rgba[3] as f32 / 255.0;
    let g_outer = (2.8 * scale).clamp(1.2, 5.2);
    let g_mid = (1.4 * scale).clamp(0.7, 2.8);
    let dark_o = (1.1 * scale).clamp(0.6, 2.2);

    let outer = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (58.0 * a_scale) as u8];
    for &(dx, dy) in &[
        (-g_outer, 0.0),
        (g_outer, 0.0),
        (0.0, -g_outer),
        (0.0, g_outer),
        (-g_outer * 0.72, -g_outer * 0.72),
        (g_outer * 0.72, -g_outer * 0.72),
        (-g_outer * 0.72, g_outer * 0.72),
        (g_outer * 0.72, g_outer * 0.72),
    ] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, outer, align, false);
    }
    let mid = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (142.0 * a_scale) as u8];
    for &(dx, dy) in &[(-g_mid, 0.0), (g_mid, 0.0), (0.0, -g_mid), (0.0, g_mid)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, mid, align, false);
    }
    let dark = [14, 10, 18, (148.0 * a_scale) as u8];
    for &(dx, dy) in &[(-dark_o, dark_o), (dark_o, dark_o), (0.0, dark_o * 1.1)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, dark, align, false);
    }
    draw_text(pm, font, text, x, y, max_w, px, core_rgba, align, false);
}

/// Computes screen position for an OverlayTools overlay using physical monitor bounds
/// and automatic off-screen / single-monitor recovery without mutating saved user settings.
pub(crate) fn resolve_ot_overlay_position(
    id: crate::overlay::OverlayId,
    pos: &OverlayPos,
    size: (i32, i32),
    game: (i32, i32, i32, i32),
    game_win: Option<crate::capture::WindowRect>,
    default_xy: (i32, i32),
    allow_outside_game: bool,
) -> (i32, i32) {
    if pos.x != -1 || pos.y != -1 {
        let saved_x = if pos.x != -1 { pos.x } else { game.0 + default_xy.0 };
        let saved_y = if pos.y != -1 { pos.y } else { game.1 + default_xy.1 };
        let res = crate::overlay::resolve_custom_overlay_position_live(
            Some(id),
            (saved_x, saved_y),
            size,
            (pos.scale.clamp(1, 1000) as u32).max(1),
            game,
            game_win,
            allow_outside_game,
        );
        (res.x, res.y)
    } else {
        crate::overlay::clear_overlay_placement(id);
        crate::overlay::resolve_default_overlay_position(
            (game.0 + default_xy.0, game.1 + default_xy.1),
            size,
            game,
        )
    }
}

/// Formats a canonical `"The Blight (Мор)"` / `"Surv: Meg Thomas (Мэг)"` key into a clean
/// single-language esports overlay display string (English in EN, Russian name in RU).
pub(crate) fn clean_character_display(raw: &str, lang: crate::config::UiLang) -> String {
    let base = raw.strip_prefix("Surv: ").unwrap_or(raw).trim();
    if lang.is_en() {
        return match base.find(" (") {
            Some(idx) if idx > 0 => base[..idx].trim_end().to_owned(),
            _ => base.to_owned(),
        };
    }
    if let Some(open) = base.find(" (") {
        let rest = &base[open + 2..];
        if let Some(ru) = rest.strip_suffix(')') {
            let trimmed = ru.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    base.to_owned()
}

/// Compact single-word/short character label for tight Spin Wheel inner wedges (`n <= 16`).
pub(crate) fn compact_character_label(raw: &str, lang: crate::config::UiLang) -> String {
    let clean = clean_character_display(raw, lang);
    let no_the = if lang.is_en() {
        clean.strip_prefix("The ").unwrap_or(&clean)
    } else {
        clean.as_str()
    };
    no_the
        .split(" / ")
        .next()
        .unwrap_or(no_the)
        .trim()
        .to_owned()
}
