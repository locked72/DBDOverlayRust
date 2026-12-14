use image::RgbaImage;

const SOLID_ALPHA: u8 = 48;

struct Bounds {
    top: u32,
    width: u32,
    height: u32,
}

fn alpha_bounds(image: &RgbaImage, threshold: u8) -> Option<Bounds> {
    let (mut left, mut top) = image.dimensions();
    let (mut right, mut bottom) = (0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] >= threshold {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    (right > left && bottom > top).then(|| Bounds {
        top,
        width: right - left,
        height: bottom - top,
    })
}

struct Row {
    left: u32,
    right: u32,
    coverage: u32,
}

fn silhouette_rows(image: &RgbaImage, bounds: &Bounds) -> Vec<Row> {
    image
        .rows()
        .skip(bounds.top as usize)
        .take(bounds.height as usize)
        .map(|row| {
            let mut solid = Row {
                left: image.width(),
                right: 0,
                coverage: 0,
            };
            for (x, pixel) in row.enumerate() {
                if pixel[3] >= SOLID_ALPHA {
                    solid.left = solid.left.min(x as u32);
                    solid.right = x as u32 + 1;
                    solid.coverage += 1;
                }
            }
            solid
        })
        .collect()
}

fn suggested_height(rows: &[Row], classic: Option<&RgbaImage>) -> Option<u32> {
    let height = rows.len();
    let mut torso: Vec<_> = rows[height * 13 / 100..height * 58 / 100]
        .iter()
        .map(|row| row.coverage)
        .collect();
    torso.sort_unstable();
    // Solid coverage discounts thin weapons and the space between the arms.
    // A wide, solid torso generally indicates artwork already framed as a bust.
    if torso[torso.len() * 3 / 4] as usize * 100 >= height * 54 {
        return None;
    }

    let ratio = classic
        .and_then(|image| alpha_bounds(image, SOLID_ALPHA))
        .map_or(0.78, |b| b.width as f32 / b.height as f32)
        .clamp(0.72, 0.90);
    let min_height = (height * 35).div_ceil(100);
    let max_height = (height * 53).div_ceil(100);
    let (mut left, mut right) = (u32::MAX, 0);
    for (index, row) in rows.iter().take(max_height).enumerate() {
        left = left.min(row.left);
        right = right.max(row.right);
        let depth = index + 1;
        if depth >= min_height && right.saturating_sub(left) as f32 <= depth as f32 * ratio {
            return Some(depth as u32);
        }
    }
    Some(max_height as u32)
}

pub(crate) fn frame_portrait(
    image: RgbaImage,
    classic: Option<&RgbaImage>,
    height_pct: Option<u8>,
) -> RgbaImage {
    let Some(bounds) = alpha_bounds(&image, SOLID_ALPHA) else {
        return image;
    };
    if bounds.height < 32 || height_pct == Some(100) {
        return image;
    }
    let frame_height = if let Some(percent) = height_pct {
        (bounds.height * u32::from(percent)).div_ceil(100)
    } else {
        let rows = silhouette_rows(&image, &bounds);
        let Some(height) = suggested_height(&rows, classic) else {
            return image;
        };
        height
    };
    // Include any translucent pixels above the opaque silhouette. Keep all
    // horizontal detail and let the existing aspect-preserving fit center it.
    let top = alpha_bounds(&image, 1).map_or(bounds.top, |b| b.top);
    let end = bounds.top + frame_height;
    let mut crop = image::imageops::crop_imm(&image, 0, top, image.width(), end - top).to_image();

    let fade = (frame_height * 9 / 100).max(2);
    let height = crop.height();
    for (i, row) in crop.rows_mut().skip((height - fade) as usize).enumerate() {
        let remaining = fade - 1 - i as u32;
        for pixel in row {
            pixel[3] = ((u32::from(pixel[3]) * remaining + (fade - 1) / 2) / (fade - 1)) as u8;
        }
    }
    crop
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn fill(image: &mut RgbaImage, left: u32, top: u32, width: u32, height: u32) {
        for y in top..top + height {
            for x in left..left + width {
                image.put_pixel(x, y, Rgba([109, 71, 33, 255]));
            }
        }
    }

    #[test]
    fn full_body_keeps_head_native_pixels_and_transparency_in_padded_input() {
        let mut original = RgbaImage::new(220, 270);
        fill(&mut original, 92, 24, 32, 45);
        fill(&mut original, 71, 68, 80, 68);
        fill(&mut original, 75, 135, 23, 100);
        fill(&mut original, 124, 135, 23, 100);
        let stock = RgbaImage::from_pixel(84, 100, Rgba([109, 71, 33, 255]));
        let model = frame_portrait(original.clone(), Some(&stock), None);
        let b = alpha_bounds(&model, SOLID_ALPHA).unwrap();
        assert_eq!((b.top, b.width), (0, 80));
        assert!((85..=110).contains(&b.height));
        assert_eq!(model[(92, 0)], original[(92, 24)]);
        assert_eq!(model[(0, 34)][3], 0);
        assert!(model.rows().last().unwrap().all(|pixel| pixel[3] == 0));
        for (x, y, pixel) in model.enumerate_pixels().filter(|(_, _, px)| px[3] > 0) {
            assert_eq!(pixel.0[..3], original[(x, y + 24)].0[..3]);
            assert!(pixel[3] <= original[(x, y + 24)][3]);
        }
        assert_eq!(
            frame_portrait(original.clone(), Some(&stock), Some(100)),
            original
        );
    }

    #[test]
    fn existing_bust_passes_through_even_on_a_large_transparent_canvas() {
        let mut bust = RgbaImage::new(300, 400);
        fill(&mut bust, 109, 114, 53, 49);
        fill(&mut bust, 89, 160, 95, 78);
        assert_eq!(frame_portrait(bust.clone(), Some(&bust), None), bust);
    }
}
