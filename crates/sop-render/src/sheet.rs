//! 预览图的二次加工：多视角拼成带字母的对照页，按区域裁出局部放大。
//! 只改像素，不改变 SolidCraft 截图和分析结果。

use std::io::Cursor;

use crate::RenderError;

const GAP: u32 = 12;
const MARGIN: u32 = 12;
const LABEL_SIZE: u32 = 27;
const BACKGROUND: [u8; 3] = [241, 245, 249];
/// 解码前先限制像素数，避免小压缩文件声明超大宽高后一次分配数 GB。
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 16_777_216;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;

pub(crate) struct Image {
    pub width: u32,
    pub height: u32,
    /// RGBA。
    pub pixels: Vec<u8>,
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Image, RenderError> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| RenderError::Image(format!("图片无法解码：{e}")))?;
    let header = reader.info();
    let pixels = u64::from(header.width)
        .checked_mul(u64::from(header.height))
        .ok_or_else(|| RenderError::Image("图片尺寸过大".into()))?;
    if header.width == 0
        || header.height == 0
        || header.width > MAX_SIDE
        || header.height > MAX_SIDE
        || pixels > MAX_PIXELS
    {
        return Err(RenderError::Image(format!(
            "图片尺寸 {}x{} 超出限制",
            header.width, header.height
        )));
    }
    let buffer_size = reader
        .output_buffer_size()
        .filter(|&size| size > 0 && size <= MAX_DECODED_BYTES)
        .ok_or_else(|| RenderError::Image("图片尺寸过大".into()))?;
    let mut buf = vec![0; buffer_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| RenderError::Image(format!("图片无法解码：{e}")))?;
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        other => {
            return Err(RenderError::Image(format!(
                "不支持的图片色彩类型：{other:?}"
            )));
        }
    };
    let count = (info.width as usize)
        .checked_mul(info.height as usize)
        .ok_or_else(|| RenderError::Image("图片尺寸过大".into()))?;
    let used = count
        .checked_mul(channels)
        .ok_or_else(|| RenderError::Image("图片尺寸过大".into()))?;
    let source = &buf[..used];
    let mut pixels = Vec::with_capacity(count * 4);
    for chunk in source.chunks_exact(channels) {
        match channels {
            4 => pixels.extend_from_slice(chunk),
            3 => pixels.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]),
            2 => pixels.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]),
            _ => pixels.extend_from_slice(&[chunk[0], chunk[0], chunk[0], 255]),
        }
    }
    Ok(Image {
        width: info.width,
        height: info.height,
        pixels,
    })
}

pub(crate) fn encode(width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| RenderError::Image(format!("图片无法编码：{e}")))?;
        writer
            .write_image_data(pixels)
            .map_err(|e| RenderError::Image(format!("图片无法编码：{e}")))?;
        writer
            .finish()
            .map_err(|e| RenderError::Image(format!("图片无法编码：{e}")))?;
    }
    Ok(out)
}

/// 把同一视角的若干张预览按行优先排成两列（单张仍是一列），每格左上角标上 A/B/C/D。
pub fn compose_grid(cells: &[&[u8]], keys: &[&str]) -> Result<Vec<u8>, RenderError> {
    if cells.is_empty() || cells.len() != keys.len() {
        return Err(RenderError::Image("预览拼图缺少图片或编号".into()));
    }
    let decoded = cells
        .iter()
        .map(|bytes| decode(bytes))
        .collect::<Result<Vec<_>, _>>()?;
    let cell_width = decoded.iter().map(|image| image.width).max().unwrap_or(1);
    let cell_height = decoded.iter().map(|image| image.height).max().unwrap_or(1);
    let columns = if decoded.len() == 1 { 1 } else { 2 };
    let rows = decoded.len().div_ceil(columns) as u32;
    let width = MARGIN * 2 + cell_width * columns as u32 + GAP * (columns as u32 - 1);
    let height = MARGIN * 2 + cell_height * rows + GAP * (rows - 1);
    let mut canvas = vec![0u8; width as usize * height as usize * 4];
    for pixel in canvas.as_chunks_mut::<4>().0 {
        pixel[..3].copy_from_slice(&BACKGROUND);
        pixel[3] = 255;
    }
    for (index, image) in decoded.iter().enumerate() {
        let column = (index % columns) as u32;
        let row = (index / columns) as u32;
        let left = MARGIN + column * (cell_width + GAP) + (cell_width - image.width) / 2;
        let top = MARGIN + row * (cell_height + GAP) + (cell_height - image.height) / 2;
        for y in 0..image.height {
            let src = y as usize * image.width as usize * 4;
            let dst = ((top + y) as usize * width as usize + left as usize) * 4;
            canvas[dst..dst + image.width as usize * 4]
                .copy_from_slice(&image.pixels[src..src + image.width as usize * 4]);
        }
        let label_size = LABEL_SIZE
            .min(image.width.saturating_sub(8))
            .min(image.height.saturating_sub(8));
        if label_size >= 9 {
            draw_label(
                &mut canvas,
                width,
                left + 8,
                top + 8,
                label_size,
                keys[index],
            );
        }
    }
    encode(width, height, &canvas)
}

/// 按像素范围裁出局部，用于放大核对标注、孔位和细小零件。
pub fn crop_png(
    bytes: &[u8],
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, RenderError> {
    let image = decode(bytes)?;
    let Some(right) = x.checked_add(width) else {
        return Err(RenderError::Image("裁剪范围超出图片".into()));
    };
    let Some(bottom) = y.checked_add(height) else {
        return Err(RenderError::Image("裁剪范围超出图片".into()));
    };
    if width == 0 || height == 0 || right > image.width || bottom > image.height {
        return Err(RenderError::Image(format!(
            "裁剪范围 ({x},{y},{width},{height}) 超出图片 {}x{}",
            image.width, image.height
        )));
    }
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for row in y..bottom {
        let start = (row as usize * image.width as usize + x as usize) * 4;
        pixels.extend_from_slice(&image.pixels[start..start + width as usize * 4]);
    }
    encode(width, height, &pixels)
}

/// 在孔轴投影处画白边红环，保留环内的原图像素。
pub fn mark_axis_png(bytes: &[u8], center: [u32; 2]) -> Result<Vec<u8>, RenderError> {
    let mut image = decode(bytes)?;
    draw_ring(&mut image, center, 32, 2)?;
    encode(image.width, image.height, &image.pixels)
}

/// 整件图用小环，返回被图边裁切的环数。
pub fn mark_axes_png(bytes: &[u8], centers: &[[u32; 2]]) -> Result<(Vec<u8>, usize), RenderError> {
    let mut image = decode(bytes)?;
    let mut clipped = 0;
    for &[cx, cy] in centers {
        // 相邻孔位尽量各占一半间距，避免红环盖住旁边的孔心。
        let radius = centers
            .iter()
            .filter(|&&other| other != [cx, cy])
            .map(|&[x, y]| cx.abs_diff(x).max(cy.abs_diff(y)) / 2)
            .min()
            .unwrap_or(12)
            .clamp(5, 12);
        if draw_ring(&mut image, [cx, cy], radius, 1)? {
            clipped += 1;
        }
    }
    Ok((encode(image.width, image.height, &image.pixels)?, clipped))
}

/// 在孔轴投影中心绘制传入的编号（1 到 999），拒绝裁切或相互遮挡的徽标。
pub fn number_axes_png(bytes: &[u8], labels: &[(usize, [u32; 2])]) -> Result<Vec<u8>, RenderError> {
    let mut image = decode(bytes)?;
    let mut badges = Vec::new();
    for &(number, [cx, cy]) in labels {
        if !(1..=999).contains(&number) {
            return Err(RenderError::Invalid(format!(
                "孔位编号 {number} 不在 1 到 999 之间"
            )));
        }
        let digits = number.to_string();
        // 每字宽 10 像素，字距 2 像素，左右各留 4 像素（含白边）。
        let half_width = 6 * digits.len() as u32 + 3;
        if cx < half_width
            || cy < 12
            || cx.saturating_add(half_width) > image.width
            || cy.saturating_add(12) > image.height
        {
            return Err(RenderError::Image(format!("孔位编号 {number} 超出图片")));
        }
        if badges
            .iter()
            .any(|&(x, y, half)| cx.abs_diff(x) < half_width + half && cy.abs_diff(y) < 24)
        {
            return Err(RenderError::Image(format!(
                "孔位编号 {number} 与其他编号重叠"
            )));
        }
        badges.push((cx, cy, half_width));

        let background = if number == 1 {
            [0, 105, 102, 255]
        } else {
            [15, 39, 75, 255]
        };
        let left = cx - half_width;
        let top = cy - 12;
        for y in 0..24 {
            for x in 0..2 * half_width {
                let color = if (2..22).contains(&y) && (2..2 * half_width - 2).contains(&x) {
                    background
                } else {
                    [255; 4]
                };
                let dst = (((top + y) * image.width + left + x) * 4) as usize;
                image.pixels[dst..dst + 4].copy_from_slice(&color);
            }
        }
        for (index, digit) in digits.bytes().enumerate() {
            draw_glyph(
                &mut image.pixels,
                image.width,
                left as usize + 4 + index * 12,
                top as usize + 5,
                2,
                DIGITS[(digit - b'0') as usize],
                [255; 4],
            );
        }
    }
    encode(image.width, image.height, &image.pixels)
}

fn draw_ring(
    image: &mut Image,
    [cx, cy]: [u32; 2],
    radius: u32,
    stroke: u32,
) -> Result<bool, RenderError> {
    if cx >= image.width || cy >= image.height {
        return Err(RenderError::Image("孔轴投影超出图片".into()));
    }
    let red = (radius - stroke).pow(2)..(radius + stroke).pow(2);
    let outer = radius + 2 * stroke;
    let rim = (radius - 2 * stroke).pow(2)..outer.pow(2);
    let reach = outer - 1;
    for y in cy.saturating_sub(reach)..=(cy + reach).min(image.height - 1) {
        for x in cx.saturating_sub(reach)..=(cx + reach).min(image.width - 1) {
            let distance_sq = x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2);
            let color = if red.contains(&distance_sq) {
                [220, 20, 38, 255]
            } else if rim.contains(&distance_sq) {
                [255; 4]
            } else {
                continue;
            };
            let start = ((y * image.width + x) * 4) as usize;
            image.pixels[start..start + 4].copy_from_slice(&color);
        }
    }
    Ok(cx < reach || cy < reach || cx + reach >= image.width || cy + reach >= image.height)
}

fn draw_label(canvas: &mut [u8], width: u32, x: u32, y: u32, size: u32, key: &str) {
    let glyph = key.chars().next().and_then(letter).unwrap_or([0x1F; 7]);
    let size = size as usize;
    for py in 0..size {
        for px in 0..size {
            let dst = ((y as usize + py) * width as usize + (x as usize + px)) * 4;
            canvas[dst..dst + 4].copy_from_slice(&[24, 24, 27, 255]);
        }
    }
    let scale = (size / 9).max(1);
    let (glyph_w, glyph_h) = (5 * scale, 7 * scale);
    let left = x as usize + (size - glyph_w) / 2;
    let top = y as usize + (size - glyph_h) / 2;
    draw_glyph(canvas, width, left, top, scale, glyph, [255; 4]);
}

pub(crate) fn draw_glyph(
    canvas: &mut [u8],
    width: u32,
    left: usize,
    top: usize,
    scale: usize,
    glyph: [u8; 7],
    ink: [u8; 4],
) {
    for (row, bits) in glyph.iter().enumerate() {
        for col in 0..5 {
            if bits & (1 << (4 - col)) == 0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let px = left + col * scale + dx;
                    let py = top + row * scale + dy;
                    let dst = (py * width as usize + px) * 4;
                    canvas[dst..dst + 4].copy_from_slice(&ink);
                }
            }
        }
    }
}

pub(crate) const DIGITS: [[u8; 7]; 10] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    [0x1F, 0x10, 0x10, 0x1E, 0x01, 0x01, 0x1E],
    [0x0E, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x0E],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
];

fn letter(c: char) -> Option<[u8; 7]> {
    Some(match c {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Result<Vec<u8>, RenderError> {
        let pixels = vec![rgba; width as usize * height as usize]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        encode(width, height, &pixels)
    }

    fn rgba(bytes: &[u8]) -> Result<Image, RenderError> {
        decode(bytes)
    }

    #[test]
    fn grid_places_cells_in_order_and_draws_labels() -> TestResult {
        let a = solid(80, 60, [255, 0, 0, 255])?;
        let b = solid(80, 60, [0, 0, 255, 255])?;
        let grid = compose_grid(&[&a, &b], &["A", "B"])?;
        let image = rgba(&grid)?;
        assert_eq!(
            (image.width, image.height),
            (MARGIN * 2 + 160 + GAP, MARGIN * 2 + 60)
        );
        let at = |x: u32, y: u32| {
            let start = (y as usize * image.width as usize + x as usize) * 4;
            [
                image.pixels[start],
                image.pixels[start + 1],
                image.pixels[start + 2],
            ]
        };
        assert_eq!(at(MARGIN + 60, MARGIN + 50), [255, 0, 0]);
        assert_eq!(at(MARGIN + 80 + GAP + 60, MARGIN + 50), [0, 0, 255]);
        assert_eq!(at(MARGIN + 8 + 1, MARGIN + 8 + 1), [24, 24, 27]);
        assert_eq!(at(MARGIN + 8 + 27, MARGIN + 8 + 27), [255, 0, 0]);
        assert_eq!(at(MARGIN + 8 + 13, MARGIN + 8 + 4), [255, 255, 255]);
        Ok(())
    }

    #[test]
    fn grid_handles_three_cells_in_two_rows() -> TestResult {
        let a = solid(20, 20, [1, 2, 3, 255])?;
        let grid = compose_grid(&[&a, &a, &a], &["A", "B", "C"])?;
        let image = rgba(&grid)?;
        assert_eq!(
            (image.width, image.height),
            (MARGIN * 2 + 40 + GAP, MARGIN * 2 + 40 + GAP)
        );
        Ok(())
    }

    #[test]
    fn crop_returns_requested_region_and_rejects_overflow() -> TestResult {
        let mut pixels = Vec::new();
        for y in 0..4u8 {
            for x in 0..4u8 {
                pixels.extend_from_slice(&[x * 10, y * 10, 1, 255]);
            }
        }
        let source = encode(4, 4, &pixels)?;
        let cropped = rgba(&crop_png(&source, 1, 2, 2, 2)?)?;
        assert_eq!((cropped.width, cropped.height), (2, 2));
        assert_eq!(&cropped.pixels[0..4], &[10, 20, 1, 255]);
        let last = cropped.pixels.len() - 4;
        assert_eq!(&cropped.pixels[last..], &[20, 30, 1, 255]);
        for (x, y, w, h) in [
            (0, 0, 5, 4),
            (4, 0, 1, 1),
            (0, 0, 0, 1),
            (u32::MAX, 0, 1, 1),
        ] {
            assert!(crop_png(&source, x, y, w, h).is_err(), "{x},{y},{w},{h}");
        }
        Ok(())
    }

    #[test]
    fn number_axes_centers_supplied_digits_and_highlights_one() -> TestResult {
        let source = solid(112, 64, [0, 0, 0, 255])?;
        let image = rgba(&number_axes_png(
            &source,
            &[(127, [32, 32]), (1, [80, 32])],
        )?)?;
        let at = |x: usize, y: usize| image.pixels.as_chunks::<4>().0[y * 112 + x];
        let first_row: String = (15..49)
            .step_by(2)
            .map(|x| if at(x, 25) == [255; 4] { '#' } else { '.' })
            .collect();
        assert_eq!(first_row, "..#....###..#####");
        assert_eq!(at(11, 32), [255; 4]);
        assert_eq!(at(32, 23), [15, 39, 75, 255]);
        assert_eq!(at(80, 23), [0, 105, 102, 255]);
        Ok(())
    }

    #[test]
    fn number_axes_rejects_overlap_clipping_and_invalid_numbers() -> TestResult {
        let source = solid(96, 64, [0, 0, 0, 255])?;
        assert!(number_axes_png(&source, &[(999, [32, 32]), (1, [61, 32])]).is_err());
        assert!(number_axes_png(&source, &[(999, [20, 32])]).is_err());
        for number in [0, 1000] {
            assert!(number_axes_png(&source, &[(number, [32, 32])]).is_err());
        }
        Ok(())
    }

    #[test]
    fn compose_rejects_empty_input() -> TestResult {
        assert!(compose_grid(&[], &[]).is_err());
        let a = solid(4, 4, [0, 0, 0, 255])?;
        assert!(compose_grid(&[&a], &[]).is_err());
        Ok(())
    }

    #[test]
    fn decode_rejects_oversized_dimensions_before_allocating() -> TestResult {
        let wide = solid(MAX_SIDE + 1, 1, [0, 0, 0, 255])?;
        let error = crop_png(&wide, 0, 0, 1, 1)
            .err()
            .ok_or("应拒绝超尺寸图片")?;
        assert!(error.to_string().contains("超出限制"), "{error}");
        Ok(())
    }
}
