use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Id, RichText, Stroke, Ui, Vec2};

use crate::config::UiTheme;

use super::*;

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
    pub status_ok: Color32,
    pub status_warn: Color32,
    pub status_idle: Color32,
    pub danger_bg: Color32,
    pub danger_border: Color32,
    pub danger_text: Color32,
    pub success_bg: Color32,
    pub success_border: Color32,
    pub success_text: Color32,
    pub glass: bool,
    pub quiet: bool,
    pub overlay_tools: bool,
}

const GRAPHITE: UiPalette = UiPalette {
    sidebar: BG_SIDEBAR, canvas: BG_CANVAS, card: BG_CARD, track: BG_TRACK,
    control: BG_CONTROL, hover: BG_CONTROL_HOVER, active: BG_CONTROL_ACTIVE,
    border: BORDER_SUBTLE, strong_border: BORDER_STRONG, divider: DIVIDER,
    text: TEXT_PRIMARY, secondary: TEXT_SECONDARY, muted: TEXT_MUTED,
    accent: ACCENT_LIGHT, accent_text: ACCENT_DARK_TEXT, accent_on_container: ACCENT_CONTAINER_TEXT,
    status_ok: STATUS_OK, status_warn: STATUS_WARN, status_idle: STATUS_IDLE,
    danger_bg: DANGER_BG, danger_border: DANGER_BORDER, danger_text: DANGER_TEXT,
    success_bg: SUCCESS_BG, success_border: SUCCESS_BORDER, success_text: SUCCESS_TEXT,
    glass: false, quiet: false, overlay_tools: false,
};

// ── Quiet Graphite ("Тихий Графит"): 100% neutral achromatic monochrome + matte titanium CTA + calm jade status ──
const QUIET_GRAPHITE: UiPalette = UiPalette {
    sidebar: Color32::from_rgb(17, 18, 20),       // #111214
    canvas: Color32::from_rgb(22, 23, 25),        // #161719
    card: Color32::from_rgb(28, 30, 33),          // #1C1E21
    track: Color32::from_rgb(19, 20, 23),         // #131417
    control: Color32::from_rgb(37, 40, 45),       // #25282D
    hover: Color32::from_rgb(46, 50, 56),         // #2E3238
    active: Color32::from_rgb(39, 42, 48),        // #272A30
    border: Color32::from_rgb(45, 48, 54),        // #2D3036
    strong_border: Color32::from_rgb(67, 72, 82), // #434852
    divider: Color32::from_rgb(38, 41, 46),       // #26292E
    text: Color32::from_rgb(237, 239, 242),       // #EDEFF2
    secondary: Color32::from_rgb(174, 179, 188),  // #AEB3BC
    muted: Color32::from_rgb(144, 150, 160),      // #9096A0
    accent: Color32::from_rgb(230, 232, 236),     // #E6E8EC matte titanium CTA
    accent_text: Color32::from_rgb(17, 18, 20),   // #111214
    accent_on_container: Color32::from_rgb(244, 246, 248), // #F4F6F8
    status_ok: Color32::from_rgb(78, 196, 139),   // #4EC48B calm jade
    status_warn: Color32::from_rgb(224, 172, 82), // #E0AC52 calm amber
    status_idle: Color32::from_rgb(104, 109, 118),// #686D76
    danger_bg: Color32::from_rgb(47, 25, 28),     // #2F191C
    danger_border: Color32::from_rgb(106, 49, 54),// #6A3136
    danger_text: Color32::from_rgb(240, 151, 155),// #F0979B
    success_bg: Color32::from_rgb(20, 36, 29),    // #14241D calm jade well
    success_border: Color32::from_rgb(46, 102, 74),// #2E664A
    success_text: Color32::from_rgb(78, 196, 139),// #4EC48B
    glass: false, quiet: true, overlay_tools: false,
};

// ── OverlayTools v2.0 Obsidian Control Panel Palette (#060606 canvas, #111111 cards, #34C759 toggles) ──
const OVERLAY_TOOLS: UiPalette = UiPalette {
    sidebar: Color32::from_rgb(6, 6, 6),          // #060606
    canvas: Color32::from_rgb(6, 6, 6),           // #060606
    card: Color32::from_rgb(17, 17, 17),          // #111111
    track: Color32::from_rgb(10, 10, 10),         // #0A0A0A nested subcards / option bars
    control: Color32::from_rgb(21, 21, 21),       // #151515 outlined buttons
    hover: Color32::from_rgb(29, 29, 34),         // #1D1D22
    active: Color32::from_rgb(33, 33, 33),        // #212121 segmented active pill
    border: Color32::from_rgb(36, 36, 36),        // #242424
    strong_border: Color32::from_rgb(54, 54, 54), // #363636
    divider: Color32::from_rgb(36, 36, 36),       // #242424
    text: Color32::from_rgb(255, 255, 255),       // #FFFFFF
    secondary: Color32::from_rgb(160, 160, 160),  // #A0A0A0
    muted: Color32::from_rgb(112, 112, 120),      // #707078
    accent: Color32::from_rgb(255, 255, 255),     // #FFFFFF crisp monochrome slider & CTA
    accent_text: Color32::from_rgb(6, 6, 6),      // #060606
    accent_on_container: Color32::from_rgb(255, 255, 255), // #FFFFFF
    status_ok: Color32::from_rgb(74, 222, 128),   // #4ADE80
    status_warn: Color32::from_rgb(245, 182, 86), // #F5B656
    status_idle: Color32::from_rgb(104, 104, 114),// #686872
    danger_bg: Color32::from_rgb(25, 16, 16),     // #191010 stepper -1
    danger_border: Color32::from_rgb(67, 34, 34), // #432222
    danger_text: Color32::from_rgb(251, 143, 143),// #FB8F8F
    success_bg: Color32::from_rgb(14, 23, 17),    // #0E1711 stepper +1
    success_border: Color32::from_rgb(25, 61, 38),// #193D26
    success_text: Color32::from_rgb(110, 231, 154),// #6EE79A
    glass: false, quiet: false, overlay_tools: true,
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
    status_ok: STATUS_OK, status_warn: STATUS_WARN, status_idle: STATUS_IDLE,
    danger_bg: DANGER_BG, danger_border: DANGER_BORDER, danger_text: DANGER_TEXT,
    success_bg: SUCCESS_BG, success_border: SUCCESS_BORDER, success_text: SUCCESS_TEXT,
    glass: true, quiet: false, overlay_tools: false,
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
    match theme {
        UiTheme::LiquidGlass => GLASS,
        UiTheme::QuietGraphite => QUIET_GRAPHITE,
        UiTheme::OverlayTools => OVERLAY_TOOLS,
        UiTheme::Graphite => GRAPHITE,
    }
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

pub fn show_recommendations(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(Id::new("dbd-ui-show-recommendations")).unwrap_or(true))
}

pub fn set_show_recommendations(ctx: &egui::Context, show: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::new("dbd-ui-show-recommendations"), show));
}

pub fn ui_palette(ui: &Ui) -> UiPalette {
    theme_palette(current_theme(ui.ctx()))
}

impl UiPalette {
    pub fn radius(self, graphite: u8, glass: u8) -> CornerRadius {
        CornerRadius::same(if self.glass { glass } else { graphite })
    }
}

static SHARED_GS_MEDIUM: std::sync::OnceLock<Option<Box<[u8]>>> = std::sync::OnceLock::new();
static SHARED_GS_BOLD: std::sync::OnceLock<Option<Box<[u8]>>> = std::sync::OnceLock::new();

pub(crate) fn shared_google_sans_medium() -> Option<&'static [u8]> {
    SHARED_GS_MEDIUM
        .get_or_init(|| {
            let gs_dir = crate::resolve_project_root().join("assets/fonts/google-sans");
            std::fs::read(gs_dir.join("GoogleSans-Medium.ttf"))
                .ok()
                .map(Vec::into_boxed_slice)
        })
        .as_deref()
}

pub(crate) fn shared_google_sans_bold() -> Option<&'static [u8]> {
    SHARED_GS_BOLD
        .get_or_init(|| {
            let gs_dir = crate::resolve_project_root().join("assets/fonts/google-sans");
            std::fs::read(gs_dir.join("GoogleSans-Bold.ttf"))
                .ok()
                .map(Vec::into_boxed_slice)
        })
        .as_deref()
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
            Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Poppins-Regular.ttf"))),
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
        if let Some(bytes) = gs_med {
            fonts.font_data.insert("gs_medium_body".into(), Arc::new(FontData::from_static(bytes)));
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
        if let Some(bytes) = gs_bold {
            fonts.font_data.insert("gs_bold_data".into(), Arc::new(FontData::from_static(bytes)));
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
