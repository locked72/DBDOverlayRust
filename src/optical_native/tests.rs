use super::*;
use super::shaders::*;
use super::wgc::*;

#[test]
fn hlsl_shaders_compile_cleanly() {
    let vs_cp = compile_hlsl(COMPOSITE_HLSL, s!("vs_composite"), s!("vs_5_0"))
        .expect("vs_composite HLSL compiles");
    let ps_cp = compile_hlsl(COMPOSITE_HLSL, s!("ps_composite"), s!("ps_5_0"))
        .expect("ps_composite HLSL compiles");
    let vs_fs = compile_hlsl(KAWASE_HLSL, s!("vs_fullscreen"), s!("vs_5_0"))
        .expect("vs_fullscreen HLSL compiles");
    let ps_kw = compile_hlsl(KAWASE_HLSL, s!("ps_kawase"), s!("ps_5_0"))
        .expect("ps_kawase HLSL compiles");
    let vs_sf = compile_hlsl(LIQUID_GLASS_HLSL, s!("vs_surface"), s!("vs_5_0"))
        .expect("vs_surface HLSL compiles");
    let ps_lg = compile_hlsl(LIQUID_GLASS_HLSL, s!("ps_liquid_glass"), s!("ps_5_0"))
        .expect("ps_liquid_glass HLSL compiles");
    assert!(
        !vs_cp.is_empty()
            && !ps_cp.is_empty()
            && !vs_fs.is_empty()
            && !ps_kw.is_empty()
            && !vs_sf.is_empty()
            && !ps_lg.is_empty()
    );
}

#[test]
fn capture_uv_top_down_matches_frame_and_client_bounds() {
    let win = Source {
        kind: SourceKind::Window,
        id: "1".into(),
        x: 0,
        y: 0,
        w: 1920,
        h: 1032,
        client: [0, 32, 1920, 1000],
        win_rect: [0, 0, 1920, 1032],
        wallpaper: None,
    };
    let uv = capture_uv_top_down([710, 15, 480, 100], &win, 1920, 1032).expect("frame match");
    assert!((uv[0] - 710.0 / 1920.0).abs() < 1e-5);
    assert!((uv[1] - 15.0 / 1032.0).abs() < 1e-5);
    assert!((uv[2] - 480.0 / 1920.0).abs() < 1e-5);
    assert!((uv[3] - 100.0 / 1032.0).abs() < 1e-5);

    // Client-only texture aspect should select client rect.
    let uv_c = capture_uv_top_down([710, 32, 480, 100], &win, 1920, 1000).expect("client match");
    assert!((uv_c[1] - 0.0).abs() < 1e-5);

    // Narrow non-maximized Win32 window (e.g. Explorer 450x550) captured with 7 px invisible
    // resize shadow border (464x557) must align 1:1 to DWM frame bounds and crop the shadow.
    let explorer = Source {
        kind: SourceKind::Window,
        id: "2".into(),
        x: 420,
        y: 55,
        w: 450,
        h: 550,
        client: [421, 87, 448, 517],
        win_rect: [413, 55, 464, 557],
        wallpaper: None,
    };
    let (dst, src_uv) = resolve_layer_mapping(&explorer, 464, 557).expect("win_rect match");
    assert_eq!(dst, [420, 55, 450, 550]);
    assert!((src_uv[0] - 7.0 / 464.0).abs() < 1e-5);
    assert!((src_uv[1] - 0.0).abs() < 1e-5);
    assert!((src_uv[2] - 450.0 / 464.0).abs() < 1e-5);
    assert!((src_uv[3] - 550.0 / 557.0).abs() < 1e-5);

    // Wildly mismatched texture aspect should reject cleanly.
    assert!(capture_uv_top_down([710, 15, 480, 100], &win, 400, 1000).is_none());
}

#[test]
fn wallpaper_renderer_handles_solid_color_fallback() {
    let wp = Wallpaper {
        path: String::new(),
        position: 4,
        color: 0x00_33_22_11, // COLORREF 0x00BBGGRR => R=0x11, G=0x22, B=0x33
        monitor: [0, 0, 1920, 1080],
        layout: [0, 0, 1920, 1080],
    };
    let (w, h, bgra) = render_wallpaper_bgra(&wp);
    assert_eq!((w, h), (1920, 1080));
    assert_eq!(bgra.len(), 1920 * 1080 * 4);
    assert_eq!(&bgra[0..4], &[0x33, 0x22, 0x11, 0xFF]);
}

#[test]
fn native_d3d11_dcomp_pipeline_initializes_and_renders_wallpaper() {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
    };
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create()
        .expect("D3D11 + DirectComposition + HLSL pipeline initializes cleanly");
    // Verify SetLayeredWindowAttributes succeeds with WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED.
    let sla = unsafe { SetLayeredWindowAttributes(renderer.hwnd(), COLORREF(0), 255, LWA_ALPHA) };
    assert!(sla.is_ok(), "SetLayeredWindowAttributes failed: {sla:?}");

    // Upload a split two-tone backdrop (left: deep blue, right: bright amber) to verify
    // real GPU Kawase blur + bevel refraction + premultiplied alpha output.
    let (bw, bh) = (512u32, 256u32);
    let mut bgra = vec![0u8; (bw * bh * 4) as usize];
    for y in 0..bh {
        for x in 0..bw {
            let idx = ((y * bw + x) * 4) as usize;
            if x < bw / 2 {
                bgra[idx] = 210; // B
                bgra[idx + 1] = 80; // G
                bgra[idx + 2] = 30; // R
            } else {
                bgra[idx] = 40; // B
                bgra[idx + 1] = 190; // G
                bgra[idx + 2] = 245; // R
            }
            bgra[idx + 3] = 255;
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: bw,
        Height: bh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: bw * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe { renderer.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }
        .expect("create split backdrop");
    let tex = tex.unwrap();
    let mut srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }
        .expect("create split srv");
    let base_srv = srv.unwrap();

    // Test multi-layer GPU compositing with a translucent DBD Overlay Suite menu layer:
    // - Top-left outer rounded corner (0,0,0,0) must stay transparent (revealing bright base).
    // - Low-alpha canvas (alpha=30/255 like GLASS palette) must render as rich dark smoked
    //   acrylic (~88% occlusion) instead of washing out to 12% over the bright base.
    // - Solid white button (232,240,250,255) must stay 100% pure bright white.
    let (fw, fh) = (256u32, 128u32);
    let mut fg_bgra = vec![0u8; (fw * fh * 4) as usize];
    for y in 0..fh {
        for x in 0..fw {
            let idx = ((y * fw + x) * 4) as usize;
            if x < 16 && y < 16 {
                // Transparent DWM rounded corner outside menu window
                fg_bgra[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else if (80..180).contains(&x) && (40..90).contains(&y) {
                // Bright white button ("Запустить (F8)")
                fg_bgra[idx..idx + 4].copy_from_slice(&[250, 240, 232, 255]);
            } else {
                // Low-alpha Liquid Glass canvas (premultiplied B=6, G=4, R=3, A=30)
                fg_bgra[idx..idx + 4].copy_from_slice(&[6, 4, 3, 30]);
            }
        }
    }
    let fg_desc = D3D11_TEXTURE2D_DESC {
        Width: fw,
        Height: fh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let fg_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: fg_bgra.as_ptr().cast(),
        SysMemPitch: fw * 4,
        SysMemSlicePitch: 0,
    };
    let mut fg_tex = None;
    unsafe { renderer.device.CreateTexture2D(&fg_desc, Some(&fg_init), Some(&mut fg_tex)) }
        .expect("create fg layer");
    let fg_tex = fg_tex.unwrap();
    let mut fg_srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&fg_tex, None, Some(&mut fg_srv)) }
        .expect("create fg srv");
    let fg_srv = fg_srv.unwrap();

    let (comp_srv, comp_w, comp_h) = renderer
        .composite_layers(
            [64, 32, 384, 192],
            &[
                (base_srv, [0, 0, bw as i32, bh as i32], [0.0, 0.0, 1.0, 1.0], true),
                (fg_srv, [120, 120, fw as i32, fh as i32], [0.0, 0.0, 1.0, 1.0], false),
            ],
        )
        .expect("multi-layer GPU composite succeeds");

    // Verify composite_target pixels directly on GPU before Kawase + lens passes:
    {
        let comp_tex = &renderer.composite_target.as_ref().unwrap()._tex;
        let ct_desc = D3D11_TEXTURE2D_DESC {
            Width: comp_w,
            Height: comp_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut ct_stage = None;
        unsafe { renderer.device.CreateTexture2D(&ct_desc, None, Some(&mut ct_stage)) }
            .expect("comp staging");
        let ct_stage = ct_stage.unwrap();
        unsafe {
            renderer.ctx.CopyResource(&ct_stage, comp_tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            renderer.ctx.Map(&ct_stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).expect("map comp");
            let pitch = m.RowPitch as usize;
            let base_ptr = m.pData.cast::<u8>();
            let cpx = |sx: i32, sy: i32| -> [u8; 4] {
                let x = (sx - 64) as usize;
                let y = (sy - 32) as usize;
                let p = base_ptr.add(y * pitch + x * 4);
                [*p, *p.add(1), *p.add(2), *p.add(3)]
            };
            // Corner (124, 124) is inside fg's transparent corner -> shows deep blue base (B=210)
            let corner_bg = cpx(124, 124);
            assert!(corner_bg[0] > 180, "transparent corner must reveal blue base: {corner_bg:?}");
            // Smoked canvas over bright amber right half (x=300, y=140): amber R=245 must be
            // occluded by ~88% smoked acrylic (R < 65), NOT washed out (R > 180)!
            let smoked = cpx(300, 140);
            assert!(smoked[2] < 70, "smoked menu canvas washed out over bright base: {smoked:?}");
            // Crisp white button inside menu (x=250, y=180): R,G,B all > 220!
            let btn = cpx(250, 180);
            assert!(
                btn[0] > 220 && btn[1] > 220 && btn[2] > 220,
                "white button lost brightness in composite: {btn:?}"
            );
            renderer.ctx.Unmap(&ct_stage, 0);
        }
    }

    renderer.win_x = 96;
    renderer.win_y = 58;
    renderer.win_w = 320;
    renderer.win_h = 140;
    renderer
        .ensure_swapchain_size(320, 140)
        .expect("resize DComp swapchain");
    let surface = Surface {
        x: 106,
        y: 68,
        w: 300,
        h: 120,
        r: 15,
    };
    let uv = [
        (96 - 64) as f32 / comp_w as f32,
        (58 - 32) as f32 / comp_h as f32,
        320.0 / comp_w as f32,
        140.0 / comp_h as f32,
    ];
    // Render enough frames to populate all buffers of the flip swapchain before readback.
    for _ in 0..renderer.buffer_count {
        assert_eq!(
            renderer
                .render_frame(comp_srv.clone(), comp_w, comp_h, &[surface], uv, OpticalMaterial::default())
                .expect("multi-layer composite + 3-pass Kawase + Liquid Glass GPU render"),
            renderer::RenderOutcome::Presented,
            "expected non-occluded GPU present"
        );
    }
    assert!(!renderer.visible, "smoke test keeps window hidden");

    // Read back the rendered backbuffer on GPU and verify pixel correctness.
    let back: ID3D11Texture2D = unsafe { renderer.swap_chain.GetBuffer(0) }.expect("backbuf");
    let st_desc = D3D11_TEXTURE2D_DESC {
        Width: 320,
        Height: 140,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { renderer.device.CreateTexture2D(&st_desc, None, Some(&mut staging)) }
        .expect("staging tex");
    let staging = staging.unwrap();
    unsafe {
        renderer.ctx.CopyResource(&staging, &back);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        renderer
            .ctx
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .expect("map staging");
        let pitch = mapped.RowPitch as usize;
        let base_ptr = mapped.pData.cast::<u8>();
        let px = |x: usize, y: usize| -> [u8; 4] {
            let p = base_ptr.add(y * pitch + x * 4);
            [*p, *p.add(1), *p.add(2), *p.add(3)]
        };
        let corner = px(2, 2);
        let center_seam = px(160, 70);
        let bevel_top = px(160, 14);
        // 1. Outside surface must be completely transparent.
        assert_eq!(corner, [0, 0, 0, 0], "outside rounded card must be transparent");
        // 2. Interior seam pixel must have real frosted alpha & valid premultiplied RGB <= A.
        assert!(center_seam[3] > 120, "interior blur alpha too low: {center_seam:?}");
        assert!(
            center_seam[0] <= center_seam[3]
                && center_seam[1] <= center_seam[3]
                && center_seam[2] <= center_seam[3],
            "interior pixel violates premultiplied alpha: {center_seam:?}"
        );
        // 3. Bevel pixel must have valid premultiplied alpha and non-zero luminance.
        assert!(bevel_top[3] > 40, "bevel rim alpha too low: {bevel_top:?}");
        assert!(
            bevel_top[0] <= bevel_top[3]
                && bevel_top[1] <= bevel_top[3]
                && bevel_top[2] <= bevel_top[3],
            "bevel pixel violates premultiplied alpha: {bevel_top:?}"
        );
        renderer.ctx.Unmap(&staging, 0);
    }

    // Verify uncapped 2-buffer zero-wait FLIP_SEQUENTIAL swapchain (required for Present1 DirtyRects) is active.
    let desc = unsafe { renderer.swap_chain.GetDesc1() }.expect("GetDesc1");
    assert_eq!(desc.BufferCount, 2, "expected strictly 2-buffer swapchain");
    assert_eq!(
        desc.SwapEffect, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        "expected FLIP_SEQUENTIAL swapchain for Present1 dirty rects"
    );
    assert_eq!(desc.Flags, 0, "expected zero-wait swapchain flags");
}

#[test]
fn external_object_36px_below_card_does_not_ghost_clone_into_bevel() {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
    };
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    let (bw, bh) = (512u32, 256u32);
    let mut bgra = vec![0u8; (bw * bh * 4) as usize];
    for y in 0..bh {
        for x in 0..bw {
            let idx = ((y * bw + x) * 4) as usize;
            // Pitch-black scene everywhere EXCEPT a vivid bright-cyan icon bar 30..44 px below
            // the glass card (card ends at y=188 -> icon sits at y=218..232, just like Steam's
            // megaphone or cursor 36 px below the bottom border).
            if (218..232).contains(&y) && (180..320).contains(&x) {
                bgra[idx] = 255; // B
                bgra[idx + 1] = 230; // G
                bgra[idx + 2] = 0; // R
                bgra[idx + 3] = 255;
            } else {
                bgra[idx..idx + 4].copy_from_slice(&[8, 8, 10, 255]);
            }
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: bw,
        Height: bh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: bw * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe { renderer.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }.unwrap();
    let tex = tex.unwrap();
    let mut srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }.unwrap();
    let srv = srv.unwrap();

    renderer.win_x = 96;
    renderer.win_y = 58;
    renderer.win_w = 320;
    renderer.win_h = 140;
    renderer.ensure_swapchain_size(320, 140).unwrap();
    let surface = Surface { x: 106, y: 68, w: 300, h: 120, r: 15 };
    let uv = [96.0 / bw as f32, 58.0 / bh as f32, 320.0 / bw as f32, 140.0 / bh as f32];
    for _ in 0..renderer.buffer_count {
        assert_eq!(
            renderer
                .render_frame(srv.clone(), bw, bh, &[surface], uv, OpticalMaterial::default())
                .unwrap(),
            renderer::RenderOutcome::Presented
        );
    }

    let back: ID3D11Texture2D = unsafe { renderer.swap_chain.GetBuffer(0) }.unwrap();
    let st_desc = D3D11_TEXTURE2D_DESC {
        Width: 320,
        Height: 140,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { renderer.device.CreateTexture2D(&st_desc, None, Some(&mut staging)) }.unwrap();
    let staging = staging.unwrap();
    unsafe {
        renderer.ctx.CopyResource(&staging, &back);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        renderer.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let pitch = m.RowPitch as usize;
        let ptr = m.pData.cast::<u8>();
        // Inspect bottom bevel (screen y=178..186 => local y=120..128) right above the cyan bar:
        // Must remain neutral dark glass (zero cyan ghost-clone where B >> R!).
        for ly in 118..128 {
            let p = ptr.add(ly * pitch + 160 * 4);
            let [b, g, r, _a] = [*p, *p.add(1), *p.add(2), *p.add(3)];
            let cyan_excess = (b as i32) - (r as i32);
            assert!(
                cyan_excess < 35 && g < 110,
                "36px-below cyan object ghost-cloned into bottom bevel at ly={ly}: BGRA=[{b},{g},{r}]"
            );
        }
        renderer.ctx.Unmap(&staging, 0);
    }
}

#[test]
fn blur_cluster_merging_keeps_distant_overlays_separate_and_merges_adjacent_cards() {
    // Realistic 1080p layout matching gameplay with far-left Teammate Perks (3 stacked cards),
    // top-center Pablo Chase Timer, and far-right Hex Tracker:
    // Full outer bbox is ~1900x728 (~1.38M px), whereas merged clusters cover < 15% of that area!
    let mut clusters = vec![
        [0.0, 460.0, 120.0, 560.0],   // Perks slot 1
        [0.0, 550.0, 120.0, 650.0],   // Perks slot 2
        [0.0, 640.0, 120.0, 740.0],   // Perks slot 3
        [710.0, 0.0, 1210.0, 180.0],  // Pablo top-center
        [1540.0, 540.0, 1920.0, 690.0], // Hex Tracker far-right
    ];
    renderer::merge_blur_clusters_in_place(&mut clusters, 48.0);
    assert_eq!(clusters.len(), 3, "3 stacked perk cards should merge into 1 cluster while distant overlays stay separate");
    let cluster_area: f32 = clusters.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
    let full_area = 1920.0 * 740.0;
    assert!(
        cluster_area < full_area * 0.20,
        "clustered Kawase area ({cluster_area:.0}) must skip >80% of empty full-bbox pixels ({full_area:.0})"
    );
}

#[test]
fn dirty_present_and_wgc_copy_boxes_render_cleanly_without_ghost_pixels() {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
    };
    // 1. Verify per-cluster WGC copy boxes skip >65% of full 1080p VRAM copy bandwidth on typical layouts.
    let dbd = Source {
        kind: SourceKind::Window,
        id: "1".into(),
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
        client: [0, 0, 1920, 1080],
        win_rect: [0, 0, 1920, 1080],
        wallpaper: None,
    };
    let gameplay_surfaces = vec![
        Surface { x: 20, y: 490, w: 96, h: 72, r: 12 },
        Surface { x: 20, y: 576, w: 96, h: 72, r: 12 },
        Surface { x: 20, y: 662, w: 96, h: 72, r: 12 },
        Surface { x: 760, y: 24, w: 400, h: 96, r: 16 },
        Surface { x: 1620, y: 590, w: 220, h: 96, r: 14 },
    ];
    let boxes = compute_wgc_copy_boxes(&gameplay_surfaces, &dbd, 1920, 1080, 96)
        .expect("distant overlays must produce partial WGC copy boxes");
    assert_eq!(boxes.len(), 3, "3 stacked perk cards merge into 1 cluster + Pablo + Hex = 3 boxes");
    let copied: u64 = boxes
        .iter()
        .map(|b| u64::from(b.right - b.left) * u64::from(b.bottom - b.top))
        .sum();
    assert!(
        copied * 100 < 1920 * 1080 * 40,
        "partial WGC boxes ({copied} px) must copy <40% of 1080p frame"
    );
    // Large overlay covering >=45% of screen falls back cleanly to single full copy (`None`).
    let huge = vec![Surface { x: 200, y: 100, w: 1500, h: 860, r: 16 }];
    assert!(compute_wgc_copy_boxes(&huge, &dbd, 1920, 1080, 96).is_none());

    // 2. Real D3D11 + DirectComposition GPU verification of ClearView + Present1 DirtyRects
    //    followed by surface movement (zero stale ghost pixels left in old position!).
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    assert!(
        renderer.supports_dirty_present,
        "FLIP_SEQUENTIAL composition swapchain must enable Present1 dirty rects"
    );
    let (bw, bh) = (560u32, 280u32);
    let mut bgra = vec![0u8; (bw * bh * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px.copy_from_slice(&[200, 140, 80, 255]);
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: bw,
        Height: bh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: bw * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe { renderer.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }.unwrap();
    let tex = tex.unwrap();
    let mut srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }.unwrap();
    let srv = srv.unwrap();

    renderer.win_x = 0;
    renderer.win_y = 0;
    renderer.win_w = bw as i32;
    renderer.win_h = bh as i32;
    renderer.ensure_swapchain_size(bw, bh).unwrap();
    let uv = [0.0, 0.0, 1.0, 1.0];

    let initial = [
        Surface { x: 10, y: 10, w: 120, h: 60, r: 12 },
        Surface { x: 420, y: 200, w: 120, h: 60, r: 12 },
    ];
    // Render buffer_count + 2 frames: first 2 do full clear, next 2 exercise live ClearView + Present1 DirtyRects!
    for _ in 0..(renderer.buffer_count + 2) {
        assert_eq!(
            renderer
                .render_frame(srv.clone(), bw, bh, &initial, uv, OpticalMaterial::default())
                .expect("initial & dirty-rect Present1 frames succeed"),
            renderer::RenderOutcome::Presented
        );
    }
    assert_eq!(renderer.full_clear_frames, 0);
    assert!(renderer.supports_dirty_present, "Present1 dirty rects must succeed on FLIP_SEQUENTIAL");

    // Move surface #2 to a brand-new position and render across both flip buffers.
    let moved = [
        Surface { x: 10, y: 10, w: 120, h: 60, r: 12 },
        Surface { x: 240, y: 20, w: 120, h: 60, r: 12 },
    ];
    for i in 0..(renderer.buffer_count + 1) {
        assert_eq!(
            renderer
                .render_frame(srv.clone(), bw, bh, &moved, uv, OpticalMaterial::default())
                .expect("post-move frames succeed"),
            renderer::RenderOutcome::Presented
        );
        if i == 0 {
            assert_eq!(
                renderer.full_clear_frames, 0,
                "first post-move/Tab frame on steady swapchain must NOT trigger full_clear_frames"
            );
        }
    }

    let back: ID3D11Texture2D = unsafe { renderer.swap_chain.GetBuffer(0) }.unwrap();
    let st_desc = D3D11_TEXTURE2D_DESC {
        Width: bw,
        Height: bh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { renderer.device.CreateTexture2D(&st_desc, None, Some(&mut staging)) }.unwrap();
    let staging = staging.unwrap();
    unsafe {
        renderer.ctx.CopyResource(&staging, &back);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        renderer.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let pitch = m.RowPitch as usize;
        let ptr = m.pData.cast::<u8>();
        let px_at = |x: usize, y: usize| -> [u8; 4] {
            let p = ptr.add(y * pitch + x * 4);
            [*p, *p.add(1), *p.add(2), *p.add(3)]
        };
        // New position of surface #2 (center at x=300, y=50) must be opaque glass.
        assert!(px_at(300, 50)[3] > 200, "moved surface must render cleanly: {:?}", px_at(300, 50));
        // Old position of surface #2 (center at x=480, y=230) must be 100% cleared transparent!
        assert_eq!(
            px_at(480, 230),
            [0, 0, 0, 0],
            "old surface position must have ZERO stale ghost pixels after move"
        );
        // Untouched middle gap (x=280, y=150) must remain 100% transparent!
        assert_eq!(px_at(280, 150), [0, 0, 0, 0]);
        renderer.ctx.Unmap(&staging, 0);
    }
}

#[test]
fn optical_canvas_plan_wgc_pad_truncation_and_partial_coverage_invariants() {
    let mon = [0, 0, 1920, 1080];
    let with_perks = [
        Surface { x: 20, y: 490, w: 96, h: 72, r: 12 },
        Surface { x: 760, y: 24, w: 400, h: 96, r: 16 },
    ];
    let without_perks = [Surface { x: 760, y: 24, w: 400, h: 96, r: 16 }];

    // Monitor-aligned canvas stays IDENTICAL on Tab hide/show -> 0 ResizeBuffers / 0 SetWindowPos!
    let (canvas_a, bbox_a) = renderer::plan_optical_canvas(mon, &with_perks);
    let (canvas_b, bbox_b) = renderer::plan_optical_canvas(mon, &without_perks);
    assert_eq!(canvas_a, mon);
    assert_eq!(canvas_b, mon);
    // Tight surface bbox shrinks so composite_target / blur_targets stay VRAM-efficient!
    assert_eq!(bbox_a, [20, 24, 1140, 538]);
    assert_eq!(bbox_b, [760, 24, 400, 96]);

    // Invalid or oversized (>8192) monitor falls back cleanly to tight surface bbox.
    let (fb_canvas, _) = renderer::plan_optical_canvas([0, 0, 12000, 2160], &without_perks);
    assert_eq!(fb_canvas, bbox_b);

    // Dynamic WGC copy pad always exceeds actual bevel*1.65*2 + 12 + Kawase halo(48) across full clamped domain.
    for bevel in [4.0_f32, 18.0, 28.0, 36.0, 48.0] {
        let pad = compute_wgc_copy_pad_px(bevel);
        let needed = (bevel * 1.65 * 2.0 + 12.0 + 48.0).ceil() as i32;
        assert!(
            pad >= needed,
            "copy pad {pad} too small for bevel={bevel} (needed >= {needed})"
        );
    }

    // Truncated WGC pool frame detection on window grow (1280x720 pool vs 1920x1080 content).
    assert!(is_frame_truncated(1920, 1080, 1280, 720));
    assert!(is_frame_truncated(1920, 720, 1280, 720));
    assert!(!is_frame_truncated(1280, 720, 1280, 720));
    assert!(!is_frame_truncated(1000, 600, 1280, 720));

    // Partial WGC valid_boxes containment rejects uncopied screen corners (prevents stale ghosts!).
    let pablo_box = D3D11_BOX { left: 640, top: 0, front: 0, right: 1280, bottom: 240, back: 1 };
    let pablo_req = D3D11_BOX { left: 660, top: 0, front: 0, right: 1260, bottom: 220, back: 1 };
    let hex_req = D3D11_BOX { left: 1500, top: 480, front: 0, right: 1920, bottom: 760, back: 1 };
    assert!(boxes_cover_required(&[pablo_box], &[pablo_req]));
    assert!(!boxes_cover_required(&[pablo_box], &[pablo_req, hex_req]));

    // 2-buffer FLIP_SEQUENTIAL dirty-rect union `D_0 ∪ D_1 ∪ D_2` covers rapid show->hide!
    let r_map = RECT { left: 10, top: 10, right: 130, bottom: 130 };
    let r_perks = RECT { left: 10, top: 500, right: 200, bottom: 720 };
    let mut out = Vec::new();
    renderer::merge_dirty_rect_sets(&[r_map], &[r_map, r_perks], &[r_map], &mut out);
    assert_eq!(out.len(), 2, "disappeared Perks rect from D_1 must remain in Present1 DirtyRects");
    assert!(out.contains(&r_map) && out.contains(&r_perks));
}

#[test]
fn optical_monitor_aligned_rapid_tab_hide_and_composite_leaves_zero_ghosts_without_full_clear() {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
    };
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    // Simulate a monitor-aligned 640x360 canvas with a tighter 320x200 composite texture
    // (proving `min_bx/max_bx` clamp math works when composite_target < monitor canvas!).
    let (cw, ch) = (320u32, 200u32);
    let mut bgra = vec![0u8; (cw * ch * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px.copy_from_slice(&[180, 120, 60, 255]);
    }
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
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: cw * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe { renderer.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }.unwrap();
    let tex = tex.unwrap();
    let mut srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }.unwrap();
    let srv = srv.unwrap();

    // Monitor canvas = [0, 0, 640, 360]; tight composite rect = [160, 40, 320, 200].
    renderer.win_x = 0;
    renderer.win_y = 0;
    renderer.win_w = 640;
    renderer.win_h = 360;
    renderer.ensure_swapchain_size(640, 360).unwrap();
    let comp_rect = [160i32, 40, 320, 200];
    let uv = [
        (0 - comp_rect[0]) as f32 / comp_rect[2] as f32,
        (0 - comp_rect[1]) as f32 / comp_rect[3] as f32,
        640.0 / comp_rect[2] as f32,
        360.0 / comp_rect[3] as f32,
    ];

    let s_pablo = Surface { x: 200, y: 60, w: 120, h: 60, r: 12 };
    let s_perks = Surface { x: 340, y: 140, w: 100, h: 70, r: 12 };
    // Prime both flip buffers with Pablo only.
    for _ in 0..renderer.buffer_count {
        assert_eq!(
            renderer
                .render_frame(srv.clone(), cw, ch, &[s_pablo], uv, OpticalMaterial::default())
                .expect("prime"),
            renderer::RenderOutcome::Presented
        );
    }
    assert_eq!(renderer.full_clear_frames, 0);

    // Rapid 1-frame show (Perks appears on Tab release), then immediate hide (Tab pressed again),
    // then 1 more frame to rotate both flip buffers -> MUST keep full_clear_frames == 0 throughout!
    assert_eq!(
        renderer
            .render_frame(srv.clone(), cw, ch, &[s_pablo, s_perks], uv, OpticalMaterial::default())
            .expect("rapid show"),
        renderer::RenderOutcome::Presented
    );
    assert_eq!(renderer.full_clear_frames, 0);
    assert_eq!(
        renderer
            .render_frame(srv.clone(), cw, ch, &[s_pablo], uv, OpticalMaterial::default())
            .expect("rapid hide 1"),
        renderer::RenderOutcome::Presented
    );
    assert_eq!(renderer.full_clear_frames, 0);
    assert_eq!(
        renderer
            .render_frame(srv.clone(), cw, ch, &[s_pablo], uv, OpticalMaterial::default())
            .expect("rapid hide 2"),
        renderer::RenderOutcome::Presented
    );
    assert_eq!(renderer.full_clear_frames, 0);

    let back: ID3D11Texture2D = unsafe { renderer.swap_chain.GetBuffer(0) }.unwrap();
    let st_desc = D3D11_TEXTURE2D_DESC {
        Width: 640,
        Height: 360,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { renderer.device.CreateTexture2D(&st_desc, None, Some(&mut staging)) }.unwrap();
    let staging = staging.unwrap();
    unsafe {
        renderer.ctx.CopyResource(&staging, &back);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        renderer.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let pitch = m.RowPitch as usize;
        let ptr = m.pData.cast::<u8>();
        let px_at = |x: usize, y: usize| -> [u8; 4] {
            let p = ptr.add(y * pitch + x * 4);
            [*p, *p.add(1), *p.add(2), *p.add(3)]
        };
        // Pablo inside tight composite rect renders solid glass with non-zero color
        let pablo_px = px_at(260, 90);
        assert!(pablo_px[3] > 200 && pablo_px[0] > 40, "Pablo inside smaller composite rect failed: {pablo_px:?}");
        // Perks after rapid show->hide MUST be 100% cleared transparent on both flip buffers!
        assert_eq!(
            px_at(390, 175),
            [0, 0, 0, 0],
            "rapid show->hide left ghost pixel on FLIP_SEQUENTIAL backbuffer"
        );
        renderer.ctx.Unmap(&staging, 0);
    }
}

#[test]
fn surface_motion_tracker_separates_tab_toggles_from_continuous_drag() {
    let mut tracker = renderer::SurfaceMotionTracker::default();
    let t0 = Instant::now();
    // Tab press hides 2 cards (5 -> 3): one-shot toggle must NOT trigger 350ms uncapped burst!
    tracker.on_surfaces_changed(t0, 3);
    assert!(!tracker.is_dragging(t0));
    // Rapid Tab release 80ms later restores 2 cards (3 -> 5): count changed -> still NOT a drag!
    let t1 = t0 + Duration::from_millis(80);
    tracker.on_surfaces_changed(t1, 5);
    assert!(!tracker.is_dragging(t1));
    // Hex popup 60ms later (5 -> 6): still NOT a drag!
    let t2 = t1 + Duration::from_millis(60);
    tracker.on_surfaces_changed(t2, 6);
    assert!(!tracker.is_dragging(t2));
    // Consecutive Edit Mode drag frame 16ms later (same count 6 -> 6 within 140ms) -> DOES engage drag!
    let t3 = t2 + Duration::from_millis(16);
    tracker.on_surfaces_changed(t3, 6);
    assert!(tracker.is_dragging(t3));
    assert!(tracker.is_dragging(t3 + Duration::from_millis(300)));
    assert!(!tracker.is_dragging(t3 + Duration::from_millis(360)));
    // Canvas bounds resize also engages smooth drag tracking cleanly.
    let t4 = t3 + Duration::from_millis(400);
    tracker.on_bounds_changed(t4);
    assert!(tracker.is_dragging(t4 + Duration::from_millis(100)));
    assert!(!tracker.is_dragging(t4 + Duration::from_millis(400)));
}

#[test]
fn optical_step_recovers_from_occlusion_and_external_win_d_hide_on_static_wallpaper() {
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    let wake = Arc::new(WakeEvent::create().expect("wake event"));
    let mon = [0, 0, 640, 360];
    let wall = Wallpaper {
        path: String::new(),
        position: 4,
        color: 0x00_44_33_22,
        monitor: mon,
        layout: mon,
    };
    let src = Source {
        kind: SourceKind::Wallpaper,
        id: "wallpaper:0:0:640:360".into(),
        x: 0,
        y: 0,
        w: 640,
        h: 360,
        client: mon,
        win_rect: mon,
        wallpaper: Some(wall),
    };
    let scene = NativeScene {
        layers: vec![src],
        monitor: mon,
        surfaces: vec![Surface {
            x: 40,
            y: 40,
            w: 160,
            h: 80,
            r: 12,
        }],
        excluded: false,
        lowest_overlay: 0,
    };

    // Initial render shows optical HWND cleanly.
    let (_, _, lost) = renderer.step(Some(&scene), OpticalMaterial::default(), true, true, &wake, |_, _| {});
    assert!(!lost);
    assert!(renderer.visible && renderer.has_rendered);
    assert!(unsafe { IsWindowVisible(renderer.hwnd()).as_bool() });

    // Simulate Win+D / OS externally hiding the HWND on static wallpaper (no new frames, force_redraw=false):
    // Z-sync wakeup MUST restore OS visibility cleanly!
    unsafe {
        let _ = ShowWindow(renderer.hwnd(), SW_HIDE);
    }
    assert!(!unsafe { IsWindowVisible(renderer.hwnd()).as_bool() });
    let (_, _, lost) = renderer.step(Some(&scene), OpticalMaterial::default(), false, true, &wake, |_, _| {});
    assert!(!lost);
    assert!(
        unsafe { IsWindowVisible(renderer.hwnd()).as_bool() },
        "optical plane must recover visibility after external Win+D hide on static wallpaper"
    );

    // Simulate post-UAC/Lock-Screen DXGI_STATUS_OCCLUDED recovery on static wallpaper (force_redraw=false):
    // `DXGI_PRESENT_TEST` must detect un-occlusion, clear `present_occluded`, and re-present cleanly!
    renderer.present_occluded = true;
    renderer.pending_present = true;
    let (_, _, lost) = renderer.step(Some(&scene), OpticalMaterial::default(), false, false, &wake, |_, _| {});
    assert!(!lost);
    assert!(!renderer.present_occluded, "active desktop must clear optical occlusion flag");
    assert!(!renderer.pending_present, "recovered frame must clear pending_present");

    // Hide must hide HWND AND shrink swapchain to 2x2 cleanly.
    renderer.hide();
    assert!(!renderer.visible);
    assert!(!unsafe { IsWindowVisible(renderer.hwnd()).as_bool() });
    assert_eq!((renderer.swap_w, renderer.swap_h), (2, 2));
}

#[test]
fn force_redraw_with_unchanged_surfaces_does_not_arm_surface_motion_tracker() {
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    let wake = Arc::new(WakeEvent::create().expect("wake event"));
    let mon = [0, 0, 640, 360];
    let wall = Wallpaper {
        path: String::new(),
        position: 4,
        color: 0x00_44_33_22,
        monitor: mon,
        layout: mon,
    };
    let src = Source {
        kind: SourceKind::Wallpaper,
        id: "wallpaper:0:0:640:360".into(),
        x: 0,
        y: 0,
        w: 640,
        h: 360,
        client: mon,
        win_rect: mon,
        wallpaper: Some(wall),
    };
    let scene = NativeScene {
        layers: vec![src.clone()],
        monitor: mon,
        surfaces: vec![Surface {
            x: 40,
            y: 40,
            w: 160,
            h: 80,
            r: 12,
        }],
        excluded: false,
        lowest_overlay: 0,
    };

    // Initial frame renders cleanly; reset motion tracker to simulate steady gameplay >350ms later.
    let (_, _, lost) = renderer.step(Some(&scene), OpticalMaterial::default(), true, true, &wake, |_, _| {});
    assert!(!lost);
    renderer.motion.reset();

    // Repeated force_redraw = true ticks (e.g. Z-sync / state_changed) within 140 ms with
    // IDENTICAL surface geometry MUST NOT arm 350 ms drag tracking!
    for _ in 0..3 {
        let (_, _, lost) = renderer.step(Some(&scene), OpticalMaterial::default(), true, true, &wake, |_, _| {});
        assert!(!lost);
        assert!(
            !renderer.motion.is_dragging(Instant::now()),
            "force_redraw with unchanged surfaces must NEVER engage SurfaceMotionTracker dragging"
        );
    }

    // Genuine continuous surface movement (2 consecutive frames moving the same surface count
    // within 140 ms) MUST still engage drag tracking cleanly!
    let mut moved_scene = scene.clone();
    moved_scene.surfaces[0].x = 48;
    let (_, _, lost) = renderer.step(Some(&moved_scene), OpticalMaterial::default(), true, false, &wake, |_, _| {});
    assert!(!lost);
    moved_scene.surfaces[0].x = 56;
    let (_, _, lost) = renderer.step(Some(&moved_scene), OpticalMaterial::default(), true, false, &wake, |_, _| {});
    assert!(!lost);
    assert!(
        renderer.motion.is_dragging(Instant::now()),
        "two consecutive surface rect moves within 140ms must still engage dragging"
    );
}

#[test]
fn render_frame_missing_rtv_returns_device_lost_instead_of_occluded() {
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    let (bw, bh) = (64u32, 64u32);
    let bgra = vec![255u8; (bw * bh * 4) as usize];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: bw,
        Height: bh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: bw * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe { renderer.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }.unwrap();
    let tex = tex.unwrap();
    let mut srv = None;
    unsafe { renderer.device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }.unwrap();
    let srv = srv.unwrap();

    // Empty / degenerate surfaces must return Skipped (NOT Occluded!) and never arm present_occluded.
    let skipped = renderer
        .render_frame(
            srv.clone(),
            bw,
            bh,
            &[Surface { x: 4, y: 4, w: 1, h: 1, r: 0 }],
            [0.0, 0.0, 1.0, 1.0],
            OpticalMaterial::default(),
        )
        .expect("degenerate surfaces return Ok(Skipped)");
    assert_eq!(skipped, renderer::RenderOutcome::Skipped);
    assert!(!renderer.present_occluded);

    // End-to-end `PresentOutcome::DirtyRejected` fallback inside `render_frame`:
    // prime both flip buffers until `use_dirty_present == true` (`full_clear_frames == 0`),
    // poison the entire backbuffer with vivid magenta outside the dirty rect, inject
    // `DirtyRejected`, and verify `render_frame` disables dirty presents, performs a full
    // ClearRenderTargetView + lens redraw, presents cleanly, and leaves ZERO magenta pixels!
    renderer.win_x = 0;
    renderer.win_y = 0;
    renderer.win_w = bw as i32;
    renderer.win_h = bh as i32;
    renderer.ensure_swapchain_size(bw, bh).unwrap();
    let surface = Surface { x: 8, y: 8, w: 32, h: 32, r: 8 };
    for _ in 0..renderer.buffer_count {
        assert_eq!(
            renderer
                .render_frame(srv.clone(), bw, bh, &[surface], [0.0, 0.0, 1.0, 1.0], OpticalMaterial::default())
                .expect("prime lens render"),
            renderer::RenderOutcome::Presented
        );
    }
    assert_eq!(renderer.full_clear_frames, 0);
    assert!(renderer.supports_dirty_present);
    let back_rtv = renderer.rtv.clone().unwrap();
    unsafe {
        // Poison entire current backbuffer (Buffer A) with vivid magenta outside the dirty rect.
        renderer.ctx.ClearRenderTargetView(&back_rtv, &[1.0, 0.0, 1.0, 1.0]);
    }
    renderer.force_dirty_rejected_once = true;
    assert_eq!(
        renderer
            .render_frame(srv.clone(), bw, bh, &[surface], [0.0, 0.0, 1.0, 1.0], OpticalMaterial::default())
            .expect("DirtyRejected fallback must recover via full redraw + present_full"),
        renderer::RenderOutcome::Presented
    );
    assert!(
        !renderer.supports_dirty_present,
        "DirtyRejected must disable supports_dirty_present"
    );
    assert_eq!(
        renderer.full_clear_frames,
        renderer.buffer_count.saturating_sub(1) as u8,
        "DirtyRejected full fallback must decrement full_clear_frames from buffer_count by 1"
    );
    // Present one more frame into Buffer B so Buffer A (the exact buffer presented by the
    // DirtyRejected fallback) rotates directly back to GetBuffer(0) for GPU pixel readback!
    assert_eq!(
        renderer
            .render_frame(srv.clone(), bw, bh, &[surface], [0.0, 0.0, 1.0, 1.0], OpticalMaterial::default())
            .expect("post-fallback full present"),
        renderer::RenderOutcome::Presented
    );
    assert_eq!(renderer.full_clear_frames, 0);
    {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
        };
        let back: ID3D11Texture2D = unsafe { renderer.swap_chain.GetBuffer(0) }.unwrap();
        let st_desc = D3D11_TEXTURE2D_DESC {
            Width: bw,
            Height: bh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe { renderer.device.CreateTexture2D(&st_desc, None, Some(&mut staging)) }.unwrap();
        let staging = staging.unwrap();
        unsafe {
            renderer.ctx.CopyResource(&staging, &back);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            renderer.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let pitch = m.RowPitch as usize;
            let ptr = m.pData.cast::<u8>();
            let px_at = |x: usize, y: usize| -> [u8; 4] {
                let p = ptr.add(y * pitch + x * 4);
                [*p, *p.add(1), *p.add(2), *p.add(3)]
            };
            assert_eq!(
                px_at(60, 60),
                [0, 0, 0, 0],
                "DirtyRejected full-clear fallback must wipe stale pixels outside dirty rects"
            );
            assert!(
                px_at(24, 24)[3] > 120,
                "DirtyRejected full-clear fallback must redraw glass surface cleanly: {:?}",
                px_at(24, 24)
            );
            renderer.ctx.Unmap(&staging, 0);
        }
    }

    renderer.rtv = None;
    let res = renderer.render_frame(srv, bw, bh, &[surface], [0.0, 0.0, 1.0, 1.0], OpticalMaterial::default());
    assert_eq!(res, Err(true), "missing RTV must signal device rebuild Err(true), never Occluded");
}

#[test]
fn compute_loop_wait_ms_paces_occlusion_stale_wait_and_normal_cadence() {
    let now = Instant::now();
    // Idle (`pending_present = false`) sleeps full 250 ms.
    assert_eq!(compute_loop_wait_ms(false, false, false, 16, None, None, now), 250);

    // First-frame occlusion (`last_present_at = None`, just probed): must sleep 250 ms, NEVER 1 ms!
    assert_eq!(
        compute_loop_wait_ms(true, true, false, 250, None, Some(now), now),
        250
    );

    // Occluded with stale `last_present_at` (5s ago) and recent probe (50 ms ago): sleeps ~200 ms, NEVER 1 ms!
    let stale_present = now.checked_sub(Duration::from_secs(5));
    let probe_50ms_ago = now.checked_sub(Duration::from_millis(50));
    assert_eq!(
        compute_loop_wait_ms(true, true, false, 250, stale_present, probe_50ms_ago, now),
        200
    );

    // Occluded with missing probe timestamp falls back to 250 ms (never busy-spins at 1 ms).
    assert_eq!(
        compute_loop_wait_ms(true, true, false, 250, stale_present, None, now),
        250
    );

    // Occluded takes precedence over stale_wait_active so occlusion never drops to 4 ms spin.
    assert_eq!(
        compute_loop_wait_ms(true, true, true, 250, stale_present, Some(now), now),
        250
    );

    // Overdue occlusion probe (>= 250 ms elapsed) wakes promptly (1 ms) to probe DXGI_PRESENT_TEST.
    let probe_300ms_ago = now.checked_sub(Duration::from_millis(300));
    assert_eq!(
        compute_loop_wait_ms(true, true, false, 250, stale_present, probe_300ms_ago, now),
        1
    );

    // Active stale partial-backdrop wait sleeps 4 ms.
    assert_eq!(
        compute_loop_wait_ms(true, false, true, 16, Some(now), None, now),
        4
    );

    // Normal 60 Hz pacing: 6 ms elapsed of 16 ms interval -> 10 ms remaining.
    let present_6ms_ago = now.checked_sub(Duration::from_millis(6));
    assert_eq!(
        compute_loop_wait_ms(true, false, false, 16, present_6ms_ago, None, now),
        10
    );
    // Normal pacing past interval or without prior present wakes promptly (1 ms).
    let present_20ms_ago = now.checked_sub(Duration::from_millis(20));
    assert_eq!(
        compute_loop_wait_ms(true, false, false, 16, present_20ms_ago, None, now),
        1
    );
    assert_eq!(
        compute_loop_wait_ms(true, false, false, 16, None, None, now),
        1
    );
}

#[test]
fn optical_wnd_proc_marks_display_and_scene_dirty_on_dwm_composition_changed() {
    OPTICAL_DISPLAY_CHANGED.store(false, Ordering::Release);
    SCENE_DIRTY.store(false, Ordering::Release);
    unsafe {
        let _ = optical_wnd_proc(
            HWND::default(),
            WM_DWMCOMPOSITIONCHANGED,
            WPARAM(0),
            LPARAM(0),
        );
    }
    assert!(
        OPTICAL_DISPLAY_CHANGED.swap(false, Ordering::AcqRel),
        "WM_DWMCOMPOSITIONCHANGED must flag OPTICAL_DISPLAY_CHANGED for full DComp re-commit + affinity reapply"
    );
    assert!(
        SCENE_DIRTY.swap(false, Ordering::AcqRel),
        "WM_DWMCOMPOSITIONCHANGED must mark optical scene dirty"
    );
}

#[test]
fn stale_partial_backdrop_wait_does_not_arm_motion_tracker_on_one_shot_popup() {
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    let wake = Arc::new(WakeEvent::create().expect("wake event"));
    let mon = [0, 0, 640, 360];
    let wall = Wallpaper {
        path: String::new(),
        position: 4,
        color: 0x00_44_33_22,
        monitor: mon,
        layout: mon,
    };
    let src = Source {
        kind: SourceKind::Wallpaper,
        id: "wallpaper:0:0:640:360".into(),
        x: 0,
        y: 0,
        w: 640,
        h: 360,
        client: mon,
        win_rect: mon,
        wallpaper: Some(wall),
    };
    let pablo = Surface { x: 20, y: 20, w: 140, h: 60, r: 12 };
    let hex = Surface { x: 460, y: 240, w: 140, h: 60, r: 12 };
    let scene_one = NativeScene {
        layers: vec![src.clone()],
        monitor: mon,
        surfaces: vec![pablo],
        excluded: false,
        lowest_overlay: 0,
    };
    // Initial render commits prev_surface_rects = [pablo].
    let (_, _, lost) = renderer.step(Some(&scene_one), OpticalMaterial::default(), true, true, &wake, |_, _| {});
    assert!(!lost);
    renderer.motion.reset();

    // Simulate steady partial-copy WGC backdrop covering ONLY `pablo` (not `hex`).
    {
        let entry = renderer.layer_cache.values_mut().next().expect("cached base layer");
        entry.sharp.full_valid = false;
        entry.sharp.partial_gen = 7;
        entry.sharp.valid_boxes = vec![D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: 260,
            bottom: 180,
            back: 1,
        }];
    }

    // One-shot Hex popup adds a second surface outside `valid_boxes`: 2 consecutive 4ms
    // `stale_refresh_wait_since` ticks before WGC delivers a full frame must NEVER arm dragging!
    let scene_two = NativeScene {
        layers: vec![src],
        monitor: mon,
        surfaces: vec![pablo, hex],
        excluded: false,
        lowest_overlay: 0,
    };
    for _ in 0..2 {
        let (_, _, lost) = renderer.step(Some(&scene_two), OpticalMaterial::default(), false, false, &wake, |_, _| {});
        assert!(!lost);
        assert!(renderer.stale_refresh_wait_since.is_some(), "should still be waiting on stale partial backdrop");
        assert!(
            !renderer.motion.is_dragging(Instant::now()),
            "repeated 4ms stale-wait ticks for a one-shot popup must NEVER arm 350ms drag tracking"
        );
    }
}

#[test]
fn force_dcomp_recommit_invalidates_cached_exclusion_for_dwm_restart_safety() {
    let _com = ComGuard::init_mta();
    let mut renderer = NativeOpticalRenderer::create().expect("init D3D11");
    renderer.excluded = Some(true);
    renderer.dcomp_dirty = false;
    renderer.full_clear_frames = 0;

    renderer.force_dcomp_recommit();
    assert!(renderer.dcomp_dirty);
    assert_eq!(renderer.full_clear_frames, renderer.buffer_count as u8);
    assert_eq!(
        renderer.excluded, None,
        "DWM/display reset must invalidate cached excluded=Some(true) so Step 1 re-applies WDA_EXCLUDEFROMCAPTURE before WGC capture"
    );

    // Non-excluded state stays Some(false) to avoid needless syscalls.
    renderer.excluded = Some(false);
    renderer.force_dcomp_recommit();
    assert_eq!(renderer.excluded, Some(false));
}
