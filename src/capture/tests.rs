use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;


#[test]
fn game_detection_excludes_utilities_whose_names_contain_the_game_title() {
    for game in ["DeadByDaylight.exe", "DeadByDaylight-Win64-Shipping.exe",
                 "DEADBYDAYLIGHT-EGS-SHIPPING.EXE", "DeadByDaylight-WinGDK-Shipping.exe"] {
        assert!(is_dbd_process_name(game));
    }
    for other in ["MyDeadByDaylightOverlay.exe", "DeadByDaylightHelper.exe",
                  "DeadByDaylight-Settings.exe", "DeadByDaylight-Win64-Shipping.exe.bak"] {
        assert!(!is_dbd_process_name(other));
    }
}

fn make_patterned_frame(width: u32, height: u32) -> Frame {
    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height {
        let row = (y as usize) * (width as usize) * 4;
        for x in 0..width {
            let i = row + (x as usize) * 4;
            bgra[i] = (x & 0xFF) as u8;
            bgra[i + 1] = (y & 0xFF) as u8;
            bgra[i + 2] = ((x.wrapping_mul(3) ^ y.wrapping_mul(7)) & 0xFF) as u8;
            bgra[i + 3] = 255;
        }
    }
    Frame::from_bgra(width, height, bgra)
}

#[test]
fn viewport_removes_confirmed_bars_and_preserves_negative_desktop_origin() {
    let raster = |w, h, left, top, width, height| {
        let mut f = Frame::from_bgra_at(w, h, vec![0; (w * h * 4) as usize], -3440, 120, Instant::now());
        for y in top..top + height {
            for x in left..left + width {
                f.bgra_mut()[((y * w + x) * 4) as usize] = 48;
            }
        }
        f
    };
    let pillarbox = raster(344, 144, 44, 0, 256, 144).into_game_view();
    assert_eq!((pillarbox.origin_x, pillarbox.origin_y, pillarbox.width, pillarbox.height),
        (-3396, 120, 256, 144));
    let letterbox = raster(160, 120, 0, 15, 160, 90).into_game_view();
    assert_eq!((letterbox.origin_x, letterbox.origin_y, letterbox.width, letterbox.height),
        (-3440, 135, 160, 90));
    let wide_hud = raster(344, 144, 0, 0, 344, 144).into_game_view();
    assert_eq!((wide_hud.width, wide_hud.height), (344, 144));
    let roi = recent_roi(&wide_hud, -3420, 140, 80, 50).unwrap();
    assert_eq!((roi.origin_x, roi.origin_y, roi.width, roi.height), (-3420, 140, 80, 50));
}

#[test]
fn physical_capture_geometry_keeps_rois_inside_each_supported_viewport() {
    for (width, height) in [(1280, 720), (1280, 1024), (1600, 900),
        (1920, 1080), (1920, 1200), (2560, 1440), (2560, 1600),
        (3440, 1440), (3840, 2160)]
    {
        let (fitted_w, fitted_h) = ((height * 16 + 4) / 9, (width * 9 + 8) / 16);
        let active_w = width.min(fitted_w);
        let active_h = height.min(fitted_h);
        let (left, top) = ((width - active_w) / 2, (height - active_h) / 2);
        let mut bgra = vec![0; (width * height * 4) as usize];
        for y in top..top + active_h {
            let offset = ((y * width + left) * 4) as usize;
            bgra[offset..offset + (active_w * 4) as usize].fill(48);
        }
        let frame = Frame::from_bgra_at(width as u32, height as u32, bgra, -3800, 120, Instant::now());
        let view = frame.into_game_view();
        assert_eq!(
            (view.origin_x, view.origin_y, view.width, view.height),
            (-3800 + left, 120 + top, active_w as u32, active_h as u32),
            "{width}×{height}"
        );
        let (x, y, w, h) = crate::map_overlay::map_intro_region(active_w, active_h);
        assert!(view.crop(x, y, w, h).is_valid());
        let hex_width = crate::hex_tracker::hex_strip_width(active_w, active_h);
        assert!(view.crop(active_w - hex_width, 0, hex_width, active_h).is_valid());
    }
}

#[test]
fn cached_dxgi_frame_and_roi_reads_share_buffer_without_full_clones() {
    let mut cap = ScreenCapturer::new();
    let mut source = make_patterned_frame(1920, 1080);
    source.present_seq = 42;
    let returned = cap.cache_dxgi_frame(source);
    let reused = cap.reuse_cached_dxgi_frame().expect("cached frame within 2.5s");
    let hud_roi = cap.capture_rect(0, 0, 691, 1080);
    let end_roi = cap.capture_rect(1344, 885, 576, 195);
    let nested_horn = hud_roi.crop(56, 382, 144, 144);
    let full_tab = cap.capture_rect(0, 0, 1920, 1080);
    assert_eq!(nested_horn.present_seq, 42, "Frame::crop must preserve present_seq");

    assert!(
        returned.shares_pixel_buffer(&reused),
        "caching and reusing DXGI frame must share backing pixel buffer without cloning"
    );
    assert!(
        returned.shares_pixel_buffer(&hud_roi)
            && returned.shares_pixel_buffer(&end_roi)
            && returned.shares_pixel_buffer(&nested_horn)
            && returned.shares_pixel_buffer(&full_tab),
        "ROI, nested crop, and full-window reads from cached frame must share backing pixel buffer"
    );
    assert_eq!(end_roi.pixel_bgr(17, 23), returned.pixel_bgr(1344 + 17, 885 + 23));
    assert_eq!(nested_horn.pixel_bgr(11, 29), returned.pixel_bgr(56 + 11, 382 + 29));
    let end_contig = end_roi.contiguous_bgra();
    assert_eq!(end_contig.len(), 576 * 195 * 4);
    let px_off = (23 * 576 + 17) * 4;
    assert_eq!(
        (end_contig[px_off], end_contig[px_off + 1], end_contig[px_off + 2]),
        end_roi.pixel_bgr(17, 23)
    );

    // Verify live GDI fallback + live ScreenCapturer (DXGI or GDI) also return valid frames & ROIs.
    let gdi_roi = capture_gdi_rect(0, 0, 160, 90);
    assert!(gdi_roi.is_valid() && gdi_roi.width == 160 && gdi_roi.height == 90);
    let gdi_sub = gdi_roi.crop(12, 10, 48, 32);
    assert!(gdi_roi.shares_pixel_buffer(&gdi_sub));
    assert_eq!(gdi_sub.pixel_bgr(5, 7), gdi_roi.pixel_bgr(17, 17));

    let mut live = ScreenCapturer::new();
    let live_full = live.capture_desktop();
    assert!(live_full.is_valid());
    let live_roi = live.capture_rect(10, 14, 128, 96);
    assert!(live_roi.is_valid() && live_roi.width == 128 && live_roi.height == 96);
    if live_roi.shares_pixel_buffer(&live_full) {
        assert_eq!(live_roi.pixel_bgr(9, 13), live_full.pixel_bgr(19, 27));
    }
    let mut strips = ScreenCapturer::new();
    let hud = (0..3).find_map(|_| {
        let frame = strips.capture_hud_strip(10, 14, 128, 96);
        frame.is_valid().then_some(frame)
    });
    if let Some(hud) = hud {
        assert_eq!((hud.origin_x, hud.origin_y, hud.width, hud.height), (10, 14, 128, 96));
        assert_eq!(hud.contiguous_bgra().len(), 128 * 96 * 4);
    } else {
        // Some noninteractive Windows sessions produce no DXGI desktop presents.
        assert!(strips.using_dxgi);
    }
}

#[test]
fn benchmark_frame_copy_1080p_and_1440p() {
    use std::hint::black_box;
    for &(label, w, h) in &[("1080p", 1920u32, 1080u32), ("1440p", 2560u32, 1440u32)] {
        let base = make_patterned_frame(w, h);
        let mut cap = ScreenCapturer::new();

        let hud_w = ((w as f32 * 0.36).round() as i32).max(320);
        let map_y = (h as f32 * 0.66) as i32;
        let map_w = (w as f32 * 0.56) as i32;
        let map_h = (h as f32 * 0.32) as i32;
        let end_x = (w as f32 * 0.70) as i32;
        let end_y = (h as f32 * 0.82) as i32;
        let end_w = w as i32 - end_x;
        let end_h = h as i32 - end_y;

        // Warmup
        for _ in 0..15 {
            let fresh = Frame { captured_at: Instant::now(), ..base.clone() };
            let out = cap.cache_dxgi_frame(fresh);
            let hud = cap.capture_rect(0, 0, hud_w, h as i32);
            let map = cap.capture_rect(0, map_y, map_w, map_h);
            let end = cap.capture_rect(end_x, end_y, end_w, end_h);
            black_box((out.pixel_bgr(10, 10), hud.pixel_bgr(5, 5), map.pixel_bgr(5, 5), end.pixel_bgr(5, 5)));
        }

        let iters = 200u32;
        // Pre-build fresh input frames outside the timed region so we measure ONLY cache + ROI/reuse overhead!
        let mut tick_us_sum = 0.0f64;
        let mut full_us_sum = 0.0f64;
        let mut reuse_us_sum = 0.0f64;

        for _ in 0..iters {
            let fresh_a = Frame { captured_at: Instant::now(), ..base.clone() };
            let t0 = Instant::now();
            let out = cap.cache_dxgi_frame(fresh_a);
            let hud = cap.capture_rect(0, 0, hud_w, h as i32);
            let map = cap.capture_rect(0, map_y, map_w, map_h);
            let end = cap.capture_rect(end_x, end_y, end_w, end_h);
            let horn = hud.crop(56, 382, 144, 144);
            black_box((
                out.pixel_bgr(10, 10),
                hud.pixel_bgr(120, 450),
                map.pixel_bgr(60, 40),
                end.pixel_bgr(30, 20),
                horn.pixel_bgr(72, 72),
            ));
            tick_us_sum += t0.elapsed().as_secs_f64() * 1_000_000.0;

            let fresh_b = Frame { captured_at: Instant::now(), ..base.clone() };
            let t1 = Instant::now();
            let out_b = cap.cache_dxgi_frame(fresh_b);
            let pablo_full = cap.capture_rect(0, 0, w as i32, h as i32);
            let tab_full = cap.capture_rect(0, 0, w as i32, h as i32);
            black_box((
                out_b.pixel_bgr(0, 0),
                pablo_full.pixel_bgr(w / 2, h / 2),
                tab_full.pixel_bgr(744, 255),
            ));
            full_us_sum += t1.elapsed().as_secs_f64() * 1_000_000.0;

            let t2 = Instant::now();
            let reused = cap.reuse_cached_dxgi_frame().unwrap();
            let small = reused.crop(56, 382, 144, 144);
            black_box(small.pixel_bgr(20, 20));
            reuse_us_sum += t2.elapsed().as_secs_f64() * 1_000_000.0;
        }

        println!(
            "BENCH_{label} ({w}x{h}): cache+3ROIs={:.2} us/iter | cache+Pablo+Tab={:.2} us/iter | timeout_reuse+horn={:.2} us/iter",
            tick_us_sum / iters as f64,
            full_us_sum / iters as f64,
            reuse_us_sum / iters as f64,
        );
    }
}

#[test]
fn lifted_reshade_black_bars_are_trimmed_by_into_game_view() {
    // 2560x1080 (21:9) with ReShade lifted-black pillarboxes RGB=(28, 26, 30) around a 1920x1080 gameplay center
    let (w, h) = (2560u32, 1080u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            if x < 320 || x >= 2240 {
                bgra[i] = 30;
                bgra[i + 1] = 26;
                bgra[i + 2] = 28;
                bgra[i + 3] = 255;
            } else {
                bgra[i] = 70;
                bgra[i + 1] = 95;
                bgra[i + 2] = 110;
                bgra[i + 3] = 255;
            }
        }
    }
    let frame = Frame::from_bgra_at(w, h, bgra, 0, 0, Instant::now());
    let view = frame.into_game_view();
    assert_eq!((view.width, view.height), (1920, 1080));
    assert_eq!((view.origin_x, view.origin_y), (320, 0));
}

#[test]
fn frame_into_compact_is_zero_copy_for_tight_strip_and_compacts_strided_crop() {
    let tight = Frame::from_bgra(64, 32, vec![128u8; 64 * 32 * 4]);
    let ptr_before = Arc::as_ptr(&tight.bgra);
    let compact_tight = tight.into_compact();
    assert_eq!(Arc::as_ptr(&compact_tight.bgra), ptr_before, "already-compact frame must be zero-copy");

    let big = Frame::from_bgra(256, 128, vec![42u8; 256 * 128 * 4]);
    let mut crop = big.crop(16, 8, 64, 32);
    crop.present_seq = 77;
    assert_eq!(crop.bgra.len(), 256 * 128 * 4);
    let compact_crop = crop.into_compact();
    assert_eq!(compact_crop.width, 64);
    assert_eq!(compact_crop.height, 32);
    assert_eq!(compact_crop.stride_bytes, 64 * 4);
    assert_eq!(compact_crop.offset_bytes, 0);
    assert_eq!(compact_crop.bgra.len(), 64 * 32 * 4);
    assert_eq!(compact_crop.present_seq, 77, "into_compact must preserve present_seq");
    assert_eq!(compact_crop.pixel_bgr(0, 0), (42, 42, 42));
}

#[test]
fn dxgi_failed_init_honors_backoff_and_bgra_pool_isolates_roi_from_fullscreen() {
    let mut cap = ScreenCapturer::new();
    // `output` is None, so `init_dxgi` fails immediately — `ensure_dxgi` must honor the fast
    // transient mode-switch ladder (`150ms -> 350ms -> 750ms -> 2s -> 5s -> 10s`) without 60Hz thrashing!
    cap.ensure_dxgi();
    assert_eq!(cap.dxgi_init_failures, 1);
    assert!(cap.last_dxgi_retry.elapsed() < Duration::from_secs(1));
    assert_eq!(cap.dxgi_retry_cooldown(), Duration::from_millis(150));
    assert!(cap.is_in_transient_dxgi_retry(), "1st failure must stay in transient DXGI retry");
    // Second call immediately after must be skipped by backoff (no failure increment)
    cap.ensure_dxgi();
    assert_eq!(cap.dxgi_init_failures, 1, "ensure_dxgi must not thrash init_dxgi during cooldown");
    cap.dxgi_init_failures = 3;
    assert_eq!(cap.dxgi_retry_cooldown(), Duration::from_millis(750));
    assert!(cap.is_in_transient_dxgi_retry());
    cap.dxgi_init_failures = 4;
    assert_eq!(cap.dxgi_retry_cooldown(), Duration::from_secs(2));
    assert!(!cap.is_in_transient_dxgi_retry(), "after 3 fast attempts GDI fallback must unlock");

    // Deferred post-Alt+Tab init prevents t=0ms mode-switch races and reports transient retry.
    cap.reset_dxgi();
    cap.defer_dxgi_init(Duration::from_millis(200));
    assert!(cap.is_in_transient_dxgi_retry());
    cap.ensure_dxgi();
    assert_eq!(cap.dxgi_init_failures, 0, "deferred init must not count as a failure");

    // Bucketed pool: 4K HUD/Hex/Map strips (6-8 MiB <= 10 MiB) stay in `roi_bgra_pool` (cap 10),
    // while 1440p/4K full-screen Tab captures (> 10 MiB) stay isolated in `full_bgra_pool` (cap 4).
    let roi_4k_strip_len = 8 * 1024 * 1024;
    let full_4k_len = 3840 * 2160 * 4;
    let mut held_roi = Vec::new();
    for _ in 0..8 {
        held_roi.push(cap.checkout_bgra_buf(roi_4k_strip_len));
    }
    for b in held_roi {
        cap.checkin_bgra_buf(b);
    }
    let mut held_full = Vec::new();
    for _ in 0..5 {
        held_full.push(cap.checkout_bgra_buf(full_4k_len));
    }
    for b in held_full {
        cap.checkin_bgra_buf(b);
    }
    assert!(cap.full_bgra_pool.len() <= ScreenCapturer::FULL_POOL_CAP);
    assert_eq!(cap.roi_bgra_pool.len(), 8, "4K ROI strips must fit in 10-slot ROI pool without eviction");
    assert!(cap.roi_bgra_pool.iter().all(|b| b.capacity() <= ScreenCapturer::FULL_POOL_THRESHOLD));
}

#[test]
fn async_tab_ring_and_qpc_monotonicity_and_watchdog_resets() {
    let q0 = query_qpc();
    let q1 = query_qpc();
    assert!(q0 > 0 && q1 >= q0, "QueryPerformanceCounter must be positive & monotonic");

    let mut cap = ScreenCapturer::new();
    assert!(!cap.has_tab_async_pending());
    assert!(matches!(cap.try_read_tab_async(), AsyncTabReadback::None));
    assert_eq!(
        cap.enqueue_tab_async(0, 0, 0, 100, Some(q0), 1),
        AsyncEnqueueResult::FallbackGdi
    );
    assert_eq!(
        cap.enqueue_tab_async(0, 0, 100, -1, Some(q0), 2),
        AsyncEnqueueResult::FallbackGdi
    );
    cap.note_watchdog_reset();
    cap.note_watchdog_reset();
    assert_eq!(cap.watchdog_resets, 2);
    cap.clear_tab_async_pending();
    assert!(!cap.has_tab_async_pending());
}

#[test]
fn dxgi_reset_and_live_present_tracking_recover_cleanly_after_alt_tab() {
    let mut cap = ScreenCapturer::new();
    let before = Instant::now();
    assert!(!cap.has_live_present_since(before));
    cap.last_live_present_at = Some(before);
    assert!(cap.has_live_present_since(before));

    // Simulate stale state & error backoff, then verify `reset_dxgi_and_output` clears backoff & output
    cap.consecutive_timeouts = 15;
    cap.bounds_mismatch_streak = 4;
    cap.last_dxgi_retry = Instant::now();
    cap.reset_dxgi_and_output();
    assert_eq!(cap.consecutive_timeouts, 0);
    assert_eq!(cap.bounds_mismatch_streak, 0);
    assert!(cap.output.is_none());
    assert!(
        cap.last_dxgi_retry.elapsed() > Duration::from_secs(2),
        "explicit reset_dxgi_and_output must clear retry backoff for immediate post-Alt-Tab recovery"
    );

    // Verify `shadow_matches_latest_present` stays false when `present_seq` advances past `gpu_shadow_seq`
    cap.present_seq = 5;
    cap.gpu_shadow_seq = 5;
    cap.gpu_shadow_at = Some(Instant::now());
    assert!(!cap.shadow_matches_latest_present(), "no shadow texture means not fresh");
    cap.present_seq = 6;
    assert!(!cap.shadow_matches_latest_present(), "advancing present_seq must invalidate NoChangeTimeout shadow match");

    // Verify async HUD batch readback returns None when idle and rejects invalid rects cleanly
    assert!(matches!(cap.try_read_hud_batch_async(), AsyncHudReadback::None));
    assert_eq!(
        cap.enqueue_hud_batch_async((0, 0, 0, 100), None, None, None),
        AsyncEnqueueResult::FallbackGdi
    );
    assert_eq!(
        cap.enqueue_hud_batch_async((0, 0, 100, 100), Some((0, 0, -5, 100)), None, None),
        AsyncEnqueueResult::FallbackGdi
    );
    assert_eq!(
        cap.enqueue_hud_batch_async((0, 0, 100, 100), None, Some((0, 0, 50, 0)), None),
        AsyncEnqueueResult::FallbackGdi
    );
    cap.clear_hud_async_pending();
    assert!(matches!(cap.try_read_hud_batch_async(), AsyncHudReadback::None));

    // Verify deferred DXGI ReleaseFrame bookkeeping resets cleanly on reset_dxgi()
    cap.frame_acquired = true;
    cap.reset_dxgi();
    assert!(!cap.frame_acquired, "reset_dxgi must clear deferred frame ownership");

    // Exercise consecutive live captures with deferred ReleaseFrame() -> AcquireNextFrame()
    let mut live = ScreenCapturer::new();
    let f1 = live.capture_rect(0, 0, 128, 96);
    assert!(f1.is_valid());
    let f2 = live.capture_rect_fresh(0, 0, 128, 96);
    assert!(f2.is_valid());
    let _ = live.enqueue_hud_batch_async((0, 0, 128, 96), None, None, None);
    let _ = live.try_read_hud_batch_async();
    live.reset_dxgi();
    assert!(!live.frame_acquired);
}

#[test]
fn letterbox_1920x1200_survives_overlays_reshade_edge_bleed_and_rtss() {
    let (w, h) = (1920u32, 1200u32);
    let make_frame = |bar_v: u8, active_v: u8| -> Frame {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let v = if (60..1140).contains(&y) { active_v } else { bar_v };
            let row = (y as usize) * (w as usize) * 4;
            for x in 0..w {
                let i = row + (x as usize) * 4;
                bgra[i] = v;
                bgra[i + 1] = v;
                bgra[i + 2] = v;
                bgra[i + 3] = 255;
            }
        }
        Frame::from_bgra_at(w, h, bgra, 0, 0, Instant::now())
    };

    // 1. 1920x1200 with 60px bars + our own 560px 1v1 Timer overlay in top bar + 1px edge bleed + RTSS FPS box (~18%)
    let mut f = make_frame(0, 92);
    {
        let raw = f.bgra_mut();
        // Simulated own 1v1 Timer at (680, 14, 560, 44) inside top black bar
        for y in 14..58usize {
            for x in 680..1240usize {
                let i = (y * 1920 + x) * 4;
                raw[i..i + 3].copy_from_slice(&[240, 220, 210]);
            }
        }
        // Simulated unmasked third-party RTSS/Steam FPS counter in top-left corner (0..300, 0..56 = ~15.6%)
        for y in 0..56usize {
            for x in 0..300usize {
                let i = (y * 1920 + x) * 4;
                raw[i..i + 3].copy_from_slice(&[0, 255, 255]);
            }
        }
        // 1px bright bleed along active border rows y=59 and y=1140
        for y in [59usize, 1140usize] {
            for x in 0..1920usize {
                let i = (y * 1920 + x) * 4;
                raw[i..i + 3].copy_from_slice(&[80, 80, 80]);
            }
        }
    }
    let own_overlays = [(680, 14, 560, 44)];
    assert!(
        !f.bars_have_bright_content(&own_overlays),
        "black bars with masked own overlay + RTSS counter must NOT look like bright native game content"
    );
    let view = f.into_game_view_masked(&own_overlays);
    assert_eq!((view.origin_x, view.origin_y, view.width, view.height), (0, 60, 1920, 1080));
    assert_eq!(view.viewport_size, Some((1920, 1080)));

    // 2. ReShade lifted-black bars (+28) at 1920x1200 with own overlay masked
    let mut reshade = make_frame(28, 95);
    {
        let raw = reshade.bgra_mut();
        for y in 14..58usize {
            for x in 680..1240usize {
                let i = (y * 1920 + x) * 4;
                raw[i..i + 3].copy_from_slice(&[235, 235, 235]);
            }
        }
    }
    let rview = reshade.into_game_view_masked(&own_overlays);
    assert_eq!((rview.origin_x, rview.origin_y, rview.width, rview.height), (0, 60, 1920, 1080));

    // 3. Dark loading / Nightfall frame: bars_have_bright_content MUST be false so sticky hud_view is NOT wiped!
    let dark_loading = make_frame(0, 6);
    assert!(!dark_loading.bars_have_bright_content(&[]));

    // 4. Genuine native 1920x1200 full-screen frame: bars_have_bright_content is true and frame is kept uncropped!
    let native_full = make_frame(110, 115);
    assert!(native_full.bars_have_bright_content(&[]));
    let nview = native_full.into_game_view_masked(&[]);
    assert_eq!((nview.origin_x, nview.origin_y, nview.width, nview.height), (0, 0, 1920, 1200));
}

#[test]
fn game_viewport_modes_and_stretched_projections() {
    use crate::config::{Config, GameViewportMode};

    let client_1200 = WindowRect { hwnd: 1, pid: 2, x: 100, y: 40, width: 1920, height: 1200 };
    assert!(is_non_16x9_rect(client_1200));
    assert_eq!(
        centered_16x9_rect(client_1200),
        WindowRect { hwnd: 1, pid: 2, x: 100, y: 100, width: 1920, height: 1080 }
    );

    // 1. Force16x9Bars
    let mut cfg = Config::default();
    cfg.game_viewport_mode = GameViewportMode::Force16x9Bars;
    let vp_bars = GameViewport::resolve(client_1200, &cfg, None);
    assert_eq!(vp_bars.phys, WindowRect { hwnd: 1, pid: 2, x: 100, y: 100, width: 1920, height: 1080 });
    assert!(!vp_bars.is_stretched());
    assert_eq!((vp_bars.logical_w, vp_bars.logical_h), (1920, 1080));

    // 2. NativeFull
    cfg.game_viewport_mode = GameViewportMode::NativeFull;
    let vp_native = GameViewport::resolve(client_1200, &cfg, Some(vp_bars.phys));
    assert_eq!(vp_native.phys, client_1200);
    assert!(!vp_native.is_stretched());

    // 3. Stretched 4:3 (1440x1080 stretched onto 1920x1080)
    let client_1080 = WindowRect { hwnd: 1, pid: 2, x: 0, y: 0, width: 1920, height: 1080 };
    cfg.game_viewport_mode = GameViewportMode::Stretched;
    cfg.game_render_width = 1440;
    cfg.game_render_height = 1080;
    let vp_st = GameViewport::resolve(client_1080, &cfg, None);
    assert!(vp_st.is_stretched());
    assert_eq!((vp_st.logical_w, vp_st.logical_h), (1440, 1080));
    assert!((vp_st.scale_x() - (1920.0 / 1440.0)).abs() < 1e-4);
    assert!((vp_st.scale_y() - 1.0).abs() < 1e-4);
    assert_eq!(vp_st.logical_to_phys_pt(720, 540), (960, 540));
    assert_eq!(vp_st.logical_to_phys_rect(0, 0, 345, 1080), (0, 0, 460, 1080));
    let phys_ov = (0, 500, 160, 80);
    let log_ov = vp_st.phys_rect_to_logical_screen(phys_ov.0, phys_ov.1, phys_ov.2, phys_ov.3);
    assert_eq!(log_ov, (0, 500, 120, 80));

    // Normalization stamps viewport_size both when stretched and when unstretched!
    let raw_strip = Frame::from_bgra_at(460, 1080, vec![80; 460 * 1080 * 4], 0, 0, Instant::now());
    let norm_strip = vp_st.normalize_roi_frame(raw_strip, 0, 0, 345, 1080);
    assert_eq!((norm_strip.width, norm_strip.height), (345, 1080));
    assert_eq!(norm_strip.viewport_size, Some((1440, 1080)));
    assert!((norm_strip.ui_ref_scale() - 0.75).abs() < 1e-4);
    // UE5 bottom-anchored HUD Y at 1440x1080 (res_k = 0.75): 1080 - 0.75*(5 + (1075 - 454)) = 610.5
    assert!((norm_strip.hud_y_px(454.0, 100) - 610.5).abs() < 0.1);

    // 4. Custom crop clamping + optional stretch
    cfg.game_viewport_mode = GameViewportMode::Custom;
    cfg.game_crop_x = 0;
    cfg.game_crop_y = 60;
    cfg.game_crop_w = 9999; // clamped to client width
    cfg.game_crop_h = 1080;
    cfg.game_custom_stretch = true;
    cfg.game_render_width = 1280;
    cfg.game_render_height = 960;
    let vp_custom = GameViewport::resolve(client_1200, &cfg, None);
    assert_eq!(vp_custom.phys, WindowRect { hwnd: 1, pid: 2, x: 100, y: 100, width: 1920, height: 1080 });
    assert_eq!((vp_custom.logical_w, vp_custom.logical_h), (1280, 960));
    assert!(vp_custom.is_stretched());
    assert!((vp_custom.ui_ref_scale() - (1280.0 / 1920.0)).abs() < 1e-4);

    // 5. 1px dimension delta (`!is_stretched()`) and right/bottom edge ROIs must NEVER overshoot `vp.phys`!
    let vp_1px = GameViewport::new(
        WindowRect { hwnd: 1, pid: 2, x: 1, y: 0, width: 1919, height: 1080 },
        1920,
        1080,
    );
    assert!(!vp_1px.is_stretched());
    let (rx, ry, rw, rh) = vp_1px.logical_to_phys_rect(1337, 0, 583, 1080);
    assert!(rx >= vp_1px.phys.x && ry >= vp_1px.phys.y);
    assert!(
        rx + rw <= vp_1px.phys.x + vp_1px.phys.width && ry + rh <= vp_1px.phys.y + vp_1px.phys.height,
        "1px delta ROI ({rx},{ry},{rw}x{rh}) must stay strictly inside phys {:?}",
        vp_1px.phys
    );
    let (ex, ey, ew, eh) = vp_1px.logical_to_phys_rect(1920, 1080, 10, 10);
    assert!(ex + ew <= vp_1px.phys.x + vp_1px.phys.width && ey + eh <= vp_1px.phys.y + vp_1px.phys.height);
}

#[test]
fn hud_acquire_returns_to_input_polling_during_gameplay() {
    let mut cap = ScreenCapturer::new();
    cap.dupl_init_grace_probes = 3;
    assert_eq!(cap.hud_acquire_timeout_ms(), 2);
    cap.dupl_init_grace_probes = 0;
    cap.last_live_present_at = Some(Instant::now());
    assert_eq!(cap.hud_acquire_timeout_ms(), 0);
    cap.last_live_present_at = None;
    cap.frame_acquired = true;
    assert_eq!(cap.hud_acquire_timeout_ms(), 0);
    cap.frame_acquired = false;
    assert_eq!(cap.hud_acquire_timeout_ms(), 1);
}

#[test]
fn dbd_candidate_selection_prefers_shipping_then_foreground_then_area() {
    let launcher_big = DbdCandidate {
        rect: WindowRect { hwnd: 1, pid: 10, x: 0, y: 0, width: 1920, height: 1080 },
        is_shipping: false,
        is_foreground: true,
    };
    let shipping_bg_720p = DbdCandidate {
        rect: WindowRect { hwnd: 2, pid: 20, x: 0, y: 0, width: 1280, height: 720 },
        is_shipping: true,
        is_foreground: false,
    };
    let shipping_fg_720p = DbdCandidate {
        rect: WindowRect { hwnd: 3, pid: 20, x: 0, y: 0, width: 1280, height: 720 },
        is_shipping: true,
        is_foreground: true,
    };

    // Real shipping game window ALWAYS beats the DeadByDaylight.exe launcher even if smaller & background
    assert_eq!(
        pick_best_dbd_candidate(&[launcher_big, shipping_bg_720p]).map(|c| c.rect.hwnd),
        Some(2)
    );
    // Among shipping windows, foreground beats background
    assert_eq!(
        pick_best_dbd_candidate(&[shipping_bg_720p, shipping_fg_720p]).map(|c| c.rect.hwnd),
        Some(3)
    );
    assert!(is_dbd_shipping_process_name("DeadByDaylight-Win64-Shipping.exe"));
    assert!(is_dbd_shipping_process_name("DeadByDaylight-EGS-Shipping.exe"));
    assert!(!is_dbd_shipping_process_name("DeadByDaylight.exe"));
    assert_eq!(dbd_process_kind("DeadByDaylight.exe"), DbdProcessKind::LauncherOnly);
    assert_eq!(dbd_process_kind("DeadByDaylight-Win64-Shipping.exe"), DbdProcessKind::Shipping);
    assert_eq!(dbd_process_kind("notepad.exe"), DbdProcessKind::None);
}

#[test]
fn window_origin_rejects_minimized_sentinels_but_allows_negative_monitors() {
    assert!(!is_valid_window_origin(-32000, -32000));
    assert!(!is_valid_window_origin(-32000, 0));
    assert!(!is_valid_window_origin(0, -32000));
    assert!(is_valid_window_origin(-3840, 0));
    assert!(is_valid_window_origin(-1920, -1080));
    assert!(is_valid_window_origin(0, 0));

    let monitors = [
        MonitorSnap { x: 0, y: 0, width: 1280, height: 720, dpi_x: 96, primary: true },
        MonitorSnap { x: 1280, y: 0, width: 1920, height: 1080, dpi_x: 96, primary: false },
    ];
    assert!(is_rect_filling_monitor(0, 0, 1280, 720, &monitors));
    assert!(is_rect_filling_monitor(1280, 0, 1920, 1080, &monitors));
    assert!(!is_rect_filling_monitor(40, 40, 1200, 680, &monitors));
    assert!(!all_monitor_rects().is_empty());

    // H5: Independent full-scan timer ensures foreground launcher rescans for Shipping every 500ms
    let t0 = Instant::now();
    assert!(should_rescan_from_launcher(None, t0));
    assert!(!should_rescan_from_launcher(Some(t0), t0 + Duration::from_millis(250)));
    assert!(should_rescan_from_launcher(Some(t0), t0 + Duration::from_millis(500)));

    // Invalid / closed HWND must NEVER be misclassified as borderless/popup (`style == 0` guard)
    assert!(!is_window_borderless_or_popup_style(0));
    assert!(!is_window_borderless_or_popup_style(0x0012_3456));
}

#[test]
fn wedged_dxgi_counts_cold_timeouts_and_alternates_to_legacy_on_first_reset() {
    let mut cap = ScreenCapturer::new();
    // Before any watchdog reset -> DuplicateOutput1 preferred; on reset #1 -> immediately try legacy!
    assert!(!cap.should_prefer_legacy_dupl());
    cap.note_watchdog_reset();
    assert!(
        cap.should_prefer_legacy_dupl(),
        "first post-Alt+Tab watchdog reset must immediately try legacy DuplicateOutput"
    );
    cap.note_watchdog_reset();
    assert!(!cap.should_prefer_legacy_dupl());
    cap.note_watchdog_reset();
    assert!(cap.should_prefer_legacy_dupl());

    // After Alt+Tab reset (`dupl_init_grace_probes == 0`, `!frame_acquired`, zero live presents),
    // `hud_acquire_timeout_ms()` returns 1 AND `should_count_hud_timeout(1)` MUST return true so
    // the wedged-DXGI watchdog never deadlocks at `consecutive_timeouts == 3`!
    cap.dupl_init_grace_probes = 0;
    cap.frame_acquired = false;
    cap.last_live_present_at = None;
    assert_eq!(cap.hud_acquire_timeout_ms(), 1);
    assert!(
        cap.should_count_hud_timeout(1),
        "cold wedged 1ms probes with no live presents must count toward watchdog recovery"
    );

    // Recent live present (<1s) with 1ms idle probe does NOT spuriously count as wedged.
    cap.last_live_present_at = Some(Instant::now() - Duration::from_millis(400));
    assert!(!cap.should_count_hud_timeout(1));
    // Once stalled >= 1s with !frame_acquired, 1ms probes count again.
    cap.last_live_present_at = Some(Instant::now() - Duration::from_millis(1200));
    assert!(cap.should_count_hud_timeout(1));
    // Active/grace probes (0ms / 2ms) always count.
    assert!(cap.should_count_hud_timeout(0));
    assert!(cap.should_count_hud_timeout(2));
}

#[test]
fn astra_finding_11_post_focus_dupl_is_transient_and_zero_timeout_tab_recovers() {
    let mut cap = ScreenCapturer::new();
    let t0 = Instant::now();

    // 1. Even when `has_dupl == true`, post-focus recovery awaiting the first live present MUST
    //    report transient retry so TabCapture stays alive past 560ms until the 900ms reset fires!
    assert!(!cap.is_in_transient_dxgi_retry_at(t0, true));
    cap.post_focus_awaiting_present_since = Some(t0);
    assert!(
        cap.is_in_transient_dxgi_retry_at(t0 + Duration::from_millis(200), true),
        "post-focus duplication awaiting first live present must be treated as transient"
    );
    assert!(
        cap.is_in_transient_dxgi_retry_at(t0 + Duration::from_millis(1200), true),
        "transient retry must cover the 900ms verification reset window"
    );
    // Once the bounded post-focus window expires (2.5s), transient flag clears.
    assert!(!cap.is_in_transient_dxgi_retry_at(
        t0 + ScreenCapturer::POST_FOCUS_AWAITING_PRESENT_WINDOW,
        true
    ));
    // Once a real live present lands after `since`, transient flag immediately clears!
    cap.last_live_present_at = Some(t0 + Duration::from_millis(350));
    assert!(
        !cap.is_in_transient_dxgi_retry_at(t0 + Duration::from_millis(400), true),
        "first live present after focus return must end transient DXGI retry immediately"
    );

    // 2. Repeated zero-timeout Tab probes (e.g. held Tab after a shorter focus change) must
    //    trigger time-based recovery after >= 6 probes and >= 900ms with no live present.
    cap.last_live_present_at = Some(t0 - Duration::from_secs(2));
    cap.last_watchdog_reset = t0 - Duration::from_secs(10);
    for i in 0..5u64 {
        assert!(
            !cap.note_zero_timeout_tab_miss_at(t0 + Duration::from_millis(i * 100), true),
            "fewer than 6 probes / <900ms must not reset prematurely"
        );
    }
    // 6th probe at 500ms -> still < 900ms recovery age.
    assert!(!cap.note_zero_timeout_tab_miss_at(t0 + Duration::from_millis(500), true));
    // Probe at 900ms -> triggers zero-timeout watchdog recovery!
    assert!(
        cap.note_zero_timeout_tab_miss_at(t0 + Duration::from_millis(900), true),
        "repeated zero-timeout Tab probes stalled >=900ms must trigger DXGI recovery"
    );
    // Cooldown prevents immediate thrashing right after a reset.
    cap.last_watchdog_reset = t0 + Duration::from_millis(900);
    assert!(!cap.note_zero_timeout_tab_miss_at(t0 + Duration::from_millis(1200), true));
}
