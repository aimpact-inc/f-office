//! Paragraph borders: the sides of `w:pBdr` and the lines and gaps of each side.

use f_office_paint::Rgb;
use f_office_units::Length;
use f_office_xml::enumeration::{Case, Values, own};
use f_office_xml::{Document, NodeId};

use super::Color;
use super::color::parse_color;
use crate::ns::W;
use crate::params;
use crate::reader::{PartReader, attribute};
use crate::warnings::Feature;
use shades::{depth_shades, relief_shades};

mod shades;

/// One side of a paragraph border.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Border {
    /// The width of the border: of all its lines and the gaps between them.
    pub width: Length,
    /// The space between the text and the line.
    pub space: Length,
    /// The line color.
    pub color: Color,
    /// The lines and the gaps across the width.
    pub parts: BorderParts,
    /// The dashes of the side's style, which a target may draw the line with: `None` for a
    /// solid style, and for a side that is read without its dashes.
    pub dash: Option<DashStyle>,
    /// Whether the side carries a shadow (`w:shadow="1"`): doubles the side's vertical layout
    /// room and draws a solid black shadow beside the bottom and right sides.
    pub(crate) shadow: bool,
    /// How the side's style `inset` or `outset` makes its box look, which a target may draw in
    /// two shades ([`Border::in_shade`]): `None` for every other style, and for a side that is
    /// read without it, such as a paragraph's.
    pub(crate) depth: Option<Depth>,
    /// The number of the side's style, by which the sides of two cells that meet are weighed
    /// ([`Border::weight`]): 1 for a side that is read without it, as for `single`.
    pub(crate) number: u8,
}

/// The style of a side of a border (`ST_Border`) as F-Office reads it: the style of its dashes
/// where it has them, else its depth for `inset` and `outset`, else the style of its lines. A
/// style that F-Office draws as one line, such as `thick`, `wave` or an art border, has the
/// lines [`LineStyle::Single`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BorderStyle {
    /// A style of solid lines.
    Lines(LineStyle),
    /// A style of dashes, such as `dotted`.
    Dashes(DashStyle),
    /// `inset` or `outset`.
    Depth(Depth),
}

impl BorderStyle {
    /// The style's name in `ST_Border`, such as `single`, `double`, `dotted` or `inset`: for a
    /// style of lines that several names read as, its plain name, `single` and not `inset`.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Lines(lines) => BORDER_LINE.names_of(&lines).last(),
            Self::Dashes(DashStyle::Pieces(style)) => Some(style.name()),
            Self::Dashes(dash) => BORDER_DASH.names_of(&dash).next(),
            Self::Depth(depth) => BORDER_DEPTH.names_of(&depth).next(),
        };
        name.unwrap_or("single")
    }
}

/// The lines of a border and the gaps between them across its width, from its top or left
/// edge: a line, a gap, a line and so on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BorderParts {
    /// The size of each part: at most three lines and the two gaps between them.
    sizes: [Length; 5],
    /// The number of parts.
    count: usize,
    /// The line style that the parts come from.
    style: LineStyle,
    /// The width of the side's line, `w:sz`: the thick line of a compound style.
    line: Length,
}

impl BorderParts {
    /// One line of `width`.
    #[must_use]
    pub const fn single(width: Length) -> Self {
        Self {
            sizes: [
                width,
                Length::ZERO,
                Length::ZERO,
                Length::ZERO,
                Length::ZERO,
            ],
            count: 1,
            style: LineStyle::Single,
            line: width,
        }
    }

    /// The parts of `sizes` of the style `style` with the line `line`, of which at most the
    /// first five count.
    fn new(style: LineStyle, line: Length, sizes: &[Length]) -> Self {
        let mut parts = Self::single(Length::ZERO);
        parts.count = sizes.len().min(parts.sizes.len());
        for (slot, size) in parts.sizes.iter_mut().zip(sizes) {
            *slot = *size;
        }
        Self {
            style,
            line,
            ..parts
        }
    }

    /// The sizes of the parts in order.
    pub(crate) fn sizes(&self) -> &[Length] {
        self.sizes.get(..self.count).unwrap_or(&self.sizes)
    }

    /// The parts of the same style whose line is cut to whole twips, toward zero, before the
    /// thin lines and the gaps of a compound style are taken from it. The parts of a [none
    /// border](Border::none) stay as they are.
    #[must_use]
    fn in_whole_twips(self) -> Self {
        if self.count == 0 {
            return self;
        }
        let line = self.line.toward_zero_whole(Length::UNITS_PER_TWIP);
        border_parts(self.style, line)
    }
}

impl Border {
    /// A border of `parts`, as wide as all of them, `space` from the text.
    #[must_use]
    pub fn new(parts: BorderParts, space: Length, color: Color) -> Self {
        Self {
            width: parts.sizes().iter().copied().sum(),
            space,
            color,
            parts,
            dash: None,
            shadow: false,
            depth: None,
            number: 1,
        }
    }

    /// The extra room that a shadow (`w:shadow="1"`) adds beside this border: equal to its
    /// width when shadowed, and zero otherwise.
    #[must_use]
    pub(crate) fn shadow_width(self) -> Length {
        if self.shadow {
            self.width
        } else {
            Length::ZERO
        }
    }

    /// The total room across the border and its shadow (`w:shadow="1"`): twice its width when
    /// shadowed, and its width otherwise.
    #[must_use]
    pub(crate) fn total_width(self) -> Length {
        self.width + self.shadow_width()
    }

    /// A side of `w:val="none"` with `space` between the text and where a line would stand: it
    /// draws no line and has no width (a **none border**).
    #[must_use]
    pub fn none(space: Length) -> Self {
        Self::new(
            BorderParts::new(LineStyle::None, Length::ZERO, &[]),
            space,
            Color::Auto,
        )
    }

    /// The side with its line, `w:sz`, cut to whole twips before its lines and gaps are taken
    /// from it, for a target that holds the width of a paragraph's border in whole twips
    /// (`BorderWidthUnit::WholeTwips`).
    #[must_use]
    pub fn in_whole_twips(self) -> Self {
        // The band of a wave is whole twips wide at every width of its line.
        if let Some(DashStyle::Pieces(_)) = self.dash {
            return self;
        }
        Self {
            dash: self.dash,
            shadow: self.shadow,
            depth: self.depth,
            number: self.number,
            ..Self::new(self.parts.in_whole_twips(), self.space, self.color)
        }
    }

    /// The side drawn as the band of the style `style`, as wide as the style gives
    /// ([`PieceStyle::band`]), for a target that draws it so (`WaveBorders::Waves`).
    #[must_use]
    fn in_band(self, style: PieceStyle) -> Self {
        let line = self.parts.line;
        let parts = BorderParts::new(LineStyle::Single, line, &[style.band(line)]);
        Self {
            width: parts.sizes().iter().copied().sum(),
            parts,
            dash: Some(DashStyle::Pieces(style)),
            ..self
        }
    }

    /// The side's style: the style of its dashes or of its depth, else the style of its lines.
    #[must_use]
    pub(crate) const fn style(&self) -> BorderStyle {
        match (self.dash, self.depth) {
            (Some(dash), _) => BorderStyle::Dashes(dash),
            (None, Some(depth)) => BorderStyle::Depth(depth),
            (None, None) => BorderStyle::Lines(self.parts.style),
        }
    }

    /// The width of the side's line as the file writes it (`w:sz`): of the thick line of a
    /// style of several lines.
    #[must_use]
    pub(crate) const fn line_width(&self) -> Length {
        self.parts.line
    }

    /// The weight of the side where it meets the side of another cell, which orders them: its
    /// line width, `w:sz`, in eighths of a point times the number of its style, or 1 for
    /// `dotted` and `dashed` at every width, and then the number of its style.
    #[must_use]
    pub(crate) fn weight(&self) -> (i64, u8) {
        let weight = if let Some(DashStyle::Dotted | DashStyle::Dashed) = self.dash {
            1
        } else {
            let eighths = self.parts.line.div_round(Length::UNITS_PER_EIGHTH_POINT);
            eighths.units() * i64::from(self.number)
        };
        (weight, self.number)
    }

    /// Whether the border draws no line: a [`Border::none`].
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.parts.count == 0
    }

    /// The lines that draw the border, as their offset from its top or left edge and their
    /// thickness.
    #[must_use]
    pub fn lines(&self) -> Vec<(Length, Length)> {
        self.parts
            .sizes()
            .iter()
            .scan(Length::ZERO, |offset, size| {
                let start = *offset;
                *offset += *size;
                Some((start, *size))
            })
            .step_by(2)
            .collect()
    }

    /// The lines that draw the border, as their offset from its bottom or right edge and their
    /// thickness.
    #[must_use]
    pub fn lines_from_end(&self) -> Vec<(Length, Length)> {
        let width = self.width;
        self.lines()
            .into_iter()
            .map(|(offset, thickness)| (width - offset - thickness, thickness))
            .collect()
    }

    /// Whether the border's lines touch, as the bands of a 3-D style do: each line then lies
    /// where the line before it ends as drawn ([`Border::touching_lines`]).
    #[must_use]
    pub(crate) const fn touches(&self) -> bool {
        matches!(self.parts.style, LineStyle::ThreeD(_))
    }

    /// Whether the side draws the same lines as `other`: the same line width, `w:sz`, and the
    /// same style, a style of a thick and a thin line counting as the style of a thin and a
    /// thick line with the same gap, which draws the same lines turned.
    #[must_use]
    pub(crate) fn draws_like(&self, other: &Border) -> bool {
        self.parts.line == other.parts.line
            && self.parts.style.unturned() == other.parts.style.unturned()
    }

    /// The lines of a border whose lines touch, from its top or left edge, each `thick(t)` thick
    /// for its thickness `t` and starting where the one before it ends.
    pub(crate) fn touching_lines(&self, thick: impl Fn(Length) -> Length) -> Vec<(Length, Length)> {
        self.lines()
            .into_iter()
            .scan(Length::ZERO, |offset, (_, thickness)| {
                let (start, drawn) = (*offset, thick(thickness));
                *offset += drawn;
                Some((start, drawn))
            })
            .collect()
    }

    /// The color of each line of [`Border::lines`] as drawn, from the top or left: the shades
    /// of a 3-D style in its order on the page, and the border's color for every other line.
    #[must_use]
    pub(crate) fn line_colors(&self) -> Vec<Rgb> {
        match self.parts.style {
            LineStyle::ThreeD(relief) => {
                let [light, middle, dark] = relief_shades(self.color);
                match relief {
                    Relief::Emboss => vec![light, middle, dark],
                    Relief::Engrave => vec![dark, middle, light],
                }
            }
            _ => vec![self.color.drawn(); self.lines().len()],
        }
    }

    /// The side of the style `inset` or `outset` in the shade `shade` of its color
    /// ([`depth_shades`]); every other side as it is.
    #[must_use]
    pub(crate) fn in_shade(self, shade: Shade) -> Self {
        if self.depth.is_none() {
            return self;
        }
        let [light, dark] = depth_shades(self.color);
        let channels = match shade {
            Shade::Light => light,
            Shade::Dark => dark,
        };
        Self {
            color: Color::Rgb(channels),
            ..self
        }
    }

    /// The side with its lines and gaps in the reverse order: a thin and a thick line as a thick
    /// and a thin one, and the bands of a 3-D style as those of the other one. Every other style
    /// has the same lines in both orders.
    #[must_use]
    pub(crate) fn mirrored(self) -> Self {
        let style = match self.parts.style {
            LineStyle::ThinThick(gap) => LineStyle::ThickThin(gap),
            LineStyle::ThickThin(gap) => LineStyle::ThinThick(gap),
            LineStyle::ThreeD(Relief::Emboss) => LineStyle::ThreeD(Relief::Engrave),
            LineStyle::ThreeD(Relief::Engrave) => LineStyle::ThreeD(Relief::Emboss),
            _ => return self,
        };
        Self {
            parts: border_parts(style, self.parts.line),
            ..self
        }
    }

    /// The side with a 3-D style drawn as one line of its width, as a `single` line, for a
    /// target that draws it so (`ThreeDBorders::OneLine`); every other side as it is.
    #[must_use]
    pub(crate) fn as_one_line(self) -> Self {
        if self.touches() {
            Self {
                dash: self.dash,
                shadow: self.shadow,
                depth: self.depth,
                number: self.number,
                ..Self::new(BorderParts::single(self.parts.line), self.space, self.color)
            }
        } else {
            self
        }
    }
}

/// The gaps of a compound border style: 0.75 pt for a small gap, half the line for a medium
/// one, and the line itself for a large one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Gap {
    /// `SmallGap`.
    Small,
    /// `MediumGap`.
    Medium,
    /// `LargeGap`.
    Large,
}

/// The lines of a border style as F-Office draws it (ECMA-376 Part 1, 17.18.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LineStyle {
    /// No line (`nil`, `none`).
    None,
    /// One line.
    Single,
    /// Two lines of the line's width, a line apart (`double`).
    Double,
    /// Three lines of the line's width, a line apart (`triple`).
    Triple,
    /// A thin line and a thick one (`thinThickSmallGap`, `thinThickMediumGap`,
    /// `thinThickLargeGap`).
    ThinThick(Gap),
    /// A thick line and a thin one (`thickThinSmallGap`, `thickThinMediumGap`,
    /// `thickThinLargeGap`).
    ThickThin(Gap),
    /// A thick line between two thin ones (`thinThickThinSmallGap`, `thinThickThinMediumGap`,
    /// `thinThickThinLargeGap`).
    ThinThickThin(Gap),
    /// Three bands that touch, the line between two narrower bands, in three shades of the
    /// line's color (`threeDEmboss`, `threeDEngrave`).
    ThreeD(Relief),
}

impl LineStyle {
    /// The style with a thick and a thin line read as the style of a thin and a thick line with
    /// the same gap; every other style as it is.
    const fn unturned(self) -> Self {
        match self {
            Self::ThickThin(gap) => Self::ThinThick(gap),
            other => other,
        }
    }
}

/// Which shade of a 3-D border style comes first on the page, read left to right or top to
/// bottom, on every side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Relief {
    /// `threeDEmboss`: the light band first, then the middle and the dark one.
    Emboss,
    /// `threeDEngrave`: the dark band first, then the middle and the light one.
    Engrave,
}

/// How a line of the style `inset` or `outset` makes the box that it draws look: set into the
/// page or out of it, which a target may show by drawing two of the box's sides in a dark shade
/// of the line's color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Depth {
    /// `inset`: set into the page, its top and left sides in the dark shade.
    Inset,
    /// `outset`: set out of the page, its bottom and right sides in the dark shade.
    Outset,
}

impl Depth {
    /// The other depth.
    #[must_use]
    pub(crate) const fn reversed(self) -> Self {
        match self {
            Self::Inset => Self::Outset,
            Self::Outset => Self::Inset,
        }
    }

    /// The shade of the top and the left side of a box that looks so: the light one for a box
    /// set out of the page and the dark one for a box set into it. Its bottom and right sides
    /// take the other shade.
    #[must_use]
    pub(crate) const fn top_and_left(self) -> Shade {
        match self {
            Self::Inset => Shade::Dark,
            Self::Outset => Shade::Light,
        }
    }
}

/// One of the two shades of a line of the style `inset` or `outset` ([`depth_shades`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shade {
    /// The line's color.
    Light,
    /// The line's color made darker.
    Dark,
}

impl Shade {
    /// The other shade.
    #[must_use]
    pub(crate) const fn other(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// A dash style of `ST_Border` that a target can stroke as a dashed line (ECMA-376 Part 1,
/// 17.18.2): its dashes and gaps along the line, which a target lays from a dash at the line's
/// start or fixes to the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DashStyle {
    /// `dotted`: dots as long as the line is wide, with gaps as long.
    Dotted,
    /// `dashed`: dashes three widths long, with gaps of one width.
    Dashed,
    /// `dotDash`: a dash and a dot, each followed by a gap.
    DotDash,
    /// `dotDotDash`: a dash and two dots, each followed by a gap.
    DotDotDash,
    /// `dashSmallGap`: dashes four widths long, with gaps of one width.
    SmallGap,
    /// `wave`, `doubleWave` or `dashDotStroked`, whose band shows the waves or the strokes of
    /// the style along the whole line. The band lies and meets other lines as a solid one.
    Pieces(PieceStyle),
}

impl DashStyle {
    /// The lengths of the dashes and the gaps of the pattern, in order from its first dash, in
    /// widths of the line; the pattern repeats along the line.
    #[must_use]
    pub(crate) const fn pattern(self) -> &'static [i64] {
        match self {
            Self::Dotted => &params::DOTTED_BORDER_DASHES,
            Self::Dashed => &params::DASHED_BORDER_DASHES,
            Self::DotDash => &params::DOT_DASH_BORDER_DASHES,
            Self::DotDotDash => &params::DOT_DOT_DASH_BORDER_DASHES,
            Self::SmallGap => &params::SMALL_GAP_BORDER_DASHES,
            Self::Pieces(_) => &[],
        }
    }

    /// Whether the style breaks its line into dashes, so that its line is laid out in pieces
    /// of its own, and not as a solid one: every style but a wave's.
    #[must_use]
    pub(crate) const fn breaks_line(self) -> bool {
        !matches!(self, Self::Pieces(_))
    }
}

/// The dash styles of `ST_Border`, by name; every other style has no dashes.
const DASHED_LINES: [Case<DashStyle>; 5] = [
    own("dotted", DashStyle::Dotted),
    own("dashed", DashStyle::Dashed),
    own("dotDash", DashStyle::DotDash),
    own("dotDotDash", DashStyle::DotDotDash),
    own("dashSmallGap", DashStyle::SmallGap),
];

/// The dashes of the styles of `ST_Border` that have them.
const BORDER_DASH: &Values<DashStyle> = &Values::new(&DASHED_LINES);

/// The styles of `ST_Border` that make a box look set into the page or out of it, by name.
const DEPTH_LINES: [Case<Depth>; 2] = [own("inset", Depth::Inset), own("outset", Depth::Outset)];

/// The depth of the styles of `ST_Border` that have one.
const BORDER_DEPTH: &Values<Depth> = &Values::new(&DEPTH_LINES);

/// The names of `ST_Border`: the 27 line styles and the 164 art borders.
pub(crate) const BORDER_NAMES: &[&str] = &[
    "nil",
    "none",
    "single",
    "thick",
    "double",
    "dotted",
    "dashed",
    "dotDash",
    "dotDotDash",
    "triple",
    "thinThickSmallGap",
    "thickThinSmallGap",
    "thinThickThinSmallGap",
    "thinThickMediumGap",
    "thickThinMediumGap",
    "thinThickThinMediumGap",
    "thinThickLargeGap",
    "thickThinLargeGap",
    "thinThickThinLargeGap",
    "wave",
    "doubleWave",
    "dashSmallGap",
    "dashDotStroked",
    "threeDEmboss",
    "threeDEngrave",
    "outset",
    "inset",
    "apples",
    "archedScallops",
    "babyPacifier",
    "babyRattle",
    "balloons3Colors",
    "balloonsHotAir",
    "basicBlackDashes",
    "basicBlackDots",
    "basicBlackSquares",
    "basicThinLines",
    "basicWhiteDashes",
    "basicWhiteDots",
    "basicWhiteSquares",
    "basicWideInline",
    "basicWideMidline",
    "basicWideOutline",
    "bats",
    "birds",
    "birdsFlight",
    "cabins",
    "cakeSlice",
    "candyCorn",
    "celticKnotwork",
    "certificateBanner",
    "chainLink",
    "champagneBottle",
    "checkedBarBlack",
    "checkedBarColor",
    "checkered",
    "christmasTree",
    "circlesLines",
    "circlesRectangles",
    "classicalWave",
    "clocks",
    "compass",
    "confetti",
    "confettiGrays",
    "confettiOutline",
    "confettiStreamers",
    "confettiWhite",
    "cornerTriangles",
    "couponCutoutDashes",
    "couponCutoutDots",
    "crazyMaze",
    "creaturesButterfly",
    "creaturesFish",
    "creaturesInsects",
    "creaturesLadyBug",
    "crossStitch",
    "cup",
    "decoArch",
    "decoArchColor",
    "decoBlocks",
    "diamondsGray",
    "doubleD",
    "doubleDiamonds",
    "earth1",
    "earth2",
    "eclipsingSquares1",
    "eclipsingSquares2",
    "eggsBlack",
    "fans",
    "film",
    "firecrackers",
    "flowersBlockPrint",
    "flowersDaisies",
    "flowersModern1",
    "flowersModern2",
    "flowersPansy",
    "flowersRedRose",
    "flowersRoses",
    "flowersTeacup",
    "flowersTiny",
    "gems",
    "gingerbreadMan",
    "gradient",
    "handmade1",
    "handmade2",
    "heartBalloon",
    "heartGray",
    "hearts",
    "heebieJeebies",
    "holly",
    "houseFunky",
    "hypnotic",
    "iceCreamCones",
    "lightBulb",
    "lightning1",
    "lightning2",
    "mapPins",
    "mapleLeaf",
    "mapleMuffins",
    "marquee",
    "marqueeToothed",
    "moons",
    "mosaic",
    "musicNotes",
    "northwest",
    "ovals",
    "packages",
    "palmsBlack",
    "palmsColor",
    "paperClips",
    "papyrus",
    "partyFavor",
    "partyGlass",
    "pencils",
    "people",
    "peopleWaving",
    "peopleHats",
    "poinsettias",
    "postageStamp",
    "pumpkin1",
    "pushPinNote2",
    "pushPinNote1",
    "pyramids",
    "pyramidsAbove",
    "quadrants",
    "rings",
    "safari",
    "sawtooth",
    "sawtoothGray",
    "scaredCat",
    "seattle",
    "shadowedSquares",
    "sharksTeeth",
    "shorebirdTracks",
    "skyrocket",
    "snowflakeFancy",
    "snowflakes",
    "sombrero",
    "southwest",
    "stars",
    "starsTop",
    "stars3d",
    "starsBlack",
    "starsShadowed",
    "sun",
    "swirligig",
    "tornPaper",
    "tornPaperBlack",
    "trees",
    "triangleParty",
    "triangles",
    "tribal1",
    "tribal2",
    "tribal3",
    "tribal4",
    "tribal5",
    "tribal6",
    "twistedLines1",
    "twistedLines2",
    "vine",
    "waveline",
    "weavingAngles",
    "weavingBraid",
    "weavingRibbon",
    "weavingStrips",
    "whiteFlowers",
    "woodwork",
    "xIllusions",
    "zanyTriangles",
    "zigZag",
    "zigZagStitch",
];

/// An art style of `ST_Border`, such as `apples`: one of the names after the line styles, whose
/// side of a page border Word draws as pictures, and whose `w:sz` counts in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ArtStyle(u8);

impl ArtStyle {
    /// The art style of the name `name`, as the schema spells it, or `None` for a line style and
    /// for any other text.
    #[must_use]
    pub fn of_name(name: &str) -> Option<Self> {
        let index = BORDER_NAMES
            .get(params::LINE_STYLE_NAMES..)?
            .iter()
            .position(|art| *art == name)?;
        u8::try_from(index).ok().map(Self)
    }

    /// The name of the art style, as the schema spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        BORDER_NAMES
            .get(params::LINE_STYLE_NAMES + usize::from(self.0))
            .copied()
            .unwrap_or_default()
    }
}

/// A style of `ST_Border` that a target can draw on a page border's side as a row of pieces,
/// small pictures of the side's color with masks of one bit a pixel
/// ([`BorderStyles::draws_pieces`](crate::reader::settings::BorderStyles::draws_pieces)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum PieceStyle {
    /// `wave`: one wave.
    Wave,
    /// `doubleWave`: two waves.
    DoubleWave,
    /// `dashDotStroked`: slanted strokes of a dash and a dot.
    DashDotStroked,
}

impl PieceStyle {
    /// The styles with their names, as the schema spells them.
    const NAMES: [(Self, &'static str); 3] = [
        (Self::Wave, "wave"),
        (Self::DoubleWave, "doubleWave"),
        (Self::DashDotStroked, "dashDotStroked"),
    ];

    /// The style of the name `name`, as the schema spells it, or `None` for any other text.
    #[must_use]
    pub fn of_name(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(_, own)| *own == name)
            .map(|&(style, _)| style)
    }

    /// The name of the style, as the schema spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(style, _)| *style == self)
            .map_or("", |&(_, name)| name)
    }

    /// The width of the band that a line of the style of a table or a paragraph takes, whose
    /// `w:sz` is `line`.
    fn band(self, line: Length) -> Length {
        let wide = eighth_points(i64::from(params::WIDE_WAVE_PIECE_EIGHTHS));
        eighth_points(match self {
            Self::Wave if line == wide => params::WIDE_WAVE_BAND_EIGHTHS,
            Self::Wave | Self::DashDotStroked => params::WAVE_BAND_EIGHTHS,
            Self::DoubleWave => params::DOUBLE_WAVE_BAND_EIGHTHS,
        })
    }

    /// The band of a side of the style `eighths` eighths of a point wide (`w:sz`) across the
    /// side, and the length of each full piece along it, in device dots.
    pub(crate) const fn band_and_tile(self, eighths: u32) -> (i64, i64) {
        match self {
            Self::Wave if eighths == params::WIDE_WAVE_PIECE_EIGHTHS => (
                params::WIDE_WAVE_PIECE_BAND_DOTS,
                params::WIDE_WAVE_PIECE_TILE_DOTS,
            ),
            Self::Wave => (params::WAVE_PIECE_BAND_DOTS, params::WAVE_PIECE_TILE_DOTS),
            Self::DoubleWave => (
                params::DOUBLE_WAVE_PIECE_BAND_DOTS,
                params::DOUBLE_WAVE_PIECE_TILE_DOTS,
            ),
            Self::DashDotStroked => (
                params::DASH_DOT_STROKED_PIECE_BAND_DOTS,
                params::DASH_DOT_STROKED_PIECE_TILE_DOTS,
            ),
        }
    }
}

/// The line styles of `ST_Border` that F-Office draws as their own lines. A target may draw
/// the large gap styles as one line
/// ([`BorderStyles::drawn`](crate::reader::settings::BorderStyles::drawn)).
const DRAWN_LINES: [Case<LineStyle>; 18] = [
    own("threeDEmboss", LineStyle::ThreeD(Relief::Emboss)),
    own("threeDEngrave", LineStyle::ThreeD(Relief::Engrave)),
    own("inset", LineStyle::Single),
    own("outset", LineStyle::Single),
    own("nil", LineStyle::None),
    own("none", LineStyle::None),
    own("single", LineStyle::Single),
    own("double", LineStyle::Double),
    own("triple", LineStyle::Triple),
    own("thinThickSmallGap", LineStyle::ThinThick(Gap::Small)),
    own("thickThinSmallGap", LineStyle::ThickThin(Gap::Small)),
    own(
        "thinThickThinSmallGap",
        LineStyle::ThinThickThin(Gap::Small),
    ),
    own("thinThickMediumGap", LineStyle::ThinThick(Gap::Medium)),
    own("thickThinMediumGap", LineStyle::ThickThin(Gap::Medium)),
    own(
        "thinThickThinMediumGap",
        LineStyle::ThinThickThin(Gap::Medium),
    ),
    own("thinThickLargeGap", LineStyle::ThinThick(Gap::Large)),
    own("thickThinLargeGap", LineStyle::ThickThin(Gap::Large)),
    own(
        "thinThickThinLargeGap",
        LineStyle::ThinThickThin(Gap::Large),
    ),
];

/// `ST_Border` of a side of a paragraph, table or cell border: each style that F-Office
/// does not draw as its own lines, such as `dotted`, `wave` and an art border, is drawn as one
/// line. A side without a style, or whose style is text outside the type, has no
/// line, where F-Office drew text as one line before.
pub(crate) const BORDER_LINE: &Values<LineStyle> =
    &Values::with_others(&DRAWN_LINES, BORDER_NAMES, LineStyle::Single);

/// The parts of a border of the line style `style` whose line is `line` wide: one line, three
/// of a double border, five of a triple border, and the lines and gaps of a gap style such as
/// `thinThickSmallGap`. A small or medium gap style's thick line is the line, and its thin lines
/// and gaps are 0.75 pt for a small gap and half the line for a medium gap; a large gap style's
/// lines are 1.5 pt and 0.75 pt and its gaps the line. From the top or the left, the lines of a
/// compound style are in the reverse order of its name: the thick line of `thinThickSmallGap`
/// is on top.
pub(super) fn border_parts(style: LineStyle, line: Length) -> BorderParts {
    // The thin line, the thick line and the gap of a gap style.
    let gap = |gap: Gap| match gap {
        Gap::Small => {
            let small = eighth_points(params::SMALL_GAP_EIGHTHS);
            (small, line, small)
        }
        Gap::Medium => {
            let medium = line.div_toward_zero(params::MEDIUM_GAP_PARTS);
            (medium, line, medium)
        }
        Gap::Large => (
            eighth_points(params::LARGE_GAP_THIN_EIGHTHS),
            eighth_points(params::LARGE_GAP_THICK_EIGHTHS),
            line,
        ),
    };
    // The lines of a compound style in the order of its name, each with the gap after it.
    let compound = |lines: &[Length], gap: Length| {
        let sizes: Vec<Length> = lines
            .iter()
            .rev()
            .flat_map(|size| [gap, *size])
            .skip(1)
            .collect();
        BorderParts::new(style, line, &sizes)
    };
    let repeated = |count: i64| {
        BorderParts::new(
            style,
            line,
            &vec![line; usize::try_from(count).unwrap_or(1)],
        )
    };
    match style {
        LineStyle::None | LineStyle::Single => BorderParts::new(style, line, &[line]),
        LineStyle::Double => repeated(params::DOUBLE_BORDER_PARTS),
        LineStyle::Triple => repeated(params::TRIPLE_BORDER_PARTS),
        LineStyle::ThinThick(size) => {
            let (thin, thick, space) = gap(size);
            compound(&[thin, thick], space)
        }
        LineStyle::ThickThin(size) => {
            let (thin, thick, space) = gap(size);
            compound(&[thick, thin], space)
        }
        LineStyle::ThinThickThin(size) => {
            let (thin, thick, space) = gap(size);
            compound(&[thin, thick, thin], space)
        }
        LineStyle::ThreeD(_) => {
            let [narrow, wide] = params::THREE_D_BAND_EIGHTHS;
            let eighths = if line < eighth_points(params::THREE_D_WIDE_LINE_EIGHTHS) {
                narrow
            } else {
                wide
            };
            let band = eighth_points(eighths);
            BorderParts::new(style, line, &[band, Length::ZERO, line, Length::ZERO, band])
        }
    }
}

/// `eighths` eighths of a point.
fn eighth_points(eighths: i64) -> Length {
    Length::from_eighth_points(eighths).unwrap_or(Length::ZERO)
}

/// The borders of a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Borders {
    /// The line above the paragraph.
    pub top: Option<Border>,
    /// The line below the paragraph.
    pub bottom: Option<Border>,
    /// The line at the paragraph's left side.
    pub left: Option<Border>,
    /// The line at the paragraph's right side.
    pub right: Option<Border>,
    /// The line between two paragraphs of a group with equal borders (`w:between`).
    pub between: Option<Border>,
    /// Whether the paragraph has a visible bar border (`w:bar`), which is not drawn but still
    /// counts as a paragraph border for pre-mode-15 text-piece suppression.
    pub bar: bool,
}

impl Borders {
    /// The borders with the line of each side cut to whole twips ([`Border::in_whole_twips`]),
    /// for a target that holds the width of a paragraph's border in whole twips
    /// (`BorderWidthUnit::WholeTwips`).
    #[must_use]
    pub fn in_whole_twips(self) -> Self {
        let cut = |side: Option<Border>| side.map(Border::in_whole_twips);
        Self {
            top: cut(self.top),
            bottom: cut(self.bottom),
            left: cut(self.left),
            right: cut(self.right),
            between: cut(self.between),
            bar: self.bar,
        }
    }

    /// The borders with each side of a 3-D style drawn as one line ([`Border::as_one_line`]),
    /// for a target that draws them so (`ThreeDBorders::OneLine`).
    #[must_use]
    pub fn as_one_line(self) -> Self {
        let one = |side: Option<Border>| side.map(Border::as_one_line);
        Self {
            top: one(self.top),
            bottom: one(self.bottom),
            left: one(self.left),
            right: one(self.right),
            between: one(self.between),
            bar: self.bar,
        }
    }

    /// The borders without their top and bottom [none borders](Border::none), for a target
    /// whose paragraphs drop them (`NoneBorders::Dropped`).
    #[must_use]
    pub fn without_none(self) -> Self {
        let line = |side: Option<Border>| side.filter(|border| !border.is_none());
        Self {
            top: line(self.top),
            bottom: line(self.bottom),
            ..self
        }
    }

    /// Whether any side of the paragraph's borders draws a visible line (`w:top`, `w:bottom`,
    /// `w:left`, `w:right`, `w:between`, or `w:bar`), excluding `w:val="none"` spacer borders.
    #[must_use]
    pub fn has_visible_side(self) -> bool {
        self.bar
            || [self.top, self.bottom, self.left, self.right, self.between]
                .into_iter()
                .flatten()
                .any(|border| !border.is_none())
    }
}

/// A side of a paragraph's border that one level of the cascade names in its `w:pBdr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedSide {
    /// The side with its line, or a top or bottom [none border](Border::none).
    Line(Border),
    /// The side with `w:val="nil"`: draws no line and hides any side from a lower level, while
    /// keeping a non-zero border descriptor that suppresses pre-mode-15 512-character text-piece
    /// splits.
    Nil,
    /// The side without a line or non-zero descriptor (such as `w:val="none"` with zero space):
    /// draws none, hides any side from a lower level, and clears the border descriptor to zero.
    Hidden,
}

impl NamedSide {
    /// The border that the side draws, if any.
    #[must_use]
    pub fn line(side: Option<Self>) -> Option<Border> {
        match side {
            Some(Self::Line(border)) => Some(border),
            Some(Self::Nil | Self::Hidden) | None => None,
        }
    }

    /// Whether the side holds a non-zero Word border descriptor (`Line` including `none` spacer
    /// borders with `w:space > 0`, or `Nil`).
    #[must_use]
    const fn has_descriptor(side: Option<Self>) -> bool {
        matches!(side, Some(Self::Line(_) | Self::Nil))
    }
}

/// The state of a paragraph's `w:bar` border in one level of the cascade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedBar {
    /// A visible bar border style.
    Line,
    /// `w:val="nil"`: not drawn, but keeps a non-zero border descriptor.
    Nil,
    /// `w:val="none"` or unreadable: clears any bar border from a lower level.
    Hidden,
}

/// The sides of a paragraph's border by name, `w:top`, `w:bottom`, `w:left`, `w:right`,
/// `w:between` and `w:bar` of `w:pBdr`, each taken from the nearest level of the cascade that
/// names it; `None` for a side that no level names. `w:start` and `w:end` name no side here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NamedSides {
    /// The side above the paragraph.
    pub top: Option<NamedSide>,
    /// The side below the paragraph.
    pub bottom: Option<NamedSide>,
    /// The side at the paragraph's left.
    pub left: Option<NamedSide>,
    /// The side at the paragraph's right.
    pub right: Option<NamedSide>,
    /// The side between two paragraphs of a group.
    pub between: Option<NamedSide>,
    /// The bar border (`w:bar`), if named at this level.
    pub bar: Option<NamedBar>,
}

impl NamedSides {
    /// Overlays the sides that `other` names on these: each of them wins, and the others stay.
    pub fn apply(&mut self, other: &Self) {
        for (side, named) in [
            (&mut self.top, other.top),
            (&mut self.bottom, other.bottom),
            (&mut self.left, other.left),
            (&mut self.right, other.right),
            (&mut self.between, other.between),
        ] {
            if named.is_some() {
                *side = named;
            }
        }
        if other.bar.is_some() {
            self.bar = other.bar;
        }
    }

    /// Overlays the sides that `other` names on the sides of `sides`, which start empty when
    /// no level before named one; `None` in `other` leaves `sides` as it is.
    pub fn overlay(sides: &mut Option<Box<Self>>, other: Option<&Self>) {
        if let Some(other) = other {
            sides.get_or_insert_with(Box::default).apply(other);
        }
    }

    /// The borders that the sides draw: a hidden or nil side, and a side that no level names,
    /// draws none.
    #[must_use]
    pub fn borders(self) -> Borders {
        Borders {
            top: NamedSide::line(self.top),
            bottom: NamedSide::line(self.bottom),
            left: NamedSide::line(self.left),
            right: NamedSide::line(self.right),
            between: NamedSide::line(self.between),
            bar: matches!(self.bar, Some(NamedBar::Line)),
        }
    }

    /// Whether any resolved side holds a non-zero Word border descriptor (visible line, `w:val="nil"`,
    /// or `w:val="none"` with `w:space > 0`), which suppresses pre-mode-15 512-character text-piece
    /// splits.
    #[must_use]
    pub const fn has_non_zero_side(self) -> bool {
        matches!(self.bar, Some(NamedBar::Line | NamedBar::Nil))
            || NamedSide::has_descriptor(self.top)
            || NamedSide::has_descriptor(self.bottom)
            || NamedSide::has_descriptor(self.left)
            || NamedSide::has_descriptor(self.right)
            || NamedSide::has_descriptor(self.between)
    }
}

/// Reads the top, bottom, left and right sides of `w:pBdr`, as the borders of the level
/// ([`Borders`]) and as the sides that it names ([`NamedSides`]). A top or bottom side of
/// `w:val="none"` with a space above 0 reads as a [none border](Border::none), which the layout
/// keeps or drops by its target; one of `nil` reads as [`NamedSide::Nil`] and draws no border;
/// one of `none` without a space is [`NamedSide::Hidden`]. The borders take `w:start` and `w:end`
/// for a left and a right side without a line; the named sides do not. It reads the side between
/// the paragraphs of a group (`w:between`), which the layout draws or drops by its target. Each
/// side keeps the dashes of its style ([`Border::dash`]), which a target may draw it with. A bar
/// border (`w:bar`) is not drawn, with a warning when it has a line ([`has_line`]), and is
/// recorded on [`Borders::bar`] and [`NamedSides::bar`].
pub(super) fn read_borders(reader: &mut PartReader, node: NodeId) -> (Borders, NamedSides) {
    let doc = reader.doc;
    let is_nil = |side: NodeId| doc.attribute(side, Some(W), "val") == Some("nil");
    let bar = doc.child(node, W, "bar").map(|side| {
        if has_line(doc, side) {
            NamedBar::Line
        } else if is_nil(side) {
            NamedBar::Nil
        } else {
            NamedBar::Hidden
        }
    });
    if bar == Some(NamedBar::Line) {
        reader.feature_not_supported(Feature::BarBorder);
    }
    let mut named = |name, edge: bool| {
        let side = doc.child(node, W, name)?;
        let shadow = has_shadow(doc, side);
        let line = read_border(reader, side)
            .map(|border| Border {
                dash: dash_of(doc, side).or(border.dash),
                shadow,
                ..border
            })
            .or_else(|| edge.then(|| read_none(reader, side))?);
        Some(match line {
            Some(border) => NamedSide::Line(border),
            None if is_nil(side) => NamedSide::Nil,
            None => NamedSide::Hidden,
        })
    };
    let left = named("left", false);
    let left_start = NamedSide::line(left).or_else(|| NamedSide::line(named("start", false)));
    let right = named("right", false);
    let right_end = NamedSide::line(right).or_else(|| NamedSide::line(named("end", false)));
    let sides = NamedSides {
        top: named("top", true),
        bottom: named("bottom", true),
        left,
        right,
        between: named("between", false),
        bar,
    };
    let borders = Borders {
        left: left_start,
        right: right_end,
        ..sides.borders()
    };
    (borders, sides)
}

/// Whether the border side `side` has a line: a style of `ST_Border` other than `none` and
/// `nil`, an art border too, which [`BORDER_LINE`] draws as one line. A side without a style,
/// or whose style is text outside the type, has none. It reads the style without the warnings
/// of a side that F-Office draws.
fn has_line(doc: &Document, side: NodeId) -> bool {
    doc.attribute(side, Some(W), "val")
        .and_then(|name| BORDER_LINE.find(name))
        .is_some_and(|(style, _, _)| !matches!(style, LineStyle::None))
}

/// Reads a side of `w:val="none"` whose space is above 0 as a [none border](Border::none).
/// A missing or unreadable space is 0.
fn read_none(reader: &mut PartReader, side: NodeId) -> Option<Border> {
    let named = reader.doc.attribute(side, Some(W), "val") == Some("none");
    let space = Length::from_points(reader.whole_number(side, "space").unwrap_or(0))?;
    (named && space > Length::ZERO).then(|| Border::none(space))
}

/// Reads one border side, such as `w:top`, whose style reads through [`BORDER_LINE`]. A side
/// without a style, or a `none` or `nil` side, has no line. One of `wave`, `doubleWave` or
/// `dashDotStroked` is a band where the target draws it so (`WaveBorders::Waves`).
pub(crate) fn read_border(reader: &mut PartReader, side: NodeId) -> Option<Border> {
    if reader.border_styles().draws_waves()
        && let Some(style) =
            (reader.doc.attribute(side, Some(W), "val")).and_then(PieceStyle::of_name)
    {
        let line = read_border_as(reader, side, LineStyle::Single)?;
        return Some(line.in_band(style));
    }
    let style = read_line_style(reader, side, BORDER_LINE)?;
    read_border_as(reader, side, style)
}

/// The line style of the border side `side` as `table` reads it and as the part's target draws
/// it ([`BorderStyles::drawn`](crate::reader::settings::BorderStyles::drawn)). A style that the
/// target draws as another, such as a large gap style that it draws as one line, gives the
/// warning `value-not-supported`.
pub(crate) fn read_line_style(
    reader: &mut PartReader,
    side: NodeId,
    table: &'static Values<LineStyle>,
) -> Option<LineStyle> {
    let style = reader.enumeration(side, "val", table)?;
    let drawn = reader.border_styles().drawn(style);
    if drawn != style {
        let doc = reader.doc;
        if let Some((_, spelling, _)) = doc
            .attribute(side, Some(W), "val")
            .and_then(|name| table.find(name))
        {
            reader.not_supported(side, attribute("val"), spelling);
        }
    }
    Some(drawn)
}

/// Reads one side of a table's or a cell's borders, as [`read_border`] does, with the dashes,
/// the depth and the number of its style.
pub(crate) fn read_table_border(reader: &mut PartReader, side: NodeId) -> Option<Border> {
    let dash = dash_of(reader.doc, side);
    let depth = reader
        .doc
        .attribute(side, Some(W), "val")
        .and_then(|name| BORDER_DEPTH.find(name))
        .map(|(depth, _, _)| *depth);
    let number = style_number(reader.doc, side);
    read_border(reader, side).map(|border| Border {
        dash: dash.or(border.dash),
        depth,
        number,
        ..border
    })
}

/// The number of the style of the border side `side`, such as `w:top`: its place in the order of
/// `ST_Border` ([`BORDER_NAMES`]) from `single`, 1, or 1 for a style that does not read.
fn style_number(doc: &Document, side: NodeId) -> u8 {
    let single = BORDER_NAMES.iter().position(|name| *name == "single");
    doc.attribute(side, Some(W), "val")
        .and_then(|name| BORDER_NAMES.iter().position(|other| *other == name))
        .and_then(|at| at.checked_sub(single?)?.checked_add(1))
        .and_then(|number| u8::try_from(number).ok())
        .unwrap_or(1)
}

/// The dashes of the style of the border side `side`, such as `w:top`: `None` for a style
/// without dashes.
pub(crate) fn dash_of(doc: &Document, side: NodeId) -> Option<DashStyle> {
    doc.attribute(side, Some(W), "val")
        .and_then(|name| BORDER_DASH.find(name))
        .map(|(dash, _, _)| *dash)
}

/// Whether the border side `side`, such as `w:top`, has a shadow (`w:shadow`).
pub(crate) fn has_shadow(doc: &Document, side: NodeId) -> bool {
    doc.attribute(side, Some(W), "shadow")
        .and_then(crate::on_off::read)
        == Some(true)
}

/// Reads one border side, such as `w:top`, of the line style `style`. A missing width or space
/// is 0, and so is one that does not read.
pub(crate) fn read_border_as(
    reader: &mut PartReader,
    side: NodeId,
    style: LineStyle,
) -> Option<Border> {
    if style == LineStyle::None {
        return None;
    }
    let doc = reader.doc;
    let line = Length::from_eighth_points(reader.whole_number(side, "sz").unwrap_or(0))?;
    let space = Length::from_points(reader.whole_number(side, "space").unwrap_or(0))?;
    Some(Border::new(
        border_parts(style, line),
        space,
        doc.attribute(side, Some(W), "color")
            .map_or(Color::Auto, parse_color),
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        Border, BorderParts, Borders, Color, Depth, Gap, LineStyle, NamedBar, NamedSide,
        NamedSides, Relief, Shade, border_parts,
    };
    use f_office_paint::Rgb;
    use f_office_units::Length;

    /// A side of the 3-D style `relief` of the line `eighths` eighths of a point wide in
    /// `color`.
    fn relief(relief: Relief, eighths: i64, color: Color) -> Border {
        let line = Length::from_eighth_points(eighths).unwrap();
        Border::new(
            border_parts(LineStyle::ThreeD(relief), line),
            Length::ZERO,
            color,
        )
    }

    #[test]
    fn shades_an_inset_or_outset_side_and_leaves_every_other_side_as_it_is() {
        let side = |color: Color, depth: Option<Depth>| Border {
            depth,
            ..Border::new(
                border_parts(LineStyle::Single, Length::from_eighth_points(12).unwrap()),
                Length::ZERO,
                color,
            )
        };
        let shaded =
            |color: Color, shade: Shade| side(color, Some(Depth::Outset)).in_shade(shade).color;
        // The dark shade halves each channel, rounded down; the light shade is the color.
        assert_eq!(
            shaded(Color::Rgb([0xC0, 0, 0]), Shade::Dark),
            Color::Rgb([96, 0, 0])
        );
        assert_eq!(
            shaded(Color::Rgb([0x7F, 0xFF, 0x01]), Shade::Dark),
            Color::Rgb([63, 127, 0])
        );
        assert_eq!(
            shaded(Color::Rgb([0x44, 0x72, 0xC4]), Shade::Light),
            Color::Rgb([0x44, 0x72, 0xC4])
        );
        // The automatic color takes two grays.
        assert_eq!(shaded(Color::Auto, Shade::Light), Color::Rgb([240; 3]));
        assert_eq!(shaded(Color::Auto, Shade::Dark), Color::Rgb([160; 3]));
        let single = side(Color::Auto, None);
        assert_eq!(single.in_shade(Shade::Dark), single);
    }

    #[test]
    fn lights_the_top_and_left_of_an_outset_box_and_darkens_those_of_an_inset_one() {
        assert_eq!(Depth::Outset.top_and_left(), Shade::Light);
        assert_eq!(Depth::Inset.top_and_left(), Shade::Dark);
        assert_eq!(Depth::Outset.reversed(), Depth::Inset);
        assert_eq!(Depth::Inset.reversed(), Depth::Outset);
        assert_eq!(Shade::Light.other(), Shade::Dark);
        assert_eq!(Shade::Dark.other(), Shade::Light);
    }

    #[test]
    fn draws_a_three_d_side_as_a_line_between_two_touching_bands() {
        let eighths = |sizes: Vec<(Length, Length)>| -> Vec<(i64, i64)> {
            let eighth = Length::from_eighth_points(1).unwrap().units();
            sizes
                .into_iter()
                .map(|(offset, size)| (offset.units() / eighth, size.units() / eighth))
                .collect()
        };
        // The bands are 0.75 pt up to a line of 3 pt, and 1.5 pt from it.
        let narrow = relief(Relief::Emboss, 18, Color::Auto);
        assert_eq!(eighths(narrow.lines()), [(0, 6), (6, 18), (24, 6)]);
        assert_eq!(narrow.width, Length::from_eighth_points(30).unwrap());
        assert_eq!(
            eighths(relief(Relief::Engrave, 24, Color::Auto).lines()),
            [(0, 12), (12, 24), (36, 12)]
        );
        assert!(narrow.touches());
        assert_eq!(
            narrow.as_one_line(),
            Border::new(
                BorderParts::single(Length::from_eighth_points(18).unwrap()),
                Length::ZERO,
                Color::Auto
            )
        );
    }

    #[test]
    fn shades_the_bands_of_a_three_d_side_in_their_order_on_the_page() {
        let gray = |v: u8| Rgb { r: v, g: v, b: v };
        let colors = |relief_of: Relief, color: Color| relief(relief_of, 18, color).line_colors();
        // Black and the automatic color take shades of their own, and so does white.
        for black in [Color::Auto, Color::Rgb([0; 3])] {
            assert_eq!(
                colors(Relief::Emboss, black),
                [gray(192), gray(96), gray(0)]
            );
            assert_eq!(
                colors(Relief::Engrave, black),
                [gray(0), gray(96), gray(192)]
            );
        }
        assert_eq!(
            colors(Relief::Emboss, Color::Rgb([255; 3])),
            [gray(255), gray(160), gray(128)]
        );
        // A red of the lightness 119 lies below the half lightness 120 and takes a light band
        // 40 lighter; one of 59 lies below a quarter too and takes one 80 lighter.
        let red = |r, g| Rgb { r, g, b: g };
        assert_eq!(
            colors(Relief::Emboss, Color::Rgb([0xFD, 0, 0])),
            [red(255, 83), red(189, 0), red(168, 0)]
        );
        assert_eq!(
            colors(Relief::Emboss, Color::Rgb([0x7D, 0, 0])),
            [red(255, 40), red(147, 0), red(125, 0)]
        );
    }

    #[test]
    fn named_sides_overlay_side_by_side_and_a_hidden_side_hides_the_one_below() {
        let line = |eighths| {
            Border::new(
                border_parts(
                    LineStyle::Single,
                    Length::from_eighth_points(eighths).unwrap(),
                ),
                Length::from_points(1).unwrap(),
                Color::Auto,
            )
        };
        let style = NamedSides {
            top: Some(NamedSide::Line(line(12))),
            bottom: Some(NamedSide::Line(line(12))),
            left: Some(NamedSide::Line(line(12))),
            right: Some(NamedSide::Line(line(12))),
            between: None,
            bar: None,
        };
        let own = NamedSides {
            right: Some(NamedSide::Line(line(24))),
            bottom: Some(NamedSide::Hidden),
            ..NamedSides::default()
        };
        let mut sides = style;
        sides.apply(&own);
        assert_eq!(
            sides.borders(),
            Borders {
                top: Some(line(12)),
                bottom: None,
                left: Some(line(12)),
                right: Some(line(24)),
                between: None,
                bar: false,
            }
        );
        // A level that names no side leaves every side as it was.
        sides.apply(&NamedSides::default());
        assert_eq!(sides.borders().right, Some(line(24)));
    }

    #[test]
    fn counts_a_thick_and_thin_side_as_drawing_the_lines_of_its_thin_and_thick_turn() {
        let side = |style: LineStyle, eighths: i64| {
            let line = Length::from_eighth_points(eighths).unwrap();
            Border::new(border_parts(style, line), Length::ZERO, Color::Auto)
        };
        let thin_thick = side(LineStyle::ThinThick(Gap::Small), 24);
        assert!(thin_thick.draws_like(&side(LineStyle::ThickThin(Gap::Small), 24)));
        assert!(thin_thick.draws_like(&thin_thick));
        // Another width, another gap or another style draws other lines.
        assert!(!thin_thick.draws_like(&side(LineStyle::ThickThin(Gap::Small), 18)));
        assert!(!thin_thick.draws_like(&side(LineStyle::ThickThin(Gap::Medium), 24)));
        assert!(!side(LineStyle::Double, 24).draws_like(&side(LineStyle::Triple, 24)));
        assert!(
            !side(LineStyle::ThinThickThin(Gap::Small), 24)
                .draws_like(&side(LineStyle::ThinThick(Gap::Small), 24))
        );
    }

    #[test]
    fn visible_side_detects_drawn_sides_and_bar_but_ignores_none_borders() {
        let single = Border::new(
            border_parts(LineStyle::Single, Length::from_eighth_points(4).unwrap()),
            Length::ZERO,
            Color::Auto,
        );
        let none = Border::none(Length::from_points(2).unwrap());
        assert!(!Borders::default().has_visible_side());
        assert!(
            !(Borders {
                top: Some(none),
                bottom: Some(none),
                ..Borders::default()
            })
            .has_visible_side()
        );
        for borders in [
            Borders {
                top: Some(single),
                ..Borders::default()
            },
            Borders {
                bottom: Some(single),
                ..Borders::default()
            },
            Borders {
                left: Some(single),
                ..Borders::default()
            },
            Borders {
                right: Some(single),
                ..Borders::default()
            },
            Borders {
                between: Some(single),
                ..Borders::default()
            },
            Borders {
                bar: true,
                ..Borders::default()
            },
        ] {
            assert!(borders.has_visible_side(), "{borders:?}");
        }
    }

    #[test]
    fn non_zero_side_detects_visible_nil_and_spacer_none_sides() {
        let single = Border::new(
            border_parts(LineStyle::Single, Length::from_eighth_points(4).unwrap()),
            Length::ZERO,
            Color::Auto,
        );
        let spacer = Border::none(Length::from_points(6).unwrap());
        assert!(!NamedSides::default().has_non_zero_side());
        let hidden = NamedSides {
            top: Some(NamedSide::Hidden),
            bottom: Some(NamedSide::Hidden),
            left: Some(NamedSide::Hidden),
            right: Some(NamedSide::Hidden),
            between: Some(NamedSide::Hidden),
            bar: Some(NamedBar::Hidden),
        };
        assert!(!hidden.has_non_zero_side());
        for sides in [
            NamedSides {
                top: Some(NamedSide::Line(single)),
                ..NamedSides::default()
            },
            NamedSides {
                bottom: Some(NamedSide::Line(spacer)),
                ..NamedSides::default()
            },
            NamedSides {
                top: Some(NamedSide::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                bottom: Some(NamedSide::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                left: Some(NamedSide::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                right: Some(NamedSide::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                between: Some(NamedSide::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                bar: Some(NamedBar::Nil),
                ..NamedSides::default()
            },
            NamedSides {
                bar: Some(NamedBar::Line),
                ..NamedSides::default()
            },
        ] {
            assert!(sides.has_non_zero_side(), "{sides:?}");
            // Overlaying Hidden on the same side clears the descriptor back to zero.
            let mut cleared = sides;
            cleared.apply(&hidden);
            assert!(!cleared.has_non_zero_side(), "after clear: {cleared:?}");
        }
    }
}
