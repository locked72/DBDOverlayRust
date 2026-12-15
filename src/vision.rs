use std::sync::LazyLock;

use crate::capture::Frame;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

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

    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Self {
        if w <= 0 || h <= 0 || self.width == 0 || self.height == 0 {
            return Self::new(0, 0);
        }
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = x.saturating_add(w).clamp(0, self.width as i32) as u32;
        let y1 = y.saturating_add(h).clamp(0, self.height as i32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return Self::new(0, 0);
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        let mut out = vec![0u8; (cw * ch) as usize];
        for r in 0..ch {
            let s = ((y0 + r) * self.width + x0) as usize;
            let d = (r * cw) as usize;
            out[d..d + cw as usize].copy_from_slice(&self.data[s..s + cw as usize]);
        }
        Self { width: cw, height: ch, data: out }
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
pub struct GrayIntegral {
    pub width: usize,
    sum: Vec<u32>,
    sq: Vec<u64>,
}

impl GrayIntegral {
    pub fn from_gray(img: &GrayImage) -> Self {
        let w = img.width as usize;
        let h = img.height as usize;
        let stride = w + 1;
        let mut sum = vec![0u32; stride * (h + 1)];
        let mut sq = vec![0u64; stride * (h + 1)];
        for y in 0..h {
            let src_row = &img.data[y * w..(y + 1) * w];
            let prev_off = y * stride;
            let cur_off = (y + 1) * stride;
            let mut row_sum = 0u32;
            let mut row_sq = 0u64;
            for x in 0..w {
                let v = u32::from(src_row[x]);
                row_sum += v;
                row_sq += u64::from(v * v);
                sum[cur_off + x + 1] = sum[prev_off + x + 1] + row_sum;
                sq[cur_off + x + 1] = sq[prev_off + x + 1] + row_sq;
            }
        }
        Self { width: w, sum, sq }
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
    if haystack.width < tpl.width || haystack.height < tpl.height || tpl.width == 0 || tpl.height == 0 {
        return (-1.0, 0, 0);
    }
    let integral = GrayIntegral::from_gray(haystack);
    match_template_ncc_roi(
        haystack,
        &integral,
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
    let w = width as usize;
    let h = height as usize;
    let mut visited = vec![false; w * h];
    let mut stack = Vec::with_capacity(256);
    let mut comps = Vec::new();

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
    comps
}

/// Resize BGRA frame with fixed-point LUT bilinear interpolation.
pub fn resize_bgra(frame: &Frame, nw: u32, nh: u32) -> Frame {
    if nw == 0 || nh == 0 || !frame.is_valid() {
        return Frame::empty();
    }
    if nw == frame.width && nh == frame.height {
        return frame.clone();
    }
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    let sx = frame.width as f32 / nw as f32;
    let sy = frame.height as f32 / nh as f32;
    let max_x = (frame.width - 1) as f32;
    let max_y = (frame.height - 1) as f32;
    let mut x_lut = Vec::with_capacity(nw as usize);
    for x in 0..nw {
        let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, max_x);
        let x0 = fx.floor() as u32;
        let x1 = (x0 + 1).min(frame.width - 1);
        let wx = ((fx - x0 as f32) * 256.0).round() as u32;
        x_lut.push(((x0 * 4) as usize, (x1 * 4) as usize, 256 - wx, wx));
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
    Frame::from_bgra_at(
        nw,
        nh,
        out,
        frame.origin_x,
        frame.origin_y,
        frame.captured_at,
    )
}

/// Native WinRT Windows.Media.Ocr
/// - Loads ALL installed Windows OCR language packs via `OcrEngine::AvailableRecognizerLanguages()`
///   (supports English, Russian, German, French, Spanish, Polish, etc. seamlessly!)
/// - Forces opaque alpha = 255 on BGRA buffers (fixes blank transparent frames from GDI GetDIBits!)
/// - Runs dual-pass OCR on DBD map title ROIs: high-contrast white-text mask (for noisy 3D backgrounds) + raw BGRA!
pub struct OcrLine {
    pub text: String,
    pub bounds: (f32, f32, f32, f32), // left, top, right, bottom in frame pixels
}

pub struct WinOcr {
    engines: Vec<(String, OcrEngine)>,
    max_dim: u32,
    // COM init/uninit must be paired on the same thread.
    apartment: Option<std::marker::PhantomData<std::rc::Rc<()>>>,
}

impl Drop for WinOcr {
    fn drop(&mut self) {
        self.engines.clear();
        if self.apartment.is_some() {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Keeps the Windows process-wide Multi-Threaded Apartment (MTA) pinned alive for the lifetime of
/// the process via `CoIncrementMTAUsage()`.
///
/// `windows-rs` caches WinRT activation factories (`IOcrEngineStatics`, `ILanguageFactory`,
/// `IGraphicsCaptureItemInterop`, etc.) in process-wide static `FactoryCache` slots. Without this
/// pin, dropping the last worker thread's `CoInitializeEx(COINIT_MULTITHREADED)` / `RoInitialize`
/// drops the process MTA refcount to 0, unloading `Windows.Media.Ocr.dll` and leaving dangling
/// vtable pointers that crash the next WinRT call with `0xc0000005` (`STATUS_ACCESS_VIOLATION`).
pub(crate) fn ensure_process_mta() {
    static PIN: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    PIN.get_or_init(|| {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
    });
}

impl WinOcr {
    pub fn new() -> Self {
        ensure_process_mta();
        // Ensure COM/WinRT MTA is explicitly initialized on whichever thread constructs WinOcr
        let apartment = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            ).is_ok().then_some(std::marker::PhantomData)
        };
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2400).clamp(512, 2400);
        let mut engines: Vec<(String, OcrEngine)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        // 1. Dynamically enumerate ALL installed Windows OCR language packs (RU & EN prioritized first).
        if let Ok(avail) = OcrEngine::AvailableRecognizerLanguages() {
            let mut langs: Vec<(u8, String, Language)> = Vec::new();
            for lang in avail {
                let tag = lang.LanguageTag().map(|s| s.to_string()).unwrap_or_default();
                let low = tag.to_ascii_lowercase();
                let prio = if low.starts_with("ru") {
                    0
                } else if low.starts_with("en") {
                    1
                } else {
                    2
                };
                langs.push((prio, tag, lang));
            }
            langs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, tag, lang) in langs {
                if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                    let actual_tag = eng
                        .RecognizerLanguage()
                        .and_then(|l| l.LanguageTag())
                        .map(|s| s.to_string())
                        .unwrap_or(tag);
                    if seen.insert(actual_tag.to_ascii_lowercase()) {
                        engines.push((actual_tag, eng));
                    }
                }
            }
        }

        // 2. Curated fallback probe list if AvailableRecognizerLanguages returned empty/partial results.
        if engines.is_empty() {
            let all_tags = [
                "ru", "ru-RU", "en-US", "en-GB", "de-DE", "fr-FR", "es-ES", "es-MX",
                "it-IT", "pl-PL", "pt-BR", "tr-TR", "uk-UA", "th-TH", "ja", "ko", "zh-Hans-CN", "zh-Hant-TW",
            ];
            for tag in all_tags {
                if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(tag)) {
                    if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                        if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                            let actual_tag = eng
                                .RecognizerLanguage()
                                .and_then(|l| l.LanguageTag())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|_| tag.to_string());
                            if seen.insert(actual_tag.to_ascii_lowercase()) {
                                engines.push((actual_tag, eng));
                            }
                        }
                    }
                }
            }
        }
        if let Ok(eng) = OcrEngine::TryCreateFromUserProfileLanguages() {
            let actual_tag = eng
                .RecognizerLanguage()
                .and_then(|l| l.LanguageTag())
                .map(|s| s.to_string())
                .unwrap_or_else(|_| "user-profile".to_string());
            if seen.insert(actual_tag.to_ascii_lowercase()) {
                engines.push((actual_tag, eng));
            }
        }

        Self { engines, max_dim, apartment }
    }

    pub fn installed_languages(&self) -> Vec<String> {
        self.engines.iter().map(|(t, _)| t.clone()).collect()
    }

    /// `lang_mode`: 0 = All installed (RU+EN+...), 1 = RU + EN only, 2 = EN only, 3 = RU only
    pub fn recognize_frame_with_mode(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        if self.engines.is_empty() || !frame.is_valid() {
            return Vec::new();
        }
        let selected: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| {
                let l = tag.to_ascii_lowercase();
                match lang_mode {
                    1 => l.starts_with("ru") || l.starts_with("en"),
                    2 => l.starts_with("en"),
                    3 => l.starts_with("ru"),
                    _ => true,
                }
            })
            .map(|(_, e)| e)
            .collect();
        let active: Vec<&OcrEngine> = if selected.is_empty() {
            self.engines.iter().map(|(_, e)| e).collect()
        } else {
            selected
        };

        let mut lines = Vec::new();
        // Pass 1: High-contrast white-text isolation mask (already opaque alpha=255, upscaled 1.5x if small,
        // and clamped proportionally to `OcrEngine::MaxImageDimension` so 4K / 32:9 ROIs never fail WinRT!).
        let mask_frame = Self::build_white_text_mask(frame, self.max_dim);
        if let Some(sb_mask) = Self::frame_to_software_bitmap(&mask_frame, true) {
            Self::run_engines(&active, &sb_mask, &mut lines);
        }
        // Pass 2: Raw opaque BGRA (upscaled 1.5x when tiny <90px, downscaled if > max_dim)
        let desired_raw = if frame.height > 0 && frame.height < 90 { 1.5f32 } else { 1.0f32 };
        let (resized_raw, _) = Self::scale_frame_bounded(frame, desired_raw, self.max_dim);
        let raw_pass = resized_raw.as_ref().unwrap_or(frame);
        if let Some(sb_raw) = Self::frame_to_software_bitmap(raw_pass, false) {
            Self::run_engines(&active, &sb_raw, &mut lines);
        }
        lines
    }

    pub fn recognize_frame(&self, frame: &Frame) -> Vec<String> {
        self.recognize_frame_with_mode(frame, 0)
    }

    /// Single-pass OCR on a pre-binarized high-contrast frame (black ink on white paper, opaque alpha=255).
    /// Skips redundant `build_white_text_mask` pass (2x faster for enhanced HUD/Tab nickname strips).
    pub fn recognize_prepared_with_mode(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        if self.engines.is_empty() || !frame.is_valid() {
            return Vec::new();
        }
        let selected: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| {
                let l = tag.to_ascii_lowercase();
                match lang_mode {
                    1 => l.starts_with("ru") || l.starts_with("en"),
                    2 => l.starts_with("en"),
                    3 => l.starts_with("ru"),
                    _ => true,
                }
            })
            .map(|(_, e)| e)
            .collect();
        let active: Vec<&OcrEngine> = if selected.is_empty() {
            self.engines.iter().map(|(_, e)| e).collect()
        } else {
            selected
        };
        let mut lines = Vec::new();
        let (resized, _) = Self::scale_frame_bounded(frame, 1.0, self.max_dim);
        let src = resized.as_ref().unwrap_or(frame);
        if let Some(sb) = Self::frame_to_software_bitmap(src, true) {
            Self::run_engines(&active, &sb, &mut lines);
        }
        lines
    }

    /// Keep each engine's lines separate so callers can match spatially related text.
    /// Runs both Pass 1 (upscaled high-contrast mask, resilient to ReShade/small HUD) and
    /// Pass 2 (raw opaque BGRA) so thin colored/white notifications always read reliably!
    pub fn recognize_positioned(&self, frame: &Frame, ru_en: bool) -> Vec<Vec<OcrLine>> {
        self.recognize_positioned_until(frame, ru_en, |_| false)
    }

    /// Runs positioned WinRT OCR engine-by-engine (RU & EN prioritized first, then all remaining
    /// installed language packs) across Pass 1 (high-contrast text mask) and Pass 2 (raw opaque BGRA),
    /// stopping IMMEDIATELY as soon as `on_page` returns `true` (~50-75% less OCR CPU on hits!).
    pub fn recognize_positioned_until<F>(
        &self,
        frame: &Frame,
        ru_en: bool,
        mut on_page: F,
    ) -> Vec<Vec<OcrLine>>
    where
        F: FnMut(&[OcrLine]) -> bool,
    {
        if !frame.is_valid() {
            return Vec::new();
        }
        let is_ru_en = |tag: &str| {
            let low = tag.to_ascii_lowercase();
            low.starts_with("ru") || low.starts_with("en")
        };
        let limited = ru_en && self.engines.iter().any(|(tag, _)| is_ru_en(tag));
        let active: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| !limited || is_ru_en(tag))
            .map(|(_, e)| e)
            .collect();
        if active.is_empty() {
            return Vec::new();
        }

        let mut pages = Vec::new();
        let mut read_bitmap = |sb: &SoftwareBitmap, inv_scale: f32, out: &mut Vec<Vec<OcrLine>>| -> bool {
            for engine in &active {
                let Ok(op) = engine.RecognizeAsync(sb) else { continue };
                let Ok(res) = op.get() else { continue };
                let Ok(lines) = res.Lines() else { continue };
                let Ok(count) = lines.Size() else { continue };
                let mut page = Vec::new();
                for i in 0..count {
                    let Ok(line) = lines.GetAt(i) else { continue };
                    let (Ok(text), Ok(words)) = (line.Text(), line.Words()) else { continue };
                    let mut bounds = (f32::INFINITY, f32::INFINITY, 0.0_f32, 0.0_f32);
                    for j in 0..words.Size().unwrap_or(0) {
                        if let Ok(rect) = words.GetAt(j).and_then(|word| word.BoundingRect()) {
                            bounds.0 = bounds.0.min(rect.X * inv_scale);
                            bounds.1 = bounds.1.min(rect.Y * inv_scale);
                            bounds.2 = bounds.2.max((rect.X + rect.Width) * inv_scale);
                            bounds.3 = bounds.3.max((rect.Y + rect.Height) * inv_scale);
                        }
                    }
                    if bounds.0 < bounds.2 && bounds.1 < bounds.3 {
                        page.push(OcrLine { text: text.to_string(), bounds });
                    }
                }
                if !page.is_empty() {
                    let stop = on_page(&page);
                    out.push(page);
                    if stop {
                        return true;
                    }
                }
            }
            false
        };

        // Pass 1: Crisp high-contrast bright/red text mask (1.5x upscaled when compact, bounded to max_dim)
        let (mask_frame, mask_scale) = Self::build_text_mask_with_scale(frame, true, self.max_dim);
        if let Some(sb_mask) = Self::frame_to_software_bitmap(&mask_frame, true) {
            if read_bitmap(&sb_mask, 1.0 / mask_scale, &mut pages) {
                return pages;
            }
        }
        // Pass 2: Raw opaque BGRA (upscaled 1.5x if small, downscaled if exceeding max_dim)
        let desired_raw = if frame.height > 0 && frame.height < 420 { 1.5f32 } else { 1.0f32 };
        let (resized_raw, raw_scale) = Self::scale_frame_bounded(frame, desired_raw, self.max_dim);
        let raw_frame = resized_raw.as_ref().unwrap_or(frame);
        if let Some(sb_raw) = Self::frame_to_software_bitmap(raw_frame, false) {
            let _ = read_bitmap(&sb_raw, 1.0 / raw_scale, &mut pages);
        }
        pages
    }

    fn run_engines(engines: &[&OcrEngine], sb: &SoftwareBitmap, out: &mut Vec<String>) {
        for eng in engines {
            if let Ok(op) = eng.RecognizeAsync(sb) {
                if let Ok(res) = op.get() {
                    let mut pushed_any = false;
                    // Iterate real WinRT OcrLine entries so 2-line DBD banners stay split per-line
                    // (critical for Levenshtein typo tolerance on map titles and endgame buttons!)
                    if let Ok(ocr_lines) = res.Lines() {
                        if let Ok(n) = ocr_lines.Size() {
                            for i in 0..n {
                                if let Ok(line) = ocr_lines.GetAt(i) {
                                    if let Ok(txt) = line.Text() {
                                        let p = txt.to_string().trim().to_string();
                                        if p.chars().count() >= 2 {
                                            pushed_any = true;
                                            if !out.contains(&p) {
                                                out.push(p);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !pushed_any {
                        if let Ok(txt) = res.Text() {
                            let s = txt.to_string();
                            for part in s.lines() {
                                let p = part.trim().to_string();
                                if p.chars().count() >= 2 && !out.contains(&p) {
                                    out.push(p);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Computes a uniform scale clamped so neither output dimension exceeds `max_dim`
    /// (`OcrEngine::MaxImageDimension`, typically 2400px). Prevents silent WinRT OCR failures on 4K/32:9.
    fn clamp_ocr_scale(w: u32, h: u32, desired_scale: f32, max_dim: u32) -> f32 {
        let max_s_w = max_dim as f32 / w.max(1) as f32;
        let max_s_h = max_dim as f32 / h.max(1) as f32;
        desired_scale.min(max_s_w).min(max_s_h).max(0.01)
    }

    fn scale_frame_bounded(frame: &Frame, desired_scale: f32, max_dim: u32) -> (Option<Frame>, f32) {
        let eff = Self::clamp_ocr_scale(frame.width, frame.height, desired_scale, max_dim);
        if (eff - 1.0).abs() <= 0.015 && frame.width <= max_dim && frame.height <= max_dim {
            return (None, 1.0);
        }
        let nw = ((frame.width as f32 * eff).round() as u32).clamp(1, max_dim);
        let nh = ((frame.height as f32 * eff).round() as u32).clamp(1, max_dim);
        let actual_scale = nw as f32 / frame.width.max(1) as f32;
        (Some(resize_bgra(frame, nw, nh)), actual_scale)
    }

    /// Isolates crisp white/light-gray (and optionally red status) DBD text glyphs as black ink on pure white.
    /// ReShade-resilient: widens chroma tolerance for warm/cool LUTs and upscales compact ROIs 1.5x.
    fn build_white_text_mask(frame: &Frame, max_dim: u32) -> Frame {
        Self::build_text_mask_with_scale(frame, false, max_dim).0
    }

    fn build_text_mask_with_scale(frame: &Frame, include_red_headers: bool, max_dim: u32) -> (Frame, f32) {
        let upscale = frame.height > 0 && frame.height < if include_red_headers { 380 } else { 90 };
        let desired = if upscale { 1.5f32 } else { 1.0f32 };
        let (resized, scale) = Self::scale_frame_bounded(frame, desired, max_dim);
        let src = resized.as_ref().unwrap_or(frame);
        let dw = src.width as usize;
        let dh = src.height as usize;
        let mut out = vec![255u8; dw * dh * 4];
        for y in 0..dh {
            let srow = src.row_bytes(y as u32);
            let drow = y * dw;
            for x in 0..dw {
                let si = x * 4;
                let b = srow[si];
                let g = srow[si + 1];
                let r = srow[si + 2];
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                // Widened chroma (<= 75) keeps white text crisp under warm/cool ReShade LUTs without pulling fog!
                let is_white_text = min_c >= 145 && (max_c - min_c) <= 75;
                let is_red_header = include_red_headers
                    && r >= 135
                    && r.saturating_sub(g.max(b)) >= 45
                    && g <= 130
                    && b <= 130;
                let v = if is_white_text || is_red_header { 0u8 } else { 255u8 };
                let di = (drow + x) * 4;
                out[di] = v;
                out[di + 1] = v;
                out[di + 2] = v;
                out[di + 3] = 255;
            }
        }
        (
            Frame::from_bgra_at(
                dw as u32,
                dh as u32,
                out,
                frame.origin_x,
                frame.origin_y,
                frame.captured_at,
            ),
            scale,
        )
    }

    fn frame_to_software_bitmap(frame: &Frame, already_opaque: bool) -> Option<SoftwareBitmap> {
        // CRITICAL:
        // 1. Force alpha = 255 on every pixel (GDI GetDIBits BI_RGB often leaves alpha = 0).
        // 2. Use standalone DataWriter::new() and call DetachBuffer() WITHOUT StoreAsync()
        //    (StoreAsync flushes/empties the DataWriter so DetachBuffer would return 0 bytes!).
        let writer = DataWriter::new().ok()?;
        if already_opaque {
            let contig = frame.contiguous_bgra();
            writer.WriteBytes(&contig).ok()?;
        } else {
            let row_bytes = (frame.width as usize) * 4;
            let mut opaque = vec![0u8; row_bytes * (frame.height as usize)];
            for (y, row) in frame.rows().enumerate() {
                let dst = &mut opaque[y * row_bytes..(y + 1) * row_bytes];
                dst.copy_from_slice(row);
                for px in dst.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }
            writer.WriteBytes(&opaque).ok()?;
        }
        let buf = writer.DetachBuffer().ok()?;
        SoftwareBitmap::CreateCopyFromBuffer(
            &buf,
            BitmapPixelFormat::Bgra8,
            frame.width as i32,
            frame.height as i32,
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_scale_clamps_4k_and_32_9_within_max_dimension_and_preserves_compact_upscale() {
        // 4K full-width frame must downscale cleanly within 2400px
        let s4k = WinOcr::clamp_ocr_scale(3840, 2160, 1.0, 2400);
        assert!((3840.0 * s4k).round() as u32 <= 2400);
        assert!((2160.0 * s4k).round() as u32 <= 2400);
        assert!((s4k - 0.625).abs() < 1e-4);

        // 32:9 ultrawide intro banner (2867x345) wanting 1.5x upscale must clamp to 2400px wide
        let suw = WinOcr::clamp_ocr_scale(2867, 345, 1.5, 2400);
        assert!((2867.0 * suw).round() as u32 <= 2400);

        // Compact 720p strip (600x80) keeps full 1.5x upscale
        let s720 = WinOcr::clamp_ocr_scale(600, 80, 1.5, 2400);
        assert!((s720 - 1.5).abs() < 1e-4);
    }

    #[test]
    fn sequential_cross_thread_winocr_init_drop_never_invalidates_factory_cache() {
        // Regression test for P0 0xc0000005 UAF: initializing & dropping WinOcr on separate
        // OS threads used to drop the process MTA refcount to 0 and dangle `IOcrEngineStatics`!
        for _ in 0..3 {
            std::thread::spawn(|| {
                let ocr = WinOcr::new();
                let _ = ocr.installed_languages();
            })
            .join()
            .expect("WinOcr thread must not crash or panic");
        }
    }
}
