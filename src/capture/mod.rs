mod dxgi;
mod frame;
mod viewport;
mod window;

#[cfg(test)]
mod tests;

pub use dxgi::{
    query_qpc, AsyncEnqueueResult, AsyncHudBatch, AsyncHudReadback, AsyncTabReadback,
    ScreenCapturer,
};
#[cfg(test)]
pub(self) use dxgi::{capture_gdi_rect, recent_roi};
pub use frame::Frame;
pub use viewport::{centered_16x9_rect, is_non_16x9_rect, GameViewport};
pub use window::{
    crosshair_target_bounds, find_dbd_window, focus_dbd_window, game_bounds,
    get_window_client_rect, is_dbd_foreground, primary_screen_size, virtual_screen_bounds,
    window_still_owned, WindowRect,
};
#[cfg(test)]
pub(self) use window::is_dbd_process_name;
