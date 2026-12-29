mod controls;
mod nav_icons;
mod overlay_tools;
mod surfaces;
mod theme;

#[cfg(test)]
mod tests;

use eframe::egui::Color32;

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


pub use controls::{
    clean_slider, compact_segmented, danger_button, draw_reset_arrow_icon, filter_chip,
    primary_button, reset_default_button, reset_value_button, secondary_button, segmented,
    segmented_str, setting_row, setting_row_recommended, setting_toggle_row,
    setting_toggle_row_recommended, setting_toggle_row_recommended_reset, setting_toggle_row_reset,
    toggle_switch, topbar_ghost_button, topbar_pill_button, topbar_reset_button, SidebarBtnTone,
};
pub use nav_icons::{
    draw_brand_emblem, draw_nav_icon_scaled, sidebar_nav_grouped, NavIcon, SidebarNavItem,
};
pub use overlay_tools::{
    accent_swatch_grid_2x14, auto_badge, gradient_label, ot_card_heading, ot_outlined_button,
    ot_subcard, overlay_tools_hero_card, paint_gradient_text, stepper_button, OtHeroActions,
    OT_HEADER_BG, OT_HEADER_BORDER, OT_RECESSED_INPUT, OT_SIDEBAR_CARD, R_OT_CARD,
};
pub(crate) use surfaces::glass_surface;
pub use surfaces::{
    kbd, list_box, list_item_row, page_header, recommended_badge, row_divider, search_input,
    section_label, settings_group, status_dot, styled_text_input, surface_card,
};
#[cfg(test)]
pub use theme::current_theme;
pub(crate) use theme::{shared_google_sans_bold, shared_google_sans_medium, shared_google_sans_semibold};
pub use theme::{
    configure_theme, configured_theme, current_lang, font_medium, font_semibold, set_lang,
    set_show_recommendations, show_recommendations, sync_frame_font_weights, text_medium,
    text_semibold, theme_palette, ui_palette, UiPalette,
};