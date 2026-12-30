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

/// Strips an opaque outer canvas/backdrop connected to the image edges so callout maps float
/// cleanly in Transparent cutout mode without affecting interior tiles, walls, or text.
pub(crate) fn apply_transparent_cutout(img: &mut RgbaImage) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 8 || h < 8 {
        return;
    }
    let corners = [
        img.get_pixel(1, 1).0,
        img.get_pixel((w - 2) as u32, 1).0,
        img.get_pixel(1, (h - 2) as u32).0,
        img.get_pixel((w - 2) as u32, (h - 2) as u32).0,
    ];
    let opaque_corners: Vec<[u8; 4]> = corners.into_iter().filter(|c| c[3] > 200).collect();
    if opaque_corners.len() < 3 {
        // Already transparent around the perimeter.
        return;
    }
    // Average the opaque corner RGBs (excluding an outlier if 3 corners match closely).
    let (mut sr, mut sg, mut sb) = (0i32, 0i32, 0i32);
    for c in &opaque_corners {
        sr += i32::from(c[0]);
        sg += i32::from(c[1]);
        sb += i32::from(c[2]);
    }
    let n = opaque_corners.len() as i32;
    let bg = [(sr / n) as i32, (sg / n) as i32, (sb / n) as i32];

    let raw = img.as_raw();
    let matches_bg = |idx: usize| -> bool {
        let off = idx * 4;
        if raw[off + 3] < 20 {
            return true;
        }
        let dr = (i32::from(raw[off]) - bg[0]).abs();
        let dg = (i32::from(raw[off + 1]) - bg[1]).abs();
        let db = (i32::from(raw[off + 2]) - bg[2]).abs();
        let max_d = dr.max(dg).max(db);
        let sum_d = dr + dg + db;
        max_d <= 36 && sum_d <= 82
    };

    let mut visited = vec![false; w * h];
    let mut queue = std::collections::VecDeque::with_capacity(w * 2 + h * 2);
    for x in 0..w {
        for y in [0usize, h - 1] {
            let idx = y * w + x;
            if !visited[idx] && matches_bg(idx) {
                visited[idx] = true;
                queue.push_back((x, y));
            }
        }
    }
    for y in 1..h.saturating_sub(1) {
        for x in [0usize, w - 1] {
            let idx = y * w + x;
            if !visited[idx] && matches_bg(idx) {
                visited[idx] = true;
                queue.push_back((x, y));
            }
        }
    }

    while let Some((x, y)) = queue.pop_front() {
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
            if !visited[nidx] && matches_bg(nidx) {
                visited[nidx] = true;
                queue.push_back((nx, ny));
            }
        }
    }

    // Only apply cutout if at least 4% of pixels formed a real outer backdrop (and never wipe >92% of the map!).
    let cleared = visited.iter().filter(|&&v| v).count();
    let total = w * h;
    if cleared * 25 < total || cleared * 100 > total * 92 {
        return;
    }

    let raw_mut = img.as_mut();
    for (idx, &is_bg) in visited.iter().enumerate() {
        if is_bg {
            let off = idx * 4;
            raw_mut[off] = 0;
            raw_mut[off + 1] = 0;
            raw_mut[off + 2] = 0;
            raw_mut[off + 3] = 0;
        }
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
        // Resize BEFORE rotating so 90°/180°/270° transposes the compact output buffer instead of full source.
        let (pre_w, pre_h) = if swapped { (dh, dw) } else { (dw, dh) };
        let resized = image::imageops::resize(rgba, pre_w, pre_h, image::imageops::FilterType::Triangle);
        let mut oriented = match cfg.map_rotation {
            90 => image::imageops::rotate90(&resized),
            180 => image::imageops::rotate180(&resized),
            270 => image::imageops::rotate270(&resized),
            _ => resized,
        };
        if cfg.map_transparent_style {
            apply_transparent_cutout(&mut oriented);
        }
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

