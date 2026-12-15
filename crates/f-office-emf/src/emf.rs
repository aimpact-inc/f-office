//! The decoder of EMF records (MS-EMF): each record becomes one [`Command`] for the player,
//! read once from its fields.
//!
//! The decoder warns of the values of a record's fields that the player reads or keeps in
//! another way than the record asks, such as a fill mode outside the two or a pen of a dashed
//! style; the player warns of what it draws in another way in its state, such as a bitmap under
//! a turned transform.

use f_office_paint::Rgb;
use f_office_units::Length;

use crate::character_set::CharacterSet;
use crate::codes;
use crate::command::{
    ArcDirection, ArcKind, BoxFill, ClipChange, Combine, Command, Decoded, Draw, Font,
    GradientMesh, GradientVertex, GraphicsMode, Object, ObjectChange, Pen, PenEnds, Raster,
    Restore, Scale, Shape, TextClip, TextLine, TextUnits, WorldChange, bk_mode, brush, fill_mode,
    honour, kept, map_mode, mix_mode, pen, pen_cap, pen_join, pen_style, plain_brush, sourceless,
    supported_pen_style, text_align, text_background, window_extent,
};
use crate::geometry::{Part, Point, Rectangle, Size};
use crate::map::{Affine, Header, Mapping};
use crate::player::Player;
use crate::read::{Record, color, records};
use crate::{Drawing, Frame, Warned, Warning, Warnings};

/// The record types of MS-EMF 2.3 that draw, cut the drawing or build a path: the bitmap,
/// clipping, drawing, escape, OpenGL and path bracket records, with `EMR_INVERTRGN`, which
/// paints, and the pattern brushes, whose fills would take another brush. A record of one of
/// these types that the decoder does not read is a skipped record; one of another type, such
/// as a comment, a palette or a mode that the player does not need, is not.
const DRAWS: &[u32] = &[
    // Bitmap records.
    codes::EMR_BITBLT,
    codes::EMR_STRETCHBLT,
    codes::EMR_MASKBLT,
    codes::EMR_PLGBLT,
    codes::EMR_SETDIBITSTODEVICE,
    codes::EMR_STRETCHDIBITS,
    codes::EMR_ALPHABLEND,
    codes::EMR_TRANSPARENTBLT,
    // Clipping records.
    codes::EMR_OFFSETCLIPRGN,
    codes::EMR_SETMETARGN,
    codes::EMR_EXCLUDECLIPRECT,
    codes::EMR_INTERSECTCLIPRECT,
    codes::EMR_SELECTCLIPPATH,
    codes::EMR_EXTSELECTCLIPRGN,
    // Drawing records.
    codes::EMR_POLYBEZIER,
    codes::EMR_POLYGON,
    codes::EMR_POLYLINE,
    codes::EMR_POLYBEZIERTO,
    codes::EMR_POLYLINETO,
    codes::EMR_POLYPOLYLINE,
    codes::EMR_POLYPOLYGON,
    codes::EMR_SETPIXELV,
    codes::EMR_ANGLEARC,
    codes::EMR_ELLIPSE,
    codes::EMR_RECTANGLE,
    codes::EMR_ROUNDRECT,
    codes::EMR_ARC,
    codes::EMR_CHORD,
    codes::EMR_PIE,
    codes::EMR_EXTFLOODFILL,
    codes::EMR_LINETO,
    codes::EMR_ARCTO,
    codes::EMR_POLYDRAW,
    codes::EMR_FILLPATH,
    codes::EMR_STROKEANDFILLPATH,
    codes::EMR_STROKEPATH,
    codes::EMR_FILLRGN,
    codes::EMR_FRAMERGN,
    codes::EMR_PAINTRGN,
    codes::EMR_EXTTEXTOUTA,
    codes::EMR_EXTTEXTOUTW,
    codes::EMR_POLYBEZIER16,
    codes::EMR_POLYGON16,
    codes::EMR_POLYLINE16,
    codes::EMR_POLYBEZIERTO16,
    codes::EMR_POLYLINETO16,
    codes::EMR_POLYPOLYLINE16,
    codes::EMR_POLYPOLYGON16,
    codes::EMR_POLYDRAW16,
    codes::EMR_POLYTEXTOUTA,
    codes::EMR_POLYTEXTOUTW,
    codes::EMR_SMALLTEXTOUT,
    codes::EMR_GRADIENTFILL,
    // Escape records.
    codes::EMR_DRAWESCAPE,
    codes::EMR_EXTESCAPE,
    codes::EMR_NAMEDESCAPE,
    // OpenGL records.
    codes::EMR_GLSRECORD,
    codes::EMR_GLSBOUNDEDRECORD,
    // Path bracket records.
    codes::EMR_BEGINPATH,
    codes::EMR_ENDPATH,
    codes::EMR_CLOSEFIGURE,
    codes::EMR_FLATTENPATH,
    codes::EMR_WIDENPATH,
    codes::EMR_ABORTPATH,
    // A record that paints, and the pattern brushes.
    codes::EMR_INVERTRGN,
    codes::EMR_CREATEMONOBRUSH,
    codes::EMR_CREATEDIBPATTERNBRUSHPT,
];

/// The offset of the region data of `EMR_EXTSELECTCLIPRGN` (`RgnData`, MS-EMF 2.2.24), after
/// the record's type, size, data size and mode.
const REGION_DATA: usize = 16;
/// The size of the header of the region data (`RegionDataHeader`, MS-EMF 2.2.25), before its
/// rectangles; a smaller data size is a record without a region.
const REGION_HEADER: usize = 32;
/// The size of one rectangle of a region (`RectL`).
const RECTANGLE: usize = 16;

/// Which span of reference-device pixels of an EMF header's `rclFrame` fills the picture's box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameSpan {
    /// The frame's span alone (`right - left`, `bottom - top` in device pixels).
    #[default]
    Frame,
    /// On each axis, a box of the frame's span and one device pixel, in which the span fills its
    /// nearest whole number of device pixels, a half rounded down, and one: the span alone when
    /// it is a whole number of pixels. A file whose GDI records stand in for EMF+ records that
    /// draw, outside the sections of EMF+ `GetDC` records, keeps the span alone.
    WholePixels,
    /// The frame's span plus one device pixel on both axes when the file holds plain GDI records
    /// without text, palette creation or realization, or an `EMF+` comment; otherwise as
    /// [`FrameSpan::WholePixels`].
    InclusivePlain,
}

/// Plays an EMF file into `frame` and returns what it draws, in order, with the warnings of
/// what it left out. A file without an EMF header gives `None`. Which records are left out
/// depends on the file only, not on the frame.
#[must_use]
pub fn play(file: &[u8], frame: Frame) -> Option<Warned<Vec<Drawing>>> {
    play_with_span(file, frame, FrameSpan::Frame)
}

/// Plays an EMF file into `frame` using `span` to map its header's `rclFrame` into `frame`,
/// returning what it draws with the warnings of what it left out.
#[must_use]
pub fn play_with_span(file: &[u8], frame: Frame, span: FrameSpan) -> Option<Warned<Vec<Drawing>>> {
    if let Some(played) = crate::emfplus::try_play(file, frame) {
        return Some(played);
    }
    let mut list = records(file);
    let first = list.next()?;
    let mut header = header(&first)?;
    match span {
        FrameSpan::InclusivePlain if is_plain_gdi(file) => {
            header.frame.right += 1.0;
            header.frame.bottom += 1.0;
        }
        FrameSpan::WholePixels | FrameSpan::InclusivePlain
            if !crate::emfplus::gdi_stands_in(file) =>
        {
            fill_whole_pixels(&first, &mut header);
        }
        // The span alone, also for GDI records that stand in for EMF+ records that draw.
        FrameSpan::Frame | FrameSpan::WholePixels | FrameSpan::InclusivePlain => {}
    }
    let mut player = Player::new(header, frame, Mapping::default());
    // A device without a size in millimeters counts one pixel to a millimeter.
    let millimeters = first.size(80)?;
    let honoured = millimeters.width > 0.0 && millimeters.height > 0.0;
    honour(player.warnings(), first.record_type, honoured);
    let mut ended = false;
    for record in list {
        ended = record.kind() == codes::EMR_EOF;
        let decoded = decode(&record, player.warnings());
        player.play(record.record_type, decoded);
    }
    Some(player.finish(ended))
}

/// Moves the right and bottom sides of `header`'s frame so that the frame's span f on each axis,
/// in device pixels, fills its nearest whole number of pixels n, a half rounded down, and one,
/// inside a box of f + 1 pixels: the span that fills the box becomes f (f + 1) / (n + 1). An
/// axis whose span is not positive keeps its span.
fn fill_whole_pixels(first: &Record<'_>, header: &mut Header) {
    let fill = |near: f64, far: f64, whole: f64| {
        let span = far - near;
        near + span * (span + 1.0) / (whole + 1.0)
    };
    // The frame's left and right, the device's pixels and its millimeters across, then down.
    if let Some(whole) = whole_pixels(first, (24, 32), (72, 80)) {
        header.frame.right = fill(header.frame.left, header.frame.right, whole);
    }
    if let Some(whole) = whole_pixels(first, (28, 36), (76, 84)) {
        header.frame.bottom = fill(header.frame.top, header.frame.bottom, whole);
    }
}

/// The nearest whole number of device pixels to the span between the sides of the header
/// `first`'s frame at the byte offsets `sides`, a half rounded down, on a device whose pixels and
/// millimeters are at the byte offsets `device`; `None` when the span is not positive. It comes
/// from the header's integers, so that a span of exactly one half rounds down.
fn whole_pixels(
    first: &Record<'_>,
    (near, far): (usize, usize),
    (pixels, millimeters): (usize, usize),
) -> Option<f64> {
    let hundredths = i128::from(first.i32(far)?) - i128::from(first.i32(near)?);
    let pixels = i128::from(first.i32(pixels)?);
    let millimeters = i128::from(first.i32(millimeters)?);
    // The span is hundredths times pixels over 100 times millimeters pixels; a device without a
    // size in millimeters counts one pixel to a millimeter, as `header` does.
    let (numerator, denominator) = if millimeters > 0 {
        (hundredths * pixels, 100 * millimeters)
    } else {
        (hundredths, 100)
    };
    if numerator <= 0 {
        return None;
    }
    // The ceiling of numerator / denominator - 1/2.
    let whole = (2 * numerator + denominator - 1).div_euclid(2 * denominator);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a span of an EMF frame in device pixels stays far below 2^52"
    )]
    Some(whole as f64)
}

/// Whether `file` holds only plain GDI records without text, palette creation or realization, or
/// an `EMF+` dual stream comment (`EMR_COMMENT` starting with `"EMF+"`).
fn is_plain_gdi(file: &[u8]) -> bool {
    for record in records(file).skip(1) {
        match record.kind() {
            codes::EMR_EXTTEXTOUTA
            | codes::EMR_EXTTEXTOUTW
            | codes::EMR_POLYTEXTOUTA
            | codes::EMR_POLYTEXTOUTW
            | codes::EMR_SMALLTEXTOUT
            | codes::EMR_CREATEPALETTE
            | codes::EMR_REALIZEPALETTE => return false,
            codes::EMR_COMMENT if record.bytes.get(12..16) == Some(b"EMF+") => return false,
            _ => {}
        }
    }
    true
}

/// The display list units of a hundredth of a millimeter, the unit of an EMF header's frame.
const UNITS_PER_HUNDREDTH_MM: i64 = Length::UNITS_PER_INCH / 2540;

/// The size of the frame of an EMF file's header (`rclFrame`, MS-EMF 2.2.9), across and down:
/// the size that the file gives itself, from hundredths of a millimeter. A file without an EMF
/// header, or whose frame has no size, gives `None`.
#[must_use]
pub fn frame_size(file: &[u8]) -> Option<(Length, Length)> {
    let first = records(file).next()?;
    if first.kind() != codes::EMR_HEADER || first.u32(40)? != codes::ENHMETA_SIGNATURE {
        return None;
    }
    let side = |from: usize, to: usize| -> Option<Length> {
        let hundredths = i64::from(first.i32(to)?) - i64::from(first.i32(from)?);
        (hundredths > 0).then(|| Length::from_units(hundredths * UNITS_PER_HUNDREDTH_MM))
    };
    // The frame's left, top, right and bottom follow the bounds, from byte 24.
    Some((side(24, 32)?, side(28, 36)?))
}

/// The device and frame of the header record.
pub(crate) fn header(record: &Record<'_>) -> Option<Header> {
    if record.kind() != codes::EMR_HEADER || record.u32(40)? != codes::ENHMETA_SIGNATURE {
        return None;
    }
    let frame = record.rect(24)?;
    let (device, millimeters) = (record.size(72)?, record.size(80)?);
    let per_mm = |pixels: f64, mm: f64| if mm > 0.0 { pixels / mm } else { 1.0 };
    let pixels_per_mm = (
        per_mm(device.width, millimeters.width),
        per_mm(device.height, millimeters.height),
    );
    // The frame counts hundredths of a millimeter.
    let in_mm = |hundredths: f64| hundredths / 100.0;
    #[expect(
        clippy::cast_precision_loss,
        reason = "UNITS_PER_HUNDREDTH_MM is 720, exact in f64"
    )]
    let unit_per_hmm = UNITS_PER_HUNDREDTH_MM as f64;
    let nat_w = (frame.right - frame.left) * unit_per_hmm;
    let nat_h = (frame.bottom - frame.top) * unit_per_hmm;
    let natural_size = (nat_w > 0.0 && nat_h > 0.0).then_some((nat_w, nat_h));
    Some(Header {
        frame: Rectangle {
            left: in_mm(frame.left) * pixels_per_mm.0,
            top: in_mm(frame.top) * pixels_per_mm.1,
            right: in_mm(frame.right) * pixels_per_mm.0,
            bottom: in_mm(frame.bottom) * pixels_per_mm.1,
        },
        pixels_per_mm,
        natural_size,
    })
}

/// What an EMF record asks of the player, with the warnings of its fields; `None` when it
/// does not read.
pub(crate) fn decode<'a>(record: &Record<'a>, warnings: &mut Warnings) -> Option<Decoded<'a>> {
    let kind = record.kind();
    let short = short_points(kind);
    if let Some(decoded) = decode_shape(record, kind, short) {
        return Some(decoded);
    }
    let command = match kind {
        // The mapping.
        codes::EMR_SETWINDOWEXTEX => record
            .size(8)
            .map(|extent| window_extent(warnings, record.record_type, extent)),
        codes::EMR_SETWINDOWORGEX => record.point(8).map(Command::WindowOrigin),
        codes::EMR_SETVIEWPORTEXTEX => record.size(8).map(Command::ViewportExtent),
        codes::EMR_SETVIEWPORTORGEX => record.point(8).map(Command::ViewportOrigin),
        codes::EMR_SETMAPMODE => record
            .u32(8)
            .map(|mode| map_mode(warnings, record.record_type, mode)),
        codes::EMR_SETWORLDTRANSFORM => xform(record, 8).map(Command::World),
        codes::EMR_MODIFYWORLDTRANSFORM => modify_world(record),
        codes::EMR_SCALEVIEWPORTEXTEX => scale(record).map(Command::ScaleViewportExtent),
        codes::EMR_SCALEWINDOWEXTEX => scale(record).map(Command::ScaleWindowExtent),
        // The colors, the modes and the saved states.
        codes::EMR_SETPOLYFILLMODE => record
            .u32(8)
            .map(|mode| fill_mode(warnings, record.record_type, mode)),
        codes::EMR_SETROP2 => record
            .u32(8)
            .map(|mode| mix_mode(warnings, record.record_type, mode)),
        codes::EMR_SETTEXTALIGN => record
            .u32(8)
            .map(|flags| text_align(warnings, record.record_type, flags)),
        codes::EMR_SETTEXTCOLOR => record.u32(8).map(|value| Command::TextColor(color(value))),
        codes::EMR_SETBKCOLOR => record
            .u32(8)
            .map(|value| Command::BackgroundColor(color(value))),
        codes::EMR_MOVETOEX => record.point(8).map(Command::MoveTo),
        codes::EMR_SETARCDIRECTION => record.u32(8).and_then(arc_direction),
        codes::EMR_SAVEDC => Some(Command::Save),
        codes::EMR_RESTOREDC => record.i32(8).and_then(Restore::emf).map(Command::Restore),
        codes::EMR_SETBKMODE => record
            .u32(8)
            .map(|mode| bk_mode(warnings, record.record_type, mode)),
        // Modes that the player does not keep: it draws left to right and adds no space to the
        // break characters.
        codes::EMR_SETLAYOUT => {
            return record
                .u32(8)
                .map(|layout| kept(layout & codes::LAYOUT_RTL == 0));
        }
        codes::EMR_SETTEXTJUSTIFICATION => return record.i32(8).map(|extra| kept(extra == 0)),
        // The objects.
        codes::EMR_SELECTOBJECT => record.u32(8).map(ObjectChange::Select).map(Command::Object),
        codes::EMR_EXTCREATEFONTINDIRECTW => create_font(record, warnings),
        codes::EMR_DELETEOBJECT => record.u32(8).map(ObjectChange::Delete).map(Command::Object),
        codes::EMR_CREATEPEN => create_pen(record, warnings),
        codes::EMR_EXTCREATEPEN => create_ext_pen(record, warnings),
        codes::EMR_CREATEBRUSHINDIRECT => create_brush(record, warnings),
        // Paths. The end of a path changes nothing until its use.
        codes::EMR_BEGINPATH => Some(Command::BeginPath),
        codes::EMR_CLOSEFIGURE => Some(Command::CloseFigure),
        codes::EMR_FILLPATH | codes::EMR_STROKEANDFILLPATH | codes::EMR_STROKEPATH => {
            Some(Command::DrawPath {
                fill: kind != codes::EMR_STROKEPATH,
                stroke: kind != codes::EMR_FILLPATH,
            })
        }
        codes::EMR_ENDPATH => return Some(Decoded::Ignored),
        codes::EMR_ABORTPATH => Some(Command::AbortPath),
        // The clip.
        codes::EMR_INTERSECTCLIPRECT => record
            .rect(8)
            .map(|rectangle| Command::Clip(ClipChange::Intersect(rectangle))),
        codes::EMR_SELECTCLIPPATH => record
            .u32(8)
            .map(|mode| Command::Clip(ClipChange::Path(Combine::of(mode)))),
        codes::EMR_EXTSELECTCLIPRGN => clip_region(record),
        codes::EMR_SETMETARGN => Some(Command::Clip(ClipChange::Meta)),
        // Bitmaps, raster fills and text.
        codes::EMR_BITBLT | codes::EMR_STRETCHBLT => blit(record),
        codes::EMR_STRETCHDIBITS => stretch_dib(record),
        codes::EMR_ALPHABLEND => alpha_blend(record),
        codes::EMR_GRADIENTFILL => gradient_fill(record),
        codes::EMR_SETPIXELV => set_pixel(record),
        codes::EMR_EXTTEXTOUTA => text(record, warnings, false),
        codes::EMR_EXTTEXTOUTW => text(record, warnings, true),
        _ if DRAWS.contains(&kind) => return Some(Decoded::Skipped),
        _ => return Some(Decoded::Ignored),
    };
    command.map(Decoded::Command)
}

/// Decodes EMF line, polygon, curve, arc, rectangle, and ellipse records; returns `None` when
/// `kind` is not one of those records.
fn decode_shape(record: &Record<'_>, kind: u32, short: bool) -> Option<Decoded<'static>> {
    let figures = |closed| move |figures| Command::Shape(Shape::Figures { figures, closed });
    let command = match kind {
        codes::EMR_LINETO => record
            .point(8)
            .map(|to| Command::Shape(Shape::LineTo(vec![to]))),
        codes::EMR_POLYLINETO | codes::EMR_POLYLINETO16 => {
            record.points(short).map(Shape::LineTo).map(Command::Shape)
        }
        codes::EMR_POLYBEZIER | codes::EMR_POLYBEZIER16 => {
            record.points(short).map(Shape::Bezier).map(Command::Shape)
        }
        codes::EMR_POLYBEZIERTO | codes::EMR_POLYBEZIERTO16 => record
            .points(short)
            .map(Shape::BezierTo)
            .map(Command::Shape),
        codes::EMR_POLYDRAW | codes::EMR_POLYDRAW16 => poly_draw(record, short),
        codes::EMR_POLYLINE | codes::EMR_POLYLINE16 => record
            .points(short)
            .map(|points| figures(false)(vec![points])),
        codes::EMR_POLYGON | codes::EMR_POLYGON16 => record
            .points(short)
            .map(|points| figures(true)(vec![points])),
        codes::EMR_POLYPOLYLINE | codes::EMR_POLYPOLYLINE16 => {
            poly_figures(record, short).map(figures(false))
        }
        codes::EMR_POLYPOLYGON | codes::EMR_POLYPOLYGON16 => {
            poly_figures(record, short).map(figures(true))
        }
        codes::EMR_RECTANGLE | codes::EMR_ROUNDRECT => rectangle(record),
        codes::EMR_ELLIPSE => record.rect(8).map(Shape::Ellipse).map(Command::Shape),
        codes::EMR_ARC => arc(record, ArcKind::Open),
        codes::EMR_ARCTO => arc(record, ArcKind::To),
        codes::EMR_CHORD => arc(record, ArcKind::Chord),
        codes::EMR_PIE => arc(record, ArcKind::Pie),
        codes::EMR_ANGLEARC => angle_arc(record),
        _ => return None,
    };
    Some(command.map_or(Decoded::Skipped, Decoded::Command))
}

/// Whether a record of the type `kind` gives its points with 16-bit coordinates.
fn short_points(kind: u32) -> bool {
    matches!(
        kind,
        codes::EMR_POLYBEZIER16
            | codes::EMR_POLYLINETO16
            | codes::EMR_POLYBEZIERTO16
            | codes::EMR_POLYDRAW16
            | codes::EMR_POLYLINE16
            | codes::EMR_POLYGON16
            | codes::EMR_POLYPOLYLINE16
            | codes::EMR_POLYPOLYGON16
    )
}

/// `EMR_RECTANGLE` and `EMR_ROUNDRECT`: the box, and for a rounded rectangle the corner ellipse
/// size (zero when square or absent).
fn rectangle(record: &Record<'_>) -> Option<Command<'static>> {
    let corners = record.rect(8)?;
    let ellipse = if record.kind() == codes::EMR_ROUNDRECT {
        record.size(24).unwrap_or(Size::new(0.0, 0.0))
    } else {
        Size::new(0.0, 0.0)
    };
    Some(Command::Shape(Shape::RoundRect { corners, ellipse }))
}

/// `EMR_SETARCDIRECTION`: counterclockwise (1) or clockwise (2).
fn arc_direction(value: u32) -> Option<Command<'static>> {
    let direction = match value {
        codes::AD_COUNTERCLOCKWISE => ArcDirection::CounterClockwise,
        codes::AD_CLOCKWISE => ArcDirection::Clockwise,
        _ => return None,
    };
    Some(Command::ArcDirection(direction))
}

/// `EMR_ARC`, `EMR_ARCTO`, `EMR_CHORD`, and `EMR_PIE`: bounding box, start radial, end radial.
fn arc(record: &Record<'_>, kind: ArcKind) -> Option<Command<'static>> {
    Some(Command::Shape(Shape::Arc {
        corners: record.rect(8)?,
        start: record.point(24)?,
        end: record.point(32)?,
        kind,
    }))
}

/// `EMR_ANGLEARC`: center point, radius, start angle and sweep angle in degrees.
fn angle_arc(record: &Record<'_>) -> Option<Command<'static>> {
    Some(Command::Shape(Shape::AngleArc {
        center: record.point(8)?,
        radius: f64::from(record.u32(16)?),
        start_deg: f64::from(record.f32(20)?),
        sweep_deg: f64::from(record.f32(24)?),
    }))
}

/// `EMR_POLYDRAW` and `EMR_POLYDRAW16`: bounds, point count, points, and one type byte per point.
fn poly_draw(record: &Record<'_>, short: bool) -> Option<Command<'static>> {
    let count = usize::try_from(record.u32(24)?).ok()?;
    let points = record.points_at(28, count, short)?;
    let point_size = if short { 4 } else { 8 };
    let types_start = 28usize.checked_add(count.checked_mul(point_size)?)?;
    let types_end = types_start.checked_add(count)?;
    let types = record.bytes.get(types_start..types_end)?.to_vec();
    Some(Command::Shape(Shape::PolyDraw { points, types }))
}

/// `EMR_MODIFYWORLDTRANSFORM`: its transform and how it changes the world transform; `None`
/// for another mode.
fn modify_world(record: &Record<'_>) -> Option<Command<'static>> {
    let change = xform(record, 8)?;
    let how = match record.u32(32)? {
        codes::MWT_IDENTITY => WorldChange::Identity,
        codes::MWT_LEFTMULTIPLY => WorldChange::LeftMultiply,
        codes::MWT_RIGHTMULTIPLY => WorldChange::RightMultiply,
        codes::MWT_SET => WorldChange::Set,
        _ => return None,
    };
    Some(Command::ModifyWorld(change, how))
}

/// `EMR_SCALEWINDOWEXTEX` and `EMR_SCALEVIEWPORTEXTEX`: x numerator/denominator, then y
/// numerator/denominator; `None` for a zero denominator.
fn scale(record: &Record<'_>) -> Option<Scale> {
    let fraction = |at| {
        let numerator = record.i32(at)?;
        let denominator = record.i32(at + 4)?;
        (denominator != 0).then(|| f64::from(numerator) / f64::from(denominator))
    };
    Some(Scale {
        width: fraction(8)?,
        height: fraction(16)?,
    })
}

/// `EMR_EXTCREATEFONTINDIRECTW`. The width and a character set that MS-WMF does not name warn.
fn create_font(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let honoured = record.i32(16)? == 0 && CharacterSet::names(record.u8(35)?);
    honour(warnings, record.record_type, honoured);
    let face: Vec<u16> = (0..32)
        .filter_map(|index| {
            let at = 40 + 2 * index;
            let bytes = record.bytes.get(at..at + 2)?;
            Some(u16::from_le_bytes(bytes.try_into().ok()?))
        })
        .take_while(|unit| *unit != 0)
        .collect();
    let font = Font {
        face: String::from_utf16_lossy(&face),
        height: record.i32(12)?,
        escapement: record.i32(20)?,
        weight: record.i32(28)?,
        italic: record.u8(32)? != 0,
        underline: record.u8(33)? != 0,
        strikeout: record.u8(34)? != 0,
        charset: CharacterSet::of(record.u8(35)?),
        charset_value: record.u8(35)?,
        pitch_and_family: record.u8(39)?,
    };
    created(record, Object::Font(font))
}

/// `EMR_CREATEPEN`: style, width and color.
fn create_pen(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let (style, width) = (record.u32(12)?, f64::from(record.i32(16)?));
    let object = Object::Pen(pen(
        warnings,
        record.record_type,
        style,
        width,
        record.u32(24),
    ));
    created(record, object)
}

/// `EMR_EXTCREATEPEN`: a geometric pen has a width in logical units, and a cosmetic one is one
/// device pixel wide. An unsupported style or brush style, and a record too short for its color,
/// warn.
fn create_ext_pen(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let style = record.u32(28)?;
    let width = record.u32(32)?;
    let brush_style = record.u32(36)?;
    let user_entries = read_user_style(record, style);
    let has_user = user_entries.as_ref().is_some_and(|e| !e.is_empty());
    let plain = supported_pen_style(style, has_user) && plain_brush(brush_style);
    let geometric = style & codes::PS_GEOMETRIC != 0;
    // A pen with a brush of the null style draws nothing either.
    let drawn = style & codes::PS_STYLE_MASK != codes::PS_NULL && brush_style != codes::BS_NULL;
    let pen = Pen {
        color: drawn.then(|| color(record.u32(40).unwrap_or(0))),
        width: (geometric && width > 0).then(|| f64::from(width)),
        style: pen_style(style, user_entries),
        ends: PenEnds::Stated(pen_cap(style)),
        join: pen_join(style),
    };
    honour(
        warnings,
        record.record_type,
        plain && record.u32(40).is_some(),
    );
    created(record, Object::Pen(pen))
}

/// Reads `elpStyleEntry` array for `PS_USERSTYLE` in `EMR_EXTCREATEPEN`.
fn read_user_style(record: &Record<'_>, style: u32) -> Option<Vec<f64>> {
    if style & codes::PS_STYLE_MASK != codes::PS_USERSTYLE {
        return None;
    }
    let count = usize::try_from(record.u32(48)?).ok()?;
    if count == 0 || count > 256 {
        return None;
    }
    (0..count)
        .map(|i| record.u32(52 + 4 * i).map(f64::from))
        .collect()
}

/// `EMR_SETPIXELV`: fills one logical pixel at `(x, y)` with its color.
fn set_pixel(record: &Record<'_>) -> Option<Command<'static>> {
    let corner = record.point(8)?;
    let fill = BoxFill::Color(color(record.u32(16)?));
    Some(Command::FillBox {
        corners: Rectangle::at(corner, Size::new(1.0, 1.0)),
        fill,
    })
}

/// `EMR_GRADIENTFILL`: `TRIVERTEX` array followed by `GRADIENT_RECT` or `GRADIENT_TRIANGLE`
/// indices.
fn gradient_fill(record: &Record<'_>) -> Option<Command<'static>> {
    let n_ver = usize::try_from(record.u32(24)?).ok()?;
    let n_tri = usize::try_from(record.u32(28)?).ok()?;
    let mode = record.u32(32)?;
    if n_ver > 65_536 || n_tri > 65_536 {
        return None;
    }
    let vertices: Vec<GradientVertex> = (0..n_ver)
        .map(|i| {
            let at = 36 + 16 * i;
            let point = record.point(at)?;
            let r = (record.u16(at + 8)? >> 8) as u8;
            let g = (record.u16(at + 10)? >> 8) as u8;
            let b = (record.u16(at + 12)? >> 8) as u8;
            Some(GradientVertex {
                point,
                color: Rgb { r, g, b },
            })
        })
        .collect::<Option<_>>()?;
    let idx_base = 36usize.checked_add(n_ver.checked_mul(16)?)?;
    let mesh = match mode {
        codes::GRADIENT_FILL_RECT_H | codes::GRADIENT_FILL_RECT_V => {
            let rects: Vec<(usize, usize)> = (0..n_tri)
                .map(|i| {
                    let at = idx_base + 8 * i;
                    Some((
                        usize::try_from(record.u32(at)?).ok()?,
                        usize::try_from(record.u32(at + 4)?).ok()?,
                    ))
                })
                .collect::<Option<_>>()?;
            if mode == codes::GRADIENT_FILL_RECT_H {
                GradientMesh::RectH(rects)
            } else {
                GradientMesh::RectV(rects)
            }
        }
        codes::GRADIENT_FILL_TRIANGLE => {
            let tris: Vec<(usize, usize, usize)> = (0..n_tri)
                .map(|i| {
                    let at = idx_base + 12 * i;
                    Some((
                        usize::try_from(record.u32(at)?).ok()?,
                        usize::try_from(record.u32(at + 4)?).ok()?,
                        usize::try_from(record.u32(at + 8)?).ok()?,
                    ))
                })
                .collect::<Option<_>>()?;
            GradientMesh::Triangle(tris)
        }
        _ => return None,
    };
    Some(Command::GradientFill { vertices, mesh })
}

/// `EMR_CREATEBRUSHINDIRECT`: style and color.
fn create_brush(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let style = record.u32(12)?;
    let object = Object::Brush(brush(warnings, record.record_type, style, record.u32(16)));
    created(record, object)
}

/// The creation of `object` at the index that an object record names.
fn created(record: &Record<'_>, object: Object) -> Option<Command<'static>> {
    Some(Command::Object(ObjectChange::Create(
        record.u32(8)?,
        object,
    )))
}

/// `EMR_POLYPOLYGON16` and its kin: a count of figures, the number of points of each, and the
/// points of each figure.
fn poly_figures(record: &Record<'_>, short: bool) -> Option<Vec<Vec<Point>>> {
    let figures = usize::try_from(record.u32(24)?).ok()?;
    let counts: Vec<usize> = (0..figures)
        .map(|index| usize::try_from(record.u32(32 + 4 * index)?).ok())
        .collect::<Option<_>>()?;
    let total = counts.iter().sum();
    let points = record.points_at(32 + 4 * figures, total, short)?;
    let mut rest = points.as_slice();
    let mut shapes = Vec::new();
    for count in counts {
        let (these, after) = rest.split_at_checked(count)?;
        rest = after;
        shapes.push(these.to_vec());
    }
    Some(shapes)
}

/// `EMR_EXTSELECTCLIPRGN`: a region that replaces the clip region or cuts it, or without a
/// region the default clip region; `None` when one of the region's rectangles does not read,
/// or when the region counts more rectangles than its data holds.
fn clip_region(record: &Record<'_>) -> Option<Command<'static>> {
    let size = usize::try_from(record.u32(8)?).ok()?;
    let combine = Combine::of(record.u32(12)?);
    if size < REGION_HEADER {
        return Some(Command::Clip(ClipChange::Region {
            combine,
            region: None,
        }));
    }
    let count = usize::try_from(record.u32(REGION_DATA + 8)?).ok()?;
    if count > size.checked_sub(REGION_HEADER)? / RECTANGLE {
        return None;
    }
    let region = (0..count)
        .map(|index| record.rect(REGION_DATA + REGION_HEADER + RECTANGLE * index))
        .collect::<Option<_>>()?;
    Some(Command::Clip(ClipChange::Region {
        combine,
        region: Some(region),
    }))
}

/// `EMR_BITBLT` and `EMR_STRETCHBLT`: a bitmap, or without one a fill of the rectangle with the
/// brush, white or black, or a raster operation without a source; `None` for another raster
/// operation.
fn blit<'a>(record: &Record<'a>) -> Option<Command<'a>> {
    let corners = Rectangle::at(record.point(24)?, record.size(32)?);
    let operation = record.u32(40)?;
    if operation == codes::ROP_NOP {
        return Some(Command::NoOp);
    }
    let info_size = record.u32(88)?;
    if info_size == 0 {
        return sourceless(operation, corners);
    }
    Some(Command::Bitmap {
        corners,
        bitmap: record.dib([84, 88, 92, 96, 80])?,
        source: None,
        draw: Draw::of(operation)?,
    })
}

/// `EMR_STRETCHDIBITS`: a part of a bitmap stretched to a rectangle, or a raster operation
/// without a source in it; `None` for another raster operation.
fn stretch_dib<'a>(record: &Record<'a>) -> Option<Command<'a>> {
    let operation = record.u32(68)?;
    if operation == codes::ROP_NOP {
        return Some(Command::NoOp);
    }
    let corner = record.point(24)?;
    let size = record.size(72)?;
    if record.u32(52)? == 0 {
        return Raster::boxed(operation, Rectangle::at(corner, size));
    }
    let source = Part {
        x: record.i32(32)?,
        y: record.i32(36)?,
        width: record.i32(40)?,
        height: record.i32(44)?,
    };
    let bitmap = record.dib([48, 52, 56, 60, 64])?;
    Some(Command::Bitmap {
        corners: Rectangle::at(corner, size),
        bitmap,
        source: Some(source),
        draw: Draw::of(operation)?,
    })
}

/// `EMR_ALPHABLEND`: a part of a bitmap stretched to a rectangle over what lies under it, at
/// the alpha of each of its pixels; `None` for another operation than `AC_SRC_OVER`. The
/// constant alpha and the alpha format of its `BLENDFUNCTION` change nothing: Word draws the
/// bitmap at the alpha in its pixels under each of them.
fn alpha_blend<'a>(record: &Record<'a>) -> Option<Command<'a>> {
    if record.u8(40)? != codes::AC_SRC_OVER {
        return None;
    }
    let source = Part {
        x: record.i32(44)?,
        y: record.i32(48)?,
        width: record.i32(100)?,
        height: record.i32(104)?,
    };
    Some(Command::Bitmap {
        corners: Rectangle::at(record.point(24)?, record.size(32)?),
        bitmap: record.dib([84, 88, 92, 96, 80])?,
        source: Some(source),
        draw: Draw::Alpha,
    })
}

/// Reads the UTF-16LE (`wide = true`) or 8-bit (`wide = false`) string of `EMR_EXTTEXTOUTW`/`A`.
fn text_units<'a>(record: &Record<'a>, count: u32, wide: bool) -> Option<TextUnits<'a>> {
    let offset = record.u32(48)?;
    if wide {
        let string = record.slice(offset, count.checked_mul(2)?)?;
        let units16: Vec<u16> = string
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(TextUnits::Wide(String::from_utf16_lossy(&units16)))
    } else {
        Some(TextUnits::Narrow(record.slice(offset, count)?))
    }
}

/// `EMR_EXTTEXTOUTW` (`wide = true`) and `EMR_EXTTEXTOUTA` (`wide = false`). Text in glyph
/// indices is left out. With `ETO_CLIPPED`, the text shows only inside the record's rectangle,
/// and with `ETO_OPAQUE` the background color fills the rectangle first. Advances that move a
/// character down or up, which the player does not draw, warn.
fn text<'a>(record: &Record<'a>, warnings: &mut Warnings, wide: bool) -> Option<Command<'a>> {
    let options = record.u32(52)?;
    if options & codes::ETO_GLYPH_INDEX != 0 {
        return None;
    }
    let rectangle = record.rect(56);
    let background = rectangle.and_then(|rectangle| text_background(options, rectangle));
    let count = record.u32(44)?;
    let text = text_units(record, count, wide)?;
    let advances = advances(record, count, options);
    if moves_down(record, count, options) {
        let (record, option) = (record.record_type, codes::ETO_PDY);
        warnings.push(Warning::OptionNotHonoured { record, option });
    }
    let clip = match rectangle.filter(|_| options & codes::ETO_CLIPPED != 0) {
        Some(rectangle) => TextClip::Inside(rectangle),
        None => TextClip::Whole,
    };
    Some(Command::Text(TextLine {
        text,
        reference: record.point(36)?,
        advances,
        clip,
        background,
        mode: graphics_mode(record),
    }))
}

/// The graphics mode of a text record, from its `iGraphicsMode`.
fn graphics_mode(record: &Record<'_>) -> GraphicsMode {
    if record.u32(24) == Some(codes::GM_ADVANCED) {
        GraphicsMode::Advanced
    } else {
        GraphicsMode::Compatible
    }
}

/// Whether a text record with `ETO_PDY` moves a character down or up: the player keeps only
/// the advance across of each pair.
fn moves_down(record: &Record<'_>, count: u32, options: u32) -> bool {
    let offset = record.u32(72).unwrap_or(0);
    if options & codes::ETO_PDY == 0 || offset == 0 {
        return false;
    }
    let (Ok(start), Ok(count)) = (usize::try_from(offset), usize::try_from(count)) else {
        return false;
    };
    (0..count).any(|index| record.i32(start + index * 8 + 4).is_some_and(|dy| dy != 0))
}

/// The advances of a text record in logical units, when it gives them.
fn advances(record: &Record<'_>, count: u32, options: u32) -> Option<Vec<f64>> {
    let offset = record.u32(72)?;
    if offset == 0 {
        return None;
    }
    let step = if options & codes::ETO_PDY == 0 { 4 } else { 8 };
    let start = usize::try_from(offset).ok()?;
    (0..usize::try_from(count).ok()?)
        .map(|index| record.i32(start + index * step).map(f64::from))
        .collect()
}

/// The `XFORM` at an offset; `None` for a value that is not finite.
fn xform(record: &Record<'_>, offset: usize) -> Option<Affine> {
    let mut values = [0.0; 6];
    for (index, value) in values.iter_mut().enumerate() {
        *value = f64::from(record.f32(offset + 4 * index)?);
    }
    values
        .iter()
        .all(|v| v.is_finite())
        .then_some(Affine(values))
}
