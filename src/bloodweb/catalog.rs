use super::*;

pub struct IconCatalog {
    pub root: PathBuf,
    pub items: Vec<CatalogItem>,
    pub killers: Vec<String>,
    pub(super) by_id: HashMap<String, usize>,
    /// Bounded 4-entry LRU cache of extracted 32x32 glyph feature sets (Survivor + recent Killers).
    pub(super) matcher_cache: Mutex<Vec<(String, Arc<Vec<GlyphFeature>>)>>,
    /// Single-flight guard preventing concurrent prewarm + scan threads from decoding the same PNGs twice.
    pub(super) prepare_lock: Mutex<()>,
}

impl IconCatalog {
    pub fn load(root: &Path) -> Self {
        let path = root.join("assets").join("data").join("icon_catalog.json");
        let mut items: Vec<CatalogItem> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let mut killers_set: HashSet<String> = HashSet::new();
        let mut by_id = HashMap::with_capacity(items.len());
        for (i, it) in items.iter_mut().enumerate() {
            it.index_search_text();
            by_id.insert(it.id.clone(), i);
            if it.role == "killer" && !it.character.is_empty() {
                killers_set.insert(it.character.clone());
            }
        }
        let mut killers: Vec<String> = killers_set.into_iter().collect();
        killers.sort();
        if killers.is_empty() {
            killers.push("blight".into());
        }

        Self {
            root: root.to_path_buf(),
            items,
            killers,
            by_id,
            matcher_cache: Mutex::new(Vec::with_capacity(4)),
            prepare_lock: Mutex::new(()),
        }
    }

    pub fn by_id(&self, id: &str) -> Option<&CatalogItem> {
        self.by_id.get(id).and_then(|&i| self.items.get(i))
    }

    pub fn filter(&self, role: &str, character: &str) -> Vec<&CatalogItem> {
        self.items
            .iter()
            .filter(|it| {
                if it.role != role {
                    return false;
                }
                if role == "killer" {
                    it.character.is_empty() || it.character.eq_ignore_ascii_case(character)
                } else {
                    true
                }
            })
            .collect()
    }

    pub(super) fn prepare_features(&self, role: &str, character: &str) -> Arc<Vec<GlyphFeature>> {
        const MAX_CACHE_ENTRIES: usize = 4;
        let key = if role == "survivor" {
            "survivor:all".to_string()
        } else {
            format!("{}:{}", role, character)
        };
        let cache_lookup = || -> Option<Arc<Vec<GlyphFeature>>> {
            let mut guard = self.matcher_cache.lock().ok()?;
            let pos = guard.iter().position(|(k, _)| k == &key)?;
            let last = guard.len() - 1;
            if pos != last {
                let entry = guard.remove(pos);
                guard.push(entry);
            }
            Some(Arc::clone(&guard.last()?.1))
        };
        if let Some(hit) = cache_lookup() {
            return hit;
        }

        // Single-flight guard: if another thread just finished decoding this character, reuse it immediately.
        let _flight = self.prepare_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache_lookup() {
            return hit;
        }

        let filtered = self.filter(role, character);
        let extract_one = |item: &CatalogItem| -> Option<GlyphFeature> {
            let p = self.root.join(&item.image);
            let img = image::open(&p).ok()?;
            let rgba = img.to_rgba8();
            let (vec, norm_sq, shade16, has_shade) = extract_glyph_from_rgba(&rgba)?;
            let dilated_block_norms = compute_dilated_block_norms_8x8(&vec);
            Some(GlyphFeature {
                id: item.id.clone(),
                name: item.name.clone(),
                rarity: item.rarity.clone(),
                category: item.category.clone(),
                vec,
                dilated_block_norms,
                norm_sq,
                shade16,
                has_shade,
            })
        };

        let threads = if filtered.len() >= 24 {
            std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 4))
                .unwrap_or(2)
        } else {
            1
        };
        let feats: Vec<GlyphFeature> = if threads > 1 {
            let chunk_size = filtered.len().div_ceil(threads);
            let mut buckets: Vec<Vec<GlyphFeature>> = std::thread::scope(|scope| {
                let handles: Vec<_> = filtered
                    .chunks(chunk_size)
                    .map(|chunk| {
                        scope.spawn(move || {
                            crate::set_background_thread_priority(true);
                            let mut local = Vec::with_capacity(chunk.len());
                            for item in chunk {
                                if let Some(feat) = extract_one(item) {
                                    local.push(feat);
                                }
                            }
                            local
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_default())
                    .collect()
            });
            let total: usize = buckets.iter().map(Vec::len).sum();
            let mut merged = Vec::with_capacity(total);
            for mut b in buckets.drain(..) {
                merged.append(&mut b);
            }
            merged
        } else {
            filtered.into_iter().filter_map(extract_one).collect()
        };

        let arc = Arc::new(feats);
        if let Ok(mut guard) = self.matcher_cache.lock() {
            if let Some(pos) = guard.iter().position(|(k, _)| k == &key) {
                guard.remove(pos);
            } else if guard.len() >= MAX_CACHE_ENTRIES {
                guard.remove(0);
            }
            guard.push((key, Arc::clone(&arc)));
        }
        arc
    }

    /// Pre-warms icon glyph features asynchronously on a single bounded background worker so the
    /// very first Bloodweb scan never stalls decoding 150-350 PNG files, rapid character switches
    /// never spawn unbounded threads, and the latest selected character is ALWAYS warmed!
    pub fn prewarm_features(self: &Arc<Self>, role: String, character: String) {
        static PREWARM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
        static PREWARM_PENDING: Mutex<Option<(String, String)>> = Mutex::new(None);
        if let Ok(mut slot) = PREWARM_PENDING.lock() {
            *slot = Some((role, character));
        }
        if PREWARM_IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let cat = Arc::clone(self);
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            loop {
                let next = PREWARM_PENDING.lock().ok().and_then(|mut s| s.take());
                let Some((r, c)) = next else {
                    PREWARM_IN_FLIGHT.store(false, Ordering::Release);
                    // Re-check once after releasing flag to close the race between take() and store(false).
                    let has_more = PREWARM_PENDING.lock().ok().is_some_and(|s| s.is_some());
                    if has_more
                        && PREWARM_IN_FLIGHT
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                };
                let _ = cat.prepare_features(&r, &c);
            }
        });
    }
}

/// Attenuates high-saturation colored rarity tile gradients (Pink/Purple/Blue/Green/Brown)
/// before Otsu binarization while keeping neutral-white icon artwork intact (even under ReShade).
#[inline]
pub(super) fn suppress_rarity_chroma(luma: u8, sat: u8) -> u8 {
    if sat > 95 {
        ((luma as u32 * (255u32 - sat as u32)) / 255) as u8
    } else {
        luma
    }
}

/// Extracts Otsu-thresholded 32x32 bounding-box-normalized blurred glyph + 16x16 ZNCC shading
/// descriptor from a reference RGBA icon.
/// Accurately distinguishes true transparent-background `wiki_normalized` PNGs (0% saturated tile
/// background) from opaque colored-tile PNGs (`survivor_item_*`, `survivor_addon_*`, `*_offering_*`
/// which have 28–49% transparent outer margin around a saturated square/hexagon rarity tile!).
pub(super) fn extract_glyph_from_rgba(rgba: &image::RgbaImage) -> Option<([f32; 1024], f32, [f32; 256], bool)> {
    let w = rgba.width();
    let h = rgba.height();
    let n_px = (w * h) as usize;
    if n_px < 30 {
        return None;
    }

    let mut transparent_cnt = 0usize;
    let mut opaque_cnt = 0usize;
    let mut sat_opaque_cnt = 0usize;
    for p in rgba.pixels() {
        if p[3] <= 100 {
            transparent_cnt += 1;
        } else {
            opaque_cnt += 1;
            let mx = p[0].max(p[1]).max(p[2]);
            let mn = p[0].min(p[1]).min(p[2]);
            if mx > 25 && ((mx - mn) as u32 * 255) > (mx as u32 * 80) {
                sat_opaque_cnt += 1;
            }
        }
    }
    // All 947 wiki_normalized transparent artwork PNGs have 0.0% saturated pixels, whereas all 126
    // opaque rarity-tile PNGs have >= 22.9% saturated background pixels inside their alpha mask!
    let is_colored_tile = opaque_cnt > 0 && sat_opaque_cnt * 12 >= opaque_cnt;
    let has_transparent_bg = !is_colored_tile && transparent_cnt * 10 >= n_px;

    if has_transparent_bg {
        let mut gray = vec![0u8; n_px];
        let mask = vec![true; n_px];
        let mut fg_vals = Vec::with_capacity(n_px / 4);
        for y in 0..h {
            for x in 0..w {
                let p = rgba.get_pixel(x, y);
                let idx = (y * w + x) as usize;
                let luma = ((p[2] as u32 * 29 + p[1] as u32 * 150 + p[0] as u32 * 77) >> 8) as u8;
                let comp = ((luma as u32 * p[3] as u32) / 255) as u8;
                gray[idx] = comp;
                if p[3] > 16 {
                    fg_vals.push(comp);
                }
            }
        }
        // Balance foreground pixels with an equal count of 0-background pixels so ultra-thin
        // transparent PNGs (`Blond Hair`, `Knitting Needle`, `Rusted Needle`) always keep `p15 = 0`
        // and `p95 = foreground peak`, preventing Otsu from collapsing on large empty canvases!
        let mut vals = Vec::with_capacity(fg_vals.len() * 2);
        vals.resize(fg_vals.len(), 0u8);
        vals.extend_from_slice(&fg_vals);
        return build_glyph_32(&gray, &mask, w, h, &mut vals, false);
    }

    let mut gray_raw = vec![0u8; n_px];
    let mut gray_sup = vec![0u8; n_px];
    let mut mask = vec![false; n_px];
    let mut vals_raw = Vec::with_capacity(n_px);
    let mut vals_sup = Vec::with_capacity(n_px);
    for y in 0..h {
        for x in 0..w {
            let p = rgba.get_pixel(x, y);
            let idx = (y * w + x) as usize;
            let (rr, gg, bb) = (p[0], p[1], p[2]);
            let luma = ((bb as u32 * 29 + gg as u32 * 150 + rr as u32 * 77) >> 8) as u8;
            gray_raw[idx] = luma;
            if p[3] > 100 {
                let (_, ss, _) = bgr_to_hsv_cv(bb, gg, rr);
                let sup = suppress_rarity_chroma(luma, ss);
                gray_sup[idx] = sup;
                mask[idx] = true;
                vals_raw.push(luma);
                vals_sup.push(sup);
            }
        }
    }
    build_glyph_32(&gray_sup, &mask, w, h, &mut vals_sup, false)
        .or_else(|| build_glyph_32(&gray_raw, &mask, w, h, &mut vals_raw, false))
}

/// Extracts Otsu-thresholded 32x32 glyph + 16x16 ZNCC shading descriptor from a live Bloodweb node BGRA crop.
/// Suppresses colored rarity tile gradients on ALL rarities (Event, Pink, Purple, Blue, Green, Brown)
/// so thin/small icons (`Focus Lens`, `Braided Bauble`, `Brand New Part`, `Syringe`) never flood Otsu!
pub(super) fn extract_node_glyph(
    frame: &Frame,
    cx: i32,
    cy: i32,
    radius: i32,
    inner_frac: f32,
) -> Option<([f32; 1024], f32, [f32; 256], bool, String, bool)> {
    let r = radius.max(12);
    let patch = frame.crop(cx - r, cy - r, r * 2 + 1, r * 2 + 1);
    if !patch.is_valid() {
        return None;
    }
    let w = patch.width;
    let h = patch.height;
    let mid_x = w as f32 * 0.5;
    let mid_y = h as f32 * 0.5;
    let inner_r2 = (r as f32 * inner_frac).powi(2);

    let n_px = (w * h) as usize;
    let mut mask = vec![false; n_px];
    let mut gray_raw = vec![0u8; n_px];
    let mut gray_sup = vec![0u8; n_px];
    let mut sat_raw = vec![0u8; n_px];
    let mut orange_bright_cnt = 0u32;
    let mut orange_dim_cnt = 0u32;
    let mut v_sum = 0u64;
    let mut mask_cnt = 0u32;
    let mut hue_counts = [0u32; 6]; // pink, purple, blue, green, yellow, brown

    for y in 0..h {
        let dy = y as f32 - mid_y;
        let dy2 = dy * dy;
        for x in 0..w {
            let dx = x as f32 - mid_x;
            if dx * dx + dy2 <= inner_r2 {
                let idx = (y * w + x) as usize;
                mask[idx] = true;
                mask_cnt += 1;
                let (b, g, rr) = patch.pixel_bgr(x, y);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, rr);
                let luma = ((b as u32 * 29 + g as u32 * 150 + rr as u32 * 77) >> 8) as u8;
                gray_raw[idx] = luma;
                gray_sup[idx] = suppress_rarity_chroma(luma, ss);
                sat_raw[idx] = ss;
                v_sum += u64::from(vv);
                // Event gold-orange tiles: bright (vv >= 105, ss >= 155) when Available,
                // or vivid-dim (vv >= 72, ss >= 175) when dimmed/Locked (while dark brown tiles stay ss < 155 / vv < 95).
                if (12..=28).contains(&hh) && ss >= 155 && vv >= 105 {
                    orange_bright_cnt += 1;
                } else if (12..=28).contains(&hh) && ss >= 175 && vv >= 72 {
                    orange_dim_cnt += 1;
                }
                if ss > 48 && vv > 22 {
                    if hh > 155 || hh < 8 {
                        hue_counts[0] += 1; // pink
                    } else if hh > 125 {
                        hue_counts[1] += 1; // purple
                    } else if hh > 85 {
                        hue_counts[2] += 1; // blue
                    } else if hh > 38 {
                        hue_counts[3] += 1; // green
                    } else if hh > 20 {
                        hue_counts[4] += 1; // yellow
                    } else {
                        hue_counts[5] += 1; // brown
                    }
                }
            }
        }
    }

    let avg_v = if mask_cnt > 0 { (v_sum / u64::from(mask_cnt)) as u8 } else { 128 };
    let is_event = mask_cnt > 0
        && ((orange_bright_cnt as f32 / mask_cnt as f32) >= 0.24
            || (avg_v < 95 && ((orange_bright_cnt + orange_dim_cnt) as f32 / mask_cnt as f32) >= 0.28));

    let rarity_names = ["pink", "purple", "blue", "green", "yellow", "brown"];
    let min_hue_px = (mask_cnt / 85).max(15);
    let best_ri = hue_counts
        .iter()
        .enumerate()
        .max_by_key(|&(_, &c)| c)
        .filter(|&(_, &c)| c >= min_hue_px)
        .map(|(i, _)| rarity_names[i])
        .unwrap_or("unknown");
    let rarity = if is_event { "event" } else { best_ri }.to_string();

    let (vec, norm_sq, shade16, has_shade) = if is_event {
        let mut vals = Vec::with_capacity(mask_cnt as usize);
        let mut gray_ev = gray_raw.clone();
        for idx in 0..n_px {
            if !mask[idx] {
                continue;
            }
            if sat_raw[idx] > 100 {
                gray_ev[idx] = 0;
            }
            vals.push(gray_ev[idx]);
        }
        build_glyph_32(&gray_ev, &mask, w, h, &mut vals, true)?
    } else {
        let mut vals_sup = Vec::with_capacity(mask_cnt as usize);
        for idx in 0..n_px {
            if mask[idx] {
                vals_sup.push(gray_sup[idx]);
            }
        }
        if let Some(res) = build_glyph_32(&gray_sup, &mask, w, h, &mut vals_sup, true) {
            res
        } else {
            let mut vals_raw = Vec::with_capacity(mask_cnt as usize);
            for idx in 0..n_px {
                if mask[idx] {
                    vals_raw.push(gray_raw[idx]);
                }
            }
            build_glyph_32(&gray_raw, &mask, w, h, &mut vals_raw, true)?
        }
    };
    Some((vec, norm_sq, shade16, has_shade, rarity, is_event))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeBadge {
    None,
    PerkTier,
    AddOn,
}

pub(super) fn outlined_node_badge(frame: &Frame, x: i32, y: i32, base_r: i32) -> NodeBadge {
    let scale = base_r as f32 / 40.0;
    const W: u32 = 25;
    const H: u32 = 30;
    let mut mask = [0u8; (W * H) as usize];
    let mut luma_grid = [0u8; (W * H) as usize];
    let mut bright_cnt = 0u32;
    let mut dark_cnt = 0u32;
    for row in 0..H {
        let dy_n = row as f32 - 35.0;
        for col in 0..W {
            let dx_n = col as f32 + 6.0;
            let px = x + (dx_n * scale).round() as i32;
            let py = y + (dy_n * scale).round() as i32;
            if px < 0 || py < 0 || px >= frame.width as i32 || py >= frame.height as i32 {
                return NodeBadge::None;
            }
            let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
            let luma = ((b as u32 * 29 + g as u32 * 150 + r as u32 * 77) >> 8) as u8;
            let chroma = b.max(g).max(r) - b.min(g).min(r);
            let idx = (row * W + col) as usize;
            luma_grid[idx] = luma;
            if luma < 110 {
                dark_cnt += 1;
            }
            // Exclude vivid gold/crimson node ring pixels so Available/Purchased rings never bleed into white badges!
            if is_vivid_gold_ring_bgr(b, g, r) || is_red_ring_bgr(b, g, r) {
                continue;
            }
            if b.min(g).min(r) >= 175 || (luma >= 165 && chroma <= 68) {
                mask[idx] = 255;
                bright_cnt += 1;
            }
        }
    }
    // Reject washed-out bright lobby backgrounds (e.g. Lery's/Ormond walls or lifted ReShade)
    // that lack the dark badge backing.
    if bright_cnt > (W * H * 55) / 100 || dark_cnt < (W * H * 15) / 100 {
        return NodeBadge::None;
    }

    let border_dark_ratio = |c: &crate::vision::ConnectedComp| -> f32 {
        let bx0 = c.min_x.saturating_sub(2);
        let by0 = c.min_y.saturating_sub(2);
        let bx1 = (c.max_x + 2).min(W - 1);
        let by1 = (c.max_y + 2).min(H - 1);
        let mut tot = 0u32;
        let mut dk = 0u32;
        for yy in by0..=by1 {
            for xx in bx0..=bx1 {
                if xx >= c.min_x && xx <= c.max_x && yy >= c.min_y && yy <= c.max_y {
                    continue;
                }
                tot += 1;
                if luma_grid[(yy * W + xx) as usize] < 115 {
                    dk += 1;
                }
            }
        }
        if tot == 0 { 0.0 } else { dk as f32 / tot as f32 }
    };

    let is_plus_cross_shape = |c: &crate::vision::ConnectedComp| -> bool {
        let cw = c.width();
        let ch = c.height();
        if (cw as i32 - ch as i32).abs() > 5 {
            return false;
        }
        let bbox_area = (cw * ch).max(1) as f32;
        let fill = c.area as f32 / bbox_area;
        // A true '+' cross fills ~0.38..0.72 of its bounding box (solid circles/squares/slashes exceed 0.72).
        if !(0.34..=0.74).contains(&fill) {
            return false;
        }
        let mid_x = (c.min_x + c.max_x) / 2;
        let mid_y = (c.min_y + c.max_y) / 2;
        // Central 3x3 intersection of the '+' must be solidly lit
        let mut center_lit = 0u32;
        for yy in mid_y.saturating_sub(1)..=(mid_y + 1).min(H - 1) {
            for xx in mid_x.saturating_sub(1)..=(mid_x + 1).min(W - 1) {
                if mask[(yy * W + xx) as usize] != 0 {
                    center_lit += 1;
                }
            }
        }
        if center_lit < 6 {
            return false;
        }
        // Horizontal and vertical arms through the center must span >= 75% of the bounding box
        let mut h_span = 0u32;
        for xx in c.min_x..=c.max_x {
            let lit = (mid_y.saturating_sub(1)..=(mid_y + 1).min(c.max_y))
                .any(|yy| mask[(yy * W + xx) as usize] != 0);
            if lit {
                h_span += 1;
            }
        }
        let mut v_span = 0u32;
        for yy in c.min_y..=c.max_y {
            let lit = (mid_x.saturating_sub(1)..=(mid_x + 1).min(c.max_x))
                .any(|xx| mask[(yy * W + xx) as usize] != 0);
            if lit {
                v_span += 1;
            }
        }
        if h_span * 4 < cw * 3 || v_span * 4 < ch * 3 {
            return false;
        }
        // At least 3 of the 4 outer 2x2 corners of the bounding box must be dark (distinguishes '+' from blobs!)
        let corners = [
            (c.min_x, c.min_y),
            (c.max_x.saturating_sub(1), c.min_y),
            (c.min_x, c.max_y.saturating_sub(1)),
            (c.max_x.saturating_sub(1), c.max_y.saturating_sub(1)),
        ];
        let mut dark_corners = 0u32;
        for (cx0, cy0) in corners {
            let mut lit = 0u32;
            for yy in cy0..=(cy0 + 1).min(c.max_y) {
                for xx in cx0..=(cx0 + 1).min(c.max_x) {
                    if mask[(yy * W + xx) as usize] != 0 {
                        lit += 1;
                    }
                }
            }
            if lit <= 1 {
                dark_corners += 1;
            }
        }
        dark_corners >= 3
    };

    let components = connected_components(&mask, W, H);
    // Add-on '+' badge: compact square-ish '+' cross emblem in the outer top-right corner with
    // real dark backing and hollow outer corners (rejects solid offering/item artwork completely).
    if components.iter().any(|c| {
        let cx_n = (c.min_x + c.max_x) as f32 * 0.5 + 6.0;
        let cy_n = (c.min_y + c.max_y) as f32 * 0.5 - 35.0;
        cx_n * cx_n + cy_n * cy_n >= 18.0 * 18.0
            && c.width() >= 10
            && c.height() >= 10
            && c.width() <= 21
            && c.height() <= 22
            && (48..=260).contains(&c.area)
            && border_dark_ratio(c) >= 0.32
            && is_plus_cross_shape(c)
    }) {
        return NodeBadge::AddOn;
    }

    // Perk Tier ticks: Tier II / III have >= 2 aligned vertical ticks on a dark backing;
    // Tier I has 1 crisp vertical tick on a dark backing; 720p/low-scale Tier II/III can merge
    // into a 6..=11 px wide component with >= 2 vertical stroke columns.
    let ticks: Vec<&crate::vision::ConnectedComp> = components
        .iter()
        .filter(|c| (2..=5).contains(&c.width()) && (5..=11).contains(&c.height()) && c.area >= 10)
        .collect();
    if ticks.len() >= 2 {
        let has_aligned_pair = ticks.iter().enumerate().any(|(i, a)| {
            ticks.iter().skip(i + 1).any(|b| {
                let (left, right) = if a.min_x <= b.min_x { (a, b) } else { (b, a) };
                // Perk Tier II / III ticks sit side-by-side along the 45° top-right diamond edge.
                let dy = (left.min_y as i32 - right.min_y as i32).abs();
                let dx = right.min_x as i32 - left.max_x as i32;
                if dy > 10 || dx < -1 || dx > 14 {
                    return false;
                }
                let combined = crate::vision::ConnectedComp {
                    min_x: left.min_x.min(right.min_x),
                    max_x: left.max_x.max(right.max_x),
                    min_y: left.min_y.min(right.min_y),
                    max_y: left.max_y.max(right.max_y),
                    area: left.area + right.area,
                    cx: 0.0,
                    cy: 0.0,
                };
                border_dark_ratio(&combined) >= 0.22
            })
        });
        if has_aligned_pair {
            return NodeBadge::PerkTier;
        }
    }
    if ticks.len() == 1 {
        let t = ticks[0];
        if t.height() >= t.width() + 2
            && (6..=11).contains(&t.height())
            && (12..=48).contains(&t.area)
            && t.min_x >= 2
            && t.max_x <= W - 3
            && t.min_y >= 2
            && t.max_y <= H - 3
            && border_dark_ratio(t) >= 0.55
        {
            return NodeBadge::PerkTier;
        }
    }
    // Merged Tier II/III ticks at 720p or 70-85% UI scale
    let has_merged_ticks = components.iter().any(|c| {
        if !(6..=11).contains(&c.width())
            || !(5..=11).contains(&c.height())
            || !(24..=95).contains(&c.area)
            || border_dark_ratio(c) < 0.50
        {
            return false;
        }
        let mut col_counts = [0u32; 12];
        let cw = c.width() as usize;
        for xx in c.min_x..=c.max_x {
            let mut cnt = 0u32;
            for yy in c.min_y..=c.max_y {
                if mask[(yy * W + xx) as usize] != 0 {
                    cnt += 1;
                }
            }
            col_counts[(xx - c.min_x) as usize] = cnt;
        }
        let ch = c.height();
        let mut peaks = 0u32;
        for i in 0..cw {
            let cur = col_counts[i];
            if cur >= ch.saturating_sub(2).max(4) {
                let left_lower = i == 0 || col_counts[i - 1] < cur;
                let right_le = i + 1 == cw || col_counts[i + 1] <= cur;
                if left_lower && right_le {
                    peaks += 1;
                }
            }
        }
        peaks >= 2
    });
    if has_merged_ticks { NodeBadge::PerkTier } else { NodeBadge::None }
}

pub(super) fn build_glyph_32(
    gray: &[u8],
    mask: &[bool],
    w: u32,
    h: u32,
    vals: &mut [u8],
    remove_badge: bool,
) -> Option<([f32; 1024], f32, [f32; 256], bool)> {
    if vals.len() < 30 {
        return None;
    }
    // Single-pass 256-bin histogram computes exact p15, p95, and Otsu without sorting!
    let mut hist = [0u32; 256];
    for &v in vals.iter() {
        hist[v as usize] += 1;
    }
    let n = vals.len() as u32;
    let t15 = (n * 15) / 100;
    let t95 = (n * 95) / 100;
    let mut acc_h = 0u32;
    let mut p15 = 0u8;
    let mut p95 = 255u8;
    let mut got15 = false;
    for (v, &c) in hist.iter().enumerate() {
        acc_h += c;
        if !got15 && acc_h > t15 {
            p15 = v as u8;
            got15 = true;
        }
        if acc_h > t95 {
            p95 = v as u8;
            break;
        }
    }
    if p95.saturating_sub(p15) < 28 {
        return None;
    }

    // Otsu threshold
    let otsu = crate::cv_util::otsu_threshold(&hist, vals.len());
    let floor_k = if !remove_badge && p15 <= 5 { 0.44f32 } else { 0.52f32 };
    let thresh = otsu.max((p95 as f32 * floor_k) as u8);

    // Binary mask + connected-component filtering (removes noise flecks & top-right '+' add-on badge)
    let mut bin = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if mask[idx] && gray[idx] > thresh {
                bin[idx] = 255;
            }
        }
    }

    // Pixel-exact connected-component filtering (removes noise flecks & top-right '+' add-on badge
    // without punching rectangular bounding-box holes in overlapping glyph strokes!).
    let min_area = ((w * h) as f32 * 0.001).max(3.0) as u32;
    let max_badge_area = ((w * h) as f32 * 0.06) as u32;
    let mut visited = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let mut pixels: Vec<usize> = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            let start_idx = (sy * w + sx) as usize;
            if bin[start_idx] == 0 || visited[start_idx] {
                continue;
            }
            visited[start_idx] = true;
            stack.clear();
            pixels.clear();
            stack.push((sx, sy));
            let (mut c_min_x, mut c_max_x) = (sx, sx);
            let (mut c_min_y, mut c_max_y) = (sy, sy);
            let mut sum_x = 0u64;
            while let Some((px, py)) = stack.pop() {
                let idx = (py * w + px) as usize;
                pixels.push(idx);
                sum_x += px as u64;
                c_min_x = c_min_x.min(px);
                c_max_x = c_max_x.max(px);
                c_min_y = c_min_y.min(py);
                c_max_y = c_max_y.max(py);
                for ny in py.saturating_sub(1)..=(py + 1).min(h - 1) {
                    for nx in px.saturating_sub(1)..=(px + 1).min(w - 1) {
                        let nidx = (ny * w + nx) as usize;
                        if bin[nidx] != 0 && !visited[nidx] {
                            visited[nidx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            let area = pixels.len() as u32;
            let cw = (c_max_x - c_min_x + 1) as f32;
            let cx = sum_x as f32 / area.max(1) as f32;
            let is_badge = remove_badge
                && (c_min_x as f32) > w as f32 * 0.55
                && cx > w as f32 * 0.65
                && (c_max_y as f32) < h as f32 * 0.42
                && cw < w as f32 * 0.32
                && area < max_badge_area;
            if area < min_area || is_badge {
                for idx in &pixels {
                    bin[*idx] = 0;
                }
            }
        }
    }

    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    let mut cnt = 0u32;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if bin[idx] > 0 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                cnt += 1;
            }
        }
    }
    if cnt < 18 || max_x <= min_x || max_y <= min_y {
        return None;
    }

    let bw = (max_x - min_x + 1) as f32;
    let bh = (max_y - min_y + 1) as f32;
    let scale = 28.0 / bw.max(bh);
    let tw = (bw * scale).round().clamp(1.0, 28.0) as u32;
    let th = (bh * scale).round().clamp(1.0, 28.0) as u32;
    let ox = (32 - tw) / 2;
    let oy = (32 - th) / 2;

    let mut raw32 = [0.0f32; 1024];
    for y in 0..th {
        let sy = (min_y + ((y as f32 / th as f32) * bh) as u32).min(max_y);
        for x in 0..tw {
            let sx = (min_x + ((x as f32 / tw as f32) * bw) as u32).min(max_x);
            if bin[(sy * w + sx) as usize] > 0 {
                raw32[((oy + y) * 32 + (ox + x)) as usize] = 1.0;
            }
        }
    }

    // 3x3 Gaussian blur (sigma ~0.7) for translation tolerance
    let mut blurred = [0.0f32; 1024];
    let k = [0.075f32, 0.125, 0.075, 0.125, 0.20, 0.125, 0.075, 0.125, 0.075];
    let mut norm_sq = 0.0f32;
    for y in 0..32i32 {
        for x in 0..32i32 {
            let mut acc = 0.0f32;
            let mut ki = 0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nx = (x + dx).clamp(0, 31);
                    let ny = (y + dy).clamp(0, 31);
                    acc += raw32[(ny * 32 + nx) as usize] * k[ki];
                    ki += 1;
                }
            }
            blurred[(y * 32 + x) as usize] = acc;
            norm_sq += acc * acc;
        }
    }
    if norm_sq < 1.0 {
        return None;
    }

    // Extract 16x16 zero-mean unit-norm continuous shading descriptor from the exact same
    // aspect-preserving bounding box (captures internal linework & shading discarded by Otsu).
    let scale16 = 14.0 / bw.max(bh);
    let tw16 = (bw * scale16).round().clamp(1.0, 14.0) as u32;
    let th16 = (bh * scale16).round().clamp(1.0, 14.0) as u32;
    let ox16 = (16 - tw16) / 2;
    let oy16 = (16 - th16) / 2;
    let inv_peak = 1.0 / (p95.max(1) as f32);
    let mut shade16 = [0.0f32; 256];
    let mut sum16 = 0.0f32;
    for y in 0..th16 {
        let y0 = (min_y + ((y as f32 / th16 as f32) * bh) as u32).min(max_y);
        let y1 = (min_y + (((y + 1) as f32 / th16 as f32) * bh).ceil() as u32).clamp(y0 + 1, max_y + 1);
        for x in 0..tw16 {
            let x0 = (min_x + ((x as f32 / tw16 as f32) * bw) as u32).min(max_x);
            let x1 = (min_x + (((x + 1) as f32 / tw16 as f32) * bw).ceil() as u32).clamp(x0 + 1, max_x + 1);
            let mut acc = 0.0f32;
            let mut cnt_s = 0u32;
            for sy in y0..y1 {
                let row = (sy * w) as usize;
                for sx in x0..x1 {
                    let sidx = row + sx as usize;
                    // Gate by foreground mask so background/removed badge pixels stay 0.0 symmetrically
                    // across transparent wiki PNGs, opaque catalog tiles, and live Bloodweb crops!
                    if bin[sidx] > 0 {
                        acc += gray[sidx] as f32 * inv_peak;
                    }
                    cnt_s += 1;
                }
            }
            let val = if cnt_s > 0 { (acc / cnt_s as f32).min(1.0) } else { 0.0 };
            shade16[((oy16 + y) * 16 + (ox16 + x)) as usize] = val;
            sum16 += val;
        }
    }
    let mean16 = sum16 / 256.0;
    let mut var16 = 0.0f32;
    for v in &mut shade16 {
        *v -= mean16;
        var16 += *v * *v;
    }
    let has_shade = if var16 > 1e-4 {
        let inv_n = 1.0 / var16.sqrt();
        for v in &mut shade16 {
            *v *= inv_n;
        }
        true
    } else {
        false
    };

    Some((blurred, norm_sq, shade16, has_shade))
}

#[inline]
pub(super) fn dot_slice_8lane(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut acc = [0.0f32; 8];
    let chunks = n / 8;
    for c in 0..chunks {
        let k = c * 8;
        acc[0] += a[k] * b[k];
        acc[1] += a[k + 1] * b[k + 1];
        acc[2] += a[k + 2] * b[k + 2];
        acc[3] += a[k + 3] * b[k + 3];
        acc[4] += a[k + 4] * b[k + 4];
        acc[5] += a[k + 5] * b[k + 5];
        acc[6] += a[k + 6] * b[k + 6];
        acc[7] += a[k + 7] * b[k + 7];
    }
    let mut tail = 0.0f32;
    for k in (chunks * 8)..n {
        tail += a[k] * b[k];
    }
    ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7])) + tail
}

/// Dice overlap with ±1px shift tolerance, provably exact 64-FMA dilated-block Cauchy-Schwarz
/// pruning (0 false negatives across all 5 shifts), and 8-lane dot products.
pub(super) fn best_dice_score(
    a: &[f32; 1024],
    abn: &[f32; 64],
    na: f32,
    b: &[f32; 1024],
    b_dilated_bn: &[f32; 64],
    nb: f32,
    min_needed: f32,
) -> f32 {
    let denom = na + nb + 1e-6;
    // 1. Scalar Cauchy-Schwarz upper bound (~3ns, 0 false negatives)
    if min_needed > 0.0 && (2.0 * (na * nb).sqrt()) / denom <= min_needed {
        return 0.0;
    }
    let scale = 2.0 / denom;
    // 2. Provably exact 64-block Cauchy-Schwarz upper bound across ALL 5 shifts `(0,0),(±1,0),(0,±1)`:
    //    max_{shift} dot(a, b_shift) <= sum_k ||a_k||_2 * ||b_dilated_6x6_k||_2 (0 false negatives!).
    if min_needed > 0.0 {
        let upper_all_shifts = dot_slice_8lane(abn, b_dilated_bn) * scale;
        if upper_all_shifts + 1e-4 < min_needed {
            return 0.0;
        }
    }
    // (0, 0): full 1024-element contiguous dot product!
    let mut best = dot_slice_8lane(a, b) * scale;
    // (0, -1) and (0, +1): contiguous 992-element vertical shifts!
    let s_up = dot_slice_8lane(&a[32..1024], &b[0..992]) * scale;
    if s_up > best { best = s_up; }
    let s_dn = dot_slice_8lane(&a[0..992], &b[32..1024]) * scale;
    if s_dn > best { best = s_dn; }
    // (-1, 0) and (+1, 0): 31-wide row slices without inner bounds checks!
    let mut dot_l = 0.0f32;
    let mut dot_r = 0.0f32;
    for y in 0..32usize {
        let r = y * 32;
        dot_l += dot_slice_8lane(&a[r + 1..r + 32], &b[r..r + 31]);
        dot_r += dot_slice_8lane(&a[r..r + 31], &b[r + 1..r + 32]);
    }
    let s_l = dot_l * scale;
    if s_l > best { best = s_l; }
    let s_r = dot_r * scale;
    if s_r > best { best = s_r; }
    best
}

/// Shift-tolerant (±1px) Pearson ZNCC on 16x16 zero-mean unit-norm shading descriptors (~80ns).
pub(super) fn best_shade_zncc(a: &[f32; 256], b: &[f32; 256]) -> f32 {
    let mut best = dot_slice_8lane(a, b);
    let s_up = dot_slice_8lane(&a[16..256], &b[0..240]);
    if s_up > best { best = s_up; }
    let s_dn = dot_slice_8lane(&a[0..240], &b[16..256]);
    if s_dn > best { best = s_dn; }
    let mut dot_l = 0.0f32;
    let mut dot_r = 0.0f32;
    for y in 0..16usize {
        let r = y * 16;
        for x in 0..15usize {
            dot_l += a[r + x + 1] * b[r + x];
            dot_r += a[r + x] * b[r + x + 1];
        }
    }
    if dot_l > best { best = dot_l; }
    if dot_r > best { best = dot_r; }
    best.clamp(-1.0, 1.0)
}

