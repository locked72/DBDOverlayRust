use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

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
}

impl Frame {
    pub fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            bgra: Arc::new(Vec::new()),
            stride_bytes: 0,
            offset_bytes: 0,
            origin_x: 0,
            origin_y: 0,
            captured_at: Instant::now(),
            present_seq: 0,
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
        }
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
            self.crop(0, top as i32, self.width as i32, active_h as i32)
        } else {
            self
        }
    }

    /// Remove centered 16:9 bars only when the pixels support that geometry.
    /// Resilient to ReShade Levels/Gamma/Curves presets that lift black bars slightly above 10.
    /// The returned view retains its desktop origin and capture timestamp.
    pub fn into_game_view(self) -> Self {
        if !self.is_valid() {
            return self;
        }
        let (w, h) = (self.width, self.height);
        let fitted_w = (u64::from(h) * 16 + 4) / 9;
        let fitted_h = (u64::from(w) * 9 + 8) / 16;
        let vertical = (w as u64) > fitted_w + 8;
        let (axis, length, fitted) = if vertical {
            (w, h, fitted_w as u32)
        } else if (h as u64) > fitted_h + 8 {
            (h, w, fitted_h as u32)
        } else {
            return self;
        };
        let start = (axis - fitted) / 2;
        let end = start + fitted;
        let sample_line = |at: u32| -> (usize, u8, u8, u8) {
            let mut dark_pure = 0usize;
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            let mut sum = 0u32;
            for i in 0..24 {
                let along = (length - 1) * (2 * i + 1) / 48;
                let (x, y) = if vertical { (at, along) } else { (along, at) };
                let (b, g, r) = self.pixel_bgr(x, y);
                let v = b.max(g).max(r);
                if v <= 10 {
                    dark_pure += 1;
                }
                min_v = min_v.min(v);
                max_v = max_v.max(v);
                sum += u32::from(v);
            }
            (dark_pure, min_v, max_v, (sum / 24) as u8)
        };
        let outside = [start / 2, start - 2, end + 1, axis - 2];
        let inside = [start + fitted / 4, start + fitted / 2, start + fitted * 3 / 4];
        let out_samples: Vec<_> = outside.into_iter().map(sample_line).collect();
        let pure_bars = out_samples.iter().all(|&(dp, _, _, _)| dp >= 22);
        let out_min = out_samples.iter().map(|s| s.1).min().unwrap_or(255);
        let out_max = out_samples.iter().map(|s| s.2).max().unwrap_or(255);
        let flat_lifted_bars = out_max <= 42 && out_max.saturating_sub(out_min) <= 10;
        let inside_distinct = inside
            .into_iter()
            .filter(|&at| {
                let (dp, _, imax, imean) = sample_line(at);
                if pure_bars {
                    dp < 22
                } else {
                    imax > out_max.saturating_add(16) || imean > out_max.saturating_add(10)
                }
            })
            .count() >= 2;
        if (pure_bars || flat_lifted_bars) && inside_distinct {
            if vertical {
                self.crop(start as i32, 0, fitted as i32, h as i32)
            } else {
                self.crop(0, start as i32, w as i32, fitted as i32)
            }
        } else {
            self
        }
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
        }
    }
}

