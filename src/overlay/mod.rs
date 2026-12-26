mod dcomp;
mod draw;
pub(crate) mod gpu;
mod host;
mod snap;

pub(crate) use dcomp::{display_change_generation, note_display_changed};
pub use dcomp::supports_exclude_from_capture_os;
pub use draw::{
    decorate_layout_studio, draw_text, fill_round_rect, fonts, glass_plate, measure_text,
    streak_glass_plate, stroke_round_rect, TextAlign,
};
pub use host::{OverlayHost, OverlayId, OverlayUpdate};
