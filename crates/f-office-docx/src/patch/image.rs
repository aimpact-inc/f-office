//! The image of the typed payload `inline`: the file, the size of its drawing, and the drawing of one inline
//! picture (ECMA-376 Part 1, 20.4.2.8 `inline`, and 20.2.2.5 `pic`).

use f_office_paint::ImageFormat;
use f_office_units::{Length, div_round_i128};
use f_office_xml::escaped;

use super::PatchFault;

/// A PNG, JPEG, GIF, WebP, or dual-form SVG+PNG file that the typed payload `inline` inserts,
/// with its size at its own resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageFile {
    format: PictureFormat,
    data: Vec<u8>,
    svg: Option<Vec<u8>>,
    size: (Length, Length),
}

/// The formats of the files that `inline` inserts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PictureFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
}

impl ImageFile {
    /// The file `data` of the format `format`, whose width and height at its own resolution
    /// are `size`: none for a format other than PNG, JPEG and GIF, and for a width or a height
    /// that is not more than zero or that lies beyond the largest length of a file.
    #[must_use]
    pub fn new(format: ImageFormat, data: Vec<u8>, size: (Length, Length)) -> Option<Self> {
        let format = match format {
            ImageFormat::Png => PictureFormat::Png,
            ImageFormat::Jpeg => PictureFormat::Jpeg,
            ImageFormat::Gif => PictureFormat::Gif,
            _ => return None,
        };
        (in_file(size.0) && in_file(size.1)).then_some(Self {
            format,
            data,
            svg: None,
            size,
        })
    }

    /// The WebP file `data`, whose width and height at its own resolution are `size`: none for a
    /// width or a height that is not more than zero or that lies beyond the largest length of a
    /// file. The document holds the file as it is; the display list has no format for it.
    #[must_use]
    pub fn new_webp(data: Vec<u8>, size: (Length, Length)) -> Option<Self> {
        (in_file(size.0) && in_file(size.1)).then_some(Self {
            format: PictureFormat::Webp,
            data,
            svg: None,
            size,
        })
    }

    /// A dual-form SVG image holding both the vector `svg` bytes (for `asvg:svgBlip`) and a
    /// matching `fallback_png` (for `a:blip`), with natural `size`.
    #[must_use]
    pub fn new_svg(svg: Vec<u8>, fallback_png: Vec<u8>, size: (Length, Length)) -> Option<Self> {
        if svg.is_empty() || fallback_png.is_empty() || !in_file(size.0) || !in_file(size.1) {
            return None;
        }
        Some(Self {
            format: PictureFormat::Svg,
            data: fallback_png,
            svg: Some(svg),
            size,
        })
    }

    /// The file's format: [`ImageFormat::Unknown`] for a WebP file, which the display list has
    /// no format for.
    #[must_use]
    pub const fn format(&self) -> ImageFormat {
        match self.format {
            PictureFormat::Png => ImageFormat::Png,
            PictureFormat::Jpeg => ImageFormat::Jpeg,
            PictureFormat::Gif => ImageFormat::Gif,
            PictureFormat::Webp => ImageFormat::Unknown,
            PictureFormat::Svg => ImageFormat::Svg,
        }
    }

    /// The primary `a:blip` file bytes (PNG, JPEG or GIF, or the paired PNG fallback for an SVG).
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The vector SVG bytes paired with a dual-form SVG image, or `None` for raster images.
    #[must_use]
    pub fn svg_data(&self) -> Option<&[u8]> {
        self.svg.as_deref()
    }

    /// The width and the height of the image at its own resolution.
    #[must_use]
    pub const fn size(&self) -> (Length, Length) {
        self.size
    }

    /// The extension of the primary `a:blip` part and its content type.
    pub(crate) const fn extension_and_type(&self) -> (&'static str, &'static str) {
        match self.format {
            PictureFormat::Png | PictureFormat::Svg => ("png", "image/png"),
            PictureFormat::Jpeg => ("jpeg", "image/jpeg"),
            PictureFormat::Gif => ("gif", "image/gif"),
            PictureFormat::Webp => ("webp", "image/webp"),
        }
    }
}

/// Whether `length` is more than zero and at most the largest length of a file.
fn in_file(length: Length) -> bool {
    length > Length::ZERO && length.units() <= Length::FILE_LIMIT
}

/// The size of the drawing of `image`: `width` and `height` when the edit gives both, one of
/// them with the other in the image's aspect, or else the image's own size, made smaller in its
/// aspect to the width `column` when it is wider.
pub(crate) fn drawn_size(
    image: &ImageFile,
    (width, height): (Option<Length>, Option<Length>),
    column: Option<Length>,
) -> Result<(Length, Length), PatchFault> {
    let (own_width, own_height) = image.size;
    let size = match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, scaled(own_height, width, own_width)),
        (None, Some(height)) => (scaled(own_width, height, own_height), height),
        (None, None) => match column {
            Some(column) if own_width > column => (column, scaled(own_height, column, own_width)),
            _ => image.size,
        },
    };
    if in_file(size.0) && in_file(size.1) {
        Ok(size)
    } else {
        Err(PatchFault::ImageSize)
    }
}

/// `length` times `numerator` over `denominator`, which is more than zero, rounded to the
/// nearest unit.
fn scaled(length: Length, numerator: Length, denominator: Length) -> Length {
    let quotient = div_round_i128(
        i128::from(length.units()) * i128::from(numerator.units()),
        i128::from(denominator.units()),
    );
    Length::from_units(i64::try_from(quotient).unwrap_or(i64::MAX))
}

/// A length in EMUs, the unit of DrawingML, rounded to the nearest one.
const fn emus(length: Length) -> i64 {
    length.div_round(Length::UNITS_PER_EMU).units()
}

/// The namespace URIs that a drawing writes: of the WordprocessingML drawings, of DrawingML,
/// of its pictures and of the relationships.
pub(crate) struct DrawingNamespaces {
    pub(crate) wp: &'static str,
    pub(crate) a: &'static str,
    pub(crate) pic: &'static str,
    pub(crate) r: &'static str,
}

/// What a drawing shows: its ID, the ID of the relationship of its file, optional paired SVG
/// relationship ID (`asvg:svgBlip`), the file's name, the text that describes it, and its size.
pub(crate) struct Drawing<'d> {
    pub(crate) id: u64,
    pub(crate) relationship: &'d str,
    pub(crate) svg_relationship: Option<&'d str>,
    pub(crate) file: &'d str,
    pub(crate) alt: &'d str,
    pub(crate) size: (Length, Length),
}

/// The `w:drawing` element, with the prefix `w`, of one inline picture, which declares the
/// namespaces that it uses itself, so that it parses in any part.
pub(crate) fn drawing(w: &str, namespaces: &DrawingNamespaces, drawing: &Drawing<'_>) -> String {
    let (cx, cy) = (emus(drawing.size.0), emus(drawing.size.1));
    let DrawingNamespaces { wp, a, pic, r } = namespaces;
    let id = drawing.id;
    let alt = escaped(drawing.alt);
    let file = escaped(drawing.file);
    let relationship = escaped(drawing.relationship);
    let blip = match drawing.svg_relationship {
        Some(svg_rel) => {
            let svg_rel = escaped(svg_rel);
            let asvg = crate::ns::ASVG;
            let uri = crate::ns::SVG_BLIP_URI;
            format!(
                r#"<a:blip r:embed="{relationship}"><a:extLst><a:ext uri="{uri}"><asvg:svgBlip xmlns:asvg="{asvg}" r:embed="{svg_rel}"/></a:ext></a:extLst></a:blip>"#
            )
        }
        None => format!(r#"<a:blip r:embed="{relationship}"/>"#),
    };
    format!(
        concat!(
            r#"<{w}:drawing><wp:inline distT="0" distB="0" distL="0" distR="0" xmlns:wp="{wp}" xmlns:a="{a}" xmlns:pic="{pic}" xmlns:r="{r}">"#,
            r#"<wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Picture {id}" descr="{alt}"/>"#,
            r#"<wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>"#,
            r#"<a:graphic><a:graphicData uri="{pic}"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="{file}" descr="{alt}"/><pic:cNvPicPr/></pic:nvPicPr>"#,
            r#"<pic:blipFill>{blip}<a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
            r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
            r#"</pic:pic></a:graphicData></a:graphic></wp:inline></{w}:drawing>"#
        ),
        w = w,
        wp = wp,
        a = a,
        pic = pic,
        r = r,
        cx = cx,
        cy = cy,
        id = id,
        alt = alt,
        file = file,
        blip = blip,
    )
}
