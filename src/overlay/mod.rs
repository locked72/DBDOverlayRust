mod dcomp;
mod draw;
pub(crate) mod gpu;
mod host;
pub(crate) mod placement;
mod snap;

pub(crate) use dcomp::{display_change_generation, note_display_changed, windows_build_number};
pub use dcomp::supports_exclude_from_capture_os;
pub use draw::{
    decorate_layout_studio, draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill,
    fonts, glass_plate, measure_text, rounded_rect_path, streak_glass_plate, stroke_round_rect,
    TextAlign,
};
pub use host::{
    OverlayBackendKind, OverlayHost, OverlayHostTelemetry, OverlayId, OverlayUpdate,
};
pub(crate) use placement::{
    clear_overlay_placement, overlay_size_signature, resolve_custom_overlay_position_live,
    resolve_default_overlay_position,
};
