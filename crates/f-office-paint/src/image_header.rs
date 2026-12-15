//! Unified header readers for PNG, JPEG, GIF, BMP, and classic TIFF files.
//!
//! Each format has one header parser here, shared by layout (`f-office-docx`), picture rewriting
//! (`f-office`), and PDF writing (`f-office-pdf`):
//! - **PNG** (ISO/IEC 15948): `IHDR`, `pHYs`, `PLTE`, and `tRNS` before the first `IDAT`/`IEND`.
//! - **JPEG** (ITU-T T.81, B.2.2): SOI + marker walk skipping `0xFF` fill bytes, capturing JFIF
//!   `APP0` density and the first SOF frame header (marker, precision, pixels, component count,
//!   and component-specification fields).
//! - **GIF** (`GIF87a` / `GIF89a`): logical screen descriptor pixel dimensions.
//! - **BMP**: 12-byte `BITMAPCOREHEADER` and >= 40-byte `BITMAPINFOHEADER`/V4/V5 headers, giving
//!   pixel dimensions, palette class, and truecolor flag.
//! - **TIFF**: classic TIFF (`II*\0` / `MM\0*`) first-IFD tags for pixel dimensions, bilevel
//!   palette class, and RGB flag.

use crate::PaletteClass;

/// The length in which a density counts its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DensityUnit {
    /// Pixels per inch.
    Inch,
    /// Pixels per centimeter.
    Centimeter,
    /// Pixels per meter.
    Meter,
}

/// What the header of an image file gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageHeader {
    /// The width and the height, in pixels.
    pub pixels: (usize, usize),
    /// The pixels in one unit of the width and of the height, both more than zero, and the
    /// unit, when the file gives them.
    pub density: Option<(u32, u32, DensityUnit)>,
}

/// Parsed header of a Windows BMP file (`BITMAPCOREHEADER` or `BITMAPINFOHEADER`/V4/V5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BmpHeader {
    /// The width and the height, in pixels.
    pub pixels: (usize, usize),
    /// The palette class of a 1-, 4-, or 8-bpp BMP, matching [`png_palette_class`].
    pub palette: Option<PaletteClass>,
    /// Whether the BMP stores direct RGB(A) color samples (16, 24, or 32 bpp).
    pub truecolor: bool,
}

/// Parsed first-IFD header of a classic TIFF file (`II*\0` or `MM\0*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TiffHeader {
    /// The width and the height, in pixels.
    pub pixels: (usize, usize),
    /// [`PaletteClass::OneBit`] for 1-bit bilevel grayscale TIFFs.
    pub palette: Option<PaletteClass>,
    /// Whether the TIFF stores RGB (`PhotometricInterpretation = 2`) or multi-channel (>= 3
    /// samples/pixel) color.
    pub rgb: bool,
}

/// Parsed first SOF frame header (and preceding JFIF density, if any) of a JPEG file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpegFrame<'a> {
    /// The SOF marker byte (for example `0xC0` baseline, `0xC2` progressive).
    pub marker: u8,
    /// Sample precision in bits (typically `8`).
    pub precision: u8,
    /// The width and the height, in pixels.
    pub pixels: (usize, usize),
    /// Number of color components (1 = gray, 3 = RGB/YCbCr, 4 = CMYK/YCCK).
    pub components: u8,
    /// JFIF `APP0` density encountered before the frame header, if any.
    pub density: Option<(u32, u32, DensityUnit)>,
    /// Raw component-specification bytes following the component count (3 bytes per component).
    pub component_fields: &'a [u8],
}

/// The type of the PNG chunk of the header, which comes first.
const IHDR: &[u8] = b"IHDR";

/// The type of the PNG chunk of the density.
const PHYS: &[u8] = b"pHYs";

/// The type of the PNG chunk of the palette.
const PLTE: &[u8] = b"PLTE";

/// The type of the PNG chunk of the transparency.
const TRNS: &[u8] = b"tRNS";

/// The PNG color type of grayscale.
const PNG_GRAY: u8 = 0;

/// The PNG color type of a palette.
const PNG_PALETTE: u8 = 3;

/// The PNG color types with an alpha sample: gray with an alpha (4) and RGB with an alpha (6).
const PNG_ALPHA_TYPES: [u8; 2] = [4, 6];

/// The types of the PNG chunks after which no density comes.
const PNG_DATA: [&[u8]; 2] = [b"IDAT", b"IEND"];

/// The unit of a PNG density in meters.
const PNG_METER: u8 = 1;

/// The JPEG marker of an application segment of type 0, which a JFIF file starts with.
const APP0: u8 = 0xe0;

/// The identifier at the start of a JFIF `APP0` segment.
const JFIF: &[u8] = b"JFIF\0";

/// The pixel size `(width, height)` from a GIF logical screen descriptor (GIF87a/GIF89a, bytes
/// 6..10 little-endian).
#[must_use]
pub fn gif_pixels(data: &[u8]) -> Option<(usize, usize)> {
    let w = le16(data, 6)?;
    let h = le16(data, 8)?;
    (w > 0 && h > 0).then_some((usize::from(w), usize::from(h)))
}

/// The pixel size `(width, height)` from a RIFF WebP container (`VP8X`, `VP8 `, or `VP8L`) with
/// strict bounds checks.
#[must_use]
pub fn webp_pixels(data: &[u8]) -> Option<(usize, usize)> {
    (data.get(..4) == Some(b"RIFF") && data.get(8..12) == Some(b"WEBP")).then_some(())?;
    let mut offset = 12_usize;
    for _ in 0..64 {
        let (tag, payload, next_offset) = next_webp_chunk(data, offset)?;
        if let Some(dims) = webp_chunk_pixels(tag, payload) {
            return Some(dims);
        }
        offset = next_offset;
        if offset >= data.len() {
            break;
        }
    }
    None
}

fn next_webp_chunk(data: &[u8], offset: usize) -> Option<([u8; 4], &[u8], usize)> {
    let header: [u8; 8] = data.get(offset..offset.checked_add(8)?)?.try_into().ok()?;
    let tag = [header[0], header[1], header[2], header[3]];
    let chunk_len = usize::try_from(u32::from_le_bytes([
        header[4], header[5], header[6], header[7],
    ]))
    .ok()?;
    let data_start = offset.checked_add(8)?;
    let data_end = data_start.checked_add(chunk_len)?;
    let payload = data.get(data_start..data_end)?;
    let padded = chunk_len.checked_add(chunk_len & 1)?;
    let next_offset = data_start.checked_add(padded)?;
    Some((tag, payload, next_offset))
}

fn webp_chunk_pixels(tag: [u8; 4], payload: &[u8]) -> Option<(usize, usize)> {
    match &tag {
        b"VP8X" => {
            let p: [u8; 10] = payload.get(..10)?.try_into().ok()?;
            let w = (usize::from(p[4]) | (usize::from(p[5]) << 8) | (usize::from(p[6]) << 16)) + 1;
            let h = (usize::from(p[7]) | (usize::from(p[8]) << 8) | (usize::from(p[9]) << 16)) + 1;
            Some((w, h))
        }
        b"VP8 " => {
            let p: [u8; 10] = payload.get(..10)?.try_into().ok()?;
            // Bit 0 of byte 0 is 0 for keyframes; bytes 3..6 are the VP8 start code 9D 01 2A.
            if (p[0] & 1) != 0 || [p[3], p[4], p[5]] != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let w = usize::from(u16::from_le_bytes([p[6], p[7]]) & 0x3FFF);
            let h = usize::from(u16::from_le_bytes([p[8], p[9]]) & 0x3FFF);
            (w > 0 && h > 0).then_some((w, h))
        }
        b"VP8L" => {
            let p: [u8; 5] = payload.get(..5)?.try_into().ok()?;
            if p[0] != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
            let w = usize::try_from((bits & 0x3FFF) + 1).ok()?;
            let h = usize::try_from(((bits >> 14) & 0x3FFF) + 1).ok()?;
            Some((w, h))
        }
        _ => None,
    }
}

/// The pixel size `(width, height)` from a Windows BMP file (`BITMAPCOREHEADER` 12-byte header or
/// `BITMAPINFOHEADER` >= 40-byte header and its V4/V5 extensions).
#[must_use]
pub fn bmp_pixels(data: &[u8]) -> Option<(usize, usize)> {
    (data.get(..2) == Some(b"BM")).then_some(())?;
    let dib_size = le32(data, 14)?;
    bmp_dimensions(data, dib_size)
}

/// Reads the pixel size, palette class, and truecolor flag of a Windows BMP file
/// (`BITMAPCOREHEADER` or `BITMAPINFOHEADER` and its V4/V5 extensions).
#[must_use]
pub fn bmp_header(data: &[u8]) -> Option<BmpHeader> {
    (data.get(..2) == Some(b"BM")).then_some(())?;
    let dib_size = le32(data, 14)?;
    let pixels = bmp_dimensions(data, dib_size)?;
    let (bpp, entry_bytes, clr_used) = if dib_size == 12 {
        (le16(data, 24)?, 3_usize, 0_usize)
    } else if dib_size >= 40 {
        let bpp = le16(data, 28)?;
        let clr_used = le32(data, 46)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0);
        (bpp, 4_usize, clr_used)
    } else {
        return None;
    };
    let palette = bmp_palette_class(data, dib_size, bpp, entry_bytes, clr_used);
    Some(BmpHeader {
        pixels,
        palette,
        truecolor: matches!(bpp, 16 | 24 | 32),
    })
}

/// Reads the positive pixel dimensions from a BMP DIB header of `dib_size` bytes.
fn bmp_dimensions(data: &[u8], dib_size: u32) -> Option<(usize, usize)> {
    if dib_size == 12 {
        let (w, h) = (le16(data, 18)?, le16(data, 20)?);
        (w > 0 && h > 0).then_some((usize::from(w), usize::from(h)))
    } else if dib_size >= 40 {
        let w = usize::try_from(le32(data, 18)?.cast_signed()).ok()?;
        let h = usize::try_from(le32(data, 22)?.cast_signed().unsigned_abs()).ok()?;
        (w > 0 && h > 0).then_some((w, h))
    } else {
        None
    }
}

/// Returns the [`PaletteClass`] of a paletted BMP (1-, 4-, or 8-bpp), matching
/// [`png_palette_class`]: 1-bpp is always [`PaletteClass::OneBit`], while 4- and 8-bpp classify as
/// color palettes only when at least one palette entry is non-gray.
fn bmp_palette_class(
    data: &[u8],
    dib_size: u32,
    bpp: u16,
    entry_bytes: usize,
    clr_used: usize,
) -> Option<PaletteClass> {
    let class = match bpp {
        1 => return Some(PaletteClass::OneBit),
        4 => PaletteClass::FourBitColor,
        8 => PaletteClass::EightBitColor,
        _ => return None,
    };
    let entries = if clr_used > 0 {
        clr_used
    } else {
        1_usize << bpp
    };
    let pal_start = 14_usize.checked_add(usize::try_from(dib_size).ok()?)?;
    let pixel_offset = usize::try_from(le32(data, 10)?).ok()?;
    let pal_end = pal_start
        .checked_add(entries.checked_mul(entry_bytes)?)?
        .min(pixel_offset)
        .min(data.len());
    let has_color = data
        .get(pal_start..pal_end)?
        .chunks_exact(entry_bytes)
        .any(|entry| matches!(entry, [blue, green, red, ..] if blue != green || green != red));
    has_color.then_some(class)
}

/// The pixel size `(width, height)` from the first IFD of a classic TIFF file.
#[must_use]
pub fn tiff_pixels(data: &[u8]) -> Option<(usize, usize)> {
    tiff_header(data).map(|header| header.pixels)
}

/// Reads the pixel size, bilevel palette class, and RGB flag from the first IFD of a classic TIFF.
#[must_use]
pub fn tiff_header(data: &[u8]) -> Option<TiffHeader> {
    let le = match data.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return None,
    };
    let ifd = usize::try_from(endian_u32(data, 4, le)?).ok()?;
    let count = endian_u16(data, ifd, le).map_or(0, usize::from).min(256);
    let mut fields = TiffFields::default();
    for idx in 0..count {
        let Some(entry) = ifd
            .checked_add(2)
            .and_then(|base| base.checked_add(idx * 12))
        else {
            break;
        };
        if let (Some(tag), Some(val)) = (
            endian_u16(data, entry, le),
            tiff_entry_scalar(data, entry, le),
        ) {
            apply_tiff_tag(&mut fields, tag, val);
        }
    }
    if fields.width == 0 || fields.height == 0 {
        return None;
    }
    let one_bit = fields.bps == Some(1)
        && fields.spp.unwrap_or(1) == 1
        && matches!(fields.photometric, Some(0 | 1));
    let rgb = fields.photometric == Some(2) || fields.spp.is_some_and(|n| n >= 3);
    Some(TiffHeader {
        pixels: (fields.width, fields.height),
        palette: one_bit.then_some(PaletteClass::OneBit),
        rgb,
    })
}

/// Parsed tags from the first IFD of a classic TIFF file.
#[derive(Default)]
struct TiffFields {
    width: usize,
    height: usize,
    bps: Option<u32>,
    photometric: Option<u32>,
    spp: Option<u32>,
}

/// Reads the inline scalar `SHORT` or `LONG` value of one TIFF IFD entry.
fn tiff_entry_scalar(data: &[u8], entry: usize, le: bool) -> Option<u32> {
    let kind = endian_u16(data, entry.checked_add(2)?, le)?;
    let count = endian_u32(data, entry.checked_add(4)?, le)?;
    if count != 1 {
        return None;
    }
    let val_off = entry.checked_add(8)?;
    match kind {
        3 => Some(u32::from(endian_u16(data, val_off, le)?)),
        4 => endian_u32(data, val_off, le),
        _ => None,
    }
}

/// Applies one scalar TIFF IFD entry `(tag, val)` onto `fields`.
fn apply_tiff_tag(fields: &mut TiffFields, tag: u16, val: u32) {
    match tag {
        256 => fields.width = usize::try_from(val).unwrap_or(0),
        257 => fields.height = usize::try_from(val).unwrap_or(0),
        258 => fields.bps = Some(val),
        262 => fields.photometric = Some(val),
        277 => fields.spp = Some(val),
        _ => {}
    }
}

/// The header of the PNG file `data`.
#[must_use]
pub fn png_header(data: &[u8]) -> Option<ImageHeader> {
    (data.get(12..16) == Some(IHDR)).then_some(())?;
    let pixels = (
        usize::try_from(be32(data, 16)?).ok()?,
        usize::try_from(be32(data, 20)?).ok()?,
    );
    Some(ImageHeader {
        pixels,
        density: png_density(data),
    })
}

/// The density of the `pHYs` chunk of the PNG file `data`: none when the walk of the chunks
/// reaches the data first or breaks off, or when the chunk gives no unit.
fn png_density(data: &[u8]) -> Option<(u32, u32, DensityUnit)> {
    let (_, body) = png_chunks(data).find(|(kind, _)| *kind == PHYS)?;
    let (x, y) = (be32(body, 0)?, be32(body, 4)?);
    (body.get(8) == Some(&PNG_METER) && x > 0 && y > 0).then_some((x, y, DensityUnit::Meter))
}

/// The class of the palette of the PNG file `data` ([`PaletteClass`]): none for another color
/// type (except 1-bit grayscale without a `tRNS` chunk, which classifies as
/// [`PaletteClass::OneBit`]), a palette with a `tRNS` chunk, a palette of 2 bits, a palette of
/// more than 1 bit whose entries are all gray, or a file whose `PLTE` chunk the walk of the
/// chunks does not reach before the data.
#[must_use]
pub fn png_palette_class(data: &[u8]) -> Option<PaletteClass> {
    let color_type = png_color_type(data)?;
    if color_type == PNG_GRAY {
        let is_one_bit = data.get(24) == Some(&1);
        let has_trns = png_chunks(data).any(|(kind, _)| kind == TRNS);
        return (is_one_bit && !has_trns).then_some(PaletteClass::OneBit);
    }
    (color_type == PNG_PALETTE).then_some(())?;
    let mut palette = None;
    for (kind, body) in png_chunks(data) {
        if kind == TRNS {
            return None;
        }
        if kind == PLTE {
            palette = Some(body);
        }
    }
    let gray = palette?
        .chunks(3)
        .all(|entry| matches!(entry, [red, green, blue] if red == green && green == blue));
    match (data.get(24)?, gray) {
        (1, _) => Some(PaletteClass::OneBit),
        (4, false) => Some(PaletteClass::FourBitColor),
        (8, false) => Some(PaletteClass::EightBitColor),
        _ => None,
    }
}

/// The color type of the PNG file `data` from its header chunk (ISO/IEC 15948, 11.2.2): 0 gray,
/// 2 RGB, 3 a palette, 4 gray with an alpha, 6 RGB with an alpha; `None` when the file has no
/// header chunk in its place.
#[must_use]
pub fn png_color_type(data: &[u8]) -> Option<u8> {
    (data.get(12..16) == Some(IHDR)).then_some(())?;
    data.get(25).copied()
}

/// Whether the PNG file `data` can make pixels clear or partly clear: its color type has an
/// alpha sample (ISO/IEC 15948, 11.2.2), or a `tRNS` chunk comes before its data (11.3.2.1);
/// `None` when the file has no header chunk in its place.
#[must_use]
pub fn png_can_be_clear(data: &[u8]) -> Option<bool> {
    let color_type = png_color_type(data)?;
    Some(PNG_ALPHA_TYPES.contains(&color_type) || png_chunks(data).any(|(kind, _)| kind == TRNS))
}

/// Whether `data` holds every PNG metadata chunk before the first `IDAT` or `IEND` chunk.
///
/// Use this before trusting [`png_header`], [`png_palette_class`], or [`png_can_be_clear`] on a
/// truncated prefix of a lazy PNG image: if a large chunk (such as `iCCP`) pushes `pHYs`, `PLTE`,
/// or `tRNS` past the prefix, this returns `false` so callers fall back to loading full bytes.
#[must_use]
pub fn png_header_complete(data: &[u8]) -> bool {
    let mut at = 8_usize;
    loop {
        let Some(length) = be32(data, at).and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        let Some(kind_end) = at.checked_add(8) else {
            return false;
        };
        let Some(kind) = data.get(at + 4..kind_end) else {
            return false;
        };
        if PNG_DATA.contains(&kind) {
            return true;
        }
        let Some(next) = kind_end.checked_add(length).and_then(|e| e.checked_add(4)) else {
            return false;
        };
        if next > data.len() {
            return false;
        }
        at = next;
    }
}

/// The chunks of the PNG file `data` after its header chunk's place and before its first data
/// chunk, each as its type and its body, until the walk reaches the data or breaks off.
fn png_chunks(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = Some(8_usize);
    std::iter::from_fn(move || {
        let start = at.take()?;
        let length = usize::try_from(be32(data, start)?).ok()?;
        let kind = data.get(start.checked_add(4)?..start.checked_add(8)?)?;
        if PNG_DATA.contains(&kind) {
            return None;
        }
        let first = start.checked_add(8)?;
        let end = first.checked_add(length)?;
        let body = data.get(first..end)?;
        at = end.checked_add(4);
        Some((kind, body))
    })
}

/// The first SOF frame header (and preceding JFIF density, if any) of the JPEG file `data`.
///
/// Follows ITU-T T.81 Annex B: verifies the SOI marker (`0xFF 0xD8`), skips any `0xFF` fill bytes
/// before each marker, ignores standalone markers (`0x01`, `0xD0..=0xD8`), records JFIF `APP0`
/// density, and returns at the first SOF marker (`0xC0..=0xC3`, `0xC5..=0xC7`, `0xC9..=0xCB`,
/// `0xCD..=0xCF`).
#[must_use]
pub fn jpeg_frame(data: &[u8]) -> Option<JpegFrame<'_>> {
    (data.get(..2) == Some(&[0xFF, 0xD8])).then_some(())?;
    let mut density = None;
    let mut at = 2_usize;
    while let Some((marker, body, end)) = next_jpeg_segment(data, at) {
        if is_sof_marker(marker) {
            return parse_sof_body(marker, body, density);
        }
        if marker == APP0 {
            density = jfif_density(body).or(density);
        }
        at = end;
    }
    None
}

/// Advances to the next sized JPEG segment before EOI/SOS, skipping standalone markers and `0xFF`
/// fill bytes.
fn next_jpeg_segment(data: &[u8], mut at: usize) -> Option<(u8, &[u8], usize)> {
    loop {
        let (marker, next) = next_jpeg_marker(data, at)?;
        match marker {
            0x00 | 0xD9 | 0xDA => return None,
            0x01 | 0xD0..=0xD8 => at = next,
            _ => {
                let length = usize::from(be16(data, next)?);
                let end = next.checked_add(length)?;
                let body = data.get(next.checked_add(2)?..end)?;
                return Some((marker, body, end));
            }
        }
    }
}

fn parse_sof_body(
    marker: u8,
    body: &[u8],
    density: Option<(u32, u32, DensityUnit)>,
) -> Option<JpegFrame<'_>> {
    Some(JpegFrame {
        marker,
        precision: *body.first()?,
        pixels: (usize::from(be16(body, 3)?), usize::from(be16(body, 1)?)),
        components: *body.get(5)?,
        density,
        component_fields: body.get(6..)?,
    })
}

/// The header of the JPEG file `data`.
#[must_use]
pub fn jpeg_header(data: &[u8]) -> Option<ImageHeader> {
    let frame = jpeg_frame(data)?;
    Some(ImageHeader {
        pixels: frame.pixels,
        density: frame.density,
    })
}

/// Advances past the leading `0xFF` marker prefix and any `0xFF` fill bytes, returning
/// `(marker, after_marker)`.
fn next_jpeg_marker(data: &[u8], mut at: usize) -> Option<(u8, usize)> {
    (data.get(at) == Some(&0xFF)).then_some(())?;
    while data.get(at) == Some(&0xFF) {
        at = at.checked_add(1)?;
    }
    Some((*data.get(at)?, at.checked_add(1)?))
}

const fn is_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

/// The density of the JFIF `APP0` segment `segment`, after its length: none for another
/// segment, and for a density that gives only the aspect of a pixel.
fn jfif_density(segment: &[u8]) -> Option<(u32, u32, DensityUnit)> {
    if !segment.starts_with(JFIF) {
        return None;
    }
    let unit = match segment.get(7)? {
        1 => DensityUnit::Inch,
        2 => DensityUnit::Centimeter,
        _ => return None,
    };
    let (x, y) = (u32::from(be16(segment, 8)?), u32::from(be16(segment, 10)?));
    (x > 0 && y > 0).then_some((x, y, unit))
}

/// The big-endian 32-bit number at `at` of `data`.
fn be32(data: &[u8], at: usize) -> Option<u32> {
    endian_u32(data, at, false)
}

/// The big-endian 16-bit number at `at` of `data`.
fn be16(data: &[u8], at: usize) -> Option<u16> {
    endian_u16(data, at, false)
}

/// The little-endian 16-bit number at `at` of `data`.
fn le16(data: &[u8], at: usize) -> Option<u16> {
    endian_u16(data, at, true)
}

/// The little-endian 32-bit number at `at` of `data`.
fn le32(data: &[u8], at: usize) -> Option<u32> {
    endian_u32(data, at, true)
}

/// Reads a `u16` at `at` in `data` with little-endian (`le = true`) or big-endian byte order.
fn endian_u16(data: &[u8], at: usize, le: bool) -> Option<u16> {
    let bytes: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(if le {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    })
}

/// Reads a `u32` at `at` in `data` with little-endian (`le = true`) or big-endian byte order.
fn endian_u32(data: &[u8], at: usize, le: bool) -> Option<u32> {
    let bytes: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
}

#[cfg(test)]
mod tests {
    use crate::PaletteClass;

    use super::{
        DensityUnit, bmp_header, bmp_pixels, jpeg_frame, jpeg_header, png_can_be_clear, png_header,
        png_palette_class, tiff_header, tiff_pixels,
    };

    /// A PNG file's signature and chunks, each with a CRC of zeros, which the reader does not
    /// check.
    fn png(chunks: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, body) in chunks {
            let length = u32::try_from(body.len()).unwrap();
            file.extend_from_slice(&length.to_be_bytes());
            file.extend_from_slice(kind);
            file.extend_from_slice(body);
            file.extend_from_slice(&[0; 4]);
        }
        file
    }

    fn ihdr(width: u32, height: u32) -> Vec<u8> {
        let mut body = width.to_be_bytes().to_vec();
        body.extend_from_slice(&height.to_be_bytes());
        body.extend_from_slice(&[8, 2, 0, 0, 0]);
        body
    }

    /// A header chunk of a palette of `depth` bits.
    fn palette_ihdr(depth: u8) -> Vec<u8> {
        let mut body = ihdr(4, 4);
        body[8..10].copy_from_slice(&[depth, 3]);
        body
    }

    /// The class of a palette PNG of `depth` bits with the entries `entries`, its `tRNS`
    /// chunk when `clear`, and its chunks before and after the data.
    fn class(depth: u8, entries: &[u8], clear: bool) -> Option<PaletteClass> {
        let mut chunks = vec![
            (&b"IHDR"[..], palette_ihdr(depth)),
            (b"PLTE", entries.to_vec()),
        ];
        if clear {
            chunks.push((b"tRNS", vec![255]));
        }
        chunks.push((b"IDAT", vec![0]));
        png_palette_class(&png(&chunks))
    }

    #[test]
    fn png_palette_class_from_its_depth_its_entries_and_its_transparency() {
        let (gray, color) = (&[0, 0, 0, 255, 255, 255][..], &[0, 0, 0, 40, 90, 170][..]);
        let (one, four, eight) = (
            Some(PaletteClass::OneBit),
            Some(PaletteClass::FourBitColor),
            Some(PaletteClass::EightBitColor),
        );
        // Each case: bits, entries, a tRNS chunk, and the class. Any tRNS chunk takes the
        // class away, also one of an opaque entry.
        let cases = [
            (1, gray, false, one),
            (1, color, false, one),
            (2, color, false, None),
            (4, color, false, four),
            (4, gray, false, None),
            (8, color, false, eight),
            (8, gray, false, None),
            (1, gray, true, None),
            (8, color, true, None),
        ];
        for (depth, entries, clear, expected) in cases {
            assert_eq!(class(depth, entries, clear), expected);
        }
    }

    #[test]
    fn png_palette_class_needs_a_palette_before_the_data() {
        let rgb = png(&[(b"IHDR", ihdr(4, 4)), (b"IDAT", vec![0])]);
        assert_eq!(png_palette_class(&rgb), None);
        let color = vec![0, 0, 0, 40, 90, 170];
        let late = png(&[
            (b"IHDR", palette_ihdr(8)),
            (b"IDAT", vec![0]),
            (b"PLTE", color.clone()),
        ]);
        assert_eq!(png_palette_class(&late), None);
        // A tRNS chunk after the data does not count.
        let after = png(&[
            (b"IHDR", palette_ihdr(8)),
            (b"PLTE", color),
            (b"IDAT", vec![0]),
            (b"tRNS", vec![0]),
        ]);
        assert_eq!(png_palette_class(&after), Some(PaletteClass::EightBitColor));
    }

    #[test]
    fn png_palette_class_recognizes_one_bit_grayscale_without_trns() {
        let mut gray1 = ihdr(4, 4);
        gray1[8..10].copy_from_slice(&[1, 0]);
        let plain = png(&[(b"IHDR", gray1.clone()), (b"IDAT", vec![0])]);
        let with_trns = png(&[
            (b"IHDR", gray1.clone()),
            (b"tRNS", vec![0, 1]),
            (b"IDAT", vec![0]),
        ]);
        let mut gray4 = ihdr(4, 4);
        gray4[8..10].copy_from_slice(&[4, 0]);
        let four_bit = png(&[(b"IHDR", gray4), (b"IDAT", vec![0])]);
        assert_eq!(png_palette_class(&plain), Some(PaletteClass::OneBit));
        assert_eq!(png_palette_class(&with_trns), None);
        assert_eq!(png_palette_class(&four_bit), None);
    }

    /// Whether a PNG file of the color type `color_type` can be clear, with a transparency
    /// chunk before its data (`Some(true)`), after it (`Some(false)`) or none.
    fn typed_can_be_clear(color_type: u8, transparency: Option<bool>) -> Option<bool> {
        let mut header = ihdr(4, 4);
        header[9] = color_type;
        let mut chunks = vec![(&b"IHDR"[..], header)];
        if transparency == Some(true) {
            chunks.push((b"tRNS", vec![0, 0]));
        }
        chunks.push((b"IDAT", vec![0]));
        if transparency == Some(false) {
            chunks.push((b"tRNS", vec![0, 0]));
        }
        png_can_be_clear(&png(&chunks))
    }

    #[test]
    fn png_can_be_clear_by_its_alpha_sample_or_a_transparency_chunk_before_the_data() {
        // The color type, the place of a transparency chunk, and whether the file can be clear;
        // a transparency chunk after the data does not count.
        let cases = [
            (2, None, true),
            (0, None, true),
            (3, None, true),
            (6, None, false),
            (4, None, false),
            (2, Some(true), false),
            (3, Some(true), false),
            (2, Some(false), true),
        ];
        for (color_type, transparency, opaque) in cases {
            assert_eq!(
                typed_can_be_clear(color_type, transparency),
                Some(!opaque),
                "{color_type} {transparency:?}"
            );
        }
        assert_eq!(png_can_be_clear(b"not a png"), None);
    }

    fn phys(x: u32, y: u32, unit: u8) -> Vec<u8> {
        let mut body = x.to_be_bytes().to_vec();
        body.extend_from_slice(&y.to_be_bytes());
        body.push(unit);
        body
    }

    #[test]
    fn png_gives_its_pixels_and_its_density_before_the_data() {
        let file = png(&[
            (b"IHDR", ihdr(300, 200)),
            (b"tEXt", b"a".to_vec()),
            (b"pHYs", phys(3_780, 2_835, 1)),
            (b"IDAT", Vec::new()),
        ]);
        let header = png_header(&file).unwrap();
        assert_eq!(header.pixels, (300, 200));
        assert_eq!(header.density, Some((3_780, 2_835, DensityUnit::Meter)));
    }

    #[test]
    fn png_density_after_the_data_or_without_a_unit_counts_as_none() {
        let late = png(&[
            (b"IHDR", ihdr(3, 2)),
            (b"IDAT", Vec::new()),
            (b"pHYs", phys(3_780, 3_780, 1)),
        ]);
        assert_eq!(png_header(&late).unwrap().density, None);
        let aspect = png(&[(b"IHDR", ihdr(3, 2)), (b"pHYs", phys(1, 2, 0))]);
        assert_eq!(png_header(&aspect).unwrap().density, None);
        let zero = png(&[(b"IHDR", ihdr(3, 2)), (b"pHYs", phys(0, 3_780, 1))]);
        assert_eq!(png_header(&zero).unwrap().density, None);
        let mut cut = png(&[(b"IHDR", ihdr(3, 2)), (b"pHYs", phys(3_780, 3_780, 1))]);
        cut.truncate(cut.len() - 8);
        assert_eq!(png_header(&cut).unwrap().pixels, (3, 2));
        assert_eq!(png_header(&cut).unwrap().density, None);
    }

    #[test]
    fn png_without_its_header_chunk_first_has_no_header() {
        let file = png(&[(b"pHYs", phys(1, 1, 1)), (b"IHDR", ihdr(3, 2))]);
        assert_eq!(png_header(&file), None);
    }

    /// A JPEG file's start, an `APP0` segment with `app0`, and a baseline frame header of
    /// `width` by `height` pixels.
    fn jpeg(app0: &[u8], width: u16, height: u16) -> Vec<u8> {
        let mut file = vec![0xff, 0xd8, 0xff, 0xe0];
        file.extend_from_slice(&u16::try_from(app0.len() + 2).unwrap().to_be_bytes());
        file.extend_from_slice(app0);
        file.extend_from_slice(&[0xff, 0xc0, 0, 11, 8]);
        file.extend_from_slice(&height.to_be_bytes());
        file.extend_from_slice(&width.to_be_bytes());
        file.extend_from_slice(&[1, 1, 0x11, 0]);
        file
    }

    #[test]
    fn jpeg_gives_its_pixels_and_its_jfif_density() {
        let per_inch = jpeg(b"JFIF\0\x01\x02\x01\x00\x48\x00\x90\0\0", 640, 480);
        let header = jpeg_header(&per_inch).unwrap();
        assert_eq!(header.pixels, (640, 480));
        assert_eq!(header.density, Some((72, 144, DensityUnit::Inch)));
        let per_cm = jpeg(b"JFIF\0\x01\x02\x02\x00\x76\x00\x76\0\0", 4, 3);
        assert_eq!(
            jpeg_header(&per_cm).unwrap().density,
            Some((118, 118, DensityUnit::Centimeter))
        );
        let aspect = jpeg(b"JFIF\0\x01\x02\x00\x00\x01\x00\x01\0\0", 4, 3);
        assert_eq!(jpeg_header(&aspect).unwrap().density, None);
        let other = jpeg(b"JFXX\0\x01\x02\x01\x00\x48\x00\x48\0\0", 4, 3);
        assert_eq!(jpeg_header(&other).unwrap().density, None);
    }

    #[test]
    fn jpeg_skips_fill_bytes_before_markers_and_reports_frame_details() {
        let mut file = vec![0xff, 0xd8, 0xff, 0xff, 0xff, 0xe0, 0, 16];
        file.extend_from_slice(b"JFIF\0\x01\x02\x01\x00\x60\x00\x60\0\0");
        file.extend_from_slice(&[0xff, 0xff, 0xc2, 0, 17, 8, 0, 20, 0, 30, 3]);
        file.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        let frame = jpeg_frame(&file).unwrap();
        assert_eq!(frame.marker, 0xc2);
        assert_eq!(frame.precision, 8);
        assert_eq!(frame.pixels, (30, 20));
        assert_eq!(frame.components, 3);
        assert_eq!(frame.density, Some((96, 96, DensityUnit::Inch)));
        assert_eq!(frame.component_fields.len(), 9);
        assert_eq!(jpeg_header(&file).unwrap().pixels, (30, 20));
    }

    #[test]
    fn jpeg_cut_short_has_no_header() {
        assert_eq!(jpeg_header(b"\xff\xd8\xff\xe0 cut short"), None);
    }

    #[test]
    fn bmp_core_header_reads_pixels_and_header() {
        // 12-byte BITMAPCOREHEADER: 16x24, 1 plane, 24 bpp.
        let mut core = Vec::new();
        core.extend_from_slice(b"BM");
        core.extend_from_slice(&26_u32.to_le_bytes());
        core.extend_from_slice(&0_u32.to_le_bytes());
        core.extend_from_slice(&26_u32.to_le_bytes());
        core.extend_from_slice(&12_u32.to_le_bytes());
        core.extend_from_slice(&16_u16.to_le_bytes());
        core.extend_from_slice(&24_u16.to_le_bytes());
        core.extend_from_slice(&1_u16.to_le_bytes());
        core.extend_from_slice(&24_u16.to_le_bytes());
        assert_eq!(bmp_pixels(&core), Some((16, 24)));
        let parsed = bmp_header(&core).unwrap();
        assert_eq!(parsed.pixels, (16, 24));
        assert_eq!(parsed.palette, None);
        assert!(parsed.truecolor);
    }

    #[test]
    fn bmp_info_header_reads_pixels_and_header() {
        // 40-byte BITMAPINFOHEADER with top-down negative height: 32x(-48), 1-bpp palette.
        let mut info = Vec::new();
        info.extend_from_slice(b"BM");
        info.extend_from_slice(&62_u32.to_le_bytes());
        info.extend_from_slice(&0_u32.to_le_bytes());
        info.extend_from_slice(&62_u32.to_le_bytes());
        info.extend_from_slice(&40_u32.to_le_bytes());
        info.extend_from_slice(&32_i32.to_le_bytes());
        info.extend_from_slice(&(-48_i32).to_le_bytes());
        info.extend_from_slice(&1_u16.to_le_bytes());
        info.extend_from_slice(&1_u16.to_le_bytes());
        info.resize(54, 0);
        assert_eq!(bmp_pixels(&info), Some((32, 48)));
        let parsed = bmp_header(&info).unwrap();
        assert_eq!(parsed.pixels, (32, 48));
        assert_eq!(parsed.palette, Some(PaletteClass::OneBit));
        assert!(!parsed.truecolor);
    }

    #[test]
    fn tiff_header_reads_first_ifd_dimensions_palette_and_rgb() {
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II*\0");
        tiff.extend_from_slice(&8_u32.to_le_bytes());
        // 4 IFD entries: width=40, height=25, bps=1, photometric=1 (BlackIsZero).
        tiff.extend_from_slice(&4_u16.to_le_bytes());
        for (tag, val) in [(256_u16, 40_u32), (257, 25), (258, 1), (262, 1)] {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&4_u16.to_le_bytes()); // LONG
            tiff.extend_from_slice(&1_u32.to_le_bytes());
            tiff.extend_from_slice(&val.to_le_bytes());
        }
        assert_eq!(tiff_pixels(&tiff), Some((40, 25)));
        let parsed = tiff_header(&tiff).unwrap();
        assert_eq!(parsed.pixels, (40, 25));
        assert_eq!(parsed.palette, Some(PaletteClass::OneBit));
        assert!(!parsed.rgb);
    }
}
