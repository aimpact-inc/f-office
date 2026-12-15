//! The glyph steps that every device under [`Advances::RightEdge`] shares, and the one match
//! that chooses the device's segment rule ([`rule`]).

use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Length, div_round_i128, lowest_terms};

use super::from_line_start::FromLineStart;
use super::from_restart::FromRestart;
use super::{Advances, Device, Rounding};
use crate::params;
use crate::quirks::{AlignedTabEnd, GlyphEdgeCheck, NoteMarkPlace, NoteStartSteps};

/// The segment of a line that the next glyph lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    /// The exact place that the segment counts from.
    pub first: Length,
    /// The end of the segment, counted from `first`.
    pub end: Length,
    /// `first` as the restarts count it: scaled from the line's first glyph.
    pub counted: Length,
}

impl Segment {
    /// The exact place `x` as the edge check counts it in this segment: from the segment's first
    /// glyph at the device's rounded dots per point ([`Device::exact_scale`]), from that glyph's
    /// own place as the restarts count it.
    #[must_use]
    pub fn counted_place(self, device: &Device, x: Length) -> Length {
        let (numerator, denominator) = device.exact_scale();
        self.counted + ((x - self.first) * numerator).div_round(denominator)
    }
}

/// A distance at the drawn size of `scale`, the nominal and the drawn size of a glyph when they
/// differ.
fn drawn_distance(scale: Option<(Length, Length)>, distance: Length) -> Length {
    match scale {
        Some((size, drawn)) => (distance * drawn.units()).div_round(size.units()),
        None => distance,
    }
}

/// A glyph that starts the steps again at the end of a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Restart {
    /// The glyph's exact place, that it goes to the nearest dot of.
    pub place: Length,
    /// The segment from this glyph on.
    pub segment: Segment,
    /// What the glyph adds to its exact place before it goes to the nearest dot, when it
    /// starts a segment that hands its own rounding on, as the first glyph of a line that
    /// starts at its indent does.
    pub carried: Option<Length>,
    /// Whether `place` is the glyph's counted place rounded up to the nearest half-EMU, which
    /// `RestartCount::EdgeCheckPlaces` counts: a fraction of a half-EMU below a half dot, the
    /// glyph then goes to the dot below.
    pub rounded_up: bool,
}

/// A segment rule: where a segment of a line's glyph steps ends, and where the glyph that
/// starts the next segment goes. Each variant of the quirk `GlyphSegments` is one module that
/// implements it.
pub(super) trait SegmentRule {
    /// The restart of the next glyph, whose exact place and advance are `glyph`, when it
    /// starts the next segment after `segment`. `length` is the length of a segment, and
    /// `start` the dot of the current segment's first glyph less its exact place.
    fn next(
        &self,
        device: &Device,
        segment: Segment,
        glyph: (Length, Length),
        length: Length,
        start: Length,
    ) -> Option<Restart>;

    /// The segment that the glyph after a gap with a width that is neither a tab nor a list
    /// label's gap counts in, after `segment`; `None` starts a segment as the line's first glyph
    /// does.
    fn after_gap(&self, segment: Option<Segment>) -> Option<Segment>;

    /// Whether an inline object keeps the active segment and edge-check anchor (shifted by the
    /// object's whole-dot width) and places the next glyph at the nearest dot of its counted exact
    /// place instead of restarting as a gap.
    fn continues_after_inline_object(&self) -> bool {
        false
    }
}

/// The segment rule of `device`: the variant of the quirk `GlyphSegments` that its quirks
/// hold. A device without edge steps takes the rule of `FromLineStart`. This match is the only
/// place that names a segment rule.
fn rule(device: &Device) -> &'static dyn SegmentRule {
    // quirk: GlyphSegments (src/quirks.rs), which the device keeps with the target's quirks.
    match (device.advances(), device.quirks.glyph_segments) {
        (Advances::RightEdge { .. }, crate::quirks::GlyphSegments::FromRestart) => &FromRestart,
        _ => &FromLineStart,
    }
}

/// The places of the glyphs of a line on the device under [`Advances::RightEdge`], from its
/// first glyph or from the last piece with a width that is not a glyph.
///
/// The first glyph goes to the nearest dot of its exact place. Each later glyph goes one step
/// after the glyph before, where the step is the exact distance between the two glyphs plus
/// `bias`, rounded to the nearest dot, half up. It then moves one dot left when its right edge,
/// its place plus its own advance's step, would end more than `limit` past its exact right
/// edge, and one dot right when it would end `limit` or more short of it. The exact places
/// count from the first glyph's dot.
///
/// The line is cut into segments of `segment`, as the device's segment rule says (`rule`): a
/// whole number of segments from the exact place of the line's first glyph (`FromLineStart`),
/// or each from the exact place of its own first glyph (`FromRestart`). Under both, the first
/// glyph after a tab or a list label's gap starts a segment as the line's first glyph does
/// ([`Self::tab`]); after another gap with a width the segment rule says whether it does
/// ([`Self::gap`]).
/// The glyph that the rule says starts a segment starts the steps again as the line's first
/// glyph does: it goes to the nearest dot of the exact place that the rule gives it, and the
/// exact places after it count from that dot.
///
/// A glyph can carry an extra: the share of a justified line's free space in a space, or the
/// character spacing of its run. The glyph after it takes the step of the distance without the
/// extra, and then the extra rounded to whole dots on its own ([`Self::after_extra`]). The
/// glyph's own edge check reads the same two parts: its width's step and its extra in whole
/// dots ([`Self::with_extra`]). The exact places that the edge check compares with keep the
/// exact extra. How the extra rounds to whole dots depends on what it holds ([`GlyphExtra`]).
///
/// Where the text is drawn at a size off the device's grid ([`Self::at_size`]), the steps and
/// the glyph's own step count the distances at the drawn size, and the exact places stay at
/// the nominal size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EdgeSteps {
    /// The nominal and the drawn size of the text, when they differ.
    scale: Option<(Length, Length)>,
    /// The nominal and the drawn size of the glyph placed last, when they differ.
    before_scale: Option<(Length, Length)>,
    /// The exact place and the dot of the glyph before.
    previous: Option<(Length, Length)>,
    /// The first glyph's dot less its exact place, as the edge check
    /// `GlyphEdgeCheck::RoundedWithTie` counts that place.
    shift: Length,
    /// The exact place and the dot of the glyph that started the steps: the line's first
    /// glyph, the first after a tab or a gap, or the first of a segment.
    anchor: (Length, Length),
    /// What rounding took from the advances of the glyphs since the one that started the
    /// steps, in half-EMUs: the exact places less the rounded ones.
    drift: Exact,
    /// What rounding took from the next glyph's own advance, in half-EMUs.
    rounding: Exact,
    /// The segment of the next glyph, from the line's first glyph on.
    segment: Option<Segment>,
    /// The extra of the glyph right before the next glyph.
    extra: GlyphExtra,
    /// The dot of the current segment's first glyph less its exact place.
    start: Length,
    /// Whether the line's first glyph hands its dot less its exact place on, as the first
    /// glyph of a later segment does.
    line_hands_on: bool,
    /// The measured device width of the next glyph in dots with its advance, where the
    /// target's width is not the advance rounded.
    measured: Option<(i64, Length)>,
    /// The measured device width of the glyph placed last, in whole dots, when it carried one.
    before_measured: Option<Length>,
    /// What the measured device width of the glyph before adds to its advance rounded.
    widened: Length,
    /// The extra in the next glyph's advance.
    stretched: GlyphExtra,
    /// Whether the next glyph's own step rounds its advance without the bias.
    without_bias: bool,
    /// Whether the step out of the glyph before rounds its distance without the bias.
    before_without_bias: bool,
    /// How far the next glyph's exact place moves before it goes to its dot
    /// ([`Self::with_stop_nudge`]).
    nudge: Length,
    /// How many glyphs the steps have placed since the glyph that started them, which counts
    /// none ([`Self::started`]).
    stepped: u32,
    /// What the edge check found at the glyph placed last ([`Self::take_checked`]).
    checked: Option<EdgeCheck>,
    /// The place that the steps rounded to the dot of the glyph placed last, when they started
    /// again at it ([`Self::take_start_place`]).
    start_place: Option<Length>,
    /// Where the next glyph goes ([`Self::at_nearest_exact`]).
    next_place: NextPlace,
    /// The character spacing of the next glyph ([`Self::with_character_spacing`]).
    spacing: Length,
    /// What the edge check and the segment rule count beside the next glyph's advance and its
    /// character spacing ([`Self::with_counted_extra`]).
    counted_extra: Exact,
    /// How much nearer than the limit the next glyph's right edge, when it ends short of its
    /// exact edge, makes the edge check move it one dot right ([`Self::with_short_ease`]).
    short_ease: Length,
    /// The `short_ease` of the glyph placed right before the next glyph: when leaving a synthetic
    /// bold run for another glyph without synthetic bold, the step out adds this one-dot overhang.
    before_short_ease: Length,
    /// What the glyphs of the current segment, from its first glyph to the one placed last,
    /// add to their exact advances by how the edge check counts their parts, such as their
    /// character spacing (`CharacterSpacingCount`), in half-EMUs.
    counted_excess: Exact,
    /// What the edge check counts beside the next glyph's share of a justified line's free
    /// space, when the glyph is a stretched space ([`Self::with_counted_share`]).
    share: Option<Exact>,
    /// What [`Self::counted_share`] returned for the glyph placed last, so the step out of a
    /// stretched space rounds the same counted share to whole dots as the space's own step.
    before_share: Exact,
    /// Whether the edge check still counts the shares that [`Self::with_counted_share`] gives.
    share_count: ShareCount,
    /// What rounding to whole half-EMUs took from the advances of the current segment's
    /// glyphs, from its first glyph to the one placed last, in half-EMUs.
    segment_rounding: Exact,
    /// What the edge check counted beside the shares of the current segment's stretched
    /// spaces, from its first glyph to the one placed last ([`Self::counted_share`]).
    segment_share: Exact,
    /// Active `FORMDROPDOWN` inline span being stepped by pure device widths without mutating
    /// the surrounding line's edge-check state.
    drop_down: Option<DropDownSpan>,
    /// Leading shift (`<= 0`) of the next glyph (e.g., compressed opening punctuation mark),
    /// stepped in whole dots apart from its unshrunk box start `x - leading_shift`.
    leading_shift: Length,
}

/// Accumulated state of a `FORMDROPDOWN` form field's entry while its glyphs are being placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DropDownSpan {
    /// Whole-dot start position where the drop-down entry begins.
    start_at: Length,
    /// Exact right edge of the last placed drop-down glyph.
    end_x: Length,
    /// Sum of exact advances of the drop-down glyphs placed so far.
    width: Length,
    /// Whole-dot cursor for the next glyph inside the drop-down entry.
    cursor: Length,
}

/// Whether the edge check of right-edge steps counts the shares of a justified line's free space
/// that [`EdgeSteps::with_counted_share`] gives, in the steps' first count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ShareCount {
    /// No stretched space was placed since the line's first glyph.
    #[default]
    Before,
    /// A stretched space was placed, and no tab or other gap came since.
    Counting,
    /// A tab or another gap came after a stretched space: from there on, the check counts the
    /// shares that the line spreads.
    Ended,
}

impl ShareCount {
    /// The state after a tab or another gap.
    const fn restarted(self) -> Self {
        match self {
            Self::Before => Self::Before,
            Self::Counting | Self::Ended => Self::Ended,
        }
    }
}

/// Where the right-edge steps put the next glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NextPlace {
    /// Stepped from the glyph before and moved by the edge check.
    #[default]
    Stepped,
    /// At the dot nearest to its exact place as the edge check counts it.
    NearestExact,
    /// At the dot nearest to its exact place when that dot lies ahead of its step, else at its
    /// step (never moving backward): used for word starts on kashida-aligned last lines.
    ForwardExact,
    /// First glyph of an auto-numbered footnote or endnote reference: placed at the dot nearest
    /// to its exact place as the edge check counts it, and counted by its device width without
    /// adding edge drift.
    NoteRefStart,
    /// Later glyph of an auto-numbered footnote or endnote reference or any glyph of a note's own
    /// mark: stepped from the glyph before without the edge check's move, and counted by its
    /// device width without adding edge drift.
    NoteMarkStep,
    /// Stepped from the glyph before without the edge check's move; the edge check counts the
    /// exact places after it from its dot, as from a glyph that started the steps.
    Restepped,
    /// First glyph of a `FORMDROPDOWN` form field's entry: placed at the dot nearest to its
    /// counted exact place and stepped inside the entry by pure device widths.
    DropDownStart,
    /// Later glyph of a `FORMDROPDOWN` form field's entry: stepped from the glyph before by its
    /// device width without edge-check moves or segment restarts.
    DropDownGlyph,
    /// Stepped from the glyph before inside an equation run (`EquationRunSteps::RunChecked`),
    /// honoring delimiter device widths, separate `MATH` italic correction stepping, and
    /// forward clamping at delimiter object boundaries ([`EdgeSteps::at_equation_run_step`]).
    RoundedStep(EquationRunStep),
}

/// Previous-glyph state passed into [`EdgeSteps::place_equation_run_step`].
#[derive(Clone, Copy)]
struct EquationPrevGlyph {
    exact: Length,
    drawn: Length,
    out_scale: Option<(Length, Length)>,
    before_measured: Option<Length>,
    extra_dots: Length,
}

/// Parameters for stepping a glyph inside an equation's run ([`EdgeSteps::at_equation_run_step`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EquationRunStep {
    /// The whole dots, a half up, by which the run's first glyph lies from its exact place.
    pub shift: Length,
    /// Whether the glyph placed last is a base-height delimiter character (`m:d`), whose step
    /// uses its hinted device width rather than its rounded advance.
    pub prev_delimiter: bool,
    /// The `MATH` italic correction carried in the previous glyph's advance, stepped separately
    /// from its own advance.
    pub prev_italic: Length,
    /// Whether this transition crosses a delimiter object boundary (entering an opening
    /// delimiter or leaving a closing delimiter), clamping forward to `snap(x + shift)`.
    pub clamp_forward: bool,
}

/// What the edge check of the right-edge steps found at a glyph that the steps placed from the
/// glyph before, for the tools that compare it with the target's places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeCheck {
    /// How far the glyph's right edge on the device, before the check moves it, ends past its
    /// exact right edge as the check counts it, in whole half-EMUs; below 0 when it ends short.
    pub edge: Length,
    /// The same edge in thousandths of a half-EMU, to the nearest thousandth: the check
    /// `GlyphEdgeCheck::Exact` counts it in fractions of a half-EMU.
    pub edge_thousandths: i64,
    /// What rounding to whole half-EMUs took from the glyph's own advance, with what its
    /// character spacing adds to the check, in thousandths of a half-EMU to the nearest one.
    pub rounding_thousandths: i64,
    /// The dots by which the check moves the glyph: -1, 0 or 1.
    pub moves: i64,
}

impl EdgeSteps {
    /// The step from a glyph to the glyph after it when the edge check moves neither: the
    /// glyph's device width `measured` in whole dots, where the target's face gives one, or else
    /// its `advance` at the size that the device draws for its `size`, with the bias `bias`, to
    /// the nearest dot.
    #[must_use]
    pub fn alone_step(
        device: &Device,
        (size, advance): (Length, Length),
        measured: Option<i64>,
        bias: Length,
    ) -> Length {
        measured.map_or_else(
            || {
                let drawn = device.snap(size);
                let scale = (size > Length::ZERO && drawn != size).then_some((size, drawn));
                device.snap(drawn_distance(scale, advance) + bias)
            },
            |dots| device.dots(dots),
        )
    }

    /// Says what rounding to whole half-EMUs took from the next glyph's own advance, as a
    /// numerator over a positive denominator in half-EMUs (`Shaper::advance_rounding`), or
    /// nothing with `None`. The edge check `GlyphEdgeCheck::Exact` adds it to the glyph's
    /// exact advance, and to the exact places of the glyphs after it.
    pub fn with_advance_rounding(&mut self, rounding: Option<(i64, i64)>) {
        self.rounding = rounding.map_or(Exact::ZERO, |(lost, per)| Exact::new(lost, per));
    }

    /// Says that the device steps the next glyph by the measured `width` in dots, where its
    /// advance alone is `advance`, or by its advance rounded with `None`. The width counts in
    /// the glyph's own edge check and in the step to the glyph after it.
    pub fn with_device_width(&mut self, measured: Option<(i64, Length)>) {
        self.measured = measured;
    }

    /// Says whether the device rounds the next glyph's distances without the bias: its own
    /// step in the edge check, and the step to the glyph after it. A glyph of a kerned run of
    /// a target with `KernedDeviceWidths::Nearest` or `KernedDeviceWidths::NearestOrOwn` steps
    /// so where that variant steps at the nearest dot (`KernedDeviceWidths::in_run`).
    pub const fn without_bias(&mut self, without: bool) {
        self.without_bias = without;
    }

    /// Says that the step from the glyph placed last to the next glyph rounds their distance
    /// to the nearest dot, without the bias and without what the device width of the glyph
    /// placed last adds to its advance rounded.
    pub const fn step_to_nearest_dot(&mut self) {
        self.widened = Length::ZERO;
        self.before_measured = None;
        self.before_without_bias = true;
    }

    /// Says that the next glyph follows a glyph whose advance holds `extra`, which the next
    /// glyph's step adds in whole dots on its own: a justified space's share of the line's free
    /// space, or a run's character spacing.
    pub fn after_extra(&mut self, extra: GlyphExtra) {
        self.extra = extra;
    }

    /// What the glyph after the last one placed would add in whole dots on its own for the
    /// extra of [`Self::after_extra`]: the share of a stretched space with which the steps end.
    pub fn pending_extra(&self, device: &Device) -> Length {
        extra_dots(device, self.extra, self.before_share)
    }

    /// Says that the next glyph carries the character spacing `spacing`, which the edge check
    /// and the restarts count in its exact advance as the quirk `CharacterSpacingCount` says.
    pub const fn with_character_spacing(&mut self, spacing: Length) {
        self.spacing = spacing;
    }

    /// Says that the edge check and the segment rule count `extra` (a numerator over a positive
    /// denominator in half-EMUs) in the next glyph's exact advance, beside its advance, which
    /// the device's step and the line keep: a synthetic bold's extra under
    /// `SyntheticBoldWidth::CountsAFontUnit`. Nothing with `None`.
    pub fn with_counted_extra(&mut self, extra: Option<(i64, i64)>) {
        self.counted_extra = extra.map_or(Exact::ZERO, |(lost, per)| Exact::new(lost, per));
    }

    /// Says that the next glyph is a stretched space of a justified line, and that the edge
    /// check `GlyphEdgeCheck::Exact` counts `excess` (a numerator over a positive denominator in
    /// half-EMUs) in its exact advance beside the share that the line gives it, and so in the
    /// exact places of the glyphs after it, until the steps start again. From that start on,
    /// the check counts no excess of a later stretched space. The device's steps, the segment
    /// rule and the line keep the share that the line gives. Nothing with `None`.
    pub fn with_counted_share(&mut self, excess: Option<(i128, i128)>) {
        self.share = excess.map(|(lost, per)| {
            if per > 0 {
                Exact::reduced(lost, per)
            } else {
                Exact::ZERO
            }
        });
    }

    /// Says that the next glyph carries the synthetic bold overhang `ease` (one dot under
    /// `SyntheticBoldWidth::CountsAFontUnit`): entering synthetic bold adds `ease` to the glyph's
    /// right edge in the check, staying inside synthetic bold moves the glyph right `ease` sooner
    /// on the short side, and leaving synthetic bold adds `ease` to the step out.
    pub const fn with_short_ease(&mut self, ease: Length) {
        self.short_ease = ease;
    }

    /// Says that the next glyph's advance, which it is placed with, holds `extra`, which its
    /// own edge check counts in whole dots on its own.
    pub fn with_extra(&mut self, extra: GlyphExtra) {
        self.stretched = extra;
    }

    /// Says that the next glyph carries a leading compression shift `shift` (`<= 0`), so its
    /// unshrunk box starts at `x - shift` and its drawn position shifts by `share_dots(shift)`.
    pub const fn with_leading_shift(&mut self, shift: Length) {
        self.leading_shift = shift;
    }

    /// Says whether the line's first glyph hands its dot less its exact place on to the glyph
    /// that starts the next segment, as it does on a line that starts at its indent.
    pub const fn hands_on_start(&mut self, hands_on: bool) {
        self.line_hands_on = hands_on;
    }

    /// Whether the glyph placed last started the steps, as the line's first glyph, the first
    /// after a tab or a gap, or the first of a segment does: it went to the nearest dot of its
    /// exact place and was not stepped from the glyph before.
    #[must_use]
    pub const fn started(&self) -> bool {
        self.stepped == 0
    }

    /// `by` when the next glyph starts the steps, as the line's first glyph or the first after a
    /// tab or a gap does, and zero when a glyph lies before it to step from.
    #[must_use]
    pub const fn when_starting(&self, by: Length) -> Length {
        if self.previous.is_none() {
            by
        } else {
            Length::ZERO
        }
    }

    /// Moves every exact place that the steps hold by `by`, as if the glyphs placed so far lay
    /// `by` further, and keeps their dots: the steps then go on with exact places counted
    /// from another place.
    pub fn move_exact(&mut self, by: Length) {
        if let Some((x, at)) = self.previous {
            self.previous = Some((x + by, at));
        }
        self.anchor.0 += by;
        if let Some(segment) = self.segment.as_mut() {
            segment.first += by;
            segment.counted += by;
        }
        if let Some(place) = self.start_place.as_mut() {
            *place += by;
        }
        self.start -= by;
        self.shift -= by;
    }

    /// What the edge check found at the glyph that [`Self::place`] placed last, once: `None`
    /// when the steps started again at that glyph, which places it with no check, or when no
    /// glyph was placed since the last call.
    pub const fn take_checked(&mut self) -> Option<EdgeCheck> {
        self.checked.take()
    }

    /// The place that the steps rounded to the dot of the glyph that [`Self::place`] placed
    /// last, once, when they started again at that glyph: its exact place, or for a glyph that
    /// starts a segment the place that the segment rule counts, with what it carries on and a
    /// stop's nudge. `None` when the steps placed that glyph from the glyph before, or when no
    /// glyph was placed since the last call.
    pub const fn take_start_place(&mut self) -> Option<Length> {
        self.start_place.take()
    }

    /// Says that the next glyph, when the steps place it from the glyph before, goes to the dot
    /// nearest to its exact place as the edge check counts that place from the glyph that
    /// started the steps ([`Self::end`]), instead of its step and the edge check's move; the
    /// glyphs after it step from it. The edge check's record of it holds the dots that this
    /// moves it from its step.
    pub const fn at_nearest_exact(&mut self) {
        self.next_place = NextPlace::NearestExact;
    }

    /// The exact place and the dot of the glyph placed last, or `None` where the steps start
    /// again at the next glyph.
    #[must_use]
    pub const fn last_placed(&self) -> Option<(Length, Length)> {
        self.previous
    }

    /// Goes on across an equation whose first glyph lies at the exact place `x` on the dot `at`
    /// and whose exact end is `end`, where `self` holds the steps as they were before the
    /// equation, as across one piece of whole dots: the next glyph steps from `at` by the
    /// equation's exact width to the nearest dot, and the place that the edge check and the
    /// segment rule count from moves by the exact width and by that whole-dot width, so that the
    /// equation's width neither scales at the device's rounded dots per point nor counts toward
    /// the segment. Where no glyph lay before the equation since the steps last started, the
    /// edge check counts from the equation's end.
    pub fn over_equation(&mut self, device: &Device, (x, at): (Length, Length), end: Length) {
        let width = end - x;
        let step = device.snap(width);
        if let Some(segment) = &mut self.segment {
            segment.first += width;
            segment.counted += step;
            self.anchor.0 += width;
            self.anchor.1 += step;
        } else {
            self.anchor = (end, at + step);
            self.drift = Exact::ZERO;
        }
        self.previous = Some((end, at + step));
        self.widened = Length::ZERO;
        self.before_measured = None;
        self.before_short_ease = Length::ZERO;
        self.before_without_bias = true;
        self.checked = None;
        self.start_place = None;
    }

    /// Says that the next glyph, when the steps place it from the glyph before without another
    /// special placement, steps inside an equation's run (`Device::in_equation_run`) using
    /// [`EquationRunStep`].
    pub const fn at_equation_run_step(&mut self, step: EquationRunStep) {
        if matches!(self.next_place, NextPlace::Stepped) {
            self.next_place = NextPlace::RoundedStep(step);
        }
    }

    /// Convenience wrapper for an ordinary inner glyph of an equation's run (no delimiter edge or
    /// separate `MATH` italic correction), kept for direct unit tests.
    #[cfg(test)]
    pub const fn at_rounded_step(&mut self, shift: Length) {
        self.at_equation_run_step(EquationRunStep {
            shift,
            prev_delimiter: false,
            prev_italic: Length::ZERO,
            clamp_forward: false,
        });
    }

    /// Says that the next glyph, when the steps place it from the glyph before without another
    /// special placement, moves forward to the dot nearest to its exact place as the edge check
    /// counts it ([`Self::end`]) when that dot lies ahead of its step, and never moves backward.
    pub const fn at_word_start_forward(&mut self) {
        if matches!(self.next_place, NextPlace::Stepped) {
            self.next_place = NextPlace::ForwardExact;
        }
    }

    /// Says that the next glyph, when the steps place it from the glyph before without another
    /// special placement, moves to the dot nearest to its exact place as the edge check counts it
    /// ([`Self::end`]).
    pub const fn at_word_start_nearest(&mut self) {
        if matches!(self.next_place, NextPlace::Stepped) {
            self.next_place = NextPlace::NearestExact;
        }
    }

    /// Starts again, so that the next glyph goes to the nearest dot of its exact place. The edge
    /// check's count of the shares that [`Self::with_counted_share`] gives goes on past it.
    pub const fn restart(&mut self) {
        self.previous = None;
    }

    /// Starts again at the next glyph's step: the next glyph takes its step from the glyph
    /// before without the edge check's move, starts a new segment, and both the edge check and
    /// subsequent segment restarts count the exact places after it from that dot.
    pub const fn restart_at_step(&mut self) {
        self.next_place = NextPlace::Restepped;
        self.segment = None;
    }

    /// Says that the next glyph is the first glyph of an auto-numbered footnote or endnote
    /// reference: under `NoteMarkPlace::NearestExact`, it goes to the dot nearest to its exact
    /// place and its device width advances the edge-check anchor without adding drift.
    pub const fn at_note_ref_start(&mut self, device: &Device) {
        self.at_note_mark_place(device, NextPlace::NoteRefStart);
    }

    /// Says that the next glyph is a later glyph of an auto-numbered footnote or endnote
    /// reference or a glyph of a note's own mark: under `NoteMarkPlace::NearestExact`, it steps
    /// by its device width without an edge-check move and advances the edge-check anchor by its
    /// device width.
    pub const fn at_note_mark_step(&mut self, device: &Device) {
        self.at_note_mark_place(device, NextPlace::NoteMarkStep);
    }

    const fn at_note_mark_place(&mut self, device: &Device, place: NextPlace) {
        // quirk: NoteMarkPlace::NearestExact (src/quirks.rs)
        match device.quirks.note_mark_place {
            NoteMarkPlace::Stepped => {}
            NoteMarkPlace::NearestExact => self.next_place = place,
        }
    }

    /// Says that the next glyph is the first glyph of a `FORMDROPDOWN` form field's entry: where
    /// the device's segment rule continues across inline objects (`GlyphSegments::FromRestart`),
    /// it starts at the dot nearest to its counted exact place and steps inside the entry by pure
    /// device widths without mutating the surrounding segment.
    pub fn at_drop_down_start(&mut self, device: &Device) {
        if rule(device).continues_after_inline_object() {
            self.next_place = NextPlace::DropDownStart;
        }
    }

    /// Says that the next glyph is a later glyph of a `FORMDROPDOWN` form field's entry.
    pub fn at_drop_down_glyph(&mut self, device: &Device) {
        if rule(device).continues_after_inline_object() {
            self.next_place = NextPlace::DropDownGlyph;
        }
    }

    /// Ends a `FORMDROPDOWN` form field's entry, advancing the surrounding segment and edge-check
    /// anchor across its exact width and whole-dot snapped width so the text after it continues
    /// from `start_at + device.snap(width)`.
    pub fn after_drop_down(&mut self, device: &Device) {
        let Some(span) = self.drop_down.take() else {
            return;
        };
        let step = device.snap(span.width);
        if let Some(segment) = &mut self.segment {
            segment.first += span.width;
            segment.counted += step;
            self.anchor.0 += span.width;
            self.anchor.1 += step;
            self.previous = Some((span.end_x, span.start_at + step));
            self.widened = Length::ZERO;
            self.before_short_ease = Length::ZERO;
            self.before_without_bias = true;
        } else {
            self.previous = None;
            self.nudge = (span.start_at + step) - span.end_x;
        }
    }

    /// Says that a note's own mark ended: under `NoteStartSteps::SteppedAfterMark`, the steps
    /// start again at the next glyph's step ([`Self::restart_at_step`]); under `Continued`, they
    /// go on.
    pub const fn after_note_mark(&mut self, device: &Device) {
        // quirk: NoteStartSteps::SteppedAfterMark (src/quirks.rs)
        match device.quirks.note_start_steps {
            NoteStartSteps::Continued => {}
            NoteStartSteps::SteppedAfterMark => self.restart_at_step(),
        }
    }

    /// Starts again after a tab (a tab character, a positional tab) or the gap after a list
    /// label (its tab, or the gap of legacy numbering): the next glyph starts a segment as the
    /// line's first glyph does under each segment rule. It goes to the nearest dot of its exact
    /// place, the segments count from its exact place on, and it hands on its rounding when the
    /// line's first glyph does.
    pub const fn tab(&mut self) {
        self.previous = None;
        self.share_count = self.share_count.restarted();
        self.before_share = Exact::ZERO;
        self.segment = None;
    }

    /// Says that the next glyph, the first after a tab, goes to the dot of its exact place
    /// moved by `nudge`: after a left stop, the difference between the halves of the stop's own
    /// conversion and those of the line's start (`Device::line_start`), so that it takes the
    /// dot of its stop past the column's edge.
    pub const fn with_stop_nudge(&mut self, nudge: Length) {
        self.nudge = nudge;
    }

    /// Starts again after another gap with a width, such as an inline object: the
    /// next glyph goes to the nearest dot of its exact place and counts in the segment that the
    /// device's segment rule gives after such a gap (`SegmentRule::after_gap`). Where the rule
    /// starts a segment there, as the line's first glyph does, the glyph hands on its rounding
    /// when that glyph does.
    pub fn gap(&mut self, device: &Device) {
        self.previous = None;
        self.share_count = self.share_count.restarted();
        self.before_share = Exact::ZERO;
        self.nudge = Length::ZERO;
        self.segment = rule(device).after_gap(self.segment);
    }

    /// The whole-dot width by which right-edge steps advance across a DrawingML inline object of
    /// `width`: `Some(device.floor(width.toward_zero_whole(UNITS_PER_TWIP)))` where the device's
    /// segment rule continues across inline objects (`GlyphSegments::FromRestart`), else `None`.
    #[must_use]
    pub fn inline_object_step(device: &Device, width: Length) -> Option<Length> {
        rule(device)
            .continues_after_inline_object()
            .then(|| device.floor(width.toward_zero_whole(Length::UNITS_PER_TWIP)))
    }

    /// Continues after a DrawingML inline object of whole-dot width `width`: where the device's
    /// segment rule continues across inline objects (`GlyphSegments::FromRestart`), shifts the
    /// active segment and edge-check anchor by `width` (so the object's whole dots neither count
    /// toward the text segment nor scale at the device's rounded dots per point) and places the
    /// next glyph at the dot nearest to its counted exact place ([`Self::at_nearest_exact`]);
    /// otherwise restarts as [`Self::gap`].
    pub fn after_inline_object(&mut self, device: &Device, width: Length) {
        if rule(device).continues_after_inline_object() {
            if let Some(segment) = &mut self.segment {
                segment.first += width;
                segment.counted += width;
                self.anchor.0 += width;
                self.anchor.1 += width;
            }
            self.at_nearest_exact();
        } else {
            self.gap(device);
        }
    }

    /// Continues across an inline character border pad of whole-dot width `width`, shifting the
    /// active segment, edge-check anchor, and previous glyph endpoint by `width` so stepping after
    /// the border edge preserves the exact glyph phase of the preceding text.
    pub fn after_border_pad(&mut self, device: &Device, width: Length) {
        if rule(device).continues_after_inline_object() {
            if let Some(segment) = &mut self.segment {
                segment.first += width;
                segment.counted += width;
                self.anchor.0 += width;
                self.anchor.1 += width;
            }
            if let Some((prev_x, prev_at)) = &mut self.previous {
                *prev_x += width;
                *prev_at += width;
            }
        } else {
            self.gap(device);
        }
    }

    /// Says that the next glyphs have the nominal size `size` and are drawn at `drawn`, so
    /// that their steps count at the drawn size.
    pub fn at_size(&mut self, size: Length, drawn: Length) {
        self.scale = (size > Length::ZERO && drawn != size).then_some((size, drawn));
    }

    /// The dot where the line's written text ends, whose exact end is `x`: the
    /// nearest dot of the exact place as the edge check counts it at the device's rounded dots
    /// per point: from the dot of the current segment's first glyph
    /// (`GlyphEdgeCheck::RoundedWithTie`), or from the dot of the glyph that started the steps,
    /// with what rounding took from the advances since that glyph (`GlyphEdgeCheck::Exact`).
    ///
    /// `None` when the line has placed no glyph. Under `GlyphEdgeCheck::Exact`, `None` also
    /// stands for a place beyond the range of an `i64`, which cannot come for a line whose
    /// lengths lie within `Length::FILE_LIMIT`: the place counts `x` from the glyph that started
    /// the steps at a scale near 1 ([`Device::exact_scale`], such as 12,801/12,800), with the
    /// parts of a half-EMU that rounding took from the advances, so it lies near `x`.
    #[must_use]
    pub fn end(&self, device: &Device, x: Length) -> Option<Length> {
        let first = self.segment?.first;
        // quirk: GlyphEdgeCheck (src/quirks.rs), whose variant the device carries.
        match device.glyph_edge_check() {
            GlyphEdgeCheck::RoundedWithTie => {
                Some(device.snap(tied_place(device, first, x) + self.shift))
            }
            GlyphEdgeCheck::Exact => {
                // The exact place counts in fractions of a half-EMU with more than 64 bits.
                let (anchor, at) = self.anchor;
                let (counted, per) = self.drift.counted(x - anchor, device.exact_scale());
                let place = i128::from(at.units()) * per + counted;
                device.count_exact(place, per).map(|dots| device.dots(dots))
            }
        }
    }

    /// The dot where a glyph whose exact place is `x` would lie as the first glyph after a tab:
    /// the nearest dot of that place moved by the stop's nudge ([`Self::with_stop_nudge`]).
    #[must_use]
    pub fn stop_end(&self, device: &Device, x: Length) -> Length {
        device.snap(x + self.nudge)
    }

    /// The end of a line's written text whose exact end is `written` and that ends with a tab
    /// or a list label's gap that no glyph follows: the dot where a glyph after it would lie
    /// ([`Self::stop_end`]), under `AlignedTabEnd::StopDot`; `None` under `Unended`.
    #[must_use]
    pub fn tab_end(&self, device: &Device, written: Length) -> Option<Length> {
        // quirk: AlignedTabEnd::StopDot (src/quirks.rs)
        match device.quirks.aligned_tab_end {
            AlignedTabEnd::StopDot => Some(self.stop_end(device, written)),
            AlignedTabEnd::Unended => None,
        }
    }

    /// The segment of the next glyph, whose exact place is `x` and whose advance is `advance`,
    /// with the segment width `segment`: the restart when the device's segment rule starts the
    /// next segment at the glyph, the exact place of the first glyph of the glyph's segment, and
    /// what the way the edge check counts the glyph's parts adds to its exact advance.
    fn next_segment(
        &mut self,
        device: &Device,
        (x, advance): (Length, Length),
        segment: Length,
    ) -> (Option<Restart>, Length, Exact) {
        if self.segment.is_none() {
            self.counted_excess = Exact::ZERO;
            self.segment_rounding = Exact::ZERO;
            self.segment_share = Exact::ZERO;
        }
        let current = *self.segment.get_or_insert(Segment {
            first: x,
            end: segment,
            counted: x,
        });
        // What the way the edge check counts the glyph's parts adds to its exact advance (its
        // character spacing), and what the glyphs of the segment before it added, which the
        // segment rule counts in the glyph's exact place.
        // quirk: CharacterSpacingCount (src/quirks.rs)
        let own_excess = spacing_excess(device, std::mem::take(&mut self.spacing))
            .plus(std::mem::take(&mut self.counted_extra));
        let excess_before = self.counted_excess.rounded();
        let excess_after = self.counted_excess.plus(own_excess).rounded();
        // The device's segment rule says whether the glyph starts the next segment, at which
        // exact place, and what it hands on.
        let restarted = rule(device)
            .next(
                device,
                current,
                (x + excess_before, advance + excess_after - excess_before),
                segment,
                self.start,
            )
            .map(|mut restart| {
                // The next segment counts from the glyph's own exact place.
                restart.segment.first -= excess_before;
                // quirk: RestartCount (src/quirks.rs)
                if device.quirks.restart_count == crate::quirks::RestartCount::EdgeCheckPlaces {
                    let added = self.segment_rounding.plus(self.segment_share);
                    let (place, rounded_up) =
                        exact_restart_place(device, current, x + excess_before, added)
                            .unwrap_or((restart.place, false));
                    restart.place = place;
                    restart.rounded_up = rounded_up;
                    restart.segment.counted = place;
                }
                restart
            });
        let first = restarted.map_or(current.first, |restart| restart.segment.first);
        if let Some(restart) = restarted {
            self.segment = Some(restart.segment);
            self.restart();
            self.counted_excess = own_excess;
            self.segment_rounding = Exact::ZERO;
            self.segment_share = Exact::ZERO;
        } else {
            self.counted_excess = self.counted_excess.plus(own_excess);
        }
        (restarted, first, own_excess)
    }

    /// The place of the next glyph, whose exact place is `x` and whose advance is `advance`, on
    /// `device` with the numbers `(bias, limit, segment)`.
    pub fn place(
        &mut self,
        device: &Device,
        numbers: (Length, Length, Length),
        x: Length,
        advance: Length,
    ) -> Length {
        if let Some(at) = self.take_drop_down_place(device, numbers.0, (x, advance)) {
            return at;
        }
        self.place_regular(device, numbers, x, advance)
    }

    /// Places a glyph when the next place is part of a `FORMDROPDOWN` entry; returns `None` for
    /// ordinary glyphs.
    fn take_drop_down_place(
        &mut self,
        device: &Device,
        bias: Length,
        (x, advance): (Length, Length),
    ) -> Option<Length> {
        if !matches!(
            self.next_place,
            NextPlace::DropDownStart | NextPlace::DropDownGlyph
        ) {
            return None;
        }
        let next_place = std::mem::take(&mut self.next_place);
        Some(self.place_drop_down(device, bias, next_place, (x, advance)))
    }

    /// Advances or skips segment tracking and accumulates segment rounding/share for the next
    /// glyph. Note-mark glyphs (`NoteRefStart` / `NoteMarkStep`) and a glyph that steps by its
    /// rounded distance (`RoundedStep`) do not trigger segment restarts or add rounding to the
    /// surrounding segment; [`Self::place_note_mark`] advances the active segment by
    /// `(advance, device_width)` directly.
    fn segment_step(
        &mut self,
        device: &Device,
        (x, advance): (Length, Length),
        segment: Length,
    ) -> (Option<Restart>, Length, Exact, Exact) {
        if matches!(
            self.next_place,
            NextPlace::NoteRefStart | NextPlace::NoteMarkStep | NextPlace::RoundedStep(_)
        ) {
            let first = self.segment.map_or(x, |s| s.first);
            let _ = std::mem::take(&mut self.spacing);
            let _ = std::mem::take(&mut self.counted_extra);
            let rounding = std::mem::take(&mut self.rounding);
            let share = self.counted_share();
            return (None, first, rounding, share);
        }
        let (restarted, first, own_excess) = self.next_segment(device, (x, advance), segment);
        let advance_rounding = std::mem::take(&mut self.rounding);
        self.segment_rounding = self.segment_rounding.plus(advance_rounding);
        let share = self.counted_share();
        self.segment_share = self.segment_share.plus(share);
        (restarted, first, advance_rounding.plus(own_excess), share)
    }

    /// Places an ordinary (non-`FORMDROPDOWN`) glyph at exact place `x` with advance `advance`.
    fn place_regular(
        &mut self,
        device: &Device,
        (bias, limit, segment): (Length, Length, Length),
        x: Length,
        advance: Length,
    ) -> Length {
        // Whether the glyph is the first of a line that starts at its indent, which hands its
        // dot less its exact place on as a glyph that starts a segment and carries does
        // (`Restart::carried`). A centered or a right-aligned line of this target starts on
        // a dot (`Device::aligned_shift`), so its first glyph has nothing to hand on.
        let starts_line = self.segment.is_none() && self.line_hands_on;
        let lead = std::mem::take(&mut self.leading_shift);
        let lead_dots = if lead == Length::ZERO {
            Length::ZERO
        } else {
            share_dots(device, lead, Exact::ZERO)
        };
        let x_box = x - lead;
        let (restarted, first, rounding, share) =
            self.segment_step(device, (x_box, advance + lead), segment);
        // A distance at the drawn size.
        let scale = self.scale;
        let at_drawn_size = move |distance: Length| drawn_distance(scale, distance);
        // The step from the glyph before counts at the drawn size of that glyph on a target
        // whose profile says so.
        // quirk: DeviceAdvance (src/quirks.rs)
        let before_scale = std::mem::replace(&mut self.before_scale, scale);
        let out_scale = match device.quirks.device_advance {
            crate::quirks::DeviceAdvance::ExactAdvances => scale,
            crate::quirks::DeviceAdvance::ExtrasOnTheirOwn => before_scale,
        };
        let step_with =
            move |distance: Length, bias: Length| device.snap(at_drawn_size(distance) + bias);
        // A glyph that steps without the bias rounds its own step and the step to the glyph
        // after it so.
        let without_bias = std::mem::take(&mut self.without_bias);
        let before_without_bias = std::mem::replace(&mut self.before_without_bias, without_bias);
        let unbiased = |without: bool| if without { Length::ZERO } else { bias };
        let counted = rounding.plus(share);
        let before_share = std::mem::replace(&mut self.before_share, share);
        let extra = std::mem::take(&mut self.extra);
        let stretched = std::mem::take(&mut self.stretched);
        let measured_dots = self.measured.map(|(width, _)| device.dots(width));
        let widens = std::mem::take(&mut self.measured).map_or(Length::ZERO, |(width, alone)| {
            device.dots(width) - step_with(alone, unbiased(without_bias))
        });
        let before_measured = std::mem::replace(&mut self.before_measured, measured_dots);
        let widened = std::mem::replace(&mut self.widened, widens);
        let nudge = std::mem::take(&mut self.nudge);
        let next_place = std::mem::take(&mut self.next_place);
        let short_ease = std::mem::take(&mut self.short_ease);
        let before_short_ease = std::mem::replace(&mut self.before_short_ease, short_ease);
        let (overhang, right_overhang, ease) =
            synthetic_bold_overhang(before_short_ease, short_ease);
        self.stepped = if self.previous.is_none() {
            0
        } else {
            self.stepped.saturating_add(1)
        };
        // The own step of a glyph with an extra is its width's step and its extra in
        // whole dots, as the step to the glyph after it counts them.
        let own = step_with(advance - stretched.length(), unbiased(without_bias))
            + extra_dots(device, stretched, share);
        let at = match self.previous {
            None => self.place_segment_start(
                device,
                (restarted, starts_line, next_place),
                (first, x_box, nudge, lead_dots),
                (advance + lead, own + widens + lead_dots, counted),
            ),
            Some((exact, drawn)) => {
                let justified = extra_dots(device, extra, before_share);
                let out = device.snap(
                    drawn_distance(out_scale, x_box - exact - extra.length())
                        + unbiased(before_without_bias),
                );
                let at = drawn + out + justified + widened + overhang + lead_dots;
                match next_place {
                    NextPlace::RoundedStep(step) => self.place_equation_run_step(
                        device,
                        EquationPrevGlyph {
                            exact,
                            drawn,
                            out_scale,
                            before_measured,
                            extra_dots: justified + lead_dots,
                        },
                        (x_box, extra.length(), limit),
                        step,
                    ),
                    NextPlace::Restepped => self.restepped(device, first, (x, at), counted),
                    NextPlace::NoteRefStart | NextPlace::NoteMarkStep => {
                        self.place_note_mark(device, next_place, (x, advance), (own + widens, at))
                    }
                    NextPlace::Stepped
                    | NextPlace::NearestExact
                    | NextPlace::ForwardExact
                    | NextPlace::DropDownStart
                    | NextPlace::DropDownGlyph => {
                        let right = at + own + widens + right_overhang;
                        self.checked_place(
                            device,
                            (first, x, advance),
                            (at, right),
                            (limit, ease),
                            (counted, rounding, next_place),
                        )
                    }
                }
            }
        };
        self.previous = Some((x, at));
        at
    }

    /// Places a glyph that starts a run of steps (first glyph, after a tab/gap, or segment
    /// restart) at its box start `x_box`, anchoring the segment there and shifting the drawn
    /// position by `lead_dots`.
    fn place_segment_start(
        &mut self,
        device: &Device,
        (restarted, starts_line, next_place): (Option<Restart>, bool, NextPlace),
        (first, x_box, nudge, lead_dots): (Length, Length, Length, Length),
        (advance, device_width, counted): (Length, Length, Exact),
    ) -> Length {
        let exact = restarted.map_or(x_box, |restart| restart.place);
        let carried = restarted.and_then(|restart| restart.carried);
        let nudge = if restarted.is_none() {
            nudge
        } else {
            Length::ZERO
        };
        let start_place = exact + carried.unwrap_or(Length::ZERO) + nudge;
        // A glyph whose counted place was rounded up onto a half dot lies below it, and goes to
        // the dot below: one half-EMU less moves only a place on a half dot.
        let at_box = if restarted.is_some_and(|restart| restart.rounded_up) {
            device.snap(start_place - Length::from_units(1))
        } else {
            device.snap(start_place)
        };
        self.start_place = Some(start_place);
        if carried.is_some() || starts_line {
            self.start = at_box - exact;
        }
        self.shift = at_box - tied_place(device, first, x_box);
        self.set_first_anchor(
            next_place,
            (x_box, at_box),
            (advance, device_width),
            counted,
        );
        self.checked = None;
        at_box + lead_dots
    }

    /// Sets the anchor and drift for the first glyph of a run of steps; a note mark glyph
    /// advances the anchor by its device width without adding drift.
    fn set_first_anchor(
        &mut self,
        next_place: NextPlace,
        (x, at): (Length, Length),
        (advance, device_width): (Length, Length),
        counted: Exact,
    ) {
        if matches!(
            next_place,
            NextPlace::NoteRefStart | NextPlace::NoteMarkStep
        ) {
            self.anchor = (x + advance, at + device_width);
            self.drift = Exact::ZERO;
        } else {
            self.anchor = (x, at);
            self.drift = counted;
        }
    }

    /// Places a glyph of an auto-numbered footnote or endnote reference or own mark: snaps the
    /// reference's first glyph to the nearest exact dot, steps all later glyphs by pure device
    /// width without edge-check moves, and advances the edge-check anchor by the glyph's device
    /// width.
    fn place_note_mark(
        &mut self,
        device: &Device,
        next_place: NextPlace,
        (x, advance): (Length, Length),
        (device_width, at): (Length, Length),
    ) -> Length {
        let placed = if next_place == NextPlace::NoteRefStart {
            self.end(device, x).unwrap_or(at)
        } else {
            at
        };
        if let Some(segment) = &mut self.segment {
            segment.first += advance;
            segment.counted += device_width;
        }
        self.anchor.0 += advance;
        self.anchor.1 += device_width;
        self.start_place = None;
        self.checked = None;
        placed
    }

    /// Places a glyph of a `FORMDROPDOWN` form field's entry: starts the entry at the dot nearest
    /// to its counted exact place, steps each subsequent glyph by its pure device width without
    /// edge-check moves or segment restarts, and leaves the surrounding line's segment and anchor
    /// untouched until [`Self::after_drop_down`] advances them across the entry's snapped width.
    fn place_drop_down(
        &mut self,
        device: &Device,
        bias: Length,
        next_place: NextPlace,
        (x, advance): (Length, Length),
    ) -> Length {
        let _ = std::mem::take(&mut self.rounding);
        let without_bias = std::mem::take(&mut self.without_bias);
        let measured = std::mem::take(&mut self.measured);
        let _ = std::mem::take(&mut self.extra);
        let _ = std::mem::take(&mut self.stretched);
        let _ = std::mem::take(&mut self.short_ease);
        let nudge = std::mem::take(&mut self.nudge);
        let _ = std::mem::take(&mut self.share);
        self.before_share = Exact::ZERO;
        let _ = std::mem::take(&mut self.spacing);
        let _ = std::mem::take(&mut self.counted_extra);
        let _ = std::mem::take(&mut self.leading_shift);
        self.checked = None;
        self.start_place = None;
        let step_bias = if without_bias { Length::ZERO } else { bias };
        let own = device.snap(drawn_distance(self.scale, advance) + step_bias);
        let widens = measured.map_or(Length::ZERO, |(width, alone)| {
            device.dots(width) - device.snap(drawn_distance(self.scale, alone) + bias)
        });
        let step = own + widens;
        if next_place == NextPlace::DropDownStart || self.drop_down.is_none() {
            let at = self
                .end(device, x)
                .unwrap_or_else(|| device.snap(x + nudge));
            self.drop_down = Some(DropDownSpan {
                start_at: at,
                end_x: x + advance,
                width: advance,
                cursor: at + step,
            });
            at
        } else if let Some(span) = &mut self.drop_down {
            let at = span.cursor;
            span.cursor = at + step;
            span.end_x = x + advance;
            span.width += advance;
            at
        } else {
            device.snap(x + nudge)
        }
    }

    /// The place of a glyph that the steps placed at `at` from the glyph before, with its right
    /// edge at `right`: moved by the edge check, to the nearest dot of its exact place
    /// (`NextPlace::NearestExact`), or forward only to that dot (`NextPlace::ForwardExact`).
    fn checked_place(
        &mut self,
        device: &Device,
        (first, x, advance): (Length, Length, Length),
        (at, right): (Length, Length),
        (limit, short_ease): (Length, Length),
        (counted, rounding, next_place): (Exact, Exact, NextPlace),
    ) -> Length {
        // The nearest dot of the exact place, before the glyph's own rounding joins what the
        // edge check counts.
        // quirk: NoteMarkPlace::NearestExact (src/quirks.rs)
        let nearest = matches!(
            next_place,
            NextPlace::NearestExact | NextPlace::ForwardExact
        )
        .then(|| self.end(device, x))
        .flatten();
        // quirk: GlyphEdgeCheck (src/quirks.rs), whose variant the device carries.
        let (moves, edge) = match device.glyph_edge_check() {
            GlyphEdgeCheck::RoundedWithTie => {
                self.tied_moves(device, first, (x, advance), (right, limit, short_ease))
            }
            GlyphEdgeCheck::Exact => {
                self.exact_moves(device, (x, advance), counted, (right, limit, short_ease))
            }
        };
        let moves = nearest.map_or(moves, |nearest| {
            let delta = device.count(nearest - at, Rounding::HalfUp);
            if next_place == NextPlace::ForwardExact {
                delta.max(0)
            } else {
                delta
            }
        });
        self.start_place = None;
        self.checked = edge.map(|(edge, edge_thousandths)| EdgeCheck {
            edge,
            edge_thousandths,
            rounding_thousandths: rounding.thousandths(),
            moves,
        });
        at + device.dots(moves)
    }

    /// Places a glyph inside an equation's run (`EquationRunSteps::RunChecked`):
    ///
    /// 1. Steps across the previous glyph's own advance (excluding any `MATH` italic correction):
    ///    a base-height delimiter character steps by its hinted device width when available, and
    ///    every other glyph steps by its exact distance at the drawn size rounded to the nearest
    ///    dot without bias. The run's 1.5-dot edge check keeps that endpoint within `limit` of
    ///    `(x_box - ic) + shift`.
    /// 2. Across a delimiter object boundary (`clamp_forward`: entering an opening delimiter or
    ///    leaving a closing delimiter), clamps forward to `device.snap(x_box + shift)` so the new
    ///    math object never starts left of its nearest exact dot while keeping any forward push
    ///    from the previous glyph's own device width.
    /// 3. Otherwise, when the previous glyph carried a `MATH` italic correction (`ic > 0`), steps
    ///    across `ic` at the drawn size rounded to the nearest dot and applies the run's 1.5-dot
    ///    edge check against `x_box + shift`.
    fn place_equation_run_step(
        &mut self,
        device: &Device,
        prev: EquationPrevGlyph,
        (x_box, extra_len, limit): (Length, Length, Length),
        step: EquationRunStep,
    ) -> Length {
        let dist = x_box - prev.exact - extra_len;
        let ic = step.prev_italic.clamp(Length::ZERO, dist.max(Length::ZERO));
        let dist_no_ic = dist - ic;
        let own_step = if step.prev_delimiter {
            prev.before_measured
                .unwrap_or_else(|| device.snap(drawn_distance(prev.out_scale, dist_no_ic)))
        } else {
            device.snap(drawn_distance(prev.out_scale, dist_no_ic))
        };
        let prev_end = self.run_checked_place(
            device,
            prev.drawn + own_step + prev.extra_dots,
            (x_box - ic) + step.shift,
            limit,
        );
        if step.clamp_forward {
            let snapped = device.snap(x_box + step.shift);
            let at = prev_end.max(snapped);
            if at != prev_end {
                let edge = prev_end - (x_box + step.shift);
                let delta = device.count(at - prev_end, Rounding::HalfUp);
                self.checked = Some(EdgeCheck {
                    edge,
                    edge_thousandths: edge.units().saturating_mul(THOUSANDTHS),
                    rounding_thousandths: 0,
                    moves: delta,
                });
            }
            at
        } else if ic != Length::ZERO {
            let ic_step = device.snap(drawn_distance(prev.out_scale, ic));
            self.run_checked_place(device, prev_end + ic_step, x_box + step.shift, limit)
        } else {
            prev_end
        }
    }

    /// The place of a glyph of an equation's run that the steps placed at `at`, moved one dot
    /// left when it lies more than `limit` right of `exact`, its exact place moved by the run's
    /// whole dots, or one dot right when it lies `limit` or more left of it.
    fn run_checked_place(
        &mut self,
        device: &Device,
        at: Length,
        exact: Length,
        limit: Length,
    ) -> Length {
        let edge = at - exact;
        let moves = moves(edge > limit, edge <= Length::ZERO - limit);
        self.start_place = None;
        self.checked = Some(EdgeCheck {
            edge,
            edge_thousandths: edge.units().saturating_mul(THOUSANDTHS),
            rounding_thousandths: 0,
            moves,
        });
        at + device.dots(moves)
    }

    /// The place of a glyph, whose exact place is `x`, at its step `at` from the glyph before
    /// without the edge check's move: both the edge check and subsequent segment restarts count
    /// the exact places after it from that dot, as from a glyph that started the steps
    /// ([`Self::restart_at_step`]).
    fn restepped(
        &mut self,
        device: &Device,
        first: Length,
        (x, at): (Length, Length),
        counted: Exact,
    ) -> Length {
        self.start = at - x;
        self.shift = at - tied_place(device, first, x);
        self.anchor = (x, at);
        self.drift = counted;
        self.checked = None;
        self.start_place = None;
        self.stepped = 0;
        at
    }

    /// What the edge check counts beside the share of the glyph that the steps place now: the
    /// excess that [`Self::with_counted_share`] gave, unless the steps started again after a
    /// stretched space, and nothing for a glyph that is no stretched space.
    fn counted_share(&mut self) -> Exact {
        match (self.share.take(), self.share_count) {
            (Some(excess), ShareCount::Before | ShareCount::Counting) => {
                self.share_count = ShareCount::Counting;
                excess
            }
            _ => Exact::ZERO,
        }
    }

    /// The dots by which the edge check `GlyphEdgeCheck::RoundedWithTie` moves the glyph whose
    /// exact place is `x` and whose advance is `advance`, where its right edge on the device is
    /// `right`: -1 when the edge ends more than `limit` past its exact edge, 1 when it ends
    /// `limit` less `ease` or more short of it, else 0, with how far it ends past that exact
    /// edge in half-EMUs and in thousandths of a half-EMU. The exact places count from the
    /// segment's first glyph `first` at the device's rounded dots per point, from the advances
    /// as F-Office keeps them, and an edge within the tie of a limit counts as on it.
    fn tied_moves(
        &self,
        device: &Device,
        first: Length,
        (x, advance): (Length, Length),
        (right, limit, ease): (Length, Length, Length),
    ) -> (i64, Option<(Length, i64)>) {
        let (numerator, denominator) = device.exact_scale();
        let exact = tied_place(device, first, x) + (advance * numerator).div_round(denominator);
        let edge = right - (exact + self.shift);
        // An edge that F-Office's rounded lengths leave just off the limit lies on it in
        // Word's exact arithmetic.
        let moves = moves(
            edge > limit + params::GLYPH_EDGE_TIE,
            edge <= ease - limit + params::GLYPH_EDGE_TIE,
        );
        (
            moves,
            Some((edge, edge.units().saturating_mul(THOUSANDTHS))),
        )
    }

    /// The dots by which the edge check `GlyphEdgeCheck::Exact` moves the glyph whose exact
    /// place is `x`, whose advance is `advance` and whose advance rounding took `rounding`
    /// from, where its right edge on the device is `right`, with the limit `limit` and the ease
    /// `ease` of its short side, as [`Self::tied_moves`] says with no tie, with how far the edge
    /// ends past its exact edge to the nearest half-EMU and to the nearest thousandth of a
    /// half-EMU. The exact places count from the glyph that started the steps, at the device's
    /// rounded dots per point, with what rounding took from the advances since that glyph and
    /// from the glyph's own, and the edge compares with the limits exactly.
    fn exact_moves(
        &mut self,
        device: &Device,
        (x, advance): (Length, Length),
        rounding: Exact,
        (right, limit, ease): (Length, Length, Length),
    ) -> (i64, Option<(Length, i64)>) {
        // The edge and the limits count in fractions of a half-EMU with more than 64 bits.
        let (anchor, from) = self.anchor;
        let lost = self.drift.plus(rounding);
        let (counted, per) = lost.counted(x - anchor + advance, device.exact_scale());
        let edge = i128::from((right - from).units()) * per - counted;
        self.drift = lost;
        let near = i64::try_from(div_round_i128(edge, per))
            .ok()
            .map(Length::from_units);
        let thousandths = i64::try_from(div_round_i128(edge * i128::from(THOUSANDTHS), per)).ok();
        let short = i128::from((limit - ease).units()) * per;
        let limit = i128::from(limit.units()) * per;
        let two_dots = i128::from(device.dots(2).units()) * per;
        let delta = if edge > limit {
            -(1 + (edge - limit - 1) / two_dots)
        } else if edge <= -short {
            // The synthetic bold short-side ease (`ease`) lowers the 0 -> +1 threshold from
            // `-limit` to `-(limit - ease)`, while multi-dot moves (+2, +3, ...) keep their
            // standard `-limit - 2k` dot boundaries.
            1 + (-limit - edge).max(0) / two_dots
        } else {
            0
        };
        let delta = i64::try_from(delta).unwrap_or_else(|_| moves(edge > limit, edge <= -short));
        (delta, near.zip(thousandths))
    }
}

/// The exact place of a glyph at `x` that starts the segment after `segment`, under
/// `RestartCount::EdgeCheckPlaces`: from the counted place of the segment's first glyph, with
/// the distance from that glyph plus what the edge check counted beside the rounded advances of
/// the segment's glyphs before it (`rounding`: what rounding took from those advances and the
/// counted shares of its stretched spaces), at the device's rounded dots per point, to the
/// nearest half-EMU, with whether that rounding went up.
/// `None` for a place beyond the range of an `i64`, which a line within `Length::FILE_LIMIT`
/// cannot reach.
fn exact_restart_place(
    device: &Device,
    segment: Segment,
    x: Length,
    rounding: Exact,
) -> Option<(Length, bool)> {
    let (counted, per) = rounding.counted(x - segment.first, device.exact_scale());
    let distance = div_round_i128(counted, per);
    let rounded_up = counted < distance * per;
    i64::try_from(distance)
        .ok()
        .map(|distance| (segment.counted + Length::from_units(distance), rounded_up))
}

/// A glyph's extra `extra` in whole dots of `device`, as the device steps it apart from the
/// glyph's width: a justified space's share at the scale of the edge check's exact places
/// ([`Device::exact_scale`]) to the nearest dot, a half dot up, a character spacing alone
/// as the quirk `DeviceAdvance` says, a share with a spacing summed or each on its own as it
/// says, and any section character-grid pitch truncated toward zero.
fn extra_dots(device: &Device, extra: GlyphExtra, share_excess: Exact) -> Length {
    let base = match (extra.share != Length::ZERO, extra.spacing != Length::ZERO) {
        (false, false) => Length::ZERO,
        (true, false) => share_dots(device, extra.share, share_excess),
        (false, true) => spacing_dots(device, extra.spacing),
        // quirk: DeviceAdvance (src/quirks.rs)
        (true, true) => match device.quirks.device_advance {
            crate::quirks::DeviceAdvance::ExactAdvances => {
                share_dots(device, extra.share + extra.spacing, share_excess)
            }
            crate::quirks::DeviceAdvance::ExtrasOnTheirOwn => {
                share_dots(device, extra.share, share_excess) + spacing_dots(device, extra.spacing)
            }
        },
    };
    let doubled = if extra.doubled_cell == Length::ZERO {
        Length::ZERO
    } else {
        spacing_dots(device, extra.doubled_cell) * 2
    };
    let pitch = if extra.grid_pitch == Length::ZERO {
        Length::ZERO
    } else if extra.grid_pitch_doubled {
        device.dots(device.count(extra.grid_pitch.div_toward_zero(2), Rounding::TowardZero)) * 2
    } else {
        device.dots(device.count(extra.grid_pitch, Rounding::TowardZero))
    };
    base + doubled + pitch
}

/// A justified space's share `length` (with any counted-share `excess` under
/// `EdgeShares::ExactFree`) at the edge check's scale, to the nearest dot of `device`, a half dot
/// up. When `excess` is non-zero, rounds the scaled rational directly to whole dots so intermediate
/// half-EMU rounding cannot flip a share just below half a dot onto the dot above.
fn share_dots(device: &Device, length: Length, excess: Exact) -> Length {
    let scale = device.exact_scale();
    if excess == Exact::ZERO {
        device.snap((length * scale.0).div_round(scale.1))
    } else {
        let (numerator, denominator) = excess.counted(length, scale);
        device.count_exact(numerator, denominator).map_or_else(
            || device.snap((length * scale.0).div_round(scale.1)),
            |dots| device.dots(dots),
        )
    }
}

/// A character spacing `length` alone, to whole dots of `device` as the quirk `DeviceAdvance`
/// says: a half dot up, or away from zero.
fn spacing_dots(device: &Device, length: Length) -> Length {
    // quirk: DeviceAdvance (src/quirks.rs)
    match device.quirks.device_advance {
        crate::quirks::DeviceAdvance::ExactAdvances => device.snap(length),
        crate::quirks::DeviceAdvance::ExtrasOnTheirOwn => device.snap_half_away(length),
    }
}

/// What a glyph's extra holds, which the steps add in whole dots apart from the glyph's width
/// ([`EdgeSteps::after_extra`], [`EdgeSteps::with_extra`]): the glyph's width and its extras
/// round apart. Lengths are negative when the extra narrows the glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlyphExtra {
    /// A justified space's share of the line's free space.
    share: Length,
    /// A run's character spacing, kerning, or East Asian auto-space stepped on its own.
    spacing: Length,
    /// One cell of a doubled full-width character spacing (`FullWidthSpacing::Twice`), stepped in
    /// whole dots once per cell (`2 * spacing_dots(doubled_cell)`).
    doubled_cell: Length,
    /// A section character-grid pitch (`w:docGrid/@w:charSpace`) stepped on its own, truncated
    /// toward zero to whole dots (once per half-cell when `grid_pitch_doubled` is set).
    grid_pitch: Length,
    /// Whether `grid_pitch` spans two half-cells (`FullWidthSpacing::Twice` on a full-width
    /// character-grid cell), stepping as `2 * trunc(grid_pitch / 2)`.
    grid_pitch_doubled: bool,
}

impl GlyphExtra {
    /// No extra.
    pub const NONE: Self = Self {
        share: Length::ZERO,
        spacing: Length::ZERO,
        doubled_cell: Length::ZERO,
        grid_pitch: Length::ZERO,
        grid_pitch_doubled: false,
    };

    /// A run's character spacing alone, which steps on its own.
    #[must_use]
    pub const fn spacing(spacing: Length) -> Self {
        Self {
            spacing,
            ..Self::NONE
        }
    }

    /// A justified space's share of the line's free space.
    #[cfg(test)]
    #[must_use]
    pub const fn justified(share: Length) -> Self {
        Self {
            share,
            ..Self::NONE
        }
    }

    /// The extra of a glyph that carries the share `stretch` of a justified line's free space
    /// and the character spacing `spacing`.
    #[must_use]
    pub const fn of(share: Length, spacing: Length) -> Self {
        Self {
            share,
            spacing,
            doubled_cell: Length::ZERO,
            grid_pitch: Length::ZERO,
            grid_pitch_doubled: false,
        }
    }

    /// Attaches one cell of a doubled full-width character spacing (`FullWidthSpacing::Twice`)
    /// stepped in whole dots once per cell.
    #[must_use]
    pub const fn with_doubled_cell(mut self, cell: Length) -> Self {
        self.doubled_cell = cell;
        self
    }

    /// Attaches a section character-grid pitch (`w:docGrid/@w:charSpace`) stepped on its own.
    #[must_use]
    pub const fn with_grid_pitch(mut self, grid_pitch: Length) -> Self {
        self.grid_pitch = grid_pitch;
        self.grid_pitch_doubled = false;
        self
    }

    /// Attaches a full-width section character-grid pitch under `FullWidthSpacing::Twice`,
    /// stepped in whole dots once per half-cell (`2 * trunc(grid_pitch / 2)`).
    #[must_use]
    pub const fn with_doubled_grid_pitch(mut self, grid_pitch: Length) -> Self {
        self.grid_pitch = grid_pitch;
        self.grid_pitch_doubled = true;
        self
    }

    /// The length of the extra.
    #[must_use]
    pub fn length(self) -> Length {
        self.share + self.spacing + self.doubled_cell * 2 + self.grid_pitch
    }
}

/// What a glyph's character spacing `spacing` adds to its exact advance in the edge check and the
/// restarts of `device`, as the quirk `CharacterSpacingCount` says: nothing under `Exact`, and
/// under `NearestUnit` the nearest whole number of units of
/// `params::CHARACTER_SPACING_UNITS_PER_POINT`, half away from zero, less the spacing.
fn spacing_excess(device: &Device, spacing: Length) -> Exact {
    match device.quirks.character_spacing_count {
        crate::quirks::CharacterSpacingCount::Exact => Exact::ZERO,
        crate::quirks::CharacterSpacingCount::NearestUnit => {
            let per_point = i128::from(Length::UNITS_PER_POINT);
            let units = i128::from(params::CHARACTER_SPACING_UNITS_PER_POINT);
            let scaled = i128::from(spacing.units()) * units;
            let whole = (scaled.abs() * 2 + per_point).div_euclid(per_point * 2);
            let whole = if scaled < 0 { -whole } else { whole };
            Exact::reduced(whole * per_point - scaled, units)
        }
    }
}

/// What the edge check of `device` counts in a glyph's exact advance beside its character
/// spacing `spacing` ([`spacing_excess`]), as a numerator over a positive denominator in
/// half-EMUs.
#[must_use]
pub fn counted_spacing_excess(device: &Device, spacing: Length) -> (i64, i64) {
    let excess = spacing_excess(device, spacing);
    match (i64::try_from(excess.lost), i64::try_from(excess.per)) {
        (Ok(lost), Ok(per)) => (lost, per),
        _ => (0, 1),
    }
}

/// The exact place `x` as the edge check `GlyphEdgeCheck::RoundedWithTie` counts it: from the
/// segment's first glyph `first` at the device's rounded dots per point.
fn tied_place(device: &Device, first: Length, x: Length) -> Length {
    let (numerator, denominator) = device.exact_scale();
    first + ((x - first) * numerator).div_round(denominator)
}

/// The synthetic bold overhang adjustments `(step_out, right_edge, short_ease)` for a step from a
/// glyph with `before` to one with `current` (`SyntheticBoldWidth::CountsAFontUnit`):
/// - entering synthetic bold adds `current` (one dot) to the glyph's right edge in the check;
/// - leaving synthetic bold adds `before` (one dot) to the step out of the synthetic bold glyph;
/// - staying inside synthetic bold keeps `current` as the short-side ease of the edge check.
const fn synthetic_bold_overhang(before: Length, current: Length) -> (Length, Length, Length) {
    match (before.units() != 0, current.units() != 0) {
        (false, false) => (Length::ZERO, Length::ZERO, Length::ZERO),
        (false, true) => (Length::ZERO, current, Length::ZERO),
        (true, false) => (before, Length::ZERO, Length::ZERO),
        (true, true) => (Length::ZERO, Length::ZERO, current),
    }
}

/// The dots by which the edge check moves a glyph: -1 when its edge ends too far past its
/// exact edge (`past`), 1 when it ends too far short of it (`short`), else 0.
const fn moves(past: bool, short: bool) -> i64 {
    if past {
        -1
    } else if short {
        1
    } else {
        0
    }
}

/// A length of the edge check in half-EMUs, kept exact: `lost / per`, with `per` positive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Exact {
    lost: i128,
    per: i128,
}

impl Default for Exact {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Exact {
    const ZERO: Self = Self { lost: 0, per: 1 };

    /// `lost / per`, or zero for a denominator that is not positive.
    fn new(lost: i64, per: i64) -> Self {
        if per <= 0 {
            return Self::ZERO;
        }
        Self::reduced(i128::from(lost), i128::from(per))
    }

    fn reduced(lost: i128, per: i128) -> Self {
        let (lost, per) = lowest_terms(lost, per);
        Self { lost, per }
    }

    /// The length in thousandths of a half-EMU, to the nearest thousandth.
    fn thousandths(self) -> i64 {
        i64::try_from(div_round_i128(
            self.lost * i128::from(THOUSANDTHS),
            self.per,
        ))
        .unwrap_or(0)
    }

    /// The length to the nearest half-EMU.
    fn rounded(self) -> Length {
        Length::from_units(i64::try_from(div_round_i128(self.lost, self.per)).unwrap_or(0))
    }

    /// The sum of two lengths.
    fn plus(self, other: Self) -> Self {
        Self::reduced(
            self.lost * other.per + other.lost * self.per,
            self.per * other.per,
        )
    }

    /// The length `length` plus this one, scaled by `numerator / denominator`, as a numerator
    /// in half-EMUs over the denominator that it returns.
    fn counted(self, length: Length, (numerator, denominator): (i64, i64)) -> (i128, i128) {
        let numerator = i128::from(numerator) * (i128::from(length.units()) * self.per + self.lost);
        (numerator, i128::from(denominator) * self.per)
    }
}

#[cfg(test)]
pub(in crate::grid) mod tests {
    use crate::grid::{Device, EdgeSteps, GlyphExtra};
    use crate::quirks::{CharacterSpacingCount, DeviceAdvance, GlyphEdgeCheck};
    use f_office_units::Length;

    #[test]
    fn ends_a_line_at_its_exact_end_counted_from_the_segments_first_dot() {
        let device = Device::per_inch(600).unwrap();
        let unit = device.dots(1).units();
        let u = Length::from_units;
        let mut edge = EdgeSteps::default();
        // No glyph: no end.
        assert_eq!(edge.end(&device, u(unit * 5)), None);
        // The first glyph lies 0.4 dots past a dot and goes down to it, so the exact end
        // counts from that dot: 52.2 dots from the exact start are dot 52 from the first
        // glyph's dot, where the exact end alone, 62.6 dots, would round to dot 63.
        let start = unit * 10 + unit * 4 / 10;
        let numbers = (u(254), u(9525), u(unit * 1024));
        let at = edge.place(&device, numbers, u(start), u(unit * 20));
        assert_eq!(at, u(unit * 10));
        let end = edge.end(&device, u(start + unit * 52 + unit * 2 / 10));
        assert_eq!(end, Some(u(unit * 62)));
    }

    /// Segments of 256 pt.
    pub(in crate::grid) const SEGMENT: i64 = 256 * Length::UNITS_PER_POINT;

    /// The bias, the limit and the segment of the tests' device of 600 dots per inch: 0.005 pt,
    /// 0.18 pt and 1,024 dots, as [`EdgeSteps::place`] takes them.
    pub(in crate::grid) const NUMBERS_AT_600_DPI: (Length, Length, Length) = (
        Length::from_units(127),
        Length::from_units(4_572),
        Length::from_units(1_024 * 3_048),
    );

    /// A bias of 0.01 pt and a limit of 0.375 pt on a device of 288 dots per inch, with
    /// segments of `segment` half-EMUs, as [`EdgeSteps::place`] takes them.
    pub(in crate::grid) const fn quarter_numbers(segment: i64) -> (Length, Length, Length) {
        (
            Length::from_units(254),
            Length::from_units(9525),
            Length::from_units(segment),
        )
    }

    /// The places of `count` copies of a glyph of `advance` half-EMUs from 72 pt, in hundredths
    /// of a point from the first, on a device of 288 dots per inch with a bias of 0.01 pt and a
    /// limit of 0.375 pt, and segments of `segment` half-EMUs, under the edge check with the tie
    /// (`GlyphEdgeCheck::RoundedWithTie`).
    pub(in crate::grid) fn quarter_places(advance: i64, count: usize, segment: i64) -> Vec<i64> {
        checked_quarter_places(
            GlyphEdgeCheck::RoundedWithTie,
            (advance, None),
            count,
            segment,
        )
    }

    /// [`quarter_places`] under the edge check `check`, of a glyph whose advance rounding took
    /// `rounding` from, as a numerator over a denominator in half-EMUs.
    fn checked_quarter_places(
        check: GlyphEdgeCheck,
        (advance, rounding): (i64, Option<(i64, i64)>),
        count: usize,
        segment: i64,
    ) -> Vec<i64> {
        let device = Device::per_inch_with(288, |p| p.with_variant(check));
        let mut edge = EdgeSteps::default();
        let start = 72 * Length::UNITS_PER_POINT;
        let u = Length::from_units;
        let places: Vec<i64> = (0..count)
            .map(|k| {
                let x = start + i64::try_from(k).unwrap() * advance;
                edge.with_advance_rounding(rounding);
                edge.place(&device, quarter_numbers(segment), u(x), u(advance))
                    .units()
            })
            .collect();
        places
            .iter()
            .map(|p| (p - places[0]) * 100 / Length::UNITS_PER_POINT)
            .collect()
    }

    #[test]
    fn puts_a_told_glyph_on_the_dot_nearest_to_its_exact_place() {
        // Glyphs of 48.4 dots on a device of 600 dots per inch under the exact edge check step
        // 48 dots each. The third lies 96 dots from the first, 0.8 dots short of its exact
        // place and inside the edge check's limit, so the steps keep it there; the edge check
        // moves the fourth, 1.6 dots short, one dot right. Told to, the third goes to dot 97,
        // the nearest to its exact place, and the fourth steps 48 dots from there.
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = device.dots(1).units();
        let advance = dot * 484 / 10;
        let u = Length::from_units;
        let places = |told: Option<i64>| {
            let mut edge = EdgeSteps::default();
            (0..4)
                .map(|k| {
                    if Some(k) == told {
                        edge.at_nearest_exact();
                    }
                    let at = edge.place(&device, NUMBERS_AT_600_DPI, u(k * advance), u(advance));
                    at.units() / dot
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(places(None), [0, 48, 96, 145]);
        assert_eq!(places(Some(2)), [0, 48, 97, 145]);
    }

    #[test]
    fn counts_a_later_told_glyph_from_the_glyph_that_started_the_steps() {
        // Glyphs of 48.3 dots on a device of 600 dots per inch under the exact edge check. Told
        // to, the third, 96.6 dots from the first, goes to dot 97, and the steps go on: the
        // fifth, 193.2 dots from the first, goes to dot 193, as the first glyph counts it. Had
        // the steps started again at the third, its dot would count the fifth 96.6 dots on, at
        // 193.6 dots, and the fifth would go to dot 194.
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = device.dots(1).units();
        let advance = dot * 483 / 10;
        let u = Length::from_units;
        let places = |restart_at_third: bool| {
            let mut edge = EdgeSteps::default();
            let places = (0..5)
                .map(|k| {
                    if k == 2 && restart_at_third {
                        edge.restart();
                    } else if k == 2 || k == 4 {
                        edge.at_nearest_exact();
                    }
                    let at = edge.place(&device, NUMBERS_AT_600_DPI, u(k * advance), u(advance));
                    at.units() / dot
                })
                .collect::<Vec<_>>();
            (places, edge.started())
        };
        assert_eq!(places(false), (vec![0, 48, 97, 145, 193], false));
        assert_eq!(places(true).0, [0, 48, 97, 145, 194]);
    }

    #[test]
    fn goes_across_an_equation_as_one_piece_of_whole_dots() {
        // Glyphs of 48.3 dots on a device of 600 dots per inch under the exact edge check, with
        // an equation of 51.4 dots after the second: its glyph goes to dot 97, the dot nearest to
        // 96.6 dots. Across the equation as one piece of 51 whole dots, the glyph after it steps
        // to dot 148, and a later told glyph, 244.6 dots from the first, counts from the
        // equation's end: 51 dots and 193.2 exact dots, at 244.2, so it goes to dot 244. Counted
        // with the equation's exact width, it lies at 244.6 and goes to dot 245.
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = device.dots(1).units();
        let advance = dot * 483 / 10;
        let equation = dot * 514 / 10;
        let u = Length::from_units;
        let places = |across: bool| {
            let mut edge = EdgeSteps::default();
            let at = |edge: &mut EdgeSteps, x: i64, width: i64| {
                edge.place(&device, NUMBERS_AT_600_DPI, u(x), u(width))
                    .units()
                    / dot
            };
            let mut places = vec![at(&mut edge, 0, advance), at(&mut edge, advance, advance)];
            let before = edge;
            edge.at_nearest_exact();
            places.push(at(&mut edge, 2 * advance, equation));
            let end = 2 * advance + equation;
            if across {
                edge = before;
                edge.over_equation(&device, (u(2 * advance), u(places[2] * dot)), u(end));
            }
            places.push(at(&mut edge, end, advance));
            places.push(at(&mut edge, end + advance, advance));
            edge.at_nearest_exact();
            places.push(at(&mut edge, end + 2 * advance, advance));
            places
        };
        assert_eq!(places(true), [0, 48, 97, 148, 196, 244]);
        assert_eq!(places(false)[5], 245);
    }

    #[test]
    fn counts_a_stretched_spaces_excess_until_a_tab_or_gap() {
        // Glyphs of 48.4 dots on a device of 600 dots per inch under the exact edge check: the
        // fourth's right edge lies 1.6 dots short of its exact edge, and the check moves it one
        // dot right. An excess of -0.25 dots in the exact advance of the second, a stretched
        // space, leaves the fourth 1.35 dots short, and the check keeps it.
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = device.dots(1).units();
        let advance = dot * 484 / 10;
        let u = Length::from_units;
        // `start` is the glyph before which the steps start again, and whether at a tab.
        let places = |shares: [Option<(i128, i128)>; 4], start: Option<(usize, bool)>| {
            let mut edge = EdgeSteps::default();
            shares
                .iter()
                .enumerate()
                .map(|(k, share)| {
                    match start {
                        Some((at, false)) if at == k => edge.restart(),
                        Some((at, true)) if at == k => edge.tab(),
                        _ => {}
                    }
                    edge.with_counted_share(*share);
                    let x = i64::try_from(k).unwrap() * advance;
                    edge.place(&device, NUMBERS_AT_600_DPI, u(x), u(advance))
                        .units()
                        / dot
                })
                .collect::<Vec<_>>()
        };
        let narrow = Some((-i128::from(dot) / 4, 1));
        assert_eq!(places([None; 4], None), [0, 48, 96, 145]);
        assert_eq!(places([None, narrow, None, None], None), [0, 48, 96, 144]);
        // The steps start again at the third glyph, which goes to dot 97, the nearest to its
        // exact place. The fourth then lies 0.8 dots short of its exact edge, and an excess of
        // 0.8 dots in its own advance makes the check move it: the restart of a segment does not
        // end the count, after a stretched space or not.
        let wide = Some((i128::from(dot) * 4 / 5 + 1, 1));
        assert_eq!(
            places([None, None, None, wide], Some((2, false))),
            [0, 48, 97, 146]
        );
        assert_eq!(
            places([None, narrow, None, wide], Some((2, false))),
            [0, 48, 97, 146]
        );
        // A tab after a stretched space ends it, and the check keeps the fourth glyph.
        assert_eq!(
            places([None, None, None, wide], Some((2, true))),
            [0, 48, 97, 146]
        );
        assert_eq!(
            places([None, narrow, None, wide], Some((2, true))),
            [0, 48, 97, 145]
        );
    }

    #[test]
    fn steps_glyphs_as_word_for_the_web_does() {
        // Carlito's i at 456 of 2,048 units and 8 pt, 1.78125 pt.
        let carried = [
            0, 175, 350, 525, 700, 875, 1050, 1225, 1400, 1575, 1750, 1950, 2125, 2300, 2475, 2650,
            2825, 3000, 3175, 3375, 3550, 3725, 3900, 4075,
        ];
        assert_eq!(quarter_places(45_244, 24, SEGMENT), carried);
        // Calibri's i at 8 pt, 470 of 2,048 units.
        let calibri = [
            0, 175, 350, 525, 725, 900, 1075, 1275, 1450, 1625, 1825, 2000, 2175,
        ];
        assert_eq!(quarter_places(46_633, 13, SEGMENT), calibri);
    }

    #[test]
    fn moves_a_glyph_whose_exact_edge_lies_exactly_on_the_limit() {
        // Calibri's n at 12 pt, 1,076 of 2,048 units, 6.3046875 pt, kept as 160,139 half-EMUs,
        // a sixteenth of a half-EMU less. The drawn glyphs fall
        // behind by 7/32 of a dot per step, and the 16th n's edge lies exactly 1.5 dots short
        // of its exact edge, where Word moves it a quarter point right.
        let places = [
            0, 625, 1250, 1875, 2500, 3125, 3775, 4400, 5025, 5650, 6275, 6925, 7550, 8175, 8800,
            9450, 10075,
        ];
        // The rounded advances leave that edge one half-EMU inside the limit, and the tie
        // counts it as on the limit.
        assert_eq!(quarter_places(160_139, 17, SEGMENT), places);
        // The exact edge check counts the sixteenth of a half-EMU that rounding took.
        let n = (160_139, Some((1, 16)));
        let exact = GlyphEdgeCheck::Exact;
        assert_eq!(checked_quarter_places(exact, n, 17, SEGMENT), places);
        // The tie of the rounded check records the edge one half-EMU inside the limit.
        let tied = GlyphEdgeCheck::RoundedWithTie;
        let mut edge = EdgeSteps::default();
        let device = Device::per_inch_with(288, |p| p.with_variant(tied));
        let numbers = quarter_numbers(SEGMENT);
        let checks: Vec<_> = (0..17)
            .map(|k| {
                let u = Length::from_units;
                edge.place(&device, numbers, u(k * 160_139), u(160_139));
                edge.take_checked()
                    .map(|check| (check.edge.units(), check.moves))
            })
            .collect();
        assert_eq!(checks[0], None);
        assert_eq!(checks[15], Some((-numbers.1.units() + 1, 1)));
        // Without it, the exact comparison keeps the glyph.
        let rounded = checked_quarter_places(exact, (160_139, None), 17, SEGMENT);
        assert_eq!(rounded[..15], places[..15]);
        assert_eq!(rounded[15], 9425);
    }

    #[test]
    fn keeps_a_glyph_whose_exact_edge_lies_just_inside_the_limit() {
        // Fourteen advances of a face of 2,048 units at 12 pt on a device of 600 dots per inch
        // (100 dots per em), drawn at random from seven advances: the last glyph's edge lies
        // 4,436 half-EMUs short of its exact edge in the sums of the rounded advances, and
        // 4,435.08 in exact arithmetic, inside the limit of 4,572 either way, so the exact edge
        // check keeps its step.
        let size = 12 * Length::UNITS_PER_POINT;
        let units = [
            909, 682, 512, 569, 1024, 512, 682, 1024, 1024, 909, 682, 1024, 1366, 682,
        ];
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let mut edge = EdgeSteps::default();
        let mut x = 0;
        let numbers = NUMBERS_AT_600_DPI;
        let places = units.map(|u| {
            let advance = f_office_units::div_round(u * size, 2048);
            edge.with_advance_rounding(Some((u * size - 2048 * advance, 2048)));
            let at = edge.place(
                &device,
                numbers,
                Length::from_units(x),
                Length::from_units(advance),
            );
            x += advance;
            at.units() / device.dots(1).units()
        });
        assert_eq!(
            places,
            [
                0, 44, 77, 102, 130, 180, 205, 238, 288, 338, 382, 415, 465, 532
            ]
        );
        // The check records how far short of its exact edge the last glyph's edge ends, to the
        // nearest half-EMU, and that it keeps the glyph; the record is read once.
        let checked = edge
            .take_checked()
            .map(|check| (check.edge.units(), check.moves));
        assert_eq!(checked, Some((-4_435, 0)));
        assert_eq!(edge.take_checked(), None);
    }

    #[test]
    fn steps_a_glyph_by_its_measured_device_width() {
        // Times New Roman's I at 11 pt, 682 of 2,048 units, 14.652 dots of a quarter point:
        // the device steps it by 14 dots, and the glyph falls
        // short of its exact edge until it moves a dot right. With the advance rounded, 15
        // dots, it runs ahead until it moves a dot left.
        let device = Device::per_inch(288).unwrap();
        let advance = Length::from_units(93_042);
        let numbers = quarter_numbers(SEGMENT);
        let dots = |measured: Option<(i64, Length)>| -> Vec<i64> {
            let mut edge = EdgeSteps::default();
            (0..6)
                .map(|k| {
                    edge.with_device_width(measured);
                    edge.place(&device, numbers, advance * k, advance).units()
                        / device.dots(1).units()
                })
                .collect()
        };
        assert_eq!(dots(None), [0, 15, 30, 45, 59, 74]);
        assert_eq!(dots(Some((14, advance))), [0, 14, 29, 44, 58, 73]);
        // A measured width counts for its own glyph only.
        let mut edge = EdgeSteps::default();
        edge.with_device_width(Some((14, advance)));
        let first = edge.place(&device, numbers, Length::ZERO, advance);
        let second = edge.place(&device, numbers, advance, advance);
        let third = edge.place(&device, numbers, advance * 2, advance);
        assert_eq!(
            [first, second, third].map(|p| p.units() / device.dots(1).units()),
            [0, 14, 29]
        );
    }

    #[test]
    fn steps_to_the_nearest_dot_without_the_widening_of_the_glyph_before() {
        // Two glyphs of 14.4 dots of a quarter point, the first widened to 15 dots: the second
        // steps 15 dots from it, its advance rounded with the bias and the dot that the first
        // widens. Stepped to the nearest dot, it steps 14 dots, the distance rounded alone.
        let device = Device::per_inch(288).unwrap();
        let advance = Length::from_units(91_440);
        let numbers = quarter_numbers(SEGMENT);
        let second = |nearest: bool| -> i64 {
            let mut edge = EdgeSteps::default();
            edge.with_device_width(Some((15, advance)));
            edge.place(&device, numbers, Length::ZERO, advance);
            if nearest {
                edge.step_to_nearest_dot();
                edge.without_bias(true);
            }
            edge.place(&device, numbers, advance, advance).units() / device.dots(1).units()
        };
        assert_eq!(second(false), 15);
        assert_eq!(second(true), 14);
    }

    #[test]
    fn steps_a_glyph_without_the_bias_by_its_distance_at_the_nearest_dot() {
        // A glyph whose exact advance is 23.461 dots of a quarter point, as Calibri's glyph 18
        // at 11 pt: with the bias of 0.04 dot it steps 24 dots and
        // moves a dot left at every other glyph, and without it 23 dots and a dot right.
        let device = Device::per_inch(288).unwrap();
        let advance = Length::from_units(148_977);
        let dots = |without: &[bool]| -> Vec<i64> {
            let mut edge = EdgeSteps::default();
            (0..)
                .zip(without)
                .map(|(k, &without)| {
                    edge.without_bias(without);
                    edge.place(&device, quarter_numbers(SEGMENT), advance * k, advance)
                        .units()
                        / device.dots(1).units()
                })
                .collect()
        };
        assert_eq!(dots(&[false; 6]), [0, 24, 47, 71, 94, 118]);
        assert_eq!(dots(&[true; 6]), [0, 23, 46, 70, 93, 117]);
        // The step out of a glyph takes that glyph's rounding, and its own step in the edge
        // check takes its own.
        assert_eq!(dots(&[true, false, false]), [0, 23, 47]);
        assert_eq!(dots(&[false, true, true]), [0, 24, 47]);
    }

    #[test]
    fn steps_a_glyph_of_an_equation_run_by_its_rounded_distance_and_the_run_check() {
        // A glyph whose exact advance is 23.461 dots of a quarter point: stepped as other text,
        // with the bias, it steps 24 dots and the edge check moves it a dot left at every other
        // glyph. Stepped by its rounded distance, it steps 23 dots each time, until it lies 1.5
        // dots or more left of its exact place moved by the run's whole dots: then it moves a
        // dot right. With no whole dots, the fifth glyph lies 1.844 dots left of 93.844 and
        // moves to 93; with one, the third lies 1.922 dots left of 47.922 and moves to 47.
        let device = Device::per_inch(288).unwrap();
        let advance = Length::from_units(148_977);
        let dots = |run: Option<i64>, segment: i64| -> Vec<i64> {
            let mut edge = EdgeSteps::default();
            (0..6)
                .map(|k| {
                    if let Some(shift) = run.filter(|_| k > 0) {
                        edge.at_rounded_step(device.dots(shift));
                    }
                    edge.place(&device, quarter_numbers(segment), advance * k, advance)
                        .units()
                        / device.dots(1).units()
                })
                .collect()
        };
        assert_eq!(dots(None, SEGMENT), [0, 24, 47, 71, 94, 118]);
        assert_eq!(dots(Some(0), SEGMENT), [0, 23, 46, 69, 93, 116]);
        assert_eq!(dots(Some(1), SEGMENT), [0, 23, 47, 70, 94, 117]);
        // A segment of 50 dots does not start the steps again at the glyph that passes its end,
        // which would go to the dot nearest to its exact place, one of 47, 70, 94 and 117.
        assert_eq!(
            dots(Some(0), 50 * device.dots(1).units()),
            [0, 23, 46, 69, 93, 116]
        );
    }

    #[test]
    fn steps_delimiter_edges_by_device_width_separate_italic_and_forward_clamp() {
        use super::EquationRunStep;
        let device = Device::per_inch(600).unwrap();
        let dot = device.dots(1).units();
        let u = Length::from_units;
        let numbers = NUMBERS_AT_600_DPI;
        let x0 = Length::from_points(72).unwrap();

        // 1. After a base-height delimiter character: steps by its hinted device width (52 dots)
        // even when its drawn advance (51.499 dots) rounds to 51.
        let brace_adv = u(156_967); // 51.498 dots
        let mut edge = EdgeSteps::default();
        edge.with_device_width(Some((52, brace_adv)));
        let at0 = edge.place(&device, numbers, x0, brace_adv);
        edge.at_equation_run_step(EquationRunStep {
            shift: Length::ZERO,
            prev_delimiter: true,
            prev_italic: Length::ZERO,
            clamp_forward: false,
        });
        let at1 = edge.place(&device, numbers, x0 + brace_adv, brace_adv);
        assert_eq!((at1 - at0).units() / dot, 52);

        // 2. Before a closing delimiter with MATH italic correction: steps the glyph's own advance
        // (34.50 dots -> 35) and italic correction (1.64 dots -> 2) separately (= 37 dots, vs
        // round(36.14) = 36 when combined).
        let j_adv = u(105_156); // 34.500 dots
        let j_ic = u(5_000); // 1.640 dots
        let mut edge = EdgeSteps::default();
        let at_j = edge.place(&device, numbers, x0, j_adv + j_ic);
        edge.at_equation_run_step(EquationRunStep {
            shift: Length::ZERO,
            prev_delimiter: false,
            prev_italic: j_ic,
            clamp_forward: false,
        });
        let at_close = edge.place(&device, numbers, x0 + j_adv + j_ic, brace_adv);
        assert_eq!((at_close - at_j).units() / dot, 37);

        // 3. Crossing a delimiter object boundary (clamp_forward): when the previous glyph's own
        // step ends short of the nearest exact dot (e.g. -0.60 dots behind), clamps forward to the
        // nearest exact dot; when ahead within the 1.5-dot limit (e.g. +1.20 dots), keeps its step.
        let mut edge = EdgeSteps::default();
        let at_start = edge.place(&device, numbers, x0, u(30_480));
        // Short case: exact distance 43.60 dots, delimiter dw = 43 -> clamps forward to 44.
        edge.with_device_width(Some((43, u(132_893))));
        let at_c = edge.place(&device, numbers, x0, u(132_893));
        assert_eq!(at_c, at_start);
        edge.at_equation_run_step(EquationRunStep {
            shift: Length::ZERO,
            prev_delimiter: true,
            prev_italic: Length::ZERO,
            clamp_forward: true,
        });
        let at_next = edge.place(&device, numbers, x0 + u(132_893), u(30_480));
        assert_eq!((at_next - at_c).units() / dot, 44);

        // Ahead case: exact distance 48.40 dots, delimiter dw = 49 (+0.60 dots ahead, < 1.5) ->
        // keeps 49 rather than moving backward to 48.
        let mut edge = EdgeSteps::default();
        edge.with_device_width(Some((49, u(147_523))));
        let at_c2 = edge.place(&device, numbers, x0, u(147_523));
        edge.at_equation_run_step(EquationRunStep {
            shift: Length::ZERO,
            prev_delimiter: true,
            prev_italic: Length::ZERO,
            clamp_forward: true,
        });
        let at_next2 = edge.place(&device, numbers, x0 + u(147_523), u(30_480));
        assert_eq!((at_next2 - at_c2).units() / dot, 49);
    }

    #[test]
    fn steps_a_glyph_by_its_distance_at_the_drawn_size() {
        // An advance of 52.40 dots at 11 pt is 52.59 dots at 11.04 pt, the size on a device of
        // 600 dots per inch: with the bias of 0.005 pt, the step is 53 dots at the drawn size and
        // 52 at the nominal one, and the glyph's right edge stays within the limit either way.
        let device = Device::per_inch(600).unwrap();
        let u = Length::from_units;
        let numbers = NUMBERS_AT_600_DPI;
        let dot = device.dots(1).units();
        let x = Length::from_points(72).unwrap();
        let advance = u(159_715);
        let mut nominal = EdgeSteps::default();
        nominal.place(&device, numbers, x, advance);
        let at = nominal.place(&device, numbers, x + advance, advance);
        assert_eq!(at - x, u(52 * dot));
        let mut drawn = EdgeSteps::default();
        drawn.at_size(Length::from_points(11).unwrap(), u(280_416));
        drawn.place(&device, numbers, x, advance);
        let at = drawn.place(&device, numbers, x + advance, advance);
        assert_eq!(at - x, u(53 * dot));
    }

    #[test]
    fn steps_out_of_a_glyph_at_its_own_drawn_size_where_the_profile_says_so() {
        // A glyph at 11 pt, drawn at 11.04 pt, and after it a glyph at 12 pt, on the grid of a
        // device of 600 dots per inch. The distance of 52.40 dots is the first glyph's advance,
        // 52.59 dots at its drawn size: the step is 52 dots at the next glyph's size
        // (`DeviceAdvance::ExactAdvances`) and 53 at the size of the glyph before
        // (`ExtrasOnTheirOwn`).
        let u = Length::from_units;
        let (x, advance) = (Length::from_points(72).unwrap(), u(159_715));
        let step = |form: DeviceAdvance| {
            let device = Device::per_inch_with(600, |p| p.with_variant(form));
            let mut edge = EdgeSteps::default();
            edge.at_size(Length::from_points(11).unwrap(), u(280_416));
            edge.place(&device, NUMBERS_AT_600_DPI, x, advance);
            let twelve = Length::from_points(12).unwrap();
            edge.at_size(twelve, twelve);
            let at = edge.place(&device, NUMBERS_AT_600_DPI, x + advance, advance);
            (at - x).units() / device.dots(1).units()
        };
        assert_eq!(step(DeviceAdvance::ExactAdvances), 52);
        assert_eq!(step(DeviceAdvance::ExtrasOnTheirOwn), 53);
    }

    #[test]
    fn starts_a_line_of_glyph_steps_at_the_nearest_dot() {
        let device = Device::per_inch(288).unwrap();
        let u = Length::from_units;
        let mut edge = EdgeSteps::default();
        // 72.1 pt goes to 72 pt, the nearest quarter point; after a restart, 72.2 pt goes to
        // 72.25 pt.
        let numbers = quarter_numbers(SEGMENT);
        let at = edge.place(&device, numbers, u(1_831_340), u(46_633));
        assert_eq!(at, Length::from_points(72).unwrap());
        edge.restart();
        let at = edge.place(&device, numbers, u(1_833_880), u(46_633));
        assert_eq!(at, u(1_835_150));
    }

    #[test]
    fn adds_a_justified_spaces_extra_in_whole_dots() {
        // "u", a space that the justified line widens by 0.592 pt, and "t" at 9 pt, as in a
        // target's PDF: from the space's dot of 117.5 pt, the step of the space's own width
        // (2.0 pt) and the extra rounded to whole dots (0.5 pt) put "t" at 120 pt, where one
        // step of the whole distance would put it at 120.25 pt.
        let device = Device::per_inch(288).unwrap();
        let u = Length::from_units;
        let numbers = quarter_numbers(SEGMENT);
        let extra = u(15_034);
        let place = |justified: bool| {
            let mut edge = EdgeSteps::default();
            edge.place(&device, numbers, u(2_863_912), u(120_104));
            edge.place(&device, numbers, u(2_984_016), u(51_681) + extra);
            if justified {
                edge.after_extra(GlyphExtra::justified(extra));
            }
            edge.place(&device, numbers, u(3_050_731), u(76_572))
        };
        assert_eq!(place(true), Length::from_points(120).unwrap());
        assert_eq!(place(false), u(3_054_350));
    }

    #[test]
    fn counts_a_character_spacing_as_the_nearest_whole_unit() {
        // Under `CharacterSpacingCount::NearestUnit` a spacing of -3 twips, -536.4 units of
        // 1/3,576 pt, counts as -536 units: 10,160/3,576 half-EMUs (2.84) more than the document
        // gives. One twip, 178.8 units, counts as 179: 5,080/3,576 half-EMUs (1.42) more. Five
        // twips are 894 units and count as they are, and under `Exact` no spacing adds anything.
        let device =
            |count: CharacterSpacingCount| Device::per_inch_with(600, |p| p.with_variant(count));
        let (nearest, exact) = (
            device(CharacterSpacingCount::NearestUnit),
            device(CharacterSpacingCount::Exact),
        );
        let excess = |device: &Device, twips: i64| {
            super::spacing_excess(device, Length::from_units(twips * 1_270))
        };
        assert_eq!(excess(&nearest, -3), super::Exact::reduced(10_160, 3_576));
        assert_eq!(excess(&nearest, 1), super::Exact::reduced(5_080, 3_576));
        assert_eq!(excess(&nearest, 5), super::Exact::ZERO);
        assert_eq!(excess(&exact, -3), super::Exact::ZERO);
    }

    #[test]
    fn keeps_a_glyph_whose_exact_edge_the_counted_spacing_widens() {
        // Lines of three glyphs condensed by 3 twips on a device of 600 dots per inch under the
        // edge check `GlyphEdgeCheck::Exact`. Under `NearestUnit` each glyph's spacing counts
        // 2.84 half-EMUs more in the exact edge, from the glyph that started the steps on, so
        // for some widths a glyph whose edge lies that close past the limit stays where `Exact`
        // moves it. A spacing of 5 twips counts as it is and changes no place.
        let exact_device = Device::per_inch_with(600, |p| {
            p.with_variant(GlyphEdgeCheck::Exact)
                .with_variant(CharacterSpacingCount::Exact)
        });
        let nearest_device = Device::per_inch_with(600, |p| {
            p.with_variant(GlyphEdgeCheck::Exact)
                .with_variant(CharacterSpacingCount::NearestUnit)
        });
        let line = |device: &Device, width: i64, spacing: i64| -> Vec<Length> {
            let spacing = Length::from_units(spacing);
            let advance = Length::from_units(width) + spacing;
            let mut edge = EdgeSteps::default();
            (0..3)
                .map(|k| {
                    edge.with_extra(GlyphExtra::spacing(spacing));
                    edge.with_character_spacing(spacing);
                    let at = edge.place(device, NUMBERS_AT_600_DPI, advance * k, advance);
                    edge.after_extra(GlyphExtra::spacing(spacing));
                    at
                })
                .collect()
        };
        let differ = |spacing: i64| {
            (30_000..36_000)
                .filter(|&width| {
                    line(&exact_device, width, spacing) != line(&nearest_device, width, spacing)
                })
                .count()
        };
        assert!(differ(-3_810) > 0);
        assert_eq!(differ(6_350), 0);
    }

    #[test]
    fn counts_a_synthetic_bold_extra_in_the_exact_edge_and_moves_it_right_one_dot_sooner() {
        // Lines of three glyphs at 12 pt on a device of 600 dots per inch under the edge check
        // `GlyphEdgeCheck::Exact`. A synthetic bold's extra of one font unit of a face of 2,048
        // units per em counts 148.8 half-EMUs more in each glyph's exact edge, so for some widths
        // a glyph whose edge lies that close past the limit stays where it moves without the
        // extra. An ease of one dot
        // on the short side moves the second glyph one dot right where its edge ends between
        // 1,524 and 4,572 half-EMUs short of its exact edge, and never left.
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let size = 304_800;
        let line = |width: i64, extra: bool, ease: bool| -> Vec<Length> {
            let advance = Length::from_units(width);
            let mut edge = EdgeSteps::default();
            (0..3)
                .map(|k| {
                    edge.with_counted_extra(extra.then_some((size, 2048)));
                    if ease {
                        edge.with_short_ease(device.dots(1));
                    }
                    edge.place(&device, NUMBERS_AT_600_DPI, advance * k, advance)
                })
                .collect()
        };
        let widths = 30_000..36_000;
        assert!(
            widths
                .clone()
                .any(|width| line(width, true, false) != line(width, false, false))
        );
        let second = |width: i64, ease: bool| line(width, false, ease).get(1).copied();
        let eased: Vec<i64> = widths
            .filter_map(|width| Some((second(width, true)? - second(width, false)?).units()))
            .collect();
        assert!(eased.contains(&device.dots(1).units()));
        assert!(
            eased
                .iter()
                .all(|&moved| moved == 0 || moved == device.dots(1).units())
        );
    }

    #[test]
    fn applies_synthetic_bold_overhang_on_entry_and_exit() {
        // At 600 dpi (1 dot = 3,048 half-EMUs, edge limit 4,572 = 1.5 dots):
        let device = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = device.dots(1);
        let u = Length::from_units;

        // Leaving synthetic bold adds +1 dot overhang to the step out into regular text.
        let mut exit = EdgeSteps::default();
        exit.with_short_ease(dot);
        assert_eq!(
            exit.place(&device, NUMBERS_AT_600_DPI, Length::ZERO, dot * 10),
            Length::ZERO
        );
        assert_eq!(
            exit.place(&device, NUMBERS_AT_600_DPI, dot * 10, dot * 10),
            dot * 11
        );

        // Entering synthetic bold adds +1 dot to the glyph's right edge in the check: two 9.7-dot
        // glyphs (29,566 units, each stepping 10 dots) carry +0.6 dot raw drift, so +1 dot right
        // overhang puts the checked edge at +1.6 dots (> +1.5) and moves the second glyph -1 dot.
        let mut enter_long = EdgeSteps::default();
        let narrow = u(29_566);
        enter_long.place(&device, NUMBERS_AT_600_DPI, Length::ZERO, narrow);
        enter_long.with_short_ease(dot);
        assert_eq!(
            enter_long.place(&device, NUMBERS_AT_600_DPI, narrow, narrow),
            dot * 9
        );

        // Entering synthetic bold does not ease the short side: two 10.4-dot glyphs (31,699 units,
        // each stepping 10 dots) carry -0.8 dot raw drift. Entering synthetic bold keeps 10 dots,
        // whereas staying inside synthetic bold moves +1 dot right to 11 dots.
        let wide = u(31_699);
        let mut enter_short = EdgeSteps::default();
        enter_short.place(&device, NUMBERS_AT_600_DPI, Length::ZERO, wide);
        enter_short.with_short_ease(dot);
        assert_eq!(
            enter_short.place(&device, NUMBERS_AT_600_DPI, wide, wide),
            dot * 10
        );

        let mut stay_short = EdgeSteps::default();
        stay_short.with_short_ease(dot);
        stay_short.place(&device, NUMBERS_AT_600_DPI, Length::ZERO, wide);
        stay_short.with_short_ease(dot);
        assert_eq!(
            stay_short.place(&device, NUMBERS_AT_600_DPI, wide, wide),
            dot * 11
        );

        // A tab restarts the steps, so no exit overhang carries across a tab.
        let mut tabbed = EdgeSteps::default();
        tabbed.with_short_ease(dot);
        tabbed.place(&device, NUMBERS_AT_600_DPI, Length::ZERO, dot * 10);
        tabbed.tab();
        assert_eq!(
            tabbed.place(&device, NUMBERS_AT_600_DPI, dot * 20, dot * 10),
            dot * 20
        );
    }

    #[test]
    fn synthetic_bold_multi_dot_thresholds_stay_at_unshifted_limit() {
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 1_024;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        // Exact advance 120.488 dots with device width 119 dots (-1.488 dots/glyph, as in 15 pt
        // synthetic bold SimSun with doubled w:spacing=-6): glyph 1 lands at -2.977 dots and
        // glyph 2 at -3.465 dots (both > -3.5, so +1 dot to step 120), then glyph 3 crosses
        // -3.5 dots at -3.953 dots and moves +2 dots to step 121.
        let adv = Length::from_units(f_office_units::div_round(12_048_828 * dot.units(), 100_000));
        let mut edge = EdgeSteps::default();
        let mut places = Vec::new();
        for k in 0..8 {
            edge.with_device_width(Some((119, adv)));
            edge.with_short_ease(dot);
            places.push(edge.place(&device, numbers, adv * k, adv));
        }
        let steps: Vec<i64> = places
            .windows(2)
            .map(|w| (w[1] - w[0]).units() / dot.units())
            .collect();
        assert_eq!(steps, [120, 120, 121, 120, 121, 120, 121]);
    }

    #[test]
    fn steps_a_glyphs_character_spacing_in_whole_dots_on_its_own() {
        // A glyph of 444 thousandths at 13 pt is 23.088 dots wide, and its run is condensed by
        // 0.15 pt, 0.6 dot. Its width's step of 23 dots and the spacing rounded to -1 dot put
        // the next glyph 22 dots on, where one step of the whole advance of 22.488 dots and
        // the bias would put it 23 dots on.
        let device = Device::per_inch(288).unwrap();
        let (numbers, dot) = (quarter_numbers(SEGMENT), device.dots(1));
        let (width, spacing) = (Length::from_units(146_609), Length::from_units(-3_810));
        let place = |extra: bool| {
            let mut edge = EdgeSteps::default();
            if extra {
                edge.with_extra(GlyphExtra::spacing(spacing));
            }
            edge.place(&device, numbers, Length::ZERO, width + spacing);
            if extra {
                edge.after_extra(GlyphExtra::spacing(spacing));
            }
            edge.place(&device, numbers, width + spacing, width)
        };
        assert_eq!(place(true), dot * 22);
        assert_eq!(place(false), dot * 23);
    }

    #[test]
    fn checks_a_stretched_space_by_its_width_and_its_share_in_whole_dots() {
        // Two glyphs of 10.4 dots step by 10 dots, so the space after them starts 0.8 dots
        // short of its exact place. The space is 2.4 dots wide and a justified line widens it
        // by 2.4 dots: its width and its share in whole dots are 2 and 2, which ends 1.6 dots
        // short of its exact right edge, so it moves a dot right. The two rounded together
        // are 5 dots, 0.6 dots short, which would keep it.
        let device = Device::per_inch(288).unwrap();
        let (numbers, dot) = (quarter_numbers(SEGMENT), device.dots(1));
        let u = Length::from_units;
        let place = |stretched: bool| {
            let mut edge = EdgeSteps::default();
            for k in 0..2 {
                edge.place(&device, numbers, u(k * 66_040), u(66_040));
            }
            if stretched {
                edge.with_extra(GlyphExtra::justified(u(15_240)));
            }
            edge.place(&device, numbers, u(2 * 66_040), u(30_480))
        };
        assert_eq!(place(true), dot * 21);
        assert_eq!(place(false), dot * 20);
    }

    #[test]
    fn steps_an_extra_of_a_half_dot_away_from_zero() {
        // A glyph 10 dots wide condensed by exactly 2.5 dots: under `DeviceAdvance::ExactAdvances`
        // its spacing steps as -2 dots and the next glyph goes 8 dots on, under
        // `ExtrasOnTheirOwn` as -3 dots and 7 dots on. Each lies half a dot from the exact place, inside the edge
        // check's limit. A spacing of 2.5 dots steps as 3 dots under both, and a justified
        // space's share of -2.5 dots as -2 dots under both.
        let device = |form: DeviceAdvance| Device::per_inch_with(288, |p| p.with_variant(form));
        let numbers = quarter_numbers(SEGMENT);
        let width = Length::from_units(63_500);
        let place = |device: &Device, extra: GlyphExtra| {
            let mut edge = EdgeSteps::default();
            edge.with_extra(extra);
            edge.place(device, numbers, Length::ZERO, width + extra.length());
            edge.after_extra(extra);
            edge.place(device, numbers, width + extra.length(), width)
        };
        let spacing = |units: i64| GlyphExtra::spacing(Length::from_units(units));
        let up = device(DeviceAdvance::ExactAdvances);
        let away = device(DeviceAdvance::ExtrasOnTheirOwn);
        let dot = up.dots(1);
        assert_eq!(dot, Length::from_units(6_350));
        assert_eq!(place(&up, spacing(-15_875)), dot * 8);
        assert_eq!(place(&away, spacing(-15_875)), dot * 7);
        assert_eq!(place(&up, spacing(15_875)), dot * 13);
        assert_eq!(place(&away, spacing(15_875)), dot * 13);
        let share = GlyphExtra::justified(Length::from_units(-15_875));
        assert_eq!(place(&up, share), dot * 8);
        assert_eq!(place(&away, share), dot * 8);
    }

    #[test]
    fn rounds_a_spaced_share_summed_or_apart() {
        // A justified space 10 dots wide with a share of 5.34 dots and a character spacing of
        // -0.83 dot: summed, 4.51 dots step as 5 and the next glyph goes 15 dots on; apart, 5
        // and -1 step as 4 and it goes 14 on. Both lie within the edge check's limit of the
        // exact 14.51 dots.
        let device = |form: DeviceAdvance| Device::per_inch_with(288, |p| p.with_variant(form));
        let numbers = quarter_numbers(SEGMENT);
        let width = Length::from_units(63_500);
        let extra = GlyphExtra::of(Length::from_units(33_909), Length::from_units(-5_271));
        let place = |device: &Device| {
            let mut edge = EdgeSteps::default();
            edge.with_extra(extra);
            edge.place(device, numbers, Length::ZERO, width + extra.length());
            edge.after_extra(extra);
            edge.place(device, numbers, width + extra.length(), width)
        };
        let summed = device(DeviceAdvance::ExactAdvances);
        let dot = summed.dots(1);
        assert_eq!(place(&summed), dot * 15);
        assert_eq!(place(&device(DeviceAdvance::ExtrasOnTheirOwn)), dot * 14);
    }

    #[test]
    fn endnote_mark_snaps_start_and_steps_without_edge_moves() {
        // At 600 dpi (1 dot = 3,048 half-EMUs), prefix glyphs of 10.35 dots accumulate -0.70 dot
        // lag so the mark's first glyph snaps +1 dot to its nearest exact dot. Inside the mark,
        // three glyphs each 10.4 dots wide (device step 10 dots, or 10.6 -> 11 dots, +0.4 dot
        // wider per glyph) would exceed a 1.5-dot limit if edge-checked; stepping without edge
        // moves keeps all three at pure device steps and advances the anchor by device width so
        // the text after the mark inherits no drift from the mark.
        let device = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::NoteMarkPlace::NearestExact)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = device.dots(1);
        let numbers = (Length::ZERO, Length::from_units(4_572), device.dots(1_024));
        let u = Length::from_units;
        let mut edge = EdgeSteps::default();
        let mut x = Length::ZERO;
        // Two prefix glyphs of 10.35 dots (31,547 units): device steps 10 + 10 = 20 dots, exact
        // position 20.70 dots -> nearest exact is 21 dots (+1 dot).
        for _ in 0..2 {
            edge.place(&device, numbers, x, u(31_547));
            x += u(31_547);
        }
        // Mark glyph 0: 9.4 dots (28,651 units) -> device width 9 dots, snaps to 21 dots.
        edge.at_note_ref_start(&device);
        let m0 = edge.place(&device, numbers, x, u(28_651));
        assert_eq!(m0, dot * 21);
        x += u(28_651);
        // Mark glyphs 1..4: each 10.6 dots (32,309 units) -> device step 11 dots (+0.4 dot wider),
        // accumulating +1.6 dots if checked; must stay at pure 11-dot steps with no -1 move.
        let mut expected = dot * 30;
        for _ in 0..4 {
            edge.at_note_mark_step(&device);
            let mk = edge.place(&device, numbers, x, u(32_309));
            assert_eq!(mk, expected);
            x += u(32_309);
            expected += dot * 11;
        }
        // First glyph after the mark starts at expected (74 dots) and stays there without a -1
        // move because the mark advanced the anchor by its device width.
        let after = edge.place(&device, numbers, x, dot * 10);
        assert_eq!(after, expected);
    }

    #[test]
    fn note_mark_advances_segment_by_device_width_without_restarting() {
        // A footnote reference mark mid-segment must exclude its own width from the segment
        // length (segment.first += advance) and advance segment.counted by its snapped device
        // width without adding its rounding to segment_rounding, so the subsequent segment
        // restart shifts past the mark and stays aligned with the edge-check anchor.
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(crate::quirks::RestartCount::EdgeCheckPlaces)
                .with_variant(crate::quirks::NoteMarkPlace::NearestExact)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 100;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: Length::ZERO,
            limit: Length::from_units(4_572),
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let u = Length::from_units;
        let mut edge = EdgeSteps::default();
        // Start line at dot 10 with a 60-dot glyph.
        let mut x = dot * 10;
        edge.place(&device, numbers, x, dot * 60);
        x += dot * 60;
        // Two-digit note mark whose glyphs each advance 10.45 dots (31,852 units) and snap to
        // 10 dots (losing 0.90 dots total relative to exact x).
        let mark_adv = u(31_852);
        edge.at_note_ref_start(&device);
        edge.place(&device, numbers, x, mark_adv);
        x += mark_adv;
        edge.at_note_mark_step(&device);
        edge.place(&device, numbers, x, mark_adv);
        x += mark_adv;
        // Next glyph (35 dots) reaches 60 + 35 = 95 dots of non-mark text (< 100-dot segment),
        // even though total exact distance from line start is 115.90 dots (> 100): must NOT
        // trigger a segment restart.
        let mid = edge.place(&device, numbers, x, dot * 35);
        assert!(!edge.started());
        assert_eq!(mid, dot * 90);
        x += dot * 35;
        // Next glyph (15 dots) reaches 60 + 35 + 15 = 110 dots (>= 100-dot segment) and restarts
        // at dot 125 (10 + 60 + 20 + 35), carrying the mark's 20-dot device width rather than
        // its 20.90-dot exact width.
        let restarted = edge.place(&device, numbers, x, dot * 15);
        assert!(edge.started());
        assert_eq!(restarted, dot * 125);
    }

    #[test]
    fn restepped_carries_stepped_offset_to_subsequent_segment_restarts() {
        // After a note's own mark whose three glyphs each advance 30.40 dots (92,659 units) and
        // step 30 dots, `after_note_mark` resteps the next glyph at the mark's device end (-1.20
        // dots relative to exact x). A later segment restart (`FromRestart`) must carry that
        // restepped `at - x` offset rather than the note mark's initial `at - x`.
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(crate::quirks::RestartCount::EdgeCheckPlaces)
                .with_variant(crate::quirks::NoteMarkPlace::NearestExact)
                .with_variant(crate::quirks::NoteStartSteps::SteppedAfterMark)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 100;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let u = Length::from_units;
        let mut edge = EdgeSteps::default();
        let mut x = dot * 10;
        for _ in 0..3 {
            edge.at_note_mark_step(&device);
            edge.place(&device, numbers, x, u(92_659));
            x += u(92_659);
        }
        edge.after_note_mark(&device);
        // Restepped glyph sits at 10 + 30 * 3 = 100 dots, while exact x is 101.20 dots.
        let restep = edge.place(&device, numbers, x, dot * 50);
        assert_eq!(restep, dot * 100);
        x += dot * 50;
        // Next glyph crosses the 100-dot segment end (50 + 60 = 110 >= 100) and restarts:
        // counted from restep's 100 dots + 50 dots = 150 dots, not 101.20 + 50 = 151 dots.
        let restarted = edge.place(&device, numbers, x, dot * 60);
        assert_eq!(restarted, dot * 150);
    }

    #[test]
    fn form_drop_down_steps_by_device_widths_and_advances_segment_by_snapped_width() {
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 1000;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let u = Length::from_units;
        // Glyph of 44.385 dots (135,285 half-EMUs): pure device step is 44 dots.
        let adv = u(135_285);
        let mut edge = EdgeSteps::default();
        let mut x = dot * 10;
        // One prefix glyph establishes the segment.
        assert_eq!(edge.place(&device, numbers, x, adv), dot * 10);
        x += adv;
        // Ten-glyph FORMDROPDOWN entry starts at nearest exact dot (10 + 44.385 -> 54 dots)
        // and steps purely by 44 dots per glyph without any edge-check moves.
        let mut places = Vec::new();
        for i in 0..10 {
            if i == 0 {
                edge.at_drop_down_start(&device);
            } else {
                edge.at_drop_down_glyph(&device);
            }
            places.push(edge.place(&device, numbers, x, adv));
            x += adv;
        }
        assert_eq!(places[0], dot * 54);
        for (i, &place) in places.iter().enumerate() {
            assert_eq!(place, dot * (54 + i64::try_from(i).unwrap_or(0) * 44));
        }
        // After the entry (10 * 44.385 = 443.85 -> snaps to 444 dots), the following glyph
        // continues from 54 + 444 = 498 dots rather than 54 + 440 = 494 dots.
        edge.after_drop_down(&device);
        let after = edge.place(&device, numbers, x, adv);
        assert_eq!(after, dot * 498);
    }

    #[test]
    fn exact_edge_check_moves_multiple_dots_at_two_dot_steps_beyond_limit() {
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 1_024;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        // Exact advance 47.16 dots with measured device width 46 dots (-1.16 dots/glyph):
        // glyphs 1..=8 move +1 dot each (edge -2.32..-3.44), and glyph 9 crosses -3.50 dots and
        // moves +2 dots to step by 48 dots.
        let adv = Length::from_units(f_office_units::div_round(4_716 * dot.units(), 100));
        let mut edge = EdgeSteps::default();
        let mut places = Vec::new();
        for k in 0..11 {
            edge.with_device_width(Some((46, adv)));
            places.push(edge.place(&device, numbers, adv * k, adv));
        }
        let steps: Vec<i64> = places
            .windows(2)
            .map(|w| (w[1] - w[0]).units() / dot.units())
            .collect();
        assert_eq!(steps, [47, 47, 47, 47, 47, 47, 47, 47, 48, 47]);
    }

    fn place_ten_dot_with_extra(extra: GlyphExtra) -> (Length, Length) {
        let device =
            Device::per_inch_with(600, |p| p.with_variant(DeviceAdvance::ExtrasOnTheirOwn));
        let dot = device.dots(1);
        let numbers = (Length::ZERO, Length::from_units(4_572), dot * 1_024);
        let width = dot * 10;
        let mut edge = EdgeSteps::default();
        edge.with_extra(extra);
        edge.place(&device, numbers, Length::ZERO, width + extra.length());
        edge.after_extra(extra);
        let placed = edge.place(&device, numbers, width + extra.length(), width);
        (placed, dot)
    }

    #[test]
    fn steps_character_grid_pitch_truncated_toward_zero_on_its_own() {
        // Under 600 DPI (1 dot = 3,048 half-EMUs), a glyph of 10 dots with a section character-grid
        // pitch steps its own width and the grid pitch apart, with the grid pitch truncated toward
        // zero: +2.9 dots steps as +2 dots (12 total), -2.9 dots steps as -2 dots (8 total), and
        // -0.9 dots steps as 0 dots (10 total). Combined with a +2.5-dot character spacing under
        // `DeviceAdvance::ExtrasOnTheirOwn`, +2.5 rounds away from zero to +3 while -1.9 grid pitch
        // truncates toward zero to -1 (+2 total, 12 dots).
        let pitch = |units: i64| GlyphExtra::NONE.with_grid_pitch(Length::from_units(units));
        // +2.9 dots (8,839 half-EMUs) -> +2 dots; -2.9 dots -> -2 dots; -0.9 dots -> 0 dots.
        for (units, expected_dots) in [(8_839, 12), (-8_839, 8), (-2_743, 10)] {
            let (placed, dot) = place_ten_dot_with_extra(pitch(units));
            assert_eq!(placed, dot * expected_dots);
        }
        // Combined +2.5-dot spacing (+3) and -1.9-dot grid pitch (-1) -> +2 dots.
        let combined = GlyphExtra::spacing(Length::from_units(7_620))
            .with_grid_pitch(Length::from_units(-5_791));
        let (placed, dot) = place_ten_dot_with_extra(combined);
        assert_eq!(placed, dot * 12);
    }

    #[test]
    fn steps_doubled_character_grid_pitch_once_per_half_cell() {
        // Under `FullWidthSpacing::Twice`, a full-width cell steps its character-grid pitch once
        // per half-cell (`2 * trunc(grid_pitch / 2)`): -3.408 dots (-10,387 units) steps as
        // `2 * trunc(-1.704) = -2` dots (vs -3 single), and +1.082 dots (+3,299 units) steps as
        // `2 * trunc(+0.541) = 0` dots (vs +1 single).
        let single = |units: i64| GlyphExtra::NONE.with_grid_pitch(Length::from_units(units));
        let doubled =
            |units: i64| GlyphExtra::NONE.with_doubled_grid_pitch(Length::from_units(units));
        for (extra, expected_dots) in [
            (single(-10_387), 7),
            (doubled(-10_387), 8),
            (single(3_299), 11),
            (doubled(3_299), 10),
        ] {
            let (placed, dot) = place_ten_dot_with_extra(extra);
            assert_eq!(placed, dot * expected_dots);
        }
    }

    #[test]
    fn leading_shift_anchors_segment_start_at_unshrunk_box_and_carries_residual() {
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(crate::quirks::GlyphSegments::FromRestart)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 100;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        // Glyph 0 starts at 0 with advance 105 dots so glyph 1 triggers a segment restart.
        // Glyph 1 carries a leading shrink of -3.607 dots (-10,995 half-EMUs, snapping to -4 dots
        // = -12,192, residual -1,197): its segment anchors at the unshrunk box start (105 dots),
        // draws at 105 - 4 = 101 dots, and the following glyph inherits the -1,197 residual.
        let adv = dot * 105;
        let lead = Length::from_units(-10_995);
        let mut edge = EdgeSteps::default();
        assert_eq!(
            edge.place(&device, numbers, Length::ZERO, adv),
            Length::ZERO
        );
        edge.with_leading_shift(lead);
        let at1 = edge.place(&device, numbers, adv + lead, dot * 20);
        assert_eq!(at1, dot * 101);
        // Following glyph of exact advance 20.4 dots (62,179 half-EMUs, stepping 20 dots, -1,219
        // own error): total drift = -1,197 (from lead) - 1,219 - 1,219 = -3,635 > -4,572 -> no move.
        // With a wider glyph (19 dots against 20.4), the offset is -1,197 - 4,267 = -5,464:
        let next_adv = Length::from_units(20 * dot.units() + 1_219);
        edge.with_device_width(Some((19, next_adv)));
        let at2 = edge.place(&device, numbers, adv + lead + dot * 20, next_adv);
        // Without the -1,197 residual from lead, edge would be -4,267 (no move -> 121 dots);
        // with the -1,197 residual, edge is -5,464 <= -4,572 -> moves +1 dot to 122 dots.
        assert_eq!(at2, dot * 122);
    }

    #[test]
    fn steps_stretched_space_by_counted_share_without_half_emu_double_rounding() {
        // At 600 DPI with point_steps = 1024, exact_scale is 12801/12800 (8534/1024 dots/pt).
        // A line with flat per_space = 28,954 half-EMUs rounds to 10 dots on its own
        // (28,954 * 12801 / 12800 = 28,956 = 9.5 dots -> 10 dots), while counted share
        // 4,669/4,096 pt is 9.499847 dots (< 9.5 -> 9 dots) even though its scaled half-EMU
        // value (28,955.533) would round to 28,956 = 9.5 dots if rounded to half-EMUs first.
        // Conversely, per_space = 47,237 half-EMUs rounds to 15 dots on its own, while counted
        // share 7,618/4,096 pt is 15.500072 dots (> 15.5 -> 16 dots).
        let base = Device::per_inch_with(600, |p| {
            p.with_variant(DeviceAdvance::ExtrasOnTheirOwn)
                .with_variant(GlyphEdgeCheck::Exact)
        });
        let dot = base.dots(1);
        let segment = dot * 1_024;
        let numbers = (Length::ZERO, Length::from_units(4_572), segment);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment,
            point_steps: std::num::NonZeroU32::new(1_024),
            start: f_office_paint::WriterOffset::NONE,
        });
        let space_w = dot * 25;
        let step_with_parts = |per_space: i64, parts: i128| {
            let mut edge = EdgeSteps::default();
            let extra = GlyphExtra::justified(Length::from_units(per_space));
            let excess = (parts * 25_400 - i128::from(per_space) * 4_096, 4_096);
            edge.with_extra(extra);
            edge.with_counted_share(Some(excess));
            edge.place(
                &device,
                numbers,
                Length::ZERO,
                space_w + Length::from_units(per_space),
            );
            edge.after_extra(extra);
            let pending = edge.pending_extra(&device);
            let next = edge.place(
                &device,
                numbers,
                space_w + Length::from_units(per_space),
                dot * 20,
            );
            (pending.units() / dot.units(), next.units() / dot.units())
        };
        // 4,670/4,096 pt -> 10 dots (35 total); 4,669/4,096 pt -> 9 dots (34 total).
        assert_eq!(step_with_parts(28_954, 4_670), (10, 35));
        assert_eq!(step_with_parts(28_954, 4_669), (9, 34));
        // 7,617/4,096 pt -> 15 dots (40 total); 7,618/4,096 pt -> 16 dots (41 total).
        assert_eq!(step_with_parts(47_237, 7_617), (15, 40));
        assert_eq!(step_with_parts(47_237, 7_618), (16, 41));
        // Negative shares: -245/4,096 pt -> 0 dots (25 total); -246/4,096 pt -> -1 dot (24 total).
        assert_eq!(step_with_parts(-1_524, -245), (0, 25));
        assert_eq!(step_with_parts(-1_524, -246), (-1, 24));
    }

    #[test]
    fn word_start_forward_snaps_ahead_only_while_nearest_snaps_both_ways() {
        let base = Device::per_inch_with(600, |p| p.with_variant(GlyphEdgeCheck::Exact));
        let dot = base.dots(1);
        let unchecked = Length::from_units(Length::FILE_LIMIT);
        let numbers = (Length::ZERO, unchecked, unchecked);
        let device = base.with_advances(crate::grid::Advances::RightEdge {
            bias: Length::ZERO,
            limit: Length::from_units(4_572),
            segment: dot * 1_024,
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let run = |adv: Length, snap_nearest: bool| -> (Length, Length) {
            let mut edge = EdgeSteps::default();
            let mut x = Length::ZERO;
            // Five glyphs inside word 1 step with no edge-check move despite > 1.5 dot drift.
            let mut inside = Length::ZERO;
            for _ in 0..5 {
                inside = edge.place(&device, numbers, x, adv);
                x += adv;
            }
            // Word 2 start: either forward-only or bidirectional snap to nearest exact dot.
            if snap_nearest {
                edge.at_word_start_nearest();
            } else {
                edge.at_word_start_forward();
            }
            let word_start = edge.place(&device, numbers, x, adv);
            (inside, word_start)
        };
        // Short advance (9.6 dots): each step rounds to 10 (+0.4 dot/glyph), so after 5 glyphs
        // stepped position is 50 dots vs exact 48 dots (+2 dots ahead).
        let short_adv = Length::from_units(9 * dot.units() + dot.units() * 6 / 10);
        let (inside_ahead, forward_ahead) = run(short_adv, false);
        let (_, nearest_ahead) = run(short_adv, true);
        assert_eq!(inside_ahead, dot * 40);
        assert_eq!(forward_ahead, dot * 50); // forward-only never pulls back
        assert_eq!(nearest_ahead, dot * 48); // nearest pulls back to exact 48 dots

        // Long advance (10.4 dots): each step rounds to 10 (-0.4 dot/glyph), so after 5 glyphs
        // stepped position is 50 dots vs exact 52 dots (-2 dots behind).
        let long_adv = Length::from_units(10 * dot.units() + dot.units() * 4 / 10);
        let (inside_behind, forward_behind) = run(long_adv, false);
        let (_, nearest_behind) = run(long_adv, true);
        assert_eq!(inside_behind, dot * 40);
        assert_eq!(forward_behind, dot * 52); // forward-only jumps +2 dots to exact 52 dots
        assert_eq!(nearest_behind, dot * 52);
    }

    #[test]
    fn steps_doubled_full_width_character_spacing_once_per_cell() {
        let device =
            Device::per_inch_with(600, |p| p.with_variant(DeviceAdvance::ExtrasOnTheirOwn));
        let dot = device.dots(1);
        let numbers = (Length::ZERO, Length::from_units(4_572), dot * 1_024);
        let width = dot * 100; // 12 pt
        let step_dots = |twips: i64| -> i64 {
            let cell = Length::from_twips(twips).unwrap();
            let extra = GlyphExtra::NONE.with_doubled_cell(cell);
            assert_eq!(extra.length(), cell * 2);
            let mut edge = EdgeSteps::default();
            edge.with_extra(extra);
            edge.place(&device, numbers, Length::ZERO, width + extra.length());
            edge.after_extra(extra);
            let next = edge.place(&device, numbers, width + extra.length(), width);
            (next - width).units() / dot.units()
        };
        // Each half-cell rounds its w:spacing half-away-from-zero independently:
        // +8 twips (+3.333 dots -> +3) * 2 = +6 (not snap(+6.667) = +7)
        // -8 twips (-3.333 dots -> -3) * 2 = -6 (not snap(-6.667) = -7)
        // +4 twips (+1.667 dots -> +2) * 2 = +4 (not snap(+3.333) = +3)
        // -4 twips (-1.667 dots -> -2) * 2 = -4 (not snap(-3.333) = -3)
        // +3 twips (+1.250 dots -> +1) * 2 = +2 (not snap(+2.500) = +3)
        // -3 twips (-1.250 dots -> -1) * 2 = -2 (not snap(-2.500) = -3)
        // +15 twips (+6.250 dots -> +6) * 2 = +12 (not snap(+12.500) = +13)
        assert_eq!(step_dots(8), 6);
        assert_eq!(step_dots(-8), -6);
        assert_eq!(step_dots(4), 4);
        assert_eq!(step_dots(-4), -4);
        assert_eq!(step_dots(3), 2);
        assert_eq!(step_dots(-3), -2);
        assert_eq!(step_dots(15), 12);
    }
}
