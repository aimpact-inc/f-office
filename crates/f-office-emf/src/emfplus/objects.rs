//! Parsers for MS-EMFPLUS graphics objects (`EmfPlusObject`, record `0x4008`): `Brush`, `Pen`,
//! `Path`, `Region`, `Image`, `Font`, `StringFormat` and `ImageAttributes`.

use f_office_paint::stroke::StrokeCap;

use crate::stroke::Join;

use crate::geometry::Point;

use super::image::{EpBitmap, EpMetafile, parse_image, parse_metafile};
use super::read::{Argb, Cursor, EpRect};

/// Maximum number of points in a single `EmfPlusPath`.
const MAX_PATH_POINTS: usize = 262_144;

/// Maximum number of dashes or compound entries in a single `EmfPlusPen`.
const MAX_PEN_ENTRIES: usize = 256;

/// EMF+ object type codes (MS-EMFPLUS 2.1.1.22 `ObjectType`).
pub(super) const OBJ_BRUSH: u8 = 1;
pub(super) const OBJ_PEN: u8 = 2;
pub(super) const OBJ_PATH: u8 = 3;
pub(super) const OBJ_REGION: u8 = 4;
pub(super) const OBJ_IMAGE: u8 = 5;
pub(super) const OBJ_FONT: u8 = 6;
pub(super) const OBJ_STRING_FORMAT: u8 = 7;
pub(super) const OBJ_IMAGE_ATTRIBUTES: u8 = 8;

/// The longest family name of an `EmfPlusFont` that the player reads, in UTF-16 code units.
const MAX_FAMILY_UNITS: usize = 256;

/// EMF+ font styles (MS-EMFPLUS 2.1.2.6 `FontStyle`).
const STYLE_BOLD: u32 = 0x1;
const STYLE_ITALIC: u32 = 0x2;
const STYLE_UNDERLINE: u32 = 0x4;
const STYLE_STRIKEOUT: u32 = 0x8;

/// The string format flags (MS-EMFPLUS 2.1.2.8 `StringFormatFlags`) that change nothing on a
/// line laid out at a point from its start: no fit to the black box, the trailing spaces
/// measured, no wrap, the line limit and no clip.
const PLAIN_FORMAT_FLAGS: u32 = 0x0004 | 0x0800 | 0x1000 | 0x2000 | 0x4000;

/// The digit substitutions (MS-EMFPLUS 2.1.1.32 `StringDigitSubstitution`) that keep the
/// digits of the string: the user's (`0`), which the language of a plain format leaves as
/// they are, and none (`1`).
const PLAIN_DIGITS: [u32; 2] = [0, 1];

/// EMF+ brush types (MS-EMFPLUS 2.1.1.3 `BrushType`).
const BRUSH_SOLID: u32 = 0;

/// EMF+ line styles (MS-EMFPLUS 2.1.1.19 `LineStyle`).
const LINE_STYLE_SOLID: u32 = 0;
const LINE_STYLE_DASH: u32 = 1;
const LINE_STYLE_DOT: u32 = 2;
const LINE_STYLE_DASH_DOT: u32 = 3;
const LINE_STYLE_DASH_DOT_DOT: u32 = 4;
const LINE_STYLE_CUSTOM: u32 = 5;

/// EMF+ pen data optional-field flags (MS-EMFPLUS 2.1.2.7 `PenData`).
const PEN_TRANSFORM: u32 = 0x0001;
const PEN_START_CAP: u32 = 0x0002;
const PEN_END_CAP: u32 = 0x0004;
const PEN_JOIN: u32 = 0x0008;
const PEN_MITER_LIMIT: u32 = 0x0010;
const PEN_LINE_STYLE: u32 = 0x0020;
const PEN_DASHED_LINE_CAP: u32 = 0x0040;
const PEN_DASHED_LINE_OFFSET: u32 = 0x0080;
const PEN_DASHED_LINE: u32 = 0x0100;
const PEN_ALIGNMENT: u32 = 0x0200;
const PEN_COMPOUND_LINE: u32 = 0x0400;
const PEN_CUSTOM_START_CAP: u32 = 0x0800;
const PEN_CUSTOM_END_CAP: u32 = 0x1000;

// `LineJoinType` (MS-EMFPLUS 2.1.1.19).
const LINE_JOIN_MITER: u32 = 0;
const LINE_JOIN_BEVEL: u32 = 1;
const LINE_JOIN_ROUND: u32 = 2;
const LINE_JOIN_MITER_CLIPPED: u32 = 3;

/// EMF+ region node types (MS-EMFPLUS 2.1.1.27 `RegionNodeDataType`).
const REGION_RECT: u32 = 0x1000_0000;
const REGION_PATH: u32 = 0x1000_0001;
const REGION_EMPTY: u32 = 0x1000_0002;
const REGION_INFINITE: u32 = 0x1000_0003;

/// A parsed EMF+ graphics object stored in the 64-slot object table.
#[derive(Clone, Debug)]
pub(super) enum EpObject {
    Brush(EpBrush),
    Pen(EpPen),
    Path(EpPath),
    Region(EpRegion),
    Image(EpBitmap),
    /// An image that holds an EMF file.
    Metafile(EpMetafile),
    Font(EpFont),
    StringFormat(EpStringFormat),
    /// Image attributes, which change nothing that the player draws.
    ImageAttributes,
}

/// A parsed EMF+ font (`EmfPlusFont`, MS-EMFPLUS 2.2.1.3).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EpFont {
    /// The height of the font's em, in `unit`.
    pub(super) em: f64,
    /// The unit of the em (MS-EMFPLUS 2.1.1.33 `UnitType`).
    pub(super) unit: u32,
    pub(super) bold: bool,
    pub(super) italic: bool,
    /// Whether the font underlines or strikes through its text.
    pub(super) lined: bool,
    /// The font's family name.
    pub(super) family: String,
}

/// How an EMF+ string format (`EmfPlusStringFormat`, MS-EMFPLUS 2.2.1.9) lays out a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EpStringFormat {
    /// From the line's start, left to right and level, at the near side both ways, with no
    /// margins, no extra tracking, no tab stops, no hotkey prefix and the string's own digits.
    Plain,
    /// Any other layout, which the player does not lay out.
    Other,
}

/// An EMF+ brush (solid color; non-solid brushes fail closed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EpBrush {
    Solid(Argb),
}

/// Dash pattern style of an EMF+ pen.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum EpDashStyle {
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
    Custom(Vec<f64>),
}

/// A parsed EMF+ pen (`EmfPlusPen`, MS-EMFPLUS 2.2.1.7).
#[derive(Clone, Debug)]
pub(super) struct EpPen {
    pub(super) color: Argb,
    pub(super) width: f64,
    pub(super) unit: u32,
    pub(super) cap: StrokeCap,
    pub(super) join: Join,
    pub(super) dash: EpDashStyle,
    /// The start and end caps of a dashed pen's line, which shape the start of its first dash and
    /// the end of a last dash that reaches the line's end; flat when the pen states none.
    pub(super) line_caps: (StrokeCap, StrokeCap),
    /// The ends of every other dash of a dashed pen.
    pub(super) dash_cap: StrokeCap,
}

/// A parsed EMF+ path (`EmfPlusPath`, MS-EMFPLUS 2.2.1.6).
#[derive(Clone, Debug)]
pub(super) struct EpPath {
    pub(super) points: Vec<Point>,
    pub(super) types: Vec<u8>,
    pub(super) winding: bool,
}

/// A parsed EMF+ region (`EmfPlusRegion`, MS-EMFPLUS 2.2.1.8).
#[derive(Clone, Debug)]
pub(super) enum EpRegion {
    Infinite,
    Empty,
    Rect(EpRect),
    Path(EpPath),
}

/// Parses an EMF+ object of `object_type` from `data`. Returns `None` on any unsupported object
/// type or malformed payload so the player fails closed to GDI.
pub(super) fn parse_object(object_type: u8, data: &[u8]) -> Option<EpObject> {
    let mut cursor = Cursor::new(data);
    match object_type {
        OBJ_BRUSH => parse_brush(&mut cursor).map(EpObject::Brush),
        OBJ_PEN => parse_pen(&mut cursor).map(EpObject::Pen),
        OBJ_PATH => parse_path(&mut cursor).map(EpObject::Path),
        OBJ_REGION => parse_region(&mut cursor).map(EpObject::Region),
        OBJ_IMAGE => parse_image(&mut cursor)
            .map(EpObject::Image)
            .or_else(|| parse_metafile(&mut Cursor::new(data)).map(EpObject::Metafile)),
        OBJ_FONT => parse_font(&mut cursor).map(EpObject::Font),
        OBJ_STRING_FORMAT => parse_string_format(&mut cursor).map(EpObject::StringFormat),
        OBJ_IMAGE_ATTRIBUTES => Some(EpObject::ImageAttributes),
        _ => None,
    }
}

/// Parses an `EmfPlusFont` (MS-EMFPLUS 2.2.1.3); `None` for an em that is not a positive
/// size.
fn parse_font(cursor: &mut Cursor<'_>) -> Option<EpFont> {
    let _version = cursor.u32()?;
    let em = cursor.f32()?;
    let unit = cursor.u32()?;
    let style = cursor.u32()?;
    let _reserved = cursor.u32()?;
    let length = usize::try_from(cursor.u32()?).ok()?;
    if !(em.is_finite() && em > 0.0) || length > MAX_FAMILY_UNITS {
        return None;
    }
    Some(EpFont {
        em,
        unit,
        bold: style & STYLE_BOLD != 0,
        italic: style & STYLE_ITALIC != 0,
        lined: style & (STYLE_UNDERLINE | STYLE_STRIKEOUT) != 0,
        family: cursor.utf16(length)?,
    })
}

/// The fields of an `EmfPlusStringFormat` (MS-EMFPLUS 2.2.1.9) that decide its layout.
struct FormatFields {
    flags: u32,
    alignment: u32,
    line_alignment: u32,
    digits: u32,
    hotkey: u32,
    leading: f64,
    trailing: f64,
    tracking: f64,
    tab_stops: u32,
}

impl FormatFields {
    fn read(cursor: &mut Cursor<'_>) -> Option<Self> {
        let _version = cursor.u32()?;
        let flags = cursor.u32()?;
        let _language = cursor.u32()?;
        let alignment = cursor.u32()?;
        let line_alignment = cursor.u32()?;
        let digits = cursor.u32()?;
        let _digit_language = cursor.u32()?;
        let _first_tab = cursor.f32()?;
        let hotkey = cursor.u32()?;
        let leading = cursor.f32()?;
        let trailing = cursor.f32()?;
        let tracking = cursor.f32()?;
        let _trimming = cursor.u32()?;
        let tab_stops = cursor.u32()?;
        Some(Self {
            flags,
            alignment,
            line_alignment,
            digits,
            hotkey,
            leading,
            trailing,
            tracking,
            tab_stops,
        })
    }

    /// Whether the format lays a line out as [`EpStringFormat::Plain`] says. The tracking comes
    /// from an `f32`, so a difference from 1 below `f64::EPSILON` means that it is exactly 1.
    fn is_plain(&self) -> bool {
        self.flags & !PLAIN_FORMAT_FLAGS == 0
            && (
                self.alignment,
                self.line_alignment,
                self.hotkey,
                self.tab_stops,
            ) == (0, 0, 0, 0)
            && PLAIN_DIGITS.contains(&self.digits)
            && self.leading == 0.0
            && self.trailing == 0.0
            && (self.tracking - 1.0).abs() < f64::EPSILON
    }
}

/// Parses an `EmfPlusStringFormat` (MS-EMFPLUS 2.2.1.9) into the layout that it asks for.
fn parse_string_format(cursor: &mut Cursor<'_>) -> Option<EpStringFormat> {
    Some(if FormatFields::read(cursor)?.is_plain() {
        EpStringFormat::Plain
    } else {
        EpStringFormat::Other
    })
}

/// Parses an `EmfPlusBrush` (MS-EMFPLUS 2.2.1.1). Only `BrushTypeSolidColor (0)` is accepted.
fn parse_brush(cursor: &mut Cursor<'_>) -> Option<EpBrush> {
    let _version = cursor.u32()?;
    let brush_type = cursor.u32()?;
    if brush_type != BRUSH_SOLID {
        return None;
    }
    Some(EpBrush::Solid(cursor.argb()?))
}

/// Parses an `EmfPlusPen` (MS-EMFPLUS 2.2.1.7) with all 13 optional `EmfPlusPenData` fields.
fn parse_pen(cursor: &mut Cursor<'_>) -> Option<EpPen> {
    let _version = cursor.u32()?;
    let pen_type = cursor.u32()?;
    if pen_type != 0 {
        return None;
    }
    let flags = cursor.u32()?;
    let unit = cursor.u32()?;
    let width = cursor.f32()?;
    if width < 0.0 {
        return None;
    }
    let ((cap, join, line_caps), (dash, dash_cap)) = parse_pen_optional(cursor, flags)?;
    let EpBrush::Solid(color) = parse_brush(cursor)?;
    Some(EpPen {
        color,
        width,
        unit,
        cap,
        join,
        dash,
        line_caps,
        dash_cap,
    })
}

/// Reads optional `EmfPlusPenData` fields in MS-EMFPLUS 2.2.1.7 bit order (`0x0001..=0x1000`).
/// Fails closed on pen transforms, compound lines, and custom start/end caps.
/// The cap of a pen's solid lines, its join, and its start and end caps apart, of
/// `parse_pen_caps_and_join`.
type PenCaps = (StrokeCap, Join, (StrokeCap, StrokeCap));

/// The dashes of a pen and the cap of their ends, of `parse_pen_dash`.
type PenDashes = (EpDashStyle, StrokeCap);

fn parse_pen_optional(cursor: &mut Cursor<'_>, flags: u32) -> Option<(PenCaps, PenDashes)> {
    const UNSUPPORTED_PEN_FLAGS: u32 =
        PEN_TRANSFORM | PEN_COMPOUND_LINE | PEN_CUSTOM_START_CAP | PEN_CUSTOM_END_CAP;
    if flags & UNSUPPORTED_PEN_FLAGS != 0 {
        return None;
    }
    let shape = parse_pen_caps_and_join(cursor, flags)?;
    let dash = parse_pen_dash(cursor, flags)?;
    let _alignment = read_flag_u32(cursor, flags, PEN_ALIGNMENT)?;
    Some((shape, dash))
}

/// The cap of a pen's solid lines (its start cap, else its end cap, else flat), its join
/// (`LineJoinType`, MS-EMFPLUS 2.1.1.19), and its start and end caps apart (`LineCapType`,
/// MS-EMFPLUS 2.1.1.18); `None` for a join of no known type. A pen that states no join draws
/// miter joins.
fn parse_pen_caps_and_join(cursor: &mut Cursor<'_>, flags: u32) -> Option<PenCaps> {
    let start_cap = read_flag_u32(cursor, flags, PEN_START_CAP)?;
    let end_cap = read_flag_u32(cursor, flags, PEN_END_CAP)?;
    let join = match read_flag_u32(cursor, flags, PEN_JOIN)? {
        LINE_JOIN_MITER | LINE_JOIN_MITER_CLIPPED => Join::Miter,
        LINE_JOIN_BEVEL => Join::Bevel,
        LINE_JOIN_ROUND => Join::Round,
        _ => return None,
    };
    if flags & PEN_MITER_LIMIT != 0 {
        let _miter = cursor.f32()?;
    }
    let cap = if flags & PEN_START_CAP != 0 {
        start_cap
    } else if flags & PEN_END_CAP != 0 {
        end_cap
    } else {
        0
    };
    Some((
        line_cap(cap),
        join,
        (line_cap(start_cap), line_cap(end_cap)),
    ))
}

/// The dashes of a pen and their ends: its dash array when it gives one, whatever line style it
/// states, else its stated line style, else solid; round ends for a dash cap of 2
/// (`DashCapRound`), else flat.
fn parse_pen_dash(cursor: &mut Cursor<'_>, flags: u32) -> Option<PenDashes> {
    let line_style = if flags & PEN_LINE_STYLE != 0 {
        cursor.u32()?
    } else if flags & PEN_DASHED_LINE != 0 {
        LINE_STYLE_CUSTOM
    } else {
        LINE_STYLE_SOLID
    };
    let dash_cap = match read_flag_u32(cursor, flags, PEN_DASHED_LINE_CAP)? {
        2 => StrokeCap::Round,
        _ => StrokeCap::Flat,
    };
    if flags & PEN_DASHED_LINE_OFFSET != 0 {
        let _offset = cursor.f32()?;
    }
    let custom_dashes = if flags & PEN_DASHED_LINE != 0 {
        Some(read_f32_array(cursor, MAX_PEN_ENTRIES)?)
    } else {
        None
    };
    Some((map_dash_style(line_style, custom_dashes), dash_cap))
}

fn read_flag_u32(cursor: &mut Cursor<'_>, flags: u32, bit: u32) -> Option<u32> {
    if flags & bit != 0 {
        cursor.u32()
    } else {
        Some(0)
    }
}

fn read_f32_array(cursor: &mut Cursor<'_>, limit: usize) -> Option<Vec<f64>> {
    let count = usize::try_from(cursor.u32()?).ok()?;
    if count > limit {
        return None;
    }
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(cursor.f32()?);
    }
    Some(values)
}

/// Maps MS-EMFPLUS `LineCapType` (`0=Flat, 1=Square, 2=Round, ...`) to `StrokeCap`.
const fn line_cap(cap: u32) -> StrokeCap {
    match cap {
        1 | 0x11 => StrokeCap::Square,
        2 | 0x12 => StrokeCap::Round,
        _ => StrokeCap::Flat,
    }
}

fn map_dash_style(style: u32, custom: Option<Vec<f64>>) -> EpDashStyle {
    if let Some(entries) = custom.as_ref().filter(|entries| !entries.is_empty()) {
        return EpDashStyle::Custom(entries.clone());
    }
    match style {
        LINE_STYLE_DASH => EpDashStyle::Dash,
        LINE_STYLE_DOT => EpDashStyle::Dot,
        LINE_STYLE_DASH_DOT => EpDashStyle::DashDot,
        LINE_STYLE_DASH_DOT_DOT => EpDashStyle::DashDotDot,
        LINE_STYLE_CUSTOM => match custom {
            Some(entries) if !entries.is_empty() => EpDashStyle::Custom(entries),
            _ => EpDashStyle::Solid,
        },
        _ => EpDashStyle::Solid,
    }
}

/// Parses an `EmfPlusPath` (MS-EMFPLUS 2.2.1.6): float, compressed `i16`, or relative points,
/// plus plain or RLE point types and GDI+ winding flag (`0x2000`).
fn parse_path(cursor: &mut Cursor<'_>) -> Option<EpPath> {
    let _version = cursor.u32()?;
    let count = usize::try_from(cursor.u32()?).ok()?;
    if count > MAX_PATH_POINTS {
        return None;
    }
    let flags = u16::try_from(cursor.u32()? & 0xFFFF).ok()?;
    let points = cursor.points(count, flags)?;
    let types = if flags & 0x1000 != 0 {
        read_rle_types(cursor, count)?
    } else {
        cursor.take(count)?.to_vec()
    };
    Some(EpPath {
        points,
        types,
        winding: flags & 0x2000 != 0,
    })
}

/// Decodes `EmfPlusPathPointTypeRLE` (MS-EMFPLUS 2.2.2.32) into `count` point-type bytes.
fn read_rle_types(cursor: &mut Cursor<'_>, count: usize) -> Option<Vec<u8>> {
    let mut types = Vec::with_capacity(count);
    while types.len() < count {
        let control = cursor.u8()?;
        let point_type = cursor.u8()?;
        let run = usize::from(control & 0x3F);
        let bezier_run = control & 0x80 != 0;
        if run == 0 || types.len().checked_add(run)? > count {
            return None;
        }
        for _ in 0..run {
            let value = if bezier_run {
                point_type | 0x03
            } else {
                point_type
            };
            types.push(value);
        }
    }
    Some(types)
}

/// Parses an `EmfPlusRegion` (MS-EMFPLUS 2.2.1.8). Leaf nodes (`Rect`, `Path`, `Empty`,
/// `Infinite`) are accepted; binary combine trees fail closed.
fn parse_region(cursor: &mut Cursor<'_>) -> Option<EpRegion> {
    let _version = cursor.u32()?;
    let node_count = cursor.u32()?;
    if node_count != 0 {
        return None;
    }
    match cursor.u32()? {
        REGION_RECT => cursor.rect_f().map(EpRegion::Rect),
        REGION_PATH => {
            let size = usize::try_from(cursor.u32()?).ok()?;
            let bytes = cursor.take(size)?;
            let mut inner = Cursor::new(bytes);
            parse_path(&mut inner).map(EpRegion::Path)
        }
        REGION_EMPTY => Some(EpRegion::Empty),
        REGION_INFINITE => Some(EpRegion::Infinite),
        _ => None,
    }
}
