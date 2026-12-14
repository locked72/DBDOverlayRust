use super::*;

pub(super) const COMPOSITE_HLSL: &str = r#"
cbuffer CompositeCB : register(b0) {
    float4 dstRect;
    float4 srcUV;
    float4 flags;
};

Texture2D layerTex : register(t0);
SamplerState linearSamp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_composite(uint vid : SV_VertexID) {
    float2 corner = float2(vid & 1u, (vid >> 1u) & 1u);
    float2 norm = dstRect.xy + corner * dstRect.zw;
    VSOut o;
    o.uv = srcUV.xy + corner * srcUV.zw;
    o.pos = float4(norm.x * 2.0 - 1.0, 1.0 - norm.y * 2.0, 0.0, 1.0);
    return o;
}

float4 ps_composite(VSOut i) : SV_Target {
    float4 c = layerTex.Sample(linearSamp, i.uv);
    if (flags.x > 0.5) {
        return float4(c.rgb, 1.0);
    }
    // Translucent DWM Acrylic window (DBD Overlay Suite): preserve transparent DWM rounded outer
    // corners while compositing the WGL UI over a rich dark smoked-acrylic backing (~88% opacity)
    // matching how Windows 11 Acrylic actually renders on desktop, so bright borders & buttons
    // retain crisp high-contrast Liquid Glass refraction instead of washing out over Chrome/OBS.
    float coverage = max(c.a, max(c.r, max(c.g, c.b)));
    float inside = smoothstep(0.004, 0.035, coverage);
    float bgA = 0.88 * inside;
    float3 bgPremul = float3(0.045, 0.050, 0.062) * bgA;
    float3 outRgb = c.rgb + bgPremul * (1.0 - c.a);
    float outA = c.a + bgA * (1.0 - c.a);
    return float4(min(outRgb, outA), outA);
}
"#;

pub(super) const KAWASE_HLSL: &str = r#"
cbuffer KawaseCB : register(b0) {
    float4 crop;
    float2 stepUV;
    uint up;
    uint _pad;
};

Texture2D srcTex : register(t0);
SamplerState linearSamp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_fullscreen(uint vid : SV_VertexID) {
    VSOut o;
    float2 p = float2((vid << 1) & 2, vid & 2);
    o.uv = p;
    o.pos = float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    return o;
}

float4 ps_kawase(VSOut i) : SV_Target {
    float2 p = crop.xy + i.uv * crop.zw;
    float2 d = stepUV;
    float4 corners = srcTex.Sample(linearSamp, p + d)
                   + srcTex.Sample(linearSamp, p - d)
                   + srcTex.Sample(linearSamp, p + float2(d.x, -d.y))
                   + srcTex.Sample(linearSamp, p + float2(-d.x, d.y));
    if (up != 0u) {
        float4 axes = srcTex.Sample(linearSamp, p + float2(2.0 * d.x, 0.0))
                    + srcTex.Sample(linearSamp, p - float2(2.0 * d.x, 0.0))
                    + srcTex.Sample(linearSamp, p + float2(0.0, 2.0 * d.y))
                    + srcTex.Sample(linearSamp, p - float2(0.0, 2.0 * d.y));
        return (2.0 * corners + axes) / 12.0;
    } else {
        return (4.0 * srcTex.Sample(linearSamp, p) + corners) / 8.0;
    }
}
"#;

pub(super) const LIQUID_GLASS_HLSL: &str = r#"
cbuffer LensCB : register(b0) {
    float4 sourceUV; // top-down [u0, v0, du, dv] of viewport inside sharpTex
    float4 blurBox;  // top-down [bx, by, bw, bh] in viewport pixels
    float2 viewport; // [W, H] in physical pixels
    float2 _pad;
};

Texture2D sharpTex : register(t0);
Texture2D blurTex  : register(t1);
SamplerState linearSamp : register(s0);

struct VSIn {
    uint vid : SV_VertexID;
    float4 rect     : TEXCOORD0;
    float4 shape    : TEXCOORD1;
    float4 material : TEXCOORD2;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 screenPx : TEXCOORD0;
    nointerpolation float4 box      : TEXCOORD1;
    nointerpolation float4 lens     : TEXCOORD2;
    nointerpolation float4 material : TEXCOORD3;
};

VSOut vs_surface(VSIn i) {
    float2 lo = i.rect.xy - 1.0;
    float2 hi = i.rect.xy + i.rect.zw + 1.0;
    float2 corner = float2(i.vid & 1u, (i.vid >> 1u) & 1u);
    float2 px = lerp(lo, hi, corner);

    VSOut o;
    o.screenPx = px;
    o.pos = float4((px.x / viewport.x) * 2.0 - 1.0, 1.0 - (px.y / viewport.y) * 2.0, 0.0, 1.0);
    o.box = i.rect;
    o.lens = i.shape;
    o.material = i.material;
    return o;
}

float2 monitorUV(float2 px) {
    return sourceUV.xy + (px / viewport) * sourceUV.zw;
}

float2 blurUV(float2 px) {
    return (px - blurBox.xy) / blurBox.zw;
}

float luma(float3 c) {
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

float safePow(float x, float e) {
    return (x > 1e-7) ? pow(x, e) : 0.0;
}

float2 safePow2(float2 x, float e) {
    return float2(safePow(x.x, e), safePow(x.y, e));
}

float2 bend(float3 normal, float index, float thickness) {
    float3 transmitted = refract(float3(0.0, 0.0, -1.0), normal, 1.0 / index);
    return transmitted.xy * thickness / max(0.05, -transmitted.z);
}

float4 ps_liquid_glass(VSOut i) : SV_Target {
    float2 halfBox = i.box.zw * 0.5;
    float2 p = i.screenPx - i.box.xy - halfBox;
    float r = clamp(i.lens.x, 0.01, min(halfBox.x, halfBox.y));
    float2 q = abs(p) - (halfBox - r);
    float2 k = max(q, 0.0);

    // L^4.8 superellipse SDF with analytic gradient normalization.
    float m = max(k.x, k.y);
    float2 scaled = k / max(m, 0.0001);
    float norm = m * safePow(dot(safePow2(scaled, 4.8), float2(1.0, 1.0)), 1.0 / 4.8);
    float2 grad = (m > 0.0)
        ? safePow2(k / max(norm, 0.0001), 3.8)
        : ((q.x > q.y) ? float2(1.0, 0.0) : float2(0.0, 1.0));
    float dist = (norm + min(max(q.x, q.y), 0.0) - r) / max(length(grad), 0.001);
    float aa = max(fwidth(dist), 0.65);
    float alpha = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, dist);
    if (alpha <= 0.0) discard;

    float2 baseUV = monitorUV(i.screenPx);
    if (any(baseUV < -0.02) || any(baseUV > 1.02)) discard;

    float bevel = clamp(i.lens.y, 2.0, min(halfBox.x, halfBox.y));
    float t = saturate(1.0 + dist / bevel);
    float rim = smoothstep(0.0, 0.82, t);
    float crystal = saturate(i.material.z);
    float bodyMix = saturate(i.material.x * (1.0 - 0.42 * crystal));

    // iOS 26 Crystal Liquid Glass normal: subtle convex dome swell across the clearer center
    // transitioning into a steep quarter-ellipse optical lip along the outer curved rim.
    float2 radial = p / max(halfBox, float2(1.0, 1.0));
    float3 nDome = normalize(float3(radial * 0.16, 1.0));
    float2 sgn = float2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0);
    float2 outward = normalize(grad) * sgn;
    float tCurve = safePow(t, 1.32);
    float arc = sqrt(max(1.0 - tCurve * tCurve * 0.95, 0.032));
    float height = 1.18 * bevel;
    float3 nBevel = normalize(float3(outward * (height / bevel) * tCurve / arc, 1.0));
    float3 n = normalize(lerp(nDome, nBevel, smoothstep(0.0, 0.30, t)));
    float depth = 0.80 * bevel + height * arc;

    float2 du = sourceUV.zw / viewport;
    float2 footprint = (1.0 + 2.2 * t) * du;
    float2 centerPx = i.box.xy + halfBox;
    // Gentle 2.6% optical lens magnification inside the crystal dome + clamped Snell rim bend
    // (capped well below 24 px so distant objects 36 px outside can never ghost-clone).
    float2 magPx = centerPx + p / (1.0 + 0.026 * (1.0 - 0.45 * rim));
    float2 rawBend = (i.lens.z > 1.0001) ? bend(n, i.lens.z, depth) : float2(0.0, 0.0);
    float maxBend = min(bevel * 1.15, 22.0);
    float bendLen = length(rawBend);
    if (bendLen > maxBend) {
        rawBend *= maxBend / bendLen;
    }
    float2 ray = magPx + rawBend;
    float2 u = clamp(monitorUV(ray), footprint, 1.0 - footprint);
    float2 bUV = saturate(blurUV(ray));

    float3 sharpCol = sharpTex.Sample(linearSamp, u).rgb;
    // Authentic iOS 26 prismatic RGB chromatic dispersion strictly along the curved rim.
    float prism = safePow(1.0 - n.z, 1.25) * i.lens.w * 4.4;
    if (prism > 0.0002 && i.lens.z > 1.0001) {
        float2 bendR = bend(n, max(1.01, i.lens.z - prism), depth);
        float2 bendB = bend(n, i.lens.z + prism, depth);
        float lenR = length(bendR);
        if (lenR > maxBend) bendR *= maxBend / lenR;
        float lenB = length(bendB);
        if (lenB > maxBend) bendB *= maxBend / lenB;
        float2 ur = clamp(monitorUV(magPx + bendR), footprint, 1.0 - footprint);
        float2 ub = clamp(monitorUV(magPx + bendB), footprint, 1.0 - footprint);
        sharpCol.r = sharpTex.Sample(linearSamp, ur).r;
        sharpCol.b = sharpTex.Sample(linearSamp, ub).b;
    }

    float3 soft = blurTex.Sample(linearSamp, bUV).rgb;
    // Clearer jewel-like center blending into razor-sharp refracted curved rim.
    float blurWeight = bodyMix * (1.0 - 0.94 * rim);
    float3 rgb = lerp(sharpCol, soft, blurWeight);

    float3 left_c   = sharpTex.Sample(linearSamp, u - float2(footprint.x, 0.0)).rgb;
    float3 right_c  = sharpTex.Sample(linearSamp, u + float2(footprint.x, 0.0)).rgb;
    float3 top_c    = sharpTex.Sample(linearSamp, u - float2(0.0, footprint.y)).rgb;
    float3 bottom_c = sharpTex.Sample(linearSamp, u + float2(0.0, footprint.y)).rgb;
    float3 surround = (left_c + right_c + top_c + bottom_c) * 0.25;
    float local = luma(surround);

    // Subtle vertical crystal sky-sheen across the upper surface.
    float topSheen = smoothstep(0.10, -0.96, radial.y) * 0.055 * i.material.y;
    rgb += float3(0.88, 0.93, 1.0) * topSheen;

    if (t > 0.0) {
        // Physically coherent rim lighting & signature iOS 26 thin dual-diagonal specular lip:
        // Gather ONLY soft Kawase-blurred ambient glow right at the glass lip (<= 8 px) — NEVER
        // a sharp 36 px-shifted sample from sharpTex — so external buttons, text, HUD popups,
        // and the mouse cursor below the card are NEVER ghost-cloned upward into the bevel.
        float2 incident = float2(luma(left_c - right_c), luma(top_c - bottom_c));
        float3 envGlow = blurTex.Sample(linearSamp, saturate(blurUV(i.screenPx + outward * min(bevel * 0.35, 8.0)))).rgb;
        float2 lightVector = float2(-0.56, -0.83) + incident * 0.65;
        float2 keyDir = lightVector / max(length(lightVector), 0.001);

        float f0 = pow((i.lens.z - 1.0) / (i.lens.z + 1.0), 2.0);
        float fresnel = f0 + (1.0 - f0) * safePow(1.0 - n.z, 3.6);
        float coat = exp(-abs(dist + 0.90) / 1.15);
        float glintMain = safePow(max(dot(outward, keyDir), 0.0), 2.2);
        float glintCounter = safePow(max(dot(outward, -keyDir), 0.0), 3.0);
        float glint = glintMain + 0.50 * glintCounter;

        float3 reflection = lerp(soft, envGlow, 0.42) + float3(0.15, 0.17, 0.20);
        float shoulder = t * (1.0 - t) * 4.0;
        float returnLight = clamp(0.16 * shoulder * i.material.y, 0.0, 0.30);
        rgb = lerp(rgb, reflection, saturate(fresnel * rim * 0.58 + returnLight));
        rgb += float3(0.92, 0.96, 1.0) * coat * (0.12 + 0.62 * glint) * i.material.y * (0.55 + 0.45 * local);

        float light = luma(envGlow);
        float focus = exp(-abs(dist + bevel * 0.30) / max(1.1, bevel * 0.20));
        rgb += focus * rim * (0.09 + 0.30 * light) * i.material.y * lerp(float3(0.46, 0.52, 0.60), envGlow + 0.16, 0.55);
    }

    // Subtle adaptive darkening on bright backdrops so white HUD digits stay razor-sharp.
    float adapt = i.material.w * smoothstep(0.30, 0.92, local);
    rgb *= (1.0 - 0.22 * adapt);

    // Direct premultiplied optical output: 100% refracted & blurred pixels inside the glass
    // silhouette with zero un-refracted bleed-through.
    return float4(saturate(rgb) * alpha, alpha);
}
"#;

pub(super) fn compile_hlsl(source: &str, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, String> {
    let mut code: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let res = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut err),
        )
    };
    if let Err(e) = res {
        let msg = err
            .map(|b| unsafe {
                let slice = std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize());
                String::from_utf8_lossy(slice).into_owned()
            })
            .unwrap_or_else(|| e.to_string());
        return Err(format!("HLSL compile error: {msg}"));
    }
    let blob = code.ok_or_else(|| "D3DCompile returned null bytecode".to_string())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
    };
    Ok(bytes)
}


pub(super) struct CachedHlslBytecodes {
    pub(super) vs_cp: Vec<u8>,
    pub(super) ps_cp: Vec<u8>,
    pub(super) vs_fs: Vec<u8>,
    pub(super) ps_kw: Vec<u8>,
    pub(super) vs_sf: Vec<u8>,
    pub(super) ps_lg: Vec<u8>,
}

pub(super) fn cached_hlsl_bytecodes() -> Result<&'static CachedHlslBytecodes, String> {
    static CACHE: OnceLock<Result<CachedHlslBytecodes, String>> = OnceLock::new();
    match CACHE.get_or_init(|| {
        Ok(CachedHlslBytecodes {
            vs_cp: compile_hlsl(COMPOSITE_HLSL, s!("vs_composite"), s!("vs_4_0"))?,
            ps_cp: compile_hlsl(COMPOSITE_HLSL, s!("ps_composite"), s!("ps_4_0"))?,
            vs_fs: compile_hlsl(KAWASE_HLSL, s!("vs_fullscreen"), s!("vs_4_0"))?,
            ps_kw: compile_hlsl(KAWASE_HLSL, s!("ps_kawase"), s!("ps_4_0"))?,
            vs_sf: compile_hlsl(LIQUID_GLASS_HLSL, s!("vs_surface"), s!("vs_4_0"))?,
            ps_lg: compile_hlsl(LIQUID_GLASS_HLSL, s!("ps_liquid_glass"), s!("ps_4_0"))?,
        })
    }) {
        Ok(bc) => Ok(bc),
        Err(e) => Err(e.clone()),
    }
}

