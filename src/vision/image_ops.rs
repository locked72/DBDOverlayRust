use std::sync::LazyLock;

use crate::capture::Frame;

#[derive(Debug, Clone, Default)]
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl GrayImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width * height) as usize],
        }
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> u8 {
        self.data[(y * self.width + x) as usize]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, v: u8) {
        self.data[(y * self.width + x) as usize] = v;
    }

    pub fn from_bgra(frame: &Frame) -> Self {
        let w = frame.width as usize;
        let mut data = vec![0u8; w * (frame.height as usize)];
        for (y, row) in frame.rows().enumerate() {
            let dst = &mut data[y * w..(y + 1) * w];
            for (d, px) in dst.iter_mut().zip(row.chunks_exact(4)) {
                // Exact OpenCV BGR2GRAY weights: 0.114*B + 0.587*G + 0.299*R
                *d = ((px[0] as u32 * 29 + px[1] as u32 * 150 + px[2] as u32 * 77) >> 8) as u8;
            }
        }
        Self {
            width: frame.width,
            height: frame.height,
            data,
        }
    }

    pub fn crop_into(&self, x: i32, y: i32, w: i32, h: i32, dst: &mut Self) {
        if w <= 0 || h <= 0 || self.width == 0 || self.height == 0 {
            dst.width = 0;
            dst.height = 0;
            dst.data.clear();
            return;
        }
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = x.saturating_add(w).clamp(0, self.width as i32) as u32;
        let y1 = y.saturating_add(h).clamp(0, self.height as i32) as u32;
        if x1 <= x0 || y1 <= y0 {
            dst.width = 0;
            dst.height = 0;
            dst.data.clear();
            return;
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        dst.width = cw;
        dst.height = ch;
        dst.data.resize((cw * ch) as usize, 0);
        for r in 0..ch {
            let s = ((y0 + r) * self.width + x0) as usize;
            let d = (r * cw) as usize;
            dst.data[d..d + cw as usize].copy_from_slice(&self.data[s..s + cw as usize]);
        }
    }

    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut out = Self::default();
        self.crop_into(x, y, w, h, &mut out);
        out
    }

    pub fn resize(&self, nw: u32, nh: u32) -> Self {
        if nw == 0 || nh == 0 || self.width == 0 || self.height == 0 {
            return Self::new(0, 0);
        }
        if nw == self.width && nh == self.height {
            return self.clone();
        }
        let mut out = vec![0u8; (nw * nh) as usize];
        let sx = self.width as f32 / nw as f32;
        let sy = self.height as f32 / nh as f32;
        for y in 0..nh {
            let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (self.height - 1) as f32);
            let y0 = fy.floor() as u32;
            let y1 = (y0 + 1).min(self.height - 1);
            let wy = fy - y0 as f32;
            for x in 0..nw {
                let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (self.width - 1) as f32);
                let x0 = fx.floor() as u32;
                let x1 = (x0 + 1).min(self.width - 1);
                let wx = fx - x0 as f32;
                let p00 = self.get(x0, y0) as f32;
                let p10 = self.get(x1, y0) as f32;
                let p01 = self.get(x0, y1) as f32;
                let p11 = self.get(x1, y1) as f32;
                let v = p00 * (1.0 - wx) * (1.0 - wy)
                    + p10 * wx * (1.0 - wy)
                    + p01 * (1.0 - wx) * wy
                    + p11 * wx * wy;
                out[(y * nw + x) as usize] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
        Self { width: nw, height: nh, data: out }
    }

    /// Fast 2x2 box-filter downsample for coarse-to-fine template pyramids.
    pub fn downsample_2x(&self) -> Self {
        let nw = (self.width / 2).max(1);
        let nh = (self.height / 2).max(1);
        if self.width < 2 || self.height < 2 {
            return self.resize(nw, nh);
        }
        let sw = self.width as usize;
        let mut out = vec![0u8; (nw * nh) as usize];
        for y in 0..nh as usize {
            let r0 = (y * 2) * sw;
            let r1 = r0 + sw;
            let dst = y * nw as usize;
            for x in 0..nw as usize {
                let sx = x * 2;
                let sum = u16::from(self.data[r0 + sx])
                    + u16::from(self.data[r0 + sx + 1])
                    + u16::from(self.data[r1 + sx])
                    + u16::from(self.data[r1 + sx + 1])
                    + 2;
                out[dst + x] = (sum >> 2) as u8;
            }
        }
        Self { width: nw, height: nh, data: out }
    }
}

/// 2D integral image of pixel values and squared pixel values for O(1) window variance in NCC.
#[derive(Default)]
pub struct GrayIntegral {
    pub width: usize,
    sum: Vec<u32>,
    sq: Vec<u64>,
}

impl GrayIntegral {
    pub fn fill_from_gray(&mut self, img: &GrayImage) {
        let w = img.width as usize;
        let h = img.height as usize;
        let stride = w + 1;
        let total = stride * (h + 1);
        self.width = w;
        self.sum.resize(total, 0);
        self.sq.resize(total, 0);
        self.sum[..stride].fill(0);
        self.sq[..stride].fill(0);
        for y in 0..h {
            let src_row = &img.data[y * w..(y + 1) * w];
            let prev_off = y * stride;
            let cur_off = (y + 1) * stride;
            self.sum[cur_off] = 0;
            self.sq[cur_off] = 0;
            let mut row_sum = 0u32;
            let mut row_sq = 0u64;
            for x in 0..w {
                let v = u32::from(src_row[x]);
                row_sum += v;
                row_sq += u64::from(v * v);
                self.sum[cur_off + x + 1] = self.sum[prev_off + x + 1] + row_sum;
                self.sq[cur_off + x + 1] = self.sq[prev_off + x + 1] + row_sq;
            }
        }
    }

    pub fn from_gray(img: &GrayImage) -> Self {
        let mut integral = Self::default();
        integral.fill_from_gray(img);
        integral
    }

    #[inline]
    pub fn window_var(&self, x: usize, y: usize, tw: usize, th: usize, inv_n: f64) -> f32 {
        let stride = self.width + 1;
        let top = y * stride;
        let bot = (y + th) * stride;
        let l = x;
        let r = x + tw;
        let s = (self.sum[bot + r] + self.sum[top + l] - self.sum[bot + l] - self.sum[top + r]) as f64;
        let q = (self.sq[bot + r] + self.sq[top + l] - self.sq[bot + l] - self.sq[top + r]) as f64;
        (q - s * s * inv_n).max(0.0) as f32
    }
}

/// OpenCV-compatible HSV conversion: H in [0..179], S in [0..255], V in [0..255]
#[inline]
pub fn bgr_to_hsv_cv(b: u8, g: u8, r: u8) -> (u8, u8, u8) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let diff = max - min;
    let v = max;
    if max == 0 || diff == 0 {
        return (0, 0, v);
    }
    let s = ((diff as u32 * 255) / max as u32) as u8;
    let d = diff as f32;
    let h_deg = if max == r {
        60.0 * ((g as f32 - b as f32) / d)
    } else if max == g {
        60.0 * (2.0 + (b as f32 - r as f32) / d)
    } else {
        60.0 * (4.0 + (r as f32 - g as f32) / d)
    };
    let h_deg = if h_deg < 0.0 { h_deg + 360.0 } else { h_deg };
    let h = ((h_deg * 0.5).round() as i32).clamp(0, 179) as u8;
    (h, s, v)
}

static LINEAR_SRGB: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|c| {
        let v = c as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
});

/// Fast sRGB -> approximate CIE Lab (L, a, b in float) for portrait comparison (AutoBloodWeb MatchState)
#[inline]
pub fn bgr_to_lab(b: u8, g: u8, r: u8) -> [f32; 3] {
    let linear = &*LINEAR_SRGB;
    let lr = linear[r as usize];
    let lg = linear[g as usize];
    let lb = linear[b as usize];
    let x = (lr * 0.4124564 + lg * 0.3575761 + lb * 0.1804375) / 0.95047;
    let y = lr * 0.2126729 + lg * 0.7151522 + lb * 0.0721750;
    let z = (lr * 0.0193339 + lg * 0.1191920 + lb * 0.9503041) / 1.08883;
    #[inline]
    fn f(t: f32) -> f32 {
        if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 }
    }
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// Precomputed zero-mean template for fast `cv2.TM_CCOEFF_NORMED`.
#[derive(Debug, Clone)]
pub struct NccTemplate {
    pub width: u32,
    pub height: u32,
    pub zero_mean: Vec<f32>,
    pub norm: f32,
}

impl NccTemplate {
    pub fn from_gray(img: &GrayImage) -> Option<Self> {
        let n = (img.width * img.height) as usize;
        if n == 0 {
            return None;
        }
        let sum: f64 = img.data.iter().map(|&v| v as f64).sum();
        let mean = (sum / n as f64) as f32;
        let mut zm = Vec::with_capacity(n);
        let mut sq = 0.0f64;
        for &v in &img.data {
            let d = v as f32 - mean;
            zm.push(d);
            sq += (d as f64) * (d as f64);
        }
        let norm = sq.sqrt() as f32;
        if norm < 1e-4 {
            return None;
        }
        Some(Self {
            width: img.width,
            height: img.height,
            zero_mean: zm,
            norm,
        })
    }

    pub fn from_png_bytes(bytes: &[u8]) -> Option<Self> {
        let img = image::load_from_memory(bytes).ok()?.to_luma8();
        let g = GrayImage {
            width: img.width(),
            height: img.height(),
            data: img.into_raw(),
        };
        Self::from_gray(&g)
    }

    pub fn from_png_path(path: &std::path::Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        Self::from_png_bytes(&bytes)
    }
}

#[inline]
fn ncc_dot_8lane(haystack: &[u8], hw: usize, x: usize, y: usize, tpl: &NccTemplate) -> f32 {
    let tw = tpl.width as usize;
    let th = tpl.height as usize;
    let mut acc = [0.0f32; 8];
    let mut tail = 0.0f32;
    let chunks = tw / 8;
    let rem_start = chunks * 8;
    let mut ti = 0usize;
    for ty in 0..th {
        let row_off = (y + ty) * hw + x;
        let row = &haystack[row_off..row_off + tw];
        let trow = &tpl.zero_mean[ti..ti + tw];
        for c in 0..chunks {
            let k = c * 8;
            acc[0] += f32::from(row[k]) * trow[k];
            acc[1] += f32::from(row[k + 1]) * trow[k + 1];
            acc[2] += f32::from(row[k + 2]) * trow[k + 2];
            acc[3] += f32::from(row[k + 3]) * trow[k + 3];
            acc[4] += f32::from(row[k + 4]) * trow[k + 4];
            acc[5] += f32::from(row[k + 5]) * trow[k + 5];
            acc[6] += f32::from(row[k + 6]) * trow[k + 6];
            acc[7] += f32::from(row[k + 7]) * trow[k + 7];
        }
        for tx in rem_start..tw {
            tail += f32::from(row[tx]) * trow[tx];
        }
        ti += tw;
    }
    ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7])) + tail
}

/// Exact sliding-window `cv2.TM_CCOEFF_NORMED` over `[x0..=x1] x [y0..=y1]` using a prebuilt integral image.
pub fn match_template_ncc_roi(
    haystack: &GrayImage,
    integral: &GrayIntegral,
    tpl: &NccTemplate,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    step: u32,
) -> (f32, u32, u32) {
    if haystack.width < tpl.width || haystack.height < tpl.height || tpl.width == 0 || tpl.height == 0 {
        return (-1.0, 0, 0);
    }
    let step = step.max(1);
    let max_x = haystack.width - tpl.width;
    let max_y = haystack.height - tpl.height;
    let x0 = x0.min(max_x);
    let y0 = y0.min(max_y);
    let x1 = x1.min(max_x);
    let y1 = y1.min(max_y);
    let tw = tpl.width as usize;
    let th = tpl.height as usize;
    let hw = haystack.width as usize;
    let inv_n = 1.0 / (tw * th) as f64;
    let inv_norm = 1.0 / tpl.norm;

    let mut best_score = -1.0f32;
    let mut best_x = x0;
    let mut best_y = y0;

    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let var = integral.window_var(x as usize, y as usize, tw, th, inv_n);
            if var > 1e-4 {
                let dot = ncc_dot_8lane(&haystack.data, hw, x as usize, y as usize, tpl);
                let score = dot * inv_norm / var.sqrt();
                if score > best_score {
                    best_score = score;
                    best_x = x;
                    best_y = y;
                }
            }
            x += step;
        }
        y += step;
    }

    // Refine around best if step > 1
    if step > 1 && best_score > 0.35 {
        let rx0 = best_x.saturating_sub(step).max(x0);
        let ry0 = best_y.saturating_sub(step).max(y0);
        let rx1 = (best_x + step).min(x1);
        let ry1 = (best_y + step).min(y1);
        for yy in ry0..=ry1 {
            for xx in rx0..=rx1 {
                let var = integral.window_var(xx as usize, yy as usize, tw, th, inv_n);
                if var > 1e-4 {
                    let dot = ncc_dot_8lane(&haystack.data, hw, xx as usize, yy as usize, tpl);
                    let score = dot * inv_norm / var.sqrt();
                    if score > best_score {
                        best_score = score;
                        best_x = xx;
                        best_y = yy;
                    }
                }
            }
        }
    }

    (best_score, best_x, best_y)
}

/// Returns up to `max_peaks` non-overlapping local peaks with score >= `min_score` for coarse-to-fine pyramid search.
pub fn match_template_ncc_top_k(
    haystack: &GrayImage,
    integral: &GrayIntegral,
    tpl: &NccTemplate,
    step: u32,
    min_score: f32,
    max_peaks: usize,
) -> Vec<(f32, u32, u32)> {
    let mut peaks: Vec<(f32, u32, u32)> = Vec::with_capacity(max_peaks);
    if haystack.width < tpl.width || haystack.height < tpl.height || tpl.width == 0 || tpl.height == 0 || max_peaks == 0 {
        return peaks;
    }
    let step = step.max(1);
    let max_x = haystack.width - tpl.width;
    let max_y = haystack.height - tpl.height;
    let tw = tpl.width as usize;
    let th = tpl.height as usize;
    let hw = haystack.width as usize;
    let inv_n = 1.0 / (tw * th) as f64;
    let inv_norm = 1.0 / tpl.norm;
    let nms_r = (tpl.width / 3).max(4);

    let mut y = 0u32;
    while y <= max_y {
        let mut x = 0u32;
        while x <= max_x {
            let var = integral.window_var(x as usize, y as usize, tw, th, inv_n);
            if var > 1e-4 {
                let dot = ncc_dot_8lane(&haystack.data, hw, x as usize, y as usize, tpl);
                let score = dot * inv_norm / var.sqrt();
                if score >= min_score {
                    if let Some(existing) = peaks.iter_mut().find(|(_, px, py)| {
                        px.abs_diff(x) <= nms_r && py.abs_diff(y) <= nms_r
                    }) {
                        if score > existing.0 {
                            *existing = (score, x, y);
                        }
                    } else if peaks.len() < max_peaks {
                        peaks.push((score, x, y));
                    } else if let Some((min_i, &(min_s, _, _))) = peaks
                        .iter()
                        .enumerate()
                        .min_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
                    {
                        if score > min_s {
                            peaks[min_i] = (score, x, y);
                        }
                    }
                }
            }
            x += step;
        }
        y += step;
    }
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks
}

/// Exact sliding-window `cv2.TM_CCOEFF_NORMED` returning `(best_score, best_x, best_y)`.
pub fn match_template_ncc(haystack: &GrayImage, tpl: &NccTemplate, step: u32) -> (f32, u32, u32) {
    let mut integral = GrayIntegral::default();
    match_template_ncc_with_scratch(haystack, &mut integral, tpl, step)
}

/// Exact sliding-window `cv2.TM_CCOEFF_NORMED` reusing a caller-owned `GrayIntegral` buffer.
pub fn match_template_ncc_with_scratch(
    haystack: &GrayImage,
    integral: &mut GrayIntegral,
    tpl: &NccTemplate,
    step: u32,
) -> (f32, u32, u32) {
    if haystack.width < tpl.width || haystack.height < tpl.height || tpl.width == 0 || tpl.height == 0 {
        return (-1.0, 0, 0);
    }
    integral.fill_from_gray(haystack);
    match_template_ncc_roi(
        haystack,
        integral,
        tpl,
        0,
        0,
        haystack.width - tpl.width,
        haystack.height - tpl.height,
        step,
    )
}

#[derive(Debug, Clone)]
pub struct ConnectedComp {
    pub min_x: u32,
    pub min_y: u32,
    pub max_x: u32,
    pub max_y: u32,
    pub area: u32,
    pub cx: f32,
    pub cy: f32,
}

impl ConnectedComp {
    pub fn width(&self) -> u32 {
        self.max_x - self.min_x + 1
    }
    pub fn height(&self) -> u32 {
        self.max_y - self.min_y + 1
    }
}

pub fn connected_components(mask: &[u8], width: u32, height: u32) -> Vec<ConnectedComp> {
    let mut visited = Vec::new();
    let mut stack = Vec::new();
    let mut comps = Vec::new();
    connected_components_into(mask, width, height, &mut visited, &mut stack, &mut comps);
    comps
}

pub fn connected_components_into(
    mask: &[u8],
    width: u32,
    height: u32,
    visited: &mut Vec<bool>,
    stack: &mut Vec<(usize, usize)>,
    comps: &mut Vec<ConnectedComp>,
) {
    let w = width as usize;
    let h = height as usize;
    visited.clear();
    visited.resize(w * h, false);
    stack.clear();
    if stack.capacity() < 256 {
        stack.reserve(256 - stack.capacity());
    }
    comps.clear();

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if mask[idx] == 0 || visited[idx] {
                continue;
            }
            visited[idx] = true;
            stack.clear();
            stack.push((x, y));
            let mut min_x = x;
            let mut max_x = x;
            let mut min_y = y;
            let mut max_y = y;
            let mut sum_x = 0u64;
            let mut sum_y = 0u64;
            let mut area = 0u32;

            while let Some((px, py)) = stack.pop() {
                area += 1;
                sum_x += px as u64;
                sum_y += py as u64;
                min_x = min_x.min(px);
                max_x = max_x.max(px);
                min_y = min_y.min(py);
                max_y = max_y.max(py);

                let ny0 = py.saturating_sub(1);
                let ny1 = (py + 1).min(h - 1);
                let nx0 = px.saturating_sub(1);
                let nx1 = (px + 1).min(w - 1);
                for ny in ny0..=ny1 {
                    for nx in nx0..=nx1 {
                        let nidx = ny * w + nx;
                        if mask[nidx] != 0 && !visited[nidx] {
                            visited[nidx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }

            comps.push(ConnectedComp {
                min_x: min_x as u32,
                min_y: min_y as u32,
                max_x: max_x as u32,
                max_y: max_y as u32,
                area,
                cx: sum_x as f32 / area as f32,
                cy: sum_y as f32 / area as f32,
            });
        }
    }
}

/// Resize BGRA frame into a reusable destination buffer (`nw * nh * 4` bytes) with fixed-point
/// LUT bilinear interpolation. Returns `false` if inputs are empty/invalid.
pub fn resize_bgra_into(frame: &Frame, nw: u32, nh: u32, out: &mut Vec<u8>) -> bool {
    if nw == 0 || nh == 0 || !frame.is_valid() {
        out.clear();
        return false;
    }
    let need = (nw as usize) * (nh as usize) * 4;
    out.resize(need, 0);
    if nw == frame.width && nh == frame.height {
        let row_bytes = (nw * 4) as usize;
        for (y, row) in frame.rows().enumerate() {
            let dst = y * row_bytes;
            out[dst..dst + row_bytes].copy_from_slice(&row[..row_bytes]);
        }
        return true;
    }
    let sx = frame.width as f32 / nw as f32;
    let sy = frame.height as f32 / nh as f32;
    let max_x = (frame.width - 1) as f32;
    let max_y = (frame.height - 1) as f32;
    let mut stack_lut = [(0usize, 0usize, 0u32, 0u32); 256];
    let mut heap_lut = Vec::new();
    let x_lut: &mut [(usize, usize, u32, u32)] = if (nw as usize) <= stack_lut.len() {
        &mut stack_lut[..nw as usize]
    } else {
        heap_lut.resize(nw as usize, (0, 0, 0, 0));
        &mut heap_lut[..]
    };
    for (x, entry) in x_lut.iter_mut().enumerate() {
        let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, max_x);
        let x0 = fx.floor() as u32;
        let x1 = (x0 + 1).min(frame.width - 1);
        let wx = ((fx - x0 as f32) * 256.0).round() as u32;
        *entry = ((x0 * 4) as usize, (x1 * 4) as usize, 256 - wx, wx);
    }
    for y in 0..nh {
        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, max_y);
        let y0 = fy.floor() as u32;
        let y1 = (y0 + 1).min(frame.height - 1);
        let wy = ((fy - y0 as f32) * 256.0).round() as u32;
        let inv_wy = 256 - wy;
        let row0 = frame.row_bytes(y0);
        let row1 = frame.row_bytes(y1);
        let dst_row = (y * nw * 4) as usize;
        for (x, &(i00, i10, inv_wx, wx)) in x_lut.iter().enumerate() {
            let w00 = inv_wx * inv_wy;
            let w10 = wx * inv_wy;
            let w01 = inv_wx * wy;
            let w11 = wx * wy;
            let dst = dst_row + x * 4;
            for c in 0..4 {
                let v = u32::from(row0[i00 + c]) * w00
                    + u32::from(row0[i10 + c]) * w10
                    + u32::from(row1[i00 + c]) * w01
                    + u32::from(row1[i10 + c]) * w11
                    + 32768;
                out[dst + c] = (v >> 16) as u8;
            }
        }
    }
    true
}

/// Resize BGRA frame with fixed-point LUT bilinear interpolation.
pub fn resize_bgra(frame: &Frame, nw: u32, nh: u32) -> Frame {
    if nw == 0 || nh == 0 || !frame.is_valid() {
        return Frame::empty();
    }
    if nw == frame.width && nh == frame.height {
        return frame.clone();
    }
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    if !resize_bgra_into(frame, nw, nh, &mut out) {
        return Frame::empty();
    }
    Frame::from_bgra_at(
        nw,
        nh,
        out,
        frame.origin_x,
        frame.origin_y,
        frame.captured_at,
    )
}

