use crate::config::{Config, GameViewportMode};

use super::{Frame, WindowRect};

/// Single source of truth for the active Dead by Daylight game area & logical render resolution.
///
/// - `phys`: Physical desktop rectangle containing the active game image (after black-bar or custom crop).
/// - `logical_w` / `logical_h`: Square-pixel logical render dimensions seen by UE5 HUD/UI layout & CV detectors.
///   - When `!is_stretched()`, `logical_w == phys.width` and `logical_h == phys.height` (zero resize overhead!).
///   - When `is_stretched()` (e.g. 1440×1080 4:3 stretched onto a 1920×1080 or 1920×1200 monitor),
///     captured ROIs/frames are un-stretched back to `(logical_w, logical_h)` at the capture boundary while
///     overlay positions and Bloodweb mouse clicks project cleanly back to physical desktop coordinates!
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameViewport {
    pub phys: WindowRect,
    pub logical_w: i32,
    pub logical_h: i32,
}

/// Computes the centered 16:9 rectangle inside `wr` (e.g. `1920×1200 -> (0, 60, 1920, 1080)`,
/// `1440×1080 -> (0, 135, 1440, 810)`, `2560×1080 -> (320, 0, 1920, 1080)`).
/// Returns `wr` unchanged if `wr` is already within 8 px of 16:9.
pub fn centered_16x9_rect(wr: WindowRect) -> WindowRect {
    let w = wr.width.max(1) as u64;
    let h = wr.height.max(1) as u64;
    let fitted_w = (h * 16 + 4) / 9;
    let fitted_h = (w * 9 + 8) / 16;
    if w > fitted_w + 8 {
        let start = ((w - fitted_w) / 2) as i32;
        WindowRect {
            x: wr.x + start,
            y: wr.y,
            width: fitted_w as i32,
            height: wr.height,
            hwnd: wr.hwnd,
            pid: wr.pid,
        }
    } else if h > fitted_h + 8 {
        let start = ((h - fitted_h) / 2) as i32;
        WindowRect {
            x: wr.x,
            y: wr.y + start,
            width: wr.width,
            height: fitted_h as i32,
            hwnd: wr.hwnd,
            pid: wr.pid,
        }
    } else {
        wr
    }
}

/// True when `wr` deviates from 16:9 by more than 8 px on either axis (candidates for black bars).
pub fn is_non_16x9_rect(wr: WindowRect) -> bool {
    centered_16x9_rect(wr) != wr
}

impl GameViewport {
    pub fn unstretched(phys: WindowRect) -> Self {
        Self {
            phys,
            logical_w: phys.width.max(1),
            logical_h: phys.height.max(1),
        }
    }

    pub fn new(phys: WindowRect, logical_w: i32, logical_h: i32) -> Self {
        Self {
            phys,
            logical_w: logical_w.max(1),
            logical_h: logical_h.max(1),
        }
    }

    /// Resolves the active `GameViewport` for a detected DBD client window using the user's
    /// global resolution/viewport configuration and (in `Auto` mode) the sticky detected `auto_hud_view`.
    pub fn resolve(client: WindowRect, cfg: &Config, auto_hud_view: Option<WindowRect>) -> Self {
        match cfg.game_viewport_mode {
            GameViewportMode::Auto => {
                let phys = auto_hud_view
                    .filter(|v| {
                        v.width >= 320
                            && v.height >= 240
                            && v.x >= client.x
                            && v.y >= client.y
                            && v.x + v.width <= client.x + client.width
                            && v.y + v.height <= client.y + client.height
                    })
                    .unwrap_or(client);
                Self::unstretched(phys)
            }
            GameViewportMode::Force16x9Bars => Self::unstretched(centered_16x9_rect(client)),
            GameViewportMode::NativeFull => Self::unstretched(client),
            GameViewportMode::Stretched => Self::new(
                client,
                cfg.game_render_width.clamp(640, 7680),
                cfg.game_render_height.clamp(480, 4320),
            ),
            GameViewportMode::Custom => {
                let cw = client.width.max(1);
                let ch = client.height.max(1);
                let max_x = (cw - 320).max(0);
                let max_y = (ch - 240).max(0);
                let ox = cfg.game_crop_x.clamp(0, max_x);
                let oy = cfg.game_crop_y.clamp(0, max_y);
                let avail_w = (cw - ox).max(1);
                let avail_h = (ch - oy).max(1);
                let min_w = 320.min(avail_w);
                let min_h = 240.min(avail_h);
                let w = if cfg.game_crop_w <= 0 {
                    avail_w
                } else {
                    cfg.game_crop_w.clamp(min_w, avail_w)
                };
                let h = if cfg.game_crop_h <= 0 {
                    avail_h
                } else {
                    cfg.game_crop_h.clamp(min_h, avail_h)
                };
                let phys = WindowRect {
                    x: client.x + ox,
                    y: client.y + oy,
                    width: w,
                    height: h,
                    hwnd: client.hwnd,
                    pid: client.pid,
                };
                if cfg.game_custom_stretch {
                    Self::new(
                        phys,
                        cfg.game_render_width.clamp(640, 7680),
                        cfg.game_render_height.clamp(480, 4320),
                    )
                } else {
                    Self::unstretched(phys)
                }
            }
        }
    }

    #[inline]
    pub fn is_stretched(&self) -> bool {
        (self.phys.width - self.logical_w).abs() > 1 || (self.phys.height - self.logical_h).abs() > 1
    }

    #[inline]
    pub fn scale_x(&self) -> f32 {
        self.phys.width.max(1) as f32 / self.logical_w.max(1) as f32
    }

    #[inline]
    pub fn scale_y(&self) -> f32 {
        self.phys.height.max(1) as f32 / self.logical_h.max(1) as f32
    }

    #[inline]
    pub fn ui_ref_scale(&self) -> f32 {
        crate::cv_util::ui_ref_scale(self.logical_w as f32, self.logical_h as f32)
    }

    /// Maps a viewport-local logical point `(lx, ly)` to physical desktop coordinates.
    #[inline]
    pub fn logical_to_phys_pt(&self, lx: i32, ly: i32) -> (i32, i32) {
        if !self.is_stretched() {
            return (self.phys.x + lx, self.phys.y + ly);
        }
        (
            self.phys.x + (lx as f32 * self.scale_x()).round() as i32,
            self.phys.y + (ly as f32 * self.scale_y()).round() as i32,
        )
    }

    /// Maps a viewport-local logical rectangle `(lx, ly, lw, lh)` to a clamped physical desktop
    /// rectangle `(px, py, pw, ph)` inside `self.phys`.
    pub fn logical_to_phys_rect(&self, lx: i32, ly: i32, lw: i32, lh: i32) -> (i32, i32, i32, i32) {
        let lx0 = lx.clamp(0, self.logical_w);
        let ly0 = ly.clamp(0, self.logical_h);
        let lx1 = lx.saturating_add(lw.max(0)).clamp(lx0, self.logical_w);
        let ly1 = ly.saturating_add(lh.max(0)).clamp(ly0, self.logical_h);
        if !self.is_stretched() {
            let max_x = self.phys.width.saturating_sub(1);
            let max_y = self.phys.height.saturating_sub(1);
            let px0 = lx0.min(max_x);
            let py0 = ly0.min(max_y);
            let max_w = (self.phys.width - px0).max(1);
            let max_h = (self.phys.height - py0).max(1);
            return (
                self.phys.x + px0,
                self.phys.y + py0,
                (lx1 - lx0).max(1).min(max_w),
                (ly1 - ly0).max(1).min(max_h),
            );
        }
        let sx = self.scale_x();
        let sy = self.scale_y();
        let px0 = ((lx0 as f32 * sx).floor() as i32).clamp(0, self.phys.width.saturating_sub(1));
        let py0 = ((ly0 as f32 * sy).floor() as i32).clamp(0, self.phys.height.saturating_sub(1));
        let px1 = ((lx1 as f32 * sx).ceil() as i32).clamp(px0 + 1, self.phys.width.max(1));
        let py1 = ((ly1 as f32 * sy).ceil() as i32).clamp(py0 + 1, self.phys.height.max(1));
        (self.phys.x + px0, self.phys.y + py0, (px1 - px0).max(1), (py1 - py0).max(1))
    }

    /// Maps a physical desktop rectangle `(rx, ry, rw, rh)` into logical screen coordinates anchored
    /// at `(self.phys.x, self.phys.y)` so subtracting `normalized_frame.origin_x/y` yields exact
    /// frame-local coordinates for overlay occlusion masking.
    pub fn phys_rect_to_logical_screen(&self, rx: i32, ry: i32, rw: i32, rh: i32) -> (i32, i32, i32, i32) {
        if !self.is_stretched() || rw <= 0 || rh <= 0 {
            return (rx, ry, rw, rh);
        }
        let inv_x = 1.0 / self.scale_x();
        let inv_y = 1.0 / self.scale_y();
        let x0 = ((rx - self.phys.x) as f32 * inv_x).floor() as i32;
        let y0 = ((ry - self.phys.y) as f32 * inv_y).floor() as i32;
        let x1 = ((rx + rw - self.phys.x) as f32 * inv_x).ceil() as i32;
        let y1 = ((ry + rh - self.phys.y) as f32 * inv_y).ceil() as i32;
        (self.phys.x + x0, self.phys.y + y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    /// Normalizes a captured physical ROI frame back to logical `(lw, lh)` dimensions when stretched
    /// (preserving `captured_at`, `present_seq`, stamping `viewport_size`, and setting `origin = (phys.x + lx, phys.y + ly)`).
    /// Zero-copy pass-through (stamping `viewport_size` only) when `!self.is_stretched()`.
    pub fn normalize_roi_frame(&self, mut raw: Frame, lx: i32, ly: i32, lw: i32, lh: i32) -> Frame {
        if !raw.is_valid() {
            return raw;
        }
        let vp_size = Some((self.logical_w.max(1) as u32, self.logical_h.max(1) as u32));
        if !self.is_stretched() {
            raw.viewport_size = vp_size;
            return raw;
        }
        let tw = lw.max(1) as u32;
        let th = lh.max(1) as u32;
        let mut out = if raw.width == tw && raw.height == th {
            raw.clone()
        } else {
            crate::vision::resize_bgra(&raw, tw, th)
        };
        out.origin_x = self.phys.x + lx;
        out.origin_y = self.phys.y + ly;
        out.captured_at = raw.captured_at;
        out.present_seq = raw.present_seq;
        out.viewport_size = vp_size;
        out
    }

    /// Normalizes a captured full `self.phys` frame to logical `(logical_w, logical_h)` dimensions
    /// when stretched (zero-copy pass-through when `!self.is_stretched()`).
    pub fn normalize_full_frame(&self, raw: Frame) -> Frame {
        self.normalize_roi_frame(raw, 0, 0, self.logical_w, self.logical_h)
    }

    /// Formats a concise human-readable summary for the Settings UI live readout pill.
    pub fn summary_text(&self, client: WindowRect) -> String {
        let cropped = self.phys != client;
        if self.is_stretched() {
            if cropped {
                format!(
                    "{}×{} → {}×{} (+{},{}) → {}×{} ({:.2}×{:.2})",
                    client.width,
                    client.height,
                    self.phys.width,
                    self.phys.height,
                    self.phys.x - client.x,
                    self.phys.y - client.y,
                    self.logical_w,
                    self.logical_h,
                    self.scale_x(),
                    self.scale_y(),
                )
            } else {
                format!(
                    "{}×{} → {}×{} ({:.2}×{:.2})",
                    client.width,
                    client.height,
                    self.logical_w,
                    self.logical_h,
                    self.scale_x(),
                    self.scale_y(),
                )
            }
        } else if cropped {
            format!(
                "{}×{} → {}×{} (+{},{})",
                client.width,
                client.height,
                self.phys.width,
                self.phys.height,
                self.phys.x - client.x,
                self.phys.y - client.y,
            )
        } else {
            format!("{}×{}", self.phys.width, self.phys.height)
        }
    }
}
