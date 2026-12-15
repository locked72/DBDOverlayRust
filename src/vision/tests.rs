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
