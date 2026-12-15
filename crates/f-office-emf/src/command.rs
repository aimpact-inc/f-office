//! What a record asks of the player: one [`Command`], which the decoder of the record's format
//! reads once from the record's fields, with the values that the command carries.

use f_office_paint::stroke::StrokeCap;
use f_office_paint::{FillRule, Rgb};

use crate::character_set::CharacterSet;
use crate::geometry::{Part, Point, Rectangle, Size};
use crate::map::{Affine, MapMode};
use crate::player::{BLACK, WHITE};
use crate::read;
use crate::stroke::Join;
use crate::{Horizontal, RecordType, TextAlign, Vertical, Warning, Warnings, codes};

/// What a decoder made of a record.
pub(crate) enum Decoded<'a> {
    /// A record that the player plays, with what it asks.
    Command(Command<'a>),
    /// A record that would change the drawing and is left out: a drawing type that the player
    /// does not play, a record that does not read, or one that asks for what the player does
    /// not draw, such as a bitmap with another raster operation than a copy.
    Skipped,
    /// A record that changes nothing that the player draws, such as a comment or a palette.
    Ignored,
}

/// What a record asks of the player, in logical units where it gives a place.
pub(crate) enum Command<'a> {
    // The mapping.
    WindowExtent(Size),
    WindowOrigin(Point),
    MoveWindowOrigin(Point),
    ScaleWindowExtent(Scale),
    ViewportExtent(Size),
    ViewportOrigin(Point),
    MoveViewportOrigin(Point),
    ScaleViewportExtent(Scale),
    MapMode(MapMode),
    World(Affine),
    /// A transform and how it changes the world transform.
    ModifyWorld(Affine, WorldChange),
    // The rest of the device context.
    FillRule(FillRule),
    TextAlign(TextAlignment),
    TextColor(Rgb),
    /// The color that fills the rectangle of an opaque text record.
    BackgroundColor(Rgb),
    /// Whether text fills its background box (`TRANSPARENT` or `OPAQUE`).
    BackgroundMode(BkMode),
    /// The current position.
    MoveTo(Point),
    ArcDirection(ArcDirection),
    Save,
    Restore(Restore),
    /// A record that sets a mode that the player does not keep to another value than the one
    /// that it draws with, such as an opaque background.
    ModeNotKept,
    MixMode(MixMode),
    Object(ObjectChange),
    // What the records draw.
    Shape(Shape),
    BeginPath,
    /// Closes the last figure of the open path.
    CloseFigure,
    AbortPath,
    /// A use of the path: a fill with the brush, a stroke with the pen, or both.
    DrawPath {
        fill: bool,
        stroke: bool,
    },
    Clip(ClipChange),
    /// A fill of a box with one color, which a copy without a bitmap asks for.
    FillBox {
        corners: Rectangle,
        fill: BoxFill,
    },
    /// A drawing record whose operation leaves the destination unchanged (such as `ROP_NOP`).
    NoOp,
    /// `EMR_GRADIENTFILL`: linear rectangle or Gouraud triangle gradient fill.
    GradientFill {
        vertices: Vec<GradientVertex>,
        mesh: GradientMesh,
    },
    /// A bitmap in a box.
    Bitmap {
        corners: Rectangle,
        bitmap: Bitmap<'a>,
        /// The part of the bitmap that the box shows, its row counted from the bottom row for
        /// a bottom-up bitmap, or `None` for the whole bitmap.
        source: Option<Part>,
        /// How the bitmap combines with what lies under it.
        draw: Draw,
    },
    /// A raster operation without a source in a box: the brush or nothing combines with what
    /// lies under the box.
    RasterBox {
        corners: Rectangle,
        raster: Raster,
    },
    Text(TextLine<'a>),
}

/// The mix mode of `SetROP2`: whether the pens and the brushes draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MixMode {
    /// In the pen's and the brush's own color.
    Draws,
    /// Nothing (`R2_NOP`).
    Nothing,
}

/// How a bitmap record's bitmap combines with what lies under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Draw {
    /// A copy over it.
    Copy,
    /// Over it at the alpha in each pixel's fourth byte, the colors premultiplied by it.
    Alpha,
    /// Bit by bit by a raster operation.
    Raster(Raster),
}

impl Draw {
    /// How a bitmap draws by the raster operation `code`: a copy or one that combines the
    /// source with what lies under it; `None` for another operation.
    pub(crate) fn of(code: u32) -> Option<Self> {
        if code == codes::SRCCOPY {
            return Some(Self::Copy);
        }
        Raster::of(code)
            .filter(|raster| raster.has_source())
            .map(Self::Raster)
    }
}

/// A raster operation that combines what lies under a box bit by bit with the source, the brush
/// or nothing (MS-WMF 2.1.1.31).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Raster {
    /// `SRCAND`: the destination AND the source.
    SourceAnd,
    /// `SRCPAINT`: the destination OR the source.
    SourceOr,
    /// `SRCINVERT`: the destination XOR the source.
    SourceXor,
    /// `DSTINVERT`: NOT the destination.
    Invert,
    /// `DPa`: the destination AND the brush.
    BrushAnd,
    /// `PATINVERT`: the destination XOR the brush.
    BrushXor,
}

impl Raster {
    /// The raster operation of `code`, or `None` for another operation.
    pub(crate) const fn of(code: u32) -> Option<Self> {
        Some(match code {
            codes::SRCAND => Self::SourceAnd,
            codes::SRCPAINT => Self::SourceOr,
            codes::SRCINVERT => Self::SourceXor,
            codes::DSTINVERT => Self::Invert,
            codes::DPA => Self::BrushAnd,
            codes::PATINVERT => Self::BrushXor,
            _ => return None,
        })
    }

    /// The command of the raster operation `code` without a source in `corners`; `None` for
    /// another operation and for one that reads a source.
    pub(crate) fn boxed<'a>(code: u32, corners: Rectangle) -> Option<Command<'a>> {
        Self::of(code)
            .filter(|raster| !raster.has_source())
            .map(|raster| Command::RasterBox { corners, raster })
    }

    /// Whether the operation reads a source bitmap.
    pub(crate) const fn has_source(self) -> bool {
        matches!(self, Self::SourceAnd | Self::SourceOr | Self::SourceXor)
    }

    /// The byte `under` combined with the byte `operand` of the source or the brush.
    pub(crate) const fn apply(self, under: u8, operand: u8) -> u8 {
        match self {
            Self::SourceAnd | Self::BrushAnd => under & operand,
            Self::SourceOr => under | operand,
            Self::SourceXor | Self::BrushXor => under ^ operand,
            Self::Invert => !under,
        }
    }
}

/// A scale of an extent: a factor for its width and one for its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scale {
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl Scale {
    /// The extent scaled.
    pub(crate) fn of(self, extent: Size) -> Size {
        Size {
            width: extent.width * self.width,
            height: extent.height * self.height,
        }
    }
}

/// The sweep direction of elliptical arcs (`EMR_SETARCDIRECTION`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ArcDirection {
    /// Counterclockwise (`AD_COUNTERCLOCKWISE`), the default.
    #[default]
    CounterClockwise,
    /// Clockwise (`AD_CLOCKWISE`).
    Clockwise,
}

/// Which kind of elliptical arc record asks for a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArcKind {
    /// Open arc (`Arc`): strokes only, leaves current position unchanged.
    Open,
    /// Connected arc (`ArcTo`): line from current position to arc start, updates current position.
    To,
    /// Closed chord (`Chord`): arc closed by straight line to start, filled and stroked.
    Chord,
    /// Closed pie wedge (`Pie`): arc closed through ellipse center, filled and stroked.
    Pie,
}

/// A line or a shape: a part of the open path, or drawn with the pen, and filled with the
/// brush when it is closed.
pub(crate) enum Shape {
    /// Lines from the current position through the points.
    LineTo(Vec<Point>),
    /// Bézier curves from the first point, three points for each curve, without moving the
    /// current position (`EMR_POLYBEZIER` / `EMR_POLYBEZIER16`).
    Bezier(Vec<Point>),
    /// Bézier curves from the current position, three points for each curve.
    BezierTo(Vec<Point>),
    /// Mixed moves, lines, Bézier curves and closed figures (`EMR_POLYDRAW` / `EMR_POLYDRAW16`).
    PolyDraw { points: Vec<Point>, types: Vec<u8> },
    /// Figures, each through its points: a part of the open path, or filled with the brush
    /// when closed and stroked with the pen, all in one fill and one stroke.
    Figures {
        figures: Vec<Vec<Point>>,
        /// Whether each figure is closed, as a polygon is.
        closed: bool,
    },
    /// `META_POLYPOLYGON`: polygons, filled with the brush in one fill under the fill rule and
    /// stroked with the pen in one stroke.
    Polygons {
        /// The points of each polygon that reads.
        polygons: Vec<Vec<Point>>,
        /// Whether a polygon after these does not read, which leaves the record out after
        /// these are drawn.
        cut: bool,
    },
    /// A rectangle, with square corners when `ellipse` has zero width or height, or rounded
    /// corners whose corner ellipse has size `ellipse`.
    RoundRect { corners: Rectangle, ellipse: Size },
    /// An ellipse in its box.
    Ellipse(Rectangle),
    /// An elliptical arc, connected arc, chord, or pie slice.
    Arc {
        corners: Rectangle,
        start: Point,
        end: Point,
        kind: ArcKind,
    },
    /// A circular arc from the current position (`EMR_ANGLEARC`), with angles in degrees.
    AngleArc {
        center: Point,
        radius: f64,
        start_deg: f64,
        sweep_deg: f64,
    },
}

/// A change of the object table or of the selected objects.
pub(crate) enum ObjectChange {
    /// `SelectObject`: the index of the object, with the high bit for a stock object.
    Select(u32),
    /// An object at the index that an EMF record names.
    Create(u32, Object),
    /// An object at the lowest free place of the object table, where a WMF record puts it.
    CreateInFreePlace(Object),
    /// `EMR_DELETEOBJECT`: the index of the object.
    Delete(u32),
    /// A WMF pattern brush, which takes the lowest free place of the object table and is not
    /// drawn with: the record is left out.
    PatternInFreePlace,
    /// `META_DELETEOBJECT`: the place of the object, which becomes free.
    DeleteAndFree(u16),
}

/// A change of the clip.
pub(crate) enum ClipChange {
    /// `IntersectClipRect`: a rectangle that cuts the clip region.
    Intersect(Rectangle),
    /// `SelectClipPath`: the path as the clip region, combined as the record asks, or `None`
    /// for a combination that the player does not make.
    Path(Option<Combine>),
    /// `ExtSelectClipRgn`: a region in device pixels, combined as the record asks.
    Region {
        /// How the region combines with the clip region, or `None` for a combination that the
        /// player does not make.
        combine: Option<Combine>,
        /// The rectangles of the region, or `None` for a record without a region, which gives
        /// back the default clip region.
        region: Option<Vec<Rectangle>>,
    },
    /// `SetMetaRgn`: the clip region moves into the meta region.
    Meta,
}

/// How `ModifyWorldTransform` changes the world transform with its transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorldChange {
    /// Back to the identity (`MWT_IDENTITY`).
    Identity,
    /// The record's transform first, then the world transform (`MWT_LEFTMULTIPLY`).
    LeftMultiply,
    /// The world transform first, then the record's transform (`MWT_RIGHTMULTIPLY`).
    RightMultiply,
    /// The record's transform in place of the world transform (`MWT_SET`).
    Set,
}

/// How a clip path or region combines with the clip region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Combine {
    /// It replaces the clip region (`RGN_COPY`).
    Replace,
    /// It cuts the clip region (`RGN_AND`).
    Cut,
}

impl Combine {
    /// The combination of a region mode, or `None` for a mode that the player does not make.
    pub(crate) fn of(mode: u32) -> Option<Self> {
        match mode {
            codes::RGN_COPY => Some(Self::Replace),
            codes::RGN_AND => Some(Self::Cut),
            _ => None,
        }
    }
}

/// The color of a box that a copy without a bitmap fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxFill {
    /// The brush's color (`PATCOPY`); a brush without a color leaves the record out.
    Brush,
    /// One color (`WHITENESS` or `BLACKNESS`).
    Color(Rgb),
}

/// A raster operation `operation` over `corners` without a source bitmap, as `PatBlt` and a
/// blit without a bitmap ask: a fill with the brush, white or black, or another operation
/// that reads no source; `None` for one that reads a source.
pub(crate) fn sourceless<'a>(operation: u32, corners: Rectangle) -> Option<Command<'a>> {
    let fill = match operation {
        codes::ROP_NOP => return Some(Command::NoOp),
        codes::PATCOPY => BoxFill::Brush,
        codes::WHITENESS => BoxFill::Color(WHITE),
        codes::BLACKNESS => BoxFill::Color(BLACK),
        _ => return Raster::boxed(operation, corners),
    };
    Some(Command::FillBox { corners, fill })
}

/// The bitmap of a record: the header, its color table and masks, the pixel bits, and the
/// color usage of the color table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bitmap<'a> {
    /// The header with its color table and color masks.
    pub(crate) info: &'a [u8],
    pub(crate) bits: &'a [u8],
    /// The color usage (`DIB_RGB_COLORS` or indices into the logical palette).
    pub(crate) usage: u32,
}

/// A line of text that a record draws.
pub(crate) struct TextLine<'a> {
    pub(crate) text: TextUnits<'a>,
    /// The reference point, which the current position takes the place of with `TA_UPDATECP`.
    pub(crate) reference: Point,
    /// The advance of each character in logical units, when the record gives them.
    pub(crate) advances: Option<Vec<f64>>,
    /// What the line shows of itself.
    pub(crate) clip: TextClip,
    /// The rectangle in logical units that the background color fills before the line
    /// (`ETO_OPAQUE`), when it has area.
    pub(crate) background: Option<Rectangle>,
    /// How the record's transform reaches the line.
    pub(crate) mode: GraphicsMode,
}

/// The graphics mode in which a text record draws (`iGraphicsMode` of an EMF text record).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GraphicsMode {
    /// `GM_COMPATIBLE`, and every WMF text record: the line lies level on the device, turned
    /// only by the font's escapement.
    Compatible,
    /// `GM_ADVANCED`: the world transform and the mapping carry the line, glyphs too.
    Advanced,
}

/// The text of a line, as its record gives it.
pub(crate) enum TextUnits<'a> {
    /// Text that the record gives in UTF-16, read already.
    Wide(String),
    /// 8-bit text in the code page of the selected font's character set (MS-WMF 2.3.3.5),
    /// which the player reads.
    Narrow(&'a [u8]),
}

impl TextUnits<'_> {
    /// Whether the text has no characters.
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Wide(text) => text.is_empty(),
            Self::Narrow(bytes) => bytes.is_empty(),
        }
    }
}

/// What a line of text shows of itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TextClip {
    /// The whole line.
    Whole,
    /// Only what lies inside a rectangle in logical units (`ETO_CLIPPED`).
    Inside(Rectangle),
}

/// A state restore (`RestoreDC`): which saved state the record goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restore {
    /// Back this many saves from the current state: a negative count, in both formats.
    Back(usize),
    /// To the save of this number, counted from 1 at the first save, which drops it and the
    /// saves after it: a positive count of WMF (MS-WMF `META_RESTOREDC`).
    To(usize),
}

impl Restore {
    /// The restore of an `EMR_RESTOREDC` count, which MS-EMF allows only negative: `None` for
    /// another count.
    pub(crate) fn emf(count: i32) -> Option<Self> {
        (count < 0).then(|| Self::Back(usize::try_from(count.unsigned_abs()).unwrap_or(usize::MAX)))
    }

    /// The restore of a `META_RESTOREDC` count: back for a negative count, to a save for a
    /// positive one, and `None` for 0, which names no save.
    pub(crate) fn wmf(count: i16) -> Option<Self> {
        let number = usize::from(count.unsigned_abs());
        match count.signum() {
            -1 => Some(Self::Back(number)),
            1 => Some(Self::To(number)),
            _ => None,
        }
    }
}

/// Background mode (`SetBkMode`): whether text fills behind its characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BkMode {
    /// No background fill behind text (`TRANSPARENT`).
    #[default]
    Transparent,
    /// Fills behind text with the current background color (`OPAQUE`).
    Opaque,
}

/// One colored vertex of `EMR_GRADIENTFILL` (`TRIVERTEX`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GradientVertex {
    pub(crate) point: Point,
    pub(crate) color: Rgb,
}

/// The mesh elements of `EMR_GRADIENTFILL`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GradientMesh {
    /// Horizontal linear gradient rectangles (`GRADIENT_FILL_RECT_H`), pairs of vertex indices.
    RectH(Vec<(usize, usize)>),
    /// Vertical linear gradient rectangles (`GRADIENT_FILL_RECT_V`), pairs of vertex indices.
    RectV(Vec<(usize, usize)>),
    /// Gouraud-shaded triangles (`GRADIENT_FILL_TRIANGLE`), triples of vertex indices.
    Triangle(Vec<(usize, usize, usize)>),
}

/// The line dash style of a pen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum PenStyle {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
    UserStyle(Vec<f64>),
}

/// A pen. A pen without a color draws nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pen {
    pub(crate) color: Option<Rgb>,
    /// The width in logical units, or `None` for one device pixel.
    pub(crate) width: Option<f64>,
    pub(crate) style: PenStyle,
    pub(crate) ends: PenEnds,
    pub(crate) join: PenJoin,
}

/// The ends of a pen's open lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PenEnds {
    /// The end style that the pen states, as a pen of `EMR_EXTCREATEPEN` does.
    Stated(StrokeCap),
    /// No end style, as a pen of `EMR_CREATEPEN`, a stock pen or a pen of a WMF file: the player
    /// chooses the ends.
    Unstated,
}

/// How a pen's lines join at their corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PenJoin {
    /// The join that the pen states, as a geometric pen of `EMR_EXTCREATEPEN` does.
    Stated(Join),
    /// No join, as a pen of `EMR_CREATEPEN`, a stock pen, a cosmetic pen or a pen of a WMF file:
    /// the player chooses the join.
    Unstated,
}

impl Pen {
    /// A solid pen of `color` and `width` that states neither an end style nor a join.
    pub(crate) const fn solid(color: Option<Rgb>, width: Option<f64>) -> Self {
        Self {
            color,
            width,
            style: PenStyle::Solid,
            ends: PenEnds::Unstated,
            join: PenJoin::Unstated,
        }
    }
}

/// A brush. A brush without a color fills nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Brush {
    pub(crate) color: Option<Rgb>,
}

/// A font (`LOGFONTW`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Font {
    pub(crate) face: String,
    pub(crate) height: i32,
    pub(crate) weight: i32,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strikeout: bool,
    pub(crate) escapement: i32,
    /// The character set (`lfCharSet`), whose code page decodes the 8-bit text of WMF records.
    pub(crate) charset: CharacterSet,
    /// The `lfCharSet` value as the record writes it, which [`CharacterSet`] does not keep for
    /// the values that read as ANSI.
    pub(crate) charset_value: u8,
    /// The pitch and family (`lfPitchAndFamily`).
    pub(crate) pitch_and_family: u8,
}

/// An object of the object table.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Object {
    Pen(Pen),
    Brush(Brush),
    Font(Font),
    /// An object that is not drawn with, such as a palette or a region, which still takes its
    /// place in the object table of a WMF file.
    Other,
}

/// The flags of `SetTextAlign` (MS-WMF `TextAlignmentMode`) that the player draws text with,
/// read once from the record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextAlignment {
    /// Where the reference point lies around the text.
    pub(crate) align: TextAlign,
    /// Whether text starts at the current position, in place of its record's reference point,
    /// and moves it by its advances (`TA_UPDATECP`).
    pub(crate) updates_position: bool,
}

impl TextAlignment {
    /// The flags of the value of a `SetTextAlign` record. The player keeps no other flag.
    pub(crate) fn from_flags(flags: u32) -> Self {
        let horizontal = match flags & (codes::TA_RIGHT | codes::TA_CENTER) {
            codes::TA_CENTER => Horizontal::Center,
            codes::TA_RIGHT => Horizontal::Right,
            _ => Horizontal::Left,
        };
        let vertical = match flags & (codes::TA_BOTTOM | codes::TA_BASELINE) {
            codes::TA_BASELINE => Vertical::Baseline,
            codes::TA_BOTTOM => Vertical::Bottom,
            _ => Vertical::Top,
        };
        Self {
            align: TextAlign {
                horizontal,
                vertical,
            },
            updates_position: flags & codes::TA_UPDATECP != 0,
        }
    }
}

/// Whether a pen style draws as the player draws a pen: solid, dashed, dotted, inside-frame,
/// or null. `PS_USERSTYLE` is honoured only when `EMR_EXTCREATEPEN` provides style entries.
pub(crate) fn supported_pen_style(style: u32, has_user_style: bool) -> bool {
    match style & codes::PS_STYLE_MASK {
        codes::PS_SOLID
        | codes::PS_DASH
        | codes::PS_DOT
        | codes::PS_DASHDOT
        | codes::PS_DASHDOTDOT
        | codes::PS_NULL
        | codes::PS_INSIDEFRAME => true,
        codes::PS_USERSTYLE => has_user_style,
        _ => false,
    }
}

/// Decodes the dash style from the low 4 bits of a GDI pen style.
pub(crate) fn pen_style(style: u32, user_entries: Option<Vec<f64>>) -> PenStyle {
    match style & codes::PS_STYLE_MASK {
        codes::PS_DASH => PenStyle::Dash,
        codes::PS_DOT => PenStyle::Dot,
        codes::PS_DASHDOT => PenStyle::DashDot,
        codes::PS_DASHDOTDOT => PenStyle::DashDotDot,
        codes::PS_USERSTYLE => user_entries
            .filter(|entries| !entries.is_empty())
            .map_or(PenStyle::Solid, PenStyle::UserStyle),
        _ => PenStyle::Solid,
    }
}

/// Decodes the endcap style from `PS_ENDCAP_*` bits (defaults to round, as GDI does).
pub(crate) const fn pen_cap(style: u32) -> StrokeCap {
    match style & codes::PS_ENDCAP_MASK {
        codes::PS_ENDCAP_SQUARE => StrokeCap::Square,
        codes::PS_ENDCAP_FLAT => StrokeCap::Flat,
        _ => StrokeCap::Round,
    }
}

/// Decodes the join that an extended pen states: a geometric pen's `PS_JOIN_*` bits (round when
/// they hold none); a cosmetic pen states none.
pub(crate) const fn pen_join(style: u32) -> PenJoin {
    if style & codes::PS_GEOMETRIC == 0 {
        return PenJoin::Unstated;
    }
    PenJoin::Stated(match style & codes::PS_JOIN_MASK {
        codes::PS_JOIN_BEVEL => Join::Bevel,
        codes::PS_JOIN_MITER => Join::Miter,
        _ => Join::Round,
    })
}

/// Whether a brush style fills as the player fills: solid (`BS_SOLID`) or not at all
/// (`BS_NULL`). Hatches and patterns are not drawn.
pub(crate) fn plain_brush(style: u32) -> bool {
    matches!(style, codes::BS_SOLID | codes::BS_NULL)
}

/// A pen of a style, a width in logical units and a color value, which states no end style: a
/// width of 0 is one device pixel, and a pen of the null style draws nothing. An unsupported style and a record too short
/// for its color (`None`), which draws black, warn.
pub(crate) fn pen(
    warnings: &mut Warnings,
    record: RecordType,
    style: u32,
    width: f64,
    value: Option<u32>,
) -> Pen {
    honour(
        warnings,
        record,
        supported_pen_style(style, false) && value.is_some(),
    );
    let drawn = style & codes::PS_STYLE_MASK != codes::PS_NULL;
    Pen {
        color: drawn.then(|| read::color(value.unwrap_or(0))),
        width: (width > 0.0).then_some(width),
        style: pen_style(style, None),
        ends: PenEnds::Unstated,
        join: PenJoin::Unstated,
    }
}

/// `SetBkMode`: `TRANSPARENT` or `OPAQUE`; any other value warns and keeps transparent.
pub(crate) fn bk_mode(warnings: &mut Warnings, record: RecordType, mode: u32) -> Command<'static> {
    let honoured = mode == codes::TRANSPARENT || mode == codes::OPAQUE;
    honour(warnings, record, honoured);
    Command::BackgroundMode(if mode == codes::OPAQUE {
        BkMode::Opaque
    } else {
        BkMode::Transparent
    })
}

/// A brush of a style and a color value: a solid or hatched brush fills with its color, and a
/// null brush fills nothing. A style that the player does not draw, such as a hatch, and a
/// record too short for its color (`None`) warn.
pub(crate) fn brush(
    warnings: &mut Warnings,
    record: RecordType,
    style: u32,
    value: Option<u32>,
) -> Brush {
    honour(warnings, record, plain_brush(style) && value.is_some());
    let color = (style != codes::BS_NULL).then(|| read::color(value.unwrap_or(0)));
    Brush { color }
}

/// `SetWindowExtEx`: the extent of the window. A width or a height of 0, which the player keeps
/// as a scale of 1, warns.
pub(crate) fn window_extent(
    warnings: &mut Warnings,
    record: RecordType,
    extent: Size,
) -> Command<'static> {
    let honoured = extent.width != 0.0 && extent.height != 0.0;
    honour(warnings, record, honoured);
    Command::WindowExtent(extent)
}

/// `SetMapMode`. A map mode outside `MapMode`, which draws as `MM_TEXT`, warns.
pub(crate) fn map_mode(warnings: &mut Warnings, record: RecordType, mode: u32) -> Command<'static> {
    honour(warnings, record, MapMode::names(mode));
    Command::MapMode(MapMode::from_value(mode))
}

/// `SetPolyFillMode`: `WINDING` fills where the edges wind, and another mode fills by parity; a
/// mode other than the two warns.
pub(crate) fn fill_mode(
    warnings: &mut Warnings,
    record: RecordType,
    mode: u32,
) -> Command<'static> {
    let honoured = mode == codes::WINDING || mode == codes::ALTERNATE;
    honour(warnings, record, honoured);
    Command::FillRule(if mode == codes::WINDING {
        FillRule::NonZero
    } else {
        FillRule::EvenOdd
    })
}

/// `SetTextAlign`: the alignment and `TA_UPDATECP`. `TA_RTLREADING`, which the player does not
/// draw, warns.
pub(crate) fn text_align(
    warnings: &mut Warnings,
    record: RecordType,
    flags: u32,
) -> Command<'static> {
    honour(warnings, record, flags & codes::TA_RTLREADING == 0);
    Command::TextAlign(TextAlignment::from_flags(flags))
}

/// A record that sets a mode that the player does not keep, and draws with one value of: when
/// it asks for that value, it changes nothing, and else the player warns of it.
pub(crate) fn kept(honoured: bool) -> Decoded<'static> {
    if honoured {
        Decoded::Ignored
    } else {
        Decoded::Command(Command::ModeNotKept)
    }
}

/// `SetROP2`: the pens and the brushes draw nothing under `R2_NOP`, and their own color under
/// every other mix mode, with a warning for a mode other than `R2_COPYPEN`.
pub(crate) fn mix_mode(warnings: &mut Warnings, record: RecordType, mode: u32) -> Command<'static> {
    honour(
        warnings,
        record,
        mode == codes::R2_COPYPEN || mode == codes::R2_NOP,
    );
    Command::MixMode(if mode == codes::R2_NOP {
        MixMode::Nothing
    } else {
        MixMode::Draws
    })
}

/// Warns of a record that sets a value that the player reads or keeps in another way, unless
/// the value is `honoured`: the one that the player draws with.
pub(crate) fn honour(warnings: &mut Warnings, record: RecordType, honoured: bool) {
    if !honoured {
        warnings.push(Warning::StateNotHonoured { record });
    }
}

/// The rectangle of a text record that the background color fills (`ETO_OPAQUE`), when the
/// options ask for it and it has area.
pub(crate) fn text_background(options: u32, rectangle: Rectangle) -> Option<Rectangle> {
    let has_area = rectangle.right > rectangle.left && rectangle.bottom > rectangle.top;
    (options & codes::ETO_OPAQUE != 0 && has_area).then_some(rectangle)
}
