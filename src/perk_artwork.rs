use std::sync::OnceLock;

use serde::Deserialize;

use crate::teammate_perks::CapturedTile;

const SAMPLE: u32 = 24;
const CELLS: usize = (SAMPLE * SAMPLE) as usize;
const MASK_RADIUS: f32 = SAMPLE as f32 * 0.41;
const MATCH_SCALES: [f32; 4] = [0.84, 0.90, 0.96, 1.02];
const SHIFTS_PER_SCALE: usize = 9;

const HIRES: u32 = 36;
const HIRES_CELLS: usize = (HIRES * HIRES) as usize;
const HIRES_RADIUS: f32 = HIRES as f32 * 0.415;
const HIRES_SCALES: [f32; 4] = [0.84, 0.90, 0.96, 1.02];

#[derive(Deserialize)]
struct Manifest {
    tile_size: u32,
    columns: u32,
    records: Vec<IconRecord>,
}

#[derive(Deserialize)]
struct IconRecord {
    id: String,
}

struct Icon {
    id: String,
    artwork_59: image::RgbaImage,
    /// Packed interior-diamond coarse templates (`coarse_mask().len()` floats each — 2.8× smaller & SIMD-friendly!).
    samples_packed: Vec<Vec<f32>>,
    /// Precomputed `(side, sparse_nonzero_(ax, ay, lum))` for each scale in `HIRES_SCALES`
    /// (skips ~65% transparent/zero pixels during `hires_icon_score` with bit-exact results!).
    hires_sparse: Vec<(i32, Vec<(i32, i32, f32)>)>,
}

struct MaskMeta {
    indices: Vec<usize>,
    in_mask: [bool; HIRES_CELLS],
}

fn mask_indices(side: u32, radius: f32) -> Vec<usize> {
    let half = side as f32 * 0.5;
    let mut out = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let d = (x as f32 + 0.5 - half).abs() + (y as f32 + 0.5 - half).abs();
            if d <= radius {
                out.push((y * side + x) as usize);
            }
        }
    }
    out
}

fn coarse_mask() -> &'static [usize] {
    static COARSE: OnceLock<Vec<usize>> = OnceLock::new();
    COARSE.get_or_init(|| mask_indices(SAMPLE, MASK_RADIUS))
}

fn hires_mask() -> &'static MaskMeta {
    static META: OnceLock<MaskMeta> = OnceLock::new();
    META.get_or_init(|| {
        let indices = mask_indices(HIRES, HIRES_RADIUS);
        let mut in_mask = [false; HIRES_CELLS];
        for &idx in &indices {
            in_mask[idx] = true;
        }
        MaskMeta { indices, in_mask }
    })
}

#[inline]
fn dot_packed_8lane(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; 8];
    let mut ca = a.chunks_exact(8);
    let mut cb = b.chunks_exact(8);
    for (xa, xb) in ca.by_ref().zip(cb.by_ref()) {
        for i in 0..8 {
            acc[i] += xa[i] * xb[i];
        }
    }
    let mut sum = (acc[0] + acc[1]) + (acc[2] + acc[3]) + (acc[4] + acc[5]) + (acc[6] + acc[7]);
    for (&xa, &xb) in ca.remainder().iter().zip(cb.remainder().iter()) {
        sum += xa * xb;
    }
    sum
}

fn normalized_glyph(mut sample: impl FnMut(u32, u32) -> f32) -> [f32; CELLS] {
    let mut values = [0.0; CELLS];
    for y in 0..SAMPLE {
        for x in 0..SAMPLE {
            let distance = (x as f32 + 0.5 - SAMPLE as f32 / 2.0).abs()
                + (y as f32 + 0.5 - SAMPLE as f32 / 2.0).abs();
            if distance <= MASK_RADIUS {
                values[(y * SAMPLE + x) as usize] = sample(x, y);
            }
        }
    }
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm != 0.0 {
        values.iter_mut().for_each(|value| *value /= norm);
    }
    values
}

fn artwork_glyph(art: &image::RgbaImage, dx: i32, dy: i32) -> [f32; CELLS] {
    let size = art.width();
    let at = (SAMPLE as i32 - size as i32) / 2;
    normalized_glyph(|x, y| {
        let (x, y) = (x as i32 - at - dx, y as i32 - at - dy);
        if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
            return 0.0;
        }
        let [r, g, b, alpha] = art.get_pixel(x as u32, y as u32).0;
        (f32::from(r.min(g).min(b)) / 255.0 * 1.6).min(1.0) * (f32::from(alpha) / 255.0)
    })
}

/// Adaptive background floor from the 35th percentile of min(R,G,B) inside the diamond.
/// Removes any rarity fill (amber/green/blue/purple) cleanly while preserving thin anti-aliased
/// white strokes across 720p..4K, dimmed transitions, lower UI scales, and ReShade LUTs/gamma lifts.
fn adaptive_captured_values(image: &image::RgbaImage, side: u32, radius: f32) -> Vec<f32> {
    let reduced = image::imageops::resize(image, side, side, image::imageops::FilterType::Triangle);
    let half = side as f32 * 0.5;
    let cap_n = (side * side / 2) as usize;
    let mut inner_mins = Vec::with_capacity(cap_n);
    let mut inner_lumas = Vec::with_capacity(cap_n);
    let mut raw_mins = vec![0.0f32; (side * side) as usize];
    let mut raw_lumas = vec![0.0f32; (side * side) as usize];
    for y in 0..side {
        for x in 0..side {
            let d = (x as f32 + 0.5 - half).abs() + (y as f32 + 0.5 - half).abs();
            if d <= radius {
                let [r, g, b, _] = reduced.get_pixel(x, y).0;
                let min_c = r.min(g).min(b);
                let max_c = r.max(g).max(b);
                let m = f32::from(min_c);
                let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
                let desat = (luma - 0.35 * f32::from(max_c - min_c)).max(0.0);
                let idx = (y * side + x) as usize;
                raw_mins[idx] = m;
                raw_lumas[idx] = desat;
                inner_mins.push(m);
                inner_lumas.push(desat);
            }
        }
    }
    if inner_mins.is_empty() {
        return vec![0.0; (side * side) as usize];
    }
    inner_mins.sort_by(|a, b| a.total_cmp(b));
    inner_lumas.sort_by(|a, b| a.total_cmp(b));
    let p95_min = inner_mins[inner_mins.len() * 95 / 100];
    let p95_luma = inner_lumas[inner_lumas.len() * 95 / 100];
    // If a strong warm/cool ReShade LUT depresses min(R,G,B) on white strokes far below luma,
    // use chroma-penalized luma instead; otherwise keep the exact neutral min(R,G,B) extractor!
    let use_desat = p95_luma - p95_min > 28.0 && p95_min < 175.0;
    let (raw, sorted) = if use_desat {
        (&raw_lumas, &inner_lumas)
    } else {
        (&raw_mins, &inner_mins)
    };
    let p25 = sorted[sorted.len() * 25 / 100];
    let p95 = sorted[sorted.len() * 95 / 100];
    let max_floor = (p95 - 35.0).clamp(42.0, 185.0);
    let floor = (p25 + 22.0).clamp(42.0, max_floor);
    let denom = (p95.max(220.0) - floor).max(40.0);
    let mut out = vec![0.0f32; (side * side) as usize];
    for y in 0..side {
        for x in 0..side {
            let d = (x as f32 + 0.5 - half).abs() + (y as f32 + 0.5 - half).abs();
            if d <= radius {
                let idx = (y * side + x) as usize;
                out[idx] = ((raw[idx] - floor).max(0.0) / denom).min(1.0);
            }
        }
    }
    out
}

fn load_icons() -> Option<Vec<Icon>> {
    let manifest: Manifest = serde_json::from_str(
        include_str!("../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
    )
    .ok()?;
    let atlas = image::load_from_memory(include_bytes!("../assets/ui/teammate-perks.png"))
        .ok()?
        .into_rgba8();
    let mut icons = Vec::new();
    if manifest.columns == 0 || manifest.tile_size == 0 {
        return None;
    }
    for (index, record) in manifest.records.into_iter().enumerate() {
        let x = index as u32 % manifest.columns * manifest.tile_size;
        let y = index as u32 / manifest.columns * manifest.tile_size;
        if x + manifest.tile_size > atlas.width() || y + manifest.tile_size > atlas.height() {
            return None;
        }
        let artwork = image::imageops::crop_imm(
            &atlas,
            x,
            y,
            manifest.tile_size,
            manifest.tile_size,
        )
        .to_image();
        let mask_idx = coarse_mask();
        let mut samples_packed = Vec::with_capacity(MATCH_SCALES.len() * SHIFTS_PER_SCALE);
        for scale in MATCH_SCALES {
            let size = (SAMPLE as f32 * scale).round() as u32;
            let reduced = image::imageops::resize(
                &artwork,
                size,
                size,
                image::imageops::FilterType::Triangle,
            );
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let full = artwork_glyph(&reduced, dx, dy);
                    samples_packed.push(mask_idx.iter().map(|&idx| full[idx]).collect());
                }
            }
        }
        let hires_sparse = HIRES_SCALES
            .iter()
            .map(|&scale| {
                let size = (HIRES as f32 * scale).round() as u32;
                let art = image::imageops::resize(
                    &artwork,
                    size,
                    size,
                    image::imageops::FilterType::Triangle,
                );
                let mut sparse = Vec::with_capacity((size * size / 2) as usize);
                for ay in 0..size {
                    for ax in 0..size {
                        let [r, g, b, alpha] = art.get_pixel(ax, ay).0;
                        let bv = (f32::from(r.min(g).min(b)) / 255.0 * 1.6).min(1.0)
                            * (f32::from(alpha) / 255.0);
                        if bv > 0.0 {
                            sparse.push((ax as i32, ay as i32, bv));
                        }
                    }
                }
                (size as i32, sparse)
            })
            .collect();
        let artwork_59 = image::imageops::resize(
            &artwork,
            59,
            59,
            image::imageops::FilterType::Lanczos3,
        );
        icons.push(Icon {
            id: record.id,
            artwork_59,
            samples_packed,
            hires_sparse,
        });
    }
    Some(icons)
}

static ICONS: OnceLock<Vec<Icon>> = OnceLock::new();

fn icons() -> &'static [Icon] {
    ICONS.get_or_init(|| load_icons().unwrap_or_default())
}

/// Decodes and precomputes the 180-perk template bank in the background at app startup so
/// the player's first Tab press has 0 ms cold-start latency.
pub fn prewarm() {
    let _ = icons();
}

fn captured_glyph_coarse_packed(image: &image::RgbaImage) -> Vec<f32> {
    let vals = adaptive_captured_values(image, SAMPLE, MASK_RADIUS);
    let mask_idx = coarse_mask();
    let mut out: Vec<f32> = mask_idx.iter().map(|&idx| vals[idx]).collect();
    let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        let inv = 1.0 / norm;
        for dst in &mut out {
            *dst *= inv;
        }
    }
    out
}

/// Evaluates an icon against a pre-extracted `HIRES × HIRES` captured diamond using
/// combined cosine + zero-mean NCC across all scales with fast coarse-then-fine `±2` shifts.
fn hires_icon_score(
    icon: &Icon,
    cap: &[f32],
    cap_norm: f32,
    cap_mean: f32,
    cap_zm_norm: f32,
) -> (f32, [f32; HIRES_SCALES.len()]) {
    let meta = hires_mask();
    let in_mask = &meta.in_mask;
    let n = meta.indices.len() as f32;
    let mut best_overall = 0.0f32;
    let mut per_scale = [0.0f32; HIRES_SCALES.len()];

    for (si, (size, art_sparse)) in icon.hires_sparse.iter().enumerate() {
        let size = *size;
        let at = (HIRES as i32 - size) / 2;
        let eval_shift = |dx: i32, dy: i32| -> f32 {
            let mut dot = 0.0f32;
            let mut sum_b = 0.0f32;
            let mut sq_b = 0.0f32;
            let ox = at + dx;
            let oy = at + dy;
            for &(ax, ay, bv) in art_sparse {
                let cx = ax + ox;
                let cy = ay + oy;
                if (cx as u32) < HIRES && (cy as u32) < HIRES {
                    let idx = (cy as u32 * HIRES + cx as u32) as usize;
                    if in_mask[idx] {
                        dot += cap[idx] * bv;
                        sum_b += bv;
                        sq_b += bv * bv;
                    }
                }
            }
            if sq_b <= 1e-6 {
                return 0.0;
            }
            let cos = dot / (cap_norm * sq_b.sqrt());
            let mean_b = sum_b / n;
            let var_b = (sq_b - n * mean_b * mean_b).max(0.0);
            let ncc = if var_b > 1e-6 && cap_zm_norm > 1e-6 {
                let cov = dot - cap_mean * sum_b;
                (cov / (cap_zm_norm * var_b.sqrt())).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            0.45 * cos + 0.55 * ncc
        };

        // Coarse pass over {-2, 0, +2} × {-2, 0, +2}, then deduplicated fine ±1 around the peak.
        let mut best_shift = (0i32, 0i32);
        let mut scale_best = 0.0f32;
        let mut seen_mask = 0u32;
        for dy in [-2i32, 0, 2] {
            for dx in [-2i32, 0, 2] {
                seen_mask |= 1u32 << ((dy + 2) * 5 + (dx + 2));
                let sc = eval_shift(dx, dy);
                if sc > scale_best {
                    scale_best = sc;
                    best_shift = (dx, dy);
                }
            }
        }
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let nx = (best_shift.0 + dx).clamp(-2, 2);
                let ny = (best_shift.1 + dy).clamp(-2, 2);
                let bit = 1u32 << ((ny + 2) * 5 + (nx + 2));
                if seen_mask & bit != 0 {
                    continue;
                }
                seen_mask |= bit;
                let sc = eval_shift(nx, ny);
                if sc > scale_best {
                    scale_best = sc;
                }
            }
        }
        per_scale[si] = scale_best;
        best_overall = best_overall.max(scale_best);
    }
    (best_overall, per_scale)
}

struct Identification {
    icon: &'static Icon,
    score: f32,
    margin: f32,
    tail_margin: f32,
    agreeing_scales: usize,
}

fn identify_image(image: &image::RgbaImage) -> Option<Identification> {
    let coarse = captured_glyph_coarse_packed(image);
    if coarse.iter().all(|&v| v == 0.0) {
        return None;
    }

    // Stage 1: packed 8-lane SIMD-friendly 24×24 shortlist across the full 180-perk catalog.
    let all = icons();
    if all.is_empty() {
        return None;
    }
    let mut ranked: Vec<(&'static Icon, f32)> = Vec::with_capacity(all.len());
    for icon in all {
        let mut score = 0.0f32;
        for reference in &icon.samples_packed {
            let s = dot_packed_8lane(&coarse, reference);
            if s > score {
                score = s;
            }
        }
        ranked.push((icon, score));
    }
    let shortlist_len = ranked.len().min(16);
    ranked.select_nth_unstable_by(shortlist_len.saturating_sub(1), |a, b| b.1.total_cmp(&a.1));
    let shortlist = &ranked[..shortlist_len];

    // Stage 2: high-resolution 36×36 combined Cosine + zero-mean NCC re-ranking with ±2 shifts.
    let cap = adaptive_captured_values(image, HIRES, HIRES_RADIUS);
    debug_assert_eq!(cap.len(), HIRES_CELLS);
    let indices = &hires_mask().indices;
    let n = indices.len() as f32;
    let mut sum_a = 0.0f32;
    let mut sq_a = 0.0f32;
    for &idx in indices {
        let v = cap[idx];
        sum_a += v;
        sq_a += v * v;
    }
    let cap_norm = sq_a.sqrt();
    if cap_norm <= 1e-6 {
        return None;
    }
    let cap_mean = sum_a / n;
    let cap_zm_norm = (sq_a - n * cap_mean * cap_mean).max(0.0).sqrt();

    let mut scored: Vec<(&'static Icon, f32)> = Vec::with_capacity(shortlist.len());
    let mut scale_winners: [(Option<&'static Icon>, f32); HIRES_SCALES.len()] =
        [(None, 0.0); HIRES_SCALES.len()];

    for &(icon, _) in shortlist {
        let (score, per_scale) = hires_icon_score(icon, &cap, cap_norm, cap_mean, cap_zm_norm);
        for (winner, sc) in scale_winners.iter_mut().zip(per_scale) {
            if sc > winner.1 {
                *winner = (Some(icon), sc);
            }
        }
        scored.push((icon, score));
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (icon, first) = *scored.first()?;
    let second = scored.get(1).map_or(0.0, |v| v.1);
    let eighth = scored.get(7).or_else(|| scored.last()).map_or(0.0, |v| v.1);

    let agreeing_scales = scale_winners
        .iter()
        .filter(|(winner, _)| winner.is_some_and(|w| std::ptr::eq(w, icon)))
        .count();
    Some(Identification {
        icon,
        score: first,
        margin: first - second,
        tail_margin: first - eighth,
        agreeing_scales,
    })
}

fn rarity_background(tile: &CapturedTile) -> [u8; 3] {
    let mut counts = [0; 4];
    for &[r, g, b, a] in tile.rgba.as_chunks::<4>().0 {
        if a == 0 {
            continue;
        }
        let max_c = r.max(g).max(b);
        if max_c < 35 {
            continue;
        }
        let min_c = r.min(g).min(b);
        let diff = max_c - min_c;
        if diff == 0 || ((u32::from(diff) * 255) / u32::from(max_c)) < 55 {
            continue;
        }
        let (hue, _, _) = crate::vision::bgr_to_hsv_cv(b, g, r);
        match hue {
            14..=39 => counts[0] += 1,
            40..=89 => counts[1] += 1,
            90..=124 => counts[2] += 1,
            125..=170 => counts[3] += 1,
            _ => {}
        }
    }
    match counts
        .iter()
        .enumerate()
        .rev()
        .max_by_key(|&(i, count)| (*count, i))
        .map(|(i, _)| i)
    {
        Some(0) => [120, 92, 40],
        Some(1) => [52, 94, 49],
        Some(2) => [47, 76, 107],
        _ => [82, 52, 100],
    }
}

impl Identification {
    fn accepted(&self) -> bool {
        // High-res zero-mean NCC cleanly separates real perks (score 0.76..0.97) from text/noise (< 0.55).
        let decisive_lead = (self.score >= 0.72 && self.margin >= 0.14 && self.agreeing_scales >= 2)
            || (self.score >= 0.70 && self.margin >= 0.17 && self.agreeing_scales >= 3);
        let clear_lead = self.score >= 0.78
            && self.margin >= if self.score >= 0.86 { 0.025 } else { 0.055 };
        // Visually similar perk families (e.g. eye perks: Kindred / Déjà Vu / Dark Sense / Eyes of Belmont /
        // Object of Obsession) share ~80% of their glyph, so #1..#5 are close while towering above #8+.
        let twin_family = (self.tail_margin >= 0.16
            && self.margin >= 0.004
            && ((self.score >= 0.75 && self.agreeing_scales >= 2)
                || (self.score >= 0.84 && self.margin >= 0.007)))
            || (self.score >= 0.86 && self.margin >= 0.002);
        decisive_lead || clear_lead || twin_family
    }
}

fn render_artwork_tile(artwork_59: &image::RgbaImage, catalog_id: &'static str, bg: [u8; 3]) -> CapturedTile {
    let side = 64;
    let art_side = 59;
    let at = (side - art_side) / 2;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut rgb = bg;
            if (at..at + art_side).contains(&x) && (at..at + art_side).contains(&y) {
                let [r, g, b, alpha] = artwork_59.get_pixel(x - at, y - at).0;
                for (i, channel) in [r, g, b].into_iter().enumerate() {
                    let foreground = (u16::from(channel) * 8 / 5).min(255);
                    rgb[i] = ((foreground * u16::from(alpha)
                        + u16::from(bg[i]) * (255 - u16::from(alpha)))
                        / 255) as u8;
                }
            }
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    CapturedTile {
        width: side,
        height: side,
        rgba,
        catalog_id: Some(catalog_id),
        demo: false,
    }
}

fn render_icon_tile(icon: &'static Icon, bg: [u8; 3]) -> CapturedTile {
    render_artwork_tile(&icon.artwork_59, icon.id.as_str(), bg)
}

/// Fast-path bundled artwork tiles for 3 sample teammate slots in Settings live preview.
/// Reuses already-warmed `ICONS` when available or crops only these 12 icons from the atlas
/// without building all 180 multi-scale matching templates.
pub fn preview_sample_slot_tiles() -> &'static [[Option<CapturedTile>; 4]; 3] {
    static SAMPLE: OnceLock<[[Option<CapturedTile>; 4]; 3]> = OnceLock::new();
    SAMPLE.get_or_init(|| {
        const PURPLE: [u8; 3] = [82, 52, 100];
        const GREEN: [u8; 3] = [52, 94, 49];
        const SPEC: [[(&str, [u8; 3]); 4]; 3] = [
            [
                ("perk_survivor_dead_hard", PURPLE),
                ("perk_survivor_adrenaline", PURPLE),
                ("perk_survivor_unbreakable", PURPLE),
                ("perk_survivor_decisive_strike", PURPLE),
            ],
            [
                ("perk_survivor_sprint_burst", PURPLE),
                ("perk_survivor_off_the_record", PURPLE),
                ("perk_survivor_resilience", GREEN),
                ("perk_survivor_windows_of_opportunity", PURPLE),
            ],
            [
                ("perk_survivor_lithe", PURPLE),
                ("perk_survivor_deliverance", PURPLE),
                ("perk_survivor_we_ll_make_it", GREEN),
                ("perk_survivor_kindred", PURPLE),
            ],
        ];
        if let Some(loaded) = ICONS.get() {
            return std::array::from_fn(|si| {
                std::array::from_fn(|pi| {
                    let (id, bg) = SPEC[si][pi];
                    loaded
                        .iter()
                        .find(|ic| ic.id == id)
                        .map(|ic| render_icon_tile(ic, bg))
                })
            });
        }
        let manifest: Option<Manifest> = serde_json::from_str(
            include_str!("../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
        )
        .ok();
        let atlas = image::load_from_memory(include_bytes!("../assets/ui/teammate-perks.png"))
            .ok()
            .map(image::DynamicImage::into_rgba8);
        let (Some(manifest), Some(atlas)) = (manifest, atlas) else {
            return Default::default();
        };
        if manifest.columns == 0 || manifest.tile_size == 0 {
            return Default::default();
        }
        std::array::from_fn(|si| {
            std::array::from_fn(|pi| {
                let (id, bg) = SPEC[si][pi];
                let idx = manifest.records.iter().position(|r| r.id == id)?;
                let x = idx as u32 % manifest.columns * manifest.tile_size;
                let y = idx as u32 / manifest.columns * manifest.tile_size;
                if x + manifest.tile_size > atlas.width() || y + manifest.tile_size > atlas.height() {
                    return None;
                }
                let crop = image::imageops::crop_imm(
                    &atlas,
                    x,
                    y,
                    manifest.tile_size,
                    manifest.tile_size,
                )
                .to_image();
                let art59 = image::imageops::resize(
                    &crop,
                    59,
                    59,
                    image::imageops::FilterType::Lanczos3,
                );
                Some(render_artwork_tile(&art59, id, bg))
            })
        })
    })
}

pub fn build_tile_from_id(id: &str, bg: [u8; 3]) -> Option<CapturedTile> {
    let icon = icons().iter().find(|ic| ic.id == id)?;
    let safe_bg = if bg == [0, 0, 0] { [82, 52, 100] } else { bg };
    Some(render_icon_tile(icon, safe_bg))
}

pub fn tile_rarity_bg(tile: &CapturedTile) -> [u8; 3] {
    if tile.catalog_id.is_some() && tile.width == 64 && tile.height == 64 && tile.rgba.len() >= 4 && tile.rgba[3] == 255 {
        return [tile.rgba[0], tile.rgba[1], tile.rgba[2]];
    }
    rarity_background(tile)
}

fn shift_image_clamped(src: &image::RgbaImage, dx: i32, dy: i32, dst: &mut image::RgbaImage) {
    let w = src.width() as i32;
    let h = src.height() as i32;
    for y in 0..h {
        let sy = (y - dy).clamp(0, h - 1) as u32;
        for x in 0..w {
            let sx = (x - dx).clamp(0, w - 1) as u32;
            dst.put_pixel(x as u32, y as u32, *src.get_pixel(sx, sy));
        }
    }
}

pub fn resolve(tile: &CapturedTile) -> Option<CapturedTile> {
    let image = image::RgbaImage::from_raw(tile.width, tile.height, tile.rgba.clone())?;
    let initial = identify_image(&image)?;
    let mut icon = initial.icon;
    if !initial.accepted() {
        // If border centering landed slightly off-center (common at non-100% UI scale), verify with
        // resolution-scaled edge-clamped pixel nudges: require >= 2 agreeing accepted nudges.
        if initial.score < 0.68 {
            return None;
        }
        let step = (tile.width as i32 / 26).max(1);
        let mut counts: Vec<(&'static Icon, usize, f32)> = Vec::new();
        let mut early_winner: Option<&'static Icon> = None;
        let mut aligned = image::RgbaImage::new(tile.width, tile.height);
        for (dx, dy) in [
            (0, step),
            (0, -step),
            (step, 0),
            (-step, 0),
            (step, step),
            (-step, step),
            (step, -step),
            (-step, -step),
        ] {
            shift_image_clamped(&image, dx, dy, &mut aligned);
            if let Some(m) = identify_image(&aligned) {
                if m.accepted() {
                    if let Some(slot) = counts.iter_mut().find(|(ic, _, _)| std::ptr::eq(*ic, m.icon)) {
                        slot.1 += 1;
                        slot.2 = slot.2.max(m.score);
                        if slot.1 >= 2 {
                            early_winner = Some(slot.0);
                            break;
                        }
                    } else {
                        counts.push((m.icon, 1, m.score));
                    }
                }
            }
        }
        let Some(best_icon) = early_winner.or_else(|| {
            counts
                .into_iter()
                .filter(|&(_, cnt, _)| cnt >= 2)
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
                .map(|(ic, _, _)| ic)
        }) else {
            return None;
        };
        icon = best_icon;
    }
    let bg = rarity_background(tile);
    Some(render_icon_tile(icon, bg))
}

/// Resolves a tile with direct source-frame nudge fallback so border clipping on an off-center
/// pre-crop can NEVER hide real pixels from the classifier!
pub fn resolve_in_frame(
    tile: &CapturedTile,
    crop_shifted: impl Fn(i32, i32) -> Option<CapturedTile>,
) -> Option<CapturedTile> {
    let image = image::RgbaImage::from_raw(tile.width, tile.height, tile.rgba.clone())?;
    let initial = identify_image(&image)?;
    if initial.accepted() {
        return Some(render_icon_tile(initial.icon, rarity_background(tile)));
    }
    if initial.score < 0.45 {
        return None;
    }
    let step = (tile.width as i32 / 26).max(1);
    let mut counts: Vec<(&'static Icon, usize, f32, f32, usize, [u8; 3])> = Vec::new();
    for (dx, dy) in [
        (0, step),
        (0, -step),
        (step, 0),
        (-step, 0),
        (step, step),
        (-step, step),
        (step, -step),
        (-step, -step),
    ] {
        let Some(shifted_tile) = crop_shifted(dx, dy) else {
            continue;
        };
        let Some(shifted_img) = image::RgbaImage::from_raw(
            shifted_tile.width,
            shifted_tile.height,
            shifted_tile.rgba.clone(),
        ) else {
            continue;
        };
        if let Some(m) = identify_image(&shifted_img) {
            if m.accepted() {
                if let Some(slot) = counts.iter_mut().find(|s| std::ptr::eq(s.0, m.icon)) {
                    slot.1 += 1;
                    if m.score > slot.2 {
                        slot.2 = m.score;
                        slot.3 = m.margin;
                        slot.4 = m.agreeing_scales;
                        slot.5 = rarity_background(&shifted_tile);
                    }
                    if slot.1 >= 2 {
                        return Some(render_icon_tile(slot.0, slot.5));
                    }
                } else {
                    counts.push((
                        m.icon,
                        1,
                        m.score,
                        m.margin,
                        m.agreeing_scales,
                        rarity_background(&shifted_tile),
                    ));
                }
            }
        }
    }
    counts
        .into_iter()
        .filter(|&(_, cnt, sc, margin, agreeing, _)| {
            cnt >= 2 || sc >= 0.84 || (sc >= 0.76 && margin >= 0.14 && agreeing >= 2)
        })
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
        .map(|(ic, _, _, _, _, bg)| render_icon_tile(ic, bg))
}

/// High-confidence resolver returning both the matched tile (if accepted) and best NCC score,
/// letting callers skip redundant `peak` shift loops on non-perk slots and enforce stricter
/// acceptance on heavily red-contaminated bypassed cells.
pub(crate) fn resolve_strict_with_score(
    tile: &CapturedTile,
    red_contaminated: bool,
) -> (Option<CapturedTile>, f32) {
    let Some(image) = image::RgbaImage::from_raw(tile.width, tile.height, tile.rgba.clone()) else {
        return (None, 0.0);
    };
    let Some(m) = identify_image(&image) else {
        return (None, 0.0);
    };
    let strict_ok = if red_contaminated {
        // Heavily red-contaminated cells (already gated by 45° diamond-border geometry) require
        // high twin-family/sharp confidence (`score >= 0.84`), a strong multi-scale lead
        // (`score >= 0.77 && margin >= 0.11 && agreeing_scales >= 3`), or a decisive lead
        // (`score >= 0.73 && margin >= 0.14`), rejecting random Borgo red scenery
        // (`score = 0.826, margin = 0.081`) while recovering shifted 720p, mid-fade, and
        // twin-family red-tinted perks.
        m.accepted()
            && m.agreeing_scales >= 2
            && (m.score >= 0.84
                || (m.score >= 0.77 && m.margin >= 0.11 && m.agreeing_scales >= 3)
                || (m.score >= 0.73 && m.margin >= 0.14))
    } else {
        m.accepted()
            && (m.score >= 0.78 || (m.score >= 0.73 && m.margin >= 0.14 && m.agreeing_scales >= 2))
    };
    let hit = strict_ok.then(|| render_icon_tile(m.icon, rarity_background(tile)));
    (hit, m.score)
}

/// High-confidence resolver for locked grid slots that were bypassed by `perk_diamond_score`:
/// requires strong zero-mean NCC acceptance (`score >= 0.78`, or `score >= 0.73` with decisive
/// runner-up margin and multi-scale agreement) so empty slots or text never pass.
#[cfg_attr(not(test), allow(dead_code))]
pub fn resolve_strict(tile: &CapturedTile) -> Option<CapturedTile> {
    resolve_strict_with_score(tile, false).0
}

#[cfg(test)]
pub(crate) fn match_details(tile: &CapturedTile) -> Option<(&str, f32, f32)> {
    identify_image(&image::RgbaImage::from_raw(
        tile.width,
        tile.height,
        tile.rgba.clone(),
    )?)
    .map(|m| (m.icon.id.as_str(), m.score, m.margin))
}

#[cfg(test)]
pub(crate) fn match_full_details(tile: &CapturedTile) -> Option<(&str, f32, f32, usize, bool)> {
    identify_image(&image::RgbaImage::from_raw(
        tile.width,
        tile.height,
        tile.rgba.clone(),
    )?)
    .map(|m| (m.icon.id.as_str(), m.score, m.margin, m.agreeing_scales, m.accepted()))
}

#[cfg(test)]
#[test]
fn every_registered_perk_has_a_unique_id_and_visible_bundled_artwork() {
    let manifest: Manifest = serde_json::from_str(
        include_str!("../assets/data/teammate_perks.json").trim_start_matches('\u{feff}'),
    )
    .unwrap();
    assert_eq!(manifest.records.len(), icons().len());
    assert!(icons().len() >= 180);
    let mut ids = std::collections::HashSet::new();
    for icon in icons() {
        assert!(ids.insert(&icon.id), "duplicate perk ID: {}", icon.id);
        assert!(
            icon.artwork_59.pixels().any(|pixel| pixel[3] > 128),
            "empty artwork: {}",
            icon.id
        );
        assert!(
            icon.samples_packed
                .iter()
                .all(|sample| sample.iter().any(|&v| v > 0.0)),
            "empty glyph: {}",
            icon.id
        );
    }
}
