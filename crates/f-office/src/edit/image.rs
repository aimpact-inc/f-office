//! The image file of the typed payload `inline` ([`Inline`](super::Inline)): its format by its
//! first bytes, never by its name, and its size at its own resolution by its header.

use std::fmt;

use f_office_docx::patch::ImageFile;
use f_office_paint::ImageFormat;
use f_office_units::scale::{EMUS_PER_INCH, TENTHS_OF_MM_PER_CM, TENTHS_OF_MM_PER_INCH};
use f_office_units::{Length, div_round_i128};

use super::EditLimits;
use f_office_paint::image_header::{
    DensityUnit, ImageHeader, gif_pixels, jpeg_header, png_header, webp_pixels,
};

/// The resolution of an image whose file gives none, in pixels per inch: the resolution of a
/// screen at a scale of 100 % in Windows, at which CSS also takes a pixel to be 1/96 inch.
const PIXELS_PER_INCH: u32 = 96;

/// One meter in tenths of a millimeter.
const TENTHS_OF_MM_PER_METER: i64 = 10_000;

/// Why a file is not an image that `inline` inserts. Each message names the fix.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// The file is larger than [`EditLimits::max_file_bytes`].
    TooLarge {
        /// The limit.
        limit: usize,
    },
    /// The file is of a format other than PNG, JPEG, GIF, WebP, and SVG, by its first bytes.
    Format(ImageFormat),
    /// The file's header does not read.
    Header,
    /// The image has no pixels, or a size at its resolution that is too large for a file.
    Size,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { limit } => write!(
                f,
                "the image file is larger than {limit} bytes: save it smaller"
            ),
            Self::Format(ImageFormat::Unknown) => f.write_str(
                "the image file is of no known format by its first bytes, and inline takes only PNG, JPEG, GIF, WebP, and SVG files: convert it to PNG",
            ),
            Self::Format(format) => write!(
                f,
                "the image file is a {format} file by its first bytes, and inline takes only PNG, JPEG, GIF, WebP, and SVG files: convert it to PNG"
            ),
            Self::Header => {
                f.write_str("the image file's header does not read: save the image again")
            }
            Self::Size => f.write_str(
                "the image has no pixels, or a size at its resolution that is too large for a file: save it with another size or resolution",
            ),
        }
    }
}

impl std::error::Error for ImageError {}

/// The image file `data` of an `inline`: a PNG, a JPEG, a GIF, a WebP or an SVG file by its
/// first bytes, with its size at the resolution that its header gives, or at 96 pixels per inch
/// when it gives none, as a GIF or a WebP file never does.
///
/// # Errors
///
/// Returns [`ImageError`] for a file beyond `limits`, of another format, whose header does not
/// read, or without a size.
pub fn image_file(data: Vec<u8>, limits: &EditLimits) -> Result<ImageFile, ImageError> {
    if data.len() > limits.max_file_bytes {
        return Err(ImageError::TooLarge {
            limit: limits.max_file_bytes,
        });
    }
    let format = ImageFormat::detect(&data);
    if format == ImageFormat::Svg {
        return svg_image_file(data);
    }
    if is_webp(&data) {
        let header = ImageHeader {
            pixels: webp_pixels(&data).ok_or(ImageError::Header)?,
            density: None,
        };
        let size = own_size(&header).ok_or(ImageError::Size)?;
        return ImageFile::new_webp(data, size).ok_or(ImageError::Size);
    }
    let header = match format {
        ImageFormat::Png => png_header(&data),
        ImageFormat::Jpeg => jpeg_header(&data),
        ImageFormat::Gif => gif_pixels(&data).map(|pixels| ImageHeader {
            pixels,
            density: None,
        }),
        other => return Err(ImageError::Format(other)),
    }
    .ok_or(ImageError::Header)?;
    let size = own_size(&header).ok_or(ImageError::Size)?;
    ImageFile::new(format, data, size).ok_or(ImageError::Size)
}

/// Whether `data` starts as a WebP file: a RIFF container of the form `WEBP`.
fn is_webp(data: &[u8]) -> bool {
    data.get(..4) == Some(b"RIFF") && data.get(8..12) == Some(b"WEBP")
}

/// Validates an SVG file, measures its natural viewport size at 96 DPI, and renders a bounded
/// PNG fallback so Word's dual-blip (`a:blip` PNG + `asvg:svgBlip` SVG) opens cleanly everywhere.
fn svg_image_file(data: Vec<u8>) -> Result<ImageFile, ImageError> {
    const FALLBACK_DPI: u32 = 192;
    const MAX_FALLBACK_SIDE: u32 = 2048;

    let info = f_office_svg::inspect(&data).map_err(|_| ImageError::Header)?;
    let (w_px, h_px) = info.pixels_rounded();
    let header = ImageHeader {
        pixels: (
            usize::try_from(w_px).ok().ok_or(ImageError::Size)?,
            usize::try_from(h_px).ok().ok_or(ImageError::Size)?,
        ),
        density: None,
    };
    let size = own_size(&header).ok_or(ImageError::Size)?;
    let frame = f_office_svg::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: size.0,
        height: size.1,
    };
    // The fallback leaves out what the player leaves out; the layout warns of it where it
    // draws the SVG image itself.
    let played = f_office_svg::play(&data, frame, &f_office_svg::PlayOptions::new())
        .map_err(|_| ImageError::Header)?;
    let items = flatten_svg_items(played.value);
    let page =
        f_office_paint::Page::new(size.0, size.1, f_office_paint::Orientation::Portrait, items);
    let max_side_px = w_px.max(h_px).max(1);
    let dpi = if max_side_px.saturating_mul(FALLBACK_DPI / PIXELS_PER_INCH) > MAX_FALLBACK_SIDE {
        (MAX_FALLBACK_SIDE.saturating_mul(PIXELS_PER_INCH) / max_side_px).max(1)
    } else {
        FALLBACK_DPI
    };
    let fonts = f_office_fonts::FontDb::new();
    let rendered =
        f_office_raster::render_page(&page, &fonts, dpi).map_err(|_| ImageError::Size)?;
    let pixmap = rendered.value;
    let img = image::RgbaImage::from_raw(pixmap.width(), pixmap.height(), pixmap.data().to_vec())
        .ok_or(ImageError::Size)?;
    let mut png_bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png_bytes, image::ImageFormat::Png)
        .map_err(|_| ImageError::Size)?;
    ImageFile::new_svg(data, png_bytes.into_inner(), size).ok_or(ImageError::Size)
}

fn flatten_svg_items(drawings: Vec<f_office_svg::Drawing>) -> Vec<f_office_paint::Item> {
    let mut out = Vec::with_capacity(drawings.len());
    for drawing in drawings {
        match drawing {
            f_office_svg::Drawing::Item(item) => out.push(item),
            f_office_svg::Drawing::Clipped(clipped) => {
                let items = flatten_svg_items(clipped.drawings);
                if !items.is_empty() {
                    out.push(f_office_paint::Item::Group(f_office_paint::Group {
                        items,
                        clip: Some(clipped.clip),
                        places: f_office_paint::GroupPlaces::Own,
                        opacity: f_office_paint::Opacity::FULL,
                    }));
                }
            }
            _ => {}
        }
    }
    out
}

/// The width and the height of the image of `header` at its resolution.
fn own_size(header: &ImageHeader) -> Option<(Length, Length)> {
    let (per_x, per_y, unit) =
        header
            .density
            .unwrap_or((PIXELS_PER_INCH, PIXELS_PER_INCH, DensityUnit::Inch));
    let unit = i128::from(match unit {
        DensityUnit::Inch => TENTHS_OF_MM_PER_INCH,
        DensityUnit::Centimeter => TENTHS_OF_MM_PER_CM,
        DensityUnit::Meter => TENTHS_OF_MM_PER_METER,
    });
    let length = |pixels: usize, per_unit: u32| {
        let emus = div_round_i128(
            i128::try_from(pixels).ok()? * i128::from(EMUS_PER_INCH) * unit,
            i128::from(TENTHS_OF_MM_PER_INCH) * i128::from(per_unit),
        );
        Length::from_emus(i64::try_from(emus).ok()?)
    };
    Some((
        length(header.pixels.0, per_x)?,
        length(header.pixels.1, per_y)?,
    ))
}

#[cfg(test)]
mod tests {
    use f_office_paint::ImageFormat;
    use f_office_units::Length;

    use super::{EditLimits, ImageError, image_file};

    /// A PNG file of `width` by `height` pixels with the chunk `phys` after its header, if
    /// given, each chunk with a CRC of zeros, which the reader does not check.
    fn png(width: u32, height: u32, phys: Option<(u32, u32)>) -> Vec<u8> {
        let mut file = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        file.extend_from_slice(&width.to_be_bytes());
        file.extend_from_slice(&height.to_be_bytes());
        file.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        if let Some((x, y)) = phys {
            file.extend_from_slice(b"\0\0\0\x09pHYs");
            file.extend_from_slice(&x.to_be_bytes());
            file.extend_from_slice(&y.to_be_bytes());
            file.extend_from_slice(&[1, 0, 0, 0, 0]);
        }
        file.extend_from_slice(b"\0\0\0\0IEND\0\0\0\0");
        file
    }

    fn inches(thousandths: i64) -> Length {
        Length::from_emus(914_400 * thousandths / 1_000).unwrap()
    }

    #[test]
    fn a_file_without_a_resolution_takes_96_pixels_per_inch() {
        let image = image_file(png(192, 96, None), &EditLimits::default()).unwrap();
        assert_eq!(image.format(), ImageFormat::Png);
        assert_eq!(image.size(), (inches(2_000), inches(1_000)));
    }

    #[test]
    fn a_file_takes_its_own_resolution() {
        // 11,811 pixels per meter are 300 pixels per inch, to the nearest whole one.
        let image = image_file(
            png(300, 600, Some((11_811, 11_811))),
            &EditLimits::default(),
        )
        .unwrap();
        let (width, height) = image.size();
        assert!((width.units() - inches(1_000).units()).abs() <= 100);
        assert!((height.units() - inches(2_000).units()).abs() <= 100);
    }

    #[test]
    fn the_format_comes_from_the_first_bytes() {
        let limits = EditLimits::default();
        assert_eq!(
            image_file(b"BM....".to_vec(), &limits),
            Err(ImageError::Format(ImageFormat::Bmp))
        );
        assert_eq!(
            image_file(b"not an image".to_vec(), &limits),
            Err(ImageError::Format(ImageFormat::Unknown))
        );
        assert_eq!(
            image_file(b"\x89PNG\r\n\x1a\n cut".to_vec(), &limits),
            Err(ImageError::Header)
        );
        assert_eq!(image_file(png(0, 10, None), &limits), Err(ImageError::Size));
    }

    /// A GIF file of `width` by `height` pixels: its signature and its logical screen
    /// descriptor, which hold its size.
    fn gif(width: u16, height: u16) -> Vec<u8> {
        let mut file = b"GIF89a".to_vec();
        file.extend_from_slice(&width.to_le_bytes());
        file.extend_from_slice(&height.to_le_bytes());
        file.extend_from_slice(&[0, 0, 0]);
        file
    }

    #[test]
    fn a_gif_file_takes_96_pixels_per_inch() {
        let image = image_file(gif(144, 48), &EditLimits::default()).unwrap();
        assert_eq!(image.format(), ImageFormat::Gif);
        assert_eq!(image.size(), (inches(1_500), inches(500)));
        assert_eq!(
            image_file(gif(0, 48), &EditLimits::default()),
            Err(ImageError::Header)
        );
    }

    /// A lossless WebP file of `width` by `height` pixels: a RIFF container with one `VP8L`
    /// chunk that holds only its header.
    fn webp(width: u32, height: u32) -> Vec<u8> {
        let bits = ((width - 1) | ((height - 1) << 14)).to_le_bytes();
        let mut file = b"RIFF\x16\0\0\0WEBPVP8L\x05\0\0\0\x2F".to_vec();
        file.extend_from_slice(&bits);
        file.push(0);
        file
    }

    #[test]
    fn a_webp_file_takes_96_pixels_per_inch_and_keeps_its_bytes() {
        let file = webp(96, 192);
        let image = image_file(file.clone(), &EditLimits::default()).unwrap();
        assert_eq!(image.format(), ImageFormat::Unknown);
        assert_eq!(image.data(), file.as_slice());
        assert_eq!(image.size(), (inches(1_000), inches(2_000)));
    }

    #[test]
    fn a_file_beyond_the_limit_is_refused() {
        let mut limits = EditLimits::default();
        limits.max_file_bytes = 10;
        assert_eq!(
            image_file(png(1, 1, None), &limits),
            Err(ImageError::TooLarge { limit: 10 })
        );
    }

    #[test]
    fn svg_file_builds_dual_svg_and_png_fallback_at_96_dpi() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 192 96" width="192" height="96">
            <rect x="0" y="0" width="192" height="96" fill="#1A73E8"/>
            <circle cx="96" cy="48" r="32" fill="#188038"/>
        </svg>"##;
        let image = image_file(svg.to_vec(), &EditLimits::default()).unwrap();
        assert_eq!(image.format(), ImageFormat::Svg);
        assert_eq!(image.svg_data(), Some(svg.as_slice()));
        assert_eq!(image.size(), (inches(2_000), inches(1_000)));
        assert_eq!(ImageFormat::detect(image.data()), ImageFormat::Png);

        assert_eq!(
            image_file(
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect".to_vec(),
                &EditLimits::default()
            ),
            Err(ImageError::Header)
        );
    }
}
