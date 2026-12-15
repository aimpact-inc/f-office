//! The natural size of an inline VML picture's image, and the size and the room that the
//! picture takes from it when the reader's VML sizes give it scale steps; and the size and the
//! room that the preview of an embedded object takes from the object's original size.

use std::num::NonZeroU16;

use f_office_paint::image_header::{
    DensityUnit, ImageHeader, bmp_pixels, gif_pixels, jpeg_header, png_header, tiff_pixels,
};
use f_office_paint::{Image, ImageFormat};
use f_office_units::scale::{
    DRAWING_WHOLE, TENTHS_OF_MM_PER_CM, TENTHS_OF_MM_PER_INCH, TENTHS_OF_MM_PER_M, TWIPS_PER_INCH,
};
use f_office_units::{Length, div_round_i128};

use super::{FillAspect, Picture};
use crate::params::VML_PICTURE_PIXELS_PER_INCH;

/// Adjusts a VML `<v:fill type="frame"/>` picture's crop (`aspect="atLeast"`) or centered frame
/// (`aspect="atMost"`) against its attached image's natural aspect ratio. Resets `fill_aspect` to
/// [`FillAspect::Ignore`] so repeated calls are idempotent.
pub(super) fn fit_fill_aspect(picture: &mut Picture) {
    let aspect = std::mem::take(&mut picture.fill_aspect);
    if aspect == FillAspect::Ignore {
        return;
    }
    let Some((nat_w, nat_h)) = picture.image.as_ref().and_then(bullet_natural_size) else {
        return;
    };
    let (w, h) = (picture.width.units(), picture.height.units());
    let (nw, nh) = (nat_w.units(), nat_h.units());
    if w <= 0 || h <= 0 || nw <= 0 || nh <= 0 {
        return;
    }
    let (w_nh, h_nw) = (
        i128::from(w) * i128::from(nh),
        i128::from(h) * i128::from(nw),
    );
    match aspect {
        FillAspect::Ignore => {}
        FillAspect::AtLeast => fit_at_least(picture, w_nh, h_nw),
        FillAspect::AtMost => fit_at_most(picture, (w_nh, h_nw), (nw, nh)),
    }
}

/// Computes the symmetric edge crop in `DRAWING_WHOLE` units for `aspect="atLeast"`, returning
/// `None` when the ratio leaves no positive cropped area.
fn cover_crop_share(larger: i128, smaller: i128) -> Option<i64> {
    let cut = div_round_i128((larger - smaller) * i128::from(DRAWING_WHOLE), 2 * larger);
    i64::try_from(cut)
        .ok()
        .filter(|&c| c > 0 && c * 2 < DRAWING_WHOLE)
}

/// Crops `picture` symmetrically on its overhanging axis to cover its frame (`aspect="atLeast"`).
fn fit_at_least(picture: &mut Picture, w_nh: i128, h_nw: i128) {
    if w_nh > h_nw {
        if let Some(cut) = cover_crop_share(w_nh, h_nw) {
            picture.crop.top = cut;
            picture.crop.bottom = cut;
        }
    } else if h_nw > w_nh
        && let Some(cut) = cover_crop_share(h_nw, w_nh)
    {
        picture.crop.left = cut;
        picture.crop.right = cut;
    }
}

/// Shrinks and centers `picture` along one axis to fit inside its frame (`aspect="atMost"`).
fn fit_axis(offset: &mut Length, span: &mut Length, numerator: i128, denominator: i64) {
    if let Ok(fit) = i64::try_from(div_round_i128(numerator, i128::from(denominator))) {
        let fit = Length::from_units(fit);
        if fit > Length::ZERO && fit < *span {
            *offset += (*span - fit).div_round(2);
            *span = fit;
        }
    }
}

/// Shrinks and centers `picture` inside its frame preserving natural aspect (`aspect="atMost"`).
fn fit_at_most(picture: &mut Picture, (w_nh, h_nw): (i128, i128), (nw, nh): (i64, i64)) {
    if w_nh > h_nw {
        fit_axis(&mut picture.left, &mut picture.width, h_nw, nh);
    } else if h_nw > w_nh {
        fit_axis(&mut picture.top, &mut picture.height, w_nh, nw);
    }
}

/// Gives a picture with scale steps (`Picture::scale_steps`) whose image has a natural size
/// ([`natural_size`]) a size from it, as [`scale_to`] does. Any other picture keeps its size.
pub(super) fn scale_to_image(picture: &mut Picture, room: (&mut Length, &mut Length)) {
    let Some(steps) = picture.scale_steps else {
        return;
    };
    let Some(natural) = picture.image.as_ref().and_then(natural_size) else {
        return;
    };
    scale_to(picture, room, natural, steps);
}

/// Gives the preview of an embedded object a size from its object's original size `original`,
/// across and down, in whole `steps` of a whole, as [`scale_to`] does.
pub(crate) fn scale_to_original(
    picture: &mut Picture,
    room: (&mut Length, &mut Length),
    original: (Length, Length),
    steps: NonZeroU16,
) {
    scale_to(picture, room, original, steps);
}

/// Gives a picture whose axes are not swapped or tilted (`0°`, `180°`, or axis-aligned flips)
/// `base` times a scale in whole `steps` of a whole, a half up, of its size in the nearest twip,
/// across and down ([`scaled`]): as the room of its object on its line, `room`, and as its drawn
/// size, whose image then lies on the device's dots (`Picture::on_device_dots`). Cropped pictures
/// scale against the same uncropped `base`. A quarter-turned or tilted picture, and a base of no
/// length, keep the size.
fn scale_to(
    picture: &mut Picture,
    (width, height): (&mut Length, &mut Length),
    (across, down): (Length, Length),
    steps: NonZeroU16,
) {
    if picture
        .turn
        .is_some_and(|turn| turn.yx != 0 || turn.xy != 0)
    {
        return;
    }
    let (Some(scaled_width), Some(scaled_height)) = (
        scaled(*width, across, steps.get()),
        scaled(*height, down, steps.get()),
    ) else {
        return;
    };
    (*width, *height) = (scaled_width, scaled_height);
    (picture.width, picture.height) = (scaled_width, scaled_height);
    picture.on_device_dots = true;
}

/// Runs a header parser on a lazy prefix first, falling back to full image bytes only when the
/// prefix was truncated before the header marker (for example a JPEG with large EXIF metadata).
fn parse_header<T>(image: &Image, parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    if let Some(prefix) = image.load_prefix(crate::params::IMAGE_HEADER_PREFIX_BYTES)
        && let Some(parsed) = parse(&prefix)
    {
        return Some(parsed);
    }
    if image.data.is_lazy() {
        let full = image.load_bytes()?;
        return parse(&full);
    }
    None
}

/// The natural size `(width, height)` of a picture bullet's `image` (in twips, at its header
/// density or `VML_PICTURE_PIXELS_PER_INCH` = 96 dpi, or its EMF frame size), or `None` when
/// the format is unsupported or the header does not read.
pub(crate) fn bullet_natural_size(image: &Image) -> Option<(Length, Length)> {
    if let Some(size) = natural_size(image) {
        return Some(size);
    }
    if image.format == ImageFormat::Tiff {
        let (w, h) = parse_header(image, tiff_pixels)?;
        return Some((pixel_side(w, None)?, pixel_side(h, None)?));
    }
    None
}

/// The natural size of `image`, across and down, each in the nearest twip, a half up: a PNG or
/// JPEG image's pixels at the density of its header, or at `VML_PICTURE_PIXELS_PER_INCH` when it
/// gives none; a GIF or BMP image's pixels at `VML_PICTURE_PIXELS_PER_INCH`; an SVG image's
/// rounded pixel size at `VML_PICTURE_PIXELS_PER_INCH`; and an EMF image's frame. Another format,
/// a WMF image among them, has none.
fn natural_size(image: &Image) -> Option<(Length, Length)> {
    let header = match image.format {
        ImageFormat::Png => parse_header(image, |bytes| {
            let full = !image.data.is_lazy()
                || f_office_paint::image_header::png_header_complete(bytes)
                || bytes.len() < crate::params::IMAGE_HEADER_PREFIX_BYTES;
            full.then(|| png_header(bytes)).flatten()
        })?,
        ImageFormat::Jpeg => parse_header(image, jpeg_header)?,
        ImageFormat::Gif => ImageHeader {
            pixels: parse_header(image, gif_pixels)?,
            density: None,
        },
        ImageFormat::Bmp => ImageHeader {
            pixels: parse_header(image, bmp_pixels)?,
            density: None,
        },
        ImageFormat::Svg => {
            let bytes = image.load_bytes()?;
            let (w_px, h_px) = f_office_svg::inspect(&bytes).ok()?.pixels_rounded();
            let w = usize::try_from(w_px).ok()?;
            let h = usize::try_from(h_px).ok()?;
            return Some((pixel_side(w, None)?, pixel_side(h, None)?));
        }
        ImageFormat::Emf => {
            let bytes = image.load_bytes()?;
            let (across, down) = f_office_emf::frame_size(&bytes)?;
            return Some((
                across.nearest_whole(Length::UNITS_PER_TWIP),
                down.nearest_whole(Length::UNITS_PER_TWIP),
            ));
        }
        _ => return None,
    };
    let ImageHeader {
        pixels: (across, down),
        density,
    } = header;
    Some((
        pixel_side(across, density.map(|(x, _, unit)| (x, unit)))?,
        pixel_side(down, density.map(|(_, y, unit)| (y, unit)))?,
    ))
}

/// `pixels` at `density`, pixels in a unit, or at `VML_PICTURE_PIXELS_PER_INCH` when there is
/// none, in the nearest twip, a half up. A side of no twip, or beyond the units, has none.
fn pixel_side(pixels: usize, density: Option<(u32, DensityUnit)>) -> Option<Length> {
    // The pixels in a unit, and the unit in tenths of a millimeter.
    let (count, unit) = match density {
        None => (VML_PICTURE_PIXELS_PER_INCH, TENTHS_OF_MM_PER_INCH),
        Some((count, DensityUnit::Inch)) => (i64::from(count), TENTHS_OF_MM_PER_INCH),
        Some((count, DensityUnit::Centimeter)) => (i64::from(count), TENTHS_OF_MM_PER_CM),
        Some((count, DensityUnit::Meter)) => (i64::from(count), TENTHS_OF_MM_PER_M),
    };
    let twips = div_round_i128(
        i128::try_from(pixels).ok()? * i128::from(unit) * i128::from(TWIPS_PER_INCH),
        i128::from(count) * i128::from(TENTHS_OF_MM_PER_INCH),
    );
    let units = i64::try_from(twips)
        .ok()?
        .checked_mul(Length::UNITS_PER_TWIP)?;
    (units > 0).then(|| Length::from_units(units))
}

/// `natural` times `size` in the nearest twip as a share of `natural` in whole `steps` of a
/// whole, a half up. A natural size of no length, or no steps, gives none.
fn scaled(size: Length, natural: Length, steps: u16) -> Option<Length> {
    let natural = i128::from(natural.units());
    if natural <= 0 || steps == 0 {
        return None;
    }
    let steps = i128::from(steps);
    let share = div_round_i128(
        i128::from(size.nearest_whole(Length::UNITS_PER_TWIP).units()) * steps,
        natural,
    );
    i64::try_from(div_round_i128(natural * share, steps))
        .ok()
        .map(Length::from_units)
}

#[cfg(test)]
mod tests {
    use f_office_paint::Image;
    use f_office_paint::image_header::DensityUnit;
    use f_office_units::{Edges, Length};

    use std::num::NonZeroU16;

    use super::{bullet_natural_size, pixel_side, scale_to_image, scale_to_original, scaled};
    use crate::picture::{Picture, turn};

    /// The scale steps of the rule: whole thousandths.
    const THOUSANDTHS: Option<NonZeroU16> = NonZeroU16::new(1_000);

    /// `thousandths` of a point.
    fn points(thousandths: i64) -> Length {
        Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000)
    }

    /// A PNG file's signature and header chunk of `width` by `height` pixels, with a `pHYs`
    /// chunk of `per_meter` pixels a meter when it has one; the reader checks no CRC.
    fn png(width: u32, height: u32, per_meter: Option<u32>) -> Vec<u8> {
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], body: &[u8]| {
            file.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
            file.extend_from_slice(kind);
            file.extend_from_slice(body);
            file.extend_from_slice(&[0; 4]);
        };
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(b"IHDR", &header);
        if let Some(per_meter) = per_meter {
            let mut body = per_meter.to_be_bytes().to_vec();
            body.extend_from_slice(&per_meter.to_be_bytes());
            body.push(1);
            chunk(b"pHYs", &body);
        }
        chunk(b"IEND", &[]);
        file
    }

    /// A picture with `steps` of `image`, `width` by `height` thousandths of a point, with its
    /// object's room after the image is attached.
    fn attached(
        steps: Option<NonZeroU16>,
        image: Vec<u8>,
        size: (i64, i64),
    ) -> (Picture, Length, Length) {
        let (mut width, mut height) = (points(size.0), points(size.1));
        let mut picture = Picture {
            image: Some(Image::new(image)),
            scale_steps: steps,
            ..Picture::new(
                "word/document.xml",
                "rId1",
                Edges::sized(width, height),
                Edges::default(),
            )
        };
        scale_to_image(&mut picture, (&mut width, &mut height));
        (picture, width, height)
    }

    #[test]
    fn takes_the_pixels_at_their_own_density_in_the_nearest_twip() {
        // 1,000 pixels at 11,811 a meter are 4,800.01 twips; 300 at 2,835 a meter, 5,999.26.
        let meter = |count| Some((count, DensityUnit::Meter));
        assert_eq!(pixel_side(1_000, meter(11_811)), Some(points(240_000)));
        assert_eq!(pixel_side(300, meter(2_835)), Some(points(299_950)));
        assert_eq!(
            pixel_side(1_000, Some((300, DensityUnit::Inch))),
            Some(points(240_000))
        );
        // 15 pixels at 96 an inch.
        assert_eq!(pixel_side(15, None), Some(points(11_250)));
    }

    #[test]
    fn scales_the_natural_size_in_whole_thousandths() {
        // 20.6 / 750 is 0.02747, which takes 0.027: 20.25 pt; 20.7 / 750 takes 0.028: 21.0 pt.
        assert_eq!(
            scaled(points(20_600), points(750_000), 1_000),
            Some(points(20_250))
        );
        assert_eq!(
            scaled(points(20_700), points(750_000), 1_000),
            Some(points(21_000))
        );
        // 20.4 / 11.25 is 1.81333, which takes 1.813: 20.39625 pt, 518,064.75 units.
        assert_eq!(
            scaled(points(20_400), points(11_250), 1_000),
            Some(Length::from_units(518_065))
        );
        assert_eq!(scaled(points(20_000), Length::ZERO, 1_000), None);
        assert_eq!(scaled(points(20_000), points(11_250), 0), None);
    }

    #[test]
    fn gives_the_scaled_size_as_the_room_and_the_drawn_size() {
        // 20 by 1,000 pixels at 11,811 a meter: 4.8 by 240 pt; 20.55 / 240 takes 0.086.
        let image = png(20, 1_000, Some(11_811));
        let (picture, width, height) = attached(THOUSANDTHS, image, (80_000, 20_550));
        assert_eq!(height, points(20_640));
        // 80 / 4.8 is 16.667: 80.0016 pt, 2,032,040.64 units.
        assert_eq!(width, Length::from_units(2_032_041));
        assert_eq!((picture.width, picture.height), (width, height));
        // The scaled picture's PNG image lies on the device's dots; one that keeps its size does
        // not, nor does a scaled picture of a metafile.
        assert!(picture.on_device_dots && picture.lies_on_device_dots());
        let (kept, _, _) = attached(None, png(20, 1_000, Some(11_811)), (80_000, 20_550));
        assert!(!kept.on_device_dots && !kept.lies_on_device_dots());
        let metafile = Picture {
            image: Some(Image::new(vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0])),
            ..picture
        };
        assert!(metafile.on_device_dots && !metafile.lies_on_device_dots());
    }

    #[test]
    fn keeps_the_size_as_written_or_of_an_image_without_a_natural_size() {
        let image = png(20, 1_000, Some(11_811));
        let (_, width, height) = attached(None, image, (80_000, 20_550));
        assert_eq!((width, height), (points(80_000), points(20_550)));
        // A WMF file's placeable key: no natural size here.
        let wmf = vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0, 0, 0];
        let (_, width, height) = attached(THOUSANDTHS, wmf, (80_000, 20_550));
        assert_eq!((width, height), (points(80_000), points(20_550)));
    }

    #[test]
    fn bullet_natural_size_reads_core_header_bmp_and_header_only_tiff() {
        // 12-byte BITMAPCOREHEADER: 16x24 px at 96 dpi -> 12x18 pt.
        let mut core_bmp = Vec::new();
        core_bmp.extend_from_slice(b"BM");
        core_bmp.extend_from_slice(&26_u32.to_le_bytes());
        core_bmp.extend_from_slice(&0_u32.to_le_bytes());
        core_bmp.extend_from_slice(&26_u32.to_le_bytes());
        core_bmp.extend_from_slice(&12_u32.to_le_bytes());
        core_bmp.extend_from_slice(&16_u16.to_le_bytes());
        core_bmp.extend_from_slice(&24_u16.to_le_bytes());
        core_bmp.extend_from_slice(&1_u16.to_le_bytes());
        core_bmp.extend_from_slice(&24_u16.to_le_bytes());
        let bmp_image = Image::new(core_bmp);
        assert_eq!(
            bullet_natural_size(&bmp_image),
            Some((points(12_000), points(18_000)))
        );

        // Header-only classic TIFF (no strips/pixels, so full decode would fail): 32x16 px -> 24x12 pt.
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II*\0");
        tiff.extend_from_slice(&8_u32.to_le_bytes());
        tiff.extend_from_slice(&2_u16.to_le_bytes());
        for (tag, val) in [(256_u16, 32_u32), (257, 16)] {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&4_u16.to_le_bytes());
            tiff.extend_from_slice(&1_u32.to_le_bytes());
            tiff.extend_from_slice(&val.to_le_bytes());
        }
        let tiff_image = Image::new(tiff);
        assert_eq!(
            bullet_natural_size(&tiff_image),
            Some((points(24_000), points(12_000)))
        );
    }

    /// A minimal `GIF89a` header of `width` by `height` pixels.
    fn gif_header(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes
    }

    /// A minimal 40-byte `BITMAPINFOHEADER` BMP header of `width` by `height` pixels.
    fn bmp_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&54_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&54_u32.to_le_bytes());
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&24_u16.to_le_bytes());
        bytes.resize(54, 0);
        bytes
    }

    #[test]
    fn scales_cropped_picture_against_uncropped_natural_size_and_keeps_turned() {
        // 1280x720 at 96 dpi -> 960x540 pt; CSS 335.25x280.75 pt -> 0.349*960 = 335.04 pt,
        // 0.520*540 = 280.80 pt even with right/bottom crops.
        let (mut w, mut h) = (points(335_250), points(280_750));
        let mut pic = Picture {
            image: Some(Image::new(png(1_280, 720, None))),
            scale_steps: THOUSANDTHS,
            crop: Edges {
                left: 0,
                top: 0,
                right: 36_722,
                bottom: 22_491,
            },
            ..Picture::new(
                "word/document.xml",
                "rId1",
                Edges::sized(w, h),
                Edges::default(),
            )
        };
        scale_to_image(&mut pic, (&mut w, &mut h));
        assert_eq!((w, h), (points(335_040), points(280_800)));
        assert_eq!((pic.width, pic.height), (w, h));
        assert!(pic.on_device_dots && pic.lies_on_device_dots());

        // A 180-degree half-turn (axis-aligned) scales identically to upright.
        let (mut hw, mut hh) = (points(335_250), points(280_750));
        let mut half_turned = Picture {
            image: Some(Image::new(png(1_280, 720, None))),
            scale_steps: THOUSANDTHS,
            turn: turn(2, [false, false]),
            crop: Edges {
                left: 0,
                top: 0,
                right: 36_722,
                bottom: 22_491,
            },
            ..Picture::new(
                "word/document.xml",
                "rId2",
                Edges::sized(hw, hh),
                Edges::default(),
            )
        };
        scale_to_image(&mut half_turned, (&mut hw, &mut hh));
        assert_eq!((hw, hh), (points(335_040), points(280_800)));
        assert!(half_turned.on_device_dots && half_turned.lies_on_device_dots());

        // A quarter-turned (90-degree) picture still keeps its CSS size.
        let (mut tw, mut th) = (points(335_250), points(280_750));
        let mut turned = Picture {
            image: Some(Image::new(png(1_280, 720, None))),
            scale_steps: THOUSANDTHS,
            turn: turn(1, [false, false]),
            ..Picture::new(
                "word/document.xml",
                "rId3",
                Edges::sized(tw, th),
                Edges::default(),
            )
        };
        scale_to_image(&mut turned, (&mut tw, &mut th));
        assert_eq!((tw, th), (points(335_250), points(280_750)));
        assert!(!turned.on_device_dots && !turned.lies_on_device_dots());
    }

    #[test]
    fn scales_cropped_ole_preview_and_gif_bmp_inline_pictures() {
        // Cropped OLE preview: 80x20.6 pt against 80x400 pt original -> 80x20.8 pt.
        let (mut ow, mut oh) = (points(80_000), points(20_600));
        let mut ole = Picture {
            crop: Edges {
                left: 0,
                top: 0,
                right: 20_000,
                bottom: 20_000,
            },
            ..Picture::new(
                "word/document.xml",
                "rId1",
                Edges::sized(ow, oh),
                Edges::default(),
            )
        };
        scale_to_original(
            &mut ole,
            (&mut ow, &mut oh),
            (points(80_000), points(400_000)),
            THOUSANDTHS.unwrap(),
        );
        assert_eq!((ow, oh), (points(80_000), points(20_800)));
        assert!(ole.on_device_dots);

        // 1000x1000 GIF and BMP at 96 dpi -> 750x750 pt; CSS 100.3x20.6 pt -> 100.5x20.25 pt.
        for bytes in [gif_header(1_000, 1_000), bmp_header(1_000, 1_000)] {
            let (pic, w, h) = attached(THOUSANDTHS, bytes, (100_300, 20_600));
            assert_eq!((w, h), (points(100_500), points(20_250)));
            assert!(pic.on_device_dots && pic.lies_on_device_dots());
        }
    }
}
