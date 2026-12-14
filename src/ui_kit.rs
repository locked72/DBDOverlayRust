use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use egui::emath::GuiRounding;
use egui::{
    Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Id, Layout, Margin,
    Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use crate::config::UiTheme;

// ── Unified Concentric Geometry Scale (Linear / macOS HIG / Vercel Geist / Discord / Fluent 2) ──
// Every nested pair obeys `inner_radius = outer_radius - inset` so curves share a common center;
// full capsule pills are reserved strictly for toggle switches and circular indicators.
pub const R_MICRO: u8 = 4;      // Keycaps (kbd), version pills, rank badges, progress bars
pub const R_CONTROL: u8 = 6;    // Buttons, topbar actions, inputs, search, chips, list rows, segment inner
pub const R_NAV: u8 = 7;        // Sidebar navigation items, Bloodweb queue rows & icon tiles
pub const R_CONTAINER: u8 = 8;  // Segmented outer track (6+2=8), list_box, nested metric pods, status card
pub const R_CARD: u8 = 10;      // Surface cards, main panes, popups, window frames

pub const BG_SIDEBAR: Color32 = Color32::from_rgb(18, 21, 27);
pub const BG_CANVAS: Color32 = Color32::from_rgb(13, 16, 21);
pub const BG_CARD: Color32 = Color32::from_rgb(24, 28, 36);
pub const BG_TRACK: Color32 = Color32::from_rgb(16, 19, 25);
pub const BG_CONTROL: Color32 = Color32::from_rgb(32, 37, 48);
pub const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(41, 48, 62);
pub const BG_CONTROL_ACTIVE: Color32 = Color32::from_rgb(28, 52, 84);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(36, 42, 54);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(60, 72, 94);
pub const DIVIDER: Color32 = Color32::from_rgb(32, 37, 48);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(246, 248, 252);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(206, 214, 226);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(166, 176, 194);

pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(168, 199, 250);
pub const ACCENT_DARK_TEXT: Color32 = Color32::from_rgb(6, 46, 111);
pub const ACCENT_CONTAINER_TEXT: Color32 = Color32::from_rgb(232, 242, 255);

pub const STATUS_OK: Color32 = Color32::from_rgb(110, 214, 158);
pub const STATUS_WARN: Color32 = Color32::from_rgb(245, 182, 86);
pub const STATUS_IDLE: Color32 = Color32::from_rgb(102, 112, 130);

pub const DANGER_BG: Color32 = Color32::from_rgb(46, 23, 28);
pub const DANGER_BORDER: Color32 = Color32::from_rgb(104, 46, 56);
pub const DANGER_TEXT: Color32 = Color32::from_rgb(245, 148, 154);

pub const SUCCESS_BG: Color32 = Color32::from_rgb(20, 44, 34);
pub const SUCCESS_BORDER: Color32 = Color32::from_rgb(42, 98, 72);
pub const SUCCESS_TEXT: Color32 = Color32::from_rgb(126, 224, 174);

#[derive(Clone, Copy)]
pub struct UiPalette {
    pub sidebar: Color32,
    pub canvas: Color32,
    pub card: Color32,
    pub track: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub border: Color32,
    pub strong_border: Color32,
    pub divider: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_on_container: Color32,
    pub glass: bool,
}

const GRAPHITE: UiPalette = UiPalette {
    sidebar: BG_SIDEBAR, canvas: BG_CANVAS, card: BG_CARD, track: BG_TRACK,
    control: BG_CONTROL, hover: BG_CONTROL_HOVER, active: BG_CONTROL_ACTIVE,
    border: BORDER_SUBTLE, strong_border: BORDER_STRONG, divider: DIVIDER,
    text: TEXT_PRIMARY, secondary: TEXT_SECONDARY, muted: TEXT_MUTED,
    accent: ACCENT_LIGHT, accent_text: ACCENT_DARK_TEXT, accent_on_container: ACCENT_CONTAINER_TEXT,
    glass: false,
};
// ── Apple Liquid Glass (macOS Tahoe / iOS 26) Calm Smoked Crystal Palette ──
// Note: all translucent premultiplied channels strictly satisfy r,g,b <= a (zero additive white glare!),
// while smoked-crystal opacity + crisp high-contrast light text stay effortless to read even over bright backgrounds.
const GLASS: UiPalette = UiPalette {
    sidebar: Color32::from_rgba_premultiplied(9, 12, 18, 158),
    canvas: Color32::from_rgba_premultiplied(7, 9, 14, 128),
    card: Color32::from_rgba_premultiplied(12, 16, 24, 176),
    track: Color32::from_rgba_premultiplied(9, 12, 18, 188),
    control: Color32::from_rgba_premultiplied(24, 30, 42, 188),
    hover: Color32::from_rgba_premultiplied(38, 48, 66, 206),
    active: Color32::from_rgba_premultiplied(36, 64, 102, 218),
    border: Color32::from_rgba_premultiplied(22, 26, 34, 38),
    strong_border: Color32::from_rgba_premultiplied(46, 54, 70, 74),
    divider: Color32::from_rgba_premultiplied(16, 20, 26, 28),
    text: Color32::from_rgb(250, 252, 255),
    secondary: Color32::from_rgb(224, 232, 244),
    muted: Color32::from_rgb(192, 202, 220),
    accent: Color32::from_rgb(168, 206, 255),
    accent_text: Color32::from_rgb(8, 30, 62),
    accent_on_container: Color32::from_rgb(244, 250, 255),
    glass: true,
};

thread_local! {
    static CUSTOM_WEIGHTS_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Checks whether the custom Google Sans weight families (`gs_medium`, `gs_semibold`)
/// have been committed by egui's font manager for the active frame. Prevents panics on
/// cold contexts where `set_fonts` was queued mid-frame and takes effect on the next pass.
pub fn sync_frame_font_weights(ctx: &egui::Context) {
    let cached_id = Id::new("dbd-ui-weights-ready");
    if ctx.data(|d| d.get_temp::<bool>(cached_id).unwrap_or(false)) {
        CUSTOM_WEIGHTS_READY.with(|c| c.set(true));
        return;
    }
    let ready = ctx.fonts(|f| {
        f.families()
            .iter()
            .any(|fam| matches!(fam, FontFamily::Name(n) if n.as_ref() == "gs_semibold"))
    });
    CUSTOM_WEIGHTS_READY.with(|c| c.set(ready));
    if ready {
        ctx.data_mut(|d| d.insert_temp(cached_id, true));
    } else {
        ctx.request_repaint();
    }
}

pub fn font_medium(size: f32) -> egui::FontId {
    if CUSTOM_WEIGHTS_READY.with(|c| c.get()) {
        egui::FontId::new(size, FontFamily::Name("gs_medium".into()))
    } else {
        egui::FontId::proportional(size)
    }
}

pub fn font_semibold(size: f32) -> egui::FontId {
    if CUSTOM_WEIGHTS_READY.with(|c| c.get()) {
        egui::FontId::new(size, FontFamily::Name("gs_semibold".into()))
    } else {
        egui::FontId::proportional(size)
    }
}

pub fn text_medium(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(font_medium(size)).color(color)
}

pub fn text_semibold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(font_semibold(size)).color(color)
}

pub fn theme_palette(theme: UiTheme) -> UiPalette {
    if theme.is_glass() { GLASS } else { GRAPHITE }
}

pub fn current_theme(ctx: &egui::Context) -> UiTheme {
    ctx.data(|data| data.get_temp(Id::new("dbd-ui-theme")).unwrap_or_default())
}

pub fn configured_theme(ctx: &egui::Context) -> Option<UiTheme> {
    ctx.data(|data| data.get_temp(Id::new("dbd-ui-theme")))
}

pub fn current_lang(ctx: &egui::Context) -> crate::config::UiLang {
    ctx.data(|data| data.get_temp(Id::new("dbd-ui-lang")).unwrap_or_default())
}

pub fn set_lang(ctx: &egui::Context, lang: crate::config::UiLang) {
    ctx.data_mut(|data| data.insert_temp(Id::new("dbd-ui-lang"), lang));
}

pub fn ui_palette(ui: &Ui) -> UiPalette {
    theme_palette(current_theme(ui.ctx()))
}

impl UiPalette {
    pub fn radius(self, graphite: u8, glass: u8) -> CornerRadius {
        CornerRadius::same(if self.glass { glass } else { graphite })
    }
}

static SHARED_GS_MEDIUM: std::sync::OnceLock<Option<Arc<Vec<u8>>>> = std::sync::OnceLock::new();
static SHARED_GS_BOLD: std::sync::OnceLock<Option<Arc<Vec<u8>>>> = std::sync::OnceLock::new();

pub(crate) fn shared_google_sans_medium() -> Option<Arc<Vec<u8>>> {
    SHARED_GS_MEDIUM
        .get_or_init(|| {
            let gs_dir = crate::resolve_project_root().join("assets/fonts/google-sans");
            std::fs::read(gs_dir.join("GoogleSans-Medium.ttf")).ok().map(Arc::new)
        })
        .clone()
}

pub(crate) fn shared_google_sans_bold() -> Option<Arc<Vec<u8>>> {
    SHARED_GS_BOLD
        .get_or_init(|| {
            let gs_dir = crate::resolve_project_root().join("assets/fonts/google-sans");
            std::fs::read(gs_dir.join("GoogleSans-Bold.ttf")).ok().map(Arc::new)
        })
        .clone()
}

fn cached_ui_fonts() -> &'static FontDefinitions {
    static UI_FONTS: std::sync::OnceLock<FontDefinitions> = std::sync::OnceLock::new();
    UI_FONTS.get_or_init(|| {
        let mut fonts = FontDefinitions::empty();
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let fonts_dir = PathBuf::from(&windir).join("Fonts");
        let gs_dir = crate::resolve_project_root().join("assets/fonts/google-sans");

        // 1. Register Windows Segoe UI + Segoe UI Symbol + embedded Poppins as guaranteed fallback chain
        //    (works cleanly with egui `default_fonts` disabled while preserving all arrows/checkmarks/icons).
        let mut fallback_chain: Vec<String> = Vec::new();
        if let Ok(bytes) = std::fs::read(fonts_dir.join("segoeui.ttf")) {
            fonts.font_data.insert("segoe_ui".into(), Arc::new(FontData::from_owned(bytes)));
            fallback_chain.push("segoe_ui".into());
        }
        if let Ok(bytes) = std::fs::read(fonts_dir.join("seguisym.ttf")) {
            fonts.font_data.insert("segoe_sym".into(), Arc::new(FontData::from_owned(bytes)));
            fallback_chain.push("segoe_sym".into());
        }
        fonts.font_data.insert(
            "poppins_embedded".into(),
            Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Poppins-Regular.ttf"))),
        );
        fallback_chain.push("poppins_embedded".into());

        // 2. Load official OFL Google Sans + Google Sans Code (read Regular only if Medium is missing!).
        // Because egui rasterizes grayscale glyphs without DirectWrite ClearType stem darkening,
        // stepping up one optical weight (Medium 500 -> body, SemiBold 600 -> emphasis, Bold 700 -> headers)
        // produces razor-sharp desktop legibility identical to native Chrome/Material 3 at 100%-200% DPI.
        let gs_med = shared_google_sans_medium();
        let gs_semi = std::fs::read(gs_dir.join("GoogleSans-SemiBold.ttf")).ok();
        let gs_bold = shared_google_sans_bold();
        let gs_code = std::fs::read(gs_dir.join("GoogleSansCode-Regular.ttf")).ok();

        let mut prop_list: Vec<String> = Vec::new();
        if let Some(arc) = gs_med {
            fonts.font_data.insert("gs_medium_body".into(), Arc::new(FontData::from_owned((*arc).clone())));
            prop_list.push("gs_medium_body".into());
        } else if let Ok(bytes) = std::fs::read(gs_dir.join("GoogleSans-Regular.ttf")) {
            fonts.font_data.insert("gs_regular".into(), Arc::new(FontData::from_owned(bytes)));
            prop_list.push("gs_regular".into());
        } else if let Ok(bytes) = std::fs::read(crate::resolve_project_root().join("assets/fonts/inter/Inter-Variable.ttf")) {
            fonts.font_data.insert("inter".into(), Arc::new(FontData::from_owned(bytes)));
            prop_list.push("inter".into());
        }
        prop_list.extend(fallback_chain.iter().cloned());
        fonts.families.insert(FontFamily::Proportional, prop_list.clone());

        let mut med_list: Vec<String> = Vec::new();
        if let Some(bytes) = gs_semi {
            fonts.font_data.insert("gs_semibold_data".into(), Arc::new(FontData::from_owned(bytes)));
            med_list.push("gs_semibold_data".into());
        }
        med_list.extend(prop_list.iter().cloned());
        fonts.families.insert(FontFamily::Name("gs_medium".into()), med_list.clone());

        let mut semi_list: Vec<String> = Vec::new();
        if let Some(arc) = gs_bold {
            fonts.font_data.insert("gs_bold_data".into(), Arc::new(FontData::from_owned((*arc).clone())));
            semi_list.push("gs_bold_data".into());
        }
        semi_list.extend(med_list.iter().cloned());
        fonts.families.insert(FontFamily::Name("gs_semibold".into()), semi_list);

        let mut mono_list: Vec<String> = Vec::new();
        if let Some(bytes) = gs_code {
            fonts.font_data.insert("gs_code".into(), Arc::new(FontData::from_owned(bytes)));
            mono_list.push("gs_code".into());
        }
        if let Ok(bytes) = std::fs::read(fonts_dir.join("consola.ttf")) {
            fonts.font_data.insert("consolas".into(), Arc::new(FontData::from_owned(bytes)));
            mono_list.push("consolas".into());
        }
        mono_list.extend(prop_list);
        fonts.families.insert(FontFamily::Monospace, mono_list);
        fonts
    })
}

pub fn configure_theme(ctx: &egui::Context, theme: UiTheme) {
    let fonts_ready = ctx.data(|d| d.get_temp::<bool>(Id::new("dbd-ui-fonts-loaded")).unwrap_or(false));
    if !fonts_ready {
        ctx.set_fonts(cached_ui_fonts().clone());
        ctx.data_mut(|d| d.insert_temp(Id::new("dbd-ui-fonts-loaded"), true));
    }

    ctx.data_mut(|data| data.insert_temp(Id::new("dbd-ui-theme"), theme));
    let palette = theme_palette(theme);
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = if palette.glass { Color32::from_rgba_premultiplied(24, 28, 36, 232) } else { palette.card };
    style.visuals.panel_fill = palette.canvas;
    style.visuals.extreme_bg_color = palette.track;
    style.visuals.faint_bg_color = palette.control;
    style.visuals.override_text_color = Some(palette.text);
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 22,
        spread: 0,
        color: Color32::from_black_alpha(128),
    };
    style.visuals.window_stroke = Stroke::new(1.0_f32, palette.border);
    style.visuals.window_corner_radius = CornerRadius::same(R_CARD);

    style.visuals.widgets.noninteractive.bg_fill = palette.card;
    style.visuals.widgets.noninteractive.weak_bg_fill = palette.card;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text);
    style.visuals.widgets.noninteractive.corner_radius = CornerRadius::same(R_CONTROL);

    style.visuals.widgets.inactive.bg_fill = palette.control;
    style.visuals.widgets.inactive.weak_bg_fill = palette.control;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text);
    style.visuals.widgets.inactive.corner_radius = CornerRadius::same(R_CONTROL);

    style.visuals.widgets.hovered.bg_fill = palette.hover;
    style.visuals.widgets.hovered.weak_bg_fill = palette.hover;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.strong_border);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.text);
    style.visuals.widgets.hovered.corner_radius = CornerRadius::same(R_CONTROL);

    style.visuals.widgets.active.bg_fill = palette.active;
    style.visuals.widgets.active.weak_bg_fill = palette.active;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.strong_border);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette.accent_on_container);
    style.visuals.widgets.active.corner_radius = CornerRadius::same(R_CONTROL);

    style.visuals.widgets.open.bg_fill = palette.hover;
    style.visuals.widgets.open.weak_bg_fill = palette.hover;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.strong_border);
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.text);
    style.visuals.widgets.open.corner_radius = CornerRadius::same(R_CONTROL);

    style.visuals.selection.bg_fill = palette.active;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, palette.accent);

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 5.0,
        floating_width: 3.5,
        floating_allocated_width: 8.0,
        handle_min_length: 30.0,
        bar_inner_margin: 4.0,
        bar_outer_margin: 3.0,
        foreground_color: true,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.12,
        dormant_handle_opacity: 0.14,
        active_handle_opacity: 0.34,
        interact_handle_opacity: 0.62,
    };
    ctx.set_style(style);
}

/// Clean Google Sans page header with crisp Bold title and high-legibility subtitle
pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    let palette = ui_palette(ui);
    ui.label(text_semibold(title, if palette.glass { 26.0 } else { 24.5 }, palette.text));
    ui.add_space(4.0);
    ui.label(RichText::new(subtitle).size(13.2).color(palette.secondary));
    ui.add_space(16.0);
}

/// Clear Google Material 3 tinted section caption above a card
pub fn section_label(ui: &mut Ui, text: &str) {
    let palette = ui_palette(ui);
    let col = if palette.glass {
        Color32::from_rgb(196, 212, 236)
    } else {
        Color32::from_rgb(176, 196, 224)
    };
    ui.label(text_medium(text, 11.4, col));
    ui.add_space(6.0);
}

/// An inset, feathered highlight. egui tessellates the underlying fill and outline.
pub(crate) fn glass_surface(ui: &Ui, rect: Rect, radius: f32) -> egui::Shape {
    crate::glass_scene::control(ui,rect,radius);
    let rect = rect.round_to_pixels(ui.painter().pixels_per_point());
    if !rect.is_positive() {
        return egui::Shape::Noop;
    }

    let pixel = 1.0 / ui.painter().pixels_per_point();
    let radius = radius.min(rect.height() * 0.5).min(rect.width() * 0.5);
    // Keep the entire highlight inside the stock outline, and fade to zero on
    // both sides so the decoration cannot introduce a second silhouette.
    let insets = [2.8_f32.max(2.4 * pixel), 1.0 + 0.45 * pixel, 0.65 * pixel, 0.1 * pixel];
    if radius <= insets[0] {
        return egui::Shape::Noop;
    }
    let centers = [
        rect.right_bottom() - egui::vec2(radius, radius),
        rect.left_bottom() + egui::vec2(radius, -radius),
        rect.left_top() + egui::vec2(radius, radius),
        rect.right_top() + egui::vec2(-radius, radius),
    ];

    // Choose the arc resolution in physical pixels instead of hard-coding the
    // same polygon for a button at 100% and a large card at 200%.
    let segments = ((3.0 * radius / pixel).sqrt().ceil() as u32).clamp(7, 24);
    let pointer = ui.input(|input| input.pointer.hover_pos());
    let mut mesh = egui::Mesh::default();
    let mut add_point = |point: Pos2, normal: Vec2| {
        let key = (-0.52 * normal.x - 0.85 * normal.y).max(0.0);
        let bounce = (0.8 * normal.x + 0.6 * normal.y).max(0.0);
        let near = pointer.map_or(0.0, |p| (1.0 - p.distance(point) / 88.0).clamp(0.0, 1.0).powi(2));
        // Understated Apple macOS Tahoe smoked-crystal rim (quiet at rest, gentle specular on hover).
        let alphas = [0, (2.0 + 10.0 * key + 22.0 * near) as u8,
            (5.0 + 24.0 * key + 9.0 * bounce + 36.0 * near) as u8, 0];
        for (inset, alpha) in insets.into_iter().zip(alphas) {
            mesh.colored_vertex(point - normal * inset, Color32::from_white_alpha(alpha));
        }
    };
    for (corner, center) in centers.iter().enumerate() {
        for step in 0..=segments {
            let angle = (corner as f32 + step as f32 / segments as f32) * std::f32::consts::FRAC_PI_2;
            let (sin, cos) = angle.sin_cos();
            let normal = egui::vec2(cos, sin);
            let point = *center + normal * radius;
            add_point(point, normal);
            if step == segments {
                let end = centers[(corner + 1) % 4] + normal * radius;
                let steps = (point.distance(end) / 24.0).ceil() as usize;
                for i in 1..steps {
                    add_point(point.lerp(end, i as f32 / steps as f32), normal);
                }
            }
        }
    }
    let count = mesh.vertices.len() as u32 / 4;
    for i in 0..count {
        let start = i * 4;
        let next = ((i + 1) % count) * 4;
        for layer in 0..3 {
            let a = start + layer;
            let b = next + layer;
            mesh.add_triangle(a, a + 1, b + 1);
            mesh.add_triangle(a, b + 1, b);
        }
    }
    egui::Shape::mesh(mesh)
}

/// Clean tonal surface card (Material 3 rounded surfaceContainer / calm Apple Liquid Glass plate)
pub fn surface_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let palette = ui_palette(ui);
    let mut material = None;
    let card = egui::Frame::new()
        .fill(palette.card)
        .stroke(if palette.glass {
            Stroke::new(1.0_f32, palette.border)
        } else {
            Stroke::new(1.0_f32, Color32::from_rgb(33, 39, 50))
        })
        .corner_radius(CornerRadius::same(R_CARD))
        .shadow(if palette.glass {
            egui::epaint::Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(38) }
        } else {
            egui::epaint::Shadow::NONE
        })
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            if palette.glass { material = Some(ui.painter().add(egui::Shape::Noop)); }
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
    if let Some(slot) = material {
        if ui.is_rect_visible(card.response.rect) {
            ui.painter().set(slot, glass_surface(ui, card.response.rect, f32::from(R_CARD)));
        }
    }
}

/// 1px hairline divider inside a card between setting rows
pub fn row_divider(ui: &mut Ui) {
    let palette = ui_palette(ui);
    ui.add_space(4.5);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
        Stroke::new(1.0_f32, palette.divider),
    );
    ui.add_space(4.5);
}

/// Compact keycap badge for hotkeys (e.g. `F8`, `Ctrl+H`)
pub fn kbd(ui: &mut Ui, text: &str) {
    let palette = ui_palette(ui);
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_MICRO))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(10.5).color(palette.secondary));
        });
}

/// Smooth Material 3 Expressive / Apple Liquid Glass pill toggle switch
pub fn toggle_switch(ui: &mut Ui, on: &mut bool) -> Response {
    let palette = ui_palette(ui);
    let desired_size = Vec2::new(38.0, 21.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, ""));

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_with_time(response.id, *on, if palette.glass { 0.19 } else { 0.15 });
        let painter = ui.painter();
        let rect = rect.round_to_pixels(painter.pixels_per_point());
        let radius = rect.height() * 0.5;
        let pressed = response.is_pointer_button_down_on();
        let (track, outline, knob) = if palette.glass {
            glass_switch_colors(response.enabled(), response.hovered(), pressed, how_on)
        } else {
            (
                lerp_color(
                    if response.hovered() { Color32::from_rgb(44, 51, 65) } else { Color32::from_rgb(36, 42, 54) },
                    if response.hovered() { Color32::from_rgb(186, 212, 255) } else { palette.accent },
                    how_on,
                ),
                lerp_color(Color32::from_rgb(84, 94, 114), palette.accent, how_on),
                lerp_color(Color32::from_rgb(142, 152, 172), palette.accent_text, how_on),
            )
        };
        let rounding = CornerRadius::same(radius.round() as u8);
        if palette.glass { crate::glass_scene::control(ui,rect,radius); }
        let edge = Stroke::new(if palette.glass { 1.0_f32 } else { 1.25_f32 }, outline);
        painter.rect(rect, rounding, track, edge, StrokeKind::Inside);
        if response.has_focus() {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(rounding.nw + 2),
                Stroke::new(1.0_f32, palette.accent), StrokeKind::Outside);
        }

        let center_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = Pos2::new(center_x, rect.center().y);
        // Material 3 Expressive thumb expands smoothly from 5.6px (OFF) to 7.6px (ON)!
        let knob_radius = if palette.glass {
            radius - if pressed { 3.8 } else { 3.0 }
        } else {
            egui::lerp(5.6..=7.6, how_on) + if pressed { 0.8 } else { 0.0 }
        };
        if palette.glass && response.enabled() {
            painter.circle_filled(center + egui::vec2(0.0, 0.75), knob_radius, Color32::from_black_alpha(72));
        }
        if palette.glass && response.enabled() {
            let press = ui.ctx().animate_bool_with_time(response.id.with("drop"), pressed, 0.14);
            let travel = 4.0 * how_on * (1.0 - how_on);
            let lift = (press.max(travel * 1.15)).clamp(0.0, 1.0);
            let size = egui::vec2(
                2.0 * knob_radius + 6.0 * travel + 5.5 * press,
                2.0 * knob_radius - 1.2 * travel + 3.2 * press,
            );
            glass_drop_optical(ui, Rect::from_center_size(center, size), knob, lift);
        } else {
            painter.circle_filled(center, knob_radius, knob);
        }

    }

    response
}

fn step_spring(ctx: &egui::Context, id: Id, target: f32, stiffness: f32, damping: f32) -> (f32, f32) {
    let dt = ctx.input(|i| i.unstable_dt).clamp(0.001, 0.05);
    let mut s: crate::ui_lens_gl::Spring1D = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let (pos, vel, moving) = s.step(target, dt, stiffness, damping);
    ctx.data_mut(|d| d.insert_temp(id, s));
    if moving {
        ctx.request_repaint();
    }
    (pos, vel)
}

/// Tight-tolerance spring for unit `[0, 1]` parameters (e.g. optical glass `lift`) so decay never pops at 0.08.
fn step_spring_unit(ctx: &egui::Context, id: Id, target: f32, stiffness: f32, damping: f32) -> (f32, f32) {
    let dt = ctx.input(|i| i.unstable_dt).clamp(0.001, 0.05);
    let mut s: crate::ui_lens_gl::Spring1D = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let (pos, vel, moving) = s.step_with_tol(target, dt, stiffness, damping, 0.004, 0.03);
    ctx.data_mut(|d| d.insert_temp(id, s));
    if moving {
        ctx.request_repaint();
    }
    (pos, vel)
}

/// Translucent meniscus and a directional highlight, shared by switch and slider thumbs.
/// At rest renders a crisp high-contrast pearl drop; when pressed, dragged, or sliding (`lift > 0`),
/// morphs into a live OpenGL GLSL magnifying glass droplet refracting the track underneath (iOS 26 style!).
fn glass_drop_optical(ui: &Ui, rect: Rect, tint: Color32, lift: f32) {
    let lift = lift.clamp(0.0, 1.0);
    let radius = rect.height().min(rect.width()) * 0.5;
    let rounding = CornerRadius::same(radius.round() as u8);
    let painter = ui.painter();
    let use_gl = crate::ui_lens_gl::is_available() && lift > 0.03;
    if use_gl {
        // Crossfade resting pearl into pure transparent crystal refractor as `lift` rises to 1.0!
        let pearl_alpha = ((1.0 - lift * 0.92) * 212.0).round().clamp(0.0, 212.0) as u8;
        if pearl_alpha > 4 {
            painter.rect_filled(
                rect,
                rounding,
                Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), pearl_alpha),
            );
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let tint_rgb = [
            f32::from(tint.r()) / 255.0,
            f32::from(tint.g()) / 255.0,
            f32::from(tint.b()) / 255.0,
        ];
        crate::ui_lens_gl::paint_lens(
            ui,
            crate::ui_lens_gl::GlassLensParams::droplet(rect, lift, tint_rgb, pointer),
        );
    } else {
        painter.rect_filled(rect.translate(egui::vec2(0., 1.)), rounding, Color32::from_black_alpha(48));
        painter.rect_filled(rect, rounding, Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 210));
        painter.add(glass_surface(ui, rect, radius));
        let direction = ui.input(|i| i.pointer.hover_pos()).map_or(-0.4, |p|
            ((p.x - rect.center().x) / 48.).clamp(-1., 1.));
        let focus = rect.center() + egui::vec2(direction * radius * 0.42, -radius * 0.48);
        painter.rect_filled(
            Rect::from_center_size(focus, egui::vec2(radius * 0.74, radius * 0.23)),
            rounding,
            Color32::from_white_alpha(154),
        );
    }
}

/// Resolve switch colors before painting. The knob keeps contrast with the
/// track throughout the animation and does not inherit the global accent fill.
fn glass_switch_colors(enabled: bool, hover: bool, pressed: bool, t: f32) -> (Color32, Color32, Color32) {
    let (off, on, edge_off, edge_on, knob) = match (enabled, pressed, hover) {
        (false, _, _) => ([43, 46, 53], [58, 71, 83], [82, 88, 98], [91, 109, 123], [151, 158, 168]),
        (true, true, _) => ([37, 42, 51], [47, 81, 105], [119, 130, 143], [118, 163, 193], [218, 227, 236]),
        (true, false, true) => ([55, 61, 71], [60, 101, 133], [128, 138, 151], [146, 185, 210], [247, 250, 254]),
        (true, false, false) => ([44, 49, 59], [49, 89, 120], [97, 108, 121], [120, 166, 195], [232, 240, 248]),
    };
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    (lerp_color(rgb(off), rgb(on), t), lerp_color(rgb(edge_off), rgb(edge_on), t), rgb(knob))
}

/// Clean two-column setting row: label + optional hotkey badge + optional hint on left, custom control on right
pub fn setting_row(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    add_right: impl FnOnce(&mut Ui),
) {
    let palette = ui_palette(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(text_medium(label, 13.5, palette.text));
                if let Some(hk) = hotkey {
                    kbd(ui, hk);
                }
            });
            if let Some(h) = hint {
                ui.label(RichText::new(h).size(12.0).color(palette.muted));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            add_right(ui);
        });
    });
}

/// Setting row with right-aligned smooth toggle switch
pub fn setting_toggle_row(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    val: &mut bool,
) -> bool {
    let mut changed = false;
    setting_row(ui, label, hint, hotkey, |ui| {
        if toggle_switch(ui, val).changed() {
            changed = true;
        }
    });
    changed
}

/// Compact toggle row for sidebars (left label, right switch) with guaranteed height and vertical centering
#[allow(dead_code)]
pub fn compact_toggle_row(ui: &mut Ui, label: &str, val: &mut bool) -> bool {
    let palette = ui_palette(ui);
    let mut changed = false;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(w, 23.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.label(RichText::new(label).size(12.0).color(palette.secondary));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if toggle_switch(ui, val).changed() {
                    changed = true;
                }
            });
        },
    );
    changed
}

/// Visual tone for action/toggle pill buttons in the top command bar or sidebar
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarBtnTone {
    Neutral,
    ActiveAccent,
    ActiveOk,
    ActiveWarn,
}

/// Compact auto-width pill button for the top command bar with crisp hover/active tones
/// and optional glowing status dot (works in both Google UI and Liquid Glass).
pub fn topbar_pill_button(
    ui: &mut Ui,
    label: &str,
    tone: SidebarBtnTone,
    height: f32,
    monospace: bool,
) -> Response {
    let palette = ui_palette(ui);
    let font = if monospace {
        egui::FontId::monospace(11.5)
    } else {
        font_medium(11.6)
    };
    let galley_w = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text).size().x);
    let has_dot = tone != SidebarBtnTone::Neutral;
    let pad_x = if monospace { 9.0 } else { 10.0 };
    let total_w = (galley_w + pad_x * 2.0 + if has_dot { 10.0 } else { 0.0 }).ceil().max(34.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, stroke_col, text_col, dot_col) = match tone {
            SidebarBtnTone::Neutral => (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.hover
                } else {
                    palette.control
                },
                if hovered || active_press { palette.strong_border } else { palette.border },
                if hovered || active_press { palette.text } else { palette.secondary },
                None,
            ),
            SidebarBtnTone::ActiveAccent => (
                if hovered {
                    Color32::from_rgb(36, 64, 102)
                } else {
                    palette.active
                },
                palette.strong_border,
                palette.accent_on_container,
                Some(palette.accent),
            ),
            SidebarBtnTone::ActiveOk => (
                if hovered { Color32::from_rgb(20, 52, 42) } else { Color32::from_rgb(16, 40, 32) },
                Color32::from_rgb(44, 122, 92),
                STATUS_OK,
                Some(STATUS_OK),
            ),
            SidebarBtnTone::ActiveWarn => (
                if hovered { Color32::from_rgb(52, 40, 20) } else { Color32::from_rgb(38, 30, 16) },
                Color32::from_rgb(118, 86, 30),
                STATUS_WARN,
                Some(STATUS_WARN),
            ),
        };
        let radius = f32::from(R_CONTROL);
        let rounding = CornerRadius::same(R_CONTROL);
        let painter = ui.painter();
        painter.rect(
            rect,
            rounding,
            fill,
            if tone == SidebarBtnTone::Neutral && !hovered && !palette.glass {
                Stroke::new(1.0_f32, palette.border)
            } else {
                Stroke::new(1.0_f32, stroke_col)
            },
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, radius);
            if hovered || tone != SidebarBtnTone::Neutral {
                painter.add(glass_surface(ui, rect, radius));
            }
        }
        if let Some(dot) = dot_col {
            let galley = painter.layout_no_wrap(label.to_owned(), font, text_col);
            let content_w = 10.0 + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            painter.circle_filled(Pos2::new(start_x + 3.0, rect.center().y), 2.8, dot);
            painter.galley(
                Pos2::new(start_x + 10.0, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Full-width sidebar action button with guaranteed horizontally & vertically centered text,
/// subtle glass specular bevel in Liquid Glass, and crisp hover/active states.
#[allow(dead_code)]
pub fn sidebar_action_button(ui: &mut Ui, label: &str, tone: SidebarBtnTone, height: f32) -> Response {
    let palette = ui_palette(ui);
    let w = ui.available_width().max(40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, stroke_col, text_col, dot_col) = match tone {
            SidebarBtnTone::Neutral => (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.hover
                } else {
                    palette.control
                },
                if hovered || active_press { palette.strong_border } else { palette.border },
                if hovered || active_press { palette.text } else { palette.secondary },
                None,
            ),
            SidebarBtnTone::ActiveAccent => (
                palette.active,
                palette.strong_border,
                palette.accent_on_container,
                Some(palette.accent),
            ),
            SidebarBtnTone::ActiveOk => (
                if hovered { Color32::from_rgb(20, 50, 40) } else { Color32::from_rgb(16, 40, 32) },
                Color32::from_rgb(42, 118, 90),
                STATUS_OK,
                Some(STATUS_OK),
            ),
            SidebarBtnTone::ActiveWarn => (
                if hovered { Color32::from_rgb(48, 37, 19) } else { Color32::from_rgb(38, 30, 16) },
                Color32::from_rgb(112, 82, 28),
                STATUS_WARN,
                Some(STATUS_WARN),
            ),
        };
        let radius = f32::from(R_CONTROL);
        let rounding = CornerRadius::same(R_CONTROL);
        let painter = ui.painter();
        painter.rect(
            rect,
            rounding,
            fill,
            if tone == SidebarBtnTone::Neutral && !hovered && !palette.glass {
                Stroke::NONE
            } else {
                Stroke::new(1.0_f32, stroke_col)
            },
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, radius);
            if hovered || tone != SidebarBtnTone::Neutral {
                painter.add(glass_surface(ui, rect, radius));
            }
        }
        let font = font_medium(11.8);
        let clip = rect.shrink2(Vec2::new(8.0, 2.0));
        let clipped = painter.with_clip_rect(clip);
        if let Some(dot) = dot_col {
            let galley = clipped.layout_no_wrap(label.to_owned(), font.clone(), text_col);
            let total_w = 11.0 + galley.size().x;
            let start_x = (rect.center().x - total_w * 0.5).max(clip.left());
            clipped.circle_filled(Pos2::new(start_x + 3.0, rect.center().y), 3.0, dot);
            clipped.galley(
                Pos2::new(start_x + 11.0, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            clipped.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Unified Segmented Control with strict concentric corners (outer 8px, 2px pad, inner 6px)
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(&str, T)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 24.0, 0.0, 12.0, 2, (R_CONTAINER, R_CONTAINER), (R_CONTROL, R_CONTROL), Vec2::new(10.0, 4.0)) {
        *current = options[next].1;
        return true;
    }
    false
}

/// Compact Segmented Control sized to align cleanly with compact rows (outer 7px, 2px pad, inner 5px)
#[allow(dead_code)]
pub fn compact_segmented<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(&str, T)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 18.0, 26.0, 11.0, 2, (R_NAV, R_NAV), (5, 5), Vec2::new(6.0, 1.0)) {
        *current = options[next].1;
        return true;
    }
    false
}

pub fn segmented_str(ui: &mut Ui, current: &mut String, options: &[(&str, &str)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 24.0, 0.0, 12.0, 2, (R_CONTAINER, R_CONTAINER), (R_CONTROL, R_CONTROL), Vec2::new(10.0, 4.0)) {
        *current = options[next].1.to_owned();
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn segment_choice_sized<T>(
    ui: &mut Ui,
    current: Option<usize>,
    options: &[(&str, T)],
    btn_h: f32,
    min_btn_w: f32,
    font_size: f32,
    frame_pad: i8,
    outer_r: (u8, u8),
    inner_r: (u8, u8),
    btn_pad: Vec2,
) -> Option<usize> {
    let palette = ui_palette(ui);
    let mut choice = None;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(palette.radius(outer_r.0, outer_r.1))
        .inner_margin(Margin::same(frame_pad))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = btn_pad;
            ui.horizontal(|ui| {
                let lens_id = ui.next_auto_id().with("selection");
                let use_gl_lens = palette.glass && crate::ui_lens_gl::is_available();
                let layer = ui.painter().add(egui::Shape::Noop);
                let mut selected_rect = None;
                let mut option_rects: Vec<(usize, Rect)> = Vec::with_capacity(options.len());
                let mut any_pressed = false;
                for i in 0..options.len() {
                    let idx = if rtl { options.len() - 1 - i } else { i };
                    let selected = current == Some(idx);
                    let text = if selected {
                        text_medium(options[idx].0, font_size, palette.accent_on_container)
                    } else {
                        RichText::new(options[idx].0).size(font_size).color(palette.secondary)
                    };
                    let response = ui.add(egui::Button::new(text)
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(palette.radius(inner_r.0, inner_r.1)).min_size(Vec2::new(min_btn_w, btn_h)));
                    if selected { selected_rect = Some(response.rect); }
                    if response.is_pointer_button_down_on() { any_pressed = true; }
                    if response.clicked() && !selected { choice = Some(idx); }
                    option_rects.push((idx, response.rect));
                }
                // Anchor local spring X to the leftmost option rect (not `ui.max_rect().left()`)
                // so RTL segmented controls never jump or stretch when the OS window resizes.
                let origin = option_rects
                    .iter()
                    .map(|(_, r)| r.left())
                    .fold(f32::INFINITY, f32::min);
                let origin = if origin.is_finite() { origin } else { ui.max_rect().left() };
                if !palette.glass {
                    // Smooth Material 3 spring-gliding tonal pill in Google UI!
                    if let Some(mut rect) = selected_rect {
                        let target_l = rect.left() - origin;
                        let target_r = rect.right() - origin;
                        let (anim_l, _) = step_spring(ui.ctx(), lens_id.with("m3l"), target_l, 340.0, 28.0);
                        let (anim_r, _) = step_spring(ui.ctx(), lens_id.with("m3r"), target_r, 340.0, 28.0);
                        rect.min.x = origin + anim_l;
                        rect.max.x = origin + anim_r;
                        ui.painter().set(
                            layer,
                            egui::Shape::rect_filled(rect, CornerRadius::same(inner_r.0), palette.active),
                        );
                    }
                }
                if palette.glass {
                    // Support iOS 26 drag-to-scrub across segmented options (hold & slide the magnifying droplet!).
                    let scrub_id = lens_id.with("scrub");
                    let was_scrubbing: bool = ui.ctx().data(|d| d.get_temp(scrub_id)).unwrap_or(false);
                    let primary_down = ui.input(|i| i.pointer.primary_down());
                    let pointer_pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
                    let scrubbing = (was_scrubbing && primary_down) || (any_pressed && primary_down);
                    ui.ctx().data_mut(|d| d.insert_temp(scrub_id, scrubbing));

                    let mut target_rect = selected_rect;
                    if (scrubbing || was_scrubbing) && !option_rects.is_empty() {
                        if let Some(pt) = pointer_pos {
                            // Find the segment closest horizontally to the cursor.
                            let &(hover_idx, hover_rect) = option_rects
                                .iter()
                                .min_by(|(_, a), (_, b)| {
                                    let da = (pt.x - a.center().x).abs();
                                    let db = (pt.x - b.center().x).abs();
                                    da.total_cmp(&db)
                                })
                                .unwrap();
                            if scrubbing {
                                let track_min = option_rects.iter().map(|(_, r)| r.left()).fold(f32::INFINITY, f32::min);
                                let track_max = option_rects.iter().map(|(_, r)| r.right()).fold(f32::NEG_INFINITY, f32::max);
                                let w = hover_rect.width();
                                let clamped_cx = pt.x.clamp(track_min + w * 0.5, (track_max - w * 0.5).max(track_min + w * 0.5));
                                target_rect = Some(Rect::from_center_size(
                                    Pos2::new(clamped_cx, hover_rect.center().y),
                                    hover_rect.size(),
                                ));
                                if current != Some(hover_idx) {
                                    choice = Some(hover_idx);
                                }
                            } else if was_scrubbing && !primary_down && current != Some(hover_idx) {
                                choice = Some(hover_idx);
                            }
                        }
                    }

                    if let Some(mut rect) = target_rect {
                        // Spring physics in local X coordinates so moving the OS window never stretches the lens!
                        let target_l = rect.left() - origin;
                        let target_r = rect.right() - origin;
                        let (stiff, damp) = if scrubbing { (620.0, 36.0) } else { (290.0, 22.5) };
                        let (anim_l, vel_l) = step_spring(ui.ctx(), lens_id.with("sl"), target_l, stiff, damp);
                        let (anim_r, vel_r) = step_spring(ui.ctx(), lens_id.with("sr"), target_r, stiff, damp);
                        rect.min.x = origin + anim_l;
                        rect.max.x = origin + anim_r;

                        let disp = (anim_l - target_l).abs().max((anim_r - target_r).abs());
                        let speed = (vel_l.abs().max(vel_r.abs()) / 260.0).clamp(0.0, 1.0);
                        let moving = speed > 0.03 || disp > 1.2;
                        let lift_target = if scrubbing {
                            1.0
                        } else if any_pressed {
                            0.90
                        } else if moving {
                            (speed.max((disp / 14.0).clamp(0.0, 1.0))).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let (lift, _) = step_spring_unit(ui.ctx(), lens_id.with("lift"), lift_target, 420.0, 30.0);
                        let lift = lift.clamp(0.0, 1.0);

                        // Elastic liquid squash-and-stretch + bubble pop-up strictly while moving/dragging!
                        let stretch_x = (speed * 5.0).min(5.5) + lift * 2.4;
                        let expand_y = lift * 3.0 - speed * 0.9;
                        rect = rect.expand2(egui::vec2(stretch_x, expand_y));

                        // At rest (`lift == 0`): calm, razor-sharp frosted pill behind text (0% warp!).
                        // While moving/dragging (`lift > 0`): resting pill melts away and the real-time
                        // OpenGL Liquid Glass magnifying droplet glides over the letters!
                        let radius = f32::from(inner_r.1) + lift * 2.2;
                        let rest_alpha = if use_gl_lens { (1.0 - lift * 0.95).clamp(0.0, 1.0) } else { 1.0 };
                        if rest_alpha > 0.02 {
                            let c = palette.active;
                            let fill_col = Color32::from_rgba_premultiplied(
                                (f32::from(c.r()) * rest_alpha).round() as u8,
                                (f32::from(c.g()) * rest_alpha).round() as u8,
                                (f32::from(c.b()) * rest_alpha).round() as u8,
                                (f32::from(c.a()) * rest_alpha).round() as u8,
                            );
                            let fill = egui::Shape::rect_filled(rect, inner_r.1, fill_col);
                            if rest_alpha > 0.65 {
                                ui.painter().set(layer, egui::Shape::Vec(vec![fill, glass_surface(ui, rect, f32::from(inner_r.1))]));
                            } else {
                                ui.painter().set(layer, fill);
                            }
                        }
                        if use_gl_lens && lift > 0.015 {
                            crate::ui_lens_gl::paint_lens(
                                ui,
                                crate::ui_lens_gl::GlassLensParams::pill(rect, radius, lift, pointer_pos),
                            );
                        }
                    }
                }
            });
        });
    choice
}

/// Minimalist thin 4px track slider with solid 12px knob + monospace value readout
pub fn clean_slider(
    ui: &mut Ui,
    val: &mut i32,
    range: RangeInclusive<i32>,
    suffix: &str,
    track_width: f32,
) -> bool {
    let palette = ui_palette(ui);
    let mut changed = false;
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1) as f32;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;

    let draw_track = |ui: &mut Ui, val: &mut i32, changed: &mut bool| {
        let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(track_width, 22.0), Sense::click_and_drag());
        let pad = 7.0;
        let x0 = rect.left() + pad;
        let x1 = rect.right() - pad;
        let usable = (x1 - x0).max(1.0);

        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - x0) / usable).clamp(0.0, 1.0);
                let new_val = (min as f32 + t * span).round() as i32;
                let clamped = new_val.clamp(min, max);
                if clamped != *val {
                    *val = clamped;
                    *changed = true;
                    resp.mark_changed();
                }
            }
        }

        if ui.is_rect_visible(rect) {
            let cy = rect.center().y;
            let t = ((*val - min) as f32 / span).clamp(0.0, 1.0);
            let kx = x0 + t * usable;

            let track_h: f32 = if palette.glass { 4.0 } else { 6.0 };
            let track_r = (track_h * 0.5_f32).round() as u8;
            if palette.glass {
                let track_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(x1, cy + track_h * 0.5));
                ui.painter().rect_filled(track_rect, CornerRadius::same(track_r), palette.hover);
                let fill_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(kx, cy + track_h * 0.5));
                ui.painter().rect_filled(fill_rect, CornerRadius::same(track_r), palette.accent);
            } else {
                // Material 3 Expressive segmented track with clean 5px cutout notch around the vertical handle
                let notch = 5.5_f32;
                let left_end = (kx - notch).max(x0);
                let right_start = (kx + notch).min(x1);
                if left_end > x0 + 1.0 {
                    let fill_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(left_end, cy + track_h * 0.5));
                    ui.painter().rect_filled(fill_rect, CornerRadius::same(track_r), palette.accent);
                }
                if x1 > right_start + 1.0 {
                    let rem_rect = Rect::from_min_max(Pos2::new(right_start, cy - track_h * 0.5), Pos2::new(x1, cy + track_h * 0.5));
                    ui.painter().rect_filled(rem_rect, CornerRadius::same(track_r), Color32::from_rgb(42, 49, 63));
                }
            }

            let active = resp.hovered() || resp.dragged();
            let kr = if palette.glass { 7.0 } else if active { 7.5 } else { 6.5 };
            if palette.glass {
                // Activate magnifying crystal droplet strictly while pressing/dragging (calm crisp pearl at rest!).
                let drag_target = if resp.dragged() || resp.is_pointer_button_down_on() {
                    1.0
                } else {
                    0.0
                };
                let (lift, _) = step_spring_unit(ui.ctx(), resp.id.with("lift"), drag_target, 460.0, 30.0);
                let lift = lift.clamp(0.0, 1.0);
                glass_drop_optical(
                    ui,
                    Rect::from_center_size(
                        Pos2::new(kx, cy),
                        egui::vec2(kr * 2.7 + lift * 8.5, kr * 2.0 + lift * 5.0),
                    ),
                    palette.accent,
                    lift,
                );
            } else {
                // Material 3 Expressive vertical rounded handle with calm hover halo
                let handle_w = if resp.dragged() { 3.5 } else { 4.5 };
                let handle_h = if active { 18.0 } else { 15.0 };
                let handle = Rect::from_center_size(Pos2::new(kx, cy), Vec2::new(handle_w, handle_h));
                // Clean 3px gap notch around handle like Google Material 3 Expressive sliders
                ui.painter().rect_filled(handle.expand2(Vec2::new(2.5, 0.0)), CornerRadius::same(3), palette.card);
                if active {
                    ui.painter().rect_filled(
                        handle.expand2(Vec2::new(3.5, 2.0)),
                        CornerRadius::same(5),
                        Color32::from_rgba_unmultiplied(168, 199, 250, 34),
                    );
                }
                ui.painter().rect_filled(handle, CornerRadius::same(2), palette.accent_on_container);
            }
        }
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if rtl {
            let dv = egui::DragValue::new(val).range(range).suffix(suffix).speed(0.5);
            if ui.add_sized([58.0, 24.0], dv).changed() {
                changed = true;
            }
            draw_track(ui, val, &mut changed);
        } else {
            draw_track(ui, val, &mut changed);
            let dv = egui::DragValue::new(val).range(range).suffix(suffix).speed(0.5);
            if ui.add_sized([58.0, 24.0], dv).changed() {
                changed = true;
            }
        }
    });
    changed
}

/// Primary filled action button (crisp 6px desktop geometry, Linear / Vercel / macOS style)
pub fn primary_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.5, palette.accent_text))
        .fill(palette.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass && response.hovered() {
        ui.painter().add(glass_surface(ui, response.rect, f32::from(r)));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Calm tonal secondary action button (6px concentric desktop radius)
pub fn secondary_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.0, palette.text))
        .fill(palette.control)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass {
        crate::glass_scene::control(ui, response.rect, f32::from(r));
        if response.hovered() {
            ui.painter().add(glass_surface(ui, response.rect, f32::from(r)));
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Understated dark crimson danger/stop action button (6px desktop radius)
pub fn danger_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.5, DANGER_TEXT))
        .fill(DANGER_BG)
        .stroke(Stroke::new(1.0_f32, DANGER_BORDER))
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass { crate::glass_scene::control(ui, response.rect, f32::from(r)); }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact filter chip (6px crisp desktop geometry for creator filters & map authors)
pub fn filter_chip(ui: &mut Ui, selected: bool, text: &str) -> Response {
    let palette = ui_palette(ui);
    let label = if selected {
        text_medium(text, 11.5, palette.accent_on_container)
    } else {
        RichText::new(text).size(11.5).color(palette.secondary)
    };
    let btn = egui::Button::new(label)
        .fill(if selected { palette.active } else { palette.control })
        .stroke(if selected {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, palette.border)
        })
        .corner_radius(CornerRadius::same(R_CONTROL))
        .min_size(Vec2::new(0.0, 24.0));
    let response = ui.add(btn);
    if palette.glass { crate::glass_scene::control(ui, response.rect, f32::from(R_CONTROL)); }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Unified sidebar navigation list with optional uppercase section headers and:
/// - In Liquid Glass: spring-sliding iOS 26 magnifying glass droplet strictly during clicks/motion/scrubbing,
///   settling into a calm smoked-crystal stadium pill at rest.
/// - In Google UI: spring-sliding Material 3 Expressive tonal stadium pill (`#1C3454`) with filled two-tone icons.
pub fn sidebar_nav_grouped<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: T,
    items: &[(Option<&str>, T, bool, &str, NavIcon)],
) -> Option<T> {
    let palette = ui_palette(ui);
    let use_gl_lens = palette.glass && crate::ui_lens_gl::is_available();

    let group_id = Id::new(if palette.glass { "sidebar_nav_glass_lens" } else { "sidebar_nav_m3_pill" });
    let rest_layer = ui.painter().add(egui::Shape::Noop);
    let origin_y = ui.cursor().top();
    let mut clicked = None;
    let mut active_rect = None;
    let mut item_rects: Vec<(T, Rect)> = Vec::with_capacity(items.len());
    let mut any_pressed = false;

    for (idx, &(section_header, id, live_dot, label, icon)) in items.iter().enumerate() {
        if let Some(header) = section_header {
            if idx > 0 {
                ui.add_space(10.0);
            }
            let (hrect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 17.0), Sense::hover());
            if ui.is_rect_visible(hrect) {
                ui.painter().text(
                    Pos2::new(hrect.left() + 12.0, hrect.center().y),
                    egui::Align2::LEFT_CENTER,
                    header,
                    font_semibold(10.0),
                    palette.muted,
                );
            }
            ui.add_space(2.0);
        }
        let active = current == id;
        let size = Vec2::new(ui.available_width(), 31.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label));
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered() && !active, 0.14);
            if hover > 0.01 {
                let hover_target = if palette.glass {
                    Color32::from_rgba_unmultiplied(186, 206, 232, 18)
                } else {
                    palette.hover
                };
                let fill = lerp_color(Color32::TRANSPARENT, hover_target, hover);
                painter.rect_filled(rect, CornerRadius::same(R_NAV), fill);
            }
            let icon_col = if active {
                palette.accent
            } else if resp.hovered() {
                palette.text
            } else {
                palette.muted
            };
            let icon_origin = Pos2::new(rect.left() + 18.0, rect.center().y);
            draw_nav_icon_scaled(painter, icon_origin, icon, icon_col, active, 0.96);

            let text_col = if active {
                palette.accent_on_container
            } else if resp.hovered() {
                palette.text
            } else {
                palette.secondary
            };
            let text_font = if active {
                font_medium(12.8)
            } else {
                egui::FontId::proportional(12.7)
            };
            let right_reserve = if live_dot { 22.0 } else { 10.0 };
            let text_rect = Rect::from_min_max(
                Pos2::new(rect.left() + 35.0, rect.top()),
                Pos2::new((rect.right() - right_reserve).max(rect.left() + 38.0), rect.bottom()),
            );
            painter.with_clip_rect(text_rect).text(
                Pos2::new(rect.left() + 35.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                text_font,
                text_col,
            );
            if live_dot {
                let dot_pos = Pos2::new(rect.right() - 12.0, rect.center().y);
                painter.circle_filled(dot_pos, 5.0, Color32::from_rgba_unmultiplied(STATUS_OK.r(), STATUS_OK.g(), STATUS_OK.b(), 36));
                painter.circle_filled(dot_pos, 2.7, STATUS_OK);
            }
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if active {
            active_rect = Some(rect);
        }
        if resp.is_pointer_button_down_on() {
            any_pressed = true;
        }
        if resp.clicked() && !active {
            clicked = Some(id);
        }
        item_rects.push((id, rect));
    }

    if !use_gl_lens {
        // Material 3 Expressive (or software glass fallback): smooth spring-gliding tonal stadium pill
        if let Some(mut rect) = active_rect {
            let target_y = rect.top() - origin_y;
            let (anim_y, _) = step_spring(ui.ctx(), group_id.with("sy"), target_y, 340.0, 28.0);
            let h = rect.height();
            rect.min.y = origin_y + anim_y;
            rect.max.y = rect.min.y + h;
            let fill = if palette.glass {
                Color32::from_rgba_premultiplied(36, 64, 102, 204)
            } else {
                palette.active
            };
            let shape = egui::Shape::rect_filled(rect, CornerRadius::same(R_NAV), fill);
            if palette.glass {
                ui.painter().set(rest_layer, egui::Shape::Vec(vec![shape, glass_surface(ui, rect, f32::from(R_NAV))]));
            } else {
                ui.painter().set(rest_layer, shape);
            }
        }
        return clicked;
    }

    // Hold & drag vertically across sidebar items to scrub with the magnifying glass pill!
    let scrub_id = group_id.with("scrub");
    let was_scrubbing: bool = ui.ctx().data(|d| d.get_temp(scrub_id)).unwrap_or(false);
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let pointer_pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let scrubbing = (was_scrubbing && primary_down) || (any_pressed && primary_down);
    ui.ctx().data_mut(|d| d.insert_temp(scrub_id, scrubbing));

    let mut target_rect = active_rect;
    if (scrubbing || was_scrubbing) && !item_rects.is_empty() {
        if let Some(pt) = pointer_pos {
            let &(hover_id, hover_rect) = item_rects
                .iter()
                .min_by(|(_, a), (_, b)| {
                    (pt.y - a.center().y).abs().total_cmp(&(pt.y - b.center().y).abs())
                })
                .unwrap();
            if scrubbing {
                let min_y = item_rects.iter().map(|(_, r)| r.top()).fold(f32::INFINITY, f32::min);
                let max_y = item_rects.iter().map(|(_, r)| r.bottom()).fold(f32::NEG_INFINITY, f32::max);
                let h = hover_rect.height();
                let cy = pt.y.clamp(min_y + h * 0.5, (max_y - h * 0.5).max(min_y + h * 0.5));
                target_rect = Some(Rect::from_center_size(
                    Pos2::new(hover_rect.center().x, cy),
                    hover_rect.size(),
                ));
                if hover_id != current {
                    clicked = Some(hover_id);
                }
            } else if was_scrubbing && !primary_down && hover_id != current {
                clicked = Some(hover_id);
            }
        }
    }

    if let Some(mut rect) = target_rect {
        let target_y = rect.top() - origin_y;
        let (stiff, damp) = if scrubbing { (620.0, 36.0) } else { (280.0, 22.0) };
        let (anim_y, vel_y) = step_spring(ui.ctx(), group_id.with("sy"), target_y, stiff, damp);
        let h = rect.height();
        rect.min.y = origin_y + anim_y;
        rect.max.y = rect.min.y + h;

        let disp = (anim_y - target_y).abs();
        let speed = (vel_y.abs() / 360.0).clamp(0.0, 1.0);
        let moving = speed > 0.03 || disp > 1.2;
        let lift_target = if scrubbing {
            1.0
        } else if any_pressed {
            0.88
        } else if moving {
            (speed.max((disp / 18.0).clamp(0.0, 1.0))).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (lift, _) = step_spring_unit(ui.ctx(), group_id.with("lift"), lift_target, 420.0, 30.0);
        let lift = lift.clamp(0.0, 1.0);

        let stretch_y = (speed * 5.5).min(6.0) + lift * 2.8;
        let expand_x = lift * 3.5 - speed * 1.2;
        rect = rect.expand2(egui::vec2(expand_x, stretch_y));

        // At rest (`lift == 0`): calm smoked-crystal stadium pill behind active tab (0% text warp!).
        // While moving/dragging (`lift > 0`): melts into the live GLSL magnifying droplet over the tabs!
        let rest_alpha = (1.0 - lift * 0.95).clamp(0.0, 1.0);
        if rest_alpha > 0.02 {
            let fill_col = Color32::from_rgba_unmultiplied(44, 78, 126, (206.0 * rest_alpha).round() as u8);
            let fill = egui::Shape::rect_filled(rect, CornerRadius::same(R_NAV), fill_col);
            if rest_alpha > 0.65 {
                ui.painter().set(rest_layer, egui::Shape::Vec(vec![fill, glass_surface(ui, rect, f32::from(R_NAV))]));
            } else {
                ui.painter().set(rest_layer, fill);
            }
        }
        if lift > 0.015 {
            crate::ui_lens_gl::paint_lens(
                ui,
                crate::ui_lens_gl::GlassLensParams::pill(rect, f32::from(R_NAV) + lift * 4.0, lift, pointer_pos),
            );
        }
    }

    clicked
}

/// Standalone sidebar navigation item (kept for custom/test callers).
#[allow(dead_code)]
pub fn sidebar_nav_item(ui: &mut Ui, active: bool, live_dot: bool, label: &str, icon: NavIcon) -> Response {
    let palette = ui_palette(ui);
    let size = Vec2::new(ui.available_width(), 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered() && !active, 0.14);
        let fill = if active {
            if palette.glass {
                Color32::from_rgba_premultiplied(36, 64, 102, 204)
            } else {
                palette.active
            }
        } else if hover > 0.01 {
            lerp_color(Color32::TRANSPARENT, palette.hover, hover)
        } else {
            Color32::TRANSPARENT
        };
        if fill.a() > 0 {
            painter.rect_filled(rect, CornerRadius::same(R_NAV), fill);
        }
        if palette.glass && active {
            painter.add(glass_surface(ui, rect, f32::from(R_NAV)));
        }

        let icon_col = if active {
            palette.accent
        } else if resp.hovered() {
            palette.text
        } else {
            palette.muted
        };
        let icon_origin = Pos2::new(rect.left() + 18.0, rect.center().y);
        draw_nav_icon_scaled(painter, icon_origin, icon, icon_col, active, 0.96);

        let text_col = if active {
            palette.accent_on_container
        } else if resp.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        let text_font = if active {
            font_medium(12.5)
        } else {
            egui::FontId::proportional(12.4)
        };
        let right_reserve = if live_dot { 22.0 } else { 10.0 };
        let text_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 35.0, rect.top()),
            Pos2::new((rect.right() - right_reserve).max(rect.left() + 38.0), rect.bottom()),
        );
        painter.with_clip_rect(text_rect).text(
            Pos2::new(rect.left() + 35.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            text_font,
            text_col,
        );

        if live_dot {
            let dot_pos = Pos2::new(rect.right() - 12.0, rect.center().y);
            painter.circle_filled(dot_pos, 5.0, Color32::from_rgba_unmultiplied(STATUS_OK.r(), STATUS_OK.g(), STATUS_OK.b(), 36));
            painter.circle_filled(dot_pos, 2.7, STATUS_OK);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
pub enum NavIcon {
    Activity, Timer, Shield, Map, People, Flame, Network, Settings,
}

/// Custom brand emblem for DBD Overlay Suite: a tonal squircle enclosing a stylized DBD perk
/// diamond with dual overlay-layer glint lines (pure crisp vector geometry, DPI-independent).
pub fn draw_brand_emblem(p: &egui::Painter, center: Pos2, size: f32, palette: UiPalette) {
    let half = size * 0.5;
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let bg = if palette.glass {
        Color32::from_rgba_unmultiplied(154, 198, 255, 36)
    } else {
        palette.active
    };
    let border = Color32::from_rgba_unmultiplied(palette.accent.r(), palette.accent.g(), palette.accent.b(), 64);
    p.rect(
        rect,
        CornerRadius::same((size * 0.30).round() as u8),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    // Stylized DBD perk diamond rotated 45 deg
    let d = half * 0.62;
    let diamond = vec![
        Pos2::new(center.x, center.y - d),
        Pos2::new(center.x + d, center.y),
        Pos2::new(center.x, center.y + d),
        Pos2::new(center.x - d, center.y),
    ];
    let fill = Color32::from_rgba_unmultiplied(palette.accent.r(), palette.accent.g(), palette.accent.b(), 54);
    p.add(egui::Shape::convex_polygon(diamond, fill, Stroke::new(1.45_f32, palette.accent)));
    // Subtle inner crystalline dot + offset twin facet (represents live HUD overlay)
    let inner = d * 0.36;
    let core = vec![
        Pos2::new(center.x, center.y - inner),
        Pos2::new(center.x + inner, center.y),
        Pos2::new(center.x, center.y + inner),
        Pos2::new(center.x - inner, center.y),
    ];
    p.add(egui::Shape::convex_polygon(core, palette.accent_on_container, Stroke::NONE));
}

/// Bespoke two-tone custom vector icons crafted specifically for DBD Overlay Suite.
/// Active icons fill with a soft duotone interior and thicker stroke (Material 3 / SF Symbols feel).
pub fn draw_nav_icon_scaled(
    p: &egui::Painter,
    origin: Pos2,
    icon: NavIcon,
    color: Color32,
    active: bool,
    scale: f32,
) {
    let pt = |x: f32, y: f32| origin + egui::vec2(x, y) * scale;
    let sw = if active { 1.55 } else { 1.35 } * scale.clamp(0.85, 1.5);
    let stroke = Stroke::new(sw, color);
    let soft_fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if active { 62 } else { 22 });
    let mid_fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if active { 110 } else { 42 });
    let poly = |pts: &[(f32, f32)], fill: Color32, st: Stroke| {
        p.add(egui::Shape::convex_polygon(pts.iter().map(|&(x, y)| pt(x, y)).collect(), fill, st));
    };
    let line = |a: &[(f32, f32)], st: Stroke| {
        p.add(egui::Shape::line(a.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };

    match icon {
        // Auto Bloodweb: iconic central DBD diamond node wired to 3 glowing satellite nodes
        NavIcon::Network => {
            let spoke = Stroke::new(sw * 0.9, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 185));
            line(&[(0.0, -2.5), (0.0, -4.4)], spoke);
            line(&[(-2.2, 1.3), (-4.0, 2.7)], spoke);
            line(&[(2.2, 1.3), (4.0, 2.7)], spoke);
            // Central perk-diamond hub
            poly(&[(0.0, -2.8), (2.8, 0.0), (0.0, 2.8), (-2.8, 0.0)], mid_fill, stroke);
            // 3 Bloodweb peripheral orbs
            for (cx, cy, r) in [(0.0, -5.8, 1.65), (-5.2, 3.8, 1.65), (5.2, 3.8, 1.65)] {
                p.circle(pt(cx, cy), r * scale, if active { color } else { soft_fill }, stroke);
            }
        }

        // 1v1 Timer: custom stopwatch with duotone dial face, crown pushers & live sweep hand
        NavIcon::Timer => {
            p.circle(pt(0.0, 1.1), 5.6 * scale, soft_fill, stroke);
            // Top crown stem & bar
            line(&[(-2.2, -6.5), (2.2, -6.5)], Stroke::new(sw * 1.05, color));
            line(&[(0.0, -6.3), (0.0, -4.6)], Stroke::new(sw * 0.95, color));
            // Diagonal side reset button
            line(&[(4.2, -4.2), (5.5, -2.9)], Stroke::new(sw * 0.95, color));
            // Clock hands + center jewel
            line(&[(0.0, -2.0), (0.0, 1.1), (2.6, 2.1)], Stroke::new(sw, color));
            p.circle_filled(pt(0.0, 1.1), 1.1 * scale, color);
        }

        // Map & Callouts: 3-panel trifold tactical map with highlighted center tile & callout pin
        NavIcon::Map => {
            // Left panel
            poly(&[(-6.6, -4.2), (-2.1, -5.9), (-2.1, 4.1), (-6.6, 5.8)], soft_fill, stroke);
            // Center panel (stronger duotone fill to emphasize folded depth)
            poly(&[(-2.1, -5.9), (2.2, -4.1), (2.2, 5.9), (-2.1, 4.1)], mid_fill, stroke);
            // Right panel
            poly(&[(2.2, -4.1), (6.6, -5.8), (6.6, 4.2), (2.2, 5.9)], soft_fill, stroke);
            // Callout locator dot inside center tile
            p.circle_filled(pt(0.05, -0.3), if active { 1.45 } else { 1.15 } * scale, color);
        }

        // Decisive Strike: iconic DBD perk diamond frame with diagonal glass shard slash
        NavIcon::Shield => {
            poly(&[(0.0, -6.8), (6.4, 0.0), (0.0, 6.8), (-6.4, 0.0)], soft_fill, stroke);
            // Diagonal glass shard crystal inside the perk diamond
            poly(
                &[(-2.6, 2.8), (-0.4, -2.9), (2.7, -2.8), (0.5, 2.9)],
                if active { color } else { mid_fill },
                if active { Stroke::NONE } else { Stroke::new(sw * 0.8, color) },
            );
        }

        // Teammate Perks: survivor silhouette paired with a floating mini perk diamond badge
        NavIcon::People => {
            // Primary survivor head & rounded shoulders
            p.circle(pt(-1.9, -2.7), 2.35 * scale, if active { mid_fill } else { soft_fill }, stroke);
            // Convex trapezoid torso with soft curved top
            poly(
                &[(-6.2, 5.6), (-5.2, 2.2), (-3.5, 1.3), (-0.3, 1.3), (1.4, 2.2), (2.4, 5.6)],
                soft_fill,
                stroke,
            );
            // Floating teammate perk diamond badge on right
            poly(
                &[(4.5, -4.8), (7.1, -2.2), (4.5, 0.4), (1.9, -2.2)],
                if active { color } else { mid_fill },
                Stroke::new(sw * 0.85, color),
            );
        }

        // Streak & Crosshair: crisp multi-layer streak diamond/flame + precision crosshair ring
        NavIcon::Flame => {
            // Outer organic teardrop flame built from convex lower body + upper peak
            p.circle(pt(0.0, 1.9), 4.4 * scale, soft_fill, Stroke::NONE);
            poly(&[(0.0, -6.7), (4.3, 1.6), (2.6, 5.3), (-2.6, 5.3), (-4.3, 1.6)], soft_fill, Stroke::NONE);
            // Crisp flame contour (non-overlapping smooth polyline)
            line(
                &[
                    (0.0, -6.7), (2.4, -3.2), (4.5, 0.7), (4.1, 3.8),
                    (1.8, 6.0), (-1.8, 6.0), (-4.1, 3.8), (-4.5, 0.7),
                    (-2.4, -3.2), (0.0, -6.7),
                ],
                stroke,
            );
            // Bright inner core ember
            poly(
                &[(0.0, -1.7), (2.1, 2.2), (0.0, 4.4), (-2.1, 2.2)],
                if active { color } else { mid_fill },
                Stroke::NONE,
            );
        }

        // Pablo (Chase & Hex): rounded radar pill backdrop + energetic chase EKG spike + peak dot
        NavIcon::Activity => {
            let badge = Rect::from_center_size(origin, Vec2::splat(13.0 * scale));
            p.rect_filled(badge, CornerRadius::same((4.2 * scale).round() as u8), soft_fill);
            line(
                &[(-6.6, 0.4), (-3.6, 0.4), (-1.7, -4.8), (1.2, 4.6), (3.1, 0.4), (6.6, 0.4)],
                Stroke::new(sw * 1.05, color),
            );
            if active {
                p.circle_filled(pt(-1.7, -4.8), 1.35 * scale, color);
            }
        }

        // Settings & Binds: clean Material 3 two-track tune sliders with bold circular knobs
        NavIcon::Settings => {
            for (y, kx) in [(-3.0_f32, -2.2_f32), (3.0_f32, 2.2_f32)] {
                let r = 2.25 * scale;
                line(&[(-6.4, y), (kx - 2.35, y)], stroke);
                line(&[(kx + 2.35, y), (6.4, y)], stroke);
                p.circle(pt(kx, y), r, if active { color } else { soft_fill }, stroke);
            }
        }
    }
}

/// Draw a small circular status dot via Painter (no Unicode bullet font inconsistencies)
pub fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        4.6,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 42),
    );
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

#[allow(dead_code)]
pub fn widget_id(salt: &str) -> Id {
    Id::new(salt)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |u: u8, v: u8| -> u8 { (u as f32 + (v as f32 - u as f32) * t).round() as u8 };
    // Color32 channels are already premultiplied. Multiplying by alpha again
    // causes translucent hover and selection colors to dim during transitions.
    Color32::from_rgba_premultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}


/// Crisp desktop search input (6px radius matching buttons & dropdowns) with inline magnifying glass and clear (`×`).
pub fn search_input(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let palette = ui_palette(ui);
    let mut resp = None;
    let total_w = width.max(88.0);
    let pill = egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_CONTROL))
        .inner_margin(Margin::symmetric(9, 2));
    let frame_resp = pill.show(ui, |ui| {
        ui.set_width((total_w - 20.0).max(56.0));
        ui.set_min_height(24.0);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // Inline vector magnifying glass icon
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            if ui.is_rect_visible(icon_rect) {
                let c = icon_rect.center() + egui::vec2(-1.2, -1.2);
                let st = Stroke::new(1.35_f32, palette.muted);
                ui.painter().circle_stroke(c, 4.1, st);
                ui.painter().line_segment(
                    [c + egui::vec2(2.9, 2.9), c + egui::vec2(5.6, 5.6)],
                    st,
                );
            }
            let clear_w = if text.is_empty() { 0.0 } else { 22.0 };
            let field_w = (ui.available_width() - clear_w).max(36.0);
            let mut r = ui.add_sized(
                [field_w, 22.0],
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .frame(false)
                    .vertical_align(Align::Center),
            );
            if !text.is_empty() {
                let clr = ui.add(
                    egui::Button::new(RichText::new("×").size(13.5).color(palette.secondary))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(R_MICRO))
                        .min_size(Vec2::new(18.0, 18.0)),
                ).on_hover_cursor(egui::CursorIcon::PointingHand);
                if clr.clicked() {
                    text.clear();
                    r.mark_changed();
                }
            }
            resp = Some(r);
        });
    });
    if palette.glass {
        crate::glass_scene::control(ui, frame_resp.response.rect, f32::from(R_CONTROL));
    }
    resp.unwrap()
}

/// Clean borderless recessed scrollable list container with concentric 8px radius inside 10px cards.
pub fn list_box(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    min_h: f32,
    max_h: f32,
    add_contents: impl FnOnce(&mut Ui),
) {
    let palette = ui_palette(ui);
    let bg = if palette.glass {
        Color32::from_rgba_premultiplied(5, 8, 13, 62)
    } else {
        palette.track
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(R_CONTAINER))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(id_salt)
                .min_scrolled_height(min_h)
                .max_height(max_h.max(min_h))
                .auto_shrink([false; 2])
                .drag_to_scroll(false)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add_contents(ui);
                });
        });
}

/// Left-aligned selectable list row with primary title, subtle secondary subtitle,
/// smooth Material 3 hover/selection pill, and soft Google accent indicator.
pub fn list_item_row(
    ui: &mut Ui,
    selected: bool,
    title: &str,
    subtitle: Option<&str>,
) -> Response {
    let palette = ui_palette(ui);
    let w = ui.available_width().max(40.0);
    let h = if subtitle.is_some() { 42.0 } else { 30.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let fill = if selected {
            palette.active
        } else if hovered {
            palette.hover
        } else {
            Color32::TRANSPARENT
        };
        let r = f32::from(R_CONTROL);
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, r, fill);
        }
        if selected {
            let accent_bar = Rect::from_min_size(
                Pos2::new(rect.left() + 4.0, rect.top() + 7.0),
                Vec2::new(2.8, rect.height() - 14.0),
            );
            painter.rect_filled(accent_bar, 1.4, palette.accent);
        }

        let left_pad = if selected { 14.0 } else { 11.0 };
        let text_clip = Rect::from_min_max(
            Pos2::new(rect.left() + left_pad, rect.top() + 2.0),
            Pos2::new((rect.right() - 8.0).max(rect.left() + left_pad + 4.0), rect.bottom() - 2.0),
        );
        let clipped = painter.with_clip_rect(text_clip);
        let title_col = if selected {
            palette.accent_on_container
        } else if hovered {
            palette.text
        } else {
            palette.secondary
        };
        if let Some(sub) = subtitle {
            let title_pos = Pos2::new(text_clip.left(), rect.top() + 5.0);
            clipped.text(
                title_pos,
                egui::Align2::LEFT_TOP,
                title,
                if selected { font_medium(12.5) } else { egui::FontId::proportional(12.5) },
                title_col,
            );
            let sub_pos = Pos2::new(text_clip.left(), rect.top() + 22.0);
            clipped.text(
                sub_pos,
                egui::Align2::LEFT_TOP,
                sub,
                egui::FontId::proportional(10.8),
                palette.muted,
            );
        } else {
            let title_pos = Pos2::new(text_clip.left(), rect.center().y);
            clipped.text(
                title_pos,
                egui::Align2::LEFT_CENTER,
                title,
                if selected { font_medium(12.3) } else { egui::FontId::proportional(12.2) },
                title_col,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod rendering_tests {
    use super::*;

    #[test]
    fn translucent_colors_do_not_apply_alpha_twice() {
        let color = Color32::from_rgba_unmultiplied(210, 170, 140, 80);
        assert_eq!(lerp_color(Color32::TRANSPARENT, color, 1.0), color);
        let half = lerp_color(Color32::TRANSPARENT, color, 0.5);
        assert!((half.r() as i16 * 2 - color.r() as i16).abs() <= 1);
        assert_eq!(half.a(), 40);
    }

    #[test]
    fn glass_bevel_is_feathered_at_each_supported_scale() {
        let mut previous_vertices = 0;
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let context = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
            let output = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(Pos2::new(33.17, 24.44), Vec2::new(371.56, 117.12));
                    let egui::Shape::Mesh(mesh) = glass_surface(ui, rect, 14.0) else {
                        panic!("missing glass mesh at {scale}");
                    };
                    assert!(mesh.is_valid());
                    let bounds = rect.round_to_pixels(scale);
                    for ring in mesh.vertices.chunks_exact(4) {
                        assert_eq!(ring[0].color, Color32::TRANSPARENT);
                        assert_eq!(ring[3].color, Color32::TRANSPARENT);
                        assert!(ring[2].color.a() > ring[1].color.a());
                        assert!(ring.iter().all(|vertex| bounds.contains(vertex.pos)));
                    }
                    assert!(mesh.vertices.len() >= previous_vertices);
                    previous_vertices = mesh.vertices.len();
                    ui.painter().add(egui::Shape::Mesh(mesh));
                });
            });
            assert_eq!(output.pixels_per_point, scale);
            assert!(!context.tessellate(output.shapes, scale).is_empty());
        }
    }

    #[test]
    fn switch_contrast_survives_motion_and_all_pointer_states() {
        let luminance = |color: Color32| {
            let linear = |channel: u8| {
                let v = f32::from(channel) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        };
        for (enabled, hovered, pressed) in [(true, false, false), (true, true, false), (true, true, true), (false, false, false)] {
            let (off, _, _) = glass_switch_colors(enabled, hovered, pressed, 0.0);
            let (on, _, _) = glass_switch_colors(enabled, hovered, pressed, 1.0);
            assert_ne!(off, on);
            for n in 0..=10 {
                let (track, _, knob) = glass_switch_colors(enabled, hovered, pressed, n as f32 / 10.0);
                assert!((luminance(knob) + 0.05) / (luminance(track) + 0.05) >= if enabled { 3.0 } else { 2.4 });
            }
        }
    }
}
