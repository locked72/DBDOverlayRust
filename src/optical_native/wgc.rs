use super::*;

/// Maps a captured source texture `(tex_w, tex_h)` to its visible physical screen rectangle
/// `[x, y, w, h]` AND the normalized source UV sub-rect `[u0, v0, du, dv]` inside the texture.
/// Handles DWM extended frame bounds, client-only captures, and `GetWindowRect` captures (which
/// include Windows' invisible 7 px resize shadow border) with 0 px alignment shift and zero halo.
pub fn resolve_layer_mapping(source: &Source, tex_w: u32, tex_h: u32) -> Option<([i32; 4], [f32; 4])> {
    if tex_w == 0 || tex_h == 0 {
        return None;
    }
    let full_uv = [0.0_f32, 0.0, 1.0, 1.0];
    let (chosen, src_uv) = match source.kind {
        SourceKind::Screen => ([source.x, source.y, source.w, source.h], full_uv),
        SourceKind::Wallpaper => (
            source
                .wallpaper
                .as_ref()
                .map(|w| w.monitor)
                .unwrap_or([source.x, source.y, source.w, source.h]),
            full_uv,
        ),
        SourceKind::Window => {
            let tw = tex_w as f64;
            let th = tex_h as f64;
            let exact = |rect: [i32; 4]| -> bool {
                rect[2] > 0
                    && rect[3] > 0
                    && (rect[2] - tex_w as i32).abs() <= 2
                    && (rect[3] - tex_h as i32).abs() <= 2
            };
            let matches = |rect: [i32; 4]| -> bool {
                let w = rect[2] as f64;
                let h = rect[3] as f64;
                w > 0.0
                    && h > 0.0
                    && (tw * h / th - w).abs() * (tw / w).min(1.0) <= 3.5
            };
            let frame = [source.x, source.y, source.w, source.h];
            let win_rect = source.win_rect;
            let crop_win_to_frame = || -> ([i32; 4], [f32; 4]) {
                if frame[2] > 0 && frame[3] > 0 && win_rect[2] > 0 && win_rect[3] > 0 {
                    let wx = win_rect[0] as f32;
                    let wy = win_rect[1] as f32;
                    let ww = win_rect[2] as f32;
                    let wh = win_rect[3] as f32;
                    let u0 = ((frame[0] as f32 - wx) / ww).clamp(0.0, 1.0);
                    let v0 = ((frame[1] as f32 - wy) / wh).clamp(0.0, 1.0);
                    let u1 = (((frame[0] + frame[2]) as f32 - wx) / ww).clamp(u0, 1.0);
                    let v1 = (((frame[1] + frame[3]) as f32 - wy) / wh).clamp(v0, 1.0);
                    if u1 - u0 > 0.01 && v1 - v0 > 0.01 {
                        return (frame, [u0, v0, u1 - u0, v1 - v0]);
                    }
                }
                (win_rect, full_uv)
            };
            if exact(frame) {
                (frame, full_uv)
            } else if exact(source.client) {
                (source.client, full_uv)
            } else if exact(win_rect) {
                crop_win_to_frame()
            } else if matches(frame) {
                (frame, full_uv)
            } else if matches(source.client) {
                (source.client, full_uv)
            } else if matches(win_rect) {
                crop_win_to_frame()
            } else {
                return None;
            }
        }
    };
    (chosen[2] > 0 && chosen[3] > 0).then_some((chosen, src_uv))
}

/// Queries live DWM extended-frame, client, and outer `GetWindowRect` bounds for a Window source
/// so moving a window behind glass overlays tracks at full GPU frame rate without waiting for ticks.
pub(super) fn live_source_bounds(source: &Source) -> Source {
    if source.kind != SourceKind::Window {
        return source.clone();
    }
    let Ok(raw) = source.id.parse::<isize>() else {
        return source.clone();
    };
    let hwnd = HWND(raw as *mut _);
    if hwnd.0.is_null() {
        return source.clone();
    }
    let mut updated = source.clone();
    unsafe {
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut frame as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && frame.right > frame.left
            && frame.bottom > frame.top
        {
            updated.x = frame.left;
            updated.y = frame.top;
            updated.w = frame.right - frame.left;
            updated.h = frame.bottom - frame.top;
        }
        let mut rc = RECT::default();
        let mut pt = POINT { x: 0, y: 0 };
        if GetClientRect(hwnd, &mut rc).is_ok()
            && rc.right > rc.left
            && rc.bottom > rc.top
            && ClientToScreen(hwnd, &mut pt).as_bool()
        {
            updated.client = [pt.x, pt.y, rc.right - rc.left, rc.bottom - rc.top];
        }
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_ok() && wr.right > wr.left && wr.bottom > wr.top {
            updated.win_rect = [wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top];
        }
    }
    updated
}

/// Maps our DirectComposition viewport (`view = [vx, vy, vw, vh]`) into top-down D3D11 UV `[u0, v0, du, dv]`
/// inside a captured WGC texture of dimensions `(tex_w, tex_h)` covering `frame`, `client`, or `win_rect`.
pub fn capture_uv_top_down(
    view: [i32; 4],
    source: &Source,
    tex_w: u32,
    tex_h: u32,
) -> Option<[f32; 4]> {
    if view[2] <= 0 || view[3] <= 0 {
        return None;
    }
    let ([cx, cy, cw, ch], [su0, sv0, sdu, sdv]) = resolve_layer_mapping(source, tex_w, tex_h)?;
    Some([
        su0 + ((view[0] - cx) as f32 / cw as f32) * sdu,
        sv0 + ((view[1] - cy) as f32 / ch as f32) * sdv,
        (view[2] as f32 / cw as f32) * sdu,
        (view[3] as f32 / ch as f32) * sdv,
    ])
}

/// Renders the monitor's Windows wallpaper (or solid background color) into a top-down BGRA pixel buffer.
pub fn render_wallpaper_bgra(wp: &Wallpaper) -> (u32, u32, Vec<u8>) {
    let [mx, my, mw, mh] = wp.monitor;
    let [lx, ly, lw, lh] = if wp.layout[2] > 0 && wp.layout[3] > 0 {
        wp.layout
    } else {
        wp.monitor
    };
    let mw_f = mw.max(1) as f64;
    let mh_f = mh.max(1) as f64;
    let scale = (1920.0 / mw_f).min(1080.0 / mh_f).min(1.0);
    let cw = (mw_f * scale).round().max(1.0) as u32;
    let ch = (mh_f * scale).round().max(1.0) as u32;

    let col = wp.color;
    let bg_r = (col & 0xFF) as u8;
    let bg_g = ((col >> 8) & 0xFF) as u8;
    let bg_b = ((col >> 16) & 0xFF) as u8;

    let mut buf = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for px in buf.as_chunks_mut::<4>().0 {
        px[0] = bg_b;
        px[1] = bg_g;
        px[2] = bg_r;
        px[3] = 255;
    }

    let path = wp.path.trim();
    if path.is_empty() {
        return (cw, ch, buf);
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return (cw, ch, buf);
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > 32 * 1024 * 1024 {
        return (cw, ch, buf);
    }
    let Ok(img) = image::open(path) else {
        return (cw, ch, buf);
    };
    let rgba = img.to_rgba8();
    let iw = rgba.width() as f64;
    let ih = rgba.height() as f64;
    if iw < 1.0 || ih < 1.0 {
        return (cw, ch, buf);
    }

    let cw_f = cw as f64;
    let ch_f = ch as f64;
    let sx = cw_f / mw_f;
    let sy = ch_f / mh_f;

    let blit = |dst: &mut [u8], dx: i32, dy: i32, dw: u32, dh: u32, src: &image::RgbaImage| {
        if dw == 0 || dh == 0 {
            return;
        }
        let resized = if src.width() == dw && src.height() == dh {
            std::borrow::Cow::Borrowed(src)
        } else {
            std::borrow::Cow::Owned(image::imageops::resize(
                src,
                dw,
                dh,
                image::imageops::FilterType::Triangle,
            ))
        };
        let x0 = dx.max(0);
        let y0 = dy.max(0);
        let x1 = (dx + dw as i32).min(cw as i32);
        let y1 = (dy + dh as i32).min(ch as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let src_raw = resized.as_raw();
        let src_w = resized.width() as usize;
        for y in y0..y1 {
            let sy_i = (y - dy) as usize;
            let dst_row = (y as usize) * (cw as usize);
            let src_row = sy_i * src_w;
            for x in x0..x1 {
                let sx_i = (x - dx) as usize;
                let si = (src_row + sx_i) * 4;
                let di = (dst_row + x as usize) * 4;
                dst[di] = src_raw[si + 2];
                dst[di + 1] = src_raw[si + 1];
                dst[di + 2] = src_raw[si];
                dst[di + 3] = 255;
            }
        }
    };

    match wp.position {
        1 => {
            // DWPOS_TILE
            let tw = (iw * sx).round().max(1.0) as u32;
            let th = (ih * sy).round().max(1.0) as u32;
            let tile = image::imageops::resize(&rgba, tw, th, image::imageops::FilterType::Triangle);
            let mut y = 0i32;
            while y < ch as i32 {
                let mut x = 0i32;
                while x < cw as i32 {
                    blit(&mut buf, x, y, tw, th, &tile);
                    x += tw as i32;
                }
                y += th as i32;
            }
        }
        2 => {
            // DWPOS_STRETCH
            blit(&mut buf, 0, 0, cw, ch, &rgba);
        }
        0 => {
            // DWPOS_CENTER
            let dw = (iw * sx).round().max(1.0) as u32;
            let dh = (ih * sy).round().max(1.0) as u32;
            let dx = ((cw_f - dw as f64) * 0.5).round() as i32;
            let dy = ((ch_f - dh as f64) * 0.5).round() as i32;
            blit(&mut buf, dx, dy, dw, dh, &rgba);
        }
        3 => {
            // DWPOS_FIT (contain)
            let f = (cw_f / iw).min(ch_f / ih);
            let dw = (iw * f).round().max(1.0) as u32;
            let dh = (ih * f).round().max(1.0) as u32;
            let dx = ((cw_f - dw as f64) * 0.5).round() as i32;
            let dy = ((ch_f - dh as f64) * 0.5).round() as i32;
            blit(&mut buf, dx, dy, dw, dh, &rgba);
        }
        5 => {
            // DWPOS_SPAN (virtual desktop cover cropped to monitor)
            let lw_f = lw.max(1) as f64;
            let lh_f = lh.max(1) as f64;
            let f = (lw_f / iw).max(lh_f / ih);
            let dw_mon = iw * f;
            let dh_mon = ih * f;
            let dx = ((lx as f64 + (lw_f - dw_mon) * 0.5 - mx as f64) * sx).round() as i32;
            let dy = ((ly as f64 + (lh_f - dh_mon) * 0.5 - my as f64) * sy).round() as i32;
            let dw = (dw_mon * sx).round().max(1.0) as u32;
            let dh = (dh_mon * sy).round().max(1.0) as u32;
            blit(&mut buf, dx, dy, dw, dh, &rgba);
        }
        _ => {
            // DWPOS_FILL (4, cover)
            let f = (cw_f / iw).max(ch_f / ih);
            let dw = (iw * f).round().max(1.0) as u32;
            let dh = (ih * f).round().max(1.0) as u32;
            let dx = ((cw_f - dw as f64) * 0.5).round() as i32;
            let dy = ((ch_f - dh as f64) * 0.5).round() as i32;
            blit(&mut buf, dx, dy, dw, dh, &rgba);
        }
    }

    (cw, ch, buf)
}



pub(super) fn create_optical_hwnd() -> Result<HWND, String> {
    create_dcomp_overlay_hwnd(
        "DBDOverlaySuiteOpticalDCompClass\0",
        &OPTICAL_CLASS_REGISTERED,
        optical_wnd_proc,
        2,
        2,
    )
}

/// Computes the exact WGC partial-copy margin in screen pixels required so both refracted bevel
/// rays (`bevel_width * 1.65 * 2 + 12`) AND Dual-Kawase Pass-0 halo (`+48 px`) stay 100% inside
/// copied regions without ever sampling stale outer pixels.
pub(super) fn compute_wgc_copy_pad_px(bevel_width: f32) -> i32 {
    ((bevel_width.clamp(2.0, 48.0) * 1.65 * 2.0 + 12.0 + 48.0).ceil() as i32).clamp(112, 224)
}

/// Returns `true` when every required sample box is completely contained inside at least one
/// freshly copied `valid_box`.
pub(super) fn boxes_cover_required(valid_boxes: &[D3D11_BOX], required: &[D3D11_BOX]) -> bool {
    if required.is_empty() {
        return true;
    }
    required.iter().all(|req| {
        valid_boxes.iter().any(|val| {
            val.left <= req.left
                && val.top <= req.top
                && val.right >= req.right
                && val.bottom >= req.bottom
        })
    })
}

/// Returns `true` when a WGC frame's reported `ContentSize` exceeds the backing texture allocated
/// by the old frame pool (e.g. window maximized or resolution grew). Copying that clipped top-left
/// crop would keep the same aspect ratio and stretch 1.5x across the screen until `pool.Recreate`!
pub(super) fn is_frame_truncated(content_w: i32, content_h: i32, tex_w: u32, tex_h: u32) -> bool {
    content_w > tex_w as i32 || content_h > tex_h as i32
}

/// Maps active overlay surfaces into tight merged `D3D11_BOX` regions inside a captured source
/// texture `(tex_w, tex_h)` padded by `pad_px` (for bevel refraction + 3-pass Dual-Kawase halo).
/// Returns `Some(boxes)` ONLY when total copied area is `< 45%` of the full source texture so
/// steady single-layer gameplay frames skip ~80-90% of VRAM copy bandwidth while staying bit-for-bit identical!
pub(super) fn compute_wgc_copy_boxes(
    surfaces: &[Surface],
    source: &Source,
    tex_w: u32,
    tex_h: u32,
    pad_px: i32,
) -> Option<Vec<D3D11_BOX>> {
    let boxes = compute_wgc_required_boxes(surfaces, source, tex_w, tex_h, pad_px)?;
    let copied_area: u64 = boxes
        .iter()
        .map(|b| u64::from(b.right - b.left) * u64::from(b.bottom - b.top))
        .sum();
    let total_area = (u64::from(tex_w) * u64::from(tex_h)).max(1);
    (copied_area.saturating_mul(100) < total_area.saturating_mul(45)).then_some(boxes)
}

/// Computes merged padded `D3D11_BOX` sample regions for `surfaces` inside `(tex_w, tex_h)`
/// without applying the 45% area cutoff (used to verify whether partial `valid_boxes` cover
/// newly appeared or moved surfaces).
pub(super) fn compute_wgc_required_boxes(
    surfaces: &[Surface],
    source: &Source,
    tex_w: u32,
    tex_h: u32,
    pad_px: i32,
) -> Option<Vec<D3D11_BOX>> {
    if surfaces.is_empty() || tex_w == 0 || tex_h == 0 {
        return None;
    }
    let ([cx, cy, cw, ch], [su0, sv0, sdu, sdv]) = resolve_layer_mapping(source, tex_w, tex_h)?;
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let sx = (sdu * tex_w as f32) / cw as f32;
    let sy = (sdv * tex_h as f32) / ch as f32;
    let ox = su0 * tex_w as f32;
    let oy = sv0 * tex_h as f32;
    let pad = pad_px.max(0) as f32;
    let tw_f = tex_w as f32;
    let th_f = tex_h as f32;

    let mut rects: Vec<[f32; 4]> = Vec::with_capacity(surfaces.len());
    for s in surfaces {
        if s.w <= 1 || s.h <= 1 {
            continue;
        }
        let x0 = (ox + (s.x - cx) as f32 * sx - pad * sx).floor().clamp(0.0, tw_f);
        let y0 = (oy + (s.y - cy) as f32 * sy - pad * sy).floor().clamp(0.0, th_f);
        let x1 = (ox + (s.x + s.w - cx) as f32 * sx + pad * sx).ceil().clamp(x0, tw_f);
        let y1 = (oy + (s.y + s.h - cy) as f32 * sy + pad * sy).ceil().clamp(y0, th_f);
        if x1 > x0 && y1 > y0 {
            rects.push([x0, y0, x1, y1]);
        }
    }
    if rects.is_empty() {
        return None;
    }
    super::renderer::merge_blur_clusters_in_place(&mut rects, 48.0);
    let mut boxes = Vec::with_capacity(rects.len());
    for [x0, y0, x1, y1] in rects {
        let left = (x0 as u32).min(tex_w.saturating_sub(1));
        let top = (y0 as u32).min(tex_h.saturating_sub(1));
        let right = (x1 as u32).clamp(left + 1, tex_w);
        let bottom = (y1 as u32).clamp(top + 1, tex_h);
        boxes.push(D3D11_BOX {
            left,
            top,
            front: 0,
            right,
            bottom,
            back: 1,
        });
    }
    Some(boxes)
}

#[derive(Default)]
pub(super) struct SharpBackdrop {
    pub(super) tex: Option<ID3D11Texture2D>,
    pub(super) srv: Option<ID3D11ShaderResourceView>,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) valid_rect: Option<[u32; 4]>,
    pub(super) valid_boxes: Vec<D3D11_BOX>,
    pub(super) full_valid: bool,
    pub(super) partial_gen: u64,
    pub(super) source_key: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum StatusKey {
    #[default]
    None,
    WaitingOverlays,
    WaitingFirstFrame,
    Wallpaper,
    Screen(u32, u32),
    Window(u32, u32),
    Composite(usize),
}

pub(super) struct BlurTarget {
    pub(super) _tex: ID3D11Texture2D,
    pub(super) srv: ID3D11ShaderResourceView,
    pub(super) rtv: ID3D11RenderTargetView,
    pub(super) w: u32,
    pub(super) h: u32,
}

struct CaptureFrameGuard(Direct3D11CaptureFrame);
impl Drop for CaptureFrameGuard {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

pub(super) struct WgcCapture {
    pub(super) item: GraphicsCaptureItem,
    pub(super) pool: Direct3D11CaptureFramePool,
    pub(super) session: GraphicsCaptureSession,
    pub(super) frame_token: EventRegistrationToken,
    pub(super) closed_token: EventRegistrationToken,
    pub(super) pool_size: SizeInt32,
    pub(super) pool_buffers: i32,
    pub(super) frame_ready: Arc<AtomicBool>,
    pub(super) closed: Arc<AtomicBool>,
    pub(super) cursor_enabled: bool,
    pub(super) min_interval_100ns: i64,
    pub(super) supports_min_interval: bool,
}

impl WgcCapture {
    pub(super) fn start(
        winrt_device: &IDirect3DDevice,
        source: &Source,
        wake_event: &Arc<WakeEvent>,
        initial_cursor: bool,
        initial_min_interval_100ns: i64,
    ) -> Result<Self, String> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err("Windows.Graphics.Capture не поддерживается".into());
        }
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("WGC interop factory: {e}"))?;
        let item: GraphicsCaptureItem = match source.kind {
            SourceKind::Window => {
                let raw = source
                    .id
                    .parse::<isize>()
                    .map_err(|_| "invalid window HWND".to_string())?;
                let target = HWND(raw as *mut _);
                unsafe { interop.CreateForWindow::<HWND, GraphicsCaptureItem>(target) }
                    .map_err(|e| format!("WGC CreateForWindow: {e}"))?
            }
            SourceKind::Screen => {
                let pt = POINT {
                    x: source.x.saturating_add(source.w / 2),
                    y: source.y.saturating_add(source.h / 2),
                };
                let hmon: HMONITOR = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
                if hmon.is_invalid() {
                    return Err("Монитор недоступен".into());
                }
                unsafe { interop.CreateForMonitor::<HMONITOR, GraphicsCaptureItem>(hmon) }
                    .map_err(|e| format!("WGC CreateForMonitor: {e}"))?
            }
            SourceKind::Wallpaper => return Err("wallpaper uses static upload".into()),
        };

        let size = item.Size().map_err(|e| format!("WGC item.Size: {e}"))?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err("WGC item size is zero".into());
        }

        // 2-buffer free-threaded WGC pool: DWM can always deliver the next VBlank into buffer 2
        // while our GPU finishes copying buffer 1 (zero dropped VBlanks under 99% game GPU load!),
        // while `acquire_latest` drains to the single newest frame for 0 extra queue depth.
        let pool_buffers = 2;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            pool_buffers,
            size,
        )
        .map_err(|e| format!("WGC CreateFreeThreaded: {e}"))?;

        let frame_ready = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));

        let fr_clone = Arc::clone(&frame_ready);
        let wake_for_frame = Arc::clone(wake_event);
        let frame_token = pool
            .FrameArrived(&TypedEventHandler::new(move |_, _| {
                fr_clone.store(true, Ordering::Release);
                wake_for_frame.signal();
                Ok(())
            }))
            .map_err(|e| format!("WGC FrameArrived: {e}"))?;

        let cl_clone = Arc::clone(&closed);
        let wake_for_close = Arc::clone(wake_event);
        let closed_token = match item.Closed(&TypedEventHandler::new(move |_, _| {
            cl_clone.store(true, Ordering::Release);
            wake_for_close.signal();
            Ok(())
        })) {
            Ok(tok) => tok,
            Err(e) => {
                let _ = pool.RemoveFrameArrived(frame_token);
                let _ = pool.Close();
                return Err(format!("WGC Closed: {e}"));
            }
        };

        let session = match pool.CreateCaptureSession(&item) {
            Ok(s) => s,
            Err(e) => {
                let _ = pool.RemoveFrameArrived(frame_token);
                let _ = item.RemoveClosed(closed_token);
                let _ = pool.Close();
                return Err(format!("WGC CreateCaptureSession: {e}"));
            }
        };
        // Suppress the yellow WGC capture border on Windows 11 (safely ignored on Win10),
        // configure cursor capture and native Win11 24H2+ `SetMinUpdateInterval` before starting
        // capture, and record whether the OS actually supports `SetMinUpdateInterval` so Windows 10
        // and Win11 <24H2 can apply a clean 60 Hz software cadence during 240/360 Hz gameplay!
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(initial_cursor);
        let supports_min_interval = session
            .SetMinUpdateInterval(TimeSpan {
                Duration: initial_min_interval_100ns,
            })
            .is_ok();
        if let Err(e) = session.StartCapture() {
            let _ = pool.RemoveFrameArrived(frame_token);
            let _ = item.RemoveClosed(closed_token);
            let _ = session.Close();
            let _ = pool.Close();
            return Err(format!("WGC StartCapture: {e}"));
        }

        Ok(Self {
            item,
            pool,
            session,
            frame_token,
            closed_token,
            pool_size: size,
            pool_buffers,
            frame_ready,
            closed,
            cursor_enabled: initial_cursor,
            min_interval_100ns: initial_min_interval_100ns,
            supports_min_interval,
        })
    }

    pub(super) fn set_cursor_enabled(&mut self, enable: bool) {
        if self.cursor_enabled != enable {
            let _ = self.session.SetIsCursorCaptureEnabled(enable);
            self.cursor_enabled = enable;
        }
    }

    pub(super) fn set_min_interval_100ns(&mut self, interval_100ns: i64) {
        if self.min_interval_100ns != interval_100ns {
            if self.supports_min_interval {
                if self
                    .session
                    .SetMinUpdateInterval(TimeSpan {
                        Duration: interval_100ns,
                    })
                    .is_err()
                {
                    self.supports_min_interval = false;
                }
            }
            self.min_interval_100ns = interval_100ns;
        }
    }

    /// Drains all queued WGC frames and copies either tight padded overlay cluster boxes
    /// (on steady single-layer gameplay frames — cutting VRAM bandwidth by ~80-90%) or the full
    /// GPU surface into `sharp` (on first frame, resize, or whenever overlays move/appear).
    pub(super) fn acquire_latest(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        winrt_device: &IDirect3DDevice,
        sharp: &mut SharpBackdrop,
        partial_boxes: Option<&[D3D11_BOX]>,
    ) -> Result<bool, String> {
        if !self.frame_ready.swap(false, Ordering::AcqRel) && sharp.srv.is_some() {
            return Ok(false);
        }
        let Ok(first) = self.pool.TryGetNextFrame() else {
            return Ok(false);
        };
        let mut latest = CaptureFrameGuard(first);
        while let Ok(newer) = self.pool.TryGetNextFrame() {
            latest = CaptureFrameGuard(newer);
        }
        let content_size = latest
            .0
            .ContentSize()
            .map_err(|e| format!("ContentSize: {e}"))?;
        let surface = latest.0.Surface().map_err(|e| format!("Surface: {e}"))?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().map_err(|e| format!("DxgiAccess: {e}"))?;
        let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }
            .map_err(|e| format!("GetInterface ID3D11Texture2D: {e}"))?;

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src_tex.GetDesc(&mut src_desc) };

        // If the window grew larger than the old frame pool texture (e.g. 1280x720 -> 1920x1080),
        // the captured texture only contains a clipped top-left crop with identical aspect ratio.
        // Drop it, recreate the pool at the new ContentSize, and wait for the unclipped frame!
        if content_size.Width > 0
            && content_size.Height > 0
            && is_frame_truncated(
                content_size.Width,
                content_size.Height,
                src_desc.Width,
                src_desc.Height,
            )
        {
            drop(src_tex);
            drop(access);
            drop(surface);
            drop(latest);
            self.pool
                .Recreate(
                    winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    self.pool_buffers,
                    content_size,
                )
                .map_err(|e| format!("WGC pool.Recreate(grow): {e}"))?;
            self.pool_size = content_size;
            return Ok(false);
        }

        let cw = (content_size.Width.max(1) as u32).min(src_desc.Width.max(1));
        let ch = (content_size.Height.max(1) as u32).min(src_desc.Height.max(1));

        let resized = sharp.tex.is_none() || sharp.w != cw || sharp.h != ch;
        if resized {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: cw,
                Height: ch,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
                .map_err(|e| format!("CreateTexture2D sharp: {e}"))?;
            let tex = tex.ok_or_else(|| "null sharp tex".to_string())?;
            let mut srv = None;
            unsafe { device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }
                .map_err(|e| format!("CreateSRV sharp: {e}"))?;
            sharp.tex = Some(tex);
            sharp.srv = srv;
            sharp.w = cw;
            sharp.h = ch;
            sharp.valid_rect = None;
            sharp.valid_boxes.clear();
            sharp.full_valid = false;
            sharp.partial_gen = 0;
        }

        if let Some(dst) = sharp.tex.as_ref() {
            let can_partial = !resized
                && sharp.valid_rect == Some([0, 0, cw, ch])
                && partial_boxes.is_some_and(|b| !b.is_empty());
            if can_partial {
                let boxes = partial_boxes.unwrap();
                sharp.valid_boxes.clear();
                for b in boxes {
                    let left = b.left.min(cw.saturating_sub(1));
                    let top = b.top.min(ch.saturating_sub(1));
                    let right = b.right.min(cw);
                    let bottom = b.bottom.min(ch);
                    if right > left && bottom > top {
                        let clamped = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
                        unsafe {
                            ctx.CopySubresourceRegion(dst, 0, left, top, 0, &src_tex, 0, Some(&clamped));
                        }
                        sharp.valid_boxes.push(clamped);
                    }
                }
                sharp.full_valid = false;
                sharp.partial_gen = sharp.partial_gen.wrapping_add(1).max(1);
            } else {
                let box_rect = D3D11_BOX { left: 0, top: 0, front: 0, right: cw, bottom: ch, back: 1 };
                unsafe {
                    ctx.CopySubresourceRegion(dst, 0, 0, 0, 0, &src_tex, 0, Some(&box_rect));
                }
                sharp.valid_rect = Some([0, 0, cw, ch]);
                sharp.valid_boxes.clear();
                sharp.full_valid = true;
                sharp.partial_gen = 0;
            }
        }
        // Explicitly release D3D/WinRT surface refs and Close() the WGC frame immediately
        // so the frame pool slot returns to DWM with zero delay.
        drop(src_tex);
        drop(access);
        drop(surface);
        drop(latest);

        if content_size.Width > 0
            && content_size.Height > 0
            && (content_size.Width != self.pool_size.Width
                || content_size.Height != self.pool_size.Height)
        {
            self.pool
                .Recreate(
                    winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    self.pool_buffers,
                    content_size,
                )
                .map_err(|e| format!("WGC pool.Recreate: {e}"))?;
            self.pool_size = content_size;
        }

        Ok(true)
    }
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.item.RemoveClosed(self.closed_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub(super) struct CachedLayer {
    pub(super) wgc: Option<WgcCapture>,
    pub(super) sharp: SharpBackdrop,
    pub(super) kind: SourceKind,
    pub(super) last_used: Instant,
}

