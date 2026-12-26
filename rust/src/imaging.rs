use image::{DynamicImage, ImageFormat, ImageReader, Rgba, RgbaImage};
use std::{
    io::{Cursor, Write},
    path::Path,
};

pub const MAX_PIXELS: u64 = 40_000_000;
pub const MAX_EDGE: u32 = 24_000;
pub const MAX_BYTES: u64 = 128 * 1024 * 1024;
pub type Result<T> = std::result::Result<T, String>;

pub fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0
        || height == 0
        || width > MAX_EDGE
        || height > MAX_EDGE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("Images must fit within 40 megapixels and 24,000 pixels per side.".into());
    }
    Ok(())
}

fn decode<R: std::io::BufRead + std::io::Seek>(stream: R) -> Result<RgbaImage> {
    let mut reader = ImageReader::new(stream)
        .with_guessed_format()
        .map_err(message)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(message)?;
    use image::ImageDecoder;
    let (width, height) = decoder.dimensions();
    check_size(width, height)?;
    let orientation = decoder.orientation().ok();
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(message)?;
    // The decoder applies no orientation on its own.
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    Ok(decoded.into_rgba8())
}

pub fn open(path: &Path) -> Result<RgbaImage> {
    let file = std::fs::File::open(path).map_err(message)?;
    let metadata = file.metadata().map_err(message)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("Use a regular image file under 128 MiB.".into());
    }
    decode(std::io::BufReader::new(file))
}

pub fn from_bytes(bytes: &[u8]) -> Result<RgbaImage> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The clipboard image exceeds 128 MiB.".into());
    }
    decode(Cursor::new(bytes))
}

pub fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(message)?;
    Ok(bytes)
}

pub fn save(image: &RgbaImage, path: &Path, format: ImageFormat, replace: bool) -> Result<()> {
    let parent = path.parent().ok_or("Choose a destination folder.")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(message)?;
    use image::ImageEncoder;
    match format {
        ImageFormat::Png => image::codecs::png::PngEncoder::new(&mut temporary)
            .write_image(
                image,
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(message)?,
        ImageFormat::Jpeg => {
            let mut rgb = Vec::with_capacity(image.width() as usize * image.height() as usize * 3);
            for pixel in image.pixels().copied() {
                rgb.extend_from_slice(&over_white(pixel));
            }
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut temporary, 90)
                .encode(
                    &rgb,
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(message)?;
        }
        ImageFormat::Tiff => image::codecs::tiff::TiffEncoder::new(&mut temporary)
            .write_image(
                image,
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(message)?,
        _ => return Err("Select PNG, JPEG, or TIFF.".into()),
    }
    temporary.flush().map_err(message)?;
    if replace {
        temporary.persist(path).map_err(message)?;
    } else {
        temporary.persist_noclobber(path).map_err(message)?;
    }
    Ok(())
}

pub fn over_white(Rgba([red, green, blue, alpha]): Rgba<u8>) -> [u8; 3] {
    let alpha = u16::from(alpha);
    [red, green, blue]
        .map(|channel| ((u16::from(channel) * alpha + 255 * (255 - alpha)) / 255) as u8)
}

pub fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

const SAMPLE_WIDTH: usize = 32;

fn signature(image: &RgbaImage) -> Vec<u8> {
    let height = image.height();
    let small = image::imageops::resize(
        image,
        SAMPLE_WIDTH as u32,
        height,
        image::imageops::FilterType::Triangle,
    );
    small
        .pixels()
        .map(|pixel| {
            ((u32::from(pixel[0]) * 54 + u32::from(pixel[1]) * 183 + u32::from(pixel[2]) * 19) >> 8)
                as u8
        })
        .collect()
}

fn overlap(first: &[u8], second: &[u8]) -> Result<u32> {
    let first_height = first.len() / SAMPLE_WIDTH;
    let maximum = first_height.min(second.len() / SAMPLE_WIDTH);
    let mut best = (0, f64::INFINITY);
    for rows in 36.min(maximum)..=maximum {
        let step = (rows / 60).max(1);
        let mut sum = 0_u64;
        let mut count = 0;
        for row in (0..rows).step_by(step) {
            let a = (first_height - rows + row) * SAMPLE_WIDTH;
            let b = row * SAMPLE_WIDTH;
            sum += first[a..a + SAMPLE_WIDTH]
                .iter()
                .zip(&second[b..b + SAMPLE_WIDTH])
                .map(|(&left, &right)| u64::from(left.abs_diff(right)))
                .sum::<u64>();
            count += SAMPLE_WIDTH;
        }
        let score = sum as f64 / count as f64 + 6.0 / (rows as f64).sqrt();
        if score < best.1 {
            best = (rows, score);
        }
    }
    if best.1 >= 7.0 {
        return Err("Could not match overlapping rows. Check file order and overlap.".into());
    }
    Ok(best.0 as u32)
}

pub fn stitch(paths: &[std::path::PathBuf]) -> Result<RgbaImage> {
    if !(2..=32).contains(&paths.len()) {
        return Err("Choose 2–32 overlapping screenshots.".into());
    }
    let mut placements = Vec::new();
    let mut previous = Vec::new();
    let mut width = 0;
    let mut height = 0_u32;
    for path in paths {
        let image = open(path)?;
        if placements.is_empty() {
            width = image.width();
        }
        if image.width() != width {
            return Err("The screenshots must have equal pixel widths.".into());
        }
        let next = signature(&image);
        let shared = if previous.is_empty() {
            0
        } else {
            overlap(&previous, &next)?
        };
        height = height
            .checked_add(image.height() - shared)
            .ok_or("The stitched image is too large.")?;
        check_size(width, height)?;
        placements.push((path, image.height(), shared));
        previous = next;
    }
    let mut output = RgbaImage::new(width, height);
    let mut y = 0;
    for (path, expected_height, shared) in placements {
        let image = open(path)?;
        if image.dimensions() != (width, expected_height) {
            return Err("An input changed while stitching.".into());
        }
        let rows = image.height() - shared;
        if rows > 0 {
            let offset = width as usize * shared as usize * 4;
            let start = width as usize * y as usize * 4;
            let length = width as usize * rows as usize * 4;
            output.as_flat_samples_mut().samples[start..start + length]
                .copy_from_slice(&image.as_raw()[offset..]);
            y += rows;
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_exports_do_not_reveal_transparent_colors() {
        assert_eq!(over_white(Rgba([16, 94, 171, 0])), [255, 255, 255]);
        assert_eq!(over_white(Rgba([16, 94, 171, 255])), [16, 94, 171]);
        assert_eq!(over_white(Rgba([0, 128, 255, 128])), [127, 191, 255]);
    }

    #[test]
    fn bounds_and_import_round_trip() {
        assert!(check_size(u32::MAX, u32::MAX).is_err());
        assert!(check_size(24_001, 1).is_err());
        assert!(check_size(10_000, 10_000).is_err());
        assert!(from_bytes(b"invalid").is_err());
        let image = RgbaImage::from_pixel(16, 12, Rgba([33, 99, 231, 128]));
        assert_eq!(from_bytes(&png(&image).unwrap()).unwrap(), image);
        let directory = tempfile::tempdir().unwrap();
        for (name, format) in [
            ("png", ImageFormat::Png),
            ("jpg", ImageFormat::Jpeg),
            ("tiff", ImageFormat::Tiff),
        ] {
            let path = directory.path().join(name);
            save(&image, &path, format, false).unwrap();
            assert_eq!(open(&path).unwrap().dimensions(), (16, 12));
            assert!(save(&image, &path, format, false).is_err());
            save(&image, &path, format, true).unwrap();
        }
    }

    #[test]
    fn stitches_original_rows() {
        let mut random = 25_u32;
        let source = RgbaImage::from_fn(96, 145, |_, _| {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            let value = (random >> 24) as u8;
            Rgba([value, value, value, 255])
        });
        let directory = tempfile::tempdir().unwrap();
        let mut inputs = Vec::new();
        for start in [0, 45] {
            let path = directory.path().join(format!("{start}.png"));
            let piece = image::imageops::crop_imm(&source, 0, start, 96, 100).to_image();
            save(&piece, &path, ImageFormat::Png, false).unwrap();
            inputs.push(path);
        }
        assert_eq!(stitch(&inputs).unwrap(), source);
    }
}
