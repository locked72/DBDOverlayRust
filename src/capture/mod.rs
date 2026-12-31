mod dxgi;
mod frame;
mod viewport;
mod window;

#[cfg(test)]
mod tests;

pub use dxgi::{
    capture_gdi_rect, query_qpc, AsyncEnqueueResult, AsyncHudBatch, AsyncHudReadback,
    AsyncTabReadback, CaptureDiagSnapshot, ScreenCapturer,
};
#[cfg(test)]
pub(self) use dxgi::recent_roi;
pub use frame::Frame;
pub use viewport::{centered_16x9_rect, is_non_16x9_rect, GameViewport};
pub use window::{
    active_dbd_shipping_exe_path, all_monitor_rects, crosshair_target_bounds, dbd_window_telemetry,
    find_dbd_window, focus_dbd_window, game_bounds, get_window_client_rect, is_dbd_foreground,
    is_dbd_shipping_process_name, is_game_window_fullscreen_like,
    is_window_borderless_or_popup_style, is_window_cloaked, primary_screen_size,
    verified_shipping_dbd_pid, virtual_screen_bounds, window_still_owned, DbdProcessKind,
    DbdWindowTelemetry, MonitorSnap, WindowRect,
};
#[cfg(test)]
pub(self) use window::{
    dbd_process_kind, is_dbd_process_name, is_rect_filling_monitor, is_valid_window_origin,
    pick_best_dbd_candidate, should_rescan_from_launcher, DbdCandidate,
};
