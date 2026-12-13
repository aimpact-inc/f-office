//! The device's decisions on the height and the baseline of a line: how the parts of a line's
//! box round to the device's dots, and what the box holds.

use f_office_units::Length;
use f_office_units::scale::LINE;

use super::Device;
use crate::props::LineSpacing;
use crate::quirks::{
    AtLeastSpaceAfter, BorderRoomBaseline, CellSpaceAfter, DroppedSpaceBox, ExactBaseline,
    ExactBoxLength, ExactFifthHalves, ExactSpacedBottom, GridPitchUnit, LineHeightUnit,
    LowMultipleBaseline, LowSpaceAfter, MultipleBaseline, SpaceBeforeAscent, TwipLengthUnit,
};

/// Where the baseline of a line below single spacing goes, from a dot of its box
/// ([`Device::low_multiple_baseline`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LowBaseline {
    /// This offset below the line's rounded top.
    BelowTop(Length),
    /// This offset above the line's rounded bottom.
    AboveBottom(Length),
}

impl Device {
    /// The ascent part of the baseline of a first line whose box holds its space `before`, below
    /// the box's rounded top: the space and the line's `ascent` rounded together, or each on its
    /// own under `SpaceBeforeAscent::RoundedApart`.
    #[must_use]
    pub fn ascent_part(self, before: Length, ascent: Length) -> Length {
        match self.quirks.space_before_ascent {
            SpaceBeforeAscent::RoundedTogether => self.snap(before + ascent),
            // quirk: SpaceBeforeAscent::RoundedApart (src/quirks.rs)
            SpaceBeforeAscent::RoundedApart => self.snap(before) + self.snap(ascent),
        }
    }

    /// The rounded part `below` the baseline of a line that the page places up from its
    /// bottom. It rounds as a top on half a dot does ([`Self::top_dot`]), except the part of a
    /// line of exact spacing of whole twips that lies exactly on half a dot under
    /// `ExactFifthHalves::Entered`, whose `entered` rest is that part's share of the entered
    /// height past `below`: the part takes the shorter dot when the rest lies below 0, and the
    /// longer one otherwise. `entered` is `None` for another line.
    #[must_use]
    pub fn exact_below(self, below: Length, entered: Option<i64>) -> Length {
        let on_half = self.half_dot_side(below).is_eq();
        match (self.quirks.exact_fifth_halves, entered) {
            // quirk: ExactFifthHalves::Entered (src/quirks.rs)
            (ExactFifthHalves::Entered, Some(rest)) if on_half => {
                if rest < 0 {
                    self.snap_half_down(below)
                } else {
                    self.snap(below)
                }
            }
            // The part below the baseline, a fifth of the line, of whole twips on half a dot goes
            // to the dot of its fixed-point value where the target rounds such tops so.
            // quirk: TopHalves::FixedPoint (src/quirks.rs)
            (ExactFifthHalves::AsTops | ExactFifthHalves::Entered, _) => self.top_dot(below),
        }
    }

    /// The offset of the baseline from the rounded top of the box of an exact line of `height`,
    /// whose baseline lies `baseline` below its top and whose part below the baseline rounds to
    /// `below` ([`Self::exact_below`]), with `before` of space before that the box holds above
    /// the line: `None` unless the device places such baselines from the box
    /// (`ExactBaseline::BoxForms`) and the box rounds down to the device grid.
    ///
    /// The box's exact length decides whether it rounds down, except under
    /// `ExactBoxLength::Entered` for a box that lies exactly on half a dot whose two lengths
    /// have the twips rests `rests`: it rounds down when they sum below 0, so that the length
    /// that the target enters lies below the half. Under `ExactBoxLength::Entered`, on the first
    /// line of a paragraph that sets its own space before (`below_space`), the box's rounded
    /// length is its shorter dot, also when its exact length lies on half a dot, and the
    /// baseline sits `below` above that rounded bottom. Otherwise
    /// [`Self::rounded_down_baseline`] places it, with the baseline four fifths down the line.
    #[must_use]
    pub fn exact_box_baseline(
        self,
        before: Length,
        (height, baseline, below): (Length, Length, Length),
        rests: (Option<i64>, Option<i64>),
        below_space: bool,
    ) -> Option<Length> {
        if self.quirks.exact_baseline != ExactBaseline::BoxForms {
            return None;
        }
        // quirk: ExactBaseline::BoxForms (src/quirks.rs)
        let boxed = before + height;
        let on_half = self.half_dot_side(boxed).is_eq();
        let rounds_down = match (self.quirks.exact_box_length, rests) {
            // quirk: ExactBoxLength::Entered (src/quirks.rs)
            (ExactBoxLength::Entered, (Some(above), Some(own))) if on_half => above + own < 0,
            _ => self.snap(boxed) < boxed,
        };
        if !rounds_down {
            return None;
        }
        Some(match self.quirks.exact_box_length {
            // quirk: ExactBoxLength::Entered (src/quirks.rs)
            ExactBoxLength::Entered if below_space => self.snap_half_down(boxed) - below,
            ExactBoxLength::Entered | ExactBoxLength::Exact => self.rounded_down_baseline(
                (before + baseline, height - baseline),
                boxed,
                below_space,
            ),
        })
    }

    /// The offset of the baseline from the rounded top of an exact line's box that holds the
    /// room `before` above the line and the room `after` below it, of the exact `height` with
    /// the baseline `baseline` below the line's own top. The two rooms round on their own, the
    /// line sits in the middle of the room left between them, and its baseline rounds up.
    #[must_use]
    pub fn centred_room_baseline(
        self,
        (before, after): (Length, Length),
        (height, baseline): (Length, Length),
    ) -> Length {
        let room = self.snap(before + height + after) - self.snap(before) - self.snap(after);
        self.snap(before) + self.ceil(baseline + (room - height).div_toward_zero(2))
    }

    /// Where the baseline of a line below single spacing of `height` goes, whose exact
    /// baseline lies `baseline` below its top, under `LowMultipleBaseline::HeightFraction`; `None`
    /// under the other variant, which rounds the exact baseline once. Where the line's height
    /// lies less than half a dot past a whole dot, the top rounds, and the baseline sits the
    /// exact offset of the baseline less half that part of a dot, rounded, below it. Otherwise
    /// the line's bottom rounds, and the baseline sits the part of the line below it, rounded,
    /// above that bottom. On a device whose dot is no whole number of half-EMUs, that part of a
    /// dot is itself rounded to a half-EMU.
    #[must_use]
    pub fn low_multiple_baseline(self, height: Length, baseline: Length) -> Option<LowBaseline> {
        if self.quirks.low_multiple_baseline != LowMultipleBaseline::HeightFraction {
            return None;
        }
        // quirk: LowMultipleBaseline::HeightFraction (src/quirks.rs)
        let part = height - self.floor(height);
        Some(if self.half_dot_side(height).is_lt() {
            LowBaseline::BelowTop(self.snap(baseline - part.div_toward_zero(2)))
        } else {
            LowBaseline::AboveBottom(self.snap(height - baseline))
        })
    }

    /// The space after of a paragraph, `after` (with the room of a bottom border that the box
    /// holds as space after), that the box of a line of the spacing `rule` holds, when that space
    /// follows the line (`spaced`) and no taller object or document grid sizes the line: all of
    /// it at automatic spacing at or above single spacing under
    /// `MultipleBaseline::DescentAboveExtra` or `DescentAboveExtraOneDot`, at automatic spacing
    /// below single spacing under `LowSpaceAfter::Held`, and at at-least spacing under
    /// `AtLeastSpaceAfter::Held`, whether the minimum sets the line's height or, at most the
    /// single line, leaves the line the box of single spacing; none otherwise. A line in a table
    /// cell (`in_cell`) holds it only under `CellSpaceAfter::Held`.
    #[must_use]
    pub fn held_after(
        self,
        after: Length,
        rule: LineSpacing,
        spaced: bool,
        in_cell: bool,
    ) -> Length {
        // quirk: CellSpaceAfter::Held (src/quirks.rs)
        let spaced = spaced && (!in_cell || self.quirks.cell_space_after == CellSpaceAfter::Held);
        // quirk: MultipleBaseline::DescentAboveExtra (src/quirks.rs)
        // quirk: MultipleBaseline::DescentAboveExtraOneDot (src/quirks.rs)
        let auto = matches!(rule, LineSpacing::Auto(n) if n >= LINE)
            && matches!(
                self.quirks.multiple_baseline,
                MultipleBaseline::DescentAboveExtra | MultipleBaseline::DescentAboveExtraOneDot
            );
        // quirk: LowSpaceAfter::Held (src/quirks.rs)
        let low = matches!(rule, LineSpacing::Auto(n) if n < LINE)
            && self.quirks.low_space_after == LowSpaceAfter::Held;
        // quirk: AtLeastSpaceAfter::Held (src/quirks.rs)
        let at_least = matches!(rule, LineSpacing::AtLeast(_))
            && self.quirks.at_least_space_after == AtLeastSpaceAfter::Held;
        if spaced && (auto || low || at_least) {
            after
        } else {
            Length::ZERO
        }
    }
}

impl Device {
    /// The length of `twips` whole twips in whole parts of `params::HEIGHT_PARTS_PER_POINT` of a
    /// point, the nearest a half up, where the device adds a length of whole twips down the page
    /// in those parts (`TwipLengthUnit::Nearest4096ths`). `None` where it adds the half-EMUs.
    #[must_use]
    pub fn twip_parts(self, twips: i64) -> Option<i64> {
        let twips_per_point = Length::UNITS_PER_POINT / Length::UNITS_PER_TWIP;
        self.in_twip_parts(twips).map(|twips| {
            f_office_units::div_round(
                twips * crate::params::HEIGHT_PARTS_PER_POINT,
                twips_per_point,
            )
        })
    }

    /// The length of a line whose height is a line grid's pitch of `pitch` whole twips times
    /// `lines` 240ths of a step, [`LINE`] for each whole step, in whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point, as the device enters it down the page: the
    /// line's whole height as any length of whole twips ([`Self::twip_parts`]) under
    /// `GridPitchUnit::AsTwips`, `None` where it is not whole twips; and under
    /// `GridPitchUnit::RoundedDown4096ths` the pitch in whole parts rounded down, times the
    /// spacing, rounded down: once for each whole step, and for a line of 1.25 lines on a pitch
    /// of 312 twips 79,871 parts, one part short of its 390 twips. `None` where the device adds
    /// the half-EMUs.
    #[must_use]
    pub fn grid_line_parts(self, pitch: i64, lines: i64) -> Option<i64> {
        match self.quirks.grid_pitch_unit {
            GridPitchUnit::AsTwips => (pitch * lines % LINE == 0)
                .then(|| self.twip_parts(pitch * lines / LINE))
                .flatten(),
            // quirk: GridPitchUnit::RoundedDown4096ths (src/quirks.rs)
            GridPitchUnit::RoundedDown4096ths => {
                let twips_per_point = Length::UNITS_PER_POINT / Length::UNITS_PER_TWIP;
                self.in_twip_parts(pitch).map(|pitch| {
                    let parts =
                        (pitch * crate::params::HEIGHT_PARTS_PER_POINT).div_euclid(twips_per_point);
                    (parts * lines).div_euclid(LINE)
                })
            }
        }
    }

    /// The value `value` of a length of whole twips, or of a place that such lengths reach,
    /// where the device adds those lengths down the page in whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point (`TwipLengthUnit::Nearest4096ths`). `None`
    /// where it adds the half-EMUs.
    #[must_use]
    pub fn in_twip_parts<T>(self, value: T) -> Option<T> {
        match self.quirks.twip_length_unit {
            TwipLengthUnit::HalfEmus => None,
            // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
            TwipLengthUnit::Nearest4096ths => Some(value),
        }
    }

    /// The kind `kind` of a line of exact height that ends its paragraph with its space after
    /// following it, where the page rounds the parts of such a line's bottom on their own
    /// (`ExactSpacedBottom::PartsRounded`). `None` where it rounds their sum.
    #[must_use]
    pub fn spaced_exact_bottom<T>(self, kind: T) -> Option<T> {
        match self.quirks.exact_spaced_bottom {
            ExactSpacedBottom::SumRounded => None,
            // quirk: ExactSpacedBottom::PartsRounded (src/quirks.rs)
            ExactSpacedBottom::PartsRounded => Some(kind),
        }
    }

    /// The height of a line in whole parts of `params::HEIGHT_PARTS_PER_POINT` of a point, which
    /// `height` gives, where the target holds the heights of lines of automatic spacing in them
    /// (`LineHeightUnit::Whole4096ths`). `None` where it holds half-EMUs.
    pub fn whole_line_height<T>(self, height: impl FnOnce() -> Option<T>) -> Option<T> {
        match self.quirks.line_height_unit {
            LineHeightUnit::HalfEmus => None,
            // quirk: LineHeightUnit::Whole4096ths (src/quirks.rs)
            LineHeightUnit::Whole4096ths => height(),
        }
    }

    /// The space `dropped` before a first line at the body's top on a page, which a natural
    /// break dropped, that the line's box holds above the page's top for the rounding of its
    /// baseline (`DroppedSpaceBox::HeldAbove`). `None` where the box leaves it out.
    #[must_use]
    pub fn held_dropped_space<T>(self, dropped: T) -> Option<T> {
        match self.quirks.dropped_space_box {
            DroppedSpaceBox::LeftOut => None,
            // quirk: DroppedSpaceBox::HeldAbove (src/quirks.rs)
            DroppedSpaceBox::HeldAbove => Some(dropped),
        }
    }

    /// The result of `above` for a line of multiple spacing whose descent the device puts above
    /// the extra spacing (`MultipleBaseline::DescentAboveExtra`), such as its baseline or whether
    /// its box holds its spaces. `None` where the device rounds the ascent of such a line.
    pub fn descent_above_extra<T>(self, above: impl FnOnce() -> T) -> Option<T> {
        match self.quirks.multiple_baseline {
            MultipleBaseline::RoundedAscent => None,
            // quirk: MultipleBaseline::DescentAboveExtra (src/quirks.rs)
            // quirk: MultipleBaseline::DescentAboveExtraOneDot (src/quirks.rs)
            MultipleBaseline::DescentAboveExtra | MultipleBaseline::DescentAboveExtraOneDot => {
                Some(above())
            }
        }
    }

    /// The offset of the baseline below the rounded top of a line whose descent the device puts
    /// above the extra spacing, from its `ascent` part and its `descent` part: the larger of the
    /// two, and under `MultipleBaseline::DescentAboveExtraOneDot` at most one dot below the
    /// ascent part.
    #[must_use]
    pub fn held_baseline(self, ascent: Length, descent: Length) -> Length {
        match self.quirks.multiple_baseline {
            MultipleBaseline::RoundedAscent | MultipleBaseline::DescentAboveExtra => {
                ascent.max(descent)
            }
            // quirk: MultipleBaseline::DescentAboveExtraOneDot (src/quirks.rs)
            MultipleBaseline::DescentAboveExtraOneDot => {
                ascent.max(descent.min(ascent + self.dots(1)))
            }
        }
    }

    /// The offset of the baseline below the rounded top of the box of a line below single
    /// spacing that holds its paragraph's bottom border room, from its `ascent` part and its
    /// descent part `own`, whose box ends the border's room below the line: the larger of the two,
    /// and under `BorderRoomBaseline::WithinOneDot` at most one dot below the smaller, with the
    /// descent part `reach` in place of `own` where the box reaches down to a frame's bottom.
    #[must_use]
    pub fn border_room_baseline(
        self,
        ascent: Length,
        (own, reach): (Length, Option<Length>),
    ) -> Length {
        match self.quirks.border_room_baseline {
            BorderRoomBaseline::Larger => ascent.max(own),
            // quirk: BorderRoomBaseline::WithinOneDot (src/quirks.rs)
            BorderRoomBaseline::WithinOneDot => {
                let descent = reach.unwrap_or(own);
                ascent.max(descent).min(ascent.min(descent) + self.dots(1))
            }
        }
    }
}
