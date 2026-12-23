use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
struct BarLineStats {
    sample_count: usize,
    dark_count: usize,
    p15: u8,
    p50: u8,
    p75: u8,
    p80: u8,
    mean: u8,
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Shared BGRA8 pixel storage (full desktop or standalone image; sub-ROIs share this via stride + offset)
    pub(super) bgra: Arc<Vec<u8>>,
    pub(super) stride_bytes: usize,
    pub(super) offset_bytes: usize,
    pub origin_x: i32,
    pub origin_y: i32,
    pub captured_at: Instant,
    /// Monotonic DXGI desktop-present sequence number (0 for GDI/synthetic frames).
    /// Allows callers (e.g. Bloodweb settle & reactive hold probes) to distinguish genuine new
    /// GPU presents from unchanged `WAIT_TIMEOUT` shadow reads while keeping `captured_at` live!
    pub present_seq: u64,
    /// Optional logical game viewport `(width, height)` for narrow HUD strips captured from a
    /// `< 16:9` (e.g. 4:3 / 5:4) or stretched viewport so detectors compute exact UE5 `ui_ref_scale`
    /// and bottom-anchored `hud_y_px_for_size`.
    pub viewport_size: Option<(u32, u32)>,
}

impl Frame {
    pub fn empty() -> Self {
        static EMPTY_BGRA: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
        Self {
            width: 0,
            height: 0,
            bgra: Arc::clone(EMPTY_BGRA.get_or_init(|| Arc::new(Vec::new()))),
            stride_bytes: 0,
            offset_bytes: 0,
            origin_x: 0,
            origin_y: 0,
            captured_at: Instant::now(),
            present_seq: 0,
            viewport_size: None,
        }
    }

    #[cfg(test)]
    pub fn from_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Self {
        Self::from_bgra_at(width, height, bgra, 0, 0, Instant::now())
    }

    pub fn from_bgra_at(
        width: u32,
        height: u32,
        bgra: Vec<u8>,
        origin_x: i32,
        origin_y: i32,
        captured_at: Instant,
    ) -> Self {
        Self::from_arc_bgra_at(width, height, Arc::new(bgra), origin_x, origin_y, captured_at)
    }

    pub fn from_arc_bgra_at(
        width: u32,
        height: u32,
        bgra: Arc<Vec<u8>>,
        origin_x: i32,
        origin_y: i32,
        captured_at: Instant,
    ) -> Self {
        let stride_bytes = (width as usize).saturating_mul(4);
        Self {
            width,
            height,
            bgra,
            stride_bytes,
            offset_bytes: 0,
            origin_x,
            origin_y,
            captured_at,
            present_seq: 0,
            viewport_size: None,
        }
    }

    /// Logical UE5 UI reference scale (`min(w / 1920, h / 1080)`).
    /// Uses stamped `viewport_size`, full landscape frame `(width, height)`, or legacy `height / 1080`
    /// for standalone narrow HUD strips in unit tests.
    #[inline]
    pub fn ui_ref_scale(&self) -> f32 {
        if let Some((vw, vh)) = self.viewport_size {
            crate::cv_util::ui_ref_scale(vw as f32, vh as f32)
        } else if self.width > self.height {
            crate::cv_util::ui_ref_scale(self.width as f32, self.height as f32)
        } else {
            self.height as f32 / crate::cv_util::REF_HUD_H
        }
    }

    /// Bottom-anchored UE5 HUD Y coordinate in pixels inside this frame.
    /// Identical to `cv_util::hud_y_px` for `>= 16:9` viewports and exact for native/stretched `< 16:9` (4:3, 5:4, 16:10).
    #[inline]
    pub fn hud_y_px(&self, ref_y: f32, hud_scale_pct: i32) -> f32 {
        let (vw, vh) = if let Some((vw, vh)) = self.viewport_size {
            (vw as f32, vh as f32)
        } else if self.width > self.height {
            (self.width as f32, self.height as f32)
        } else {
            return crate::cv_util::hud_y_px(ref_y, self.height as f32, hud_scale_pct);
        };
        crate::cv_util::hud_y_px_for_size(ref_y, vw, vh, hud_scale_pct)
    }

    pub fn is_valid(&self) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return false;
        };
        if self.stride_bytes < row_bytes {
            return false;
        }
        let Some(last_row_off) = (self.height as usize - 1).checked_mul(self.stride_bytes) else {
            return false;
        };
        self.offset_bytes
            .checked_add(last_row_off)
            .and_then(|o| o.checked_add(row_bytes))
            .is_some_and(|end| end <= self.bgra.len())
    }

    #[cfg(test)]
    pub fn shares_pixel_buffer(&self, other: &Self) -> bool {
        !self.bgra.is_empty() && Arc::ptr_eq(&self.bgra, &other.bgra)
    }

    #[inline]
    pub fn row_bytes(&self, y: u32) -> &[u8] {
        let start = self.offset_bytes + (y as usize) * self.stride_bytes;
        &self.bgra[start..start + (self.width as usize) * 4]
    }

    #[inline]
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.height).map(move |y| self.row_bytes(y))
    }

    /// Returns a standalone compact `Frame` (`offset == 0`, `stride == width * 4`, exact backing size),
    /// returning `self` zero-copy when already compact instead of cloning multi-megabyte buffers!
    pub fn into_compact(self) -> Self {
        if !self.is_valid() {
            return Frame::empty();
        }
        let row_bytes = (self.width as usize) * 4;
        let expected_len = row_bytes.saturating_mul(self.height as usize);
        let max_compact_cap = expected_len.saturating_mul(2).max(expected_len + 65_536);
        if self.offset_bytes == 0
            && self.stride_bytes == row_bytes
            && self.bgra.len() == expected_len
            && self.bgra.capacity() <= max_compact_cap
        {
            return self;
        }
        let mut out = Self::from_bgra_at(
            self.width,
            self.height,
            self.contiguous_bgra().into_owned(),
            self.origin_x,
            self.origin_y,
            self.captured_at,
        );
        out.present_seq = self.present_seq;
        out.viewport_size = self.viewport_size;
        out
    }

    pub fn contiguous_bgra(&self) -> Cow<'_, [u8]> {
        if !self.is_valid() {
            return Cow::Borrowed(&[]);
        }
        let row_bytes = (self.width as usize) * 4;
        if self.stride_bytes == row_bytes {
            let end = self.offset_bytes + row_bytes * (self.height as usize);
            return Cow::Borrowed(&self.bgra[self.offset_bytes..end]);
        }
        let mut out = Vec::with_capacity(row_bytes * self.height as usize);
        for row in self.rows() {
            out.extend_from_slice(row);
        }
        Cow::Owned(out)
    }

    /// Zeroes out a screen-space rectangle inside this frame (only cloning/compacting if the rect
    /// actually overlaps this frame). Used to mask our own visible overlay before OCR/icon scanning.
    pub fn zero_screen_rect(&mut self, rx: i32, ry: i32, rw: i32, rh: i32) {
        if !self.is_valid() || rw <= 0 || rh <= 0 {
            return;
        }
        let lx0 = (rx - self.origin_x).max(0) as u32;
        let ly0 = (ry - self.origin_y).max(0) as u32;
        let lx1 = (rx + rw - self.origin_x).min(self.width as i32).max(0) as u32;
        let ly1 = (ry + rh - self.origin_y).min(self.height as i32).max(0) as u32;
        if lx0 >= lx1 || ly0 >= ly1 {
            return;
        }
        let row_bytes = (self.width as usize) * 4;
        if self.offset_bytes != 0 || self.stride_bytes != row_bytes {
            let owned = self.contiguous_bgra().into_owned();
            self.bgra = Arc::new(owned);
            self.stride_bytes = row_bytes;
            self.offset_bytes = 0;
        }
        let buf = Arc::make_mut(&mut self.bgra).as_mut_slice();
        for y in ly0..ly1 {
            let base = (y as usize) * row_bytes + (lx0 as usize) * 4;
            let end = (y as usize) * row_bytes + (lx1 as usize) * 4;
            buf[base..end].fill(0);
        }
    }

    #[cfg(test)]
    pub fn bgra_mut(&mut self) -> &mut [u8] {
        let row_bytes = (self.width as usize) * 4;
        if self.offset_bytes != 0 || self.stride_bytes != row_bytes {
            let owned = self.contiguous_bgra().into_owned();
            self.bgra = Arc::new(owned);
            self.stride_bytes = row_bytes;
            self.offset_bytes = 0;
        }
        Arc::make_mut(&mut self.bgra).as_mut_slice()
    }

    /// Return the active HUD area when a tall client contains a centered 16:9 image.
    /// The input may be just the left HUD strip, so use the width of the actual client.
    #[cfg(test)]
    pub fn into_hud_view(self, client_width: i32) -> Self {
        if self.width as i32 == client_width {
            return self.into_game_view();
        }
        let active_h = (i64::from(client_width) * 9 + 8) / 16;
        let margin = (i64::from(self.height) - active_h) / 2;
        if !self.is_valid() || active_h <= 0 || margin < 4 {
            return self;
        }
        let top = margin as u32;
        let bottom = top + active_h as u32;
        let line_stats = |y: u32| -> (u8, u8, u8) {
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            let mut sum = 0u32;
            for i in 0..16 {
                let x = (self.width - 1) * i / 15;
                let (b, g, r) = self.pixel_bgr(x, y);
                let v = b.max(g).max(r);
                min_v = min_v.min(v);
                max_v = max_v.max(v);
                sum += u32::from(v);
            }
            (min_v, max_v, (sum / 16) as u8)
        };
        let out_stats: [(u8, u8, u8); 4] = [
            line_stats(top / 2),
            line_stats(top - 2),
            line_stats(bottom + 1),
            line_stats(self.height - 2),
        ];
        let out_min = out_stats.iter().map(|s| s.0).min().unwrap_or(255);
        let out_max = out_stats.iter().map(|s| s.1).max().unwrap_or(255);
        // Pure black bars (<= 8) OR ReShade lifted-black uniform flat bars (<= 38, spread <= 10)
        let outside_is_bar = out_max <= 8 || (out_max <= 38 && out_max.saturating_sub(out_min) <= 10);
        let interior_active = [top + active_h as u32 / 4, top + active_h as u32 / 2, bottom - 1]
            .into_iter()
            .any(|y| {
                let (_, imax, imean) = line_stats(y);
                imax > out_max.saturating_add(14) || imean > out_max.saturating_add(10)
            });
        if outside_is_bar && interior_active {
            let mut out = self.crop(0, top as i32, self.width as i32, active_h as i32);
            out.viewport_size = Some((client_width.max(1) as u32, active_h.max(1) as u32));
            out
        } else {
            self
        }
    }

    /// Remove centered 16:9 bars only when the pixels support that geometry.
    /// Resilient to ReShade Levels/Gamma/Curves presets that lift black bars slightly above 10.
    /// The returned view retains its desktop origin and capture timestamp.
    pub fn into_game_view(self) -> Self {
        self.into_game_view_masked(&[])
    }

    /// Overlay-aware centered 16:9 black-bar detector:
    /// - Skips pixels inside `excluded_screen_rects` (our own capture-included overlays such as
    ///   1v1 Timer, Pablo, Map, Winstreak) so they NEVER deadlock bar detection on 1920×1200!
    /// - Uses 48 samples per line + trimmed quantiles (`p75`/`p15`) so even third-party overlays
    ///   (Steam/RTSS/Discord/NVIDIA FPS counters occupying up to 25% of a bar) cannot break detection.
    /// - Insets probe lines `(margin / 6).clamp(2, 8)` away from active edges to avoid 1px bleed.
    pub fn into_game_view_masked(self, excluded_screen_rects: &[(i32, i32, i32, i32)]) -> Self {
        let Some((vertical, start, end, fitted)) = self.centered_16x9_axis() else {
            return self;
        };
        let (w, h) = (self.width, self.height);
        let axis = if vertical { w } else { h };
        let inset = (start / 6).clamp(2, 8).min(start.saturating_sub(1).max(1));
        let top_a = (start / 2).min(start.saturating_sub(1));
        let top_b = start.saturating_sub(inset);
        let bot_a = (end + inset).min(axis - 1);
        let bot_b = (axis - inset).max(end).min(axis - 1);
        let top_lines = [top_a, top_b];
        let bot_lines = [bot_a, bot_b];

        let mut top_stats = Vec::with_capacity(2);
        for at in top_lines {
            if let Some(st) = self.sample_bar_line(vertical, at, excluded_screen_rects) {
                top_stats.push(st);
            }
        }
        let mut bot_stats = Vec::with_capacity(2);
        for at in bot_lines {
            if let Some(st) = self.sample_bar_line(vertical, at, excluded_screen_rects) {
                bot_stats.push(st);
            }
        }
        if top_stats.is_empty() || bot_stats.is_empty() {
            return self;
        }
        let all_out: Vec<BarLineStats> = top_stats.into_iter().chain(bot_stats).collect();
        // Pure black bars: >= 75% of unmasked pixels on every bar line are <= 12 (survives RTSS/Steam/Discord).
        let pure_bars = all_out.iter().all(|s| s.dark_count * 4 >= s.sample_count * 3);
        let bar_p15 = all_out.iter().map(|s| s.p15).min().unwrap_or(255);
        let bar_p75 = all_out.iter().map(|s| s.p75).max().unwrap_or(255);
        let flat_lifted_bars = bar_p75 <= 44 && bar_p75.saturating_sub(bar_p15) <= 12;
        if !pure_bars && !flat_lifted_bars {
            return self;
        }
        let bar_ceiling = if pure_bars { 12u8 } else { bar_p75 };
        let inside = [start + fitted / 4, start + fitted / 2, start + fitted * 3 / 4];
        let inside_distinct = inside
            .into_iter()
            .filter(|&at| {
                self.sample_bar_line(vertical, at, excluded_screen_rects)
                    .is_some_and(|st| {
                        if pure_bars {
                            st.dark_count * 10 < st.sample_count * 9
                                || st.p80 > bar_ceiling.saturating_add(16)
                                || st.mean > bar_ceiling.saturating_add(8)
                        } else {
                            st.p80 > bar_ceiling.saturating_add(14)
                                || st.mean > bar_ceiling.saturating_add(8)
                        }
                    })
            })
            .count()
            >= 2;
        if inside_distinct {
            let mut out = if vertical {
                self.crop(start as i32, 0, fitted as i32, h as i32)
            } else {
                self.crop(0, start as i32, w as i32, fitted as i32)
            };
            out.viewport_size = Some((out.width, out.height));
            out
        } else {
            self
        }
    }

    /// Returns `true` ONLY when BOTH bar bands (top & bottom for 16:10/4:3, or left & right for 21:9)
    /// clearly show bright non-overlay active game content — used by sticky `view_probe` hysteresis so
    /// dark loading / Nightfall / fade frames NEVER wipe a confirmed `hud_view` back to `None`!
    pub fn bars_have_bright_content(&self, excluded_screen_rects: &[(i32, i32, i32, i32)]) -> bool {
        let Some((vertical, start, end, _fitted)) = self.centered_16x9_axis() else {
            return false;
        };
        let axis = if vertical { self.width } else { self.height };
        let inset = (start / 6).clamp(2, 8).min(start.saturating_sub(1).max(1));
        let top_at = (start / 2).min(start.saturating_sub(1));
        let bot_at = (end + (axis - end) / 2).min(axis.saturating_sub(1)).max(end.min(axis - 1));
        let top_inner = start.saturating_sub(inset);
        let bot_inner = (end + inset).min(axis - 1);
        let band_bright = |lines: [u32; 2]| -> bool {
            lines.into_iter().any(|at| {
                self.sample_bar_line(vertical, at, excluded_screen_rects)
                    .is_some_and(|st| {
                        st.p50 > 46 || (st.p75 > 58 && st.p75.saturating_sub(st.p15) > 16)
                    })
            })
        };
        band_bright([top_at, top_inner]) && band_bright([bot_at, bot_inner])
    }

    fn centered_16x9_axis(&self) -> Option<(bool, u32, u32, u32)> {
        if !self.is_valid() {
            return None;
        }
        let (w, h) = (self.width, self.height);
        let fitted_w = (u64::from(h) * 16 + 4) / 9;
        let fitted_h = (u64::from(w) * 9 + 8) / 16;
        let vertical = (w as u64) > fitted_w + 8;
        let (axis, fitted) = if vertical {
            (w, fitted_w as u32)
        } else if (h as u64) > fitted_h + 8 {
            (h, fitted_h as u32)
        } else {
            return None;
        };
        let start = (axis - fitted) / 2;
        if start < 4 {
            return None;
        }
        let end = start + fitted;
        Some((vertical, start, end, fitted))
    }

    fn sample_bar_line(
        &self,
        vertical: bool,
        at: u32,
        excluded_screen_rects: &[(i32, i32, i32, i32)],
    ) -> Option<BarLineStats> {
        let length = if vertical { self.height } else { self.width };
        if length == 0 {
            return None;
        }
        const SAMPLES: u32 = 48;
        const PAD: i32 = 4;
        let mut vals = Vec::with_capacity(SAMPLES as usize);
        let mut dark_count = 0usize;
        let mut sum = 0u32;
        for i in 0..SAMPLES {
            let along = (length - 1) * (2 * i + 1) / (2 * SAMPLES);
            let (x, y) = if vertical { (at, along) } else { (along, at) };
            let sx = self.origin_x + x as i32;
            let sy = self.origin_y + y as i32;
            let excluded = excluded_screen_rects.iter().any(|&(rx, ry, rw, rh)| {
                rw > 0
                    && rh > 0
                    && sx >= rx - PAD
                    && sx < rx + rw + PAD
                    && sy >= ry - PAD
                    && sy < ry + rh + PAD
            });
            if excluded {
                continue;
            }
            let (b, g, r) = self.pixel_bgr(x, y);
            let v = b.max(g).max(r);
            if v <= 12 {
                dark_count += 1;
            }
            sum += u32::from(v);
            vals.push(v);
        }
        let n = vals.len();
        if n < 8 {
            return None;
        }
        vals.sort_unstable();
        Some(BarLineStats {
            sample_count: n,
            dark_count,
            p15: vals[n * 15 / 100],
            p50: vals[n / 2],
            p75: vals[(n * 75 / 100).min(n - 1)],
            p80: vals[(n * 80 / 100).min(n - 1)],
            mean: (sum / n as u32) as u8,
        })
    }

    #[inline]
    pub fn pixel_bgr(&self, x: u32, y: u32) -> (u8, u8, u8) {
        let idx = self.offset_bytes + (y as usize) * self.stride_bytes + (x as usize) * 4;
        (self.bgra[idx], self.bgra[idx + 1], self.bgra[idx + 2])
    }

    /// Zero-copy strided sub-view sharing the underlying `Arc<Vec<u8>>` buffer.
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if !self.is_valid() || w <= 0 || h <= 0 {
            return Frame::empty();
        }
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = x.saturating_add(w).clamp(0, self.width as i32) as u32;
        let y1 = y.saturating_add(h).clamp(0, self.height as i32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return Frame::empty();
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        let offset_bytes = self.offset_bytes + (y0 as usize) * self.stride_bytes + (x0 as usize) * 4;
        let viewport_size = self.viewport_size.or_else(|| {
            (ch == self.height && self.width > self.height).then_some((self.width, self.height))
        });
        Frame {
            width: cw,
            height: ch,
            bgra: Arc::clone(&self.bgra),
            stride_bytes: self.stride_bytes,
            offset_bytes,
            origin_x: self.origin_x + x0 as i32,
            origin_y: self.origin_y + y0 as i32,
            captured_at: self.captured_at,
            present_seq: self.present_seq,
            viewport_size,
        }
    }
}

