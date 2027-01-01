use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

use crate::config::Config;
use crate::overlay::{draw_text, fill_round_rect, fonts, stroke_round_rect, TextAlign};

fn map_decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

pub(crate) fn decode_map(bytes: &[u8]) -> Result<MapPicture, String> {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    use std::io::Cursor;

    let decode = || -> image::ImageResult<MapPicture> {
        let cap_static = |rgba: RgbaImage| -> MapPicture {
            // Overlay draws at most 780px (390 * 2.0x max scale); capping static 2K-4K schemes
            // once at decode time to <= 1024px cuts RAM 4-16x and makes rotation/scaling instant.
            let capped = if rgba.width().max(rgba.height()) > 1024 {
                image::DynamicImage::ImageRgba8(rgba)
                    .resize(1024, 1024, image::imageops::FilterType::CatmullRom)
                    .into_rgba8()
            } else {
                rgba
            };
            capped.into()
        };
        let format = image::guess_format(bytes)?;
        match format {
            ImageFormat::Gif => {
                let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
                decoder.set_limits(map_decode_limits())?;
                return MapPicture::from_animation(decoder);
            }
            ImageFormat::WebP => {
                let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
                decoder.set_limits(map_decode_limits())?;
                if decoder.has_animation() {
                    return MapPicture::from_animation(decoder);
                }
                return Ok(cap_static(image::DynamicImage::from_decoder(decoder)?.into_rgba8()));
            }
            ImageFormat::Png => {
                let decoder = PngDecoder::with_limits(Cursor::new(bytes), map_decode_limits())?;
                if decoder.is_apng()? {
                    return MapPicture::from_animation(decoder.apng()?);
                }
                return Ok(cap_static(image::DynamicImage::from_decoder(decoder)?.into_rgba8()));
            }
            _ => {}
        }
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(map_decode_limits());
        Ok(cap_static(reader.decode()?.into_rgba8()))
    };
    decode().map_err(|e| format!("Ошибка декодирования схемы: {e}"))
}

#[derive(Clone)]
pub struct MapPicture {
    pub(super) frames: Arc<[(u64, RgbaImage)]>,
    loop_count: image::metadata::LoopCount,
    started: Instant,
}

impl From<RgbaImage> for MapPicture {
    fn from(image: RgbaImage) -> Self {
        Self {
            frames: Arc::new([(0, image)]),
            loop_count: image::metadata::LoopCount::Infinite,
            started: Instant::now(),
        }
    }
}

impl MapPicture {
    fn from_animation<'a>(decoder: impl AnimationDecoder<'a>) -> image::ImageResult<Self> {
        let loop_count = decoder.loop_count();
        let mut frames = Vec::new();
        let mut end_ms = 0;
        let mut retained_bytes = 0;
        for frame in decoder.into_frames() {
            let frame = frame?;
            let (num, den) = frame.delay().numer_denom_ms();
            end_ms += u64::from(num.div_ceil(den).max(16));
            let rgba = frame.into_buffer();
            // The overlay can draw at most 780 px. Keep only the resolution it can use.
            let rgba = if rgba.width().max(rgba.height()) > 780 {
                image::DynamicImage::ImageRgba8(rgba).resize(780, 780, image::imageops::FilterType::Triangle).into_rgba8()
            } else {
                rgba
            };
            retained_bytes += rgba.as_raw().len();
            if frames.len() >= 512 || retained_bytes > 96 * 1024 * 1024 {
                return Err(image::ImageError::Limits(image::error::LimitError::from_kind(
                    image::error::LimitErrorKind::InsufficientMemory,
                )));
            }
            frames.push((end_ms, rgba));
        }
        if frames.is_empty() {
            return Err(image::ImageError::Parameter(image::error::ParameterError::from_kind(
                image::error::ParameterErrorKind::NoMoreData,
            )));
        }
        Ok(Self { frames: frames.into(), loop_count, started: Instant::now() })
    }

    pub fn playback(&self, now: Instant) -> (usize, Option<Duration>) {
        self.playback_at(now.saturating_duration_since(self.started).as_millis() as u64)
    }

    pub(super) fn playback_at(&self, elapsed: u64) -> (usize, Option<Duration>) {
        let last = self.frames.len() - 1;
        if last == 0 { return (0, None); }
        let period = self.frames[last].0;
        if matches!(self.loop_count, image::metadata::LoopCount::Finite(n)
            if elapsed >= period.saturating_mul(u64::from(n.get()))) {
            return (last, None);
        }
        let phase = elapsed % period;
        let frame = self.frames.partition_point(|(end, _)| *end <= phase);
        (frame, Some(Duration::from_millis(self.frames[frame].0 - phase)))
    }

    pub fn frame(&self, index: usize) -> &RgbaImage {
        &self.frames[index].1
    }
}

#[derive(Clone)]
pub struct LoadedMapImage {
    pub file_path: String,
    pub md5: Option<String>,
    pub creator: String,
    pub title: String,
    pub picture: MapPicture,
}

/// Stable diagram/floor identifier for a loaded map image so teammates using identical diagrams
/// match across rotations and resolutions while differing creator/floor layouts never misplot pins.
pub fn diagram_key_for_loaded_map(loaded: &LoadedMapImage) -> String {
    let fp = loaded.file_path.trim();
    if fp.starts_with("custom/") {
        if let Some(ref md5) = loaded.md5 {
            let trimmed = md5.trim();
            if !trimmed.is_empty() {
                return format!("md5:{}", trimmed.to_ascii_lowercase());
            }
        }
    }
    fp.to_ascii_lowercase()
}

/// Cached resized/rotated/cutout mini-map base frame (independent of active SWF pins).
pub struct MiniMapBaseFrame {
    pub pixmap: Pixmap,
    pub x: i32,
    pub y: i32,
    pub pin_rect: (f32, f32, f32, f32),
}

#[inline]
fn rgb_delta(a: [i32; 3], b: [i32; 3]) -> (i32, i32) {
    let dr = (a[0] - b[0]).abs();
    let dg = (a[1] - b[1]).abs();
    let db = (a[2] - b[2]).abs();
    (dr.max(dg).max(db), dr + dg + db)
}

#[inline]
fn matches_rgb_segment(px: [i32; 3], bg: [i32; 3], pat: [i32; 3], err_max_tol: f32, err_sum_tol: f32) -> bool {
    let dx = pat[0] - bg[0];
    let dy = pat[1] - bg[1];
    let dz = pat[2] - bg[2];
    let len2 = dx * dx + dy * dy + dz * dz;
    let t = if len2 > 0 {
        (((px[0] - bg[0]) * dx + (px[1] - bg[1]) * dy + (px[2] - bg[2]) * dz) as f32 / len2 as f32)
            .clamp(0.0, 1.03)
    } else {
        0.0
    };
    let er = (px[0] as f32 - (bg[0] as f32 + dx as f32 * t)).abs();
    let eg = (px[1] as f32 - (bg[1] as f32 + dy as f32 * t)).abs();
    let eb = (px[2] as f32 - (bg[2] as f32 + dz as f32 * t)).abs();
    er.max(eg).max(eb) <= err_max_tol && (er + eg + eb) <= err_sum_tol
}

/// Strips an opaque outer canvas/backdrop (including recurring low-contrast background patterns
/// such as Hens333's tilted `+` crosses, subtle vignettes, JPEG ringing, and enclosed counters
/// inside floating title letters) while keeping interior map polygons, rooms, borders, and text
/// intact and preserving exact `(width, height)` for SWF map pin alignment.
pub(crate) fn apply_transparent_cutout(img: &mut RgbaImage) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 8 || h < 8 {
        return;
    }
    let total = w * h;
    let raw = img.as_raw();

    // 1. Robust perimeter mode estimation (immune to corners hitting '+' crosses, watermarks, or logos).
    let band = 2usize.min(w / 4).min(h / 4).max(1);
    let mut border_total = 0usize;
    let mut transparent_border = 0usize;
    let mut border_rgb: Vec<([i32; 3], u8)> = Vec::with_capacity((w + h) * band * 2);
    let mut buckets: std::collections::HashMap<u16, u32> = std::collections::HashMap::new();
    let mut record_border = |x: usize, y: usize, side: u8| {
        let off = (y * w + x) * 4;
        border_total += 1;
        let a = raw[off + 3];
        if a < 20 {
            transparent_border += 1;
        } else if a >= 200 {
            let rgb = [i32::from(raw[off]), i32::from(raw[off + 1]), i32::from(raw[off + 2])];
            border_rgb.push((rgb, side));
            let key = (((rgb[0] >> 3) as u16) << 10)
                | (((rgb[1] >> 3) as u16) << 5)
                | ((rgb[2] >> 3) as u16);
            *buckets.entry(key).or_insert(0) += 1;
        }
    };
    for y in 0..band {
        for x in 0..w {
            record_border(x, y, 0);
            record_border(x, h - 1 - y, 1);
        }
    }
    for y in band..h.saturating_sub(band) {
        for x in 0..band {
            record_border(x, y, 2);
            record_border(w - 1 - x, y, 3);
        }
    }
    // Already transparent around the perimeter.
    if border_total == 0 || transparent_border * 10 >= border_total * 4 || border_rgb.len() < 16 {
        return;
    }

    // Pick mode bucket summing 3x3x3 adjacent bins so colors near multiples of 8 never split.
    let mut best_key = 0u16;
    let mut best_score = 0u32;
    for &key in buckets.keys() {
        let br = ((key >> 10) & 31) as i32;
        let bg_b = ((key >> 5) & 31) as i32;
        let bb = (key & 31) as i32;
        let mut score = 0u32;
        for dr in -1..=1 {
            let nr = br + dr;
            if !(0..32).contains(&nr) {
                continue;
            }
            for dg in -1..=1 {
                let ng = bg_b + dg;
                if !(0..32).contains(&ng) {
                    continue;
                }
                for db in -1..=1 {
                    let nb = bb + db;
                    if !(0..32).contains(&nb) {
                        continue;
                    }
                    let nk = ((nr as u16) << 10) | ((ng as u16) << 5) | (nb as u16);
                    if let Some(&cnt) = buckets.get(&nk) {
                        score += cnt;
                    }
                }
            }
        }
        if score > best_score {
            best_score = score;
            best_key = key;
        }
    }
    let mode_center = [
        (((best_key >> 10) & 31) as i32) * 8 + 4,
        (((best_key >> 5) & 31) as i32) * 8 + 4,
        ((best_key & 31) as i32) * 8 + 4,
    ];
    let (mut sr, mut sg, mut sb, mut scnt) = (0i64, 0i64, 0i64, 0i64);
    for &(rgb, _) in &border_rgb {
        let (md, sd) = rgb_delta(rgb, mode_center);
        if md <= 22 && sd <= 54 {
            sr += i64::from(rgb[0]);
            sg += i64::from(rgb[1]);
            sb += i64::from(rgb[2]);
            scnt += 1;
        }
    }
    if scnt == 0 {
        return;
    }
    let bg_primary = [(sr / scnt) as i32, (sg / scnt) as i32, (sb / scnt) as i32];

    // Confirm `bg_primary` genuinely forms a coherent outer backdrop (not a full-bleed map).
    let mut side_tot = [0usize; 4];
    let mut side_hit = [0usize; 4];
    let mut total_hit = 0usize;
    for &(rgb, side) in &border_rgb {
        side_tot[side as usize] += 1;
        let (md, sd) = rgb_delta(rgb, bg_primary);
        if md <= 28 && sd <= 68 {
            side_hit[side as usize] += 1;
            total_hit += 1;
        }
    }
    let sides_matching = (0..4)
        .filter(|&s| side_tot[s] > 0 && side_hit[s] * 5 >= side_tot[s])
        .count();
    if sides_matching < 2 || (sides_matching < 3 && total_hit * 2 < border_rgb.len()) || total_hit * 100 < border_rgb.len() * 35 {
        return;
    }

    let bg_max = bg_primary[0].max(bg_primary[1]).max(bg_primary[2]);
    let (prim_md, prim_sd) = if bg_max < 24 { (20, 48) } else { (28, 68) };
    let pixel_rgb = |idx: usize| -> [i32; 3] {
        let off = idx * 4;
        [i32::from(raw[off]), i32::from(raw[off + 1]), i32::from(raw[off + 2])]
    };
    let matches_primary = |idx: usize| -> bool {
        let off = idx * 4;
        if raw[off + 3] < 20 {
            return true;
        }
        let rgb = pixel_rgb(idx);
        let n_max = rgb[0].max(rgb[1]).max(rgb[2]);
        // Never eat crisp near-black map outlines or black edge rooms when the backdrop itself isn't black.
        if bg_max >= 24 && n_max <= 16 {
            return false;
        }
        let (md, sd) = rgb_delta(rgb, bg_primary);
        md <= prim_md && sd <= prim_sd
    };

    // 2. Primary edge-connected BFS (with conservative smooth-gradient continuation for subtle vignettes).
    let mut bg_mask = vec![false; total];
    let mut queue = std::collections::VecDeque::with_capacity((w + h) * 4);
    let seed_band = 2usize.min(w / 4).min(h / 4).max(1);
    for y in 0..seed_band {
        for x in 0..w {
            for ry in [y, h - 1 - y] {
                let idx = ry * w + x;
                if !bg_mask[idx] && matches_primary(idx) {
                    bg_mask[idx] = true;
                    queue.push_back((x, ry));
                }
            }
        }
    }
    for y in seed_band..h.saturating_sub(seed_band) {
        for x in 0..seed_band {
            for rx in [x, w - 1 - x] {
                let idx = y * w + rx;
                if !bg_mask[idx] && matches_primary(idx) {
                    bg_mask[idx] = true;
                    queue.push_back((rx, y));
                }
            }
        }
    }

    while let Some((x, y)) = queue.pop_front() {
        let pidx = y * w + x;
        let prgb = pixel_rgb(pidx);
        let p_alpha = raw[pidx * 4 + 3];
        let neighbors = [
            (x.wrapping_sub(1), y, x > 0),
            (x + 1, y, x + 1 < w),
            (x, y.wrapping_sub(1), y > 0),
            (x, y + 1, y + 1 < h),
        ];
        for (nx, ny, ok) in neighbors {
            if !ok {
                continue;
            }
            let nidx = ny * w + nx;
            if bg_mask[nidx] {
                continue;
            }
            let hit = if matches_primary(nidx) {
                true
            } else if p_alpha >= 20 {
                let nrgb = pixel_rgb(nidx);
                let n_max = nrgb[0].max(nrgb[1]).max(nrgb[2]);
                let min_grad_max = if bg_max < 24 {
                    0
                } else if bg_max < 96 {
                    bg_max.saturating_sub(14).max(19)
                } else {
                    bg_max.saturating_sub(28).max(19)
                };
                let (step_md, _) = rgb_delta(nrgb, prgb);
                let (bg_md, bg_sd) = rgb_delta(nrgb, bg_primary);
                // Smooth-gradient continuation handles subtle radial vignettes while refusing to walk
                // down a dark drop shadow through a black border into pure-black interior rooms.
                n_max >= min_grad_max && step_md <= 4 && bg_md <= 48 && bg_sd <= 112
            } else {
                false
            };
            if hit {
                bg_mask[nidx] = true;
                queue.push_back((nx, ny));
            }
        }
    }

    // 3. Automatic recurring background pattern discovery (e.g. Hens333 tilted '+' crosses, dots, grid marks).
    // Label remaining opaque pixels (8-connected) to find repeated small low-contrast uniform shapes
    // sitting in the outer background, extract their pattern color(s), and flood-fill through touching ones too!
    struct CompStats {
        area: usize,
        min_x: usize,
        max_x: usize,
        min_y: usize,
        max_y: usize,
        touches_bg: bool,
        high_contrast_px: usize,
        core_sum: [i64; 3],
        core_cnt: usize,
    }

    let mut comp_id = vec![0u32; total];
    let mut comps: Vec<CompStats> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            let sidx = sy * w + sx;
            if bg_mask[sidx] || comp_id[sidx] != 0 {
                continue;
            }
            let cid = (comps.len() + 1) as u32;
            comp_id[sidx] = cid;
            stack.clear();
            stack.push((sx, sy));
            let mut st = CompStats {
                area: 0,
                min_x: sx,
                max_x: sx,
                min_y: sy,
                max_y: sy,
                touches_bg: false,
                high_contrast_px: 0,
                core_sum: [0; 3],
                core_cnt: 0,
            };
            while let Some((x, y)) = stack.pop() {
                let idx = y * w + x;
                st.area += 1;
                st.min_x = st.min_x.min(x);
                st.max_x = st.max_x.max(x);
                st.min_y = st.min_y.min(y);
                st.max_y = st.max_y.max(y);
                let rgb = pixel_rgb(idx);
                let (md, sd) = rgb_delta(rgb, bg_primary);
                if md >= 95 || sd >= 220 {
                    st.high_contrast_px += 1;
                }
                if md >= 12 {
                    st.core_sum[0] += i64::from(rgb[0]);
                    st.core_sum[1] += i64::from(rgb[1]);
                    st.core_sum[2] += i64::from(rgb[2]);
                    st.core_cnt += 1;
                }
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                let y0 = y.saturating_sub(1);
                let y1 = (y + 1).min(h - 1);
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        if nx == x && ny == y {
                            continue;
                        }
                        let nidx = ny * w + nx;
                        if bg_mask[nidx] {
                            if nx == x || ny == y {
                                st.touches_bg = true;
                            }
                        } else if comp_id[nidx] == 0 {
                            comp_id[nidx] = cid;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            comps.push(st);
        }
    }

    // Collect candidate pattern components: small, touching outer backdrop, zero high-contrast pixels,
    // low-to-moderate distance from `bg_primary`, and internally uniform in color.
    let max_pat_area = (total / 55).max(32);
    let max_pat_w = (w / 5).max(16);
    let max_pat_h = (h / 5).max(16);
    let mut cand_means: Vec<(u32, [i32; 3], usize)> = Vec::new();
    let mut is_cand_comp = vec![false; comps.len() + 1];
    let mut cand_rgb_map = vec![[0i32; 3]; comps.len() + 1];
    for (i, st) in comps.iter().enumerate() {
        let cid = (i + 1) as u32;
        if !st.touches_bg
            || st.area < 4
            || st.area > max_pat_area
            || (st.max_x - st.min_x + 1) > max_pat_w
            || (st.max_y - st.min_y + 1) > max_pat_h
            || st.high_contrast_px > 0
            || st.core_cnt == 0
        {
            continue;
        }
        let mean = [
            (st.core_sum[0] / st.core_cnt as i64) as i32,
            (st.core_sum[1] / st.core_cnt as i64) as i32,
            (st.core_sum[2] / st.core_cnt as i64) as i32,
        ];
        let (md, sd) = rgb_delta(mean, bg_primary);
        if md <= 85 && sd <= 210 {
            is_cand_comp[cid as usize] = true;
            cand_rgb_map[cid as usize] = mean;
        }
    }
    // Check internal color uniformity of candidate components (rejects tiny multicolored badges).
    let mut cand_core_tot = vec![0usize; comps.len() + 1];
    let mut cand_core_dev = vec![0usize; comps.len() + 1];
    for (idx, &cid_u32) in comp_id.iter().enumerate() {
        let cid = cid_u32 as usize;
        if cid != 0 && is_cand_comp[cid] {
            let rgb = pixel_rgb(idx);
            if rgb_delta(rgb, bg_primary).0 >= 12 {
                cand_core_tot[cid] += 1;
                if rgb_delta(rgb, cand_rgb_map[cid]).0 > 28 {
                    cand_core_dev[cid] += 1;
                }
            }
        }
    }
    for cid in 1..=comps.len() {
        if is_cand_comp[cid] {
            if cand_core_tot[cid] > 0 && cand_core_dev[cid] * 100 > cand_core_tot[cid] * 18 {
                is_cand_comp[cid] = false;
            } else {
                cand_means.push((cid as u32, cand_rgb_map[cid], comps[cid - 1].area));
            }
        }
    }

    // Cluster candidates by RGB color: >= 3 separate components (or >= 2 tightly matched low-contrast
    // components on narrow-margin maps) of the same color confirm a recurring backdrop pattern!
    let mut pattern_colors: Vec<[i32; 3]> = Vec::new();
    let mut used_cand = vec![false; cand_means.len()];
    for i in 0..cand_means.len() {
        if used_cand[i] {
            continue;
        }
        let anchor = cand_means[i].1;
        let mut members = Vec::new();
        let mut sum = [0i64; 3];
        let mut px_total = 0usize;
        for (j, &(_, rgb, area)) in cand_means.iter().enumerate() {
            if !used_cand[j] && rgb_delta(rgb, anchor).0 <= 22 {
                members.push(j);
                sum[0] += i64::from(rgb[0]) * area as i64;
                sum[1] += i64::from(rgb[1]) * area as i64;
                sum[2] += i64::from(rgb[2]) * area as i64;
                px_total += area;
            }
        }
        if px_total >= 24 && members.len() >= 2 {
            let pat = [
                (sum[0] / px_total as i64) as i32,
                (sum[1] / px_total as i64) as i32,
                (sum[2] / px_total as i64) as i32,
            ];
            let (bg_md, bg_sd) = rgb_delta(pat, bg_primary);
            let tight_pair = members.len() == 2
                && bg_md <= 72
                && bg_sd <= 180
                && members
                    .iter()
                    .all(|&j| rgb_delta(cand_means[j].1, pat).0 <= 16);
            if members.len() >= 3 || tight_pair {
                for &j in &members {
                    used_cand[j] = true;
                }
                if pattern_colors.iter().all(|&p| rgb_delta(p, pat).0 > 18)
                    && pattern_colors.len() < 2
                {
                    pattern_colors.push(pat);
                }
            }
        }
    }

    if !pattern_colors.is_empty() {
        // First clear all confirmed disconnected pattern components directly.
        let mut clear_comp = vec![false; comps.len() + 1];
        for &(cid, rgb, _) in &cand_means {
            if pattern_colors.iter().any(|&pat| {
                let (md, sd) = rgb_delta(rgb, pat);
                (md <= 24 && sd <= 58) || matches_rgb_segment(rgb, bg_primary, pat, 16.0, 38.0)
            }) {
                clear_comp[cid as usize] = true;
            }
        }
        for idx in 0..total {
            let cid = comp_id[idx] as usize;
            if cid != 0 && clear_comp[cid] {
                bg_mask[idx] = true;
            }
        }

        // Second BFS from outer backdrop + border matching the RGB blend segment `bg_primary <-> C_pat`
        // (depth-bounded to single-pattern thickness so even a borderless map matching pattern hue cannot erode).
        let matches_bg_or_pat = |idx: usize| -> bool {
            if matches_primary(idx) {
                return true;
            }
            let rgb = pixel_rgb(idx);
            let n_max = rgb[0].max(rgb[1]).max(rgb[2]);
            if bg_max >= 24 && n_max <= 16 {
                return false;
            }
            pattern_colors
                .iter()
                .any(|&pat| matches_rgb_segment(rgb, bg_primary, pat, 12.0, 28.0))
        };
        let max_pat_reach = (max_pat_w.min(max_pat_h) / 2).clamp(18, 48) as u16;
        let mut pat_queue: std::collections::VecDeque<(usize, usize, u16)> =
            std::collections::VecDeque::with_capacity((w + h) * 4);
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if bg_mask[idx] {
                    let has_unvisited_pat = (x > 0 && !bg_mask[idx - 1] && matches_bg_or_pat(idx - 1))
                        || (x + 1 < w && !bg_mask[idx + 1] && matches_bg_or_pat(idx + 1))
                        || (y > 0 && !bg_mask[idx - w] && matches_bg_or_pat(idx - w))
                        || (y + 1 < h && !bg_mask[idx + w] && matches_bg_or_pat(idx + w));
                    if has_unvisited_pat {
                        pat_queue.push_back((x, y, 0));
                    }
                } else if (x < seed_band || x + seed_band >= w || y < seed_band || y + seed_band >= h)
                    && matches_bg_or_pat(idx)
                {
                    bg_mask[idx] = true;
                    pat_queue.push_back((x, y, 0));
                }
            }
        }
        while let Some((x, y, depth)) = pat_queue.pop_front() {
            if depth >= max_pat_reach {
                continue;
            }
            let neighbors = [
                (x.wrapping_sub(1), y, x > 0),
                (x + 1, y, x + 1 < w),
                (x, y.wrapping_sub(1), y > 0),
                (x, y + 1, y + 1 < h),
            ];
            for (nx, ny, ok) in neighbors {
                if !ok {
                    continue;
                }
                let nidx = ny * w + nx;
                if !bg_mask[nidx] && matches_bg_or_pat(nidx) {
                    bg_mask[nidx] = true;
                    let next_depth = if matches_primary(nidx) { 0 } else { depth + 1 };
                    pat_queue.push_back((nx, ny, next_depth));
                }
            }
        }
    }

    // 4. Clean enclosed background counters inside small exterior elements (e.g. 'O', 'A', 'R', 'D', 'B'
    //    in floating map titles) while NEVER touching anything inside the main map polygon!
    //    Reuse Step 3's CCL directly when no pattern pixels were removed to avoid a redundant pass.
    let (rem_areas, rem_high_contrast): (Vec<usize>, Vec<bool>) = if pattern_colors.is_empty() {
        (
            comps.iter().map(|c| c.area).collect(),
            comps.iter().map(|c| c.high_contrast_px > 0).collect(),
        )
    } else {
        comp_id.fill(0);
        let mut areas: Vec<usize> = Vec::new();
        let mut hi_flags: Vec<bool> = Vec::new();
        for sy in 0..h {
            for sx in 0..w {
                let sidx = sy * w + sx;
                if bg_mask[sidx] || comp_id[sidx] != 0 {
                    continue;
                }
                let cid = (areas.len() + 1) as u32;
                comp_id[sidx] = cid;
                stack.clear();
                stack.push((sx, sy));
                let mut area = 0usize;
                let mut has_hi = false;
                while let Some((x, y)) = stack.pop() {
                    let idx = y * w + x;
                    area += 1;
                    let (md, sd) = rgb_delta(pixel_rgb(idx), bg_primary);
                    if md >= 95 || sd >= 220 {
                        has_hi = true;
                    }
                    let x0 = x.saturating_sub(1);
                    let x1 = (x + 1).min(w - 1);
                    let y0 = y.saturating_sub(1);
                    let y1 = (y + 1).min(h - 1);
                    for ny in y0..=y1 {
                        for nx in x0..=x1 {
                            if nx == x && ny == y {
                                continue;
                            }
                            let nidx = ny * w + nx;
                            if !bg_mask[nidx] && comp_id[nidx] == 0 {
                                comp_id[nidx] = cid;
                                stack.push((nx, ny));
                            }
                        }
                    }
                }
                areas.push(area);
                hi_flags.push(has_hi);
            }
        }
        (areas, hi_flags)
    };

    // Clear tiny low-contrast stray specks (<= 10px, zero high-contrast pixels) left by JPEG ringing around removed crosses.
    if !pattern_colors.is_empty() {
        for idx in 0..total {
            let cid = comp_id[idx] as usize;
            if cid != 0 && rem_areas[cid - 1] <= 10 && !rem_high_contrast[cid - 1] {
                let (md, sd) = rgb_delta(pixel_rgb(idx), bg_primary);
                if md <= 85 && sd <= 210 {
                    bg_mask[idx] = true;
                    comp_id[idx] = 0;
                }
            }
        }
    }

    let max_ext_comp_area = (total / 14).max(64);
    let max_hole_area = (total / 300).max(24);
    let max_hole_w = (w / 10).max(12);
    let max_hole_h = (h / 10).max(12);
    let matches_hole_bg = |idx: usize| -> bool {
        let rgb = pixel_rgb(idx);
        let (md, sd) = rgb_delta(rgb, bg_primary);
        if md <= 24 && sd <= 56 {
            return true;
        }
        pattern_colors
            .iter()
            .any(|&pat| matches_rgb_segment(rgb, bg_primary, pat, 14.0, 34.0))
    };
    let mut hole_seen = vec![false; total];
    let mut hole_pixels: Vec<usize> = Vec::new();
    for sy in 1..h - 1 {
        for sx in 1..w - 1 {
            let sidx = sy * w + sx;
            let cid = comp_id[sidx] as usize;
            if bg_mask[sidx]
                || hole_seen[sidx]
                || cid == 0
                || rem_areas[cid - 1] >= max_ext_comp_area
                || !rem_high_contrast[cid - 1]
                || !matches_hole_bg(sidx)
            {
                continue;
            }
            hole_seen[sidx] = true;
            hole_pixels.clear();
            stack.clear();
            stack.push((sx, sy));
            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut valid = true;
            while let Some((x, y)) = stack.pop() {
                let idx = y * w + x;
                hole_pixels.push(idx);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                if hole_pixels.len() > max_hole_area {
                    valid = false;
                }
                for (nx, ny, ok) in [
                    (x.wrapping_sub(1), y, x > 0),
                    (x + 1, y, x + 1 < w),
                    (x, y.wrapping_sub(1), y > 0),
                    (x, y + 1, y + 1 < h),
                ] {
                    if !ok {
                        valid = false;
                        continue;
                    }
                    let nidx = ny * w + nx;
                    if bg_mask[nidx] {
                        continue;
                    }
                    let ncid = comp_id[nidx] as usize;
                    // A genuine letter counter ('O','A','R','D','B') is enclosed strictly by its own
                    // single component `cid` — if another component sits inside (e.g. text inside a
                    // framed legend panel), keep the panel opaque!
                    if ncid != cid || rem_areas[ncid - 1] >= max_ext_comp_area || !rem_high_contrast[ncid - 1] {
                        valid = false;
                        continue;
                    }
                    if !hole_seen[nidx] && matches_hole_bg(nidx) {
                        hole_seen[nidx] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            if valid
                && !hole_pixels.is_empty()
                && hole_pixels.len() * 100 <= rem_areas[cid - 1] * 60
                && (max_x - min_x + 1) <= max_hole_w
                && (max_y - min_y + 1) <= max_hole_h
            {
                for &hidx in &hole_pixels {
                    bg_mask[hidx] = true;
                }
            }
        }
    }

    // 5. Safety guard: only apply cutout if 4%..=92% of pixels formed a real outer backdrop.
    let cleared = bg_mask.iter().filter(|&&v| v).count();
    if cleared * 25 < total || cleared * 100 > total * 92 {
        return;
    }

    // 6. Anti-aliased 1px rim color decontamination (un-matting blends between backdrop & foreground)
    //    so crisp borders and floating title letters never keep a dark navy halo!
    let mut is_rim = vec![false; total];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if bg_mask[idx] {
                continue;
            }
            if (x > 0 && bg_mask[idx - 1])
                || (x + 1 < w && bg_mask[idx + 1])
                || (y > 0 && bg_mask[idx - w])
                || (y + 1 < h && bg_mask[idx + w])
            {
                is_rim[idx] = true;
            }
        }
    }
    let mut rim_updates: Vec<(usize, [u8; 4])> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !is_rim[idx] {
                continue;
            }
            let px = pixel_rgb(idx);
            let orig_a = raw[idx * 4 + 3];
            if orig_a < 20 {
                continue;
            }
            // Average nearby solid interior foreground neighbors (non-bg, non-rim).
            let (mut fr, mut fg_g, mut fb, mut fcnt) = (0i32, 0i32, 0i32, 0i32);
            for (nx, ny, ok) in [
                (x.wrapping_sub(1), y, x > 0),
                (x + 1, y, x + 1 < w),
                (x, y.wrapping_sub(1), y > 0),
                (x, y + 1, y + 1 < h),
            ] {
                if !ok {
                    continue;
                }
                let nidx = ny * w + nx;
                if !bg_mask[nidx] && !is_rim[nidx] && raw[nidx * 4 + 3] >= 200 {
                    let nrgb = pixel_rgb(nidx);
                    fr += nrgb[0];
                    fg_g += nrgb[1];
                    fb += nrgb[2];
                    fcnt += 1;
                }
            }
            if fcnt == 0 {
                continue;
            }
            let fg = [fr / fcnt, fg_g / fcnt, fb / fcnt];
            let mut best_unmat: Option<(f32, f32)> = None; // (err_sum, t)
            for ref_bg in std::iter::once(bg_primary).chain(pattern_colors.iter().copied()) {
                let dx = fg[0] - ref_bg[0];
                let dy = fg[1] - ref_bg[1];
                let dz = fg[2] - ref_bg[2];
                let len2 = dx * dx + dy * dy + dz * dz;
                if len2 < 3600 {
                    continue;
                }
                let t = ((px[0] - ref_bg[0]) * dx + (px[1] - ref_bg[1]) * dy + (px[2] - ref_bg[2]) * dz) as f32
                    / len2 as f32;
                if !(0.05..=0.82).contains(&t) {
                    continue;
                }
                let er = (px[0] as f32 - (ref_bg[0] as f32 + dx as f32 * t)).abs();
                let eg = (px[1] as f32 - (ref_bg[1] as f32 + dy as f32 * t)).abs();
                let eb = (px[2] as f32 - (ref_bg[2] as f32 + dz as f32 * t)).abs();
                let emax = er.max(eg).max(eb);
                let esum = er + eg + eb;
                if emax <= 14.0 && esum <= 34.0 && best_unmat.is_none_or(|(be, _)| esum < be) {
                    best_unmat = Some((esum, t));
                }
            }
            if let Some((_, t)) = best_unmat {
                let new_a = ((f32::from(orig_a) * t).round() as i32).clamp(16, 220) as u8;
                rim_updates.push((idx, [fg[0] as u8, fg[1] as u8, fg[2] as u8, new_a]));
            }
        }
    }

    let raw_mut = img.as_mut();
    for (idx, &is_bg) in bg_mask.iter().enumerate() {
        if is_bg {
            let off = idx * 4;
            raw_mut[off] = 0;
            raw_mut[off + 1] = 0;
            raw_mut[off + 2] = 0;
            raw_mut[off + 3] = 0;
        }
    }
    for (idx, rgba) in rim_updates {
        let off = idx * 4;
        raw_mut[off..off + 4].copy_from_slice(&rgba);
    }
}

/// Resizes, optionally strips the outer backdrop at crisp source resolution with premultiplied-alpha
/// downscaling (eliminating dark fringe/halo bleeding), and rotates a callout map to `(pre_w, pre_h)`.
pub(crate) fn prepare_map_image(
    src: &RgbaImage,
    pre_w: u32,
    pre_h: u32,
    rotation: i32,
    transparent_style: bool,
) -> RgbaImage {
    let target_w = pre_w.max(1);
    let target_h = pre_h.max(1);
    let resized = if transparent_style {
        let mut cut = src.clone();
        apply_transparent_cutout(&mut cut);
        if cut.width() == target_w && cut.height() == target_h {
            cut
        } else {
            // Premultiply RGB by alpha BEFORE resizing so transparent (0,0,0,0) pixels never
            // bleed dark halos into anti-aliased map borders or floating title text!
            for px in cut.as_mut().as_chunks_mut::<4>().0 {
                let a = u16::from(px[3]);
                if a == 0 {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                } else if a < 255 {
                    px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                    px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                    px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
                }
            }
            let mut down = image::imageops::resize(
                &cut,
                target_w,
                target_h,
                image::imageops::FilterType::Triangle,
            );
            for px in down.as_mut().as_chunks_mut::<4>().0 {
                let a = u16::from(px[3]);
                if a == 0 {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                } else if a < 255 {
                    let half = a / 2;
                    px[0] = ((u16::from(px[0]) * 255 + half) / a).min(255) as u8;
                    px[1] = ((u16::from(px[1]) * 255 + half) / a).min(255) as u8;
                    px[2] = ((u16::from(px[2]) * 255 + half) / a).min(255) as u8;
                }
            }
            down
        }
    } else {
        image::imageops::resize(src, target_w, target_h, image::imageops::FilterType::Triangle)
    };
    match rotation {
        90 => image::imageops::rotate90(&resized),
        180 => image::imageops::rotate180(&resized),
        270 => image::imageops::rotate270(&resized),
        _ => resized,
    }
}

/// Renders the Map Callout overlay with exact 90°/180°/270° rotation and corner-hugging alignment
#[cfg(test)]
pub fn render_map_overlay(cfg: &Config, loaded: Option<&LoadedMapImage>, game: Option<crate::capture::WindowRect>, frame: usize) -> (Pixmap, i32, i32) {
    render_map_overlay_ex(cfg, loaded, game, frame, cfg.edit_mode, false)
}

/// Renders the Map Callout overlay with explicit edit-mode (`edit_mode || layout_studio_mode`)
/// and placement-recording flags so UI previews/tests never pollute live Diagnostics records.
#[cfg(test)]
pub fn render_map_overlay_ex(
    cfg: &Config,
    loaded: Option<&LoadedMapImage>,
    game: Option<crate::capture::WindowRect>,
    frame: usize,
    allow_outside_game: bool,
    record_placement: bool,
) -> (Pixmap, i32, i32) {
    render_map_overlay_with_pins(cfg, loaded, game, frame, allow_outside_game, record_placement, &[])
}

/// Renders the Map Callout overlay with active SWF interactive pins transformed cleanly for
/// `cfg.map_rotation` and the exact map image rectangle.
#[cfg(test)]
pub fn render_map_overlay_with_pins(
    cfg: &Config,
    loaded: Option<&LoadedMapImage>,
    game: Option<crate::capture::WindowRect>,
    frame: usize,
    allow_outside_game: bool,
    record_placement: bool,
    pins: &[crate::swf::ActivePinView],
) -> (Pixmap, i32, i32) {
    let base = render_map_base_overlay(cfg, loaded, game, frame, allow_outside_game, record_placement);
    let pm = composite_map_overlay_pins(&base, cfg, pins, 0);
    (pm, base.x, base.y)
}

/// Builds ONLY the base resized/rotated/cutout mini-map `Pixmap` and resolved screen position
/// (without pins or edit-mode frame) so pin countdown ticks reuse this cached base with zero
/// software image resize/rotate/cutout rebuilds.
pub fn render_map_base_overlay(
    cfg: &Config,
    loaded: Option<&LoadedMapImage>,
    game: Option<crate::capture::WindowRect>,
    frame: usize,
    allow_outside_game: bool,
    record_placement: bool,
) -> MiniMapBaseFrame {
    let (gx, gy, sw, sh) = crate::capture::game_bounds(game);
    let (fit_w, fit_h) = (sw.max(16) as u32, sh.max(16) as u32);
    let scale = (cfg.map.scale as f32 / 100.0).clamp(0.4, 2.0).min(fit_w as f32 / 220.0);
    let max_side = (390.0 * scale).round() as u32;
    let image_h = fit_h;

    let (rot_img_opt, rw, rh) = if let Some(img) = loaded {
        let rgba = img.picture.frame(frame);
        let swapped = matches!(cfg.map_rotation, 90 | 270);
        let (eff_w, eff_h) = if swapped {
            (rgba.height(), rgba.width())
        } else {
            (rgba.width(), rgba.height())
        };
        let k = (max_side.min(fit_w) as f32 / eff_w.max(1) as f32)
            .min(max_side.min(image_h) as f32 / eff_h.max(1) as f32);
        let dw = ((eff_w as f32 * k).round() as u32).clamp(1, fit_w);
        let dh = ((eff_h as f32 * k).round() as u32).clamp(1, image_h);
        // Cut out at crisp source resolution + premultiplied downscale BEFORE rotating so 90°/180°/270°
        // transposes the compact output buffer with zero halo fringes or fused backdrop patterns.
        let (pre_w, pre_h) = if swapped { (dh, dw) } else { (dw, dh) };
        let oriented = prepare_map_image(rgba, pre_w, pre_h, cfg.map_rotation, cfg.map_transparent_style);
        (Some(oriented), dw, dh)
    } else {
        let s = ((320.0 * scale).round() as u32).clamp(1, fit_w.min(image_h));
        (None, s, s)
    };

    let w = rw.max((220.0 * scale).round() as u32);
    let h = rh;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();
    let fb = fonts();

    let mut pin_rect = (0.0_f32, 0.0_f32, w as f32, rh as f32);
    if let Some(ref img) = rot_img_opt {
        let ox = ((w - img.width()) / 2) as usize;
        let iw = img.width() as usize;
        let ih = img.height() as usize;
        pin_rect = (ox as f32, 0.0, iw as f32, ih as f32);
        let src_raw = img.as_raw();
        let dst = pm.data_mut();
        for y in 0..ih {
            let srow = &src_raw[y * iw * 4..(y + 1) * iw * 4];
            let drow = &mut dst[(y * w as usize + ox) * 4..(y * w as usize + ox + iw) * 4];
            for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                let a = u16::from(s[3]);
                d[0] = ((u16::from(s[0]) * a + 127) / 255) as u8;
                d[1] = ((u16::from(s[1]) * a + 127) / 255) as u8;
                d[2] = ((u16::from(s[2]) * a + 127) / 255) as u8;
                d[3] = s[3];
            }
        }
    } else {
        if cfg.ui_theme.is_glass() {
            crate::overlay::glass_plate(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 12.0);
        } else if cfg.ui_theme.is_quiet() {
            fill_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, [18, 19, 22, 206]);
            stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, 1.0, [230, 232, 236, 36]);
        } else {
            fill_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, [14, 16, 22, 225]);
            stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, 1.2, [44, 50, 66, 255]);
        }
        let hk = cfg.hotkey("map_detect_now").unwrap_or("Ctrl+F8");
        let hint = if cfg.ui_lang.is_en() {
            format!("Select a map or press {hk}")
        } else {
            format!("Выберите карту в списке или {hk}")
        };
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &hint,
            12.0,
            rh as f32 * 0.45,
            w as f32 - 24.0,
            13.0 * scale,
            [210, 216, 230, 255],
            TextAlign::Center,
            false,
        );
    }

    let right = gx + (sw - w as i32).max(0);
    let bottom = gy + (sh - h as i32).max(0);
    let (ox, oy) = match cfg.map_corner_preset {
        1 => {
            if record_placement {
                crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Map);
            }
            (gx, gy)
        }
        2 => {
            if record_placement {
                crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Map);
            }
            (right, gy)
        }
        3 => {
            if record_placement {
                crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Map);
            }
            (gx, bottom)
        }
        4 => {
            if record_placement {
                crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Map);
            }
            (right, bottom)
        }
        _ if cfg.map.x == -1 && cfg.map.y == -1 => {
            if record_placement {
                crate::overlay::clear_overlay_placement(crate::overlay::OverlayId::Map);
            }
            (gx, gy)
        }
        _ => {
            let saved_x = if cfg.map.x != -1 { cfg.map.x } else { gx };
            let saved_y = if cfg.map.y != -1 { cfg.map.y } else { gy };
            let res = crate::overlay::resolve_custom_overlay_position_live(
                record_placement.then_some(crate::overlay::OverlayId::Map),
                (saved_x, saved_y),
                (w as i32, h as i32),
                crate::overlay::overlay_size_signature(cfg, crate::overlay::OverlayId::Map),
                (gx, gy, sw, sh),
                game,
                allow_outside_game,
            );
            (res.x, res.y)
        }
    };

    MiniMapBaseFrame {
        pixmap: pm,
        x: ox,
        y: oy,
        pin_rect,
    }
}

/// Fast pin compositor on top of a cached `MiniMapBaseFrame` (clones cached base pixels only,
/// zero image resize/rotate/cutout!).
pub fn composite_map_overlay_pins(
    base: &MiniMapBaseFrame,
    cfg: &Config,
    pins: &[crate::swf::ActivePinView],
    incompatible_pin_count: usize,
) -> Pixmap {
    let mut pm = base.pixmap.clone();
    if cfg.swf_map_ping_show_mini {
        if !pins.is_empty() {
            super::pins_render::draw_map_pins(
                &mut pm,
                base.pin_rect,
                cfg.map_rotation,
                pins,
                true,
                None,
                cfg.ui_lang,
                1.0,
            );
        }
        if incompatible_pin_count > 0 {
            super::pins_render::draw_diagram_mismatch_badge(
                &mut pm,
                base.pin_rect,
                incompatible_pin_count,
                true,
                cfg.ui_lang,
                1.0,
            );
        }
    }
    if cfg.edit_mode {
        let w = pm.width() as f32;
        let h = pm.height() as f32;
        stroke_round_rect(&mut pm, 1.0, 1.0, w - 2.0, h - 2.0, 6.0, 2.0, [245, 158, 11, 255]);
    }
    pm
}

