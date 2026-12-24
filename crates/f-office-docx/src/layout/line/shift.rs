//! Where a line moves across its column: the alignment of the line, and how a justified line
//! spreads its free space over its spaces, or over its punctuation and gaps.

use f_office_units::Length;

use super::LinePlace;
use crate::character_class::CharacterClass;
use crate::layout::measure::JUSTIFIED_SHRINK;
use crate::layout::{Layout, decisions};
use crate::lines::{Line, LineEnd, Piece, shrinks_space, stretches};
use crate::mode::ShareRounding;
use crate::params;
use crate::props::{Alignment, ParaProps};
use crate::quirks::Quirks;
use crate::styles::{Settings, SoftBreakLines};

/// Where a line moves across its column: the offset of a centered or right-aligned line, and
/// the free space that a justified line spreads over its spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct Shift {
    pub(in crate::layout) offset: Length,
    pub(in crate::layout) spread: Length,
}

/// How a justified line splits its free space over its stretched spaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct SpaceShares {
    /// What each stretched space takes: an equal share, toward zero to a whole half-EMU.
    pub(in crate::layout) per_space: Length,
    /// The part of the free space that the equal shares leave: how far the line's right edge
    /// lies past the exact right edge of its text.
    pub(in crate::layout) rest: Length,
}

/// How an overfull line with compressed East Asian punctuation shrinks each inner punctuation
/// blank half (whose natural width is half its full em).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) enum MarkShrink {
    /// No inner punctuation mark shrinks.
    #[default]
    None,
    /// Every inner blank half gives up the same length (zero or below).
    Uniform(Length),
    /// Each inner blank half shrinks down to `floor` (zero or above), clamping at zero when its
    /// own blank half is already narrower than `floor`: `-(half - floor).max(0)`. Used before
    /// compatibility mode 15 and, with `Floor(Length::ZERO)`, whenever marks saturate their full
    /// blank halves before spilling into automatic spaces.
    Floor(Length),
    /// Each inner blank half shrinks proportionally to its own blank half:
    /// `-ceil(|taken| * half / total_cap)` (with `taken <= 0`, `total_cap > 0`). Used from
    /// compatibility mode 15.
    Proportional { taken: Length, total_cap: Length },
}

impl MarkShrink {
    /// Whether this shrink leaves every inner blank half unchanged.
    pub(in crate::layout) fn is_zero(self) -> bool {
        match self {
            Self::None => true,
            Self::Uniform(s) => s == Length::ZERO,
            Self::Floor(_) => false,
            Self::Proportional { taken, total_cap } => {
                taken >= Length::ZERO || total_cap <= Length::ZERO
            }
        }
    }

    /// What a mark whose blank half is `half` gives up (zero or below).
    pub(in crate::layout) fn for_half(self, half: Length) -> Length {
        match self {
            Self::None => Length::ZERO,
            Self::Uniform(s) => s,
            Self::Floor(floor) => -(half - floor).max(Length::ZERO),
            Self::Proportional { taken, total_cap } => {
                if taken >= Length::ZERO || total_cap <= Length::ZERO || half <= Length::ZERO {
                    return Length::ZERO;
                }
                let cap = i128::from(total_cap.units());
                let num = i128::from(taken.units()) * i128::from(half.units()) - cap + 1;
                Length::from_units(i64::try_from(num / cap).unwrap_or(0))
            }
        }
    }
}

impl Shift {
    /// How `line` splits its free space over its stretched spaces, or no share at all when the
    /// inner blank halves of its punctuation marks shrink instead (`mark_shrink` not zero).
    pub(in crate::layout) fn space_shares(
        &self,
        line: &Line,
        mark_shrink: MarkShrink,
    ) -> SpaceShares {
        match adjusted_spaces(line, self.spread) {
            Some(n) if mark_shrink.is_zero() => {
                let per_space = self.spread.div_toward_zero(n);
                SpaceShares {
                    per_space,
                    rest: self.spread - per_space * n,
                }
            }
            _ => SpaceShares::default(),
        }
    }
}

impl Shift {
    /// The shares of `line`'s free space that the edge check of right-edge steps counts under
    /// `EdgeShares::ExactFree`, where the line spreads its free space over its stretched spaces
    /// with `shares`, rounding took `lost` from the advances of its glyphs (a numerator over a
    /// positive denominator in half-EMUs, [`Layout::free_rounding`]) and the compatibility mode
    /// rounds the shares with `rounding`. Nothing for a line that spreads no free space over its
    /// spaces.
    pub(in crate::layout) fn counted_shares(
        &self,
        line: &Line,
        (shares, mark_shrink): (SpaceShares, MarkShrink),
        lost: (i128, i128),
        rounding: ShareRounding,
    ) -> Option<CountedShares> {
        let spaces = adjusted_spaces(line, self.spread)?;
        let (lost, per) = lost;
        (self.spread != Length::ZERO && mark_shrink.is_zero() && per > 0).then(|| CountedShares {
            free: (i128::from(self.spread.units()) * per - lost, per),
            spaces,
            per_space: shares.per_space,
            rounding,
        })
    }
}

/// The shares of a justified line's free space that the edge check of right-edge steps counts
/// under `EdgeShares::ExactFree` ([`Shift::counted_shares`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CountedShares {
    /// The free space that the exact advances of the line's glyphs leave, in half-EMUs: a
    /// numerator over a positive denominator.
    free: (i128, i128),
    /// How many spaces the line stretches.
    spaces: i64,
    /// What each stretched space takes on the line ([`SpaceShares::per_space`]).
    per_space: Length,
    /// How the shares round to whole parts of a point.
    rounding: ShareRounding,
}

impl CountedShares {
    /// The sum of the shares of the line's first `k` stretched spaces, in whole parts of
    /// `params::SHARE_PARTS_PER_POINT`.
    fn summed_parts(&self, k: i64) -> i128 {
        let (free, per) = self.free;
        let parts = i128::from(params::SHARE_PARTS_PER_POINT);
        let spaces = i128::from(self.spaces);
        // The line's free space in whole parts, to the nearest, a half away from zero.
        let (numerator, whole) = (free * parts, per * i128::from(Length::UNITS_PER_POINT));
        let total = (2 * numerator + numerator.signum() * whole) / (2 * whole);
        match self.rounding {
            // Division of integers rounds toward zero.
            ShareRounding::SumTowardZero => i128::from(k) * total / spaces,
            ShareRounding::RemainderFirst => {
                let (each, left) = (total / spaces, total % spaces);
                i128::from(k) * each + left.signum() * i128::from(k).min(left.abs())
            }
        }
    }

    /// What the edge check counts in the advance of the line's `k`-th stretched space, from 1,
    /// beside the share that the line gives it: the sum of the shares up to it less the sum up to
    /// the space before, less that share, in half-EMUs as a numerator over a positive
    /// denominator.
    pub(in crate::layout) fn excess(&self, k: i64) -> (i128, i128) {
        let parts = i128::from(params::SHARE_PARTS_PER_POINT);
        let own = self.summed_parts(k) - self.summed_parts(k - 1);
        (
            own * i128::from(Length::UNITS_PER_POINT) - i128::from(self.per_space.units()) * parts,
            parts,
        )
    }
}

/// How many spaces `line` stretches on positive expansion (`spread >= 0`) or shrinks on an
/// overfull line (`spread < 0`), from its first stretched piece up to its last visible one, or
/// `None` when none apply.
pub(super) fn adjusted_spaces(line: &Line, spread: Length) -> Option<i64> {
    let shrinking = spread < Length::ZERO;
    let spaces = line
        .placed
        .iter()
        .take(line.written())
        .skip(line.first_stretched())
        .filter(|p| {
            if shrinking {
                shrinks_space(&p.piece)
            } else {
                stretches(&p.piece)
            }
        })
        .count();
    i64::try_from(spaces).ok().filter(|n| *n > 0)
}

/// How many spaces `line` stretches on positive expansion, from its first stretched piece up to
/// its last visible one, or `None` when it stretches none.
pub(super) fn stretched_spaces(line: &Line) -> Option<i64> {
    adjusted_spaces(line, Length::ZERO)
}

/// Whether `line` is aligned as its paragraph's last line: it is the last one (`last`), or it
/// ends in a soft line break where the document's `settings` keep such lines from being
/// justified (the compatibility option `w:doNotExpandShiftReturn`, ECMA-376 Part 1, 17.15.3.5)
/// and the target's `quirks` follow them.
pub(in crate::layout) fn aligned_as_last(
    line: &Line,
    last: bool,
    settings: &Settings,
    quirks: &Quirks,
) -> bool {
    last || (matches!(line.end, LineEnd::Break(_))
        && decisions::followed_soft_break_lines(quirks, settings.soft_break_lines)
            == Some(SoftBreakLines::AsLastLine))
}

impl Layout<'_> {
    /// Whether `line` at `place` aligns as its paragraph's last line: [`aligned_as_last`] with
    /// `place.last`, plus a wrapped line immediately before an inline VML horizontal rule
    /// (`place.before_rule && line.end == LineEnd::Wrap`). A soft line break (`LineEnd::Break`)
    /// before a horizontal rule still follows `w:doNotExpandShiftReturn`.
    pub(super) fn line_aligned_as_last(&self, line: &Line, place: LinePlace) -> bool {
        aligned_as_last(
            line,
            place.last || (place.before_rule && line.end == LineEnd::Wrap),
            self.settings,
            &self.context.quirks,
        )
    }

    /// The alignment of `line` at `place` in a paragraph of the properties `props`, and where
    /// the line moves across its column. A line that ends in a soft line break is aligned as
    /// the last line where [`aligned_as_last`] says so. A justified last line whose free space
    /// is negative (held on the line by shrinking its spaces) keeps its justified alignment so
    /// right-to-left last lines shrink their spaces just as left-to-right ones do. A line of
    /// another alignment whose free space is negative only because its glyphs fit narrower than
    /// they draw (it fits at the widths of the fit test, [`Line::tested_width`]) shrinks its
    /// spaces by the overrun too, so that it fills its width. An overfull line of a right-to-left
    /// paragraph, whose spaces take none of its negative free space, moves as
    /// [`decisions::overfull_right_to_left_offset`] says.
    pub(super) fn alignment_and_shift(
        &self,
        line: &Line,
        props: &ParaProps,
        place: LinePlace,
    ) -> (Alignment, Shift) {
        if line.hung {
            let width = line.fit_end_of(line.written().saturating_sub(1));
            return (
                Alignment::Both,
                Shift {
                    offset: Length::ZERO,
                    spread: place.width - width,
                },
            );
        }
        let free = place.width - line.fit_width();
        if let Some(display) = line.display_align.or(props.display_align) {
            return display_math_shift(
                line,
                props,
                place,
                (display, self.settings.math_display.disp_def, free),
            );
        }
        if props.is_distributed() && free > Length::ZERO && self.has_no_distributed_gap(line, props)
        {
            return (
                Alignment::Center,
                Shift {
                    offset: free.div_toward_zero(2),
                    spread: Length::ZERO,
                },
            );
        }
        let last = !props.is_distributed() && self.line_aligned_as_last(line, place);
        let alignment = line_alignment(props, last && free >= Length::ZERO);
        let mut shift = fitted_overrun(
            shift(alignment, free, last),
            free,
            (line.tested_width(), place.width),
        );
        let spaces_take =
            shift.spread != Length::ZERO && adjusted_spaces(line, shift.spread).is_some();
        if props.flags().bidi && free < Length::ZERO && !spaces_take {
            shift.offset = decisions::overfull_right_to_left_offset(&self.context.quirks, free);
        }
        (alignment, shift)
    }

    /// The gaps that a distributed line (`w:jc="distribute"`) of a paragraph with the properties
    /// `props` widens.
    pub(super) fn distributed_gaps(&self, props: &ParaProps) -> GapSpreadMode {
        let flags = props.flags();
        let spaces = (flags.auto_space_digits, flags.auto_space_latin);
        decisions::distributed_gaps(&self.context.quirks, self.settings, spaces)
    }

    /// Whether the distributed line `line` has nothing to widen, so that it stands in the middle
    /// of its room: it holds one piece, or no gap and no space of it takes a share
    /// ([`GapSpreadMode::Characters`]). Below the mode whose spaces share by width, a
    /// `w:fitText` region keeps the line at its left edge.
    fn has_no_distributed_gap(&self, line: &Line, props: &ParaProps) -> bool {
        let first = line.first_stretched();
        if first == 0 && line.last_visible() == Some(0) {
            return true;
        }
        let mode = self.distributed_gaps(props);
        let fitted = || {
            line.placed
                .iter()
                .skip(first)
                .any(|p| matches!(p.piece, Piece::Glyph(g) if g.fit_text.is_some()))
        };
        matches!(mode, GapSpreadMode::Characters { .. })
            && line.last_visible().is_some()
            && stretched_spaces(line).is_none()
            && !(0..line.placed.len()).any(|index| spread_gap_in(line, index, mode))
            && (self.uses_width_share_mode() || !fitted())
    }
}

/// Alignment and shift for a display-math line (`m:oMathPara` or bare/break-isolated `m:oMath`).
///
/// - When `m:dispDef` is on (default), OMML `display` places the line directly (physical
///   left/right even in `<w:bidi/>` paragraphs; `centerGroup` left-aligns narrower lines to the
///   centered block edge).
/// - When `m:dispDef` is off (`0`), `centerGroup` stops centering as a block; OMML `display`
///   applies an inner math offset (`0` for `left`/`centerGroup`, `free/2` for `center`, `free`
///   for `right`), and the paragraph's own `w:jc` (ignoring `<w:bidi/>`) then aligns the
///   remaining free space `free - inner`.
fn display_math_shift(
    line: &Line,
    props: &ParaProps,
    place: LinePlace,
    (display, disp_def, free): (crate::props::DisplayLineAlign, bool, Length),
) -> (Alignment, Shift) {
    use crate::props::DisplayLineAlign;
    if disp_def {
        if display == DisplayLineAlign::CenterGroup
            && let Some(group) = center_group_shift(line, place)
        {
            return group;
        }
        let alignment = display.alignment();
        return (alignment, shift(alignment, free, true));
    }
    let free = free.max(Length::ZERO);
    let inner = match display {
        DisplayLineAlign::Left | DisplayLineAlign::CenterGroup => Length::ZERO,
        DisplayLineAlign::Center => free.div_toward_zero(2),
        DisplayLineAlign::Right => free,
    };
    let remaining = free - inner;
    let outer = match props.alignment.unwrap_or(Alignment::Start) {
        Alignment::Center => remaining.div_toward_zero(2),
        Alignment::End => remaining,
        Alignment::Start | Alignment::Both | Alignment::ThaiDistribute => Length::ZERO,
    };
    let offset = inner + outer;
    let alignment = if offset == Length::ZERO || (inner > Length::ZERO && outer > Length::ZERO) {
        Alignment::Start
    } else if offset == free {
        Alignment::End
    } else {
        Alignment::Center
    };
    (
        alignment,
        Shift {
            offset,
            spread: Length::ZERO,
        },
    )
}

/// Alignment and shift override for a `centerGroup` display-math line: a hard-break line is
/// left-aligned, and a line narrower than its group's widest line is left-aligned to the
/// centered block edge rather than centered independently.
fn center_group_shift(line: &Line, place: LinePlace) -> Option<(Alignment, Shift)> {
    if matches!(line.end, LineEnd::PageBreak | LineEnd::ColumnBreak) {
        return Some((
            Alignment::Start,
            Shift {
                offset: Length::ZERO,
                spread: Length::ZERO,
            },
        ));
    }
    let group_width = place.center_group_width?;
    (group_width > line.width()).then(|| {
        let offset = (place.width - group_width)
            .max(Length::ZERO)
            .div_toward_zero(2);
        (
            Alignment::Start,
            Shift {
                offset,
                spread: Length::ZERO,
            },
        )
    })
}

/// The alignment of a line. A right-to-left paragraph starts at the right edge, and so does
/// the last line of its justified text.
pub(super) fn line_alignment(props: &ParaProps, last: bool) -> Alignment {
    let rtl = props.flags().bidi;
    match (props.alignment.unwrap_or(Alignment::Start), rtl) {
        (Alignment::Start, true) => Alignment::End,
        (Alignment::Both | Alignment::ThaiDistribute, true) if last => Alignment::End,
        (Alignment::End, true) => Alignment::Start,
        (alignment, _) => alignment,
    }
}

/// The character and blank-half width (half an em) of the glyph at `index` of `line` when it is
/// not part of a list label and its blank punctuation half has not already been closed up by East
/// Asian punctuation kerning.
fn open_glyph_half(line: &Line, index: usize) -> Option<(char, Length)> {
    match line.placed.get(index).map(|p| p.piece) {
        Some(Piece::Glyph(g)) if !g.label && g.punctuation_half.is_open() => Some((
            g.ch,
            g.punctuation_half.full_em(g.advance).div_toward_zero(2),
        )),
        _ => None,
    }
}

/// The character of the glyph at `index` of `line` when it is not part of a list label and its
/// blank punctuation half has not already been closed up by East Asian punctuation kerning.
fn open_glyph(line: &Line, index: usize) -> Option<char> {
    open_glyph_half(line, index).map(|(ch, _)| ch)
}

/// The blank halves of punctuation right before the piece at `index` of `line`: that of a
/// closing mark (or a Japanese middle dot) before it and that of an opening mark at it. The blank
/// half of a closing mark is its right half, that of an opening mark its left half, and that of a
/// centered mark its two blank quarters. Marks already closed by punctuation kerning carry no
/// remaining blank half.
fn blank_halves_before(line: &Line, index: usize, sides: MarkSides) -> i64 {
    let closing =
        index > 0 && open_glyph(line, index - 1).is_some_and(|ch| sides.has_trailing_half(ch));
    let opening = open_glyph(line, index).is_some_and(crate::lines::opening_mark);
    i64::from(closing) + i64::from(opening)
}

/// Whether `line` ends with an open punctuation mark that stands in the middle of its em
/// ([`MarkSides::splits`]).
pub(in crate::layout) fn has_centered_end_mark(line: &Line, sides: MarkSides) -> bool {
    line.last_visible()
        .and_then(|at| open_glyph(line, at))
        .is_some_and(|ch| sides.splits(ch))
}

/// The blank part after the ink of the mark that ends `line`, when its last visible piece is a
/// mark with a blank half after it ([`MarkSides::has_trailing_half`]) that punctuation kerning
/// has not closed up: a quarter of its em for a mark that stands in the middle of its em
/// ([`MarkSides::splits`]), and half its em for another. Zero when the line ends otherwise.
pub(in crate::layout) fn end_mark_blank(line: &Line, sides: MarkSides) -> Length {
    match end_mark_half(line, sides) {
        // A centered mark's blank half is split between its two sides.
        Some((half, true)) => half.div_toward_zero(2),
        Some((half, false)) => half,
        None => Length::ZERO,
    }
}

/// The blank half of the mark that ends `line` ([`end_mark_blank`]), half its em, and whether
/// the mark stands in the middle of its em; `None` when the line ends otherwise.
fn end_mark_half(line: &Line, sides: MarkSides) -> Option<(Length, bool)> {
    let last = line.last_visible().and_then(|last| line.placed.get(last));
    match last.map(|placed| placed.piece) {
        Some(Piece::Glyph(g))
            if !g.label && g.punctuation_half.is_open() && sides.has_trailing_half(g.ch) =>
        {
            let half = g.punctuation_half.full_em(g.advance).div_toward_zero(2);
            Some((half, sides.splits(g.ch)))
        }
        _ => None,
    }
}

/// What the mark that ends a line gives where the line's marks share its overrun with it
/// ([`end_mark_share`]): the gap before the end mark, at the piece `at`, takes `gap`, each of the
/// line's last `widened` gaps, up to that one, takes `each` more, and each gap after the piece
/// `first` up to that one takes `every` more. Nothing on another line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct EndMarkShare {
    /// The index of the end mark's piece on the line.
    at: usize,
    /// What the gap before the end mark takes: below zero where the mark's left blank quarter
    /// shrinks, and the rest of the widening of the last gaps where they widen.
    gap: Length,
    /// How many of the line's last gaps take `each`.
    widened: usize,
    /// What each of those gaps takes: above zero where they widen, below zero where they narrow.
    each: Length,
    /// The index of the line's first stretched piece.
    first: usize,
    /// What each gap after the piece `first`, up to the end mark, takes.
    every: Length,
}

impl EndMarkShare {
    /// What the share adds to the place of the piece at `index` of the line, and so to the
    /// places of every piece after it.
    pub(in crate::layout) fn before(&self, index: usize) -> Length {
        let own = if index == self.at {
            self.gap
        } else {
            Length::ZERO
        };
        let widens = index <= self.at && index + self.widened > self.at;
        let all = index > self.first && index <= self.at;
        own + if widens { self.each } else { Length::ZERO }
            + if all { self.every } else { Length::ZERO }
    }
}

/// What a mark that stands in the middle of its em and ends a line does with the line's overrun
/// past its right blank quarter ([`end_mark_share`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum CenteredEnd {
    /// It takes a share of the overrun beside the inner marks, and its right blank quarter lies
    /// past the line's width.
    Shares,
    /// Its box stays within the line while the inner marks and the line's characters can give
    /// the overrun with no more than the end mark's right blank quarter from the characters
    /// ([`staying_in`]), and it takes a share as with [`CenteredEnd::Shares`] past that: in a
    /// paragraph where Word may hang a mark past the margin.
    StaysIn,
}

/// How the marks of `line` share its overrun `over` where the line ends with a mark that stands
/// in the middle of its em ([`MarkSides::splits`]) and runs past its width by more than that
/// mark's right blank quarter ([`end_mark_blank`]).
///
/// With [`CenteredEnd::Shares`], each inner blank half and the end mark give an equal share,
/// `over` over their count, rounded down in half-EMUs as [`compressed_marks_and_auto_space`]
/// rounds, capping
/// marks at their blank halves and spilling any remaining overrun into East Asian automatic
/// spaces (`w:autoSpaceDE` / `w:autoSpaceDN`). The end mark's right blank quarter lies past the
/// line's width, and the gap before it gives the rest of its share. Where that rest is below
/// zero, the line is that much short of its place, and its last gaps widen by about one `dot`
/// each: as many gaps as the rest holds dots, rounded, at least one and at most every gap before
/// the end mark. With [`CenteredEnd::StaysIn`], the end mark's box stays within the line as
/// [`staying_in`] says, and past that the marks share as with [`CenteredEnd::Shares`]. The shrink
/// of each inner half, any automatic-space shrink, and the end mark's share; `None` on another
/// line.
pub(in crate::layout) fn end_mark_share(
    line: &Line,
    over: Length,
    sides: MarkSides,
    (end, dot): (CenteredEnd, Length),
) -> Option<(MarkShrink, AutoSpaceSpread, EndMarkShare)> {
    let at = line.last_visible()?;
    let centered = open_glyph(line, at).is_some_and(|ch| sides.splits(ch));
    let quarter = end_mark_blank(line, sides);
    if !centered || quarter <= Length::ZERO || over <= quarter {
        return None;
    }
    if end == CenteredEnd::StaysIn
        && let Some(kept) = staying_in(line, over, sides, (quarter, dot))
    {
        return Some(kept);
    }
    let inner_halves: i64 = (0..line.placed.len())
        .map(|index| inner_blank_halves_before(line, index, sides))
        .sum();
    let inner_cap = inner_blank_half_capacity(line, sides);
    let end_half = quarter * 2;
    let auto_total = total_auto_space(line);
    if auto_total > Length::ZERO && over > inner_cap + end_half {
        let shrink = if inner_halves > 0 {
            MarkShrink::Floor(Length::ZERO)
        } else {
            MarkShrink::None
        };
        let auto = AutoSpaceSpread {
            taken: -(over - inner_cap - end_half).min(auto_total),
            total: auto_total,
        };
        let share = EndMarkShare {
            at,
            gap: -quarter,
            ..EndMarkShare::default()
        };
        return Some((shrink, auto, share));
    }
    let halves = inner_halves + 1;
    let shrink = Length::from_units((-over.units() - halves + 1) / halves);
    let rest = shrink + quarter;
    if rest <= Length::ZERO {
        let share = EndMarkShare {
            at,
            gap: rest,
            ..EndMarkShare::default()
        };
        return Some((
            MarkShrink::Uniform(shrink),
            AutoSpaceSpread::default(),
            share,
        ));
    }
    let gaps = i64::try_from(at).ok()?;
    let widened = ((rest.units() + dot.units() / 2) / dot.units().max(1)).clamp(1, gaps.max(1));
    let each = rest.div_toward_zero(widened);
    let share = EndMarkShare {
        at,
        gap: rest - each * widened,
        widened: usize::try_from(widened).ok()?,
        each,
        ..EndMarkShare::default()
    };
    Some((
        MarkShrink::Uniform(shrink),
        AutoSpaceSpread::default(),
        share,
    ))
}

/// How the marks and characters of `line` take its overrun `over` while the box of its centered
/// end mark, whose right blank quarter is `quarter`, stays within the line
/// ([`CenteredEnd::StaysIn`]). While the inner halves and half of the line's East Asian automatic
/// spaces can give the whole overrun, they do so. Past that, while the rest is at most `quarter`,
/// each inner half gives up its blank half, automatic spaces give half their width, and the rest,
/// in whole `dot`s, comes from the line's characters from its first stretched piece to the end
/// mark, one dot each from the end and one more each from the end for each further round: each
/// character narrows the gap after it, and the end mark's dots lie past the line's width. The
/// shrink of each inner half, any automatic-space shrink, and the share of the gaps; `None` past
/// that, where the end mark takes a share.
fn staying_in(
    line: &Line,
    over: Length,
    sides: MarkSides,
    (quarter, dot): (Length, Length),
) -> Option<(MarkShrink, AutoSpaceSpread, EndMarkShare)> {
    let halves: i64 = (0..line.placed.len())
        .map(|index| inner_blank_halves_before(line, index, sides))
        .sum();
    let full = inner_blank_half_capacity(line, sides);
    let auto_total = total_auto_space(line);
    let auto_cap = if halves > 0 || stretched_spaces(line).is_none() {
        auto_total.div_toward_zero(2)
    } else {
        Length::ZERO
    };
    if over <= full + auto_cap {
        return compressed_marks_and_auto_space(line, -over, sides, false).map(
            |(shrink, auto, excess)| {
                let share = widen_end_mark_room(line, excess, dot).unwrap_or_default();
                (shrink, auto, share)
            },
        );
    }
    let rest = over - full - auto_cap;
    if rest > quarter {
        return None;
    }
    let (first, at) = (line.first_stretched(), line.last_visible()?);
    let characters = i64::try_from(at.checked_sub(first)?).ok()? + 1;
    let dots = (rest.units() + dot.units() / 2) / dot.units().max(1);
    let share = EndMarkShare {
        at,
        widened: usize::try_from(dots % characters - 1).unwrap_or(0),
        each: -dot,
        first,
        every: -(dot * (dots / characters)),
        ..EndMarkShare::default()
    };
    let shrink = if halves > 0 {
        MarkShrink::Floor(Length::ZERO)
    } else {
        MarkShrink::None
    };
    Some((
        shrink,
        AutoSpaceSpread {
            taken: -auto_cap,
            total: auto_total,
        },
        share,
    ))
}

/// How a line that lets its end mark's blank right part hang past the margin widens its gaps
/// in whole `dot`s when the end mark's blank part exceeds the overrun by `room` (above zero) on
/// an unjustified line (or a last line before mode 15): the sign-flipped mirror of the character
/// narrowing in [`staying_in`].
pub(in crate::layout) fn widen_end_mark_room(
    line: &Line,
    room: Length,
    dot: Length,
) -> Option<EndMarkShare> {
    if room <= Length::ZERO {
        return None;
    }
    let (first, at) = (line.first_stretched(), line.last_visible()?);
    let characters = i64::try_from(at.checked_sub(first)?).ok()? + 1;
    let dots = (room.units() + dot.units() / 2) / dot.units().max(1);
    if dots <= 0 {
        return None;
    }
    Some(EndMarkShare {
        at,
        widened: usize::try_from((dots % characters) - 1).unwrap_or(0),
        each: dot,
        first,
        every: dot * (dots / characters),
        ..EndMarkShare::default()
    })
}

/// How a justified line from compatibility mode 15 whose end mark stands in the middle of its em
/// ([`MarkSides::splits`]) shares an overrun `over` past its right blank quarter
/// ([`end_mark_blank`]): the inner blank halves (two quarters each) and the end mark's left blank
/// quarter share the overrun equally, capping marks at their blank halves/quarter and spilling any
/// excess into East Asian automatic spaces (`w:autoSpaceDE` / `w:autoSpaceDN`). Under
/// [`CenteredEnd::StaysIn`] with at least one inner blank half and `over` within the marks plus
/// half the automatic spaces (or when the end mark already `hung` past the margin), the whole
/// `over` is shared; otherwise the end mark's right blank quarter lies past the width and
/// `over - quarter` is shared.
pub(in crate::layout) fn centered_end_mode15(
    line: &Line,
    over: Length,
    sides: MarkSides,
    end: CenteredEnd,
    hung: bool,
    dot: Length,
) -> Option<(MarkShrink, AutoSpaceSpread, EndMarkShare)> {
    let at = line.last_visible()?;
    let centered = open_glyph(line, at).is_some_and(|ch| sides.splits(ch));
    let quarter = end_mark_blank(line, sides);
    if !centered || quarter <= Length::ZERO || over <= Length::ZERO {
        return None;
    }
    let inner_halves: i64 = (0..line.placed.len())
        .map(|index| inner_blank_halves_before(line, index, sides))
        .sum();
    let inner_cap = inner_blank_half_capacity(line, sides);
    let marks_cap = inner_cap + quarter;
    let auto_total = total_auto_space(line);
    let auto_cap = if inner_halves > 0 || stretched_spaces(line).is_none() {
        auto_total.div_toward_zero(2)
    } else {
        Length::ZERO
    };
    let stays_in =
        hung || (end == CenteredEnd::StaysIn && inner_halves > 0 && over <= marks_cap + auto_cap);
    let target = if stays_in { over } else { over - quarter };
    if target <= Length::ZERO {
        return None;
    }
    if auto_total > Length::ZERO && target > marks_cap {
        let mark_shrink = if inner_halves > 0 {
            MarkShrink::Floor(Length::ZERO)
        } else {
            MarkShrink::None
        };
        let auto = AutoSpaceSpread {
            taken: -(target - marks_cap).min(auto_total),
            total: auto_total,
        };
        let share = hung_centered_share(line, at, -quarter, hung, dot);
        return Some((mark_shrink, auto, share));
    }
    let shrink = MarkShrink::Proportional {
        taken: -target,
        total_cap: marks_cap,
    };
    let mark_shrink = if inner_halves > 0 {
        shrink
    } else {
        MarkShrink::None
    };
    let share = hung_centered_share(line, at, shrink.for_half(quarter), hung, dot);
    Some((mark_shrink, AutoSpaceSpread::default(), share))
}

/// Builds the [`EndMarkShare`] for a mode-15 centered end mark with left-quarter shrink `gap`:
/// when the mark hung past the margin (`hung`), distributes `-gap` in whole `dot`s across the
/// line's trailing character gaps (the same dot-narrowing step as [`staying_in`]).
fn hung_centered_share(
    line: &Line,
    at: usize,
    gap: Length,
    hung: bool,
    dot: Length,
) -> EndMarkShare {
    let mut share = EndMarkShare {
        at,
        gap,
        ..EndMarkShare::default()
    };
    if !hung || gap >= Length::ZERO || dot <= Length::ZERO {
        return share;
    }
    let first = line.first_stretched();
    let Some(characters) = at
        .checked_sub(first)
        .and_then(|diff| i64::try_from(diff).ok())
        .map(|diff| diff + 1)
    else {
        return share;
    };
    let dots = ((-gap).units() + dot.units() / 2) / dot.units().max(1);
    if dots <= 0 {
        return share;
    }
    share.widened = usize::try_from(dots % characters - 1).unwrap_or(0);
    share.each = -dot;
    share.first = first;
    share.every = -(dot * (dots / characters));
    share
}

/// [`blank_halves_before`] the piece at `index` when it lies after the first stretched piece of
/// `line` and not after its last visible one, and else 0: the halves that shrink when the line
/// compresses its punctuation.
pub(super) fn inner_blank_halves_before(line: &Line, index: usize, sides: MarkSides) -> i64 {
    if inner_piece(line, index) {
        blank_halves_before(line, index, sides)
    } else {
        0
    }
}

/// Which sides of a compressed punctuation mark give up its share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum MarkSides {
    /// Every mark gives up its share on its blank half.
    BlankHalf,
    /// Colon, semicolon and middle dot (`：`, `；`, `・`) give up half of their share on each
    /// side (Japanese); the other marks give it up on their blank half.
    Japanese,
    /// A mark that stands in the middle of its em ([`crate::lines::centered_mark`]) gives up
    /// half of its share on each side (Traditional Chinese); the other marks give it up on their
    /// blank half.
    Centered,
}

impl MarkSides {
    /// Whether `ch` splits its compression shrink equally on its left and right sides.
    const fn splits(self, ch: char) -> bool {
        match self {
            Self::BlankHalf => false,
            Self::Japanese => crate::lines::japanese_centered_mark(ch),
            Self::Centered => crate::lines::centered_mark(ch),
        }
    }

    /// The marks that carry a blank half in the script of these sides.
    const fn marks(self) -> crate::lines::BlankMarks {
        match self {
            Self::BlankHalf => crate::lines::BlankMarks::All,
            Self::Japanese => crate::lines::BlankMarks::Japanese,
            Self::Centered => crate::lines::BlankMarks::Traditional,
        }
    }

    /// Whether `ch` carries a compressible blank half counted after it
    /// ([`crate::lines::BlankMarks::closing`]).
    fn has_trailing_half(self, ch: char) -> bool {
        self.marks().closing(ch)
    }
}

/// Split-mark compression share of the piece at `index` of `line` when `sides` splits it across
/// both sides of the mark and both `index` and `index + 1` lie inside the line.
fn split_mark_shrink(
    line: &Line,
    index: usize,
    shrink: MarkShrink,
    sides: MarkSides,
) -> Option<Length> {
    (inner_piece(line, index) && inner_piece(line, index + 1))
        .then(|| open_glyph_half(line, index))
        .flatten()
        .filter(|&(ch, _)| sides.splits(ch))
        .map(|(_, half)| shrink.for_half(half))
}

/// Leading punctuation compression (`<= 0`) before the piece at `index` of `line`: the full share
/// of an opening mark at `index`, or the leading half of a split centered mark at `index`.
pub(in crate::layout) fn inner_mark_shrink_leading(
    line: &Line,
    index: usize,
    shrink: MarkShrink,
    sides: MarkSides,
) -> Length {
    if shrink.is_zero() || !inner_piece(line, index) {
        return Length::ZERO;
    }
    if let Some(s) = split_mark_shrink(line, index, shrink, sides) {
        s.div_toward_zero(2)
    } else if let Some((ch, half)) = open_glyph_half(line, index)
        && crate::lines::opening_mark(ch)
    {
        shrink.for_half(half)
    } else {
        Length::ZERO
    }
}

/// Trailing punctuation compression (`<= 0`) carried after the piece at `index` of `line` when
/// `index + 1` lies inside the line: the full share of a closing mark at `index`, or the trailing
/// half of a split centered mark at `index`.
pub(in crate::layout) fn inner_mark_shrink_trailing(
    line: &Line,
    index: usize,
    shrink: MarkShrink,
    sides: MarkSides,
) -> Length {
    if shrink.is_zero() || !inner_piece(line, index + 1) {
        return Length::ZERO;
    }
    if let Some(s) = split_mark_shrink(line, index, shrink, sides) {
        s - s.div_toward_zero(2)
    } else if let Some((ch, half)) = open_glyph_half(line, index)
        && sides.has_trailing_half(ch)
    {
        shrink.for_half(half)
    } else {
        Length::ZERO
    }
}

/// What the inner blank halves of punctuation right before the piece at `index` of `line` give
/// up under `shrink` ([`inner_blank_halves_before`]). With `Japanese` or `Centered` sides, a mark
/// that stands in the middle of its em for that script between two inner pieces gives up half of
/// its share before itself and the rest after itself, so that the line's total stays the same.
pub(in crate::layout) fn inner_mark_shrink_before(
    line: &Line,
    index: usize,
    shrink: MarkShrink,
    sides: MarkSides,
) -> Length {
    let own = inner_mark_shrink_leading(line, index, shrink, sides);
    let after_mark = index.checked_sub(1).map_or(Length::ZERO, |previous| {
        inner_mark_shrink_trailing(line, previous, shrink, sides)
    });
    own + after_mark
}

/// Whether the piece at `index` of `line` lies after its first stretched piece and not after
/// its last visible one, so that a gap or a blank half before it moves it.
pub(super) fn inner_piece(line: &Line, index: usize) -> bool {
    index > line.first_stretched() && line.last_visible().is_some_and(|v| index <= v)
}

/// Whether the piece at `index` of `line` is a list-label glyph.
fn labeled_glyph(line: &Line, index: usize) -> bool {
    matches!(
        line.placed.get(index).map(|p| p.piece),
        Some(Piece::Glyph(g)) if g.label
    )
}

/// Whether the piece at `index` of `line` is a non-label East Asian gap-spread island glyph
/// (such as an auto-numbered footnote or endnote mark under an East Asian default font).
fn ea_gap_island(line: &Line, index: usize) -> bool {
    matches!(
        line.placed.get(index).map(|p| p.piece),
        Some(Piece::Glyph(g)) if !g.label && g.gap_island != crate::text::GapIsland::None
    )
}

/// Index of the last piece before `index` that is not a zero-width transparent marker.
fn prev_non_transparent_index(line: &Line, index: usize) -> Option<usize> {
    (0..index).rev().find(|&i| {
        line.placed
            .get(i)
            .is_some_and(|p| !crate::layout::measure::is_space_transparent(&p.piece))
    })
}

/// Whether the piece at `index` of `line` stretches on positive justified expansion.
fn is_stretched(line: &Line, index: usize) -> bool {
    line.placed.get(index).is_some_and(|p| stretches(&p.piece))
}

/// Whether `index` is an inline equation island glyph (`GapIsland::Equation`) followed by one of
/// its own equation-adjacent `SpaceKind::BalancedShrink` spaces at `next`.
fn is_equation_followed_by_flank_space(line: &Line, index: usize, next: usize) -> bool {
    matches!(
        line.placed.get(index).map(|p| p.piece),
        Some(Piece::Glyph(g)) if g.gap_island == crate::text::GapIsland::Equation
    ) && matches!(
        line.placed.get(next).map(|p| p.piece),
        Some(Piece::Glyph(g)) if g.space == crate::text::SpaceKind::BalancedShrink
    )
}

/// Whether the gap at `index` lies at the outer boundary of an East Asian gap-spread island:
/// entering an island from a non-island piece (gap placed at the island's first glyph), or
/// leaving an island to a non-island visible piece (gap placed immediately after the island's
/// last glyph so it attaches to that glyph's stretch even when a zero-width `Piece::Note` /
/// `Piece::Endnote` follows). When an inline equation (`GapIsland::Equation`) is followed by its
/// own `SpaceKind::BalancedShrink` flanking space, that space already carries the trailing Phase-3
/// gap after itself, so leaving the equation does not add a second one.
fn island_gap_before(line: &Line, index: usize, include_spaces: bool) -> bool {
    if ea_gap_island(line, index)
        && let Some(prev) = prev_non_transparent_index(line, index)
        && !labeled_glyph(line, prev)
        && !ea_gap_island(line, prev)
        && (include_spaces || !is_stretched(line, prev))
    {
        return true;
    }
    if index > 0
        && ea_gap_island(line, index - 1)
        && let Some(next) = (index..line.placed.len()).find(|&i| {
            line.placed
                .get(i)
                .is_some_and(|p| !crate::layout::measure::is_space_transparent(&p.piece))
        })
        && line.last_visible().is_some_and(|v| next <= v)
        && !labeled_glyph(line, next)
        && !ea_gap_island(line, next)
        && !is_equation_followed_by_flank_space(line, index - 1, next)
        && (include_spaces || !is_stretched(line, next))
    {
        return true;
    }
    false
}

/// Whether the gap before the piece at `index` of `line` takes a share of the room of a
/// justified line without spaces (or in Phase 3 spillover past stretched spaces): it is an inner
/// gap ([`inner_piece`]), neither side belongs to a list label, and either side is full-width,
/// it lies at the outer boundary of an East Asian gap-spread island ([`island_gap_before`]), or
/// the preceding piece is a balanced East Asian space ([`crate::text::SpaceKind::Balanced`] /
/// [`crate::text::SpaceKind::BalancedShrink`]). When `include_spaces` is false (mode 15+), gaps
/// adjacent to stretched spaces ([`stretches`]) are excluded because stretched spaces receive
/// their own Phase-3 share via `space_spread`; when `include_spaces` is true (pre-mode-15),
/// stretched spaces participate in Phase-3 gap spread just like balanced spaces (so `full_width |
/// space` and `space | next` each take a gap).
pub(in crate::layout) fn spread_gap(line: &Line, index: usize, include_spaces: bool) -> bool {
    let full_width = |i: usize| {
        matches!(
            line.placed.get(i).map(|p| p.piece),
            Some(Piece::Glyph(g)) if g.is_east_asian_cell()
        )
    };
    let balanced_space = |i: usize| {
        matches!(
            line.placed.get(i).map(|p| p.piece),
            Some(Piece::Glyph(g))
                if matches!(
                    g.space,
                    crate::text::SpaceKind::Balanced | crate::text::SpaceKind::BalancedShrink
                )
        )
    };
    if !inner_piece(line, index) || labeled_glyph(line, index - 1) || labeled_glyph(line, index) {
        return false;
    }
    // When a zero-width transparent marker (such as `Piece::Note`) sits directly between an
    // island glyph and a full-width glyph (`[1]永`), the leaving-island gap was already counted
    // at the transparent marker (`index - 1`); do not count a second gap at `index`.
    let already_counted_after_island = line
        .placed
        .get(index - 1)
        .is_some_and(|p| crate::layout::measure::is_space_transparent(&p.piece))
        && prev_non_transparent_index(line, index).is_some_and(|prev| ea_gap_island(line, prev));
    let full_width_at = |i: usize| !already_counted_after_island && full_width(i);
    if include_spaces {
        full_width(index - 1)
            || full_width_at(index)
            || island_gap_before(line, index, true)
            || balanced_space(index - 1)
            || is_stretched(line, index - 1)
    } else {
        (!is_stretched(line, index - 1)
            && (full_width(index - 1)
                || (!is_stretched(line, index)
                    && (full_width_at(index) || balanced_space(index - 1)))))
            || island_gap_before(line, index, false)
    }
}

/// Whether `line` contains any non-label full-width glyph, East Asian gap-spread island, or
/// balanced East Asian space that enables East Asian gap spread on a justified line with spaces.
fn has_east_asian_spread_piece(line: &Line) -> bool {
    line.placed.iter().enumerate().any(|(i, p)| {
        !labeled_glyph(line, i)
            && matches!(
                p.piece,
                Piece::Glyph(g)
                    if g.gap_island != crate::text::GapIsland::None
                        || g.is_east_asian_cell()
                        || matches!(
                            g.space,
                            crate::text::SpaceKind::Balanced
                                | crate::text::SpaceKind::BalancedShrink
                        )
            )
    })
}

/// Which inner gaps of a line receive Phase-3 gap spread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) enum GapSpreadMode {
    /// Mode 15+ East Asian justified spillover: full-width/balanced gaps excluding stretched spaces.
    #[default]
    EastAsian,
    /// Pre-mode-15 East Asian justified spillover: full-width/balanced gaps plus stretched spaces.
    EastAsianWithSpaces,
    /// Distributed alignment (`w:jc="distribute"`): every inner non-label character gap (excluding
    /// ligature parts and intra-word cursive Arabic letter joins), including both sides of spaces.
    AllInner,
    /// Distributed alignment where the target widens the gaps between characters
    /// ([`distributed_gap`]): those of `AllInner`, but none at a mark without width, and one
    /// before and one after a note mark or an equation.
    Characters {
        /// Where the target also keeps the text of kerned runs together, whether the paragraph
        /// spaces East Asian letters from digits (`w:autoSpaceDN`) and from Latin letters
        /// (`w:autoSpaceDE`).
        kerned: Option<(bool, bool)>,
    },
    /// Thai distributed alignment (`w:jc="thaiDistribute"`): every inner non-label cluster gap
    /// (excluding ligature parts, zero-advance combining marks, and intra-word cursive Arabic
    /// letter joins), including both sides of spaces.
    ThaiDistribute,
}

/// Whether the adjacent pieces `left` and `right` belong to the same `w:fitText` span.
fn same_fit_text(line: &Line, left: usize, right: usize) -> bool {
    matches!(
        (
            line.placed.get(left).map(|p| p.piece),
            line.placed.get(right).map(|p| p.piece),
        ),
        (Some(Piece::Glyph(a)), Some(Piece::Glyph(b)))
            if a.fit_text.is_some() && a.fit_text == b.fit_text
    )
}

/// Whether the gap before the piece at `index` of `line` takes a share of Phase-3 expansion under
/// `mode`.
pub(in crate::layout) fn spread_gap_in(line: &Line, index: usize, mode: GapSpreadMode) -> bool {
    if let GapSpreadMode::Characters { kerned } = mode {
        return distributed_gap(line, index, kerned);
    }
    if !inner_piece(line, index)
        || labeled_glyph(line, index - 1)
        || labeled_glyph(line, index)
        || same_fit_text(line, index - 1, index)
    {
        return false;
    }
    match mode {
        GapSpreadMode::AllInner | GapSpreadMode::Characters { .. } => {
            character_gap(line, (index - 1, index))
        }
        GapSpreadMode::ThaiDistribute => {
            let attached = matches!(
                line.placed.get(index).map(|p| p.piece),
                Some(Piece::Glyph(g)) if g.part || g.advance == Length::ZERO
            );
            !attached && !is_arabic_piece(line, index - 1) && !is_arabic_piece(line, index)
        }
        GapSpreadMode::EastAsian => spread_gap(line, index, false),
        GapSpreadMode::EastAsianWithSpaces => spread_gap(line, index, true),
    }
}

/// Whether the gap between the pieces of `line` at the places `(left, right)` lies between two
/// characters that a line can move apart: not inside a ligature or beside an Arabic letter.
fn character_gap(line: &Line, (left, right): (usize, usize)) -> bool {
    let is_part = matches!(
        line.placed.get(right).map(|p| p.piece),
        Some(Piece::Glyph(g)) if g.part
    );
    !is_part && !is_arabic_piece(line, left) && !is_arabic_piece(line, right)
}

/// Whether `piece` is no character of a distributed line: a mark without width, or a line or a
/// move of an equation's structure.
const fn is_no_character(piece: &Piece) -> bool {
    crate::layout::measure::is_space_transparent(piece)
        || matches!(
            piece,
            Piece::Shift(_) | Piece::Bar { .. } | Piece::Vinculum { .. } | Piece::Diagonal { .. }
        )
}

/// Whether a distributed line widens the gap before the piece at `index` of `line`
/// ([`GapSpreadMode::Characters`]): the gap right after a character, up to the next one.
fn distributed_gap(line: &Line, index: usize, kerned: Option<(bool, bool)>) -> bool {
    let placed = |at: usize| line.placed.get(at).map(|p| &p.piece);
    let Some(left) = index.checked_sub(1) else {
        return false;
    };
    let next = (index..line.placed.len()).find(|&i| !placed(i).is_some_and(is_no_character));
    let (Some(right), Some(a)) = (next, placed(left)) else {
        return false;
    };
    let Some(b) = placed(right) else {
        return false;
    };
    let inner = left >= line.first_stretched() && line.last_visible().is_some_and(|v| right <= v);
    inner
        && !is_no_character(a)
        && !labeled_glyph(line, left)
        && !labeled_glyph(line, right)
        && !same_fit_text(line, left, right)
        && character_gap(line, (left, right))
        && !(stands_together(a) && stands_together(b))
        && kerned.is_none_or(|spaces| {
            let before = prev_character(line, left).and_then(placed);
            !joined_gap((before, a, b), spaces)
        })
}

/// Index of the last piece before `index` that is a character ([`is_no_character`]).
fn prev_character(line: &Line, index: usize) -> Option<usize> {
    let before = line.placed.get(..index)?;
    before.iter().rposition(|p| !is_no_character(&p.piece))
}

/// Whether `piece` is a glyph of a note mark or an equation
/// ([`crate::text::DistributedSides::Whole`]).
const fn stands_together(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g) if matches!(g.distributed_sides, crate::text::DistributedSides::Whole)
    )
}

/// Whether the gap between the neighbors `a` and `b` of a distributed line stays closed where the
/// target keeps the text of kerned runs together, in a paragraph that spaces East Asian letters
/// from digits and from Latin letters as `spaces` says. A space right after a note mark or an
/// equation (`before`) has its gap before itself, not after.
fn joined_gap((before, a, b): (Option<&Piece>, &Piece, &Piece), spaces: (bool, bool)) -> bool {
    let closed = |piece: &Piece| {
        matches!(
            piece,
            Piece::Glyph(g) if g.distributed_sides == crate::text::DistributedSides::Closed
        )
    };
    let apart = |piece: &Piece| matches!(piece, Piece::Object { .. }) || stands_together(piece);
    let after_space = stretches(a) && !before.is_some_and(stands_together);
    if !(closed(a) || closed(b)) || after_space || apart(a) || apart(b) {
        return false;
    }
    let (Piece::Glyph(first), Piece::Glyph(second)) = (a, b) else {
        return true;
    };
    let auto_space = crate::layout::measure::spaced_letters(first, second, spaces);
    !auto_space || (closed(a) && closed(b))
}

/// Whether the piece at `index` of `line` is an Arabic-script glyph.
fn is_arabic_piece(line: &Line, index: usize) -> bool {
    matches!(
        line.placed.get(index).map(|p| p.piece),
        Some(Piece::Glyph(g))
            if f_office_fonts::ShapedScript::of(g.ch)
                == Some(f_office_fonts::ShapedScript::Arabic)
    )
}

/// Phase-2.5 gap-only threshold before the piece at `index` of `line` in mode 15+ East Asian
/// justified spillover: `1 / EAST_ASIAN_GAP_LEAD_DENOMINATOR` (`em / 64`) of the preceding
/// glyph's nominal em (`Face::line_size`) for each qualifying gap that did not already expand in
/// Phase 2 (`autoSpaceDE` / `autoSpaceDN`).
fn phase25_gap_lead(
    line: &Line,
    index: usize,
    mode: GapSpreadMode,
    faces: crate::text::Faces<'_>,
) -> Length {
    if mode != GapSpreadMode::EastAsian
        || !spread_gap_in(line, index, mode)
        || auto_space_before(line, index) > Length::ZERO
    {
        return Length::ZERO;
    }
    let Some(Piece::Glyph(g)) = line.placed.get(index.wrapping_sub(1)).map(|p| p.piece) else {
        return Length::ZERO;
    };
    let Some(face) = faces.get(g.face) else {
        return Length::ZERO;
    };
    face.line_size
        .div_toward_zero(crate::params::EAST_ASIAN_GAP_LEAD_DENOMINATOR)
}

/// Extra per-gap width added in Phase 2.5 and Phase 3 of East Asian justified-line or distributed
/// expansion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct GapExtra {
    /// Uniform Phase-3 width added at each qualifying gap.
    pub(in crate::layout) width: Length,
    /// Total Phase-2.5 gap-only budget taken by non-`autoSpace` East Asian gaps before Phase 3.
    pub(in crate::layout) lead_taken: Length,
    /// Summed Phase-2.5 `em / 64` capacity across non-`autoSpace` East Asian gaps on the line.
    pub(in crate::layout) lead_total: Length,
    /// Which inner gaps qualify for `width`.
    pub(in crate::layout) mode: GapSpreadMode,
}

impl GapExtra {
    /// Extra gap width placed before the piece at `index` of `line`. A line without a gap share
    /// gives nothing, and its gaps are not looked at: the look at one gap can read the whole line.
    pub(in crate::layout) fn before(
        self,
        line: &Line,
        index: usize,
        faces: crate::text::Faces<'_>,
    ) -> Length {
        let leads = self.lead_taken > Length::ZERO && self.lead_total > Length::ZERO;
        if (self.width == Length::ZERO && !leads) || !spread_gap_in(line, index, self.mode) {
            return Length::ZERO;
        }
        let mut extra = self.width;
        if leads {
            let lead = phase25_gap_lead(line, index, self.mode, faces);
            if lead > Length::ZERO {
                let share = i128::from(self.lead_taken.units()) * i128::from(lead.units())
                    / i128::from(self.lead_total.units());
                extra += Length::from_units(i64::try_from(share).unwrap_or(0));
            }
        }
        extra
    }
}

/// The natural width of the East Asian automatic space (`w:autoSpaceDE` / `w:autoSpaceDN`) before
/// the inner piece at `index` of `line`, or zero when neither side carries one or either side is a
/// list label.
pub(in crate::layout) fn auto_space_before(line: &Line, index: usize) -> Length {
    if !inner_piece(line, index)
        || labeled_glyph(line, index - 1)
        || labeled_glyph(line, index)
        || same_fit_text(line, index - 1, index)
    {
        return Length::ZERO;
    }
    match line.placed.get(index - 1).map(|p| p.piece) {
        Some(Piece::Glyph(g)) if g.trailing_auto_space > Length::ZERO => g.trailing_auto_space,
        _ => Length::ZERO,
    }
}

/// How much of a justified line's free space or overrun its East Asian automatic spaces
/// (`w:autoSpaceDE` / `w:autoSpaceDN`) take in total (`taken`) in proportion to their summed
/// natural width (`total`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct AutoSpaceSpread {
    taken: Length,
    total: Length,
}

impl AutoSpaceSpread {
    /// Constructs an automatic-space spread for unit tests.
    #[cfg(test)]
    pub(in crate::layout) const fn new(taken: Length, total: Length) -> Self {
        Self { taken, total }
    }

    /// What the automatic space before the piece at `index` of `line` adds to its place (positive
    /// on expansion, negative on overrun compression), proportional to that gap's own automatic
    /// space width.
    pub(in crate::layout) fn before(self, line: &Line, index: usize) -> Length {
        if self.taken == Length::ZERO || self.total <= Length::ZERO {
            return Length::ZERO;
        }
        let width = auto_space_before(line, index);
        if width <= Length::ZERO {
            return Length::ZERO;
        }
        let share = i128::from(self.taken.units()) * i128::from(width.units())
            / i128::from(self.total.units());
        Length::from_units(i64::try_from(share).unwrap_or(0))
    }
}

/// Total natural width of inner East Asian automatic spaces on `line`.
fn total_auto_space(line: &Line) -> Length {
    (0..line.placed.len())
        .map(|index| auto_space_before(line, index))
        .sum()
}

/// Multi-phase expansion of `spread` (> 0) for justified East Asian spillover and distributed
/// (`w:jc="distribute"`) alignment:
///
/// 1. Stretched ASCII spaces take up to their Phase-1 cap (`STRETCH_BY_WIDTH` of their summed
///    width when `pre_mode15_space_cap` is `None`, or `Some(cap)` in earlier modes). For
///    `EastAsian` / `EastAsianWithSpaces`, spaces spill over only when the line also has East
///    Asian automatic spaces or full-width/balanced pieces.
/// 2. East Asian `w:autoSpaceDE` / `w:autoSpaceDN` gaps expand proportionally up to their own
///    natural width.
/// 3. In mode 15+ East Asian justified spillover (`GapSpreadMode::EastAsian`), non-space,
///    non-`autoSpace` qualifying gaps take up to their Phase-2.5 threshold (`em / 64` of the
///    preceding glyph's nominal em) before stretched spaces and `autoSpace` resume expanding.
/// 4. Remaining room spreads equally across all qualifying gaps of `mode` (plus stretched spaces
///    themselves in [`GapSpreadMode::EastAsian`]).
fn gap_spread(
    line: &Line,
    spread: Length,
    mode: GapSpreadMode,
    pre_mode15_space_cap: Option<Length>,
    faces: crate::text::Faces<'_>,
    legacy_kerning: impl FnMut(Piece) -> Length,
) -> (AutoSpaceSpread, GapExtra, Option<Length>) {
    let empty = GapExtra {
        mode,
        ..GapExtra::default()
    };
    if spread <= Length::ZERO {
        return (AutoSpaceSpread::default(), empty, None);
    }
    let auto_total = total_auto_space(line);
    let bounds = (line.first_stretched(), line.last_visible());
    let rooms = line.stretched_space_rooms(
        true,
        |piece, index| Line::is_stretched_space(piece, index, bounds),
        legacy_kerning,
    );
    let n_spaces = i64::try_from(rooms.spaces.len()).unwrap_or(0);
    let missing_ea = n_spaces > 0
        && !matches!(
            mode,
            GapSpreadMode::AllInner | GapSpreadMode::Characters { .. }
        )
        && auto_total <= Length::ZERO
        && !has_east_asian_spread_piece(line);
    let gaps: i64 = (0..line.placed.len())
        .map(|index| i64::from(spread_gap_in(line, index, mode)))
        .sum();
    if missing_ea || (gaps == 0 && auto_total <= Length::ZERO) {
        return (AutoSpaceSpread::default(), empty, None);
    }
    let space_cap = if n_spaces > 0 {
        pre_mode15_space_cap.unwrap_or_else(|| rooms.cap())
    } else {
        Length::ZERO
    };
    if n_spaces > 0 && spread <= space_cap {
        return (AutoSpaceSpread::default(), empty, None);
    }
    let after_spaces = spread - space_cap;
    let auto_taken = after_spaces.min(auto_total);
    let after_auto = after_spaces - auto_taken;
    let lead_total: Length =
        if mode == GapSpreadMode::EastAsian && (n_spaces > 0 || auto_total > Length::ZERO) {
            (0..line.placed.len())
                .map(|index| phase25_gap_lead(line, index, mode, faces))
                .sum()
        } else {
            Length::ZERO
        };
    let lead_taken = after_auto.min(lead_total);
    let remaining = after_auto - lead_taken;
    let space_shares = if mode == GapSpreadMode::EastAsian {
        n_spaces
    } else {
        0
    };
    let total_phase3 = gaps + space_shares;
    let width = if remaining > Length::ZERO && total_phase3 > 0 {
        remaining.div_toward_zero(total_phase3)
    } else {
        Length::ZERO
    };
    let space_spread = (n_spaces > 0).then_some(space_cap + width * space_shares);
    (
        AutoSpaceSpread {
            taken: auto_taken,
            total: auto_total,
        },
        GapExtra {
            width,
            lead_taken,
            lead_total,
            mode,
        },
        space_spread,
    )
}

/// Distributed-alignment (`w:jc="distribute"`) three-phase expansion of `spread` (> 0) over the
/// gaps of `mode`, [`GapSpreadMode::AllInner`] or [`GapSpreadMode::Characters`].
pub(in crate::layout) fn distribute_gap_spread(
    line: &Line,
    (spread, mode): (Length, GapSpreadMode),
    pre_mode15_space_cap: Option<Length>,
    legacy_kerning: impl FnMut(Piece) -> Length,
) -> (AutoSpaceSpread, GapExtra, Option<Length>) {
    gap_spread(
        line,
        spread,
        mode,
        pre_mode15_space_cap,
        crate::text::Faces::EMPTY,
        legacy_kerning,
    )
}

/// Whether `line` contains at least one Thai-block glyph.
pub(in crate::layout) fn has_thai_glyph(line: &Line) -> bool {
    line.placed.iter().any(|placed| {
        matches!(
            placed.piece,
            Piece::Glyph(g) if CharacterClass::Thai.contains(g.ch)
        )
    })
}

/// Thai distributed-alignment (`w:jc="thaiDistribute"`) expansion of `spread` (> 0) on a line
/// containing Thai text: spreads the full free room across the inner non-mark cluster gaps
/// (including both sides of spaces) without a space-only Phase-1 cap. When the line's last
/// visible glyph is a zero-advance combining mark attached to the final base glyph (such as
/// `ร`+`์` or `ต`+`ิ`), Word counts one extra gap slot for that trailing cluster, so the divisor
/// includes it while only the inner gaps before the final base receive expansion.
pub(in crate::layout) fn thai_distribute_gap_spread(
    line: &Line,
    spread: Length,
) -> (Length, Option<Length>) {
    if spread <= Length::ZERO {
        return (Length::ZERO, None);
    }
    let mut gaps = i64::try_from(
        (0..line.placed.len())
            .filter(|&index| spread_gap_in(line, index, GapSpreadMode::ThaiDistribute))
            .count(),
    )
    .unwrap_or(0);
    if gaps == 0 {
        return (Length::ZERO, None);
    }
    if line.last_visible().is_some_and(|last| {
        matches!(
            line.placed.get(last).map(|p| p.piece),
            Some(Piece::Glyph(g)) if !g.label && !g.part && g.advance == Length::ZERO
        )
    }) {
        gaps += 1;
    }
    (spread.div_toward_zero(gaps), Some(Length::ZERO))
}

/// East Asian justified-line multi-phase expansion of `spread` (> 0).
pub(in crate::layout) fn east_asian_gap_spread(
    line: &Line,
    spread: Length,
    pre_mode15_space_cap: Option<Length>,
    faces: crate::text::Faces<'_>,
    legacy_kerning: impl FnMut(Piece) -> Length,
) -> (AutoSpaceSpread, GapExtra, Option<Length>) {
    let mode = if pre_mode15_space_cap.is_some() {
        GapSpreadMode::EastAsianWithSpaces
    } else {
        GapSpreadMode::EastAsian
    };
    gap_spread(
        line,
        spread,
        mode,
        pre_mode15_space_cap,
        faces,
        legacy_kerning,
    )
}

/// The total blank-half shrink capacity (half an em per open inner mark half) of `line`.
fn inner_blank_half_capacity(line: &Line, sides: MarkSides) -> Length {
    let mut cap = Length::ZERO;
    for index in 0..line.placed.len() {
        if !inner_piece(line, index) {
            continue;
        }
        if index > 0
            && let Some((ch, half)) = open_glyph_half(line, index - 1)
            && sides.has_trailing_half(ch)
        {
            cap += half;
        }
        if let Some((ch, half)) = open_glyph_half(line, index)
            && crate::lines::opening_mark(ch)
        {
            cap += half;
        }
    }
    cap
}

/// The total inner overrun capacity that keeps a trailing closing mark's box within the line
/// margin before letting its blank right half hang past the margin: all inner open punctuation
/// blank halves plus half of the line's East Asian automatic spaces (`w:autoSpaceDE` /
/// `w:autoSpaceDN`).
pub(in crate::layout) fn inner_shrink_capacity(line: &Line, sides: MarkSides) -> Length {
    let halves_cap = inner_blank_half_capacity(line, sides);
    let auto_cap = if halves_cap > Length::ZERO || stretched_spaces(line).is_none() {
        total_auto_space(line).div_toward_zero(2)
    } else {
        Length::ZERO
    };
    halves_cap + auto_cap
}

/// What each inner blank half of punctuation on `line` gives up on an overfull (`free < 0`) line,
/// capping punctuation shrink at the marks' half-em blank halves when the line also has East Asian
/// automatic spaces (`w:autoSpaceDE` / `w:autoSpaceDN`) and spilling the remaining overrun into
/// those automatic spaces.
///
/// With `proportional` (compatibility mode 15+), each mark shrinks proportionally to its own blank
/// half ([`MarkShrink::Proportional`]). Before mode 15 (`!proportional`), all marks shrink down to
/// a common remaining blank-half floor `(cap + free).max(0) / halves` ([`MarkShrink::Floor`]),
/// clamping smaller marks at zero and returning any resulting excess room (`>= 0`) so the caller
/// can widen the line's trailing gaps in whole dots.
pub(in crate::layout) fn compressed_marks_and_auto_space(
    line: &Line,
    free: Length,
    sides: MarkSides,
    proportional: bool,
) -> Option<(MarkShrink, AutoSpaceSpread, Length)> {
    if free >= Length::ZERO {
        return None;
    }
    let halves: i64 = (0..line.placed.len())
        .map(|index| inner_blank_halves_before(line, index, sides))
        .sum();
    let auto_total = total_auto_space(line);
    if halves > 0 {
        let cap = inner_blank_half_capacity(line, sides);
        if auto_total > Length::ZERO && cap > Length::ZERO && -free > cap {
            let remaining = free + cap;
            let auto_taken = remaining.max(-auto_total);
            return Some((
                MarkShrink::Floor(Length::ZERO),
                AutoSpaceSpread {
                    taken: auto_taken,
                    total: auto_total,
                },
                Length::ZERO,
            ));
        }
        if proportional && cap > Length::ZERO {
            return Some((
                MarkShrink::Proportional {
                    taken: free,
                    total_cap: cap,
                },
                AutoSpaceSpread::default(),
                Length::ZERO,
            ));
        }
        if cap > Length::ZERO {
            let floor = Length::from_units((cap + free).units().max(0) / halves);
            let shrink = MarkShrink::Floor(floor);
            let actual: Length = (0..line.placed.len())
                .map(|index| inner_mark_shrink_before(line, index, shrink, sides))
                .sum();
            let excess = (free - actual).max(Length::ZERO);
            return Some((shrink, AutoSpaceSpread::default(), excess));
        }
        let shrink = Length::from_units((free.units() - halves + 1) / halves);
        return Some((
            MarkShrink::Uniform(shrink),
            AutoSpaceSpread::default(),
            Length::ZERO,
        ));
    }
    if auto_total > Length::ZERO {
        return Some((
            MarkShrink::None,
            AutoSpaceSpread {
                taken: free.max(-auto_total),
                total: auto_total,
            },
            Length::ZERO,
        ));
    }
    None
}

/// How a justified line with the justification of `WordPerfect` that runs past its width
/// narrows its pieces beyond what its stretched spaces give up: every piece from its first
/// stretched one to its last visible one by `each`, and those from `from` on by one dot of the
/// device more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct Narrowing {
    first: usize,
    last: usize,
    each: Length,
    from: usize,
    dot: Length,
}

impl Narrowing {
    /// How a line that runs `over` past its width narrows, on a device whose dot is `dot`:
    /// what its stretched spaces give up in all, which they share as they share a justified
    /// line's free space, and how its pieces narrow beyond that. Where all the pieces from the
    /// line's first stretched one to its last visible one have one advance, the spaces give up
    /// nothing; else each gives up the overrun's share of a space, but no more than
    /// `JUSTIFIED_SPACE_SHRINK` of its width. The rest of the overrun counts in whole dots, to
    /// the nearest: each piece takes the same whole number, and the last pieces one more each.
    /// `None` for a line that does not run past its width.
    pub(in crate::layout) fn of(line: &Line, over: Length, dot: Length) -> Option<(Length, Self)> {
        let first = line.first_stretched();
        let last = line.last_visible().filter(|&last| last >= first)?;
        let pieces = line.placed.get(first..=last)?;
        if over <= Length::ZERO || dot <= Length::ZERO {
            return None;
        }
        let count = i64::try_from(pieces.len()).ok()?;
        let advance = pieces.first()?.advance;
        let spaces: Vec<Length> = pieces
            .iter()
            .filter(|p| stretches(&p.piece))
            .map(|p| p.advance)
            .collect();
        let taken = match i64::try_from(spaces.len()).ok()? {
            0 => Length::ZERO,
            _ if pieces.iter().all(|p| p.advance == advance) => Length::ZERO,
            n => {
                let share = over.div_toward_zero(n);
                spaces
                    .iter()
                    .map(|&space| share.min(JUSTIFIED_SHRINK.of(space)))
                    .sum()
            }
        };
        let dots = (over - taken).div_round(dot.units()).units();
        let from = last + 1 - usize::try_from(dots.rem_euclid(count)).ok()?;
        let narrowing = Self {
            first,
            last,
            each: dot * dots.div_euclid(count),
            from,
            dot,
        };
        Some((taken, narrowing))
    }

    /// Rebuilds the narrowing over the same piece span for `dots` whole device dots.
    pub(in crate::layout) fn with_dots(self, dots: i64) -> Self {
        let count = i64::try_from(self.last - self.first + 1).unwrap_or(1);
        let rem = usize::try_from(dots.rem_euclid(count)).unwrap_or(0);
        Self {
            each: self.dot * dots.div_euclid(count),
            from: self.last + 1 - rem,
            ..self
        }
    }

    /// Cumulative narrowing applied to pieces before `index`, zero or below.
    pub(in crate::layout) fn before(self, index: usize) -> Length {
        if index <= self.first {
            return Length::ZERO;
        }
        let end = index.min(self.last + 1);
        let count = i64::try_from(end - self.first).unwrap_or(0);
        let extra = i64::try_from(end.saturating_sub(self.from)).unwrap_or(0);
        -(self.each * count + self.dot * extra)
    }

    /// How much the piece at `index` of `line` narrows beyond what it gives up as a stretched
    /// space, zero or below.
    pub(in crate::layout) fn at(self, index: usize) -> Length {
        if !(self.first..=self.last).contains(&index) {
            return Length::ZERO;
        }
        let extra = if index >= self.from {
            self.dot
        } else {
            Length::ZERO
        };
        -(self.each + extra)
    }
}

/// How much each gap of a justified line that touches a full-width character takes when the
/// line has `spread` room left and no space to stretch: an equal share of the room.
#[cfg(test)]
pub(in crate::layout) fn spread_over_gaps(line: &Line, spread: Length) -> Length {
    let has_space = line.placed.iter().any(|p| stretches(&p.piece));
    let gaps: i64 = (0..line.placed.len())
        .map(|index| i64::from(spread_gap(line, index, false)))
        .sum();
    if spread > Length::ZERO && gaps > 0 && !has_space {
        spread.div_toward_zero(gaps)
    } else {
        Length::ZERO
    }
}

/// How much each inner blank half of a justified line with compressed punctuation shrinks:
/// when the line runs `free` (below zero) past its width, the blank halves between its first
/// and its last visible glyph give up the overrun in equal shares, rounded toward the larger
/// shrink so that the line fits. The blank half of a closing mark at the end of the line keeps
/// its width. `None` when the line does not run past its width or has no inner blank half.
#[cfg(test)]
pub(in crate::layout) fn compressed_marks(
    line: &Line,
    free: Length,
    sides: MarkSides,
) -> Option<Length> {
    let halves: i64 = (0..line.placed.len())
        .map(|index| inner_blank_halves_before(line, index, sides))
        .sum();
    // The share of the overrun below zero rounds down, away from zero, in half-EMUs.
    (free < Length::ZERO && halves > 0)
        .then(|| Length::from_units((free.units() - halves + 1) / halves))
}

/// The shift `shift` of a line whose free space is `free`, where the line runs past its width
/// only because its glyphs fit narrower than they draw: it fits at `tested`, the width that the
/// fit test counts ([`Line::tested_width`]), in its width `width`. Then its spaces take the
/// overrun, whatever its alignment, so that it fills its width; a line whose spaces spread its
/// free space already, or that does not run over so, keeps `shift`.
fn fitted_overrun(shift: Shift, free: Length, (tested, width): (Length, Length)) -> Shift {
    if shift.spread == Length::ZERO && free < Length::ZERO && tested <= width {
        Shift {
            spread: free,
            ..shift
        }
    } else {
        shift
    }
}

/// A justified line spreads its free space over its spaces. The free space is negative when the
/// line holds a word that fits only because its spaces shrink, and then even the last line
/// shrinks.
pub(in crate::layout) fn shift(alignment: Alignment, free: Length, last: bool) -> Shift {
    let none = Length::ZERO;
    let (offset, spread) = match alignment {
        Alignment::Start => (none, none),
        Alignment::Center => (free.max(none).div_toward_zero(2), none),
        Alignment::End => (free.max(none), none),
        Alignment::Both | Alignment::ThaiDistribute if last && free >= none => (none, none),
        Alignment::Both | Alignment::ThaiDistribute => (none, free),
    };
    Shift { offset, spread }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{CountedShares, Shift, fitted_overrun};
    use crate::props::Alignment;

    #[test]
    fn shrinks_the_spaces_of_a_line_that_runs_over_only_by_the_fit_of_its_glyphs() {
        let units = Length::from_units;
        let (width, over) = (units(100), units(-5));
        // A line aligned to the start, the center or the end that draws 105 units wide in a
        // width of 100 and fits at 95 at the widths of the fit test: its spaces take the 5 units.
        for alignment in [Alignment::Start, Alignment::Center, Alignment::End] {
            let shift = super::shift(alignment, over, false);
            assert_eq!(
                fitted_overrun(shift, over, (units(95), width)).spread,
                over,
                "{alignment:?}"
            );
            // A line that runs over at the widths of the fit test keeps its shift.
            assert_eq!(fitted_overrun(shift, over, (units(105), width)), shift);
        }
        // A line with room, and a justified line whose spaces spread its free space already,
        // keep their shifts.
        let room = super::shift(Alignment::Start, units(5), false);
        assert_eq!(fitted_overrun(room, units(5), (units(90), width)), room);
        let justified = Shift {
            offset: Length::ZERO,
            spread: over,
        };
        assert_eq!(
            fitted_overrun(justified, over, (units(95), width)),
            justified
        );
    }
    use crate::mode::ShareRounding::{self, RemainderFirst, SumTowardZero};

    #[test]
    fn counts_the_shares_in_parts_of_a_point_as_the_mode_rounds_them() {
        // 100 half-EMUs of free space over 3 stretched spaces: 33 half-EMUs each on the line,
        // and 5.375 parts of 1/4,096 pt each in exact arithmetic, a part being 25,400/4,096
        // half-EMUs. Each excess is the space's parts less its 33 half-EMUs, over 4,096.
        let excesses = |free: i128, per_space: i64, rounding: ShareRounding| {
            let shares = CountedShares {
                free: (free, 1),
                spaces: 3,
                per_space: Length::from_units(per_space),
                rounding,
            };
            (1..=3).map(|k| shares.excess(k)).collect::<Vec<_>>()
        };
        let excess = |parts: i128, per_space: i128| (parts * 25_400 - per_space * 4_096, 4_096);
        // The sums toward zero: 5, 10 and 16 parts.
        assert_eq!(
            excesses(100, 33, SumTowardZero),
            [excess(5, 33), excess(5, 33), excess(6, 33)]
        );
        // Equal shares with the rest to the first spaces: 16 parts in all (16.125 to the
        // nearest), 5 each, and the one part left to the first space.
        assert_eq!(
            excesses(100, 33, RemainderFirst),
            [excess(6, 33), excess(5, 33), excess(5, 33)]
        );
        // A line that shrinks its spaces: -5, -10 and -16 parts toward zero, and -6, -5 and
        // -5 parts with the rest to the first space.
        assert_eq!(
            excesses(-100, -33, SumTowardZero),
            [excess(-5, -33), excess(-5, -33), excess(-6, -33)]
        );
        assert_eq!(
            excesses(-100, -33, RemainderFirst),
            [excess(-6, -33), excess(-5, -33), excess(-5, -33)]
        );
        // 105 half-EMUs are 16.93 parts: 17 to the nearest, so both modes start from 17 parts.
        // RemainderFirst gives [6, 6, 5]; SumTowardZero gives k * 17 / 3 -> sums 5, 11, 17, so
        // per-space shares [5, 6, 6].
        assert_eq!(
            excesses(105, 35, RemainderFirst),
            [excess(6, 35), excess(6, 35), excess(5, 35)]
        );
        assert_eq!(
            excesses(105, 35, SumTowardZero),
            [excess(5, 35), excess(6, 35), excess(6, 35)]
        );
        // The free space that the exact advances leave, 99.5 half-EMUs, gives 5.348 parts
        // each, and the sums toward zero 5, 10 and 16 parts as before.
        let shares = CountedShares {
            free: (199, 2),
            spaces: 3,
            per_space: Length::from_units(33),
            rounding: SumTowardZero,
        };
        assert_eq!(shares.excess(3), excess(6, 33));
    }

    #[test]
    fn shrinks_squeezed_last_line_of_right_to_left_justified_paragraph() {
        use crate::props::{Alignment, ParaProps};
        let props = ParaProps {
            alignment: Some(Alignment::Both),
            bidi: Some(true),
            ..ParaProps::default()
        };
        let free = Length::from_units(-100);
        // A normal short RTL justified last line aligns at the right edge without spread.
        let loose_alignment = super::line_alignment(&props, true);
        assert_eq!(loose_alignment, Alignment::End);
        assert_eq!(
            super::shift(loose_alignment, Length::from_units(100), true).spread,
            Length::ZERO
        );
        // A squeezed RTL justified last line (free < 0) keeps Alignment::Both and shrinks.
        let squeezed_alignment = super::line_alignment(&props, false);
        assert_eq!(squeezed_alignment, Alignment::Both);
        assert_eq!(super::shift(squeezed_alignment, free, true).spread, free);
    }

    #[test]
    fn rebuilds_narrowing_in_whole_dots_and_accumulates_before_each_piece() {
        let dot = Length::from_units(3_048);
        let base = super::Narrowing {
            first: 1,
            last: 5,
            each: Length::ZERO,
            from: 6,
            dot,
        };
        // 7 dots across 5 pieces (indices 1..=5): 1 dot each, plus 1 extra dot on indices 4 and 5.
        let n = base.with_dots(7);
        let ats: Vec<Length> = (0..=6).map(|i| n.at(i)).collect();
        assert_eq!(
            ats,
            [
                Length::ZERO,
                -dot,
                -dot,
                -dot,
                -(dot * 2),
                -(dot * 2),
                Length::ZERO,
            ]
        );
        // `before(index)` equals the cumulative sum of `at(0..index)` at every position.
        let mut sum = Length::ZERO;
        for (index, &at) in ats.iter().enumerate() {
            assert_eq!(n.before(index), sum);
            sum += at;
        }
        assert_eq!(n.before(7), sum);
        // Zero dots clears every piece's narrowing.
        let zero = n.with_dots(0);
        for index in 0..=7 {
            assert_eq!(zero.at(index), Length::ZERO);
            assert_eq!(zero.before(index), Length::ZERO);
        }
    }

    #[test]
    fn east_asian_slot_symbols_spread_justified_gaps_unlike_latin_or_halfwidth() {
        use crate::lines::{Line, Piece, Placed};
        use crate::text::{FaceIndex, FontSide, Glyph};

        let make_line = |ch: char, side: FontSide| {
            let mut mid = Glyph::plain(FaceIndex::nth(0), ch);
            mid.side = side;
            let placed = [
                Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '1')),
                Piece::Glyph(mid),
                Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '2')),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, piece)| Placed {
                x: Length::from_units(i64::try_from(i).unwrap_or(0) * 10),
                advance: Length::from_units(10),
                piece,
                leader: None,
                tab: None,
            })
            .collect();
            Line {
                placed,
                ..Line::default()
            }
        };
        let cases = [
            ('\u{2014}', FontSide::EastAsian, true),
            ('\u{00D7}', FontSide::EastAsian, true),
            ('\u{25CB}', FontSide::EastAsian, true),
            ('\u{2014}', FontSide::HighAnsi, false),
            ('\u{00D7}', FontSide::Other, false),
            ('\u{FF71}', FontSide::EastAsian, false),
            ('\u{F0A3}', FontSide::EastAsian, false),
        ];
        for (ch, side, expected) in cases {
            let line = make_line(ch, side);
            assert_eq!(
                (
                    super::spread_gap(&line, 1, false),
                    super::spread_gap(&line, 2, false),
                    super::has_east_asian_spread_piece(&line),
                ),
                (expected, expected, expected),
                "ch={ch:?} side={side:?}"
            );
        }
    }
}
