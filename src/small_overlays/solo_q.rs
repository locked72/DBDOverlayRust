use super::*;
use ab_glyph::FontArc;
use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};

const PORTRAIT: f32 = 90.0;
const WHITE: [u8; 4] = [250, 251, 255, 255];

pub(super) fn size(portrait: bool) -> (f32, f32) {
    (290.0 + if portrait { PORTRAIT } else { 0.0 }, 164.0)
}

fn display_font() -> &'static FontArc {
    static FONT: std::sync::OnceLock<Option<FontArc>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("WINDIR")?).join("Fonts/impact.ttf");
        FontArc::try_from_vec(std::fs::read(path).ok()?).ok()
    })
    .as_ref()
    .unwrap_or(&fonts().ds_heavy)
}

fn polygon(points: &[(f32, f32)]) -> tiny_skia::Path {
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        path.line_to(x, y);
    }
    path.close();
    path.finish().unwrap()
}

fn ribbon(pm: &mut Pixmap, row: usize, tr: Transform) {
    let (bright, dark, edge, symbol) = match row {
        0 => ([144, 21, 68], [31, 5, 23], [250, 43, 107], [255, 188, 208]),
        1 => (
            [85, 39, 130],
            [22, 10, 43],
            [177, 105, 252],
            [225, 194, 255],
        ),
        _ => ([12, 104, 119], [4, 27, 38], [35, 213, 215], [157, 248, 242]),
    };
    let tint = |[r, g, b]: [u8; 3], a| Color::from_rgba8(r, g, b, a);
    let mut paint = Paint::default();
    let mut gradient = |path: tiny_skia::Path, start, end, a, b, line| {
        paint.shader = LinearGradient::new(
            Point::from_xy(start, 0.0),
            Point::from_xy(end, 0.0),
            vec![GradientStop::new(0.0, a), GradientStop::new(1.0, b)],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        pm.fill_path(&path, &paint, FillRule::Winding, tr, None);
        paint.set_color(line);
        pm.stroke_path(
            &path,
            &paint,
            &Stroke {
                width: 1.45,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
            tr,
            None,
        );
    };
    gradient(
        polygon(&[(1., 14.), (8., 0.), (78., 0.), (67., 28.), (8., 28.)]),
        0.,
        64.,
        tint([27, 31, 39], 210),
        tint([6, 8, 15], 247),
        tint([92, 98, 115], 110),
    );
    gradient(
        polygon(&[(60., 28.), (71., 0.), (273., 0.), (282., 14.), (273., 28.)]),
        63.,
        265.,
        tint(bright, 243),
        tint(dark, 230),
        tint(edge, 239),
    );
    // Bolt, twin peaks and trophy remain legible without a symbol font.
    let icon = match row {
        0 => polygon(&[
            (92., 6.),
            (99., 6.),
            (94., 12.),
            (99., 12.),
            (88., 23.),
            (91., 16.),
            (86., 16.),
        ]),
        1 => polygon(&[
            (84., 20.),
            (91., 7.),
            (95., 13.),
            (98., 10.),
            (103., 20.),
            (99., 20.),
            (97., 16.),
            (95., 19.),
            (91., 13.),
            (88., 20.),
        ]),
        _ => polygon(&[
            (86., 7.),
            (100., 7.),
            (99., 13.),
            (96., 16.),
            (94., 17.),
            (94., 19.),
            (98., 20.),
            (98., 21.5),
            (88., 21.5),
            (88., 20.),
            (92., 19.),
            (92., 17.),
            (90., 16.),
            (87., 13.),
        ]),
    };
    paint.set_color(tint(symbol, 255));
    pm.fill_path(&icon, &paint, FillRule::Winding, tr, None);
}

pub(super) fn draw(pm: &mut Pixmap, cfg: &Config, portrait: Option<&StreakPortrait>, scale: f32) {
    let s = |v: f32| v * scale;
    let x = if let Some(art) = portrait {
        if let Some(rect) = Rect::from_xywh(s(1.), s(31.), s(103.), s(104.)) {
            art.draw(pm, rect, s(3.));
            // Feather the bottom of the bust into the game, before drawing any text.
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(0., s(99.)),
                Point::from_xy(0., s(138.)),
                vec![
                    GradientStop::new(0., Color::WHITE),
                    GradientStop::new(1., Color::TRANSPARENT),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let fade = Paint {
                    shader,
                    blend_mode: tiny_skia::BlendMode::DestinationIn,
                    ..Paint::default()
                };
                pm.fill_rect(
                    Rect::from_xywh(0., 0., pm.width() as f32, pm.height() as f32).unwrap(),
                    &fade,
                    Transform::identity(),
                    None,
                );
            }
        }
        PORTRAIT + 4.
    } else {
        4.
    };
    let fb = fonts();
    let display = display_font();
    let title = match cfg.streak_title.trim() {
        "" | "4K STREAK" if cfg.streak_role() == crate::config::StreakRole::Survivor => {
            "SOLO Q STREAK".to_owned()
        }
        "" => "4K STREAK".to_owned(),
        custom => custom.to_uppercase(),
    };
    let heading = cfg.streak_solo_heading.trim().to_uppercase();
    let font = &fb.ds_heavy;
    // Keep the original tracking for short captions. Long captions use the
    // normal text renderer so the final word is ellipsized inside the card.
    let width = measure_text(font, &heading, 14.);
    if width + heading.chars().count() as f32 * 1.4 <= 272. {
        let mut left = x + 5.;
        for c in heading.chars() {
            let mut buf = [0; 4];
            let ch = c.encode_utf8(&mut buf);
            draw_text(
                pm,
                font,
                ch,
                s(left),
                0.,
                0.,
                s(14.),
                WHITE,
                TextAlign::Left,
                true,
            );
            left += measure_text(font, ch, 14.) + 1.4;
        }
    } else {
        let px = (14. * 272. / width).clamp(11., 14.);
        draw_text(
            pm,
            font,
            &heading,
            s(x + 5.),
            s(14. - px),
            s(273.),
            s(px),
            WHITE,
            TextAlign::Left,
            true,
        );
    }
    let size = (42.0 * 272.0 / measure_text(display, &title, 42.).max(1.)).clamp(20., 42.);
    draw_text(
        pm,
        display,
        &title,
        s(x + 4.),
        s(11. + (42. - size) * 0.5),
        s(273.),
        s(size),
        WHITE,
        TextAlign::Left,
        true,
    );
    for (row, (label, number)) in [
        ("STREAK", cfg.streak_current.to_string()),
        ("P. BEST", cfg.streak_best.to_string()),
        ("WR", format!("{}%", cfg.session_win_rate())),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 60. + row as f32 * 35.;
        ribbon(
            pm,
            row,
            Transform::from_row(scale, 0., 0., scale, s(x), s(y)),
        );
        let digits = if row == 2 && ab_glyph::Font::glyph_id(&fb.square, '%').0 == 0 {
            &fb.ds_heavy
        } else {
            &fb.square
        };
        let px = (21. * 48. / measure_text(digits, &number, 21.).max(1.)).min(21.);
        draw_text(
            pm,
            digits,
            &number,
            s(x + 8.),
            s(y + (28. - px) * 0.5),
            s(54.),
            s(px),
            WHITE,
            TextAlign::Center,
            true,
        );
        draw_text(
            pm,
            display,
            label,
            s(x + 112.),
            s(y + 5.),
            s(150.),
            s(18.),
            WHITE,
            TextAlign::Left,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{capture::WindowRect, config::UiTheme};

    #[test]
    fn solo_q_wr_follows_session_and_caption_only_changes_the_top_line() {
        let mut cfg = Config {
            streak_theme: 3,
            ..Config::default()
        };
        let render = |cfg: &Config| render_streak_overlay(cfg, None, None).0;
        let initial = render(&cfg);
        cfg.streak_world_record = 99999;
        assert!(initial.data() == render(&cfg).data());
        cfg.session_wins = 2;
        cfg.session_losses = 1;
        let wins = render(&cfg);
        let row = wins.width() as usize * 4;
        assert_eq!(cfg.session_win_rate(), 67);
        assert!(initial.data()[row * 130..] != wins.data()[row * 130..]);
        cfg.streak_solo_heading = "Моя серия".into();
        let custom = render(&cfg);
        assert!(custom.data()[..row * 16] != wins.data()[..row * 16]);
        assert!(custom.data()[row * 16..] == wins.data()[row * 16..]);
    }

    #[test]
    fn solo_q_survivor_fits_and_preserves_transparency() {
        let mut cfg = Config {
            streak_theme: 3,
            streak_character: "Surv: Dwight Fairfield (Дуайт)".into(),
            streak_current: 2,
            streak_best: 25,
            streak_solo_heading: "Серия побегов".into(),
            session_wins: 8,
            session_losses: 3,
            ..Config::default()
        };
        cfg.fix();
        assert_eq!(cfg.streak_theme, 3);
        let portrait = crate::portrait_assets::load(Path::new(env!("CARGO_MANIFEST_DIR")), &cfg)
            .image
            .unwrap();
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            cfg.ui_theme = theme;
            for scale in [50, 100, 125, 150, 175, 200] {
                cfg.streak.scale = scale;
                for art in [Some(&portrait), None] {
                    let game = WindowRect {
                        hwnd: 0,
                        pid: 0,
                        x: -900,
                        y: 70,
                        width: 800,
                        height: 480,
                    };
                    let (pm, x, y) = render_streak_overlay(&cfg, art, Some(game));
                    assert!(x >= game.x && x + pm.width() as i32 <= game.x + game.width);
                    assert!(y >= game.y && y + pm.height() as i32 <= game.y + game.height);
                    assert_eq!(pm.pixels()[0].alpha(), 0);
                    assert_eq!(
                        pm.width(),
                        (size(art.is_some()).0 * (scale as f32 / 100.)).ceil() as u32
                    );
                    let large = Config {
                        streak_title: "Моя серия побегов".into(),
                        streak_current: 99999,
                        streak_best: 99999,
                        streak_solo_heading:
                            "Длинная подпись для проверки границ заголовка карточки".into(),
                        session_losses: 0,
                        ..cfg.clone()
                    };
                    let (big, bx, by) = render_streak_overlay(&large, art, Some(game));
                    assert_eq!(
                        (x, y, pm.width(), pm.height()),
                        (bx, by, big.width(), big.height())
                    );
                    if theme == UiTheme::Graphite && art.is_some() && matches!(scale, 100 | 150) {
                        if let Some(dir) = std::env::var_os("STREAK_PREVIEW_DIR") {
                            let path = PathBuf::from(dir);
                            pm.save_png(path.join(format!("solo-q-{scale}.png")))
                                .unwrap();
                            let mut preview =
                                Pixmap::new(pm.width() + 64, pm.height() + 64).unwrap();
                            preview.fill(Color::from_rgba8(21, 24, 32, 255));
                            preview.draw_pixmap(
                                32,
                                32,
                                pm.as_ref(),
                                &PixmapPaint::default(),
                                Transform::identity(),
                                None,
                            );
                            preview
                                .save_png(path.join(format!("preview-solo-q-{scale}.png")))
                                .unwrap();
                            big.save_png(path.join(format!("solo-q-long-{scale}.png")))
                                .unwrap();
                        }
                    }
                }
            }
        }
    }
}
