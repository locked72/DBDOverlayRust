mod aliases;
mod detector;
mod render;
mod tracker;

#[cfg(test)]
mod tests;

pub(crate) use aliases::{canonical_hex_name, is_hex_status_header};
#[cfg(test)]
pub use detector::{hex_notice_has_toast_text, hex_notice_toast_profile};
pub use detector::{
    has_unresolved_hex_status_header, hex_notice_region, hex_notice_signature,
    hex_notice_toast_profile_ex, hex_strip_width, hex_toast_fallback_crops_for_engine,
    mask_screen_rect_in_frame, usable_hex_strip, HexDetector,
};
pub use render::hex_overlay_position;
pub use tracker::{HexSignal, HexTracker};
