//! The height of a line and where its baseline goes.

use f_office_units::scale::LINE;
use f_office_units::{Length, div_round, div_round_i128, saturated};

use super::face_of;
use crate::grid::{Device, LowBaseline, Rounding};
use crate::layout::decisions::{self, GridTies};
use crate::layout::{BaselineForm, Layout, Within};
use crate::lines::{Line, LineEnd, Piece, Placed};
use crate::params;
use crate::props::{LineSpacing, ParaProps};
use crate::text::{Face, FaceIndex, LineSizing, MathRoom};

/// The size of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct LineBox {
    /// How far its text goes above the baseline.
    pub(in crate::layout) ascent: Length,
    /// How far its text goes below the baseline.
    pub(in crate::layout) descent: Length,
    /// The height that the next line starts below its top.
    pub(in crate::layout) height: Length,
    /// The height of its text line, without what hangs below it: with multiple spacing, its
    /// single line scaled by the spacing (see [`multiple_baseline`]).
    pub(in crate::layout) text_height: Length,
    /// The offset of the baseline from its top.
    pub(in crate::layout) baseline: Length,
    /// How the page puts the baseline whole dots of the device below the rounded top of the
    /// line's box, in place of `baseline`, on a line whose tallest item is a lowered picture
    /// (`LoweredPictureAscent::WholeDots`, [`Layout::lowered_picture_dots`]), or on a line
    /// beside a taller inline object that the rules of a single line's box do not place
    /// ([`Layout::tall_object_dots`]); `baseline` stays the exact offset on which the line's
    /// objects stand. `None` for another line.
    pub(in crate::layout) dots_baseline: Option<WholeDots>,
    /// How far below its top the text reaches, which must fit above the end of the body.
    pub(in crate::layout) text_bottom: Length,
    /// The ascent and the descent of the box whose rules of single spacing place its baseline,
    /// which then depend on the paragraph's own space before on the first line (see
    /// [`rested_boxed_baseline`]): its text's, or on a line whose height a taller inline object
    /// sets, the object's height and the text's descent ([`Layout::tall_object_box`]).
    /// `None` where other rules place it.
    pub(in crate::layout) single: Option<(Length, Length)>,
    /// Whether the page places its baseline up from its bottom, and for which kind of line.
    pub(in crate::layout) from_bottom: FromBottom,
    /// Whether multiple spacing places its baseline (see [`multiple_baseline`]). Below the
    /// paragraph's own space before, the page rounds that space on its own, or holds it in the
    /// line's box where the descent goes above the extra spacing (see [`placed_baseline`]).
    pub(in crate::layout) multiple: bool,
    /// The paragraph's space after that its box holds below the extra spacing, on the last
    /// line of a paragraph of automatic spacing at or above single spacing outside table cells
    /// whose space after follows it, which the next paragraph does not remove, under
    /// `MultipleBaseline::DescentAboveExtra`, on such a line below single spacing under
    /// `LowSpaceAfter::Held`, and on such a line whose at-least minimum sets its height under
    /// `AtLeastSpaceAfter::Held`; otherwise 0 (see [`placed_baseline`]). The room of a bottom
    /// border that the box holds counts as space after.
    pub(in crate::layout) after: Length,
    /// The frame's bottom, down to which its box reaches on the last line of the last paragraph
    /// of a frame whose last paragraph's box reaches there, which places the baseline of such a
    /// line below single spacing with a bottom border's room under
    /// `BorderRoomBaseline::WithinOneDot` ([`low_room_baseline`]); otherwise `None`.
    pub(in crate::layout) reach: Option<Length>,
    /// The room of the paragraph's top border that its box holds above it, as part of the
    /// space before, on the paragraph's first line where the box holds that room; otherwise 0.
    pub(in crate::layout) top_room: Length,
    /// The height rest: the part of a half-EMU, in 1/[`REST_PARTS`] of one, by which the
    /// line's exact height in whole 1/4096 pt lies past `height`, under
    /// `LineHeightUnit::Whole4096ths`; otherwise 0. The cursor carries it down the page.
    pub(in crate::layout) rest: i64,
    /// The twips rest of `height` ([`twips_rest`]) when it is a length of whole twips without a
    /// height rest, such as the height of an exact line; 0 for a line whose height is whole
    /// 1/4096 pt under `LineHeightUnit::Whole4096ths`, which adds no error of its own; otherwise
    /// `None`.
    pub(in crate::layout) twips: Option<i64>,
    /// The face of a centered line of multiple spacing whose middle the page rounds, which then
    /// places its baseline (`CenteredMultiple::MiddleRounded`); otherwise `None`.
    pub(in crate::layout) centered: Option<super::centered::CenteredFace>,
    /// Where the line lies in the steps of a line grid with its ascent and descent rounded
    /// apart (`GridSingleLine::PartsRounded`, `GridMultipleLine::PartsRounded`): how the page
    /// rounds the top of its steps and their height, and its steps part ([`GridPlace`],
    /// [`steps_top`]). Its baseline lies whole dots below that top. `None` for another line.
    pub(in crate::layout) grid_place: Option<GridPlace>,
    /// Its fit room: how much taller its box is when the faces that its fit measures its glyphs
    /// with ([`crate::text::Glyph::fit_face`]) size it beside its own faces, which its
    /// paragraph adds below its last line without moving a line (`Layout::add_fit_room`).
    pub(in crate::layout) fit_room: Length,
}

/// Where a line lies in the steps of a line grid with its ascent and descent rounded apart
/// ([`LineBox::grid_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct GridPlace {
    /// How the page rounds the top of its steps and their height.
    pub(in crate::layout) ties: GridTies,
    /// The parts of a dot of a line in its steps ([`steps_parts`]), which place it from the top
    /// and from the bottom of its steps: those of a single line, and those of a line of multiple
    /// spacing with its text in place of its single line. `None` for another line.
    pub(in crate::layout) parts: Option<StepsParts>,
}

/// The parts of a dot, in 1/[`STEPS_PARTS`] of a half-EMU, by which a single line on a line
/// grid lies in its steps ([`steps_parts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct StepsParts {
    /// Its steps part: the part by which the exact place of the line's baseline in its steps
    /// lies past its whole dots below their top, which the paragraph's own space before above
    /// the steps rounds with ([`spaced_dots`]).
    pub(in crate::layout) top: i64,
    /// Its bottom part: the part by which the line's baseline placed from the bottom of its
    /// steps, their exact height less its whole dots below the baseline, lies past its whole
    /// dots below their top. The line lies no lower than that place ([`steps_top`]).
    pub(in crate::layout) bottom: i64,
}

/// The parts of a half-EMU in which a steps part counts ([`StepsParts`]): halves of
/// [`REST_PARTS`], so that half of a length of whole parts of a point is whole.
pub(in crate::layout) const STEPS_PARTS: i64 = 2 * REST_PARTS;

/// The parts of a half-EMU in which a height of whole `params::HEIGHT_PARTS_PER_POINT` parts
/// of a point is exact: those parts over their greatest common divisor with the half-EMUs of a
/// point, 4,096 / 8 = 512. The parts of a point are a power of two, so that divisor is the
/// twos that both numbers hold ([`SHARED_TWOS`]). One part of a point is [`REST_PER_PART`] of
/// them.
pub(in crate::layout) const REST_PARTS: i64 = params::HEIGHT_PARTS_PER_POINT >> SHARED_TWOS;

/// The parts of a half-EMU ([`REST_PARTS`]) in one part of a point: 25,400 / 8 = 3,175.
pub(in crate::layout) const REST_PER_PART: i64 = Length::UNITS_PER_POINT >> SHARED_TWOS;

/// The factors 2 that the half-EMUs of a point and `params::HEIGHT_PARTS_PER_POINT` share: 3.
const SHARED_TWOS: u32 = {
    let points = Length::UNITS_PER_POINT.trailing_zeros();
    let parts = params::HEIGHT_PARTS_PER_POINT.trailing_zeros();
    if points < parts { points } else { parts }
};

const _: () = assert!(params::HEIGHT_PARTS_PER_POINT.count_ones() == 1);

/// The sizing pieces and face buckets collected from a line ([`Layout::collect_line_faces`]).
struct LineFaces<'a> {
    sizing: Vec<&'a Placed>,
    faces: Vec<FaceIndex>,
    text: Vec<FaceIndex>,
    note_faces: Vec<FaceIndex>,
}

/// The metrics of a line's text that size its box ([`Layout::line_metrics`]).
struct LineMetrics {
    /// The tallest ascent, a list label's included.
    ascent: Length,
    /// The deepest descent of the text.
    descent: Length,
    /// How far a list label's or pre-mode-15 note reference's ascent rises above the text's.
    rise: Length,
    /// How far a pre-mode-15 note reference's descent reaches below the non-note text's descent;
    /// added unscaled to multiple line spacing (`n != LINE`) without disturbing `descent` or
    /// `whole_single`.
    note_drop: Length,
    /// The room below the text that parts of fractions need.
    drop: Length,
    /// The single line of the faces that give the ascent and the descent in whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point ([`crate::text::Face::whole_line`]), a list
    /// label's rise included, when each such face has it and no fraction or operator adds to
    /// the line; otherwise `None`.
    whole_single: Option<i64>,
    /// The part of `whole_single` by which a list label's ascent rises above the text's, in
    /// the same parts; 0 where the line has no `whole_single`.
    whole_rise: i64,
    /// The shift room: how much taller the single line of the line's text is with the shifts
    /// of its runs' `w:position` than without them, list labels and parts of fractions left
    /// out ([`Layout::room_once`]).
    shift_room: Length,
    /// The face room: how much taller the box of the largest ascent and the largest descent of
    /// the line's text is than the largest single line of one of its faces, without the shifts
    /// of raised and lowered runs, as a length and, where the line has `whole_single`, in whole
    /// parts of `params::HEIGHT_PARTS_PER_POINT` of a point ([`Layout::face_room_once`]).
    face_room: (Length, Option<i64>),
    /// The largest font size that the line height of the faces that give the ascent uses.
    size: Length,
}

/// The height of a line of the spacing `n` in 240ths whose single line is `single` whole parts
/// of `params::HEIGHT_PARTS_PER_POINT` of a point, of which the part `once` comes once,
/// unscaled: the product of the rest of the single line rounded to a whole part, a half up,
/// with `once`, as the nearest half-EMU, a half up, and its height rest in 1/[`REST_PARTS`] of
/// a half-EMU. The products count in `i128`: a multiple within `params::MAX_LINE_MULTIPLE` of
/// the single line of a face at a size that the reader takes gives a length.
fn whole_height(single: i64, once: i64, n: i64) -> (Length, i64) {
    let exact = (div_round_i128(i128::from(single - once) * i128::from(n), i128::from(LINE))
        + i128::from(once))
        * i128::from(REST_PER_PART);
    let height = div_round_i128(exact, i128::from(REST_PARTS));
    // The rest lies within half of REST_PARTS of zero.
    let rest = i64::try_from(exact - height * i128::from(REST_PARTS)).unwrap_or(0);
    (Length::from_units(saturated(height)), rest)
}

/// The twips rest of a length of whole twips that the cursor adds down the page: the part of
/// a half-EMU, in 1/[`REST_PARTS`] of one, by which the length in the target's unit
/// (`TwipLengthUnit`) lies past it. Under `Nearest4096ths` that is its nearest whole part of
/// `params::HEIGHT_PARTS_PER_POINT`, a half up, and under `HalfEmus` the length itself, so
/// 0. A length of n twips never lies on half a part, so a length taken back has the opposite
/// rest. `None` for a length that is not whole twips.
pub(in crate::layout) fn twips_rest(device: &Device, length: Length) -> Option<i64> {
    if length.units() % Length::UNITS_PER_TWIP != 0 {
        return None;
    }
    let twips = length.units() / Length::UNITS_PER_TWIP;
    Some(device.twip_parts(twips).map_or(0, |parts| {
        parts * REST_PER_PART - length.units() * REST_PARTS
    }))
}

/// The twips rest of a line of the spacing `rule` whose height `height` the pitch of a line
/// grid `grid` sets, as the device enters such a line ([`Device::grid_line_parts`]): a height
/// of whole steps, or of automatic spacing that is the pitch times the spacing. `None` for a
/// line of exact spacing, without a grid, on a pitch that is not whole twips, or of another
/// height.
fn grid_twips(device: &Device, grid: (Option<Length>, LineSpacing), height: Length) -> Option<i64> {
    let (Some(pitch), rule) = grid else {
        return None;
    };
    if matches!(rule, LineSpacing::Exact(_))
        || pitch <= Length::ZERO
        || pitch.units() % Length::UNITS_PER_TWIP != 0
    {
        return None;
    }
    let lines = if height.units() % pitch.units() == 0 {
        height.units() / pitch.units() * LINE
    } else if let LineSpacing::Auto(lines) = rule
        && height == times_lines(pitch, lines)
    {
        lines
    } else {
        return None;
    };
    let parts = device.grid_line_parts(pitch.units() / Length::UNITS_PER_TWIP, lines)?;
    (lines > 0).then(|| parts * REST_PER_PART - height.units() * REST_PARTS)
}

/// The twips rest of a line of the height `height` and the height rest `rest`: that of its
/// height when it is a length of whole twips without a height rest, such as the height of a
/// line of exact spacing or of at-least spacing whose minimum sets it; otherwise `None`.
fn height_twips(device: &Device, height: Length, rest: i64) -> Option<i64> {
    if rest == 0 {
        twips_rest(device, height)
    } else {
        None
    }
}

/// The rest of the bottom of a line `size` past its top's half-EMUs and its height, from a
/// top whose twips rest is `twips`: the line's own height rest, and its twips rest where the
/// top has one. Below a line whose height is neither whole twips nor whole 1/4096 pt, the
/// bottom has no twips rest, so it takes back the top's.
fn bottom_rest(size: &LineBox, twips: Option<i64>) -> i64 {
    // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
    size.rest
        + match (twips, size.twips) {
            (Some(_), Some(own)) => own,
            (Some(above), None) => -above,
            (None, _) => 0,
        }
}

/// The spacing in 240ths whose height a line of the spacing `rule` takes in whole parts of
/// [`whole_height`], where its faces give it a single line in those parts: automatic spacing at
/// or above single spacing, and at-least spacing whose minimum is at most the line's single line
/// `single`, which takes single spacing.
fn whole_spacing(rule: LineSpacing, single: Length) -> Option<i64> {
    match rule {
        LineSpacing::Auto(n) if n >= LINE => Some(n),
        LineSpacing::AtLeast(h) if h <= single => Some(LINE),
        _ => None,
    }
}

/// A place down the page: the half-EMUs that hold it and its height rest, the part of a
/// half-EMU in 1/[`REST_PARTS`] of one by which the exact sum of line heights in whole
/// 1/4096 pt lies past them ([`LineBox::rest`]). A place whose half-EMUs lie exactly half a dot
/// past a whole dot is a tie only when its rest is 0; otherwise the rest's sign gives its dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExactPlace {
    at: Length,
    rest: i64,
}

impl ExactPlace {
    /// The place `rest` parts of a half-EMU past `at`, carried into whole half-EMUs so that its
    /// own rest is below half a half-EMU, as the cursor carries it.
    fn carried(at: Length, rest: i64) -> Self {
        let carry = div_round(rest, REST_PARTS);
        Self {
            at: at + Length::from_units(carry),
            rest: rest - carry * REST_PARTS,
        }
    }

    /// The dot of a place that the cursor's sum decides: [`Self::rested_dot`], and without a
    /// rest the nearest dot, a half down the page.
    fn summed_dot(self, device: &Device) -> Length {
        self.rested_dot(device)
            .unwrap_or_else(|| device.snap(self.at))
    }

    /// The dot of a place with a height rest, which no half decides: the nearest dot, or at
    /// half a dot the one on the rest's side. `None` without a rest, where the rules of ties
    /// decide.
    fn rested_dot(self, device: &Device) -> Option<Length> {
        if self.rest == 0 {
            return None;
        }
        Some(if device.half_dot_side(self.at).is_eq() {
            let below = device.count(self.at, Rounding::Down);
            device.dots(if self.rest > 0 { below + 1 } else { below })
        } else {
            device.snap(self.at)
        })
    }
}

impl std::ops::Add<Length> for ExactPlace {
    type Output = Self;
    fn add(self, length: Length) -> Self {
        Self {
            at: self.at + length,
            rest: self.rest,
        }
    }
}

impl std::ops::Sub<Length> for ExactPlace {
    type Output = Self;
    fn sub(self, length: Length) -> Self {
        Self {
            at: self.at - length,
            rest: self.rest,
        }
    }
}

impl LineBox {
    /// The height of the steps in which the line goes down beside a tight or through wrap that
    /// leaves it no room, under `BlockedLines::LineSteps`: its single line, without the part
    /// that multiple spacing adds, and its height otherwise.
    pub(in crate::layout) fn step(&self) -> Length {
        if self.multiple {
            self.ascent + self.descent
        } else {
            self.height
        }
    }

    /// Whether multiple spacing below single spacing places its baseline: its text line, scaled
    /// by the spacing, is lower than its single line.
    pub(in crate::layout) fn low_multiple(&self) -> bool {
        self.multiple && self.text_height < self.ascent + self.descent
    }

    /// How much taller than its single line a line is whose at-least minimum sets its height.
    /// That part lies above the text, and above the paragraph's top border, which stands on the
    /// text's single line. It is 0 for every other line.
    pub(in crate::layout) fn least_extra(&self) -> Length {
        if matches!(self.from_bottom, FromBottom::AtLeast) {
            self.height - (self.ascent + self.descent)
        } else {
            Length::ZERO
        }
    }

    /// How much taller than its single line a line is whose multiple spacing places its
    /// baseline: the part that a spacing above single spacing adds to it. It is 0 for every
    /// other line and below single spacing.
    pub(in crate::layout) fn multiple_extra(&self) -> Length {
        if self.multiple {
            (self.height - (self.ascent + self.descent)).max(Length::ZERO)
        } else {
            Length::ZERO
        }
    }
}

/// How the page puts a line's baseline whole dots of the device below the rounded top of the
/// line's box, which holds the line's space before ([`LineBox::dots_baseline`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum WholeDots {
    /// This offset below the rounded space before: a line whose tallest item is a lowered
    /// picture (`LoweredPictureAscent::WholeDots`).
    Offset(Length),
    /// The larger of the ascent part of the space before and this ascent of whole dots, the
    /// height of a taller inline object, and the descent part of the box that holds the space
    /// before, the line and the space after that it holds ([`LineBox::after`]), as the box of a
    /// line of text does under the target's `MultipleBaseline` (`TallObjectAscent::HeldSpaces`).
    Held(Length),
}

/// Whether the page places the baseline of a line up from the line's bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum FromBottom {
    /// It does not: the rules of the line's spacing place its baseline.
    No,
    /// A line of exact height: the page rounds its exact bottom (see [`exact_baseline`]).
    Exact,
    /// A line of exact height that ends its paragraph outside table cells, with the space
    /// after following it, under `ExactSpacedBottom::PartsRounded`: the page rounds its exact
    /// top and its exact height each on their own, and its bottom lies at their sum (see
    /// [`spaced_exact_baseline`]).
    ExactSpaced,
    /// A line whose at-least minimum, above its single line, sets its height: its box holds
    /// the paragraph's own space before on the first line, as a single line's box does (see
    /// [`placed_baseline`]).
    AtLeast,
}

impl FromBottom {
    /// The kind of a line of the spacing `rule`, with an object `excess` taller than its single
    /// line of height `single`.
    fn of(rule: LineSpacing, excess: Length, single: Length) -> Self {
        match rule {
            LineSpacing::Exact(_) => Self::Exact,
            LineSpacing::AtLeast(h) if excess <= Length::ZERO && h > single => Self::AtLeast,
            _ => Self::No,
        }
    }

    /// Whether the line is of exact height.
    fn exact(self) -> bool {
        matches!(self, Self::Exact | Self::ExactSpaced)
    }
}

/// `length` times the multiple `lines` of single spacing, in 240ths, to the nearest half-EMU,
/// a half up. The product counts in `i128`: a multiple within `params::MAX_LINE_MULTIPLE` of a
/// length that the reader takes, such as a line pitch, or of the single line of a face at a size
/// that the reader takes, gives a length. A product beyond the range of a length gives the nearer
/// end of that range.
fn times_lines(length: Length, lines: i64) -> Length {
    let product = i128::from(length.units()) * i128::from(lines);
    Length::from_units(saturated(div_round_i128(product, i128::from(LINE))))
}

impl Layout<'_> {
    /// The space after that the box of a line of a paragraph with the properties `props` holds,
    /// with the bottom border's room `border` that the box holds, on a line that the space
    /// after follows and that no object makes taller (`spaced`): the box of a line of exact
    /// spacing holds the border's room alone, and the box of a line of automatic spacing below
    /// single spacing at least that room, and the space after with it where
    /// [`Device::held_after`] gives it.
    fn box_after(&self, props: &ParaProps, border: Length, spaced: bool) -> Length {
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        if matches!(rule, LineSpacing::Exact(_)) {
            return border;
        }
        let held = self.device.held_after(
            props.space_after() + border,
            rule,
            spaced && self.grid_pitch.is_none(),
            self.column.cell.is_some(),
        );
        if matches!(rule, LineSpacing::Auto(n) if n < LINE) {
            held.max(border)
        } else {
            held
        }
    }

    /// The size of a line of a paragraph with the properties `props`, with the room that its
    /// emphasis marks need ([`Layout::with_emphasis_room`]). `mark` is the face of the
    /// paragraph mark and whether the line is the paragraph's last one, which holds it, and
    /// which the paragraph's space after follows unless the next paragraph removes it
    /// ([`Layout::kept_after`]).
    pub(in crate::layout) fn line_box_of(
        &self,
        line: &Line,
        mark: (Option<FaceIndex>, bool),
        props: &ParaProps,
    ) -> LineBox {
        let size = self.text_line_box(line, mark, props);
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        let held = mark.0.filter(|_| mark.1);
        // quirk: EmphasisMarks::ByLanguage (src/quirks.rs)
        self.with_emphasis_room(size, line, rule, held)
    }

    /// The size that [`Self::line_box_of`] gives the line without emphasis marks.
    fn text_line_box(
        &self,
        line: &Line,
        mark: (Option<FaceIndex>, bool),
        props: &ParaProps,
    ) -> LineBox {
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        // A last line takes the rules of a line with space after only where that space follows
        // it; where the next paragraph removes it, the line takes the rules of a line without.
        // The box of a paragraph's last line can hold the room of its bottom border as space
        // after, which then follows the line.
        let border = self.held_space_after(mark.1);
        let spaced = mark.1 && self.kept_after(props, true) + border > Length::ZERO;
        let depth = object_depth(line, rule);
        let LineMetrics {
            ascent,
            descent,
            rise,
            note_drop,
            drop,
            whole_single,
            whole_rise,
            shift_room,
            face_room,
            size,
        } = self.line_metrics(line, mark, depth);
        let fit_room = decisions::fit_room(&self.context.quirks, || {
            self.fit_room(line, (ascent, descent), rule)
        });
        let (ascent, descent, whole_single) =
            self.turned_room((ascent, descent, whole_single), size);
        // On an aligned line (`w:textAlignment`), `top` may push above-win-top room past the
        // unaligned top, and vertical shifts may pull the deepest non-label bottom upward.
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        let (ascent, descent, whole_single) =
            self.apply_centered_metrics(line, props, (ascent, descent, whole_single));
        let (ascent, rise, whole_single, lifted) =
            self.object_rise(line, rule, (ascent, descent), (rise, whole_single));
        let text = ascent + descent;
        let (face_room, whole_face_room) = self.face_room_once(rule, face_room);
        let note_drop = matches!(rule, LineSpacing::Auto(n) if n != LINE)
            .then_some(note_drop)
            .unwrap_or(Length::ZERO);
        let rise = rise + note_drop + self.room_once(rule, shift_room) + face_room;
        let excess = self.object_excess(line, rule, ascent, descent);
        let box_parts = (ascent, descent, rise);
        let (mut height, mut baseline) = line_box(&self.device, box_parts, rule, (excess, spaced));
        // A line of SmartArt text with automatic spacing below or above single spacing places its
        // baseline by SmartArt's rule rather than Word's body-paragraph rule.
        let (smartart_base, smartart_tall) =
            self.smartart_baseline(rule, (ascent, descent, height, excess), baseline);
        baseline = smartart_base;
        // A line of automatic spacing at or above single spacing whose faces are of 2,048 units
        // per em takes its height in whole 1/4096 pt, and the rest past its half-EMUs goes
        // down the page with it ([`Layout::whole_box`]).
        let whole = self.whole_box(
            (rule, text, excess),
            (whole_single, whole_face_room, whole_rise),
            height,
        );
        let whole_parts = whole.is_some();
        let rest = whole.map_or(0, |(_, rest)| rest);
        height = whole.map_or(height, |(whole, _)| whole);
        let mut text_height = height;
        height += below_text(rule, excess, drop);
        self.adjust_at_least_drop(
            line,
            rule,
            (ascent, descent, rise, excess, drop, spaced),
            (&mut height, &mut text_height, &mut baseline),
        );
        (height, baseline) = self.adjust_object_box(
            line,
            (rule, mark.1),
            (ascent, descent, excess, depth, lifted),
            (height, baseline),
        );
        if let Some(short) = self.at_least_short_object_line_box(
            line,
            props,
            (rule, border, spaced, mark.1, smartart_tall),
            (ascent, descent, depth),
        ) {
            return short;
        }
        let (height, baseline, grid_place) = self.on_grid(
            line,
            rule,
            (ascent, descent),
            (excess, spaced, depth),
            (height, baseline, rest),
        );
        let (single, multiple, text_bottom, after_ok, dots_baseline) = self.line_box_tail(
            line,
            rule,
            (ascent, descent, excess, drop, spaced),
            (height, baseline, depth, mark.1, smartart_tall),
        );
        LineBox {
            ascent,
            descent,
            height,
            text_height,
            baseline,
            dots_baseline,
            text_bottom,
            single,
            from_bottom: self.bottom_kind(rule, (excess, text + drop), spaced),
            multiple,
            after: self.box_after(props, border, after_ok),
            reach: self.held_reach(mark.1),
            // quirk: BorderSpace::Held (src/quirks.rs)
            top_room: self.held_borders.top,
            rest,
            // A line whose height is whole 1/4096 pt, which nothing below its text grows, adds
            // that height without an error of its own, so the twips rest of the lengths above
            // it goes on below it.
            twips: self.line_twips(rule, (height, text_height, rest), whole_parts),
            // quirk: CenteredMultiple::MiddleRounded (src/quirks.rs)
            centered: self.centered_face(line, props, excess),
            // quirk: GridSingleLine::PartsRounded (src/quirks.rs)
            grid_place,
            fit_room,
        }
    }

    /// The fit room of `line` of the spacing `rule`, whose own faces give it `ascent` and
    /// `descent` ([`LineBox::fit_room`]): how much taller the line's box of that spacing is
    /// with the tallest ascent and the deepest descent of the fit faces of its glyphs that size
    /// it ([`crate::text::Glyph::fit_face`]), at the sizes of those faces, than without them.
    /// Spaces and tabs do not count, as they do not size a line that holds anything else.
    fn fit_room(
        &self,
        line: &Line,
        (ascent, descent): (Length, Length),
        rule: LineSpacing,
    ) -> Length {
        let faces = self.shaper.faces();
        let fit = line
            .placed
            .iter()
            .filter(|placed| !is_blank(placed))
            .filter_map(|placed| match placed.piece {
                Piece::Glyph(glyph) => glyph.fit_face,
                _ => None,
            })
            .filter_map(|face| faces.get(face))
            .map(|face| (face.raised_ascent(), face.raised_descent()))
            .reduce(|(a, d), (up, down)| (a.max(up), d.max(down)));
        let Some((fit_ascent, fit_descent)) = fit else {
            return Length::ZERO;
        };
        let measured = (
            ascent.max(fit_ascent),
            descent.max(fit_descent),
            Length::ZERO,
        );
        let (fit_height, _) = line_box(&self.device, measured, rule, (Length::ZERO, false));
        let own = (ascent, descent, Length::ZERO);
        let (own_height, _) = line_box(&self.device, own, rule, (Length::ZERO, false));
        (fit_height - own_height).max(Length::ZERO)
    }

    /// The height and baseline of a line of the spacing `rule`, with its text's `ascent` and
    /// `descent`, an object `excess` taller than its single line and whether its space after
    /// follows it (`spaced`), on the section's line grid, from its `height`, `baseline` and
    /// height rest `rest` without the grid; and where it lies in its steps when its target
    /// rounds its parts apart ([`GridPlace`]). Without a grid or with another spacing, the line
    /// keeps them.
    ///
    /// On a document grid, a line of automatic spacing fills whole steps of the pitch, with its
    /// text in the middle of them. A multiple m of single spacing fills m times the pitch, or the
    /// steps that its single line needs where those are more, and its single line lies in the
    /// middle of that height; where the target places it as a single line in its steps
    /// (`GridMultipleLine::PartsRounded`) and the paragraph's space after does not follow it, its
    /// baseline lies below its top's dot as a single line's does.
    fn on_grid(
        &self,
        line: &Line,
        rule: LineSpacing,
        (ascent, descent): (Length, Length),
        (excess, spaced, depth): (Length, bool, Length),
        (height, baseline, rest): (Length, Length, i64),
    ) -> (Length, Length, Option<GridPlace>) {
        let Some(pitch) = self.grid_pitch else {
            return (height, baseline, None);
        };
        if let Some((obj_ascent, obj_descent)) =
            self.grid_object_alone_box(line, rule, descent, depth)
        {
            return on_grid_object_alone(
                rule,
                pitch,
                (obj_ascent, obj_descent),
                (height, baseline),
            );
        }
        match rule {
            LineSpacing::Auto(n) => self.on_grid_auto(
                n,
                pitch,
                (ascent, descent),
                (excess, spaced),
                (height, baseline, rest),
            ),
            LineSpacing::AtLeast(min) => self.on_grid_at_least(
                min,
                pitch,
                (ascent, descent),
                (excess, spaced),
                (height, baseline, rest),
            ),
            LineSpacing::Exact(_) => (height, baseline, None),
        }
    }

    /// For a line holding only real inline objects (plus optional ASCII spaces/tabs) on a
    /// document line grid, returns `(obj_ascent, obj_descent)` from the objects' own room height
    /// (and any lowering or underlined-object font descent), ignoring the paragraph mark's font
    /// height. Returns `None` for any line with text, struts, rules, or no real inline object.
    fn grid_object_alone_box(
        &self,
        line: &Line,
        rule: LineSpacing,
        descent: Length,
        depth: Length,
    ) -> Option<(Length, Length)> {
        if self.smartart_text() || !Self::holds_only_objects_and_space(line) {
            return None;
        }
        let above = self.tallest_real_object_room(line, rule)?.max(Length::ZERO);
        let below = if self.object_alone_no_descent(line, rule) {
            depth
        } else {
            depth.max(descent)
        };
        (above + below > Length::ZERO).then_some((above, below))
    }

    /// Places a line of automatic spacing `n` on a document line grid of `pitch`, from its
    /// `height`, `baseline` and height rest `rest` without the grid.
    fn on_grid_auto(
        &self,
        n: i64,
        pitch: Length,
        (ascent, descent): (Length, Length),
        (excess, spaced): (Length, bool),
        (height, baseline, rest): (Length, Length, i64),
    ) -> (Length, Length, Option<GridPlace>) {
        // The count of whole pitches that a length fills, rounded up.
        let steps = |length: Length| (length.units() + pitch.units() - 1) / pitch.units();
        let rounded = (n == LINE && excess <= Length::ZERO)
            .then(|| {
                decisions::grid_single_parts(
                    &self.context.quirks,
                    &self.device,
                    (ascent, descent),
                    pitch,
                )
            })
            .flatten();
        if let Some(((above, below), ties)) = rounded {
            // A single line whose target rounds its ascent and descent apart fills the steps
            // that hold its height. Its baseline lies the rounded ascent plus half of what the
            // steps' height, rounded to the device as `ties` says, adds to the rounded parts
            // with the line's extra leading, a half away from zero, below its top: a line whose
            // rounded parts pass that height goes up.
            let parts = height - ascent - descent + above + below;
            let grown = pitch * steps(height).max(1);
            let whole = self.device.count(grown, ties.pitch());
            let added = self.device.dots(whole) - parts;
            let baseline = above + self.device.snap_half_away(added.div_toward_zero(2));
            let parts = steps_parts(
                &self.device,
                (pitch, LineSpacing::Auto(LINE), grown, whole),
                (height, rest),
                (above, parts, baseline),
                ties,
            );
            (grown, baseline, Some(GridPlace { ties, parts }))
        } else if n == LINE || excess > Length::ZERO {
            let grown = pitch * steps(height).max(1);
            (grown, baseline + (grown - height).div_toward_zero(2), None)
        } else {
            let text = ascent + descent;
            let multiplied = times_lines(pitch, n);
            let grown = multiplied.max(pitch * steps(text).max(1));
            if let Some(((above, below), ties)) = decisions::grid_multiple_parts(
                &self.context.quirks,
                &self.device,
                (ascent, descent),
                (pitch, spaced),
            ) {
                // As a single line whose target rounds its parts apart, on a line that the
                // space after does not follow: the rounded ascent plus half of what the steps'
                // rounded height adds to the rounded parts, a half away from zero, below the
                // top's dot; with the steps part of a single line whose single height is the
                // line's text.
                let whole = self.device.count(grown, ties.pitch());
                let added = self.device.dots(whole) - (above + below);
                let baseline = above + self.device.snap_half_away(added.div_toward_zero(2));
                let parts = steps_parts(
                    &self.device,
                    (pitch, LineSpacing::Auto(n), grown, whole),
                    (text, 0),
                    (above, above + below, baseline),
                    ties,
                );
                return (grown, baseline, Some(GridPlace { ties, parts }));
            }
            let baseline = text_baseline(&self.device, (ascent, descent), n, spaced)
                + (grown - text).div_toward_zero(2);
            (grown, baseline, None)
        }
    }

    /// Places a line of at-least spacing `min` on a document line grid of `pitch`: Word pads the
    /// line's natural single height to whole grid steps `grown` (centering the single line inside
    /// `grown`), then enforces `min`, putting any extra `min - grown` above the grid-padded line.
    /// The line's natural single height is its `height`, with its `baseline` and height rest
    /// `rest`, or, where its minimum sets that height, its text's ascent and descent.
    fn on_grid_at_least(
        &self,
        min: Length,
        pitch: Length,
        (ascent, descent): (Length, Length),
        (excess, spaced): (Length, bool),
        (height, baseline, rest): (Length, Length, i64),
    ) -> (Length, Length, Option<GridPlace>) {
        let text = ascent + descent;
        let natural = if excess <= Length::ZERO && min > text && height == min {
            (
                text,
                text_baseline(&self.device, (ascent, descent), LINE, spaced),
                0,
            )
        } else {
            (height, baseline, rest)
        };
        let (grown, grid_base, grid_place) =
            self.on_grid_auto(LINE, pitch, (ascent, descent), (excess, spaced), natural);
        if min <= grown {
            return (grown, grid_base, grid_place);
        }
        if let Some(GridPlace { ties, .. }) = grid_place {
            let grown_dots = self.device.dots(self.device.count(grown, ties.pitch()));
            let grid_descent = grown_dots - grid_base;
            (min, self.device.snap(min) - grid_descent, None)
        } else {
            let grid_descent = grown - grid_base;
            (min, min - grid_descent, None)
        }
    }

    /// The kind of a line of the spacing `rule` that the page places up from its bottom
    /// ([`FromBottom::of`]), with an object `excess` taller than its single line `text`: a line
    /// of exact height that ends its paragraph outside table cells with the space after
    /// following it (`spaced`) is [`FromBottom::ExactSpaced`] under
    /// `ExactSpacedBottom::PartsRounded`.
    fn bottom_kind(
        &self,
        rule: LineSpacing,
        (excess, text): (Length, Length),
        spaced: bool,
    ) -> FromBottom {
        match FromBottom::of(rule, excess, text) {
            FromBottom::AtLeast if self.grid_pitch.is_some() => FromBottom::No,
            FromBottom::Exact if spaced && self.column.cell.is_none() => self
                .device
                .spaced_exact_bottom(FromBottom::ExactSpaced)
                .unwrap_or(FromBottom::Exact),
            kind => kind,
        }
    }

    /// The height and the height rest of a line of the spacing `rule` in whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point, where the target holds heights in them and
    /// nothing but its text sizes it: a line of automatic spacing at or above single spacing,
    /// and one of at-least spacing whose minimum is at most its single line `text`, which takes
    /// the box of single spacing, whose faces give the whole single line `single` with the face
    /// room `once` and a list label's rise `rise` that come once, unscaled ([`whole_height`]).
    /// A line with a rise keeps the box of half-EMUs that its ascent and descent give, `height`,
    /// and its height rest carries the rest to the whole height, so that the box of a single
    /// line stays its ascent and descent. `None` for a line that keeps its half-EMUs.
    fn whole_box(
        &self,
        (rule, text, excess): (LineSpacing, Length, Length),
        (single, once, rise): (Option<i64>, Option<i64>, i64),
        height: Length,
    ) -> Option<(Length, i64)> {
        if excess > Length::ZERO || self.grid_pitch.is_some() {
            return None;
        }
        self.device.whole_line_height(|| {
            let n = whole_spacing(rule, text)?;
            let (whole, whole_rest) = whole_height(single?, once? + rise, n);
            if rise == 0 {
                return Some((whole, whole_rest));
            }
            let exact = i128::from(whole.units()) * i128::from(REST_PARTS) + i128::from(whole_rest);
            let kept = i128::from(height.units()) * i128::from(REST_PARTS);
            Some((height, i64::try_from(exact - kept).unwrap_or(whole_rest)))
        })
    }

    /// The ascent, the descent and the whole single line of a line whose font size is `size`,
    /// grown for a line of a turned frame's text where the target's `TurnedLineRoom` is
    /// `SizeShare`: by the share `params::TURNED_LINE_ROOM` of the size, half added to the
    /// ascent and half to the descent, and to the whole single line where the share is a whole
    /// number of its parts, which a size in half points always gives.
    fn turned_room(
        &self,
        (ascent, descent, whole_single): (Length, Length, Option<i64>),
        size: Length,
    ) -> (Length, Length, Option<i64>) {
        let turned = matches!(self.column.within, Within::TurnedFrame(..));
        let Some((part, whole)) = turned
            .then(|| decisions::turned_line_room(&self.context.quirks))
            .flatten()
        else {
            return (ascent, descent, whole_single);
        };
        let room = size * part;
        let half = room.div_round(whole * 2);
        let parts = room.units() * params::HEIGHT_PARTS_PER_POINT;
        let per_part = whole * Length::UNITS_PER_POINT;
        let whole_room = (parts % per_part == 0).then_some(parts / per_part);
        (
            ascent + half,
            descent + (room.div_round(whole) - half),
            whole_single
                .zip(whole_room)
                .map(|(single, room)| single + room),
        )
    }

    /// The room of the paragraph's bottom border that the box of its last line (`last`) holds
    /// as space after (`HeldBorders`), and 0 on its other lines.
    pub(super) fn held_space_after(&self, last: bool) -> Length {
        // quirk: BorderSpace::Held (src/quirks.rs)
        if last {
            self.held_borders.bottom
        } else {
            Length::ZERO
        }
    }

    /// The frame's bottom, down to which the box of the paragraph's last line (`last`) reaches
    /// when the paragraph is the last of a frame whose last paragraph's box reaches there
    /// (`HeldBorders`), and `None` on its other lines.
    fn held_reach(&self, last: bool) -> Option<Length> {
        self.held_borders.reach.filter(|_| last)
    }

    /// The room of the paragraph's bottom border that a line needs below its text at the foot
    /// of a page (`HeldBorders::foot`): on its last line (`last`), and on each of its lines in
    /// the modes where every line needs it
    /// ([`crate::mode::ModeRules::every_line_needs_foot_border_room`]); 0 on its other lines.
    fn foot_border_room(&self, last: bool) -> Length {
        // quirk: FootBorderRoom::Fits (src/quirks.rs)
        if last || self.settings.mode_rules.every_line_needs_foot_border_room() {
            self.held_borders.foot
        } else {
            Length::ZERO
        }
    }

    /// The tallest ascent and descent on a line, and how far a list label's ascent rises above
    /// the ascent of the text. The rise of superscripts and subscripts does not count.
    fn line_metrics(
        &self,
        line: &Line,
        (mark, last): (Option<FaceIndex>, bool),
        object_depth: Length,
    ) -> LineMetrics {
        // Spaces and tabs size the line only when it holds nothing else.
        let only_blanks = line.placed.iter().all(is_blank);
        let LineFaces {
            sizing,
            mut faces,
            mut text,
            note_faces,
        } = self.collect_line_faces(line, only_blanks);
        let alone = text.is_empty();
        let object_faces = self.object_run_faces(&sizing);
        // A horizontal rule or a soft-wrapped non-last object-only line ends before the
        // paragraph mark, so the mark sizes such a line only when it stands on it.
        let object_only_wrap = matches!(line.end, LineEnd::Wrap | LineEnd::Split)
            && !line.placed.is_empty()
            && line
                .placed
                .iter()
                .all(|p| matches!(p.piece, Piece::Object { .. }));
        let mark = mark.filter(|_| last || !(self.holds_horizontal_rule(line) || object_only_wrap));
        self.fill_empty_line_faces(
            line,
            &sizing,
            (mark, alone, !note_faces.is_empty()),
            &object_faces,
            (&mut faces, &mut text),
        );
        let metric = |faces: &[FaceIndex], pick: fn(&Face) -> Length| {
            faces
                .iter()
                .filter_map(|i| self.shaper.faces().get(*i))
                .map(pick)
                .max()
                .unwrap_or(Length::ZERO)
        };
        // A blanks-only line takes its line break's face, or its paragraph mark on the last line.
        if let Some(face) = blank_line_end_face(line.end, mark, last).filter(|_| only_blanks) {
            faces = vec![face];
            text = vec![face];
        }
        // A raised or lowered run takes its ascent and descent with it; non-whitespace drawn
        // glyphs also carry their character border room (`w:rPr/w:bdr`) above and below.
        let counted_labels = self.counted_label_faces(&sizing);
        let (b_all_up, b_text_up, b_non_note_down, b_note_down) =
            self.bordered_line_extents(line, counted_labels.is_some());
        let plain_ascent = metric(&faces, Face::raised_ascent);
        let ascent = plain_ascent.max(b_all_up);
        let text_ascent = metric(&text, Face::raised_ascent).max(b_text_up);
        let rise = (ascent - text_ascent).max(Length::ZERO);
        // The faces that give the line its descent: the text's, pre-mode-15 note references', and
        // a list label's where the target counts it. Any excess descent of pre-mode-15 note
        // references above the non-note text enters `note_drop` (added unscaled under multiple
        // spacing without disturbing `descent`, `drop`, or `whole_single`).
        let non_note_below = [text.clone(), counted_labels.unwrap_or_default()].concat();
        let below = [non_note_below.clone(), note_faces].concat();
        let plain_descent = metric(&below, Face::raised_descent);
        let non_note_descent = metric(&non_note_below, Face::raised_descent).max(b_non_note_down);
        let descent = plain_descent.max(non_note_descent).max(b_note_down);
        let note_drop = (descent - non_note_descent).max(Length::ZERO);
        // The shift room counts the text only: a list label or a part of a fraction above the
        // text already comes on top of the line as the rise. The room of a shadow is not a
        // shift: a multiple spacing scales it with the line.
        let shift_room = (metric(&text, Face::shifted_ascent) - metric(&text, Face::ascent)
            + (metric(&text, Face::shifted_descent) - metric(&text, Face::descent)))
        .max(Length::ZERO);
        // The room that a part of a fraction needs below the text comes below the line. The
        // parts of a fraction whose face has the room of its ink reach down as far as the ink
        // of their glyphs, as do those of an inline equation in a font without a `MATH` table;
        // the others reach as far as their font's descent.
        let parts: Vec<FaceIndex> = faces
            .iter()
            .copied()
            .filter(|i| {
                self.shaper
                    .faces()
                    .get(*i)
                    .is_some_and(|f| f.math.in_fraction && f.math.room != MathRoom::InkBelow)
            })
            .collect();
        let depth = metric(&parts, Face::raised_descent).max(self.fraction_ink_depth(&sizing));
        // The ink of a display's n-ary operator and its limits, and of the parts of a fraction
        // whose face has the room of its ink, reaches up, with the math font's `MathLeading` at the equation's size
        // over it, and down; that room comes on top of the line and below it.
        let (top, bottom) = self.operator_ink(&sizing);
        let rise = rise.max(top - (ascent - rise));
        let ascent = ascent.max(top);
        let drop = (depth.max(bottom) - descent).max(Length::ZERO);
        // A list label's rise and a pre-mode-15 note reference's excess count in whole parts too:
        // where nothing but the faces gives the line height, `whole_rise` is the difference
        // between the full single line and the scaled text's single line.
        let plain = drop == Length::ZERO && ascent == plain_ascent && descent == plain_descent;
        let (whole_single, whole_text, whole_rise) =
            self.whole_singles(plain, (&faces, &below), (&text, &non_note_below));
        let (rise, whole_rise) = self.alone_rise(alone, &sizing, (rise, whole_rise));
        let size = faces
            .iter()
            .filter_map(|i| self.shaper.faces().get(*i))
            .map(|f| f.line_size)
            .max()
            .unwrap_or(Length::ZERO);
        let mut metrics = LineMetrics {
            ascent,
            descent,
            rise,
            note_drop,
            drop,
            whole_single,
            whole_rise,
            shift_room,
            face_room: self.face_room(&text, whole_text),
            size,
        };
        self.apply_object_run_metrics(&mut metrics, alone, &object_faces, object_depth);
        metrics
    }

    /// Splits a line's sizing pieces into all non-inked faces, the scaled text faces (excluding
    /// list labels, fraction parts, and pre-mode-15 auto-numbered note references), and the
    /// pre-mode-15 auto-numbered note-reference faces.
    fn collect_line_faces<'a>(&self, line: &'a Line, only_blanks: bool) -> LineFaces<'a> {
        let note_mask = self.legacy_note_reference_mask(line);
        let mut sizing = Vec::with_capacity(line.placed.len());
        let mut faces = Vec::new();
        let mut text = Vec::new();
        let mut note_faces = Vec::new();
        for (placed, is_note) in line.placed.iter().zip(note_mask) {
            if !only_blanks && is_blank(placed) {
                continue;
            }
            sizing.push(placed);
            let Some(face) = self.line_face(&placed.piece) else {
                continue;
            };
            faces.push(face);
            if is_note {
                note_faces.push(face);
                continue;
            }
            let apart = matches!(
                placed.piece,
                Piece::Glyph(g)
                    if g.label
                        || self
                            .shaper
                            .faces()
                            .get(g.face)
                            .is_some_and(|f| f.math.in_fraction)
            );
            if !apart {
                text.push(face);
            }
        }
        LineFaces {
            sizing,
            faces,
            text,
            note_faces,
        }
    }

    /// The non-inked face that `piece` contributes to a line's font height, including an
    /// outermost unraised fraction bar (`Piece::Bar`) so multiple spacing scales the equation's
    /// full-size math face even though every run inside the fraction takes ink room.
    fn line_face(&self, piece: &Piece) -> Option<FaceIndex> {
        let face = match piece {
            Piece::Bar { face, .. }
                if self
                    .shaper
                    .faces()
                    .get(*face)
                    .is_some_and(|f| !f.math.in_fraction && f.rise == Length::ZERO) =>
            {
                Some(*face)
            }
            _ => face_of(piece),
        };
        face.filter(|i| !self.inked(*i))
    }

    /// Maximum bordered ascent and descent contributed by non-whitespace drawn glyphs on `line`:
    /// `(all_ascent, text_ascent, non_note_descent, note_descent)`.
    fn bordered_line_extents(
        &self,
        line: &Line,
        count_labels: bool,
    ) -> (Length, Length, Length, Length) {
        let note_mask = self.legacy_note_reference_mask(line);
        let mut out = (Length::ZERO, Length::ZERO, Length::ZERO, Length::ZERO);
        for (placed, is_note) in line.placed.iter().zip(note_mask) {
            let Piece::Glyph(g) = placed.piece else {
                continue;
            };
            let visible =
                g.sizing == LineSizing::ByFace && (!g.ch.is_whitespace() || g.space.is_fixed());
            let Some(face) = self
                .shaper
                .faces()
                .get(g.face)
                .filter(|f| f.border_room > Length::ZERO && visible && !self.inked(g.face))
            else {
                continue;
            };
            let (up, down) = (face.bordered_ascent(), face.bordered_descent());
            out.0 = out.0.max(up);
            match (is_note, g.label, face.math.in_fraction) {
                (true, _, _) => out.3 = out.3.max(down),
                (false, true, _) if count_labels => out.2 = out.2.max(down),
                (false, false, false) => {
                    out.1 = out.1.max(up);
                    out.2 = out.2.max(down);
                }
                _ => {}
            }
        }
        out
    }

    /// Fills `faces` and `text` on a line without non-label text: from the inline objects' run
    /// faces when present and active (`ObjectLineMultiple::ObjectRun`, mode 15 and later), or else
    /// from the line break or paragraph mark.
    fn fill_empty_line_faces(
        &self,
        line: &Line,
        sizing: &[&Placed],
        (mark, alone, has_note): (Option<FaceIndex>, bool, bool),
        object_faces: &[FaceIndex],
        (faces, text): (&mut Vec<FaceIndex>, &mut Vec<FaceIndex>),
    ) {
        if alone && !object_faces.is_empty() {
            faces.extend(object_faces.iter().copied());
            text.extend(object_faces.iter().copied());
            return;
        }
        let broken = match line.end {
            LineEnd::Break(face) => face,
            _ => None,
        };
        let empty = broken.or(mark);
        if faces.is_empty() || (alone && (self.label_only_line(sizing) || has_note)) {
            faces.extend(empty);
        }
        // A list label's descent does not size the line, unless the line holds nothing else.
        if text.is_empty() {
            text.extend(empty);
        }
        if text.is_empty() {
            text.clone_from(faces);
        }
    }

    /// Marks the pieces in `line.placed` that belong to an auto-numbered footnote or endnote
    /// reference (`Piece::Note(_, count)` / `Piece::Endnote(count)`), which stand apart from
    /// scaled line text in compatibility modes below 15.
    fn legacy_note_reference_mask(&self, line: &Line) -> Vec<bool> {
        let mut mask = vec![false; line.placed.len()];
        if self.uses_modern_object_lines() {
            return mask;
        }
        for (index, placed) in line.placed.iter().enumerate() {
            if let Piece::Note(_, count) | Piece::Endnote(count) = placed.piece
                && count > 0
                && let Some(first) = index.checked_sub(usize::from(count))
                && matches!(
                    line.placed.get(first),
                    Some(Placed {
                        piece: Piece::Glyph(_),
                        ..
                    })
                )
                && let Some(slots) = mask.get_mut(first..index)
            {
                slots.fill(true);
            }
        }
        mask
    }

    /// Whether the document's compatibility mode (15+) uses the modern inline-object line rules.
    fn uses_modern_object_lines(&self) -> bool {
        self.settings
            .mode_rules
            .scales_object_lines_by_object_runs()
    }

    /// Whether this layout sizes inline object lines and scales multiple spacing below tall
    /// objects alone by the objects' runs (`ObjectLineMultiple::ObjectRun`, compatibility mode 15
    /// and later).
    fn uses_object_run_faces(&self) -> bool {
        self.uses_modern_object_lines()
            && decisions::object_line_multiple(&self.context.quirks, || Some(())).is_some()
    }

    /// The unshifted run faces of the inline objects in `sizing`, where the target sizes inline
    /// object lines by the objects' runs (`ObjectLineMultiple::ObjectRun`, compatibility mode 15
    /// and later); empty otherwise.
    fn object_run_faces(&self, sizing: &[&Placed]) -> Vec<FaceIndex> {
        if !self.uses_object_run_faces() {
            return Vec::new();
        }
        sizing
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Object {
                    run_face: Some(face),
                    ..
                } if !self.inked(face) => Some(face),
                _ => None,
            })
            .collect()
    }

    /// Adjusts `metrics` for inline objects whose run faces size the line
    /// (`ObjectLineMultiple::ObjectRun`, mode 15 and later), placing any lowered object depth
    /// inside the object run's single line.
    fn apply_object_run_metrics(
        &self,
        metrics: &mut LineMetrics,
        alone: bool,
        object_faces: &[FaceIndex],
        object_depth: Length,
    ) {
        if object_faces.is_empty() {
            return;
        }
        if alone {
            shift_alone_object_depth(metrics, object_depth);
        } else {
            self.apply_object_run_height(metrics, object_faces, object_depth);
        }
    }

    /// Expands a text line's single line to the tallest inline object run's single line when that
    /// run is taller than the text's single line. Any lowered inline object depth on the line
    /// shares that single line below the baseline up to the spare room above the text's ascent.
    fn apply_object_run_height(
        &self,
        metrics: &mut LineMetrics,
        object_faces: &[FaceIndex],
        object_depth: Length,
    ) {
        let Some(tallest) = object_faces
            .iter()
            .filter_map(|i| self.shaper.faces().get(*i))
            .max_by_key(|f| f.line_height())
        else {
            return;
        };
        let single = tallest.line_height();
        if single > metrics.ascent + metrics.descent {
            let below = metrics
                .descent
                .max(object_depth)
                .min(single - metrics.ascent);
            metrics.ascent = single - below;
            metrics.descent = below;
            metrics.rise = Length::ZERO;
            metrics.whole_single = tallest.whole_line().map(|(up, down)| up + down);
            metrics.whole_rise = 0;
            metrics.shift_room = Length::ZERO;
            metrics.face_room = (Length::ZERO, Some(0));
            metrics.size = metrics.size.max(tallest.line_size);
        }
    }

    /// Whether `sizing` holds at least one list label and no fraction part, so an empty list line
    /// includes its paragraph mark (or line break) face when finding the tallest ascent.
    fn label_only_line(&self, sizing: &[&Placed]) -> bool {
        let mut has_label = false;
        for placed in sizing {
            if let Piece::Glyph(g) = placed.piece {
                if g.label {
                    has_label = true;
                } else if self
                    .shaper
                    .faces()
                    .get(g.face)
                    .is_some_and(|f| f.math.in_fraction)
                {
                    return false;
                }
            }
        }
        has_label
    }

    /// The rise of a list label above the text's ascent and its part of the whole single line,
    /// `rise`: none on a line whose pieces `sizing` hold a list label and no text (`alone`),
    /// where the target's multiple spacing scales that rise with the rest of the line, as if
    /// the label were the line's text, and `rise` elsewhere.
    fn alone_rise(&self, alone: bool, sizing: &[&Placed], rise: (Length, i64)) -> (Length, i64) {
        let label = || (sizing.iter()).any(|p| matches!(p.piece, Piece::Glyph(g) if g.label));
        (alone && label())
            .then(|| decisions::scaled_label_rise(&self.context.quirks, || (Length::ZERO, 0)))
            .flatten()
            .unwrap_or(rise)
    }

    /// Whether the face `i` takes the room of its ink below the text, as a display's n-ary
    /// operator and its limits, and the parts of a fraction in a math font whose face has the
    /// room of its ink, do.
    fn inked(&self, i: FaceIndex) -> bool {
        self.shaper
            .faces()
            .get(i)
            .is_some_and(|f| matches!(f.math.room, MathRoom::Ink { .. }))
    }

    /// The faces of the list labels among the pieces `sizing` that take no room of their ink,
    /// where the target counts a label's descent in its line's descent.
    fn counted_label_faces(&self, sizing: &[&Placed]) -> Option<Vec<FaceIndex>> {
        decisions::counted_labels(&self.context.quirks, || {
            (sizing.iter())
                .filter(|p| matches!(p.piece, Piece::Glyph(g) if g.label))
                .filter_map(|p| face_of(&p.piece))
                .filter(|i| !self.inked(*i))
                .collect()
        })
    }

    /// The whole single lines of a line whose faces `faces` give its ascent and `below` its
    /// descent, and of its scaled text `text` with non-note descent `non_note_below`, where
    /// nothing but those faces sizes it (`plain`): the line's ([`Self::whole_single`]), its
    /// scaled text's own, and the unscaled excess in the same parts (0 without a whole single
    /// line).
    fn whole_singles(
        &self,
        plain: bool,
        (faces, below): (&[FaceIndex], &[FaceIndex]),
        (text, non_note_below): (&[FaceIndex], &[FaceIndex]),
    ) -> (Option<i64>, Option<i64>, i64) {
        let own = plain
            .then(|| self.whole_single(text, non_note_below))
            .flatten();
        let all = own.and(self.whole_single(faces, below));
        let rise = all.zip(own).map_or(0, |(all, own)| all - own);
        (all, own, rise)
    }

    /// The single line of the faces `faces`, which give a line its ascent, and `text`, which
    /// give its descent, in whole parts of `params::HEIGHT_PARTS_PER_POINT` of a point: the
    /// largest ascent and the largest descent of [`Face::whole_line`], or `None` when a face has
    /// none.
    fn whole_single(&self, faces: &[FaceIndex], text: &[FaceIndex]) -> Option<i64> {
        let whole = |faces: &[FaceIndex], pick: fn((i64, i64)) -> i64| {
            faces
                .iter()
                .map(|i| {
                    self.shaper
                        .faces()
                        .get(*i)
                        .and_then(Face::whole_line)
                        .map(pick)
                })
                .collect::<Option<Vec<i64>>>()?
                .into_iter()
                .max()
        };
        Some(whole(faces, |(up, _)| up)? + whole(text, |(_, down)| down)?)
    }

    /// The face room of a line whose text is in the faces `text` ([`LineMetrics::face_room`]):
    /// like the shift room, it counts the text only, without the shifts; in whole parts where
    /// its text has the whole single line `whole_single`.
    fn face_room(&self, text: &[FaceIndex], whole_single: Option<i64>) -> (Length, Option<i64>) {
        let largest = |pick: fn(&Face) -> Length| {
            text.iter()
                .filter_map(|i| self.shaper.faces().get(*i))
                .map(pick)
                .max()
                .unwrap_or(Length::ZERO)
        };
        let room = (largest(Face::ascent) + largest(Face::descent) - largest(Face::line_height))
            .max(Length::ZERO);
        let whole = whole_single
            .zip(self.whole_face_line(text))
            .map(|(single, line)| (single - line).max(0));
        (room, whole)
    }

    /// The largest single line of one of the faces `text` in whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point ([`Face::whole_line`]), or `None` when a face
    /// has none.
    fn whole_face_line(&self, text: &[FaceIndex]) -> Option<i64> {
        text.iter()
            .map(|i| {
                self.shaper
                    .faces()
                    .get(*i)
                    .and_then(Face::whole_line)
                    .map(|(up, down)| up + down)
            })
            .collect::<Option<Vec<i64>>>()?
            .into_iter()
            .max()
    }

    /// The ascent, the rise and the whole single line of a line of spacing `rule` with the
    /// objects of its runs that are lowered or not raised, and how much the objects lift the
    /// line: on a target whose variant is `ObjectAscent::Ascent`, where such an object's part
    /// above the baseline, its height less the lowering, is taller than the line's `ascent` and
    /// no taller than its single line, the ascent and `descent` of its text, it becomes the
    /// ascent, and the difference comes on top of the line unscaled, as a list label's rise does.
    /// A taller part grows the line as an object taller than the single line does
    /// ([`Layout::object_excess`]). Only a line of automatic spacing at or above single spacing
    /// takes the rule, and an object of a run that is not lowered only on a line that holds text:
    /// a line of other spacing, such an object on a line of objects and white space alone, and a
    /// target of `ObjectAscent::SingleLine`, keep theirs.
    fn object_rise(
        &self,
        line: &Line,
        rule: LineSpacing,
        (ascent, descent): (Length, Length),
        (rise, whole_single): (Length, Option<i64>),
    ) -> (Length, Length, Option<i64>, Length) {
        let kept = (ascent, rise, whole_single, Length::ZERO);
        if !matches!(rule, LineSpacing::Auto(n) if n >= LINE) {
            return kept;
        }
        let text = holds_glyph_besides_white_space(line);
        decisions::object_ascent(&self.context.quirks, || {
            let above = line
                .placed
                .iter()
                .filter_map(|p| match p.piece {
                    Piece::Object { height, raised, .. }
                        if raised < Length::ZERO || (text && raised == Length::ZERO) =>
                    {
                        Some(height + raised)
                    }
                    _ => None,
                })
                .max()
                .unwrap_or(Length::ZERO);
            (above > ascent && above <= ascent + descent)
                .then(|| (above, rise + (above - ascent), None, above - ascent))
        })
        .unwrap_or(kept)
    }

    /// The part of a line of spacing `rule` that comes on top of it unscaled, as a list label's
    /// rise does, for its face room `room` ([`LineMetrics::face_room`]), as a length and in
    /// whole parts: on a target whose variant is `FaceRoomSpacing::Once`, in automatic multiple
    /// spacing above single spacing, all of it, so that the spacing scales only the largest
    /// single line of one face and the baseline stays at the line's ascent; otherwise none.
    fn face_room_once(
        &self,
        rule: LineSpacing,
        room: (Length, Option<i64>),
    ) -> (Length, Option<i64>) {
        matches!(rule, LineSpacing::Auto(n) if n > LINE)
            .then(|| decisions::face_room_once(&self.context.quirks, room))
            .flatten()
            .unwrap_or((Length::ZERO, Some(0)))
    }

    /// The part of a line of spacing `rule` that comes on top of it unscaled, as a list label's
    /// rise does, for its shift room `shift_room` ([`LineMetrics::shift_room`]): on a target
    /// whose variant is `RaisedRunSpacing::Once`, in automatic multiple spacing above single
    /// spacing, all of it, so that the spacing scales only the single line without the shifts
    /// and the baseline stays at the line's ascent; otherwise none.
    fn room_once(&self, rule: LineSpacing, shift_room: Length) -> Length {
        matches!(rule, LineSpacing::Auto(n) if n > LINE)
            .then(|| decisions::raised_room_once(&self.context.quirks, shift_room))
            .flatten()
            .unwrap_or(Length::ZERO)
    }

    /// Whether the pieces of `line` other than spaces and tabs have two heights: glyphs and
    /// marks of faces of another ascent or descent, as of runs of two font sizes, or an inline
    /// object beside text or beside an object of another height. A raised or lowered run counts
    /// by its face, so beside text of its own size it has the same height, and the paragraph
    /// mark does not count.
    pub(in crate::layout) fn holds_two_heights(&self, line: &Line) -> bool {
        let mut heights =
            line.placed
                .iter()
                .filter(|p| !is_blank(p))
                .filter_map(|p| match p.piece {
                    Piece::Object { height, raised, .. } => {
                        Some((height + raised, (-raised).max(Length::ZERO)))
                    }
                    ref piece => face_of(piece)
                        .and_then(|i| self.shaper.faces().get(i))
                        .map(|face| (face.ascent(), face.descent())),
                });
        heights
            .next()
            .is_some_and(|first| heights.any(|height| height != first))
    }

    /// How far the ink of a display's n-ary operators drawn with the larger variants of their
    /// glyphs, of their limits, of the parts of fractions in a math font, and of the scripts
    /// whose face has the room of its font's lines and of its ink, reaches above the baseline
    /// of a line, with the math font's `MathLeading` over it, and below it, and how far the
    /// bars over and under expressions reach with the room beyond them; nothing on a line
    /// without them.
    fn operator_ink(&self, sizing: &[&Placed]) -> (Length, Length) {
        sizing
            .iter()
            .filter_map(|placed| {
                let glyph = match placed.piece {
                    Piece::Glyph(glyph) => glyph,
                    Piece::Vinculum {
                        face,
                        top,
                        thickness,
                        beyond: (above, below),
                        ..
                    } => {
                        let rise = self.device.shift_dots(self.shaper.faces().get(face)?.rise);
                        return Some((top + rise + above, thickness - top - rise + below));
                    }
                    _ => return None,
                };
                let face = self.shaper.faces().get(glyph.face)?;
                // A script's ink stands at its rise, and its font lines stay on the line's
                // baseline; the other faces with the room of their ink take their line raised
                // with their text.
                let (leading, shift) = match face.math.room {
                    // quirk: InkRoomShift::Exact (src/quirks.rs)
                    MathRoom::Ink { leading } => (
                        leading,
                        face.raised + self.device.ink_room_rest(face.math.shift_rest),
                    ),
                    MathRoom::LinesAndInk { leading } => (
                        leading,
                        face.rise + self.device.ink_room_rest(face.math.shift_rest),
                    ),
                    MathRoom::Lines | MathRoom::InkBelow => return None,
                };
                let (low, high) = self.shaper.ink(&glyph)?;
                Some((high + shift + leading, -(low + shift)))
            })
            .fold(
                (Length::ZERO, Length::ZERO),
                |(top, bottom), (high, low)| (top.max(high), bottom.max(low)),
            )
    }

    /// How far the ink of the parts of fractions of inline equations in a font without a
    /// `MATH` table on a line reaches below its baseline; nothing on a line without such ink.
    fn fraction_ink_depth(&self, sizing: &[&Placed]) -> Length {
        let mut depth = Length::ZERO;
        for placed in sizing {
            let Piece::Glyph(glyph) = placed.piece else {
                continue;
            };
            let Some(face) = self.shaper.faces().get(glyph.face) else {
                continue;
            };
            if face.math.room != MathRoom::InkBelow {
                continue;
            }
            let Some((low, _)) = self.shaper.ink(&glyph) else {
                continue;
            };
            depth = depth.max(-(low + face.raised));
        }
        depth
    }

    /// How far below the baseline an inline VML shape or picture stands on a line: on a line
    /// of multiple spacing that holds no text and no taller object, the part of the spacing
    /// above single spacing, and else nothing.
    pub(super) fn shape_drop(&self, line: &Line, rule: LineSpacing, size: &LineBox) -> Length {
        match rule {
            LineSpacing::Auto(n)
                if n != LINE
                    && !holds_glyph_besides_white_space(line)
                    && self.object_excess(line, rule, size.ascent, size.descent)
                        <= Length::ZERO =>
            {
                size.height - (size.ascent + size.descent)
            }
            _ => Length::ZERO,
        }
    }

    /// Whether the tallest inline object on a line, which sets its room ([`Self::object_excess`]),
    /// draws an underline below it. On an object-alone line taller than its font line, Word keeps
    /// room below the baseline for that underline.
    fn tallest_object_underlined(&self, line: &Line, rule: LineSpacing) -> bool {
        let anchored = self.anchor_line(line, rule);
        line.placed
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Object {
                    height,
                    raised,
                    drawing,
                    underlined,
                    ..
                } => {
                    let room = drawing
                        .filter(|_| anchored)
                        .and_then(|index| self.anchor_room(index))
                        .map_or(height, |room| room.above + room.below);
                    Some((room + raised, underlined))
                }
                _ => None,
            })
            .max_by_key(|(room, _)| *room)
            .is_some_and(|(_, underlined)| underlined)
    }

    /// Height and baseline of a line with multiple spacing below single spacing (`n < LINE`) that
    /// holds an inline object taller than the text's single line (`excess > 0`).
    ///
    /// The object's height above the single line (`excess`) stays unscaled, while the single line
    /// and the room below the baseline (`below`, which is `depth` when the object stands alone
    /// without text or underline and `descent.max(depth)` otherwise) scale by `n / LINE`:
    /// `height = m * single + excess + below`, `baseline = height - m * below`.
    fn short_multiple_object_box(
        &self,
        line: &Line,
        rule: LineSpacing,
        (text, descent): (Length, Length),
        (excess, depth): (Length, Length),
        n: i64,
    ) -> (Length, Length) {
        let below = if self.object_alone_no_descent(line, rule) {
            depth
        } else {
            descent.max(depth)
        };
        let height = times_lines(text, n) + excess + below;
        let baseline = height - times_lines(below, n);
        (height, baseline)
    }

    /// The height of a line that holds a tall inline object alone, adjusted for the room Word keeps
    /// below the object, from its `height` before them with the baseline at `baseline` and the
    /// text's `descent`: the part of a multiple spacing above single spacing scaled by the object
    /// run's single line in place of the paragraph mark's (`ObjectLineMultiple::ObjectRun`), and
    /// the object run's font descent below the baseline for an underline its run draws
    /// (`UnderlinedObjectRoom::FontDescent`). A line with text, with no taller object, or of other
    /// spacing keeps its `height`.
    fn object_alone_room(
        &self,
        line: &Line,
        last: bool,
        rule: LineSpacing,
        (descent, excess): (Length, Length),
        (height, baseline): (Length, Length),
    ) -> Length {
        if excess <= Length::ZERO || holds_glyph_besides_white_space(line) {
            return height;
        }
        let mut height = height;
        // Multiple spacing above single spacing below a tall inline object alone:
        // - Under `ObjectLineMultiple::ObjectRun` (mode 15+), scaled by the object run's single
        //   line.
        // - Before mode 15, a soft-wrapped non-last line holding only inline objects (no spaces,
        //   tabs, or other text pieces) omits the extra spacing above single, while any space,
        //   tab, explicit line break, or paragraph mark keeps it.
        // quirk: ObjectLineMultiple::ObjectRun (src/quirks.rs)
        if let LineSpacing::Auto(n) = rule
            && n > LINE
        {
            if self.uses_object_run_faces() {
                if let Some(run_line) = self.object_runs_line(line) {
                    height = baseline + above_single(rule, run_line);
                }
            } else if self.omits_object_alone_multiple(line, last) {
                height = baseline;
            }
        }
        // An underlined object keeps its run's font descent below the baseline for the underline,
        // added to any multiple-spacing leading above single spacing, and reserved under AtLeast
        // when the tall object sizes the line above the minimum.
        // quirk: UnderlinedObjectRoom::FontDescent (src/quirks.rs)
        if decisions::underlined_object_room(&self.context.quirks)
            && self.tallest_object_underlined(line, rule)
        {
            match rule {
                LineSpacing::Auto(_) => height += descent,
                LineSpacing::AtLeast(_) => height = height.max(baseline + descent),
                LineSpacing::Exact(_) => {}
            }
        }
        height
    }

    /// Whether a non-last multiple-spaced line holding a tall inline object drops the extra
    /// spacing above single spacing: before mode 15, soft-wrapped lines whose placed pieces are
    /// exclusively inline objects (no spaces, tabs, or other text pieces) do.
    fn omits_object_alone_multiple(&self, line: &Line, last: bool) -> bool {
        !self.uses_modern_object_lines()
            && !last
            && matches!(line.end, LineEnd::Wrap | LineEnd::Split)
            && !line.placed.is_empty()
            && line
                .placed
                .iter()
                .all(|p| matches!(p.piece, Piece::Object { .. }))
    }

    /// The largest single line among the runs of a line's inline objects, short ones too: each
    /// run's face's ascent plus descent at the run's font and size. On a multiple-spaced
    /// object-alone line, Word scales the part of the spacing above single spacing by it; the runs
    /// of the line's spaces do not count. `None` where no object's run has a face.
    fn object_runs_line(&self, line: &Line) -> Option<Length> {
        line.placed
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Object {
                    run_face: Some(face),
                    ..
                } => self.shaper.faces().get(face).map(Face::line_height),
                _ => None,
            })
            .max()
            .filter(|run_line| *run_line > Length::ZERO)
    }

    /// The height (including raising) of the tallest real inline object (`picture` or `drawing`,
    /// excluding zero-height legacy list spacers) on `line`, or `None` when `line` holds none.
    fn tallest_real_object_room(&self, line: &Line, rule: LineSpacing) -> Option<Length> {
        let anchored = self.anchor_line(line, rule);
        line.placed
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Object {
                    height,
                    raised,
                    picture,
                    drawing,
                    ..
                } if picture.is_some() || drawing.is_some() => {
                    let room = drawing
                        .filter(|_| anchored)
                        .and_then(|index| self.anchor_room(index))
                        .map_or(height, |room| room.above + room.below);
                    // A raised or lowered object reaches its raising above its height.
                    Some(room + raised)
                }
                _ => None,
            })
            .max()
    }

    /// Whether `line` holds any inline VML drawing (`drawing.extent.is_none()`, including
    /// `<v:rect>` and `<o:hr>`) whose vertical placement follows its own VML rule. Inline VML
    /// pictures (`<w:pict>` / `<w:object>` with `<v:imagedata>`) follow the same object-alone
    /// baseline rule as DrawingML inline pictures.
    fn holds_vml_baseline_object(&self, line: &Line) -> bool {
        line.placed.iter().any(|p| match p.piece {
            Piece::Object {
                drawing: Some(index),
                ..
            } => self
                .output
                .drawing(index)
                .is_some_and(|d| d.extent.is_none()),
            _ => false,
        })
    }

    /// Whether `line` holds only inline objects and optional ASCII spaces/tabs (no text glyphs —
    /// including non-breaking spaces `\u{00A0}`, which Word treats as text — and no struts,
    /// rules, check boxes, notes, or equation pieces).
    fn holds_only_objects_and_space(line: &Line) -> bool {
        !line.placed.iter().any(|p| {
            matches!(
                p.piece,
                Piece::Glyph(g) if g.ch != ' '
            ) || matches!(
                p.piece,
                Piece::Strut(_)
                    | Piece::Rule { .. }
                    | Piece::CheckBox { .. }
                    | Piece::Note(_, _)
                    | Piece::Endnote(_)
                    | Piece::NoteMarkEnd(_)
                    | Piece::EndnoteMarkEnd(_)
                    | Piece::DropDownEnd(_)
                    | Piece::BorderPad(_)
                    | Piece::Shift(_)
                    | Piece::Advance(_)
                    | Piece::Bar { .. }
                    | Piece::Vinculum { .. }
                    | Piece::Diagonal { .. }
            )
        })
    }

    /// The ascent and the descent of the box of a line of single automatic spacing whose height
    /// an inline object taller than its text sets (`excess`), with its baseline `baseline` below
    /// its top and its `height`: the object's height and the text's descent, on a target where
    /// the rules of a single line's box place such a line's text
    /// (`TallObjectBaseline::SingleBox`), on a line that holds text, without a line grid or an
    /// object of a lowered run (`depth`), which the paragraph's space after does not follow
    /// (`spaced`). `None` for another line.
    fn tall_object_box(
        &self,
        line: &Line,
        rule: LineSpacing,
        (excess, spaced, depth): (Length, bool, Length),
        (height, baseline): (Length, Length),
    ) -> Option<(Length, Length)> {
        decisions::tall_object_box(&self.context.quirks, || {
            (matches!(rule, LineSpacing::Auto(n) if n == LINE)
                && !spaced
                && excess > Length::ZERO
                && depth <= Length::ZERO
                && self.grid_pitch.is_none()
                && !self.smartart_text()
                && holds_glyph_besides_white_space(line))
            .then_some((baseline, height - baseline))
        })
    }

    /// Computes `(single, multiple, text_bottom, hold_after)` for [`Self::line_box_of`], where
    /// `single` is the ascent and the descent of the box whose rules of single spacing place
    /// the line ([`LineBox::single`]): the text's, or those of [`Self::tall_object_box`].
    fn line_box_tail(
        &self,
        line: &Line,
        rule: LineSpacing,
        (ascent, descent, excess, drop, spaced): (Length, Length, Length, Length, bool),
        (height, baseline, depth, last, smartart_tall): (Length, Length, Length, bool, bool),
    ) -> (
        Option<(Length, Length)>,
        bool,
        Length,
        bool,
        Option<WholeDots>,
    ) {
        let text = ascent + descent;
        let single = (!spaced
            && excess <= Length::ZERO
            && match rule {
                LineSpacing::Auto(n) => n == LINE && self.grid_pitch.is_none(),
                LineSpacing::AtLeast(h) => h <= text + drop && self.grid_pitch.is_none(),
                LineSpacing::Exact(_) => false,
            })
        .then_some((ascent, descent))
        .or_else(|| self.tall_object_box(line, rule, (excess, spaced, depth), (height, baseline)));
        let multiple = !smartart_tall
            && excess <= Length::ZERO
            && self.grid_pitch.is_none()
            && matches!(rule, LineSpacing::Auto(n) if n != LINE);
        let end_drop = match rule {
            LineSpacing::AtLeast(_) => drop,
            LineSpacing::Auto(n) if n >= LINE && excess <= Length::ZERO => drop,
            _ => Length::ZERO,
        };
        let text_bottom = reaching_below(
            text_end(
                (ascent, descent, self.low_multiple_box(rule, height)),
                rule,
                excess,
                baseline,
                self.object_alone_no_descent(line, rule),
            ) + end_drop,
            baseline,
            (depth, Length::ZERO),
        ) + self.foot_border_room(last);
        let text_bottom =
            self.grid_text_bottom(text_bottom, (rule, excess), (baseline, descent), last);
        let dots = self.whole_dots_baseline(line, rule, (excess, spaced, depth), baseline);
        // The box of a line beside a taller object that holds its spaces holds its space after.
        let hold_after = !smartart_tall
            && spaced
            && (excess <= Length::ZERO || matches!(dots, Some(WholeDots::Held(_))))
            && (drop <= Length::ZERO || !matches!(rule, LineSpacing::AtLeast(_)));
        (single, multiple, text_bottom, hold_after, dots)
    }

    /// Where the text of a line ends below its top, from `text_bottom` without a grid: on a
    /// document grid, the grid places the baseline of a line of text of automatic spacing below
    /// the text's ascent, and the text ends its descent below that baseline. A taller object's
    /// line (`excess` above zero) ends where the object does.
    fn grid_text_bottom(
        &self,
        text_bottom: Length,
        (rule, excess): (LineSpacing, Length),
        (baseline, descent): (Length, Length),
        last: bool,
    ) -> Length {
        if self.grid_pitch.is_some()
            && excess <= Length::ZERO
            && matches!(rule, LineSpacing::Auto(_))
        {
            text_bottom.max(baseline + descent + self.foot_border_room(last))
        } else {
            text_bottom
        }
    }

    /// The box of height `height` of a line of automatic spacing below single spacing off a
    /// document grid, where the target keeps such a line at the foot of a page when its box fits
    /// ([`decisions::low_multiple_foot`]); none for any other line, which needs its text.
    fn low_multiple_box(&self, rule: LineSpacing, height: Length) -> Option<Length> {
        (matches!(rule, LineSpacing::Auto(n) if n < LINE) && self.grid_pitch.is_none())
            .then(|| decisions::low_multiple_foot(&self.context.quirks, height))
            .flatten()
    }

    /// The baseline offset for a SmartArt line whose automatic spacing is below or above single
    /// spacing, and whether the tall-spacing rule applied.
    fn smartart_baseline(
        &self,
        rule: LineSpacing,
        (ascent, descent, height, excess): (Length, Length, Length, Length),
        baseline: Length,
    ) -> (Length, bool) {
        if !self.smartart_text() || excess > Length::ZERO {
            return (baseline, false);
        }
        let spacing = decisions::SmartArtSpacing::of(&self.context.quirks);
        match rule {
            LineSpacing::Auto(n) if n < LINE => {
                (spacing.low_baseline((height, descent), baseline), false)
            }
            LineSpacing::Auto(n) if n > LINE => {
                match spacing.tall_baseline((ascent, descent, height)) {
                    Some(tall) => (tall, true),
                    None => (baseline, false),
                }
            }
            _ => (baseline, false),
        }
    }

    /// Adjusts `(height, baseline)` for a line of `LineSpacing::AtLeast(h)` that carries
    /// below-text room (`drop > 0`, e.g., stacked fraction denominators):
    /// - Without a taller inline object (`excess <= 0`): natural line height is
    ///   `ascent + descent + drop`. When `h <= text + drop`, the line takes `text + drop` with the
    ///   single-line baseline; when `h > text + drop`, the line takes `h` with
    ///   `baseline = h - descent - drop`.
    /// - With a taller inline object (`excess > 0`) alongside non-whitespace text: the line takes
    ///   `max(h, text + excess + descent + drop)` with `baseline = height - descent - drop`.
    fn adjust_at_least_drop(
        &self,
        line: &Line,
        rule: LineSpacing,
        (ascent, descent, rise, excess, drop, spaced): (
            Length,
            Length,
            Length,
            Length,
            Length,
            bool,
        ),
        (height, text_height, baseline): (&mut Length, &mut Length, &mut Length),
    ) {
        let LineSpacing::AtLeast(h) = rule else {
            return;
        };
        if drop <= Length::ZERO {
            return;
        }
        let text = ascent + descent;
        if excess <= Length::ZERO {
            if h <= text + drop {
                let (single_h, single_b) = line_box(
                    &self.device,
                    (ascent, descent, rise),
                    LineSpacing::Auto(LINE),
                    (excess, spaced),
                );
                *text_height = single_h;
                *height = single_h + drop;
                *baseline = single_b;
            } else {
                *text_height = h;
                *height = h;
                *baseline = h - descent - drop;
            }
        } else if holds_glyph_besides_white_space(line) {
            *height = h.max(text + excess + descent + drop);
            *baseline = *height - descent - drop;
        }
    }

    /// Places `(baseline, form, unrounded_offset)` for `line`, using [`Self::object_alone_baseline`]
    /// when a short non-underlined inline object stands alone on its line and
    /// [`placed_baseline_and_form`] otherwise.
    pub(in crate::layout) fn placed_line_baseline(
        &self,
        line: &Line,
        rule: LineSpacing,
        size: &LineBox,
        at: (Length, SpaceBefore),
        rounding: (Ties, BoxTop),
        rests: (i64, Option<i64>),
    ) -> (Length, BaselineForm, Length) {
        if let Some(offset) = self.object_alone_baseline(line, rule, size) {
            let (base, form) = placed_object_baseline(&self.device, at.0, offset, rounding, rests);
            (base, form, offset)
        } else {
            let (base, form) = placed_baseline_and_form(&self.device, at, size, rounding, rests);
            (base, form, size.baseline)
        }
    }

    /// Adjusts `(height, baseline)` for inline objects: short multiple spacing below single,
    /// descent and multiple spacing below a tall object, object-alone room, and lowered-run depth.
    fn adjust_object_box(
        &self,
        line: &Line,
        (rule, last): (LineSpacing, bool),
        (ascent, descent, excess, depth, lifted): (Length, Length, Length, Length, Length),
        (mut height, baseline): (Length, Length),
    ) -> (Length, Length) {
        let text = ascent + descent;
        if let LineSpacing::Auto(n) = rule
            && n < LINE
            && excess > Length::ZERO
        {
            return self.short_multiple_object_box(line, rule, (text, descent), (excess, depth), n);
        }
        // Below a taller object on the baseline, the descent of the line's text stays in the
        // line, and the part of a multiple spacing above single spacing comes below it. A line
        // with no text but spaces keeps the object's height.
        if let LineSpacing::Auto(n) = rule
            && excess > Length::ZERO
            && holds_glyph_besides_white_space(line)
        {
            height = height.max(text_below_object(n, (ascent, descent), baseline));
        }
        // A line that holds a tall inline object alone keeps the room that Word reserves below
        // the object: the multiple-spacing room (scaled by the object run's line in mode 15+,
        // omitted on a soft-wrapped non-last line before mode 15), and an underline's.
        height = self.object_alone_room(line, last, rule, (descent, excess), (height, baseline));
        // An object of a lowered run reaches its lowering below the baseline, and the line
        // holds it below its text's descent, with the part of a multiple spacing above single
        // spacing below it.
        height = reaching_below(height, baseline, (depth, above_single(rule, text - lifted)));
        (height, baseline)
    }

    /// Full [`LineBox`] of a line under `LineSpacing::AtLeast(min)` holding only inline objects
    /// (no non-space glyphs, struts, rules, or math) whose combined height is shorter than the
    /// font's single line: Word sizes such lines to `min.max(object_height)` without enforcing
    /// the run or paragraph-mark font height.
    fn at_least_short_object_line_box(
        &self,
        line: &Line,
        props: &ParaProps,
        (rule, border, spaced, last, smartart_tall): (LineSpacing, Length, bool, bool, bool),
        (ascent, descent, depth): (Length, Length, Length),
    ) -> Option<LineBox> {
        let LineSpacing::AtLeast(min) = rule else {
            return None;
        };
        if self.grid_pitch.is_some()
            || self.smartart_text()
            || !Self::holds_only_objects_and_space(line)
        {
            return None;
        }
        let above = self
            .tallest_real_object_room(line, rule)
            .filter(|&room| room > Length::ZERO)?;
        let below = if self.object_alone_no_descent(line, rule) {
            depth
        } else {
            depth.max(descent)
        };
        let total = above + below;
        if total >= ascent + descent {
            return None;
        }
        let height = min.max(total);
        Some(LineBox {
            ascent,
            descent,
            height,
            text_height: height,
            baseline: height - below,
            dots_baseline: None,
            text_bottom: height + self.foot_border_room(last),
            single: None,
            from_bottom: FromBottom::No,
            multiple: false,
            after: self.box_after(props, border, !smartart_tall && spaced),
            reach: self.held_reach(last),
            top_room: self.held_borders.top,
            rest: 0,
            twips: height_twips(&self.device, height, 0),
            centered: self.centered_face(line, props, Length::ZERO),
            grid_place: None,
            fit_room: Length::ZERO,
        })
    }

    /// The baseline offset from the line's top for a short non-underlined inline object standing
    /// alone on its line (`excess == 0`, not lowered, no non-whitespace text, struts, rules, or
    /// check boxes, no document line grid, and no inline VML drawing or multiple-spaced VML
    /// picture): the bottom of the single line (`ascent + descent`, or `size.height` for
    /// `auto < 1x` and `atLeast >= single`) without font descent. `None` for any other line.
    pub(in crate::layout) fn object_alone_baseline(
        &self,
        line: &Line,
        rule: LineSpacing,
        size: &LineBox,
    ) -> Option<Length> {
        let text = size.ascent + size.descent;
        if self.grid_pitch.is_some()
            || self.smartart_text()
            || !Self::holds_only_objects_and_space(line)
            || self
                .tallest_real_object_room(line, rule)
                .is_none_or(|room| room <= Length::ZERO)
            || self.object_excess(line, rule, size.ascent, size.descent) > Length::ZERO
            || object_depth(line, rule) > Length::ZERO
            || !self.object_alone_no_descent(line, rule)
        {
            return None;
        }
        match rule {
            LineSpacing::Auto(n) if !self.holds_vml_baseline_object(line) => {
                Some(if n >= LINE { text } else { size.height })
            }
            LineSpacing::AtLeast(h) if h >= text && !self.holds_vml_baseline_object(line) => {
                Some(size.height)
            }
            _ => None,
        }
    }

    /// How the page puts the baseline whole dots below the top of the box
    /// ([`LineBox::dots_baseline`]) of a line of the spacing `rule` whose exact baseline is
    /// `baseline` below its top, beside an inline object taller than its text by `excess`, which
    /// the paragraph's space after follows where `spaced` holds, and whose lowered objects reach
    /// `depth` below the baseline: as a lowered picture's line ([`Self::lowered_picture_dots`])
    /// or else as the line of a taller object that the rules of a single line's box do not
    /// place ([`Self::tall_object_dots`]).
    fn whole_dots_baseline(
        &self,
        line: &Line,
        rule: LineSpacing,
        (excess, spaced, depth): (Length, bool, Length),
        baseline: Length,
    ) -> Option<WholeDots> {
        self.lowered_picture_dots(line, rule, excess, baseline)
            .map(WholeDots::Offset)
            .or_else(|| self.tall_object_dots(line, rule, (excess, spaced, depth), baseline))
    }

    /// How the page puts the baseline whole dots below the top of the box of a line of
    /// automatic spacing whose height an inline object taller than its text sets (`excess`),
    /// which the rules of a single line's box do not place ([`Self::tall_object_box`]): a line
    /// that the paragraph's space after follows (`spaced`), or of automatic spacing above single
    /// spacing, on a line that holds text, without a line grid or an object of a lowered run
    /// (`depth`), outside SmartArt: from the line's exact `baseline` below its top, the object's
    /// height, as the target's `TallObjectAscent` says ([`decisions::tall_object_ascent`]).
    /// `None` for another line.
    fn tall_object_dots(
        &self,
        line: &Line,
        rule: LineSpacing,
        (excess, spaced, depth): (Length, bool, Length),
        baseline: Length,
    ) -> Option<WholeDots> {
        decisions::tall_object_ascent(&self.context.quirks, &self.device, baseline, || {
            matches!(rule, LineSpacing::Auto(n) if n > LINE || (n == LINE && spaced))
                && excess > Length::ZERO
                && depth <= Length::ZERO
                && self.grid_pitch.is_none()
                && !self.smartart_text()
                && holds_glyph_besides_white_space(line)
        })
    }

    /// The baseline below the line's top in whole dots of a line of automatic spacing whose
    /// tallest item, by its height less its lowering, is an inline picture of a lowered run
    /// that sets its exact `baseline`: on a target whose variant is
    /// `LoweredPictureAscent::WholeDots`, the picture's height rounded up to whole dots less its
    /// lowering rounded to the nearest dot, a half to the deeper one, so that the page puts the
    /// baseline whole dots below the dot of the line's top while the line keeps its height and
    /// its pictures their exact place. `None` for any other line.
    fn lowered_picture_dots(
        &self,
        line: &Line,
        rule: LineSpacing,
        excess: Length,
        baseline: Length,
    ) -> Option<Length> {
        if !matches!(rule, LineSpacing::Auto(_)) || excess <= Length::ZERO {
            return None;
        }
        let tallest = line
            .placed
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Object {
                    height,
                    raised,
                    picture,
                    drawing,
                    ..
                } if picture.is_some() || drawing.is_some() => {
                    Some((height + raised, height, raised, drawing.is_none()))
                }
                _ => None,
            })
            .max_by_key(|(room, ..)| *room);
        let Some((room, height, raised, true)) = tallest else {
            return None;
        };
        if raised >= Length::ZERO || room != baseline {
            return None;
        }
        decisions::lowered_picture_ascent(&self.context.quirks, || {
            let device = &self.device;
            device
                .dots(device.count(height, Rounding::Up) - device.count(-raised, Rounding::HalfUp))
        })
    }

    /// The twips rest of a line's `height` of the spacing `rule` ([`LineBox::twips`]): on a line
    /// grid, the grid's; otherwise that of a height of whole twips with the height rest `rest`,
    /// or 0 for a line whose height is whole 1/4096 pt (`whole`) that nothing below its text
    /// grows (`text_height` equal to `height`).
    fn line_twips(
        &self,
        rule: LineSpacing,
        (height, text_height, rest): (Length, Length, i64),
        whole: bool,
    ) -> Option<i64> {
        grid_twips(&self.device, (self.grid_pitch, rule), height)
            .or_else(|| height_twips(&self.device, height, rest))
            .or((whole && height == text_height).then_some(0))
    }

    /// How much the tallest inline object on a line is taller than the text's single line.
    pub(super) fn object_excess(
        &self,
        line: &Line,
        rule: LineSpacing,
        ascent: Length,
        descent: Length,
    ) -> Length {
        self.tallest_real_object_room(line, rule)
            .map_or(Length::ZERO, |room| {
                (room - ascent - descent).max(Length::ZERO)
            })
    }
    /// Whether a line's tall inline object stands alone without text or an underline that keeps
    /// the font's descent below the baseline.
    fn object_alone_no_descent(&self, line: &Line, rule: LineSpacing) -> bool {
        let underlined = decisions::underlined_object_room(&self.context.quirks)
            && self.tallest_object_underlined(line, rule);
        !holds_glyph_besides_white_space(line) && !underlined
    }
}

/// How far below the top of a line its text reaches, which must fit above the bottom margin.
/// The extra space that multiple line spacing adds below the text may run into the margin.
/// With automatic spacing, the text part is the single line, wherever the rounding puts the
/// baseline in it, or `low_box`, the box of a line below single spacing whose target keeps such
/// a line by its box. A line of exact height needs its whole height, whatever its font. On a
/// line sized by a tall inline object alone without text or an underline (`object_alone`), the
/// object's bottom at `baseline` ends the line without font descent. Otherwise the text ends a
/// descent below the baseline.
pub(in crate::layout) fn text_end(
    (ascent, descent, low_box): (Length, Length, Option<Length>),
    rule: LineSpacing,
    excess: Length,
    baseline: Length,
    object_alone: bool,
) -> Length {
    match rule {
        LineSpacing::Auto(_) if excess == Length::ZERO => low_box.unwrap_or(ascent + descent),
        LineSpacing::Auto(_) if excess > Length::ZERO && object_alone => baseline,
        LineSpacing::AtLeast(h) if excess <= Length::ZERO && h <= ascent + descent => {
            ascent + descent
        }
        LineSpacing::AtLeast(h)
            if excess > Length::ZERO && object_alone && h < ascent + descent + excess =>
        {
            baseline
        }
        LineSpacing::Exact(h) => h,
        _ => baseline + descent,
    }
}

/// The offset of the baseline from the top of a text line with automatic spacing. With single
/// spacing, when the line height rounds up, the baseline sits the rounded descent above the
/// exact bottom of the line. When it rounds down, [`Device::rounded_down_baseline`] places
/// it. With other spacing, and on a line that the paragraph's space after follows (`spaced`), the
/// baseline sits the rounded ascent below the top of the line.
pub(in crate::layout) fn text_baseline(
    device: &Device,
    (ascent, descent): (Length, Length),
    lines: i64,
    spaced: bool,
) -> Length {
    let single = ascent + descent;
    if lines != LINE || spaced {
        device.snap(ascent)
    } else if device.snap(single) > single {
        single - device.snap(descent)
    } else {
        device.rounded_down_baseline((ascent, descent), single, false)
    }
}

/// The paragraph's own space before above a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpaceBefore {
    /// The line is not the first line of a paragraph that sets its own space before.
    Absent,
    /// The first line of a paragraph with this own space before above it, more than 0.
    Held(Length),
    /// The first line of a paragraph that sets its own space before, this space as the
    /// paragraph started, which a new page left out, or which went above a drawing or a band
    /// that moved the line down; after a page break in a paragraph without text, the part of it
    /// that is larger than that paragraph's space after.
    Dropped(Length),
}

impl SpaceBefore {
    /// The space above a line of a paragraph: `before` of its own space before, which a new
    /// page or a drawing may have taken, on the first line of a paragraph whose own space
    /// before was `first` as it started, and 0 on its other lines.
    pub(in crate::layout) fn of(first: Length, before: Length) -> Self {
        if before > Length::ZERO {
            Self::Held(before)
        } else if first > Length::ZERO {
            Self::Dropped(first)
        } else {
            Self::Absent
        }
    }

    /// The space that the line's box holds.
    pub(in crate::layout) fn length(self) -> Length {
        match self {
            Self::Held(before) => before,
            Self::Absent | Self::Dropped(_) => Length::ZERO,
        }
    }

    /// Whether the line is the first line of a paragraph that sets its own space before.
    fn below_space(self) -> bool {
        self != Self::Absent
    }
}

/// Which way the page rounds a position of a line that lies exactly halfway between two device
/// units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum Ties {
    /// Down the page, as in the body.
    AwayFromTop,
    /// Down the page as in the body, in a table cell of the body whose text top starts its
    /// twips rest anew, except the top of a single line's box, which takes the dot of its place
    /// as one length (`Device::top_dot`): the cursor's twips rest does not decide it there.
    Cell,
    /// Up the page, as in a header, except where the device's quirk `HeaderHalves` gives
    /// another dot (`Device::header_dot`).
    TowardTop,
    /// Down the page as in the body, except a line's exact bottom from which the page rounds
    /// its baseline, which takes the dot that the device's quirk `FooterHalves` gives
    /// (`Device::footer_bottom_dot`): in a footer.
    Footer,
    /// Down the frame of a turned cell's text, whose places turn into places across the page,
    /// with no rule of whole twips: in a frame whose lines lie on the page's dots
    /// (`TurnedAcrossDots::PageDots`), so that a line's place across depends on the cell's side
    /// and not on where its row lies down the page.
    TurnedFrame,
}

/// Where the top of a line's box lies on its page, for the rounding of a top that lies exactly
/// half a dot past a whole dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum BoxTop {
    /// The body's top on the page: the body's first line on a page, or a line in a table row
    /// at the page's top.
    PageTop,
    /// Any other place, and every place outside the body.
    Lower,
}

/// Rounds a position on the page to the device, with a half to the side that `ties` says.
fn place(device: &Device, at: ExactPlace, ties: Ties) -> Length {
    if let Some(dot) = at.rested_dot(device) {
        return dot;
    }
    match ties {
        Ties::AwayFromTop | Ties::Cell | Ties::Footer | Ties::TurnedFrame => device.snap(at.at),
        // quirk: HeaderHalves::FixedPoint (src/quirks.rs)
        Ties::TowardTop => device.header_dot(at.at),
    }
}

/// Rounds the exact bottom of a line of single spacing, from which the page rounds its
/// baseline, to the device: as [`place`], except that in a footer the device's quirk
/// `FooterHalves` decides a bottom without a height rest that lies exactly half a dot past a
/// whole dot.
fn bottom_place(device: &Device, at: ExactPlace, ties: Ties) -> Length {
    match ties {
        Ties::Footer if at.rest == 0 => device.footer_bottom_dot(at.at),
        Ties::AwayFromTop | Ties::Cell | Ties::TowardTop | Ties::Footer | Ties::TurnedFrame => {
            place(device, at, ties)
        }
    }
}

/// Rounds the top of a line box of single spacing, whose height rounds down, to the device: as
/// [`place`], except that in the body and a footer, outside a turned cell's frame, a top that
/// lies exactly half a dot past a whole dot takes the dot that the device's quirk `TopHalves`
/// gives (`Device::top_dot`).
fn top_place(device: &Device, at: ExactPlace, ties: Ties) -> Length {
    if let Some(dot) = at.rested_dot(device) {
        return dot;
    }
    match ties {
        Ties::AwayFromTop | Ties::Cell | Ties::Footer => device.top_dot(at.at),
        Ties::TowardTop | Ties::TurnedFrame => place(device, at, ties),
    }
}

/// Rounds the top of a line box of multiple spacing, or of a box that holds its paragraph's
/// spaces where the descent goes above the extra spacing ([`boxes_spaces`]), to the device: as
/// [`top_place`] at the body's top on a page, and as [`place`] below it.
fn box_top_place(device: &Device, at: ExactPlace, ties: Ties, box_top: BoxTop) -> Length {
    match box_top {
        // quirk: TopHalves::FixedPoint (src/quirks.rs)
        BoxTop::PageTop => top_place(device, at, ties),
        BoxTop::Lower => place(device, at, ties),
    }
}

/// The dot of a table row's line whose top is at `top`, where the cursor's twips rest is
/// `rest`: the dot that the top of a line box takes there ([`box_top_place`]). A top that lies
/// exactly half a dot past a whole dot takes the dot on the side of its rest; without a rest,
/// at the body's top on a page (`box_top`) the dot that the device's quirk `TopHalves` gives,
/// and below it the nearest dot, a half down the page.
pub(in crate::layout) fn row_line_dot(
    device: &Device,
    top: Length,
    rest: Option<i64>,
    box_top: BoxTop,
) -> Length {
    // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
    let at = ExactPlace::carried(top, rest.unwrap_or(0));
    box_top_place(device, at, Ties::AwayFromTop, box_top)
}

/// Where the page puts the baseline of a line whose exact top is at `top`, with `space` of
/// its paragraph's own space before above it, outside tables and in table cells alike. The
/// first line's box holds that space when the rules of single spacing place the line. When
/// multiple spacing places it, the top of the box and the space before round each on their
/// own, and the baseline sits the rounded ascent below them; where the descent goes above the
/// extra spacing, the box holds the space too, as part of the ascent and the height that
/// [`descent_above_extra`] rounds, and so does the box of a last line that holds its
/// paragraph's space after ([`LineBox::after`]). The box of a line whose at-least minimum sets its height
/// holds that space as well: when the box's height rounds down, the line's bottom is the box's
/// rounded top plus its rounded height, and the baseline sits the line's rounded part below the
/// baseline above that bottom; otherwise [`exact_baseline`] places it. So does the box of an
/// exact line on a device whose quirk `ExactBaseline` is `BoxForms`: when the box's height
/// rounds down, the baseline sits below the box's rounded top as
/// [`Device::rounded_down_baseline`] says for a single line, with the line's baseline four fifths
/// down; otherwise
/// [`exact_baseline`] places it. A position that lies halfway between two device dots rounds as
/// `ties` says, except the top of a box of multiple spacing, or of one that holds its spaces,
/// at the body's top on a page (`box_top`), which rounds as [`box_top_place`] says. `rest` is the height rest of `top`
/// (the layout's cursor), which gives the dot of a place that lies exactly half a dot past a
/// whole dot when it is not 0 (`ExactPlace`), and `twips` its twips rest, where every length
/// above `top` is whole twips ([`twips_rest`]), which the place adds to that rest. The top of a
/// single line's box lies above the space before that the box holds, and adds the rest at that
/// top. Gives the baseline and the form that placed it.
fn boxed_baseline_and_form(
    device: &Device,
    (top, space): (Length, SpaceBefore),
    size: &LineBox,
    (ties, box_top): (Ties, BoxTop),
    (rest, twips): (i64, Option<i64>),
) -> (Length, BaselineForm) {
    let space = boxed_space(device, space, box_top);
    let before = space.length();
    let boxed = before + size.height;
    // The twips rest of a long sum can reach past a half-EMU, so the top carries it.
    let exact_top = top;
    let top = ExactPlace::carried(exact_top, rest + twips.unwrap_or(0));
    let own = bottom_rest(size, twips);
    let found = own_box_baseline(
        device,
        (exact_top, top, space),
        size,
        ties,
        (rest, twips, own),
    )
    .or_else(|| bottom_room_baseline(device, (top, before), size, ties))
    .or_else(|| low_room_baseline(device, (top, before), size, ties))
    .or_else(|| dots_box_baseline(device, (top, before), size, (ties, box_top)));
    if let Some(found) = found {
        found
    } else if boxes_spaces(device, before, size) {
        // quirk: MultipleBaseline::DescentAboveExtra (src/quirks.rs)
        // quirk: AtLeastSpaceAfter::Held (src/quirks.rs)
        let ascent = held_ascent(size);
        let height = before + size.text_height + size.after;
        let descent = descent_part(device, (before + ascent, size.descent), height);
        // The box's top rounds as a box of multiple spacing does at the body's top on a page.
        let held = ExactPlace::carried(
            exact_top,
            rest + box_twips(device, twips, before).unwrap_or(0),
        );
        let at = box_top_place(device, held - before, ties, box_top)
            + device.held_baseline(held_ascent_part(device, before, size), descent);
        (at, BaselineForm::HeldSpaces)
    } else if size.from_bottom == FromBottom::AtLeast && device.snap(boxed) < boxed {
        let at = place(device, top - before, ties) + device.snap(boxed)
            - device.snap(size.height - size.baseline);
        (at, BaselineForm::AtLeastBox)
    } else if size.from_bottom.exact()
        && let Some(offset) = device.exact_box_baseline(
            before,
            (size.height, size.baseline, exact_below(device, size)),
            (twips_rest(device, before), twips_rest(device, size.height)),
            space.below_space(),
        )
    {
        let at = place(device, top - before, ties) + offset;
        (at, BaselineForm::ExactBox)
    } else if size.from_bottom != FromBottom::No {
        bottom_baseline_and_form(device, top, (size, own), ties)
    } else if size.multiple && before > Length::ZERO {
        let at = box_top_place(device, top - before, ties, box_top)
            + device.snap(before)
            + device.snap(size.baseline);
        (at, BaselineForm::SpaceAndAscent)
    } else if device.snap(size.baseline) == size.baseline {
        // A baseline whole dots below the top rounds with the top, on every line that comes
        // here: of multiple spacing, beside a taller object, or with its space after outside
        // its box.
        let at = box_top_place(device, top, ties, box_top) + size.baseline;
        (at, BaselineForm::WholeDotsBelowTop)
    } else {
        rounded_baseline_and_form(device, top, size, ties)
    }
}

/// The baseline and its form of a line whose baseline lies whole dots below the top of its box
/// ([`LineBox::dots_baseline`]), a line whose tallest item is a lowered picture or one beside a
/// taller inline object that the rules of a single line's box do not place, with its space
/// `before` above it: below the rounded top of its box, which holds that space, as
/// [`WholeDots`] says. `None` for another line.
fn dots_box_baseline(
    device: &Device,
    (top, before): (ExactPlace, Length),
    size: &LineBox,
    (ties, box_top): (Ties, BoxTop),
) -> Option<(Length, BaselineForm)> {
    let offset = match size.dots_baseline? {
        // quirk: LoweredPictureAscent::WholeDots (src/quirks.rs)
        WholeDots::Offset(offset) => device.snap(before) + offset,
        // quirk: TallObjectAscent::HeldSpaces (src/quirks.rs)
        WholeDots::Held(ascent) => {
            let height = before + size.height + size.after;
            let descent = descent_part(device, (before + size.baseline, size.descent), height);
            device.held_baseline(device.ascent_part(before, ascent), descent)
        }
    };
    let at = box_top_place(device, top - before, ties, box_top) + offset;
    Some((at, BaselineForm::WholeDotsBelowTop))
}

/// The baseline and its form of an exact line whose box holds a bottom border's room
/// (`size.after`) as well as the room `before` above the line, with the box's exact top `before`
/// above `top`: [`Device::centred_room_baseline`] places it below the box's rounded top. `None`
/// for another line.
fn bottom_room_baseline(
    device: &Device,
    (top, before): (ExactPlace, Length),
    size: &LineBox,
    ties: Ties,
) -> Option<(Length, BaselineForm)> {
    if !size.from_bottom.exact() || size.after <= Length::ZERO {
        return None;
    }
    // quirk: BorderSpace::Held (src/quirks.rs)
    let offset = device.centred_room_baseline((before, size.after), (size.height, size.baseline));
    Some((
        place(device, top - before, ties) + offset,
        BaselineForm::ExactBox,
    ))
}

/// The baseline and its form of a line below single spacing whose box holds its paragraph's
/// border rooms or its space after, with the box's exact top `before` (with the top border's
/// room) above the line's top `top`. With a bottom room (`size.after`, the bottom border's room
/// and the space after that the box holds), the baseline lies below the box's rounded top by
/// the larger of the rounded space above the line plus the rounded offset of the baseline, and
/// the rounded box less the rounded bottom room and the rounded part of the line below the
/// baseline. With a top room alone, the box's bottom lies at the higher of its exact bottom
/// rounded and its rounded top plus its rounded height, and the baseline the rounded part of the
/// line below the baseline above it. `None` for another line.
fn low_room_baseline(
    device: &Device,
    (top, before): (ExactPlace, Length),
    size: &LineBox,
    ties: Ties,
) -> Option<(Length, BaselineForm)> {
    if !size.low_multiple() || (size.after <= Length::ZERO && size.top_room <= Length::ZERO) {
        return None;
    }
    // quirk: BorderSpace::Held (src/quirks.rs)
    if size.after <= Length::ZERO {
        let bottom = place(device, top + size.height, ties)
            .min(place(device, top - before, ties) + device.snap(before + size.height));
        let at = bottom - device.snap(size.height - size.baseline);
        return Some((at, BaselineForm::HeldSpaces));
    }
    let ascent = device.snap(before) + device.snap(size.baseline);
    let descent = |after: Length| {
        device.snap(before + size.height + after)
            - device.snap(after)
            - device.snap(size.height - size.baseline)
    };
    // The room down to the frame's bottom, where the box reaches that far below the line.
    let reach = size
        .reach
        .map(|reach| reach - (top.at + size.height))
        .filter(|&room| room > size.after)
        .map(descent);
    // quirk: BorderRoomBaseline::WithinOneDot (src/quirks.rs)
    let offset = device.border_room_baseline(ascent, (descent(size.after), reach));
    let at = place(device, top - before, ties) + offset;
    Some((at, BaselineForm::HeldSpaces))
}

/// The baseline and its form of a line that takes its own box at the exact place `exact_top`
/// (`top` with the cursor's rest carried) below the space before `space`: a single line's box
/// ([`rested_boxed_baseline`]), or the steps of a line grid whose top rounds as the line's
/// `grid_place` says, whatever rest the cursor carries. `rest` and `twips` are the cursor's height
/// and twips rests, and `own` the line's own rest below its bottom ([`bottom_rest`]). `None` for
/// another line.
fn own_box_baseline(
    device: &Device,
    (exact_top, top, space): (Length, ExactPlace, SpaceBefore),
    size: &LineBox,
    ties: Ties,
    (rest, twips, own): (i64, Option<i64>, i64),
) -> Option<(Length, BaselineForm)> {
    if let Some((ascent, descent)) = size.single {
        let box_size = (ascent, descent, own);
        let held = ExactPlace::carried(
            exact_top,
            rest + box_twips(device, twips, space.length()).unwrap_or(0),
        );
        let box_top = single_box_top(ties, (exact_top, rest), held);
        return Some(rested_boxed_baseline(
            device,
            (top, box_top, space),
            box_size,
            ties,
        ));
    }
    // quirk: GridSingleLine::PartsRounded (src/quirks.rs)
    size.grid_place.map(|grid| {
        let at = steps_top(device, (exact_top, top, space.length()), twips, grid);
        (at + size.baseline, BaselineForm::GridSteps)
    })
}

/// The dot of the top of a line's steps on a line grid at the exact place `exact_top`, which
/// `top` holds with the cursor's height and twips rests carried, below its paragraph's own
/// space before `before`, where the cursor's twips rest is `twips`, and from which its baseline
/// lies whole dots down. With a twips rest under [`GridTies::FixedPointSum`], the top of the
/// line's box, above that space, takes the dot nearest to the sum there (the line's rest less
/// the space's), at half a dot the one on the side of its rest and without a rest a half down
/// the page, and the steps start the dots of the space with the lower of the line's steps part
/// and its bottom part below it ([`spaced_dots`]). Otherwise the nearest dot of the exact place,
/// a half as the pitch says. A single line that has its steps parts ([`StepsParts`]) takes the
/// higher of that dot and its place from the bottom of its steps: the nearest dot of `top` and
/// its bottom part, a half down the page.
fn steps_top(
    device: &Device,
    (exact_top, top, before): (Length, ExactPlace, Length),
    twips: Option<i64>,
    grid: GridPlace,
) -> Length {
    let from_top = match grid.ties {
        // quirk: GridStepsTop::FixedPointSum (src/quirks.rs)
        GridTies::FixedPointSum(_) if twips.is_some() => {
            // The cursor holds a twips rest only below lengths of whole twips, the space among
            // them.
            let space = twips_rest(device, before).unwrap_or(0);
            let box_top = ExactPlace::carried(top.at - before, top.rest - space);
            let part = grid.parts.map(|parts| parts.top.min(parts.bottom));
            box_top.summed_dot(device) + spaced_dots(device, (before, space), part)
        }
        GridTies::Pitch(pitch) | GridTies::FixedPointSum(pitch) => {
            device.dots(device.count(exact_top, pitch))
        }
    };
    match grid.parts {
        Some(parts) => {
            let exact = i128::from(top.at.units()) * i128::from(REST_PARTS) + i128::from(top.rest);
            let from_bottom =
                device.dots(nearest_dots(device, exact * 2 + i128::from(parts.bottom)));
            from_top.min(from_bottom)
        }
        None => from_top,
    }
}

/// The whole dots below the dot of a grid line's box top at which its steps start, below its
/// paragraph's own space before `before` of the twips rest `space`, for a line of the steps
/// part `part` ([`StepsParts`]): the nearest dot of the sum of the space, as the device
/// enters it, and that part, a half down the page, so that the baseline lies at the dot of the
/// space and its exact place in the steps. Without a steps part, the space alone in whole
/// dots, a half up the page.
fn spaced_dots(device: &Device, (before, space): (Length, i64), part: Option<i64>) -> Length {
    let Some(part) = part else {
        return device.dots(device.count(before, Rounding::HalfDown));
    };
    let entered = i128::from(before.units()) * i128::from(REST_PARTS) + i128::from(space);
    device.dots(nearest_dots(device, entered * 2 + i128::from(part)))
}

/// The steps parts ([`StepsParts`]) of a line of the spacing `rule` on a line grid of `pitch`
/// whose steps of the height `grown` the device rounds to `whole` dots, with its single height
/// `height` and its height rest `rest`, its rounded part above the baseline `above`, its rounded
/// parts `parts` and its baseline `baseline` whole dots below the steps' top, under
/// [`GridTies::FixedPointSum`] where the device enters the steps in whole parts of a point as the
/// grid enters them ([`grid_twips`]): whole steps, and the steps of a line of multiple spacing
/// that its spacing sets, such as those of a line of 1.5 lines. A line of multiple spacing gives
/// its text as its single height. Centered in its steps, the line's top lies half of what the
/// steps add to its single height below their top, and its bottom one single height lower.
/// Where its whole dots, from the nearest dot of that top, a half down the page, end an even
/// number of dots from the first whole dot at or below that bottom, the steps part is the one by
/// which its centered place, `above` below that top, lies past its nearest dot, a half down the
/// page; where an odd number, the one by which the steps' exact height lies past their `whole`
/// dots. The bottom part is the steps' exact height less the line's whole dots below its
/// baseline and less `baseline`. `None` for other ties and for steps of another height.
fn steps_parts(
    device: &Device,
    (pitch, rule, grown, whole): (Length, LineSpacing, Length, i64),
    (height, rest): (Length, i64),
    (above, parts, baseline): (Length, Length, Length),
    ties: GridTies,
) -> Option<StepsParts> {
    // quirk: GridStepsTop::FixedPointSum (src/quirks.rs)
    let GridTies::FixedPointSum(_) = ties else {
        return None;
    };
    let steps_rest = grid_twips(device, (Some(pitch), rule), grown)?;
    let in_parts = |length: Length| i128::from(length.units()) * i128::from(STEPS_PARTS);
    let steps = in_parts(grown) + i128::from(steps_rest) * 2;
    let single = in_parts(height) + i128::from(rest) * 2;
    // Both lengths are whole halves of STEPS_PARTS, so half of their difference is whole.
    let centered_top = (steps - single) / 2;
    let ends = nearest_dots(device, centered_top) + device.count(parts, Rounding::HalfUp)
        - ceiling_dots(device, centered_top + single);
    let past = if ends % 2 == 0 {
        let centered = in_parts(above) + centered_top;
        centered - in_parts(device.dots(nearest_dots(device, centered)))
    } else {
        steps - in_parts(device.dots(whole))
    };
    let bottom = steps - in_parts(parts - above) - in_parts(baseline);
    Some(StepsParts {
        top: i64::try_from(past).ok()?,
        bottom: i64::try_from(bottom).ok()?,
    })
}

/// The nearest whole dot of the place `place`, in 1/[`STEPS_PARTS`] of a half-EMU, a half down
/// the page.
fn nearest_dots(device: &Device, place: i128) -> i64 {
    let parts = i128::from(STEPS_PARTS);
    let at = div_round_i128(place, parts);
    let exact = ExactPlace {
        at: Length::from_units(saturated(at)),
        rest: saturated((place - at * parts).signum()),
    };
    device.count(exact.summed_dot(device), Rounding::HalfUp)
}

/// The first whole dot at or below the place `place`, in 1/[`STEPS_PARTS`] of a half-EMU, on a
/// device whose dot is whole half-EMUs.
fn ceiling_dots(device: &Device, place: i128) -> i64 {
    let parts = i128::from(STEPS_PARTS);
    let units = place.div_euclid(parts) + i128::from(place.rem_euclid(parts) > 0);
    device.count(Length::from_units(saturated(units)), Rounding::Up)
}

/// The baseline of a line at the exact place `top` that no box form of
/// [`boxed_baseline_and_form`] places: a line below single spacing from the dot of its box
/// that [`Device::low_multiple_baseline`] gives, where it gives one, and otherwise the exact
/// baseline, rounded once. Gives the baseline and the form that placed it.
fn rounded_baseline_and_form(
    device: &Device,
    top: ExactPlace,
    size: &LineBox,
    ties: Ties,
) -> (Length, BaselineForm) {
    if size.low_multiple()
        && let Some(low) = device.low_multiple_baseline(size.height, size.baseline)
    {
        let at = match low {
            LowBaseline::BelowTop(offset) => place(device, top, ties) + offset,
            LowBaseline::AboveBottom(offset) => place(device, top + size.height, ties) - offset,
        };
        (at, BaselineForm::HeightFraction)
    } else {
        (
            place(device, top + size.baseline, ties),
            BaselineForm::Baseline,
        )
    }
}

/// Places the baseline of a short non-underlined inline object standing alone on its line
/// ([`Layout::object_alone_baseline`]) at `offset` below `top`.
pub(in crate::layout) fn placed_object_baseline(
    device: &Device,
    top: Length,
    offset: Length,
    (ties, box_top): (Ties, BoxTop),
    (rest, twips): (i64, Option<i64>),
) -> (Length, BaselineForm) {
    let top = ExactPlace::carried(top, rest + twips.unwrap_or(0));
    if device.snap(offset) == offset {
        (
            box_top_place(device, top, ties, box_top) + offset,
            BaselineForm::WholeDotsBelowTop,
        )
    } else {
        (place(device, top + offset, ties), BaselineForm::Baseline)
    }
}

/// Where the page puts the baseline of a line, as [`boxed_baseline_and_form`] says, except a
/// centered line of multiple spacing whose box carries its face, which [`centered_baseline`]
/// places. Gives the baseline and the form that placed it.
pub(in crate::layout) fn placed_baseline_and_form(
    device: &Device,
    at: (Length, SpaceBefore),
    size: &LineBox,
    rounding: (Ties, BoxTop),
    rests: (i64, Option<i64>),
) -> (Length, BaselineForm) {
    centered_baseline(device, at, size, rounding, rests).map_or_else(
        || boxed_baseline_and_form(device, at, size, rounding, rests),
        |at| (at, BaselineForm::CenteredMiddle),
    )
}

/// The baseline of a centered line of multiple spacing whose box carries its face
/// (`LineBox::centered`, `CenteredMultiple::MiddleRounded`), with the place, the space before
/// and the rounding of [`boxed_baseline_and_form`]: the middle of the face's win line goes
/// where the box of a line that holds its spaces puts the baseline with the line's ascent less
/// the middle in place of the ascent, or, where that is lower, with half the win line in place
/// of the descent, and the baseline lies half the face's pixel line below it. `None` for
/// another line.
fn centered_baseline(
    device: &Device,
    (exact_top, space): (Length, SpaceBefore),
    size: &LineBox,
    (ties, box_top): (Ties, BoxTop),
    (rest, twips): (i64, Option<i64>),
) -> Option<Length> {
    // quirk: CenteredMultiple::MiddleRounded (src/quirks.rs)
    let face = size
        .centered
        .filter(|_| size.text_height >= size.ascent + size.descent)?;
    let top = ExactPlace::carried(exact_top, rest + twips.unwrap_or(0));
    if let Some(grid) = size.grid_place {
        // The middle of a centered line takes the space in whole dots alone, without its steps
        // parts.
        let grid = GridPlace {
            parts: None,
            ..grid
        };
        let at = steps_top(device, (exact_top, top, space.length()), twips, grid);
        return Some(at + device.snap(size.baseline - face.middle) + face.pixels);
    }
    let before = boxed_space(device, space, box_top).length();
    let middle_at = if size.single.is_some() {
        centered_single_middle(
            device,
            (exact_top, top, space),
            size,
            face,
            ties,
            (rest, twips),
        )
    } else if !size.multiple {
        centered_at_least_middle(device, (top, before), size, face, (ties, box_top), twips)
    } else {
        let height = before + size.text_height + size.after;
        let from_top = device.ascent_part(before, size.ascent - face.middle);
        let from_bottom = device.snap(height)
            - device.snap(height - (before + size.ascent + size.descent))
            - device.snap(face.half);
        box_top_place(device, top - before, ties, box_top) + from_top.max(from_bottom)
    };
    Some(middle_at + face.pixels)
}

/// The rounded middle of a single-spaced centered line, mirroring [`rested_boxed_baseline`].
fn centered_single_middle(
    device: &Device,
    (exact_top, top, space): (Length, ExactPlace, SpaceBefore),
    size: &LineBox,
    face: crate::layout::line::centered::CenteredFace,
    ties: Ties,
    (rest, twips): (i64, Option<i64>),
) -> Length {
    let before = space.length();
    let single = size.ascent + size.descent;
    let height = before + single;
    if device.snap(height) > height {
        let bottom = ExactPlace::carried(top.at + single, top.rest + bottom_rest(size, twips));
        bottom_place(device, bottom, ties) - device.snap(face.half)
    } else {
        let held = ExactPlace::carried(
            exact_top,
            rest + box_twips(device, twips, before).unwrap_or(0),
        );
        let single_top = single_box_top(ties, (exact_top, rest), held);
        top_place(device, single_top - before, ties)
            + device.rounded_down_baseline(
                (before + size.ascent - face.middle, face.half),
                height,
                space.below_space(),
            )
    }
}

/// The rounded middle of an at-least-spaced centered line, mirroring [`boxed_baseline_and_form`].
fn centered_at_least_middle(
    device: &Device,
    (top, before): (ExactPlace, Length),
    size: &LineBox,
    face: crate::layout::line::centered::CenteredFace,
    (ties, box_top): (Ties, BoxTop),
    twips: Option<i64>,
) -> Length {
    let boxed = before + size.height;
    if size.from_bottom == FromBottom::AtLeast && device.snap(boxed) < boxed {
        let from_top = device.ascent_part(before, size.baseline - face.middle);
        let from_bottom = device.snap(boxed) - device.snap(face.half);
        box_top_place(device, top - before, ties, box_top) + from_top.max(from_bottom)
    } else if size.from_bottom != FromBottom::No {
        let bottom = ExactPlace::carried(top.at + size.height, top.rest + bottom_rest(size, twips));
        bottom_place(device, bottom, ties) - device.snap(face.half)
    } else {
        box_top_place(device, top - before, ties, box_top)
            + device.ascent_part(before, size.baseline - face.middle)
    }
}

/// The baseline that [`placed_baseline_and_form`] gives, without its form.
pub(in crate::layout) fn placed_baseline(
    device: &Device,
    at: (Length, SpaceBefore),
    size: &LineBox,
    rounding: (Ties, BoxTop),
    rests: (i64, Option<i64>),
) -> Length {
    placed_baseline_and_form(device, at, size, rounding, rests).0
}

/// The space before that the box of a line holds for the rounding of its baseline: at the body's
/// top on its page (`box_top`), under `DroppedSpaceBox::HeldAbove`, the paragraph's own space
/// before that a natural break dropped (`SpaceBefore::Dropped`), above the page's top; else
/// `space`. The line's top stays where it is.
fn boxed_space(device: &Device, space: SpaceBefore, box_top: BoxTop) -> SpaceBefore {
    match (space, box_top) {
        (SpaceBefore::Dropped(dropped), BoxTop::PageTop) => device
            .held_dropped_space(dropped)
            .map_or(space, SpaceBefore::Held),
        _ => space,
    }
}

/// The twips rest of the top of a line's box that holds `before` of its paragraph's space
/// before, from the twips rest `twips` at the line's top: the box's top lies above that space,
/// so its rest is the line's less the space's. `None` where the line's top has no twips rest or
/// the space is no length of whole twips.
fn box_twips(device: &Device, twips: Option<i64>, before: Length) -> Option<i64> {
    // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
    twips
        .zip(twips_rest(device, before))
        .map(|(at, space)| at - space)
}

/// The ascent of a line in a box that holds spaces: on a line whose at-least minimum sets its
/// height, whose extra lies above its text, the offset of its exact baseline below its top;
/// otherwise its text's ascent, whose extra lies below the text.
fn held_ascent(size: &LineBox) -> Length {
    if size.from_bottom == FromBottom::AtLeast {
        size.baseline
    } else {
        size.ascent
    }
}

/// The ascent part of a line whose box holds spaces: its space before `before` and the offset
/// of its baseline below its top, rounded as [`Device::ascent_part`] rounds them. On a line whose
/// at-least minimum sets its height, the extra space above the text takes the place of the
/// offset there, and the text's ascent rounds on its own below it. The room of a top border
/// that the space holds ([`LineBox::top_room`]) is the rounded room and line less the rounded
/// line, as if the line's bottom rounded first.
fn held_ascent_part(device: &Device, before: Length, size: &LineBox) -> Length {
    if size.from_bottom == FromBottom::AtLeast {
        // quirk: AtLeastSpaceAfter::Held (src/quirks.rs)
        let room = size.top_room.min(before);
        device.ascent_part(before - room, size.baseline - size.ascent)
            + device.snap(room + size.height)
            - device.snap(size.height)
            + device.snap(size.ascent)
    } else {
        device.ascent_part(before, size.ascent)
    }
}

/// Whether the box of a line holds its paragraph's space before, `before` on its first line
/// of multiple spacing, or the space after that it holds ([`LineBox::after`]), where the
/// descent goes above the extra spacing; a line whose at-least minimum sets its height holds
/// spaces only with a space after, which [`Device::held_after`] gives it under its own quirk.
fn boxes_spaces(device: &Device, before: Length, size: &LineBox) -> bool {
    if size.from_bottom == FromBottom::AtLeast {
        // quirk: AtLeastSpaceAfter::Held (src/quirks.rs)
        return size.after > Length::ZERO;
    }
    (size.multiple && before > Length::ZERO || size.after > Length::ZERO)
        && device
            .descent_above_extra(|| size.text_height >= size.ascent + size.descent)
            .unwrap_or(false)
}

/// Where the page puts the baseline of a line of exact height, or of one whose at-least
/// minimum sets its height, whose exact top is at `top`, with its `height`, the rounded part of
/// the line below its baseline (`below`, [`exact_below`]) and its height rest (`rest`): the
/// page rounds the line's bottom, with the line's own height rest, to the device, and the
/// baseline sits `below` above it.
fn exact_baseline(
    device: &Device,
    top: ExactPlace,
    (height, below, rest): (Length, Length, i64),
    ties: Ties,
) -> Length {
    let bottom = ExactPlace::carried(top.at + height, top.rest + rest);
    place(device, bottom, ties) - below
}

/// The baseline of a line at the exact place `top` that the page places up from its bottom, with
/// its height rest `own`, and the form that placed it: [`spaced_exact_baseline`] for a line of
/// [`FromBottom::ExactSpaced`], and [`exact_baseline`] otherwise.
fn bottom_baseline_and_form(
    device: &Device,
    top: ExactPlace,
    (size, own): (&LineBox, i64),
    ties: Ties,
) -> (Length, BaselineForm) {
    let below = exact_below(device, size);
    if size.from_bottom == FromBottom::ExactSpaced {
        // quirk: ExactSpacedBottom::PartsRounded (src/quirks.rs)
        let at = spaced_exact_baseline(device, top, (size.height, below), ties);
        (at, BaselineForm::SpacedBottom)
    } else {
        let at = exact_baseline(device, top, (size.height, below, own), ties);
        (at, BaselineForm::Bottom)
    }
}

/// Where the page puts the baseline of a line of exact height that ends its paragraph, with the
/// space after following it, whose exact top is at `top`, with its `height` and the rounded
/// part of the line below its baseline (`below`, [`exact_below`]): the page rounds the line's
/// top and its height each on their own, and the baseline sits `below` above their sum.
fn spaced_exact_baseline(
    device: &Device,
    top: ExactPlace,
    (height, below): (Length, Length),
    ties: Ties,
) -> Length {
    place(device, top, ties) + device.snap(height) - below
}

/// The rounded part below the baseline of a line that [`exact_baseline`] places, as
/// [`Device::exact_below`] rounds it, with the rest of [`entered_below_rest`] for a line of exact
/// spacing of whole twips.
fn exact_below(device: &Device, size: &LineBox) -> Length {
    let below = size.height - size.baseline;
    let entered = size
        .twips
        .filter(|_| size.from_bottom.exact())
        .map(|rest| entered_below_rest(size.height, below, rest));
    device.exact_below(below, entered)
}

/// The rest of the part `below` the baseline of a line of exact spacing of the height `height`,
/// whose twips rest is `rest` ([`twips_rest`]): how far that part's share of the entered height,
/// in whole parts of `params::HEIGHT_PARTS_PER_POINT` of a point, rounded down, lies past
/// `below`, in 1/[`REST_PARTS`] of a half-EMU.
fn entered_below_rest(height: Length, below: Length, rest: i64) -> i64 {
    let (part, whole) = params::EXACT_BASELINE;
    let entered = height.units() * REST_PARTS + rest;
    let parts = (entered * (whole - part)).div_euclid(whole * REST_PER_PART);
    parts * REST_PER_PART - below.units() * REST_PARTS
}

/// The place from which the box of a single line whose exact top is `exact_top`, with the
/// height rest `rest`, rounds its top: in a table cell of the body whose text top starts its
/// twips rest anew that place with its height rest only, and elsewhere `held`, which holds the
/// twips rest at the box's top too.
fn single_box_top(ties: Ties, (exact_top, rest): (Length, i64), held: ExactPlace) -> ExactPlace {
    match ties {
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        Ties::Cell => ExactPlace::carried(exact_top, rest),
        Ties::AwayFromTop | Ties::TowardTop | Ties::Footer | Ties::TurnedFrame => held,
    }
}

/// [`rested_boxed_baseline`] for a top without a height rest, as the tests place lines.
#[cfg(test)]
pub(in crate::layout) fn boxed_baseline(
    device: &Device,
    (top, space): (Length, SpaceBefore),
    (ascent, descent): (Length, Length),
    ties: Ties,
) -> Length {
    let top = ExactPlace { at: top, rest: 0 };
    rested_boxed_baseline(device, (top, top, space), (ascent, descent, 0), ties).0
}

/// Where the page puts the baseline of a line that the rules of single spacing place, whose
/// exact top is at `top`, with `space` of its paragraph's own space before above it on the
/// first line. The line's box holds that space: when the box's height rounds up, the baseline
/// sits the rounded descent above the exact bottom. When it rounds down, the baseline sits
/// below the box's rounded top as [`Device::rounded_down_baseline`] says for a first line of a
/// paragraph that sets space before, even where the box holds none of it, and that top rounds
/// as [`top_place`] says. Without space before, these are the rules of [`text_baseline`]. A
/// height rest of the top gives the dot of a place on half a dot ([`ExactPlace`]), and the
/// exact bottom also holds `rest`, the line's own height rest ([`LineBox::rest`]). The box's
/// rounded top takes the rests of `box_top`, the same place as `top` with the rests that
/// decide its half. Gives the baseline and the form that placed it.
fn rested_boxed_baseline(
    device: &Device,
    (top, box_top, space): (ExactPlace, ExactPlace, SpaceBefore),
    (ascent, descent, rest): (Length, Length, i64),
    ties: Ties,
) -> (Length, BaselineForm) {
    let before = space.length();
    let single = ascent + descent;
    let height = before + single;
    if device.snap(height) > height {
        let bottom = ExactPlace::carried(top.at + single, top.rest + rest);
        // The rounded descent is whole dots, so the bottom rounds first.
        let at = bottom_place(device, bottom, ties) - device.snap(descent);
        (at, BaselineForm::SingleBottom)
    } else {
        let at = top_place(device, box_top - before, ties)
            + device.rounded_down_baseline((before + ascent, descent), height, space.below_space());
        (at, BaselineForm::SingleTop)
    }
}

/// The height of a line of the multiple spacing `n` that holds text beside an object taller
/// than the text's single line, with the baseline `baseline` below its top: down to the
/// baseline, the descent of the text, and the part of the spacing above single spacing.
pub(in crate::layout) fn text_below_object(
    n: i64,
    (ascent, descent): (Length, Length),
    baseline: Length,
) -> Length {
    let single = ascent + descent;
    baseline + descent + times_lines(single, n) - single
}

/// The offset of the baseline from the top of a text line with multiple spacing `n`, below a
/// list label that rises `rise` above the text. Below single spacing, the spacing scales the
/// text's ascent as it scales its line, so that the line loses height above and below its text
/// in the ratio of its ascent and descent, and the page rounds the baseline together with the
/// line's top. Above single spacing, the device's variant of the quirk `MultipleBaseline`
/// places it. At single spacing, and above it with `MultipleBaseline::RoundedAscent`,
/// [`text_baseline`] places it.
fn multiple_baseline(
    device: &Device,
    (ascent, descent): (Length, Length),
    (rise, n): (Length, i64),
    spaced: bool,
) -> Length {
    if n < LINE {
        return rise + times_lines(ascent - rise, n);
    }
    let above_extra = || {
        let height = times_lines(ascent + descent - rise, n) + rise;
        descent_above_extra(device, (ascent, descent), height)
    };
    (n > LINE)
        .then(|| device.descent_above_extra(above_extra))
        .flatten()
        .unwrap_or_else(|| text_baseline(device, (ascent, descent), n, spaced))
}

/// The offset of the baseline from the top of a box of `height` above single spacing, whose
/// text has `ascent` and `descent`, when the descent goes above the extra spacing: the rounded
/// height less the rounded part above single spacing, which goes below the text, less the
/// rounded descent, but no less than the rounded ascent. On the first line of a paragraph with
/// space before, the box holds the space, which `ascent` and `height` then include.
fn descent_above_extra(
    device: &Device,
    (ascent, descent): (Length, Length),
    height: Length,
) -> Length {
    device.held_baseline(
        device.snap(ascent),
        descent_part(device, (ascent, descent), height),
    )
}

/// The descent part of [`descent_above_extra`]: the line's rounded height less the rounded part
/// of it below its single line, less the rounded descent.
fn descent_part(device: &Device, (ascent, descent): (Length, Length), height: Length) -> Length {
    device.snap(height) - device.snap(height - (ascent + descent)) - device.snap(descent)
}

/// The height of a line and the offset of its baseline from the top of the line, from the
/// line's ascent and descent and the rise of a list label above the text's ascent, with the
/// shift room of raised and lowered runs that comes once ([`Layout::room_once`]). `excess` is
/// how much an inline object is taller than the single line of the text, and `spaced` tells
/// whether the paragraph's space after follows the line. Multiple line spacing scales neither
/// the rise nor the excess.
pub(in crate::layout) fn line_box(
    device: &Device,
    (ascent, descent, rise): (Length, Length, Length),
    rule: LineSpacing,
    (excess, spaced): (Length, bool),
) -> (Length, Length) {
    let single = ascent + descent;
    match rule {
        // Multiple spacing scales the text's single line, and the part of a list label that
        // rises above the text comes on top unscaled.
        LineSpacing::Auto(n) if rise > Length::ZERO && excess <= Length::ZERO => {
            let text = ascent - rise;
            (
                times_lines(text + descent, n) + rise,
                multiple_baseline(device, (ascent, descent), (rise, n), spaced),
            )
        }
        // A taller object stands on the baseline with its top at the line top.
        LineSpacing::Auto(n) if excess > Length::ZERO => {
            (times_lines(single, n) + excess, ascent + excess + descent)
        }
        LineSpacing::Auto(n) => (
            times_lines(single, n),
            multiple_baseline(device, (ascent, descent), (Length::ZERO, n), spaced),
        ),
        // An exact height puts the baseline at four fifths of the line, whatever the font.
        LineSpacing::Exact(h) => {
            let (part, whole) = params::EXACT_BASELINE;
            (h, (h * part).div_round(whole))
        }
        // A minimum below the single line leaves a single line.
        LineSpacing::AtLeast(h) if excess <= Length::ZERO && h <= single => line_box(
            device,
            (ascent, descent, rise),
            LineSpacing::Auto(LINE),
            (excess, spaced),
        ),
        // A taller object than the minimum also has its top at the line top.
        LineSpacing::AtLeast(h) if excess > Length::ZERO && h < single + excess => {
            (single + excess, single + excess)
        }
        LineSpacing::AtLeast(h) => {
            let height = h.max(single + excess);
            (height, height - descent)
        }
    }
}

/// The room that the parts of fractions need below the descent of a line's text, `drop`, which
/// comes below a line of automatic spacing once, unscaled by multiple spacing, unless a taller
/// object sizes the line.
pub(in crate::layout) fn below_text(rule: LineSpacing, excess: Length, drop: Length) -> Length {
    if matches!(rule, LineSpacing::Auto(_)) && excess <= Length::ZERO {
        drop
    } else {
        Length::ZERO
    }
}

/// Places an object-alone line of height `ascent + descent` on a document line grid of `pitch`,
/// centering the object box inside whole grid steps (or multiplied pitch for `Auto(n)` with
/// `n != 240`, or placing any excess above the grid-padded box for `AtLeast(min)`).
fn on_grid_object_alone(
    rule: LineSpacing,
    pitch: Length,
    (ascent, descent): (Length, Length),
    (height, baseline): (Length, Length),
) -> (Length, Length, Option<GridPlace>) {
    let total = ascent + descent;
    let steps = ((total.units() + pitch.units() - 1) / pitch.units()).max(1);
    let steps_h = pitch * steps;
    match rule {
        LineSpacing::Auto(n) => {
            let grown = if n == LINE {
                steps_h
            } else {
                times_lines(pitch, n).max(steps_h)
            };
            (grown, ascent + (grown - total).div_toward_zero(2), None)
        }
        LineSpacing::AtLeast(min) => {
            let grid_base = ascent + (steps_h - total).div_toward_zero(2);
            if min <= steps_h {
                (steps_h, grid_base, None)
            } else {
                (min, min - (steps_h - grid_base), None)
            }
        }
        LineSpacing::Exact(_) => (height, baseline, None),
    }
}

/// Places a lowered inline object's depth inside the run's single line on an object-alone line
/// sized by the object's run (`ObjectLineMultiple::ObjectRun`), keeping the single line height
/// unchanged up to the run's own line height.
fn shift_alone_object_depth(metrics: &mut LineMetrics, object_depth: Length) {
    if object_depth <= metrics.descent {
        return;
    }
    let text_single = (metrics.ascent - metrics.rise) + metrics.descent;
    let below = object_depth.min(text_single);
    metrics.ascent = metrics.rise + (text_single - below);
    metrics.descent = below;
}

/// How far the objects of lowered runs on a line of spacing `rule` reach below its baseline:
/// the largest lowering among them, or nothing, also on a line of exact height, which keeps
/// its height.
fn object_depth(line: &Line, rule: LineSpacing) -> Length {
    if matches!(rule, LineSpacing::Exact(_)) {
        return Length::ZERO;
    }
    line.placed
        .iter()
        .filter_map(|p| match p.piece {
            Piece::Object { raised, .. } => Some(-raised),
            _ => None,
        })
        .fold(Length::ZERO, Length::max)
}

/// A length down from a line's top, `length`, that reaches at least `depth` and then `below`
/// below the baseline at `baseline` where an object of a lowered run reaches that deep, and
/// else stays.
fn reaching_below(length: Length, baseline: Length, (depth, below): (Length, Length)) -> Length {
    if depth > Length::ZERO {
        length.max(baseline + depth + below)
    } else {
        length
    }
}

/// The part of a line of spacing `rule` above the single line `single` of its text: the
/// single line times the multiple of automatic spacing above single spacing, less the single
/// line, and nothing for other spacing.
fn above_single(rule: LineSpacing, single: Length) -> Length {
    match rule {
        LineSpacing::Auto(n) if n > LINE => times_lines(single, n) - single,
        _ => Length::ZERO,
    }
}

/// The face that sizes a line holding only spaces and tabs: the manual line break's face when the
/// line ends in `<w:br/>`, or the paragraph mark's face on the paragraph's last line.
fn blank_line_end_face(end: LineEnd, mark: Option<FaceIndex>, last: bool) -> Option<FaceIndex> {
    match end {
        LineEnd::Break(face) => face,
        _ if last => mark,
        _ => None,
    }
}

/// Whether a piece is a space of the text, also one that an equation holds, or a tab, which
/// sizes its line only when the line holds nothing else. The spaces are the space `U+0020`, the
/// en, em and four-per-em spaces (`U+2002`, `U+2003`, `U+2005`) and the ideographic space
/// `U+3000`; the other spaces, such as the no-break, thin, hair and figure spaces, size their line
/// as any other glyph does, as does the en space of a form field's blank. A list label sizes its line by its font whatever its characters, so
/// the spaces of a label are not blank; the tab after it is. Continuation glyphs of math
/// assemblies carry `' '` for text extraction but draw ink and are not blank.
pub(super) fn is_blank(placed: &Placed) -> bool {
    matches!(placed.piece, Piece::Glyph(g) if crate::lines::is_trailing_space_char(g.ch) && !g.label && !matches!(g.space, crate::text::SpaceKind::Assembly | crate::text::SpaceKind::FormBlank | crate::text::SpaceKind::Symbol))
        || matches!(
            placed.piece,
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
        )
}

/// Whether a line holds a glyph whose character is not white space (`char::is_whitespace`,
/// Unicode's `White_Space`): a line of only white space, such as spaces, no-break spaces
/// (U+00A0), ideographic spaces (U+3000) or em spaces (U+2003), holds none. The line's height
/// asks it, also for an inline VML shape on the line (`shape_drop`, `anchor_line`).
///
/// It differs from `paragraph::holds_glyph_besides_ascii_space`, which the free pieces beside
/// a drawing ask, on a line of only white space with a space other than U+0020, such as a
/// no-break, ideographic or em space.
/// Whether `line` holds any glyph other than collapsible white space (ASCII space, Unicode
/// breaking spaces such as en/em/ideographic space); no-break space (`U+00A0`) counts as a
/// non-whitespace glyph that keeps font descent beside a tall inline object.
pub(in crate::layout) fn holds_glyph_besides_white_space(line: &Line) -> bool {
    line.placed.iter().any(|p| {
        matches!(
            p.piece,
            Piece::Glyph(g)
                if !g.ch.is_whitespace()
                    || g.ch == '\u{00A0}'
                    || g.space == crate::text::SpaceKind::Symbol
        )
    })
}

#[cfg(test)]
mod tests;
