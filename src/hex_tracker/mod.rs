mod aliases;
mod detector;
mod render;
mod tracker;

#[cfg(test)]
mod tests;

pub use detector::{
    hex_notice_has_toast_text, hex_notice_region, hex_notice_signature, hex_strip_width,
    hex_toast_fallback_crops, mask_screen_rect_in_frame, usable_hex_strip, HexDetector,
};
pub use render::hex_overlay_position;
pub use tracker::{HexSignal, HexTracker};
