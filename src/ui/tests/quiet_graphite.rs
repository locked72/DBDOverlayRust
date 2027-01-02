use super::super::*;
use crate::ds_tracker::{DsSlotDisplay, SurvivorHudStatus};
use crate::memes::{
    draw_chase_timer_digits_ex, render_chase_timer_backdrop_ex, render_chase_timer_overlay,
    ChaseBreakdown, ChaseResult, ChaseTimerState,
};
use crate::swf::{SwfConnState, SwfMemberView, SwfMode, SwfStatusSnapshot};
use std::collections::HashMap as StdHashMap;
use tiny_skia::Pixmap;

pub(super) fn make_test_app(cfg: Config, tab: Tab) -> DbdSuiteApp {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let portrait = crate::small_overlays::resolve_portrait_path(&root, &cfg)
        .and_then(|p| image::open(p).ok())
        .map(|im| StreakPortrait::new(im.into_rgba8()));
    let mut shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), portrait);
    shared.dbd_running = true;
    shared.using_dxgi = true;
    if let Some(entry) = shared
        .map_catalog
        .match_tab_map(&["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "Hens333", &[])
        .cloned()
    {
        let title = entry.overlay_title_for(shared.cfg.ui_lang);
        shared.cfg.map_last_key.clone_from(&entry.file_path);
        shared.loaded_map = Some(LoadedMapImage {
            file_path: entry.file_path,
            md5: entry.md5,
            creator: entry.creator,
            title,
            picture: crate::map_overlay::decode_map(include_bytes!(
                "../../../tests/fixtures/map-ocr/hens-midwich.webp"
            ))
            .unwrap(),
        });
    }
    DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root,
        tab,
        shared: Arc::new(RwLock::new(shared)),
        bw_search: String::new(),
        bw_killer_search: String::new(),
        bw_cat_filter: "all".into(),
        bw_drag_idx: None,
        map_search: String::new(),
        streak_char_search: String::new(),
        icon_textures: HashMap::new(),
        icon_decodes_this_frame: 0,
        map_preview_tex: None,
        editing_hotkey: None,
        hotkey_buf: String::new(),
        hotkey_just_opened: false,
        last_save: Instant::now(),
        dirty_cfg: false,
        save_err_retries: 0,
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    }
}

/// Pixel-exact headless software rasterizer for `egui::FullOutput` triangles + textures,
/// producing true 1:1 desktop UI screenshots for visual verification without touching live `%APPDATA%`.
pub(super) struct EguiSoftwareRaster {
    textures: StdHashMap<egui::TextureId, (usize, usize, Vec<[u8; 4]>)>,
}

impl EguiSoftwareRaster {
    pub(super) fn new() -> Self {
        Self {
            textures: StdHashMap::new(),
        }
    }

    pub(super) fn apply_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, img_delta) in &delta.set {
            let (dw, dh, src_pixels): (usize, usize, Vec<[u8; 4]>) = match &img_delta.image {
                egui::ImageData::Color(c) => (
                    c.size[0],
                    c.size[1],
                    c.pixels
                        .iter()
                        .map(|p| [p.r(), p.g(), p.b(), p.a()])
                        .collect(),
                ),
                egui::ImageData::Font(f) => (
                    f.size[0],
                    f.size[1],
                    f.srgba_pixels(None)
                        .map(|p| [p.r(), p.g(), p.b(), p.a()])
                        .collect(),
                ),
            };
            if let Some([ox, oy]) = img_delta.pos {
                if let Some((tw, th, dst)) = self.textures.get_mut(id) {
                    for y in 0..dh {
                        let ty = oy + y;
                        if ty >= *th {
                            continue;
                        }
                        for x in 0..dw {
                            let tx = ox + x;
                            if tx < *tw {
                                dst[ty * *tw + tx] = src_pixels[y * dw + x];
                            }
                        }
                    }
                }
            } else {
                self.textures.insert(*id, (dw, dh, src_pixels));
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn sample(&self, id: egui::TextureId, u: f32, v: f32) -> [u8; 4] {
        let Some((w, h, px)) = self.textures.get(&id) else {
            return [255, 255, 255, 255];
        };
        if *w == 0 || *h == 0 {
            return [255, 255, 255, 255];
        }
        let fx = (u.clamp(0.0, 1.0) * (*w as f32) - 0.5).clamp(0.0, (*w - 1) as f32);
        let fy = (v.clamp(0.0, 1.0) * (*h as f32) - 0.5).clamp(0.0, (*h - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(*w - 1);
        let y1 = (y0 + 1).min(*h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let c00 = px[y0 * *w + x0];
        let c10 = px[y0 * *w + x1];
        let c01 = px[y1 * *w + x0];
        let c11 = px[y1 * *w + x1];
        let mut out = [0u8; 4];
        for ch in 0..4 {
            let top = c00[ch] as f32 + (c10[ch] as f32 - c00[ch] as f32) * tx;
            let bot = c01[ch] as f32 + (c11[ch] as f32 - c01[ch] as f32) * tx;
            out[ch] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
        }
        out
    }

    pub(super) fn render_primitives(
        &self,
        width: u32,
        height: u32,
        clear_rgb: [u8; 3],
        primitives: &[egui::ClippedPrimitive],
    ) -> image::RgbaImage {
        let mut img = image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([clear_rgb[0], clear_rgb[1], clear_rgb[2], 255]),
        );
        let w = width as i32;
        let h = height as i32;
        let buf = img.as_mut();

        for cp in primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &cp.primitive else {
                continue;
            };
            let clip_x0 = (cp.clip_rect.min.x.floor() as i32).clamp(0, w);
            let clip_y0 = (cp.clip_rect.min.y.floor() as i32).clamp(0, h);
            let clip_x1 = (cp.clip_rect.max.x.ceil() as i32).clamp(0, w);
            let clip_y1 = (cp.clip_rect.max.y.ceil() as i32).clamp(0, h);
            if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
                continue;
            }
            for tri in mesh.indices.chunks_exact(3) {
                let v0 = mesh.vertices[tri[0] as usize];
                let v1 = mesh.vertices[tri[1] as usize];
                let v2 = mesh.vertices[tri[2] as usize];
                let min_x = (v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor() as i32).max(clip_x0);
                let max_x = (v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil() as i32).min(clip_x1 - 1);
                let min_y = (v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor() as i32).max(clip_y0);
                let max_y = (v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil() as i32).min(clip_y1 - 1);
                if min_x > max_x || min_y > max_y {
                    continue;
                }
                let area = (v1.pos.x - v0.pos.x) * (v2.pos.y - v0.pos.y)
                    - (v2.pos.x - v0.pos.x) * (v1.pos.y - v0.pos.y);
                if area.abs() < 1e-5 {
                    continue;
                }
                let inv_area = 1.0 / area;
                for py in min_y..=max_y {
                    let y = py as f32 + 0.5;
                    for px in min_x..=max_x {
                        let x = px as f32 + 0.5;
                        let w0 = ((v1.pos.x - x) * (v2.pos.y - y) - (v2.pos.x - x) * (v1.pos.y - y)) * inv_area;
                        let w1 = ((v2.pos.x - x) * (v0.pos.y - y) - (v0.pos.x - x) * (v2.pos.y - y)) * inv_area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                            continue;
                        }
                        let u = w0 * v0.uv.x + w1 * v1.uv.x + w2 * v2.uv.x;
                        let v = w0 * v0.uv.y + w1 * v1.uv.y + w2 * v2.uv.y;
                        let tex = self.sample(mesh.texture_id, u, v);
                        let vr = (w0 * v0.color.r() as f32 + w1 * v1.color.r() as f32 + w2 * v2.color.r() as f32).clamp(0.0, 255.0);
                        let vg = (w0 * v0.color.g() as f32 + w1 * v1.color.g() as f32 + w2 * v2.color.g() as f32).clamp(0.0, 255.0);
                        let vb = (w0 * v0.color.b() as f32 + w1 * v1.color.b() as f32 + w2 * v2.color.b() as f32).clamp(0.0, 255.0);
                        let va = (w0 * v0.color.a() as f32 + w1 * v1.color.a() as f32 + w2 * v2.color.a() as f32).clamp(0.0, 255.0);
                        // Premultiplied src = tex * vertex_color / 255
                        let sr = (tex[0] as f32 * vr) / 255.0;
                        let sg = (tex[1] as f32 * vg) / 255.0;
                        let sb = (tex[2] as f32 * vb) / 255.0;
                        let sa = (tex[3] as f32 * va) / 255.0;
                        if sa <= 0.1 {
                            continue;
                        }
                        let inv_sa = 1.0 - sa / 255.0;
                        let idx = ((py * w + px) * 4) as usize;
                        buf[idx] = (sr + buf[idx] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
                        buf[idx + 1] = (sg + buf[idx + 1] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
                        buf[idx + 2] = (sb + buf[idx + 2] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
                        buf[idx + 3] = 255;
                    }
                }
            }
        }
        img
    }
}

pub(super) fn composite_pixmap_over_rgba(dst: &mut image::RgbaImage, src: &Pixmap, ox: i32, oy: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let sdata = src.data();
    let ddata = dst.as_mut();
    for sy in 0..sh {
        let dy = oy + sy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for sx in 0..sw {
            let dx = ox + sx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let si = ((sy * sw + sx) * 4) as usize;
            let sa = sdata[si + 3] as u32;
            if sa == 0 {
                continue;
            }
            let di = ((dy * dw + dx) * 4) as usize;
            let inv = 255 - sa;
            ddata[di] = (sdata[si] as u32 + (ddata[di] as u32 * inv + 127) / 255).min(255) as u8;
            ddata[di + 1] = (sdata[si + 1] as u32 + (ddata[di + 1] as u32 * inv + 127) / 255).min(255) as u8;
            ddata[di + 2] = (sdata[si + 2] as u32 + (ddata[di + 2] as u32 * inv + 127) / 255).min(255) as u8;
            ddata[di + 3] = 255;
        }
    }
}

pub(super) fn make_midwich_scene(w: u32, h: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let fx = x as f32 / w as f32;
        let fy = y as f32 / h as f32;
        let base_r = 16.0 + 7.0 * (1.0 - (fy - 0.48).abs() * 2.0).max(0.0);
        let base_g = 19.0 + 8.0 * (1.0 - (fy - 0.48).abs() * 2.0).max(0.0);
        let base_b = 20.0 + 8.0 * (1.0 - (fy - 0.48).abs() * 2.0).max(0.0);
        let d_warm = ((fx - 0.24).powi(2) + (fy - 0.74).powi(2)).sqrt();
        let warm = (1.0 - d_warm / 0.42).clamp(0.0, 1.0).powi(2);
        let d_cool = ((fx - 0.68).powi(2) + (fy - 0.36).powi(2)).sqrt();
        let cool = (1.0 - d_cool / 0.38).clamp(0.0, 1.0).powi(2);
        let r = (base_r + warm * 28.0 + cool * 12.0).clamp(0.0, 255.0) as u8;
        let g = (base_g + warm * 14.0 + cool * 18.0).clamp(0.0, 255.0) as u8;
        let b = (base_b + warm * 7.0 + cool * 15.0).clamp(0.0, 255.0) as u8;
        *px = image::Rgba([r, g, b, 255]);
    }
    img
}

fn make_ormond_snow_scene(w: u32, h: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let fx = x as f32 / w as f32;
        let fy = y as f32 / h as f32;
        // Bright snowy Ormond sky & drifts reaching pure #FFFFFF!
        let snow_band = (1.0 - (fy - 0.36).abs() * 1.6).clamp(0.0, 1.0);
        let drift = (1.0 - ((fx - 0.55).powi(2) + (fy - 0.24).powi(2)).sqrt() / 0.55).clamp(0.0, 1.0);
        let boost = (snow_band * 24.0 + drift * 34.0).min(42.0);
        let r = (224.0 + boost).clamp(0.0, 255.0) as u8;
        let g = (232.0 + boost).clamp(0.0, 255.0) as u8;
        let b = (242.0 + boost).clamp(0.0, 255.0) as u8;
        *px = image::Rgba([r, g, b, 255]);
    }
    img
}

#[test]
fn quiet_graphite_all_desktop_pages_and_tutorial_render_cleanly_at_860_and_1200_ru_en() {
    let ctx = egui::Context::default();
    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        streak_theme: 3, // User had Solo Q saved before switching -> must stay hidden & untouched!
        streak_current: 42,
        streak_best: 57,
        streak_world_record: 1947,
        session_wins: 11,
        session_losses: 1,
        pablo_hex_tracker: true,
        ..Config::default()
    };
    cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
    cfg.ui_theme = UiTheme::QuietGraphite;
    cfg.streak_theme = 3;
    cfg.streak_current = 42;
    cfg.streak_best = 57;
    cfg.streak_world_record = 1947;
    cfg.session_wins = 11;
    cfg.session_losses = 1;

    let mut app = make_test_app(cfg, Tab::Settings);
    let mut frame = eframe::Frame::_new_kittest();
    let mut raster = EguiSoftwareRaster::new();
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/quiet-graphite");
    let _ = std::fs::create_dir_all(&qa_dir);

    let mut sim_time = 0.0_f64;
    let mut render_with_events = |app: &mut DbdSuiteApp,
                                  raster: &mut EguiSoftwareRaster,
                                  size: egui::Vec2,
                                  events: Vec<egui::Event>,
                                  save_name: Option<&str>|
     -> egui::FullOutput {
        let mut out = egui::FullOutput::default();
        let steps = if !events.is_empty() {
            1
        } else if save_name.is_some() {
            10
        } else {
            2
        };
        let mut pending_events = events;
        for _ in 0..steps {
            sim_time += 0.04;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(sim_time),
                events: std::mem::take(&mut pending_events),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.0);
            out = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
            raster.apply_textures(&out.textures_delta);
        }
        if let Some(name) = save_name {
            let prims = ctx.tessellate(out.shapes.clone(), 1.0);
            let img = raster.render_primitives(size.x as u32, size.y as u32, [22, 23, 25], &prims);
            img.save(qa_dir.join(name)).expect("save desktop preview PNG");
        }
        out
    };

    // 1. Check all 9 pages in RU and EN at 860x580 and 1200x760
    for lang in [UiLang::Ru, UiLang::En] {
        app.shared.write_or_recover().cfg.ui_lang = lang;
        for (size, sz_tag) in [(egui::vec2(860.0, 580.0), "860"), (egui::vec2(1200.0, 760.0), "1200")] {
            let tabs = [
                (Tab::Bloodweb, "Auto Bloodweb"),
                (Tab::Pablo, lang.t("Живой вид в игре", "Live HUD Preview")),
                (Tab::Map, lang.t("Карта и коллауты", "Map & Callouts")),
                (Tab::Ds, lang.t("Живой вид в игре", "Live HUD Preview")),
                (Tab::TeammatePerks, lang.t("Перки тиммейтов", "Teammate Perks")),
                (Tab::Swf, lang.t("SWF Пати", "SWF Party")),
                (Tab::Timer1v1, lang.t("Живой вид в игре", "Live HUD Preview")),
                (Tab::StreakCrosshair, lang.t("Живой вид в игре", "Live HUD Preview")),
                (Tab::Settings, lang.t("Тихий Графит (Beta)", "Quiet Graphite (Beta)")),
            ];
            for (tab, expected) in tabs {
                app.tab = tab;
                let save_name = match (lang, sz_tag, tab) {
                    (UiLang::Ru, "860", Tab::Pablo) => Some("desktop_860_ru_pablo.png"),
                    (UiLang::Ru, "1200", Tab::Pablo) => Some("desktop_1200_ru_pablo.png"),
                    (UiLang::Ru, "1200", Tab::Map) => Some("desktop_1200_ru_map.png"),
                    (UiLang::Ru, "1200", Tab::TeammatePerks) => Some("desktop_1200_ru_perks.png"),
                    (UiLang::Ru, "1200", Tab::Swf) => Some("desktop_1200_ru_swf.png"),
                    (UiLang::Ru, "1200", Tab::Timer1v1) => Some("desktop_1200_ru_1v1.png"),
                    (UiLang::Ru, "1200", Tab::Ds) => Some("desktop_1200_ru_ds.png"),
                    (UiLang::Ru, "1200", Tab::StreakCrosshair) => Some("desktop_1200_ru_streak.png"),
                    (UiLang::Ru, "1200", Tab::Bloodweb) => Some("desktop_1200_ru_bloodweb.png"),
                    (UiLang::En, "860", Tab::Settings) => Some("desktop_860_en_settings.png"),
                    (UiLang::En, "1200", Tab::Settings) => Some("desktop_1200_en_settings.png"),
                    _ => None,
                };
                let out = render_with_events(&mut app, &mut raster, size, vec![], save_name);
                assert_eq!(current_theme(&ctx), UiTheme::QuietGraphite);
                let labels: Vec<&str> = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    labels.iter().any(|l| l.contains(expected)),
                    "Missing {expected:?} on {tab:?} ({lang:?} {sz_tag}): {labels:?}"
                );
                if tab == Tab::StreakCrosshair {
                    assert!(
                        !labels.contains(&"Solo Q"),
                        "Solo Q cyberpunk skin must NOT be exposed under Quiet Graphite!"
                    );
                    if sz_tag == "1200" {
                        assert!(
                            labels.iter().any(|l| l.contains(lang.t("Портрет и метрики", "Portrait & Metrics"))),
                            "Quiet Graphite Winstreak must expose Portrait & Metrics / Compact (1 Line) at 1200x760"
                        );
                    }
                    assert_eq!(
                        app.shared.read_or_recover().cfg.streak_theme,
                        3,
                        "Saved streak_theme=3 must stay preserved untouched when viewing Quiet Graphite"
                    );
                }
                if tab == Tab::Pablo {
                    assert!(labels.iter().any(|l| l.contains(lang.t("Приглушать", "Dim & hide"))));
                }
            }
        }
    }

    // 2. Verify clean single-column Tutorial Offer under Quiet Graphite (no 3-card AI grid!)
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_lang = UiLang::Ru;
        s.cfg.tutorial_prompt_seen = false;
        let (tut, _) = TutorialState::for_startup(&mut s.cfg, false);
        app.tutorial = tut;
    }
    app.tab = Tab::Pablo;
    let tut_out = render_with_events(&mut app, &mut raster, egui::vec2(1060.0, 710.0), vec![], Some("desktop_1060_ru_tutorial.png"));
    let find_text_rect = |needle: &str| {
        tut_out
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing tutorial offer text {needle:?}"))
    };
    let r_prof = find_text_rect("Профили");
    let r_edit = find_text_rect("Редактор HUD");
    let r_mods = find_text_rect("Модули");
    assert!(
        (r_prof.left() - r_edit.left()).abs() < 4.0 && (r_edit.left() - r_mods.left()).abs() < 4.0,
        "Tutorial Offer highlights must stack in a single column under Quiet Graphite: prof={r_prof:?}, edit={r_edit:?}, mods={r_mods:?}"
    );
    assert!(
        r_prof.bottom() < r_edit.top() && r_edit.bottom() < r_mods.top(),
        "Tutorial Offer single-column items must stack vertically without overlap"
    );

    // 3. Close tutorial, click "Ormond (снег)" toggle inside Pablo Live HUD Preview, and capture!
    app.tutorial = TutorialState::inactive();
    app.tab = Tab::Pablo;
    let pablo_out = render_with_events(&mut app, &mut raster, egui::vec2(1200.0, 760.0), vec![], None);
    let ormond_pt = pablo_out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Ormond (снег)" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("Ormond (snow) backdrop toggle visible on Pablo tab");
    for pressed in [true, false] {
        let _ = render_with_events(
            &mut app,
            &mut raster,
            egui::vec2(1200.0, 760.0),
            vec![
                egui::Event::PointerMoved(ormond_pt),
                egui::Event::PointerButton {
                    pos: ormond_pt,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            None,
        );
    }
    let _ = render_with_events(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 760.0),
        vec![],
        Some("desktop_1200_ru_pablo_ormond.png"),
    );

    // 4. Regression test: Live DS mini-preview MUST render non-blank when ONLY Slot 3 or Slot 4
    // is triggered (or Demo 4 Slots is active) in BOTH Diamond (style 0) and Capsule (style 1) modes!
    app.tab = Tab::Ds;
    for ds_style in [0, 1] {
        for slot_case in [2usize, 3usize, 99usize] {
            {
                let mut s = app.shared.write_or_recover();
                s.cfg.ds_style = ds_style;
                s.ds.clear();
                if slot_case == 99 {
                    s.ds.toggle_demo(60);
                } else {
                    s.ds.trigger_manual_preview(slot_case);
                }
            }
            // Verify via the actual tessellated textured mesh dimensions on the DS preview stage:
            // an empty 16x16 fallback would only produce a 16x16 texture in `raster.textures`!
            let preview_out = render_with_events(&mut app, &mut raster, egui::vec2(1200.0, 760.0), vec![], None);
            let max_user_tex_area = preview_out
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::Managed(0) => {
                        raster.textures.get(&m.texture_id).map(|(w, h, px)| {
                            let opaque = px.iter().filter(|p| p[3] > 20).count();
                            (*w, *h, opaque)
                        })
                    }
                    _ => None,
                })
                .filter(|&(w, h, _)| !(w == 256 && h == 64)) // exclude scene backdrop texture
                .map(|(w, h, opaque)| (w * h, opaque))
                .max_by_key(|&(area, _)| area)
                .unwrap_or((0, 0));
            assert!(
                max_user_tex_area.0 > 16 * 16 && max_user_tex_area.1 > 120,
                "DS live preview went blank for ds_style={ds_style} slot_case={slot_case}: got area/opaque={max_user_tex_area:?}"
            );
        }
    }
    app.shared.write_or_recover().ds.clear();

    // 5. Regression test: Pablo live preview updates visibly when toggling `pablo_dim_idle` on a finished chase!
    app.tab = Tab::Pablo;
    {
        let mut s = app.shared.write_or_recover();
        let r = ChaseResult {
            total_sec: 24.82,
            breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 11.2, after_sec: 13.62 }),
        };
        let _ = s.chase_timer.on_chase_started_at(Instant::now());
        let _ = s.chase_timer.on_chase_ended_after(r);
        s.cfg.pablo_dim_idle = true;
    }
    let dim_out = render_with_events(&mut app, &mut raster, egui::vec2(1200.0, 760.0), vec![], None);
    let sample_pablo_alpha = |out: &egui::FullOutput, raster: &EguiSoftwareRaster| -> u64 {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::Managed(0) => {
                    raster.textures.get(&m.texture_id).and_then(|(w, h, px)| {
                        (*w == 428 && (*h == 64 || *h == 88))
                            .then(|| px.iter().map(|p| u64::from(p[3])).sum::<u64>())
                    })
                }
                _ => None,
            })
            .next()
            .expect("Pablo live preview texture present")
    };
    let alpha_dimmed = sample_pablo_alpha(&dim_out, &raster);
    app.shared.write_or_recover().cfg.pablo_dim_idle = false;
    let bright_out = render_with_events(&mut app, &mut raster, egui::vec2(1200.0, 760.0), vec![], None);
    let alpha_bright = sample_pablo_alpha(&bright_out, &raster);
    assert!(
        alpha_dimmed < alpha_bright * 80 / 100,
        "Toggling pablo_dim_idle must visibly dim Pablo live preview ({alpha_dimmed} vs {alpha_bright})"
    );
    app.shared.write_or_recover().cfg.pablo_dim_idle = true;

    // 6. Visual verification of Command Palette (Ctrl+K) and HUD Editor (Layout Studio) banner in Quiet Graphite
    app.tab = Tab::Settings;
    app.topbar_tools.open_search();
    app.topbar_tools.search_query = "Тихий".into();
    let _ = render_with_events(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 760.0),
        vec![],
        Some("desktop_1200_ru_search.png"),
    );
    app.topbar_tools.close_popovers();
    app.shared.write_or_recover().layout_studio_mode = true;
    app.tab = Tab::Map;
    let _ = render_with_events(
        &mut app,
        &mut raster,
        egui::vec2(1200.0, 760.0),
        vec![],
        Some("desktop_1200_ru_hud_editor.png"),
    );
    app.shared.write_or_recover().layout_studio_mode = false;
}

#[test]
fn quiet_graphite_all_eight_hud_overlays_behavior_edge_cases_and_midwich_ormond_renders() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let qa_dir = root.join("target/qa/quiet-graphite");
    let _ = std::fs::create_dir_all(&qa_dir);

    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ui_lang: UiLang::Ru,
        pablo_dim_idle: true,
        streak_theme: 3, // Saved Solo Q must render clean Quiet Graphite without mutating cfg.streak_theme!
        streak_compact: false,
        streak_title: "4K STREAK".into(),
        streak_character: "The Blight (Мор)".into(),
        streak_current: 42,
        streak_best: 57,
        streak_world_record: 0,
        session_wins: 11,
        session_losses: 1,
        player1: "P1".into(),
        player2: "P2".into(),
        timer_show_ms: true,
        use_square_font: false,
        ..Config::default()
    };
    cfg.chase_timer.enabled = true;

    // ── 1. Pablo idle hide / dim / HUD Editor visibility & split-render pixel identity ──
    {
        let mut s = SharedRuntime::new(cfg.clone(), &root, MapCatalog::load(&root), None);
        let mut caches = OverlayRenderCaches::default();
        let game = Some(WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1280, height: 720 });

        // Idle & empty with pablo_dim_idle=true -> hidden!
        let upd_idle = super::super::overlays::pablo_overlay_update(&s, &mut caches, game);
        assert!(!upd_idle.visible, "Pablo must hide when completely idle with pablo_dim_idle=true");
        assert_eq!(s.cfg.chase_timer.opacity, 96, "OverlayPos.opacity must never be lowered");

        // HUD Editor (layout_studio_mode) -> ALWAYS visible even when idle!
        s.layout_studio_mode = true;
        let upd_studio = super::super::overlays::pablo_overlay_update(&s, &mut caches, game);
        assert!(upd_studio.visible && upd_studio.pixmap.is_some(), "Pablo must be visible in HUD Editor");
        s.layout_studio_mode = false;

        // Move HUD (edit_mode) -> ALWAYS visible!
        s.cfg.edit_mode = true;
        let upd_edit = super::super::overlays::pablo_overlay_update(&s, &mut caches, game);
        assert!(upd_edit.visible && upd_edit.pixmap.is_some(), "Pablo must be visible in Move HUD");
        s.cfg.edit_mode = false;

        // pablo_dim_idle=false -> ALWAYS visible even when empty!
        s.cfg.pablo_dim_idle = false;
        let upd_always = super::super::overlays::pablo_overlay_update(&s, &mut caches, game);
        assert!(upd_always.visible && upd_always.pixmap.is_some(), "Pablo must stay visible when dim_idle=false");
        s.cfg.pablo_dim_idle = true;

        // Finished chase -> visible & dimmed (lower peak alpha than active chase), plus split identity!
        let r1 = ChaseResult {
            total_sec: 24.82,
            breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 11.2, after_sec: 13.62 }),
        };
        assert!(s.chase_timer.on_chase_started_at(Instant::now()));
        assert!(s.chase_timer.on_chase_ended_after(r1));
        s.chase_timer.history.push(ChaseResult { total_sec: 41.0, breakdown: None });
        s.chase_timer.history.push(ChaseResult { total_sec: 18.0, breakdown: None });

        let full_dim = render_chase_timer_overlay(&s.cfg, &s.chase_timer);
        let mut split_dim = render_chase_timer_backdrop_ex(&s.cfg, &s.chase_timer, false);
        let t_str = OneVOneLogic::format_time(s.chase_timer.current_sec(), s.cfg.timer_show_ms);
        draw_chase_timer_digits_ex(&mut split_dim, &s.cfg, false, true, &t_str, false);
        assert_eq!(full_dim.data(), split_dim.data(), "Quiet Graphite Pablo split backdrop+digits must be pixel-identical");

        let mut active_full = render_chase_timer_backdrop_ex(&s.cfg, &s.chase_timer, true);
        draw_chase_timer_digits_ex(&mut active_full, &s.cfg, true, true, &t_str, true);
        let avg_alpha = |pm: &Pixmap| -> f64 {
            let sum: u64 = pm.data().chunks_exact(4).map(|p| p[3] as u64).sum();
            sum as f64 / (pm.width() as f64 * pm.height() as f64)
        };
        assert!(
            avg_alpha(&full_dim) < avg_alpha(&active_full) * 0.75,
            "Dimmed idle Pablo must be visibly softer than active Pablo ({:.1} vs {:.1})",
            avg_alpha(&full_dim),
            avg_alpha(&active_full)
        );
    }

    // ── 2. 1v1 Timer (Standard frameless + Digital Banner ultra-compact single-line) ──
    let sample_1v1 = OneVOneLogic::sample_preview(72.45, [1, 0]);
    let mut cfg_1v1_std = cfg.clone();
    cfg_1v1_std.timer_style = 0;
    let pm_1v1_std = render_timer_overlay(&cfg_1v1_std, &sample_1v1);
    let mut cfg_1v1_compact = cfg.clone();
    cfg_1v1_compact.timer_style = 1;
    let pm_1v1_compact = render_timer_overlay(&cfg_1v1_compact, &sample_1v1);
    assert!(
        pm_1v1_std.height() >= 70 && pm_1v1_std.height() <= 82,
        "Quiet 1v1 standard must be comfortably readable and frameless (got {}px)",
        pm_1v1_std.height()
    );
    assert!(
        pm_1v1_compact.height() >= 52 && pm_1v1_compact.height() < pm_1v1_std.height(),
        "Digital Banner must stay readable and more compact than standard (got {}px vs {}px)",
        pm_1v1_compact.height(),
        pm_1v1_std.height()
    );
    assert!(pm_1v1_compact.width() < pm_1v1_std.width());
    // Edge case: extremely long player names must not panic or overflow pixmap
    let mut cfg_long_names = cfg_1v1_std.clone();
    cfg_long_names.player1 = "SuperLongCompetitiveSurvivorNickname12345".into();
    cfg_long_names.player2 = "AnotherVeryLongKillerPlayerName67890".into();
    let pm_long = render_timer_overlay(&cfg_long_names, &sample_1v1);
    assert_eq!(pm_long.width(), pm_1v1_std.width());

    // ── 3. Decisive Strike (calm Tier-3 purple, warm <=10s highlight, NO neon magenta!) ──
    let mut ds_slots = [DsSlotDisplay::default(); 4];
    ds_slots[0] = DsSlotDisplay {
        active: true,
        remaining_sec: 48.0,
        progress_fraction: 0.20,
        last_status: SurvivorHudStatus::Other,
        ..DsSlotDisplay::default()
    };
    ds_slots[1] = DsSlotDisplay {
        active: true,
        remaining_sec: 8.0,
        progress_fraction: 0.87,
        last_status: SurvivorHudStatus::Other,
        ..DsSlotDisplay::default()
    };
    let vp_1280 = crate::capture::GameViewport::unstretched(WindowRect {
        hwnd: 0,
        pid: 0,
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
    });
    let mut cfg_ds_d = cfg.clone();
    cfg_ds_d.ds_style = 0;
    let (pm_ds_d, ds_dx, ds_dy) = crate::ds_tracker::render_ds_overlay_vp(&cfg_ds_d, &ds_slots, Some(vp_1280), 100, false, false).unwrap();
    // Verify ZERO loud neon magenta pixels (#F654FF / r>220, g<100, b>210)
    let neon_magenta_px = pm_ds_d.data().chunks_exact(4).filter(|p| p[3] > 180 && p[0] > 220 && p[1] < 100 && p[2] > 210).count();
    assert_eq!(neon_magenta_px, 0, "Quiet Graphite DS must have zero loud neon magenta pixels");
    let mut cfg_ds_c = cfg.clone();
    cfg_ds_c.ds_style = 1;
    let (pm_ds_c, _, _) = crate::ds_tracker::render_ds_overlay_vp(&cfg_ds_c, &ds_slots, Some(vp_1280), 100, false, false).unwrap();
    let neon_cap_px = pm_ds_c.data().chunks_exact(4).filter(|p| p[3] > 180 && p[0] > 210 && p[1] < 95 && p[2] > 210).count();
    assert_eq!(neon_cap_px, 0, "Quiet Graphite DS capsules must have zero loud neon magenta pixels");

    // ── 4. Hex Tracker (frameless floating right-aligned lines, no pink box or header) ──
    let hex = HexTracker::default();
    let pm_hex_ru = hex.render_preview_in_lang_styled(UiTheme::QuietGraphite, UiLang::Ru, cfg.hex_font_style, 320, 220).unwrap();
    let pm_hex_legacy = hex.render_preview_in_lang_styled(UiTheme::Graphite, UiLang::Ru, cfg.hex_font_style, 320, 220).unwrap();
    assert!(pm_hex_ru.height() < pm_hex_legacy.height(), "Quiet Graphite Hex must drop the header height");
    // Top-left corner of Quiet Hex must be transparent (no rectangular box!)
    assert_eq!(pm_hex_ru.data()[3], 0, "Quiet Graphite Hex must not draw an opaque outer box");

    // ── 5. SWF Party (frameless `● Nick 0:24`, always visible when connected) ──
    let now = Instant::now();
    let snap_idle = SwfStatusSnapshot {
        mode: SwfMode::Cloud,
        state: SwfConnState::Connected,
        room_code: "K7M9P2".into(),
        host_port: 0,
        invite_text: "K7M9P2".into(),
        rtt_ms: Some(18),
        error: None,
        members: vec![SwfMemberView {
            peer_id: "p1".into(),
            nick: "Max".into(),
            is_local: false,
            is_host: false,
            in_chase: false,
            chase_elapsed_ms: 0,
            chase_updated_at: now,
            last_chase_sec: Some(30.0),
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        }],
        tx_count: 1,
        rx_count: 1,
        failover_used: false,
    };
    let pm_swf_idle = crate::swf::render_swf_party_overlay(&cfg, &snap_idle, now, false)
        .expect("SWF party overlay must always remain visible when connected even when idle");
    assert_eq!(pm_swf_idle.data()[3], 0, "Quiet SWF idle pill must have no opaque rectangular border");
    let snap_chase = SwfStatusSnapshot {
        mode: SwfMode::Cloud,
        state: SwfConnState::Connected,
        room_code: "K7M9P2".into(),
        host_port: 0,
        invite_text: "K7M9P2".into(),
        rtt_ms: Some(18),
        error: None,
        members: vec![SwfMemberView {
            peer_id: "p1".into(),
            nick: "Max".into(),
            is_local: false,
            is_host: false,
            in_chase: true,
            chase_elapsed_ms: 24_000,
            chase_updated_at: now,
            last_chase_sec: None,
            can_scan_map: true,
            can_scan_hex: true,
            in_match: true,
        }],
        tx_count: 2,
        rx_count: 2,
        failover_used: false,
    };
    let pm_swf_q = crate::swf::render_swf_party_overlay(&cfg, &snap_chase, now, false).unwrap();
    let mut cfg_swf_legacy = cfg.clone();
    cfg_swf_legacy.ui_theme = UiTheme::Graphite;
    let pm_swf_legacy = crate::swf::render_swf_party_overlay(&cfg_swf_legacy, &snap_chase, now, false).unwrap();
    assert!(pm_swf_q.height() < pm_swf_legacy.height(), "Quiet SWF must omit the SWF·CODE·HOST header");
    assert_eq!(pm_swf_q.data()[3], 0, "Quiet SWF must have no opaque rectangular border");

    // ── 6. Winstreak (portrait+metrics, compact 1-line, Google Sans Bold default vs Squarefont, Solo Q fallback) ──
    let portrait = crate::small_overlays::resolve_portrait_path(&root, &cfg)
        .and_then(|p| image::open(p).ok())
        .map(|im| StreakPortrait::new(im.into_rgba8()));
    let game_1280 = Some(WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1280, height: 720 });
    // Even with cfg.streak_theme == 3 (Solo Q), Quiet Graphite renders its clean layout (never cyberpunk Solo Q!)
    let (pm_streak_full, st_x, st_y) = render_streak_overlay(&cfg, portrait.as_ref(), game_1280);
    assert_eq!(cfg.streak_theme, 3);
    assert!(
        pm_streak_full.height() >= 120 && pm_streak_full.height() <= 140,
        "Quiet Winstreak full must be comfortably readable (got {}px)",
        pm_streak_full.height()
    );
    // Switching use_square_font=true must produce visibly different digits than default Google Sans Bold
    let mut cfg_sq = cfg.clone();
    cfg_sq.use_square_font = true;
    let (pm_streak_sq, _, _) = render_streak_overlay(&cfg_sq, portrait.as_ref(), game_1280);
    assert_ne!(pm_streak_full.data(), pm_streak_sq.data(), "Quiet Winstreak must use Google Sans Bold by default and Square.ttf only when enabled");
    // Compact 1-line mode
    let mut cfg_st_compact = cfg.clone();
    cfg_st_compact.streak_compact = true;
    let (pm_streak_compact, _, _) = render_streak_overlay(&cfg_st_compact, portrait.as_ref(), game_1280);
    assert!(
        pm_streak_compact.height() >= 46 && pm_streak_compact.height() <= 56 && pm_streak_compact.width() < pm_streak_full.width(),
        "Quiet Winstreak compact must be readable and narrower than full (got {}x{})",
        pm_streak_compact.width(),
        pm_streak_compact.height()
    );

    // ── 7. Map Callouts & Teammate Perks ──
    let loaded_map = LoadedMapImage {
        file_path: "hens-midwich.webp".into(),
        md5: None,
        creator: "Hens333".into(),
        title: "Midwich".into(),
        picture: crate::map_overlay::decode_map(include_bytes!(
            "../../../tests/fixtures/map-ocr/hens-midwich.webp"
        ))
        .unwrap(),
    };
    let mut cfg_map = cfg.clone();
    cfg_map.map.scale = 55;
    let (pm_map, map_x, map_y) = render_map_overlay(&cfg_map, Some(&loaded_map), game_1280, 0);
    // Callouts overlay must never append a bottom title strip.
    let src_map = loaded_map.picture.frame(0);
    let max_side = (390.0 * 0.55_f32).round();
    let k_map = (max_side / src_map.width() as f32).min(max_side / src_map.height() as f32);
    let expected_map_h = (src_map.height() as f32 * k_map).round() as u32;
    assert_eq!(pm_map.height(), expected_map_h, "Map overlay must render pure callouts without a title bar");

    let mut tp = TeammatePerksState::new();
    tp.toggle_demo();
    let mut cfg_tp = cfg.clone();
    cfg_tp.tp_enabled = true;
    cfg_tp.teammate_perks.enabled = true;
    let (pm_tp, tp_x, tp_y) = crate::teammate_perks::render_teammate_perks_overlay_vp(&cfg_tp, &tp, Some(vp_1280), 100, true, false).unwrap();
    // Corners of perk row must stay 100% transparent (pure perk diamonds, zero plate!)
    assert_eq!(pm_tp.data()[3], 0, "Quiet Teammate Perks must have zero background plate");

    // ── 8. Composite full 1280×720 HUD scenes onto dark Midwich & bright white Ormond snow ──
    let mut pablo_sample = ChaseTimerState::new();
    let r_pablo = ChaseResult {
        total_sec: 24.82,
        breakdown: Some(ChaseBreakdown::FirstHit { before_sec: 11.2, after_sec: 13.62 }),
    };
    let _ = pablo_sample.on_chase_started_at(Instant::now());
    let _ = pablo_sample.on_chase_ended_after(r_pablo);
    pablo_sample.history.push(ChaseResult { total_sec: 41.0, breakdown: None });
    pablo_sample.history.push(ChaseResult { total_sec: 18.0, breakdown: None });
    let mut pm_pablo_active = render_chase_timer_backdrop_ex(&cfg, &pablo_sample, true);
    draw_chase_timer_digits_ex(&mut pm_pablo_active, &cfg, true, true, "0:24.82", true);
    assert!(
        pm_pablo_active.height() >= 82 && pm_pablo_active.height() <= 96,
        "Quiet Pablo with subline must be comfortably readable (got {}px)",
        pm_pablo_active.height()
    );
    let pm_pablo_dim = render_chase_timer_overlay(&cfg, &pablo_sample);

    let compose_hud_scene = |mut bg: image::RgbaImage, lang: UiLang| -> image::RgbaImage {
        let mut lcfg = cfg.clone();
        lcfg.ui_lang = lang;
        let mut pm_p = render_chase_timer_backdrop_ex(&lcfg, &pablo_sample, true);
        draw_chase_timer_digits_ex(&mut pm_p, &lcfg, true, true, "0:24.82", true);
        let pm_1 = render_timer_overlay(&lcfg, &sample_1v1);
        let pm_h = hex.render_preview_in_lang_styled(UiTheme::QuietGraphite, lang, lcfg.hex_font_style, 320, 220).unwrap();
        let pm_sw = crate::swf::render_swf_party_overlay(&lcfg, &snap_chase, now, false).unwrap();
        let (pm_st, sx, sy) = render_streak_overlay(&lcfg, portrait.as_ref(), game_1280);
        let (pm_ds, dx, dy) = crate::ds_tracker::render_ds_overlay_vp(&lcfg, &ds_slots, Some(vp_1280), 100, false, false).unwrap();

        composite_pixmap_over_rgba(&mut bg, &pm_map, map_x + 12, map_y + 12);
        composite_pixmap_over_rgba(&mut bg, &pm_p, (1280 - pm_p.width() as i32) / 2, 14);
        composite_pixmap_over_rgba(&mut bg, &pm_1, (1280 - pm_1.width() as i32) / 2, 88);
        composite_pixmap_over_rgba(&mut bg, &pm_st, sx, sy);
        composite_pixmap_over_rgba(&mut bg, &pm_ds, dx, dy);
        composite_pixmap_over_rgba(&mut bg, &pm_tp, tp_x, tp_y);
        let (hx, hy) = hex_overlay_position((0, 0, 1280, 720), (pm_h.width(), pm_h.height()), 100);
        composite_pixmap_over_rgba(&mut bg, &pm_h, hx, hy);
        let (swx, swy) = crate::swf::swf_party_default_position((0, 0, 1280, 720), (pm_sw.width() as i32, pm_sw.height() as i32));
        composite_pixmap_over_rgba(&mut bg, &pm_sw, swx, swy);
        bg
    };

    let midwich_ru = compose_hud_scene(make_midwich_scene(1280, 720), UiLang::Ru);
    let ormond_ru = compose_hud_scene(make_ormond_snow_scene(1280, 720), UiLang::Ru);
    let ormond_en = compose_hud_scene(make_ormond_snow_scene(1280, 720), UiLang::En);
    midwich_ru.save(qa_dir.join("hud_midwich_ru.png")).unwrap();
    ormond_ru.save(qa_dir.join("hud_ormond_ru.png")).unwrap();
    ormond_en.save(qa_dir.join("hud_ormond_en.png")).unwrap();

    // Verify bright-snow legibility quantitatively: on pure #FFFFFF white backdrop,
    // compositing Pablo active & 1v1 standard MUST create dark outline/scrim pixels (<135 luma)
    // adjacent to bright glyph strokes (>200 luma) so white text NEVER disappears into snow!
    let mut white_test = image::RgbaImage::from_pixel(600, 120, image::Rgba([255, 255, 255, 255]));
    composite_pixmap_over_rgba(&mut white_test, &pm_1v1_std, 20, 20);
    let dark_outline_px = white_test.pixels().filter(|p| p[0] < 130 && p[1] < 130 && p[2] < 130).count();
    assert!(
        dark_outline_px >= 400,
        "Frameless 1v1 text over pure #FFFFFF Ormond snow must have strong dark outline/scrim contrast (got {dark_outline_px} px)"
    );

    // Build a split-backdrop close-up sheet (left: dark Midwich, right: pure #FFFFFF Ormond snow)
    // showing all overlay variants cleanly side-by-side!
    let mut split = image::RgbaImage::new(1400, 620);
    for (x, y, px) in split.enumerate_pixels_mut() {
        let _ = y;
        *px = if x < 700 {
            image::Rgba([18, 21, 22, 255])
        } else {
            image::Rgba([255, 255, 255, 255])
        };
    }
    // Left column (Midwich) & Right column (pure #FFFFFF Ormond snow)
    for ox in [24i32, 724i32] {
        composite_pixmap_over_rgba(&mut split, &pm_pablo_active, ox - 36, 14);
        composite_pixmap_over_rgba(&mut split, &pm_pablo_dim, ox + 290, 14);
        composite_pixmap_over_rgba(&mut split, &pm_1v1_std, ox, 114);
        composite_pixmap_over_rgba(&mut split, &pm_1v1_compact, ox, 200);
        composite_pixmap_over_rgba(&mut split, &pm_streak_full, ox, 270);
        composite_pixmap_over_rgba(&mut split, &pm_streak_compact, ox + 448, 304);
        composite_pixmap_over_rgba(&mut split, &pm_ds_d, ox, 412);
        composite_pixmap_over_rgba(&mut split, &pm_ds_c, ox + 98, 412);
        composite_pixmap_over_rgba(&mut split, &pm_hex_ru, ox + 356, 412);
        composite_pixmap_over_rgba(&mut split, &pm_swf_q, ox + 356, 536);
    }
    let _ = (ds_dx, ds_dy, st_x, st_y);
    split.save(qa_dir.join("hud_variants_split.png")).unwrap();

    // Verify 1v1 P1 text stays strictly to the LEFT of P1's time & center score (regression test for TextAlign::Right bug!):
    // changing player1 from "" to "PLAYER 1" must NOT touch a single pixel in the center score band!
    let mut cfg_1v1_empty_p1 = cfg_1v1_std.clone();
    cfg_1v1_empty_p1.player1 = String::new();
    let pm_empty_p1 = render_timer_overlay(&cfg_1v1_empty_p1, &sample_1v1);
    let mut cfg_1v1_named_p1 = cfg_1v1_std.clone();
    cfg_1v1_named_p1.player1 = "PLAYER 1".into();
    let pm_named_p1 = render_timer_overlay(&cfg_1v1_named_p1, &sample_1v1);
    assert_eq!(pm_empty_p1.width(), pm_named_p1.width());
    let cx = pm_named_p1.width() / 2;
    let center_band_diff_px = (0..pm_named_p1.height())
        .flat_map(|y| ((cx - 28)..(cx + 28)).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * pm_named_p1.width() + x) * 4) as usize;
            pm_empty_p1.data()[i..i + 4] != pm_named_p1.data()[i..i + 4]
        })
        .count();
    assert_eq!(
        center_band_diff_px, 0,
        "1v1 P1 name must never bleed into or overlap the center score band (diff={center_band_diff_px}px)"
    );
    assert!(pm_1v1_std.width() >= 480);
    assert!(pm_1v1_compact.width() >= 380);

    // ── 9. Edge-case & Layout Studio regression checks on Quiet Graphite HUD overlays ──
    // 9a. 1v1 edge cases: P2 active turn, timer_show_ms=false, double-digit 12:10 score, empty names!
    let mut logic_p2 = OneVOneLogic::sample_preview(95.4, [12, 10]);
    logic_p2.survivor = 1;
    let mut cfg_1v1_noms = cfg_1v1_std.clone();
    cfg_1v1_noms.timer_show_ms = false;
    cfg_1v1_noms.player1 = "SurvivorAlpha".into();
    cfg_1v1_noms.player2 = "KillerBeta".into();
    let pm_1v1_p2_noms = render_timer_overlay(&cfg_1v1_noms, &logic_p2);
    assert_eq!(pm_1v1_p2_noms.width(), pm_1v1_std.width());

    // Empty P2 name must NOT extend the active underline past the right edge of P2's digits!
    let mut cfg_empty_p2 = cfg_1v1_std.clone();
    cfg_empty_p2.player2 = String::new();
    let pm_empty_p2_ul = render_timer_overlay(&cfg_empty_p2, &logic_p2);
    // Find rightmost bright underline pixel at y=55..62 vs rightmost text pixel at y=16..50
    let rightmost_bright_x = |pm: &Pixmap, y_range: std::ops::Range<u32>| -> u32 {
        let mut max_x = 0u32;
        for y in y_range {
            for x in 0..pm.width() {
                let i = ((y * pm.width() + x) * 4) as usize;
                let p = &pm.data()[i..i + 4];
                if p[3] > 180 && p[0] > 170 && p[1] > 170 && p[2] > 170 {
                    max_x = max_x.max(x);
                }
            }
        }
        max_x
    };
    let digit_right = rightmost_bright_x(&pm_empty_p2_ul, 14..50);
    let ul_right = rightmost_bright_x(&pm_empty_p2_ul, 55..62);
    assert!(
        ul_right <= digit_right + 3,
        "Empty P2 name active underline must not overhang past digits (ul_right={ul_right}, digit_right={digit_right})"
    );

    // 9b. Winstreak edge cases: World Record > 0, Competitive portrait pack, Squarefont, short compact centering
    let comp_portrait = crate::small_overlays::resolve_portrait_path(&root, &cfg)
        .and_then(|p| image::open(p).ok())
        .map(|im| StreakPortrait::competitive(im.into_rgba8(), true));
    let mut cfg_wr = cfg.clone();
    cfg_wr.streak_world_record = 1947;
    let (pm_streak_wr_comp, _, _) = render_streak_overlay(&cfg_wr, comp_portrait.as_ref(), game_1280);
    assert!(pm_streak_wr_comp.width() > pm_streak_full.width(), "Adding WR column must widen Winstreak cleanly");

    let mut cfg_short_compact = cfg.clone();
    cfg_short_compact.streak_compact = true;
    cfg_short_compact.streak_current = 0;
    cfg_short_compact.streak_best = 0;
    cfg_short_compact.session_wins = 0;
    cfg_short_compact.session_losses = 0;
    let (pm_short_compact, _, _) = render_streak_overlay(&cfg_short_compact, None, game_1280);
    // Bright glyphs must be roughly horizontally centered inside the compact pill (no lopsided right tail!)
    let mut min_bx = pm_short_compact.width();
    let mut max_bx = 0u32;
    for y in 0..pm_short_compact.height() {
        for x in 0..pm_short_compact.width() {
            let i = ((y * pm_short_compact.width() + x) * 4) as usize;
            let p = &pm_short_compact.data()[i..i + 4];
            if p[3] > 200 && p[0].max(p[1]) > 170 {
                min_bx = min_bx.min(x);
                max_bx = max_bx.max(x);
            }
        }
    }
    let left_margin = min_bx as i32;
    let right_margin = (pm_short_compact.width().saturating_sub(1 + max_bx)) as i32;
    assert!(
        (left_margin - right_margin).abs() <= 10,
        "Short compact Winstreak must be centered (left_margin={left_margin}, right_margin={right_margin})"
    );

    // 9c. Layout Studio (`decorate_layout_studio`) on compact Quiet Graphite overlays must append
    // a dedicated bottom badge strip so the studio pill NEVER overwrites the overlay's own digits!
    let studio_pablo = crate::overlay::decorate_layout_studio(pm_pablo_active.clone(), "Pablo таймер", true, false, UiLang::Ru);
    let studio_1v1 = crate::overlay::decorate_layout_studio(pm_1v1_std.clone(), "1v1 Таймер", true, false, UiLang::Ru);
    let studio_1v1_c = crate::overlay::decorate_layout_studio(pm_1v1_compact.clone(), "1v1 Таймер", false, false, UiLang::Ru);
    let studio_st_c = crate::overlay::decorate_layout_studio(pm_streak_compact.clone(), "Винстрик", true, false, UiLang::Ru);
    let studio_swf = crate::overlay::decorate_layout_studio(pm_swf_q.clone(), "SWF Пати", true, false, UiLang::Ru);
    for (name, orig, dec) in [
        ("pablo", &pm_pablo_active, &studio_pablo),
        ("1v1", &pm_1v1_std, &studio_1v1),
        ("1v1_compact", &pm_1v1_compact, &studio_1v1_c),
        ("streak_compact", &pm_streak_compact, &studio_st_c),
        ("swf", &pm_swf_q, &studio_swf),
    ] {
        assert_eq!(
            dec.height(),
            orig.height() + 24,
            "Compact Quiet Graphite {name} ({}px) must reserve a 24px bottom strip for Layout Studio badge",
            orig.height()
        );
    }
    // Verify interior content pixels of enabled `studio_1v1` (clear of the 9px outer border corner radius) remain 100% untouched!
    let mut overwritten = 0usize;
    for y in 6..(pm_1v1_std.height() - 4) {
        for x in 10..(pm_1v1_std.width() - 10) {
            let i = ((y * pm_1v1_std.width() + x) * 4) as usize;
            if pm_1v1_std.data()[i..i + 4] != studio_1v1.data()[i..i + 4] {
                overwritten += 1;
            }
        }
    }
    assert_eq!(
        overwritten, 0,
        "Layout Studio badge must not overwrite interior pixels of compact frameless 1v1 overlay"
    );

    // Export visual QA sheet for Layout Studio decorated overlays + 1v1/Winstreak edge cases on Midwich & Ormond
    let mut edge_sheet = image::RgbaImage::new(1480, 620);
    for (x, _, px) in edge_sheet.enumerate_pixels_mut() {
        *px = if x < 740 {
            image::Rgba([18, 21, 22, 255])
        } else {
            image::Rgba([255, 255, 255, 255])
        };
    }
    for ox in [20i32, 760i32] {
        composite_pixmap_over_rgba(&mut edge_sheet, &studio_pablo, ox, 14);
        composite_pixmap_over_rgba(&mut edge_sheet, &studio_swf, ox + 450, 24);
        composite_pixmap_over_rgba(&mut edge_sheet, &studio_1v1, ox, 136);
        composite_pixmap_over_rgba(&mut edge_sheet, &studio_1v1_c, ox, 248);
        composite_pixmap_over_rgba(&mut edge_sheet, &pm_1v1_p2_noms, ox, 344);
        composite_pixmap_over_rgba(&mut edge_sheet, &pm_streak_wr_comp, ox, 434);
        composite_pixmap_over_rgba(&mut edge_sheet, &studio_st_c, ox + 510, 464);
    }
    edge_sheet.save(qa_dir.join("hud_layout_studio_and_edges.png")).unwrap();
}

#[test]
fn quiet_graphite_1v1_timer_overlay_update_fits_1024x768_at_180_scale() {
    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        timer_style: 0,
        timer_show_ms: true,
        player1: "PlayerOne".into(),
        player2: "VeryLongSecondPlayerName".into(),
        ..Default::default()
    };
    cfg.timer.enabled = true;
    cfg.timer.scale = 180;
    cfg.timer.x = -1;
    cfg.timer.y = -1;

    let app = make_test_app(cfg, Tab::Timer1v1);
    {
        let mut s = app.shared.write_or_recover();
        s.timer = OneVOneLogic::sample_preview(72.45, [2, 1]);
        s.timer.survivor = 1;
        s.timer.state = OneVOneState::Running;
    }

    let game_1024 = WindowRect {
        hwnd: 1,
        pid: 1,
        x: 0,
        y: 0,
        width: 1024,
        height: 768,
    };
    let mut caches = OverlayRenderCaches::default();
    let s = app.shared.read_or_recover();
    let upd = crate::ui::overlays::timer_overlay_update(&s, &mut caches, Some(game_1024));
    let pm = upd.pixmap.expect("1v1 timer pixmap");
    assert!(
        pm.width() <= 1024,
        "Quiet Graphite 1v1 timer on 1024x768 at 180% must fit within 1024px, got {}px",
        pm.width()
    );
    assert!(
        upd.x >= 0 && upd.x + pm.width() as i32 <= 1024,
        "1v1 timer placement must stay strictly inside [0, 1024] (x={}, w={})",
        upd.x,
        pm.width()
    );
    assert_eq!(s.cfg.timer.scale, 180, "saved user scale must remain untouched");
}

#[test]
fn pablo_match_history_ui_interactions_and_visual_qa_renders_all_themes() {
    let dump_pngs = std::env::var_os("DBD_QA_SNAP").is_some();
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/pablo-history");
    if dump_pngs {
        let _ = std::fs::create_dir_all(&qa_dir);
    }

    let seed_matches = |app: &mut DbdSuiteApp| -> (u64, u64) {
        let mut s = app.shared.write_or_recover();
        let m1 = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
        let m2 = s.map_catalog.match_map_name_from_key("Coal Tower");
        let m3 = s.map_catalog.match_map_name_from_key("Mount Ormond Resort");
        let id_old = s
            .pablo_history
            .record_match_at(
                1_769_980_000,
                m3,
                &[
                    ChaseResult { total_sec: 19.4, breakdown: Some(ChaseBreakdown::Down) },
                    ChaseResult { total_sec: 31.2, breakdown: None },
                ],
            )
            .unwrap()
            .id;
        s.pablo_history.record_match_at(
            1_769_990_000,
            None,
            &[ChaseResult {
                total_sec: 27.0,
                breakdown: Some(ChaseBreakdown::FirstHit {
                    before_sec: 15.0,
                    after_sec: 12.0,
                }),
            }],
        );
        let id_top = s
            .pablo_history
            .record_match_at(
                1_770_000_000,
                m1,
                &[
                    ChaseResult {
                        total_sec: 44.5,
                        breakdown: Some(ChaseBreakdown::FirstHit {
                            before_sec: 26.2,
                            after_sec: 18.3,
                        }),
                    },
                    ChaseResult { total_sec: 18.0, breakdown: Some(ChaseBreakdown::Down) },
                    ChaseResult {
                        total_sec: 63.0,
                        breakdown: Some(ChaseBreakdown::FirstHit {
                            before_sec: 39.5,
                            after_sec: 23.5,
                        }),
                    },
                    ChaseResult { total_sec: 24.5, breakdown: None },
                ],
            )
            .unwrap()
            .id;
        // Also seed a live chase so the header shows the subtle live indicator cleanly.
        let _ = s.chase_timer.on_chase_started();
        let _ = s.chase_timer.on_chase_ended_after(ChaseResult {
            total_sec: 34.0,
            breakdown: Some(ChaseBreakdown::FirstHit {
                before_sec: 21.0,
                after_sec: 13.0,
            }),
        });
        s.set_current_match_map(m2);
        (id_top, id_old)
    };

    let mut init_cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ui_lang: UiLang::Ru,
        timer_show_ms: false,
        pablo_hex_tracker: true,
        ..Config::default()
    };
    init_cfg.chase_timer.enabled = true;
    let mut app = make_test_app(init_cfg, Tab::Pablo);
    let (id_top, _id_old) = seed_matches(&mut app);

    for (theme, lang, size, bg_rgb, fname) in [
        (UiTheme::QuietGraphite, UiLang::Ru, egui::vec2(1020.0, 1140.0), [22, 23, 25], "pablo_quiet_ru_1020.png"),
        (UiTheme::QuietGraphite, UiLang::En, egui::vec2(820.0, 1140.0), [22, 23, 25], "pablo_quiet_en_820.png"),
        (UiTheme::LiquidGlass, UiLang::Ru, egui::vec2(1020.0, 1080.0), [18, 28, 44], "pablo_glass_ru_1020.png"),
        (UiTheme::Graphite, UiLang::Ru, egui::vec2(1020.0, 1080.0), [13, 16, 21], "pablo_graphite_ru_1020.png"),
    ] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, theme);
        set_lang(&ctx, lang);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_theme = theme;
            s.cfg.ui_lang = lang;
        }
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("pablo_match_history_expanded_id"), Some(id_top));
        });

        let mut frame = eframe::Frame::_new_kittest();
        let mut raster = EguiSoftwareRaster::new();
        let mut out = egui::FullOutput::default();
        let steps = if dump_pngs { 4 } else { 2 };
        for step in 0..steps {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(step as f64 * 0.05),
                ..Default::default()
            };
            out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            if dump_pngs {
                raster.apply_textures(&out.textures_delta);
            }
        }
        if dump_pngs {
            let primitives = ctx.tessellate(out.shapes.clone(), 1.0);
            let img = raster.render_primitives(size.x as u32, size.y as u32, bg_rgb, &primitives);
            img.save(qa_dir.join(fname)).unwrap();
        }
    }

    // Interactive click test: click match row -> expands; click Delete match -> removes 1; Clear -> Confirm -> clears all!
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    set_lang(&ctx, UiLang::Ru);
    {
        let mut s = app.shared.write_or_recover();
        s.cfg.ui_theme = UiTheme::QuietGraphite;
        s.cfg.ui_lang = UiLang::Ru;
    }
    let mut frame = eframe::Frame::_new_kittest();
    let size = egui::vec2(980.0, 1250.0);

    let run_pass = |ctx: &egui::Context,
                    app: &mut DbdSuiteApp,
                    frame: &mut eframe::Frame,
                    events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| eframe::App::update(app, ctx, frame))
    };

    let click_at = |ctx: &egui::Context, app: &mut DbdSuiteApp, frame: &mut eframe::Frame, pos: egui::Pos2| {
        let _ = run_pass(ctx, app, frame, vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = run_pass(ctx, app, frame, vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        run_pass(ctx, app, frame, Vec::new())
    };

    let find_text_center = |out: &egui::FullOutput, needle: &str| -> Option<egui::Pos2> {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text.contains(needle) => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
            }
            _ => None,
        })
    };

    // 1. Initially collapsed -> click "Начальная школа Мидвича" row to expand!
    let out0 = run_pass(&ctx, &mut app, &mut frame, Vec::new());
    assert!(find_text_center(&out0, "Удалить матч").is_none(), "rows start collapsed");
    let row_pos = find_text_center(&out0, "Начальная школа Мидвича").expect("Midwich row visible");
    let out1 = click_at(&ctx, &mut app, &mut frame, row_pos);
    let del_pos = find_text_center(&out1, "Удалить матч").expect("expanded row shows Delete match");

    // 2. Click "Удалить матч" -> removes Midwich, leaving 2 matches!
    let out2 = click_at(&ctx, &mut app, &mut frame, del_pos);
    assert_eq!(app.shared.read_or_recover().pablo_history.matches.len(), 2);
    assert!(find_text_center(&out2, "Начальная школа Мидвича").is_none());

    // 3. Find the History header's "Очистить" button (located below "ИСТОРИЯ МАТЧЕЙ") -> 2-step confirm!
    let hist_y = find_text_center(&out2, "ИСТОРИЯ МАТЧЕЙ").unwrap().y;
    let clear_pos = out2
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Очистить" && t.pos.y > hist_y => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
            }
            _ => None,
        })
        .expect("History Clear button visible");
    let out3 = click_at(&ctx, &mut app, &mut frame, clear_pos);
    let confirm_pos = find_text_center(&out3, "Подтвердить").expect("2-step Confirm button visible");
    let _out4 = click_at(&ctx, &mut app, &mut frame, confirm_pos);
    assert!(app.shared.read_or_recover().pablo_history.matches.is_empty());
}

#[test]
fn pablo_match_history_narrow_ms_long_map_confirm_clear_has_zero_overlap_and_resets_pagination() {
    let dump_pngs = std::env::var_os("DBD_QA_SNAP").is_some();
    let qa_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/pablo-history");
    if dump_pngs {
        let _ = std::fs::create_dir_all(&qa_dir);
    }

    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ui_lang: UiLang::Ru,
        timer_show_ms: true,
        pablo_hex_tracker: true,
        ..Config::default()
    };
    cfg.chase_timer.enabled = true;
    let mut app = make_test_app(cfg, Tab::Pablo);

    let rpd_id = {
        let mut s = app.shared.write_or_recover();
        let rpd = s
            .map_catalog
            .match_map_name_from_key("Raccoon City Police Station East Wing");
        for i in 0..124u64 {
            s.pablo_history.record_match_at(
                1_760_000_000 + i * 600,
                rpd.clone(),
                &[ChaseResult {
                    total_sec: 42.35,
                    breakdown: None,
                }],
            );
        }
        let id = s
            .pablo_history
            .record_match_at(
                1_770_000_000,
                rpd,
                &[
                    ChaseResult {
                        total_sec: 642.35,
                        breakdown: Some(ChaseBreakdown::FirstHit {
                            before_sec: 315.42,
                            after_sec: 326.93,
                        }),
                    },
                    ChaseResult {
                        total_sec: 128.88,
                        breakdown: Some(ChaseBreakdown::Down),
                    },
                    ChaseResult {
                        total_sec: 75.14,
                        breakdown: Some(ChaseBreakdown::FirstHit {
                            before_sec: 41.09,
                            after_sec: 34.05,
                        }),
                    },
                ],
            )
            .unwrap()
            .id;
        // Seed 12 live chases totaling >10 minutes so the live header pill is maximally wide.
        for _ in 0..12 {
            let _ = s.chase_timer.on_chase_started();
            let _ = s.chase_timer.on_chase_ended_after(ChaseResult {
                total_sec: 53.53,
                breakdown: None,
            });
        }
        id
    };

    for (lang, scale, fname) in [
        (UiLang::Ru, 1.0_f32, "pablo_stress_ru_860_100.png"),
        (UiLang::En, 1.0_f32, "pablo_stress_en_860_100.png"),
        (UiLang::Ru, 1.5_f32, "pablo_stress_ru_860_150.png"),
    ] {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::QuietGraphite);
        set_lang(&ctx, lang);
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_lang = lang;
            s.cfg.timer_show_ms = true;
        }
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("pablo_match_history_expanded_id"), Some(rpd_id));
            d.insert_temp(egui::Id::new("pablo_match_history_show_all"), true);
            d.insert_temp(egui::Id::new("pablo_match_history_confirm_clear"), true);
        });
        let size = egui::vec2(860.0, 1180.0);
        let mut frame = eframe::Frame::_new_kittest();
        let mut raster = EguiSoftwareRaster::new();
        let mut out = egui::FullOutput::default();
        let steps = if dump_pngs { 4 } else { 2 };
        for step in 0..steps {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(step as f64 * 0.05),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);
            out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            if dump_pngs {
                raster.apply_textures(&out.textures_delta);
            }
        }
        if dump_pngs {
            let primitives = ctx.tessellate(out.shapes.clone(), scale);
            let img = raster.render_primitives(
                (size.x * scale).round() as u32,
                (size.y * scale).round() as u32,
                [22, 23, 25],
                &primitives,
            );
            img.save(qa_dir.join(fname)).unwrap();
        }

        // Collect all text rects inside the Match History section (below "ИСТОРИЯ МАТЧЕЙ"/"MATCH HISTORY")
        // and above "РАСКРЫТЫЕ ПОРЧИ"/"REVEALED HEXES", and assert ZERO overlapping text rects!
        let mut text_rects: Vec<(String, egui::Rect)> = Vec::new();
        fn collect_texts(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<(String, egui::Rect)>) {
            for s in shapes {
                match &s.shape {
                    egui::Shape::Text(t) => {
                        let r = egui::Rect::from_min_size(t.pos, t.galley.size()).intersect(s.clip_rect);
                        if r.width() > 0.5 && r.height() > 0.5 {
                            out.push((t.galley.job.text.clone(), r));
                        }
                    }
                    egui::Shape::Vec(v) => {
                        for inner in v {
                            if let egui::Shape::Text(t) = inner {
                                let r = egui::Rect::from_min_size(t.pos, t.galley.size()).intersect(s.clip_rect);
                                if r.width() > 0.5 && r.height() > 0.5 {
                                    out.push((t.galley.job.text.clone(), r));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        collect_texts(&out.shapes, &mut text_rects);

        let hist_y = text_rects
            .iter()
            .find(|(t, _)| t == lang.t("ИСТОРИЯ МАТЧЕЙ", "MATCH HISTORY"))
            .map(|(_, r)| r.min.y)
            .expect("history section header visible");
        let hex_y = text_rects
            .iter()
            .find(|(t, _)| t == lang.t("РАСКРЫТЫЕ ПОРЧИ (HEX)", "REVEALED HEXES"))
            .map(|(_, r)| r.min.y)
            .unwrap_or(f32::INFINITY);

        let hist_texts: Vec<&(String, egui::Rect)> = text_rects
            .iter()
            .filter(|(_, r)| r.min.y > hist_y + 1.0 && r.max.y < hex_y - 1.0)
            .collect();
        // Verify IEEE-754 centisecond formatting (34.05 must render as 0:34.05, NEVER 0:34.04!).
        assert!(
            hist_texts.iter().any(|(t, _)| t.contains("0:34.05")),
            "lang={lang:?} scale={scale}: expected exact 0:34.05 without IEEE-754 floor drift, got {:?}",
            hist_texts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>()
        );
        for i in 0..hist_texts.len() {
            for j in (i + 1)..hist_texts.len() {
                let (t1, r1) = hist_texts[i];
                let (t2, r2) = hist_texts[j];
                let inter = r1.intersect(*r2);
                assert!(
                    inter.width() <= 1.0 || inter.height() <= 1.0,
                    "lang={lang:?} scale={scale}: overlapping text in Pablo Match History: '{t1}' ({r1:?}) vs '{t2}' ({r2:?})"
                );
            }
        }
    }

    // Verify show_all resets cleanly when history shrinks to <= 5 matches!
    {
        let mut s = app.shared.write_or_recover();
        s.pablo_history.matches.truncate(5);
    }
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    set_lang(&ctx, UiLang::Ru);
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::new("pablo_match_history_show_all"), true);
    });
    let mut frame = eframe::Frame::_new_kittest();
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(860.0, 1180.0))),
            ..Default::default()
        },
        |ctx| eframe::App::update(&mut app, ctx, &mut frame),
    );
    let show_all_after: bool = ctx
        .data(|d| d.get_temp(egui::Id::new("pablo_match_history_show_all")))
        .unwrap_or(true);
    assert!(
        !show_all_after,
        "show_all must automatically reset to false once matches.len() <= 5"
    );
}
