use super::*;
use super::shaders::cached_hlsl_bytecodes;
use super::wgc::*;

/// Complete native D3D11 + DirectComposition Liquid Glass renderer owned by the optical thread.
pub struct NativeOpticalRenderer {
    pub(super) hwnd: HWND,
    pub(super) device: ID3D11Device,
    pub(super) ctx: ID3D11DeviceContext,
    pub(super) ctx1: Option<ID3D11DeviceContext1>,
    pub(super) supports_clear_view: bool,
    pub(super) winrt_device: IDirect3DDevice,
    pub(super) dcomp: IDCompositionDevice,
    pub(super) _target: IDCompositionTarget,
    pub(super) _visual: IDCompositionVisual,
    pub(super) swap_chain: IDXGISwapChain1,
    pub(super) swap_flags: DXGI_SWAP_CHAIN_FLAG,
    pub(super) buffer_count: u32,
    pub(super) supports_dirty_present: bool,
    pub(super) full_clear_frames: u8,
    pub(super) rtv: Option<ID3D11RenderTargetView>,
    pub(super) swap_w: u32,
    pub(super) swap_h: u32,
    pub(super) win_x: i32,
    pub(super) win_y: i32,
    pub(super) win_w: i32,
    pub(super) win_h: i32,
    pub(super) visible: bool,
    pub(super) excluded: Option<bool>,

    pub(super) vs_composite: ID3D11VertexShader,
    pub(super) ps_composite: ID3D11PixelShader,
    pub(super) vs_fullscreen: ID3D11VertexShader,
    pub(super) ps_kawase: ID3D11PixelShader,
    pub(super) vs_surface: ID3D11VertexShader,
    pub(super) ps_lens: ID3D11PixelShader,
    pub(super) input_layout: ID3D11InputLayout,
    pub(super) composite_cb: ID3D11Buffer,
    pub(super) kawase_cb: ID3D11Buffer,
    pub(super) lens_cb: ID3D11Buffer,
    pub(super) instance_buf: ID3D11Buffer,
    pub(super) instance_cap: usize,
    pub(super) sampler: ID3D11SamplerState,
    pub(super) rasterizer: ID3D11RasterizerState,
    pub(super) blend_state: ID3D11BlendState,
    pub(super) blend_premul: ID3D11BlendState,
    pub(super) depth_state: ID3D11DepthStencilState,

    pub(super) blur_targets: Vec<BlurTarget>,
    pub(super) blur_crop_w: u32,
    pub(super) blur_crop_h: u32,
    pub(super) composite_target: Option<BlurTarget>,

    pub(super) layer_cache: BTreeMap<String, CachedLayer>,
    /// Persistent 1-slot cached wallpaper GPU texture immune to `hide()` / 2.5s WGC eviction
    /// (eliminates 50-250ms wallpaper CPU re-decode stall on every Alt-Tab!).
    pub(super) cached_wallpaper: Option<(String, SharpBackdrop)>,
    pub(super) excluded_failed: bool,
    pub(super) excluded_unsupported: bool,
    pub(super) last_layer_rects: Vec<(String, [i32; 4])>,
    pub(super) scratch_instances: Vec<SurfaceInstance>,
    pub(super) scratch_clusters: Vec<[f32; 4]>,
    pub(super) scratch_draw_list: Vec<(ID3D11ShaderResourceView, [i32; 4], [f32; 4], bool)>,
    pub(super) prev_surface_rects: Vec<[i32; 4]>,
    pub(super) scratch_surface_rects: Vec<[i32; 4]>,
    pub(super) scratch_dirty_rects: Vec<RECT>,
    pub(super) scratch_active_keys: Vec<String>,
    pub(super) scratch_live_sources: Vec<Source>,
    pub(super) scratch_current_rects: Vec<(String, [i32; 4])>,
    pub(super) has_rendered: bool,
    pub(super) dcomp_dirty: bool,
    pub(super) pending_present: bool,
    pub(super) pending_present_interval_ms: u32,
    pub(super) last_present_at: Option<Instant>,
    pub(super) last_z_check_at: Option<Instant>,
    pub(super) last_bounds_check_at: Option<Instant>,
    pub(super) last_bounds_changed_at: Option<Instant>,
    pub(super) cached_live_sources: Vec<Source>,
    pub(super) last_status_key: StatusKey,
}

struct HwndGuard(HWND);
impl HwndGuard {
    fn into_raw(mut self) -> HWND {
        let h = self.0;
        self.0 = HWND::default();
        h
    }
}
impl Drop for HwndGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}


fn find_adapter_for_monitor(monitor: HMONITOR) -> Option<IDXGIAdapter1> {
    if monitor.is_invalid() {
        return None;
    }
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let mut adapter_idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_idx) } {
        adapter_idx += 1;
        let mut out_idx = 0u32;
        while let Ok(output) = unsafe { adapter.EnumOutputs(out_idx) } {
            out_idx += 1;
            if let Ok(desc) = unsafe { output.GetDesc() } {
                if desc.AttachedToDesktop.as_bool() && desc.Monitor == monitor {
                    return Some(adapter);
                }
            }
        }
    }
    None
}

impl NativeOpticalRenderer {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn create() -> Result<Self, String> {
        Self::create_for_monitor(None)
    }

    pub fn create_for_monitor(target_monitor: Option<HMONITOR>) -> Result<Self, String> {
        let hwnd_guard = HwndGuard(create_optical_hwnd()?);
        let hwnd = hwnd_guard.0;

        let feature_levels = [
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        let mut device: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        // Pick the DXGI adapter driving the target monitor (Optimus / multi-GPU safety),
        // falling back cleanly to the default hardware adapter.
        let mut created = false;
        if let Some(adapter) = target_monitor.and_then(find_adapter_for_monitor) {
            if let Ok(base_adapter) = adapter.cast::<IDXGIAdapter>() {
                if unsafe {
                    D3D11CreateDevice(
                        &base_adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        None,
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut ctx),
                    )
                }
                .is_ok()
                {
                    created = true;
                }
            }
        }
        if !created {
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
            }
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        }
        let device = device.ok_or_else(|| "null ID3D11Device".to_string())?;
        let ctx = ctx.ok_or_else(|| "null ID3D11DeviceContext".to_string())?;
        let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok();
        let mut d3d11_opts = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
        let supports_clear_view = ctx1.is_some()
            && unsafe {
                device.CheckFeatureSupport(
                    D3D11_FEATURE_D3D11_OPTIONS,
                    (&mut d3d11_opts as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast(),
                    std::mem::size_of::<D3D11_FEATURE_DATA_D3D11_OPTIONS>() as u32,
                )
            }
            .is_ok()
            && d3d11_opts.ClearView.as_bool();

        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
        // Keep max frame latency at 1 so Liquid Glass never queues >1 DWM frame while avoiding
        // lowered GPU priority (which caused 2-buffer FLIP_SEQUENTIAL spin-waits under HAGS).
        unsafe {
            if let Ok(dxgi1) = dxgi_device.cast::<IDXGIDevice1>() {
                let _ = dxgi1.SetMaximumFrameLatency(1);
            }
        }
        let winrt_insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
        let winrt_device: IDirect3DDevice = winrt_insp
            .cast()
            .map_err(|e| format!("IDirect3DDevice cast: {e}"))?;

        let adapter = unsafe { dxgi_device.GetAdapter() }.map_err(|e| format!("GetAdapter: {e}"))?;
        let factory: IDXGIFactory2 =
            unsafe { adapter.GetParent() }.map_err(|e| format!("GetParent IDXGIFactory2: {e}"))?;

        // Strictly 2-buffer FLIP_SEQUENTIAL with Flags=0 (uncapped immediate Present1(0, 0)):
        // physically impossible to build a >1-frame DWM queue, preserves clean transparent regions
        // outside our glass overlays so `ClearView` + `Present1` DirtyRects skip ~85-90% of clear
        // and DWM composition pixels whenever overlays sit in separate corners!
        let sc_desc_seq = DXGI_SWAP_CHAIN_DESC1 {
            Width: 2,
            Height: 2,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let (swap_chain, swap_flags, buffer_count, supports_dirty_present) = match unsafe {
            factory.CreateSwapChainForComposition(&device, &sc_desc_seq, None)
        } {
            Ok(sc) => (sc, DXGI_SWAP_CHAIN_FLAG(0), 2u32, true),
            Err(_) => {
                let sc_desc_discard = DXGI_SWAP_CHAIN_DESC1 {
                    BufferCount: 2,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    Flags: 0,
                    ..sc_desc_seq
                };
                let sc = unsafe {
                    factory.CreateSwapChainForComposition(&device, &sc_desc_discard, None)
                }
                .map_err(|e| format!("CreateSwapChainForComposition: {e}"))?;
                (sc, DXGI_SWAP_CHAIN_FLAG(0), 2u32, false)
            }
        };

        let dcomp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .map_err(|e| format!("DCompositionCreateDevice: {e}"))?;
        let target = unsafe { dcomp.CreateTargetForHwnd(hwnd, true) }
            .map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
        let visual = unsafe { dcomp.CreateVisual() }.map_err(|e| format!("CreateVisual: {e}"))?;
        unsafe {
            visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("visual.SetContent: {e}"))?;
            target
                .SetRoot(&visual)
                .map_err(|e| format!("target.SetRoot: {e}"))?;
            dcomp.Commit().map_err(|e| format!("dcomp.Commit: {e}"))?;
        }

        // Compile embedded HLSL shaders ONCE per process (cached across Graphite<->Glass toggles & TDR recovery).
        let bc = cached_hlsl_bytecodes()?;
        let (vs_cp_bc, ps_cp_bc, vs_fs_bc, ps_kw_bc, vs_sf_bc, ps_lg_bc) = (
            &bc.vs_cp, &bc.ps_cp, &bc.vs_fs, &bc.ps_kw, &bc.vs_sf, &bc.ps_lg,
        );

        let mut vs_composite = None;
        let mut ps_composite = None;
        let mut vs_fullscreen = None;
        let mut ps_kawase = None;
        let mut vs_surface = None;
        let mut ps_lens = None;
        unsafe {
            device
                .CreateVertexShader(&vs_cp_bc, None, Some(&mut vs_composite))
                .map_err(|e| format!("CreateVS composite: {e}"))?;
            device
                .CreatePixelShader(&ps_cp_bc, None, Some(&mut ps_composite))
                .map_err(|e| format!("CreatePS composite: {e}"))?;
            device
                .CreateVertexShader(&vs_fs_bc, None, Some(&mut vs_fullscreen))
                .map_err(|e| format!("CreateVS fullscreen: {e}"))?;
            device
                .CreatePixelShader(&ps_kw_bc, None, Some(&mut ps_kawase))
                .map_err(|e| format!("CreatePS kawase: {e}"))?;
            device
                .CreateVertexShader(&vs_sf_bc, None, Some(&mut vs_surface))
                .map_err(|e| format!("CreateVS surface: {e}"))?;
            device
                .CreatePixelShader(&ps_lg_bc, None, Some(&mut ps_lens))
                .map_err(|e| format!("CreatePS lens: {e}"))?;
        }

        let input_elems = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 2,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 32,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            },
        ];
        let mut input_layout = None;
        unsafe { device.CreateInputLayout(&input_elems, &vs_sf_bc, Some(&mut input_layout)) }
            .map_err(|e| format!("CreateInputLayout: {e}"))?;

        let make_cb = |size: usize| -> Result<ID3D11Buffer, String> {
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut buf = None;
            unsafe { device.CreateBuffer(&desc, None, Some(&mut buf)) }
                .map_err(|e| format!("CreateBuffer CB: {e}"))?;
            buf.ok_or_else(|| "null CB".to_string())
        };
        let composite_cb = make_cb(std::mem::size_of::<CompositeCB>())?;
        let kawase_cb = make_cb(std::mem::size_of::<KawaseCB>())?;
        let lens_cb = make_cb(std::mem::size_of::<LensCB>())?;

        let instance_cap = 32usize;
        let instance_buf = Self::create_instance_buffer(&device, instance_cap)?;

        let samp_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler = None;
        unsafe { device.CreateSamplerState(&samp_desc, Some(&mut sampler)) }
            .map_err(|e| format!("CreateSamplerState: {e}"))?;

        let rast_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: false.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };
        let mut rasterizer = None;
        unsafe { device.CreateRasterizerState(&rast_desc, Some(&mut rasterizer)) }
            .map_err(|e| format!("CreateRasterizerState: {e}"))?;

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: false.into(),
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut blend_state = None;
        unsafe { device.CreateBlendState(&blend_desc, Some(&mut blend_state)) }
            .map_err(|e| format!("CreateBlendState: {e}"))?;

        let mut premul_desc = D3D11_BLEND_DESC::default();
        premul_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut blend_premul = None;
        unsafe { device.CreateBlendState(&premul_desc, Some(&mut blend_premul)) }
            .map_err(|e| format!("CreateBlendState premul: {e}"))?;

        let ds_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            StencilEnable: false.into(),
            ..Default::default()
        };
        let mut depth_state = None;
        unsafe { device.CreateDepthStencilState(&ds_desc, Some(&mut depth_state)) }
            .map_err(|e| format!("CreateDepthStencilState: {e}"))?;

        let mut this = Self {
            hwnd,
            device,
            ctx,
            ctx1,
            supports_clear_view,
            winrt_device,
            dcomp,
            _target: target,
            _visual: visual,
            swap_chain,
            swap_flags,
            buffer_count,
            supports_dirty_present,
            full_clear_frames: buffer_count as u8,
            rtv: None,
            swap_w: 2,
            swap_h: 2,
            win_x: 0,
            win_y: 0,
            win_w: 1,
            win_h: 1,
            visible: false,
            excluded: None,
            vs_composite: vs_composite.unwrap(),
            ps_composite: ps_composite.unwrap(),
            vs_fullscreen: vs_fullscreen.unwrap(),
            ps_kawase: ps_kawase.unwrap(),
            vs_surface: vs_surface.unwrap(),
            ps_lens: ps_lens.unwrap(),
            input_layout: input_layout.unwrap(),
            composite_cb,
            kawase_cb,
            lens_cb,
            instance_buf,
            instance_cap,
            sampler: sampler.unwrap(),
            rasterizer: rasterizer.unwrap(),
            blend_state: blend_state.unwrap(),
            blend_premul: blend_premul.unwrap(),
            depth_state: depth_state.unwrap(),
            blur_targets: Vec::new(),
            blur_crop_w: 0,
            blur_crop_h: 0,
            composite_target: None,
            layer_cache: BTreeMap::new(),
            cached_wallpaper: None,
            excluded_failed: false,
            excluded_unsupported: false,
            last_layer_rects: Vec::new(),
            scratch_instances: Vec::with_capacity(16),
            scratch_clusters: Vec::with_capacity(8),
            scratch_draw_list: Vec::with_capacity(8),
            prev_surface_rects: Vec::with_capacity(16),
            scratch_surface_rects: Vec::with_capacity(16),
            scratch_dirty_rects: Vec::with_capacity(16),
            scratch_active_keys: Vec::with_capacity(4),
            scratch_live_sources: Vec::with_capacity(4),
            scratch_current_rects: Vec::with_capacity(4),
            has_rendered: false,
            dcomp_dirty: true,
            pending_present: false,
            pending_present_interval_ms: 4,
            last_present_at: None,
            last_z_check_at: None,
            last_bounds_check_at: None,
            last_bounds_changed_at: None,
            cached_live_sources: Vec::with_capacity(4),
            last_status_key: StatusKey::None,
        };
        this.rebuild_backbuffer_rtv()?;
        let _ = hwnd_guard.into_raw();
        Ok(this)
    }

    fn is_device_lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    fn create_instance_buffer(device: &ID3D11Device, cap: usize) -> Result<ID3D11Buffer, String> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: (cap * std::mem::size_of::<SurfaceInstance>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut buf = None;
        unsafe { device.CreateBuffer(&desc, None, Some(&mut buf)) }
            .map_err(|e| format!("CreateBuffer instances: {e}"))?;
        buf.ok_or_else(|| "null instance buffer".to_string())
    }

    fn rebuild_backbuffer_rtv(&mut self) -> Result<(), String> {
        self.rtv = None;
        let back: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0) }
            .map_err(|e| format!("SwapChain GetBuffer(0): {e}"))?;
        let mut rtv = None;
        unsafe { self.device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }
            .map_err(|e| format!("CreateRTV backbuffer: {e}"))?;
        self.rtv = rtv;
        Ok(())
    }

    pub(super) fn ensure_swapchain_size(&mut self, w: u32, h: u32) -> Result<(), String> {
        let w = w.max(1);
        let h = h.max(1);
        if self.swap_w == w && self.swap_h == h && self.rtv.is_some() {
            return Ok(());
        }
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
        }
        self.rtv = None;
        unsafe {
            self.swap_chain
                .ResizeBuffers(self.buffer_count, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, self.swap_flags)
        }
        .map_err(|e| format!("ResizeBuffers({w}x{h}): {e}"))?;
        self.swap_w = w;
        self.swap_h = h;
        self.dcomp_dirty = true;
        self.full_clear_frames = self.buffer_count as u8;
        self.prev_surface_rects.clear();
        self.rebuild_backbuffer_rtv()?;
        Ok(())
    }

    fn ensure_blur_targets(&mut self, crop_w: u32, crop_h: u32) -> Result<(), String> {
        let crop_w = crop_w.max(1);
        let crop_h = crop_h.max(1);
        if self.blur_crop_w == crop_w && self.blur_crop_h == crop_h && self.blur_targets.len() == 2 {
            return Ok(());
        }
        self.blur_targets.clear();
        // Ping-pong 2 Dual-Kawase targets ([div=2, div=4]): Pass 2 writes back into [0] (-44% blur VRAM!).
        for div in [2u32, 4] {
            let w = crop_w.div_ceil(div).max(1);
            let h = crop_h.div_ceil(div).max(1);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
                .map_err(|e| format!("CreateTexture2D blur: {e}"))?;
            let tex = tex.ok_or_else(|| "null blur tex".to_string())?;
            let mut srv = None;
            let mut rtv = None;
            unsafe {
                self.device
                    .CreateShaderResourceView(&tex, None, Some(&mut srv))
                    .map_err(|e| format!("CreateSRV blur: {e}"))?;
                self.device
                    .CreateRenderTargetView(&tex, None, Some(&mut rtv))
                    .map_err(|e| format!("CreateRTV blur: {e}"))?;
            }
            self.blur_targets.push(BlurTarget {
                _tex: tex,
                srv: srv.unwrap(),
                rtv: rtv.unwrap(),
                w,
                h,
            });
        }
        self.blur_crop_w = crop_w;
        self.blur_crop_h = crop_h;
        Ok(())
    }

    fn ensure_composite_target(&mut self, w: u32, h: u32) -> Result<(), String> {
        let w = w.max(1);
        let h = h.max(1);
        if self
            .composite_target
            .as_ref()
            .is_some_and(|t| t.w == w && t.h == h)
        {
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| format!("CreateTexture2D composite: {e}"))?;
        let tex = tex.ok_or_else(|| "null composite tex".to_string())?;
        let mut srv = None;
        let mut rtv = None;
        unsafe {
            self.device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))
                .map_err(|e| format!("CreateSRV composite: {e}"))?;
            self.device
                .CreateRenderTargetView(&tex, None, Some(&mut rtv))
                .map_err(|e| format!("CreateRTV composite: {e}"))?;
        }
        self.composite_target = Some(BlurTarget {
            _tex: tex,
            srv: srv.unwrap(),
            rtv: rtv.unwrap(),
            w,
            h,
        });
        Ok(())
    }

    fn upload_wallpaper_into(device: &ID3D11Device, wp: &Wallpaper) -> Result<SharpBackdrop, String> {
        let (cw, ch, bgra) = render_wallpaper_bgra(wp);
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
        unsafe { device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }
            .map_err(|e| format!("CreateTexture2D wallpaper: {e}"))?;
        let tex = tex.ok_or_else(|| "null wallpaper tex".to_string())?;
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }
            .map_err(|e| format!("CreateSRV wallpaper: {e}"))?;
        Ok(SharpBackdrop {
            tex: Some(tex),
            srv,
            w: cw,
            h: ch,
            valid_rect: Some([0, 0, cw, ch]),
            full_valid: true,
            source_key: String::new(),
        })
    }

    fn hide(&mut self) {
        // Keep `cached_wallpaper` warm across Alt-Tab hides, but release active WGC sessions
        // and transient blur/composite render targets to reclaim VRAM when hidden.
        self.layer_cache.clear();
        self.last_layer_rects.clear();
        self.blur_targets.clear();
        self.blur_crop_w = 0;
        self.blur_crop_h = 0;
        self.composite_target = None;
        self.has_rendered = false;
        self.dcomp_dirty = true;
        self.full_clear_frames = self.buffer_count as u8;
        self.prev_surface_rects.clear();
        // Shrink swapchain down to 2x2 while hidden to immediately reclaim 16-66 MB VRAM!
        // Reset cached window size so returning to identical overlay bounds still resizes
        // the swapchain back from 2x2 to (bw, bh).
        self.win_w = 0;
        self.win_h = 0;
        if self.swap_w > 2 || self.swap_h > 2 {
            let _ = self.ensure_swapchain_size(2, 2);
        }
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    fn source_key(source: &Source) -> String {
        match source.kind {
            SourceKind::Window => format!("window:{}", source.id),
            SourceKind::Screen => format!("screen:{}:{}:{}:{}", source.x, source.y, source.w, source.h),
            SourceKind::Wallpaper => {
                if let Some(wp) = &source.wallpaper {
                    format!(
                        "wallpaper:{}|{}|{}|{:?}|{:?}",
                        wp.path, wp.position, wp.color, wp.monitor, wp.layout
                    )
                } else {
                    source.id.clone()
                }
            }
        }
    }

    fn write_cb<T: Copy>(&self, buf: &ID3D11Buffer, value: &T) -> Result<(), String> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.ctx
                .Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .map_err(|e| format!("Map CB: {e}"))?;
            std::ptr::copy_nonoverlapping(
                value as *const T as *const u8,
                mapped.pData.cast::<u8>(),
                std::mem::size_of::<T>(),
            );
            self.ctx.Unmap(buf, 0);
        }
        Ok(())
    }

    /// Composites ready back-to-front desktop layers into `composite_target` covering `comp_rect`
    /// (`[cx, cy, cw, ch]` in physical screen pixels).
    pub(super) fn composite_layers(
        &mut self,
        comp_rect: [i32; 4],
        layers: &[(ID3D11ShaderResourceView, [i32; 4], [f32; 4], bool)],
    ) -> Result<(ID3D11ShaderResourceView, u32, u32), String> {
        let [cx, cy, cw, ch] = comp_rect;
        let cw_u = cw.max(1) as u32;
        let ch_u = ch.max(1) as u32;
        self.ensure_composite_target(cw_u, ch_u)?;
        let (comp_rtv, comp_srv) = {
            let ct = self.composite_target.as_ref().unwrap();
            (ct.rtv.clone(), ct.srv.clone())
        };
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: cw_u as f32,
            Height: ch_u as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let clear = [0.04_f32, 0.04, 0.05, 1.0];
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None]));
            self.ctx.OMSetRenderTargets(Some(&[Some(comp_rtv.clone())]), None);
            self.ctx.ClearRenderTargetView(&comp_rtv, &clear);
            self.ctx.RSSetViewports(Some(&[vp]));
            let comp_scissor = RECT { left: 0, top: 0, right: cw_u as i32, bottom: ch_u as i32 };
            self.ctx.RSSetScissorRects(Some(&[comp_scissor]));
            self.ctx.RSSetState(&self.rasterizer);
            self.ctx.OMSetDepthStencilState(&self.depth_state, 0);
            self.ctx.OMSetBlendState(&self.blend_premul, None, 0xFFFF_FFFF);
            self.ctx.IASetInputLayout(None);
            self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.ctx.VSSetShader(&self.vs_composite, None);
            self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.composite_cb.clone())]));
            self.ctx.PSSetShader(&self.ps_composite, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.composite_cb.clone())]));
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        }
        let cw_f = cw_u as f32;
        let ch_f = ch_u as f32;
        for (srv, rect, src_uv, force_opaque) in layers {
            let cb = CompositeCB {
                dst_rect: [
                    (rect[0] - cx) as f32 / cw_f,
                    (rect[1] - cy) as f32 / ch_f,
                    rect[2] as f32 / cw_f,
                    rect[3] as f32 / ch_f,
                ],
                src_uv: *src_uv,
                flags: [if *force_opaque { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            };
            self.write_cb(&self.composite_cb, &cb)?;
            unsafe {
                self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                self.ctx.Draw(4, 0);
            }
        }
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None]));
            self.ctx.OMSetRenderTargets(None, None);
        }
        Ok((comp_srv, cw_u, ch_u))
    }

    /// Synchronizes scene, acquires any fresh GPU frames across all active layers, composites if
    /// multiple desktop windows overlap our overlays, and renders + presents if dirty.
    /// Returns `(optional_status_change, optional_uncapturable_hwnd, device_lost)`.
    pub fn step(
        &mut self,
        scene: Option<&NativeScene>,
        material: OpticalMaterial,
        force_redraw: bool,
        force_z_sync: bool,
        wake_event: &Arc<WakeEvent>,
        keep_below_fn: impl Fn(HWND, Option<HWND>),
    ) -> (Option<String>, Option<(isize, bool)>, bool) {
        let Some(scene) = scene else {
            self.pending_present = false;
            self.hide();
            return (self.emit_status_key(StatusKey::WaitingOverlays), None, false);
        };
        if scene.surfaces.is_empty() || scene.layers.is_empty() {
            self.pending_present = false;
            self.hide();
            return (self.emit_status_key(StatusKey::WaitingOverlays), None, false);
        }

        // 1. Update capture exclusion BEFORE showing or changing capture source.
        // Check SetWindowDisplayAffinity Result: if WDA_EXCLUDEFROMCAPTURE fails, NEVER allow
        // SourceKind::Screen (prevents hall-of-mirrors self-capture feedback loop!).
        if self.excluded != Some(scene.excluded)
            && !(scene.excluded && self.excluded_unsupported)
        {
            if !scene.excluded {
                self.layer_cache.retain(|_, layer| layer.kind != SourceKind::Screen);
            }
            let aff = if scene.excluded {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            };
            let res = if scene.excluded && !crate::overlay::supports_exclude_from_capture_os() {
                Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
            } else {
                unsafe { SetWindowDisplayAffinity(self.hwnd, aff) }
            };
            match res {
                Ok(()) => {
                    self.excluded = Some(scene.excluded);
                }
                Err(e) => {
                    crate::log_step(&format!("Native optical SetWindowDisplayAffinity({}): {e}", scene.excluded));
                    if scene.excluded {
                        self.excluded_unsupported = true;
                        self.excluded = Some(false);
                        self.excluded_failed = true;
                        self.layer_cache.retain(|_, layer| layer.kind != SourceKind::Screen);
                    }
                }
            }
        }
        if (self.excluded_failed || self.excluded_unsupported)
            && scene.layers.iter().any(|l| l.kind == SourceKind::Screen)
        {
            return (None, None, false);
        }

        // 2. Compute physical bounding box of all visible overlay surfaces.
        let min_x = scene.surfaces.iter().map(|s| s.x).min().unwrap_or(0);
        let min_y = scene.surfaces.iter().map(|s| s.y).min().unwrap_or(0);
        let max_x = scene.surfaces.iter().map(|s| s.x + s.w).max().unwrap_or(min_x + 1);
        let max_y = scene.surfaces.iter().map(|s| s.y + s.h).max().unwrap_or(min_y + 1);
        let bw = (max_x - min_x).max(1);
        let bh = (max_y - min_y).max(1);

        let bounds_changed = min_x != self.win_x
            || min_y != self.win_y
            || bw != self.win_w
            || bh != self.win_h
            || self.swap_w != bw as u32
            || self.swap_h != bh as u32;
        if bounds_changed {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND::default(),
                    min_x,
                    min_y,
                    bw,
                    bh,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            self.win_x = min_x;
            self.win_y = min_y;
            self.win_w = bw;
            self.win_h = bh;
            self.last_bounds_changed_at = Some(Instant::now());
            if let Err(e) = self.ensure_swapchain_size(bw as u32, bh as u32) {
                crate::log_step(&format!("Native optical resize failed: {e}"));
                return (None, None, true);
            }
        }

        // 3. Keep Z-order strictly beneath lowest visible overlay — only walk HWNDs when scene/bounds
        //    changed, visibility changed, or every 500ms (never 144-300x/sec on routine WGC frames!).
        let now = Instant::now();
        let low_ov = (scene.lowest_overlay != 0).then_some(HWND(scene.lowest_overlay as *mut _));
        if force_redraw
            || force_z_sync
            || bounds_changed
            || !self.visible
            || self.last_z_check_at.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(500))
        {
            keep_below_fn(self.hwnd, low_ov);
            self.last_z_check_at = Some(now);
        }

        // 4. Manage WGC/Wallpaper captures for every layer in `scene.layers` (reusing scratch buffers).
        let mut active_keys = std::mem::take(&mut self.scratch_active_keys);
        active_keys.clear();
        active_keys.extend(scene.layers.iter().map(Self::source_key));

        // Assign live cursor capture to ONLY the foremost WGC layer containing the pointer.
        let mut new_frame = false;
        let mut uncapturable_hwnd = None;
        let single_steady = scene.layers.len() == 1
            && !force_redraw
            && !bounds_changed
            && self.cached_live_sources.len() == 1
            && self.cached_live_sources[0].id == scene.layers[0].id
            && self.cached_live_sources[0].kind == scene.layers[0].kind
            && self.last_bounds_check_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(250));
        let mut live_sources = std::mem::take(&mut self.scratch_live_sources);
        live_sources.clear();
        if single_steady {
            live_sources.extend(self.cached_live_sources.iter().cloned());
        } else {
            self.cached_live_sources.clear();
            self.cached_live_sources
                .extend(scene.layers.iter().map(live_source_bounds));
            live_sources.extend(self.cached_live_sources.iter().cloned());
            self.last_bounds_check_at = Some(now);
        }

        let fullscreen_game_steady = live_sources.len() == 1
            && live_sources[0].kind == SourceKind::Window
            && !is_menu_source(&live_sources[0])
            && live_sources[0].w >= scene.monitor[2].saturating_sub(4)
            && live_sources[0].h >= scene.monitor[3].saturating_sub(4);
        let recently_moved = bounds_changed
            || self
                .last_bounds_changed_at
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(350));

        let mut cursor_owner_idx: Option<usize> = None;
        if live_sources.len() == 1 {
            // In fullscreen games (e.g. DBD), disabling WGC hardware cursor capture eliminates
            // phantom 240 Hz mouse-move WGC wakeups & DWM flip storms while the game renders its
            // own in-swapchain cursor! Keep hardware cursor refraction ON for desktop/menu/windowed.
            if live_sources[0].kind != SourceKind::Wallpaper && !fullscreen_game_steady {
                cursor_owner_idx = Some(0);
            }
        } else {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                for (idx, live) in live_sources.iter().enumerate().rev() {
                    if live.kind == SourceKind::Wallpaper {
                        continue;
                    }
                    let pad = 40;
                    if pt.x >= live.x - pad
                        && pt.x <= live.x + live.w + pad
                        && pt.y >= live.y - pad
                        && pt.y <= live.y + live.h + pad
                    {
                        cursor_owner_idx = Some(idx);
                        break;
                    }
                }
            }
        }

        for (idx, (src, key)) in live_sources.iter().zip(active_keys.iter()).enumerate() {
            let needs_start = match self.layer_cache.get(key) {
                None => true,
                Some(entry) => match src.kind {
                    SourceKind::Wallpaper => entry.sharp.srv.is_none(),
                    SourceKind::Window | SourceKind::Screen => {
                        entry.wgc.as_ref().is_none_or(|w| w.closed.load(Ordering::Acquire))
                    }
                },
            };

            if needs_start {
                match src.kind {
                    SourceKind::Wallpaper => {
                        if let Some((wp_k, wp_sharp)) = self.cached_wallpaper.as_ref().filter(|(k, _)| k == key) {
                            let sharp_clone = SharpBackdrop {
                                tex: wp_sharp.tex.clone(),
                                srv: wp_sharp.srv.clone(),
                                w: wp_sharp.w,
                                h: wp_sharp.h,
                                valid_rect: wp_sharp.valid_rect,
                                full_valid: true,
                                source_key: wp_k.clone(),
                            };
                            self.layer_cache.insert(
                                key.clone(),
                                CachedLayer {
                                    wgc: None,
                                    sharp: sharp_clone,
                                    kind: SourceKind::Wallpaper,
                                    last_used: now,
                                },
                            );
                            new_frame = true;
                        } else if let Some(wp) = &src.wallpaper {
                            match Self::upload_wallpaper_into(&self.device, wp) {
                                Ok(mut sharp) => {
                                    sharp.source_key = key.clone();
                                    self.cached_wallpaper = Some((
                                        key.clone(),
                                        SharpBackdrop {
                                            tex: sharp.tex.clone(),
                                            srv: sharp.srv.clone(),
                                            w: sharp.w,
                                            h: sharp.h,
                                            valid_rect: sharp.valid_rect,
                                            full_valid: true,
                                            source_key: key.clone(),
                                        },
                                    ));
                                    self.layer_cache.insert(
                                        key.clone(),
                                        CachedLayer {
                                            wgc: None,
                                            sharp,
                                            kind: SourceKind::Wallpaper,
                                            last_used: now,
                                        },
                                    );
                                    new_frame = true;
                                }
                                Err(e) => {
                                    crate::log_step(&format!("Native optical wallpaper upload: {e}"));
                                    if self.is_device_lost() {
                                        return (None, None, true);
                                    }
                                }
                            }
                        }
                    }
                    SourceKind::Window | SourceKind::Screen => {
                        match WgcCapture::start(&self.winrt_device, src, wake_event) {
                            Ok(cap) => {
                                let prev_sharp = self
                                    .layer_cache
                                    .remove(key)
                                    .map(|e| e.sharp)
                                    .unwrap_or_default();
                                self.layer_cache.insert(
                                    key.clone(),
                                    CachedLayer {
                                        wgc: Some(cap),
                                        sharp: prev_sharp,
                                        kind: src.kind,
                                        last_used: now,
                                    },
                                );
                            }
                            Err(e) => {
                                crate::log_step(&format!("WGC start failed ({:?}): {e}", src.kind));
                                if src.kind == SourceKind::Window && uncapturable_hwnd.is_none() {
                                    if let Ok(raw_hwnd) = src.id.parse::<isize>() {
                                        let transient = e.contains("zero");
                                        uncapturable_hwnd = Some((raw_hwnd, transient));
                                    }
                                }
                                self.layer_cache.remove(key);
                                if self.is_device_lost() {
                                    return (None, None, true);
                                }
                            }
                        }
                    }
                }
            }

            if let Some(entry) = self.layer_cache.get_mut(key) {
                entry.last_used = now;
                if let Some(wgc) = entry.wgc.as_mut() {
                    wgc.set_cursor_enabled(cursor_owner_idx == Some(idx));
                    // Cap steady fullscreen game capture to ~60 Hz (16.67 ms = 166_666 × 100ns)
                    // so optical Liquid Glass refraction halves WGC capture, 3-pass Dual-Kawase
                    // blur, and DComp flip contention during 120–240+ FPS DBD gameplay while
                    // keeping desktop/menu/drag uncapped!
                    let min_interval_100ns = if fullscreen_game_steady && !recently_moved {
                        166_666
                    } else {
                        0
                    };
                    wgc.set_min_interval_100ns(min_interval_100ns);
                    // On steady single-layer gameplay frames (overlays unmoved + baseline full frame already
                    // copied), copy ONLY the padded overlay cluster boxes in VRAM (~80-90% less copy bandwidth!).
                    let surfaces_steady = self.has_rendered
                        && !bounds_changed
                        && !force_redraw
                        && self.full_clear_frames == 0
                        && self.prev_surface_rects.len() == scene.surfaces.len()
                        && scene.surfaces.iter().zip(&self.prev_surface_rects).all(|(s, p)| {
                            [s.x - self.win_x, s.y - self.win_y, s.w, s.h] == *p
                        });
                    let partial_boxes = if live_sources.len() == 1
                        && surfaces_steady
                        && entry.sharp.valid_rect.is_some()
                    {
                        compute_wgc_copy_boxes(
                            &scene.surfaces,
                            src,
                            entry.sharp.w,
                            entry.sharp.h,
                            96,
                        )
                    } else {
                        None
                    };
                    match wgc.acquire_latest(
                        &self.device,
                        &self.ctx,
                        &self.winrt_device,
                        &mut entry.sharp,
                        partial_boxes.as_deref(),
                    ) {
                        Ok(true) => {
                            entry.sharp.source_key = key.clone();
                            new_frame = true;
                        }
                        Ok(false) => {}
                        Err(e) => {
                            crate::log_step(&format!("WGC acquire failed: {e}"));
                            if self.is_device_lost() {
                                return (None, None, true);
                            }
                        }
                    }
                }
            }
        }

        // Evict stale inactive captures after 2.5 s (or if cache exceeds 8 entries).
        self.layer_cache.retain(|k, entry| {
            active_keys.contains(k) || now.duration_since(entry.last_used) < Duration::from_millis(2500)
        });
        while self.layer_cache.len() > 8 {
            let victim = self
                .layer_cache
                .iter()
                .filter(|(k, _)| !active_keys.contains(*k))
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = victim {
                self.layer_cache.remove(&k);
            } else {
                break;
            }
        }

        // 5. Gather ready layers with LIVE Win32 bounds & UV sub-rect crops so moving windows behind
        // overlays tracks at full GPU refresh rate with 0-frame lag and 0 px shadow-border shift.
        let mut ready_layers: Vec<(
            String,
            Source,
            ID3D11ShaderResourceView,
            u32,
            u32,
            [i32; 4],
            [f32; 4],
            bool,
        )> = Vec::with_capacity(live_sources.len());
        for (live, key) in live_sources.drain(..).zip(active_keys.iter()) {
            let Some(entry) = self.layer_cache.get(key) else {
                continue;
            };
            let Some(srv) = entry.sharp.srv.clone() else {
                continue;
            };
            if entry.sharp.w == 0 || entry.sharp.h == 0 {
                continue;
            }
            let Some((rect, src_uv)) = resolve_layer_mapping(&live, entry.sharp.w, entry.sharp.h) else {
                continue;
            };
            let force_opaque = !is_menu_source(&live);
            ready_layers.push((
                key.clone(),
                live,
                srv,
                entry.sharp.w,
                entry.sharp.h,
                rect,
                src_uv,
                force_opaque,
            ));
        }
        self.scratch_live_sources = live_sources;

        // Never present a partial foreground window without its full-coverage base layer (Layer 0).
        if ready_layers.is_empty()
            || active_keys
                .first()
                .is_some_and(|base_key| ready_layers[0].0 != *base_key)
        {
            self.scratch_active_keys = active_keys;
            if !self.has_rendered {
                let st = self.emit_status_key(StatusKey::WaitingFirstFrame);
                return (st, uncapturable_hwnd, false);
            }
            return (None, uncapturable_hwnd, false);
        }
        self.scratch_active_keys = active_keys;

        let mut current_rects = std::mem::take(&mut self.scratch_current_rects);
        current_rects.clear();
        current_rects.extend(
            ready_layers
                .iter()
                .map(|(k, _, _, _, _, r, _, _)| (k.clone(), *r)),
        );
        let rects_changed = current_rects != self.last_layer_rects;

        if !new_frame && !self.pending_present && !bounds_changed && !rects_changed && !force_redraw && self.has_rendered {
            self.scratch_current_rects = current_rects;
            return (None, uncapturable_hwnd, false);
        }
        // In single-layer gameplay mode (`ready_layers.len() == 1`), WGC `FrameArrived` is already
        // strictly paced to DWM VBlank — present IMMEDIATELY with 0 ms artificial sleep (avoiding
        // Windows' 15.6 ms timer quantization and unflushed `CopySubresourceRegion` stalls!).
        // Keep a 4 ms storm guard ONLY when 2+ desktop WGC windows fire back-to-back in Composite mode.
        if ready_layers.len() > 1 && !bounds_changed && !rects_changed && !force_redraw && self.has_rendered {
            let min_interval_ms = 4u32;
            let min_interval = Duration::from_millis(u64::from(min_interval_ms));
            if self.last_present_at.is_some_and(|t| now.saturating_duration_since(t) < min_interval) {
                if new_frame {
                    self.pending_present = true;
                    self.pending_present_interval_ms = min_interval_ms;
                }
                self.scratch_current_rects = current_rects;
                return (None, uncapturable_hwnd, false);
            }
        }

        // 6. Fast path for single full-coverage layer (DBD fullscreen, Screen WGC, or lone Chrome/Wallpaper);
        // multi-layer GPU composite path whenever 2+ windows overlap our overlays.
        let view = [self.win_x, self.win_y, self.win_w, self.win_h];
        let (sharp_srv, sharp_w, sharp_h, uv, status_key) = if ready_layers.len() == 1 {
            // Reclaim multi-layer composite render target VRAM when in single-layer mode.
            self.composite_target = None;
            let (_, ref src, ref srv, sw, sh, _, _, _) = ready_layers[0];
            let Some(uv) = capture_uv_top_down(view, src, sw, sh) else {
                return (None, uncapturable_hwnd, false);
            };
            let status_key = match src.kind {
                SourceKind::Wallpaper => StatusKey::Wallpaper,
                SourceKind::Screen => StatusKey::Screen(sw, sh),
                SourceKind::Window => StatusKey::Window(sw, sh),
            };
            (srv.clone(), sw, sh, uv, status_key)
        } else {
            let [mx, my, mw, mh] = scene.monitor;
            let pad = 64;
            let comp_x = (self.win_x - pad).max(mx);
            let comp_y = (self.win_y - pad).max(my);
            let comp_r = (self.win_x + self.win_w + pad).min(mx + mw).max(comp_x + 1);
            let comp_b = (self.win_y + self.win_h + pad).min(my + mh).max(comp_y + 1);
            let comp_rect = [comp_x, comp_y, comp_r - comp_x, comp_b - comp_y];
            let mut draw_list = std::mem::take(&mut self.scratch_draw_list);
            draw_list.clear();
            draw_list.extend(ready_layers.iter().map(|(_, _, srv, _, _, rect, src_uv, opaque)| {
                (srv.clone(), *rect, *src_uv, *opaque)
            }));
            let comp_res = self.composite_layers(comp_rect, &draw_list);
            draw_list.clear();
            self.scratch_draw_list = draw_list;
            let Ok((srv, cw_u, ch_u)) = comp_res else {
                return (None, uncapturable_hwnd, self.is_device_lost());
            };
            let uv = [
                (self.win_x - comp_rect[0]) as f32 / comp_rect[2] as f32,
                (self.win_y - comp_rect[1]) as f32 / comp_rect[3] as f32,
                self.win_w as f32 / comp_rect[2] as f32,
                self.win_h as f32 / comp_rect[3] as f32,
            ];
            (srv, cw_u, ch_u, uv, StatusKey::Composite(ready_layers.len()))
        };

        match self.render_frame(sharp_srv, sharp_w, sharp_h, &scene.surfaces, uv, material) {
            Ok(()) => {
                self.pending_present = false;
                self.last_present_at = Some(Instant::now());
                std::mem::swap(&mut self.last_layer_rects, &mut current_rects);
                self.scratch_current_rects = current_rects;
                self.has_rendered = true;
                if !self.visible {
                    keep_below_fn(self.hwnd, low_ov);
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                    keep_below_fn(self.hwnd, low_ov);
                    self.visible = true;
                }
                (self.emit_status_key(status_key), uncapturable_hwnd, false)
            }
            Err(lost) => {
                self.scratch_current_rects = current_rects;
                (None, uncapturable_hwnd, lost)
            }
        }
    }

    fn emit_status_key(&mut self, key: StatusKey) -> Option<String> {
        if self.last_status_key == key {
            return None;
        }
        self.last_status_key = key;
        let text = match key {
            StatusKey::None => String::new(),
            StatusKey::WaitingOverlays => "Оптика D3D11 · ожидание оверлеев".to_string(),
            StatusKey::WaitingFirstFrame => "Оптика D3D11 · ожидание первого кадра".to_string(),
            StatusKey::Wallpaper => "Оптика D3D11 · обои рабочего стола".to_string(),
            StatusKey::Screen(sw, sh) => format!("Оптика D3D11 · рабочий стол {sw}×{sh}"),
            StatusKey::Window(sw, sh) => format!("Оптика D3D11 · {sw}×{sh}"),
            StatusKey::Composite(n) => format!("Оптика D3D11 · композит ({n} сл.)"),
        };
        Some(text)
    }

    /// Executes the 3-pass Dual-Kawase blur + instanced Liquid Glass refraction lens pass on GPU,
    /// then presents with 0-wait `Present(0, 0)` and commits DirectComposition.
    /// Returns `Err(true)` if the D3D11 device was lost/reset.
    pub(super) fn render_frame(
        &mut self,
        sharp_srv: ID3D11ShaderResourceView,
        sharp_w: u32,
        sharp_h: u32,
        surfaces: &[Surface],
        uv: [f32; 4],
        mat: OpticalMaterial,
    ) -> Result<(), bool> {
        let Some(back_rtv) = self.rtv.clone() else {
            return Ok(());
        };
        let w_f = self.swap_w as f32;
        let h_f = self.swap_h as f32;
        let dpi_raw = unsafe { GetDpiForWindow(self.hwnd) };
        let dpi = if dpi_raw >= 96 { dpi_raw as f32 / 96.0 } else { 1.0 };

        // Build per-surface instance array, per-cluster Kawase scissor rects, dirty present rects,
        // and outer crop box (zero steady-state heap allocations).
        self.scratch_instances.clear();
        self.scratch_clusters.clear();
        self.scratch_surface_rects.clear();
        let mut bx0 = w_f;
        let mut by0 = h_f;
        let mut bx1 = 0.0_f32;
        let mut by1 = 0.0_f32;

        for s in surfaces {
            let lx_i = s.x - self.win_x;
            let ly_i = s.y - self.win_y;
            let lx = lx_i as f32;
            let ly = ly_i as f32;
            let lw = s.w as f32;
            let lh = s.h as f32;
            if lw <= 1.0 || lh <= 1.0 {
                continue;
            }
            self.scratch_surface_rects.push([lx_i, ly_i, s.w, s.h]);
            // Keep bevel proportional to the overlay card's rendered physical dimensions (identical at 100% DPI,
            // preventing oversized bevel distortion on 150%/200% Windows DPI unscaled overlay cards).
            let min_dim = lw.min(lh);
            let size_factor = (min_dim / 86.0).clamp(1.0, 1.65);
            let bevel_px = (mat.bevel_width * size_factor).min(min_dim * 0.42);
            let radius_px = (s.r as f32) * (mat.radius / 15.0);
            let pad = bevel_px * 2.0 + 8.0 * dpi.min(1.5);

            let rx0 = lx - pad;
            let ry0 = ly - pad;
            let rx1 = lx + lw + pad;
            let ry1 = ly + lh + pad;
            bx0 = bx0.min(rx0);
            by0 = by0.min(ry0);
            bx1 = bx1.max(rx1);
            by1 = by1.max(ry1);
            self.scratch_clusters.push([rx0, ry0, rx1, ry1]);

            self.scratch_instances.push(SurfaceInstance {
                rect: [lx, ly, lw, lh],
                shape: [radius_px, bevel_px, mat.ior, mat.dispersion],
                material: [
                    mat.blur_strength,
                    mat.specular_intensity,
                    mat.clarity,
                    if mat.adaptive_contrast { 1.0 } else { 0.0 },
                ],
            });
        }
        if self.scratch_instances.is_empty() {
            return Ok(());
        }
        // Whenever surface positions/sizes change within the swapchain, schedule a full clear+present
        // across all flip-chain buffers so zero stale pixels can ever linger outside dirty rects.
        if self.scratch_surface_rects != self.prev_surface_rects {
            self.prev_surface_rects.clear();
            self.prev_surface_rects.extend_from_slice(&self.scratch_surface_rects);
            self.full_clear_frames = self.buffer_count as u8;
        }
        build_dirty_rects_in_place(
            &self.scratch_surface_rects,
            self.swap_w as i32,
            self.swap_h as i32,
            &mut self.scratch_dirty_rects,
        );
        let dirty_area: u64 = self
            .scratch_dirty_rects
            .iter()
            .map(|r| u64::from((r.right - r.left).max(0) as u32) * u64::from((r.bottom - r.top).max(0) as u32))
            .sum();
        let total_area = (u64::from(self.swap_w) * u64::from(self.swap_h)).max(1);
        let use_dirty_present = self.supports_dirty_present
            && self.full_clear_frames == 0
            && !self.scratch_dirty_rects.is_empty()
            && dirty_area.saturating_mul(100) < total_area.saturating_mul(65);
        // Merge overlapping/adjacent glass surface boxes into tight clusters (e.g. 3 Teammate Perks
        // cards become 1 tight cluster; distant top-center + far-right overlays stay separate so
        // Kawase pixel shaders skip 90%+ of empty middle-screen pixels!).
        merge_blur_clusters_in_place(&mut self.scratch_clusters, 48.0);

        // Expand the Kawase blur crop box into the available sharpTex margin (up to 64 px) so
        // refracted bevel rays sample real blurred pixels beyond overlay edges without edge smearing.
        let (min_bx, max_bx) = if uv[2] > 1e-5 {
            (
                (-uv[0] / uv[2] * w_f).clamp(-64.0, 0.0),
                ((1.0 - uv[0]) / uv[2] * w_f).clamp(w_f, w_f + 64.0),
            )
        } else {
            (0.0, w_f)
        };
        let (min_by, max_by) = if uv[3] > 1e-5 {
            (
                (-uv[1] / uv[3] * h_f).clamp(-64.0, 0.0),
                ((1.0 - uv[1]) / uv[3] * h_f).clamp(h_f, h_f + 64.0),
            )
        } else {
            (0.0, h_f)
        };
        let cx = bx0.floor().max(min_bx);
        let cy = by0.floor().max(min_by);
        let cw = (bx1.ceil().min(max_bx) - cx).max(1.0);
        let ch = (by1.ceil().min(max_by) - cy).max(1.0);

        let inst_count = self.scratch_instances.len();
        if inst_count > self.instance_cap {
            let next_cap = (inst_count * 2).max(32);
            if let Ok(buf) = Self::create_instance_buffer(&self.device, next_cap) {
                self.instance_buf = buf;
                self.instance_cap = next_cap;
            } else {
                return Err(self.is_device_lost());
            }
        }

        if self.ensure_blur_targets(cw as u32, ch as u32).is_err() {
            return Err(self.is_device_lost());
        }

        // Upload instances.
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self
                .ctx
                .Map(&self.instance_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .is_err()
            {
                return Err(self.is_device_lost());
            }
            std::ptr::copy_nonoverlapping(
                self.scratch_instances.as_ptr() as *const u8,
                mapped.pData.cast::<u8>(),
                std::mem::size_of_val(self.scratch_instances.as_slice()),
            );
            self.ctx.Unmap(&self.instance_buf, 0);
        }

        unsafe {
            self.ctx.RSSetState(&self.rasterizer);
            self.ctx.OMSetBlendState(&self.blend_state, None, 0xFFFF_FFFF);
            self.ctx.OMSetDepthStencilState(&self.depth_state, 0);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        }

        // Pass 1..3: Dual-Kawase blur ping-ponging across 2 targets ([0]=div2, [1]=div4, [0]=div2).
        let mut input_srv = sharp_srv.clone();
        let mut input_w = sharp_w as f32;
        let mut input_h = sharp_h as f32;

        unsafe {
            self.ctx.IASetInputLayout(None);
            self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.vs_fullscreen, None);
            self.ctx.PSSetShader(&self.ps_kawase, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.kawase_cb.clone())]));
        }

        let blur_step = 1.15_f32 + 2.75_f32 * mat.blur_strength.clamp(0.0, 1.0);
        // Exact per-pass Kawase halo margins in target pixels so scissor-clipped blur inside every
        // glass surface + bevel refraction ring is bit-for-bit identical to full-box blur:
        // Pass 0 (div2) feeds Pass 1 (+4px) & Pass 2 (+16px) -> +22px; Pass 1 (div4) feeds Pass 2 (+8px) -> +12px;
        // Pass 2 (div2) feeds Lens bilinear filter -> +4px.
        const PASS_HALO_PX: [f32; 3] = [22.0, 12.0, 4.0];
        for pass_idx in 0..3 {
            let target_idx = if pass_idx == 1 { 1 } else { 0 };
            let target_rtv = self.blur_targets[target_idx].rtv.clone();
            let target_srv = self.blur_targets[target_idx].srv.clone();
            let tw_i = self.blur_targets[target_idx].w as i32;
            let th_i = self.blur_targets[target_idx].h as i32;
            let tw = tw_i as f32;
            let th = th_i as f32;
            let halo = PASS_HALO_PX[pass_idx];

            let crop = if pass_idx == 0 {
                [
                    uv[0] + (cx / w_f) * uv[2],
                    uv[1] + (cy / h_f) * uv[3],
                    (cw / w_f) * uv[2],
                    (ch / h_f) * uv[3],
                ]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            };
            let cb = KawaseCB {
                crop,
                step_uv: [blur_step / input_w.max(1.0), blur_step / input_h.max(1.0)],
                up: u32::from(pass_idx == 2),
                _pad: 0,
            };
            if self.write_cb(&self.kawase_cb, &cb).is_err() {
                return Err(self.is_device_lost());
            }

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: tw,
                Height: th,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let sx = tw / cw.max(1.0);
            let sy = th / ch.max(1.0);
            unsafe {
                // Unbind SRVs first so D3D11 never sees RTV/SRV hazard across ping-pong targets.
                self.ctx.PSSetShaderResources(0, Some(&[None, None]));
                self.ctx.OMSetRenderTargets(Some(&[Some(target_rtv)]), None);
                self.ctx.RSSetViewports(Some(&[vp]));
                self.ctx.PSSetShaderResources(0, Some(&[Some(input_srv.clone())]));
                for &[rx0, ry0, rx1, ry1] in &self.scratch_clusters {
                    let left = (((rx0 - cx) * sx - halo).floor() as i32).clamp(0, tw_i);
                    let top = (((ry0 - cy) * sy - halo).floor() as i32).clamp(0, th_i);
                    let right = (((rx1 - cx) * sx + halo).ceil() as i32).clamp(left, tw_i);
                    let bottom = (((ry1 - cy) * sy + halo).ceil() as i32).clamp(top, th_i);
                    if right > left && bottom > top {
                        self.ctx.RSSetScissorRects(Some(&[RECT { left, top, right, bottom }]));
                        self.ctx.Draw(3, 0);
                    }
                }
            }
            input_srv = target_srv;
            input_w = tw;
            input_h = th;
        }

        // Final Pass: Instanced Liquid Glass optical lens into DirectComposition premultiplied backbuffer.
        let lens_cb = LensCB {
            source_uv: uv,
            blur_box: [cx, cy, cw, ch],
            viewport: [w_f, h_f],
            _pad: [0.0, 0.0],
        };
        if self.write_cb(&self.lens_cb, &lens_cb).is_err() {
            return Err(self.is_device_lost());
        }

        let main_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: w_f,
            Height: h_f,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let stride = std::mem::size_of::<SurfaceInstance>() as u32;
        let offset = 0u32;
        let clear = [0.0_f32, 0.0, 0.0, 0.0];

        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None]));
            // Premultiplied alpha blend prevents overlapping glass surfaces' 1px AA edge from punching notches.
            self.ctx.OMSetBlendState(&self.blend_premul, None, 0xFFFF_FFFF);
            self.ctx.OMSetRenderTargets(Some(&[Some(back_rtv.clone())]), None);
            if use_dirty_present && self.supports_clear_view {
                if let Some(ctx1) = self.ctx1.as_ref() {
                    ctx1.ClearView(&back_rtv, &clear, Some(&self.scratch_dirty_rects));
                } else {
                    self.ctx.ClearRenderTargetView(&back_rtv, &clear);
                }
            } else {
                self.ctx.ClearRenderTargetView(&back_rtv, &clear);
            }
            self.ctx.RSSetViewports(Some(&[main_vp]));
            let main_scissor = RECT { left: 0, top: 0, right: self.swap_w as i32, bottom: self.swap_h as i32 };
            self.ctx.RSSetScissorRects(Some(&[main_scissor]));
            self.ctx.IASetInputLayout(&self.input_layout);
            self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.instance_buf.clone())),
                Some(&stride),
                Some(&offset),
            );
            self.ctx.VSSetShader(&self.vs_surface, None);
            self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.lens_cb.clone())]));
            self.ctx.PSSetShader(&self.ps_lens, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.lens_cb.clone())]));
            self.ctx
                .PSSetShaderResources(0, Some(&[Some(sharp_srv), Some(input_srv)]));
            self.ctx.DrawInstanced(4, inst_count as u32, 0, 0);
            self.ctx.PSSetShaderResources(0, Some(&[None, None]));
        }

        // Uncapped 0-wait FLIP_SEQUENTIAL Present1: on steady multi-corner layouts pass tight
        // DirtyRects so DWM composites only the ~10-20% glass pixels instead of the full bounding box!
        // Once `visual.SetContent(&swap_chain)` is committed, DWM picks up every present automatically
        // without needing a redundant synchronous `dcomp.Commit()` RPC on steady-state frames.
        let gpu_t0 = crate::perf_diag::start();
        let hr = if use_dirty_present {
            let params = DXGI_PRESENT_PARAMETERS {
                DirtyRectsCount: self.scratch_dirty_rects.len() as u32,
                pDirtyRects: self.scratch_dirty_rects.as_ptr() as *mut RECT,
                pScrollRect: std::ptr::null_mut(),
                pScrollOffset: std::ptr::null_mut(),
            };
            let res = unsafe { self.swap_chain.Present1(0, DXGI_PRESENT(0), &params) };
            if res.is_err() && res != DXGI_ERROR_DEVICE_REMOVED && res != DXGI_ERROR_DEVICE_RESET {
                crate::log_step(&format!("Native optical Present1 dirty rects unsupported ({res:?}), falling back to full Present"));
                self.supports_dirty_present = false;
                self.full_clear_frames = self.buffer_count as u8;
                unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) }
            } else {
                res
            }
        } else {
            let res = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
            if res.is_ok() && self.full_clear_frames > 0 {
                self.full_clear_frames -= 1;
            }
            res
        };
        if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET || self.is_device_lost() {
            crate::log_step(&format!("Native optical D3D11 device lost ({hr:?}), recreating"));
            return Err(true);
        }
        if self.dcomp_dirty {
            if unsafe { self.dcomp.Commit() }.is_err() && self.is_device_lost() {
                return Err(true);
            }
            self.dcomp_dirty = false;
        }
        crate::perf_diag::record(crate::perf_diag::PerfMetric::GpuWait, gpu_t0);
        Ok(())
    }
}

/// Builds clamped, merged swapchain-local `RECT`s (padded by 2 px for AA lens fringes) suitable
/// for `ID3D11DeviceContext1::ClearView` and `IDXGISwapChain1::Present1` `DirtyRects`.
pub(super) fn build_dirty_rects_in_place(
    surface_rects: &[[i32; 4]],
    swap_w: i32,
    swap_h: i32,
    out: &mut Vec<RECT>,
) {
    out.clear();
    if swap_w <= 0 || swap_h <= 0 {
        return;
    }
    const PAD: i32 = 2;
    for &[x, y, w, h] in surface_rects {
        let left = (x - PAD).clamp(0, swap_w);
        let top = (y - PAD).clamp(0, swap_h);
        let right = (x + w + PAD).clamp(left, swap_w);
        let bottom = (y + h + PAD).clamp(top, swap_h);
        if right > left && bottom > top {
            out.push(RECT { left, top, right, bottom });
        }
    }
    let mut changed = true;
    while changed && out.len() > 1 {
        changed = false;
        'outer: for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                let a = out[i];
                let b = out[j];
                if a.left - 16 <= b.right
                    && a.right + 16 >= b.left
                    && a.top - 16 <= b.bottom
                    && a.bottom + 16 >= b.top
                {
                    out[i] = RECT {
                        left: a.left.min(b.left),
                        top: a.top.min(b.top),
                        right: a.right.max(b.right),
                        bottom: a.bottom.max(b.bottom),
                    };
                    out.swap_remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }
}

/// Merges overlapping or nearby `[x0, y0, x1, y1]` blur surface rects into tight disjoint clusters
/// so Kawase blur scissor passes skip empty gaps between distant overlays (e.g. far-left Perks +
/// top-center Pablo + far-right Hex) while keeping nearby cards (like 3 stacked Perks cards) in 1 draw.
pub(super) fn merge_blur_clusters_in_place(clusters: &mut Vec<[f32; 4]>, merge_gap: f32) {
    let mut changed = true;
    while changed && clusters.len() > 1 {
        changed = false;
        'outer: for i in 0..clusters.len() {
            for j in (i + 1)..clusters.len() {
                let a = clusters[i];
                let b = clusters[j];
                if a[0] - merge_gap <= b[2]
                    && a[2] + merge_gap >= b[0]
                    && a[1] - merge_gap <= b[3]
                    && a[3] + merge_gap >= b[1]
                {
                    clusters[i] = [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ];
                    clusters.swap_remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }
}

impl Drop for NativeOpticalRenderer {
    fn drop(&mut self) {
        self.layer_cache.clear();
        self.cached_wallpaper = None;
        self.blur_targets.clear();
        self.composite_target = None;
        self.rtv = None;
        unsafe {
            let _ = self._visual.SetContent(None);
            let _ = self._target.SetRoot(None);
            let _ = self.dcomp.Commit();
            self.ctx.ClearState();
            self.ctx.Flush();
        }
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

