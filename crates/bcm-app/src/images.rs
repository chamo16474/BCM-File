// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Makes changed copies of pictures. The originals always stay.

use std::fs::File;
use std::io::{BufReader, BufWriter, Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

use bcm_ops::Control;
use bcm_ops::items::{move_to_free_name, part_name};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::picture::read_limited;

/// Enough for a picture of 200 megapixels.
const MOST_MEMORY: u64 = 1 << 30;

/// The choices of the dialog, with the usual ending.
pub const FORMATS: [(&str, Option<ImageFormat>); 7] = [
    ("Same", None),
    ("JPEG", Some(ImageFormat::Jpeg)),
    ("PNG", Some(ImageFormat::Png)),
    ("WebP", Some(ImageFormat::WebP)),
    ("BMP", Some(ImageFormat::Bmp)),
    ("TIFF", Some(ImageFormat::Tiff)),
    ("GIF", Some(ImageFormat::Gif)),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    No,
    Right,
    Half,
    Left,
}

impl Turn {
    pub const ALL: [(&str, Self); 4] = [
        ("No", Self::No),
        ("Right", Self::Right),
        ("Upside down", Self::Half),
        ("Left", Self::Left),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// `None` keeps the format where that can be written.
    pub format: Option<ImageFormat>,
    /// The longer side is at most this many pixels. Pictures are never enlarged.
    pub longest: Option<u32>,
    pub turn: Turn,
    /// For JPEG, from 1 to 100.
    pub quality: u8,
}

fn bad(error: image::ImageError) -> Error {
    match error {
        image::ImageError::IoError(error) => error,
        error => Error::new(ErrorKind::InvalidData, error.to_string()),
    }
}

/// Writes a changed copy beside the picture. `None` if it was cancelled.
pub fn copy_changed(path: &Path, change: Change, control: &Control) -> Result<Option<PathBuf>> {
    let mut reader = ImageReader::new(BufReader::new(File::open(path)?)).with_guessed_format()?;
    let format = change.format.or(reader.format());
    let format = format.filter(|f| FORMATS.iter().any(|(_, known)| *known == Some(*f)));
    let format = format.unwrap_or(ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let orientation = decoder.orientation().map_err(bad)?;
    let colors = decoder.icc_profile().map_err(bad)?;
    let mut picture = read_limited(decoder, MOST_MEMORY).map_err(bad)?;
    // The copy stands upright by itself, without a note in the file.
    picture.apply_orientation(orientation);
    if control.is_cancelled() {
        return Ok(None);
    }
    if let Some(longest) = change.longest
        && picture.width().max(picture.height()) > longest
    {
        picture = picture.resize(longest, longest, FilterType::Lanczos3);
    }
    picture = match change.turn {
        Turn::No => picture,
        Turn::Right => picture.rotate90(),
        Turn::Half => picture.rotate180(),
        Turn::Left => picture.rotate270(),
    };

    let folder = path.parent().unwrap_or(path);
    let temporary = folder.join(part_name('i'));
    let written = (|| {
        let mut to = BufWriter::new(File::create_new(&temporary)?);
        write(&picture, format, change.quality, colors, &mut to)?;
        to.flush()?;
        to.get_ref().sync_all()
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    let stem = path.file_stem().unwrap_or_default().to_owned();
    let mut name = stem;
    name.push(".");
    name.push(ending(path, format));
    let made = move_to_free_name(&temporary, folder, &name).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        Error::other(error.to_string())
    })?;
    Ok(Some(made))
}

/// Keeps an ending that fits the format, such as `.jpeg`.
fn ending(path: &Path, format: ImageFormat) -> String {
    let own = path.extension().and_then(|ending| ending.to_str());
    match own {
        Some(own) if ImageFormat::from_extension(own) == Some(format) => own.to_owned(),
        _ => format.extensions_str()[0].to_owned(),
    }
}

fn write(
    picture: &DynamicImage,
    format: ImageFormat,
    quality: u8,
    colors: Option<Vec<u8>>,
    to: &mut BufWriter<File>,
) -> Result<()> {
    use image::ImageEncoder as _;
    if format == ImageFormat::Jpeg {
        // JPEG has no transparency, so it is laid on white.
        let mut flat = picture.to_rgba8();
        for pixel in flat.pixels_mut() {
            let alpha = u32::from(pixel.0[3]);
            for color in &mut pixel.0[..3] {
                *color = ((u32::from(*color) * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
        }
        let flat = DynamicImage::ImageRgba8(flat).to_rgb8();
        let mut encoder = JpegEncoder::new_with_quality(to, quality.clamp(1, 100));
        if let Some(colors) = colors {
            // Without the color profile, photos of some phones look pale.
            let _ = encoder.set_icc_profile(colors);
        }
        return encoder
            .write_image(
                flat.as_raw(),
                flat.width(),
                flat.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(bad);
    }
    // These formats take only 8 bits per color.
    let simple = matches!(
        format,
        ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Gif
    );
    let result = if simple {
        DynamicImage::ImageRgba8(picture.to_rgba8()).write_to(to, format)
    } else {
        picture.write_to(to, format)
    };
    result.map_err(bad)
}

#[cfg(test)]
mod tests {
    use image::{GenericImageView as _, Rgba, RgbaImage};

    use super::*;

    #[test]
    fn copies_are_converted_resized_and_turned() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("සූර්යා.png");
        // Red on the left, transparent on the right.
        let picture = RgbaImage::from_fn(200, 100, |x, _| match x {
            0..100 => Rgba([255, 0, 0, 255]),
            _ => Rgba([0, 0, 0, 0]),
        });
        picture.save(&file).unwrap();
        let none = Control::default();
        let make = |change| copy_changed(&file, change, &none).unwrap().unwrap();
        for (name, format) in &FORMATS[1..] {
            let made = make(Change {
                format: *format,
                longest: Some(50),
                turn: Turn::Right,
                quality: 90,
            });
            let read = ImageReader::open(&made)
                .unwrap()
                .with_guessed_format()
                .unwrap();
            assert_eq!(read.format(), *format, "{name}");
            let read = read.decode().unwrap();
            assert_eq!(read.dimensions(), (25, 50), "{name}");
            // The left side is on top now.
            let top = read.get_pixel(12, 5).0;
            assert!(top[0] > 230 && top[1] < 30, "{name}: {top:?}");
        }
        let jpeg = folder.path().join("සූර්යා.jpg");
        let below = image::open(jpeg).unwrap().get_pixel(12, 45).0;
        assert!(below.iter().all(|value| *value > 230), "{below:?}");
        // The name is taken by the original, and nothing is enlarged.
        let same = make(Change {
            longest: Some(5000),
            ..Default::default()
        });
        assert_eq!(same, folder.path().join("සූර්යා (3).png"));
        assert_eq!(image::open(same).unwrap().dimensions(), (200, 100));
        std::fs::write(folder.path().join("bad.png"), "no picture").unwrap();
        let bad = copy_changed(&folder.path().join("bad.png"), Change::default(), &none);
        assert!(bad.is_err());
    }
}
