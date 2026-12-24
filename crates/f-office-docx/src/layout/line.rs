//! Lines: their height and baseline, where they go on the page, and the glyph runs, rules,
//! pictures and change bars that draw them.

use std::borrow::Cow;

use f_office_units::Length;
use f_office_units::scale::LINE;

use crate::lines::{Line, LineEnd, Piece};
use crate::params;
use crate::props::{Alignment, EastAsianScript, LineSpacing, ParaProps};
use crate::text::{FaceIndex, LineSizing};

use super::Layout;
use super::decisions;
use super::line_text::{LineText, line_text};
use super::notes::Foot;

mod aligned;
mod aligned_tabs;
pub(super) mod centered;
mod color_emoji;
pub(super) mod draw;
mod emphasis;
pub(super) mod height;
mod kashida;
mod margin;
mod rules;
mod shadow_path;
pub(super) mod shift;
mod vml;
mod waves;

use height::{FromBottom, LineBox, REST_PARTS, SpaceBefore, twips_rest};

use super::TwipsRest;
use shift::{
    AutoSpaceSpread, CenteredEnd, CountedShares, EndMarkShare, GapSpreadMode, MarkShrink,
    MarkSides, Shift, centered_end_mode15, compressed_marks_and_auto_space, distribute_gap_spread,
    east_asian_gap_spread, end_mark_blank, end_mark_share, has_centered_end_mark, has_thai_glyph,
    inner_shrink_capacity, thai_distribute_gap_spread, widen_end_mark_room,
};

/// Where a line goes across the column: its start and width from the column edge, whether it is
/// the first or the last line of its paragraph, and the paragraph's ID, which its record keeps.
#[derive(Clone, Copy)]
pub(super) struct LinePlace {
    pub(super) start: Length,
    /// The part of `start` that the first line's own indent (a first-line or a hanging indent,
    /// or a label's shift) adds to the left indent; zero on the other lines, on a line that
    /// starts at a wrap edge and on a right-to-left line.
    pub(super) own: Length,
    /// The wrap edge's distance past the column's left edge, when a drawing on the line's left
    /// moved its start there; the line's indent counts from it.
    pub(super) edge: Option<Length>,
    pub(super) width: Length,
    pub(super) index: usize,
    pub(super) last: bool,
    /// Whether the next line of the paragraph holds a horizontal rule (`o:hr="t"`), which stands
    /// on a line of its own and ends this line as a paragraph's last line for justification.
    pub(super) before_rule: bool,
    /// Whether this line is the first line of an anchor paragraph that started on an empty page
    /// and therefore must stay on that page with its anchored drawings even if wraps pushed it
    /// past the body foot.
    pub(super) stays_on_page: bool,
    /// Widest line width of a `centerGroup` display-math group, when this line belongs to one.
    pub(super) center_group_width: Option<Length>,
    pub(super) paragraph: crate::body::ParagraphId,
}

impl LinePlace {
    /// The first line's own indent on a line that starts at its indent, and zero on another.
    const fn own_at_indent(&self, at_indent: bool) -> Length {
        if at_indent { self.own } else { Length::ZERO }
    }
}

/// How `EdgeSteps` checks glyph edges across a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LineSteps {
    /// Normal right-edge check and segment restarts.
    #[default]
    Checked,
    /// Pure device steps with no edge check and no segment restarts (line numbers).
    Alone,
    /// Pure device steps inside words, moving only word starts (first glyph after a space)
    /// forward to the nearest dot of their exact place (kashida/Thai-distributed last lines).
    WordStartsForward,
    /// Pure device steps inside words, moving only word starts (first glyph after a space) to
    /// the nearest dot of their exact place (Mode 15+ non-last kashida/Thai-distributed lines).
    WordStartsNearest,
    /// Pure device steps inside words with whole-dot device-grid free space distributed across
    /// stretched spaces directly (pre-Mode-15 non-last kashida/Thai-distributed justified lines).
    WordStartsDeviceSpaces,
}

impl LineSteps {
    fn for_paragraph(props: &ParaProps, last: bool, mode_rules: crate::mode::ModeRules) -> Self {
        let script_justified = !props.internal.display_equation()
            && (props
                .kashidas
                .is_some_and(|k| k != crate::props::Kashidas::None)
                || props.alignment == Some(Alignment::ThaiDistribute));
        if !script_justified {
            Self::Checked
        } else if last {
            Self::WordStartsForward
        } else if mode_rules.lengthens_last_words() {
            Self::WordStartsDeviceSpaces
        } else {
            Self::WordStartsNearest
        }
    }
}

#[derive(Clone, Copy)]
struct Origin {
    x: Length,
    /// The dot of the edge that the line counts its start from: its column's left edge, or a
    /// wrap edge ([`Layout::line_edge`]).
    edge: Length,
    /// The line's exact start past its column's edge, which `x` holds as `Device::line_start`
    /// lands it, and from which the text after a left tab counts its stop.
    start: Length,
    /// The part of `start` that the first line's own indent adds to the left indent, which
    /// `Device::first_line_start` lands with it, on a line that starts at its indent; zero on
    /// the other lines.
    own: Length,
    baseline: Length,
    /// The exact baseline, before the page rounds it, on which inline pictures stand.
    unrounded_baseline: Length,
    /// How far right of `x` the line starts before its left edge lands on the device grid,
    /// which inline pictures and inline drawings keep.
    grid_shift: Length,
    /// On a justified line, what each space that it stretches or shrinks adds to its width.
    space_extra: Length,
    /// On a justified line, the part of the free space that those equal shares leave: how far
    /// the line's right edge lies past the exact right edge of its text.
    space_rest: Length,
    /// On a justified line of a target that counts other shares in the edge check of right-edge
    /// steps (`EdgeShares::ExactFree`), the shares that the check counts.
    counted_shares: Option<CountedShares>,
    /// On a justified line of East Asian text with compressed punctuation, how each inner blank
    /// half of a punctuation mark shrinks.
    mark_shrink: MarkShrink,
    /// Which sides of the compressed marks give up their share.
    mark_sides: MarkSides,
    /// What the mark that ends the line gives where the line's marks share its overrun with it.
    end_share: EndMarkShare,
    /// On a justified East Asian line, how much of its room or overrun its `w:autoSpaceDE` /
    /// `w:autoSpaceDN` gaps take in proportion to their widths.
    auto_space: AutoSpaceSpread,
    /// On a justified line with East Asian gap spread, what each qualifying gap takes in Phase 3.
    gap_extra: shift::GapExtra,
    /// On a justified line with the justification of `WordPerfect` that runs past its width,
    /// how its pieces narrow.
    narrowing: Option<shift::Narrowing>,
    /// How far below the baseline an inline VML shape or picture stands on its line.
    drop: Length,
    /// The exact bottom of the single line's room for an outlined VML rectangle with an
    /// anchor lock, before multiple spacing adds room below it.
    anchor_bottom: Option<Length>,
    /// The bottom of the single line's room on a line that holds a horizontal rule, in whole
    /// dots, which the rule stands on (`Layout::horizontal_rule`).
    rule_bottom: Option<Length>,
    /// The unified top and bottom of a line's run highlights and run shading, in whole dots
    /// around the unrounded baseline; `None` when a line has no box metrics (such as a line
    /// number).
    highlight_band: Option<(Length, Length)>,
    /// Where the paragraph's part on the line's page (`page_from`) and in its current column or
    /// below a drop cap on the same page (`part_from`) start in its text, in UTF-16 code units.
    text_from: (u32, u32),
    /// Whether the line ends its paragraph, so that the paragraph mark follows its last text
    /// in reading order.
    mark: bool,
    /// For a line of a paragraph that runs from right to left (`w:bidi`), how far right of their
    /// steps the device draws its glyphs: [`params::RIGHT_TO_LEFT_LINE_DOTS`] dots, and how far
    /// its column's right edge on the device grid lies from the edge that the left edge on the
    /// grid and the column's width give ([`Layout::right_edge_shift`]); `None` for a line of a
    /// left-to-right paragraph.
    right_to_left: Option<Length>,
    /// Whether the line starts at its indent, as a left-aligned or a justified line does, so
    /// that its first glyph hands its rounding on to the next segment.
    starts_at_indent: bool,
    /// Whether the line is centered, so that its right-to-left text before a space at the end
    /// of its paragraph ends where the device's steps put the space
    /// ([`crate::grid::Device::ends_right_to_left_before_trailing_space_on_dot`]).
    centered: bool,
    /// How far the exact start of a centered or right-aligned line at its indent lies right of
    /// the dot from which its glyphs take their places: the text after a tab or a list label's
    /// gap adds it to its exact place before it lands on a dot. Zero for every other line.
    segment_rest: Length,
    /// How the right-edge steps check glyph edges across this line.
    line_steps: LineSteps,
    /// Far (visual left) edge dot of a justified right-to-left line
    /// ([`crate::grid::Device::right_to_left_far_edge`]) under
    /// `RightToLeftJustifiedLine::EndsAtEdge`, used by the line's leftmost bidi stretch to absorb
    /// excess dots beyond the one-dot tolerance from its actual unadjusted left edge.
    rtl_far_edge: Option<Length>,
    /// Anchor `(column_right, x_shift)` for snapping `After::Tab` right-to-left stretch right
    /// edges from the column's exact right edge ([`crate::grid::Device::right_to_left_tab_stop`]),
    /// invariant to `aligned_start` shifts on right-edge-anchored right-to-left lines.
    rtl_tab_anchor: Option<(Length, Length)>,
}

/// The top of a line of `height` at `y` in the horizontal column span `(column_left, column_right)`
/// below the bands `bands` when one of them horizontally overlaps the column and vertically holds
/// the line, and `None` when none does. The line goes below each overlapping band that it runs
/// into, and a move can take it into a band that it had passed, so the bands are taken from the
/// top down: after a band that the line ends above, no later band holds it. The bands themselves
/// keep the order in which they were found, as a pass takes them back by their count, so a sorted
/// copy gives the order.
pub(super) fn top_below_bands(
    bands: &[super::Band],
    (column_left, column_right): (Length, Length),
    y: Length,
    height: Length,
) -> Option<Length> {
    let overlaps = |band: &super::Band| band.left < column_right && band.right > column_left;
    let holds =
        |y: Length, band: &super::Band| overlaps(band) && y < band.bottom && y + height > band.top;
    if !bands.iter().any(|band| holds(y, band)) {
        return None;
    }
    let mut from_top: Vec<super::Band> = bands.iter().copied().filter(overlaps).collect();
    from_top.sort_unstable();
    Some(
        from_top
            .iter()
            .fold(y, |y, band| if holds(y, band) { band.bottom } else { y }),
    )
}

/// The glyphs of `line` from its last tab to its last visible piece.
fn free_glyphs(line: &Line) -> impl Iterator<Item = &crate::text::Glyph> {
    let after_tab = line
        .placed
        .iter()
        .rposition(|p| {
            matches!(
                p.piece,
                Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
            )
        })
        .map_or(0, |i| i + 1);
    line.placed
        .iter()
        .take(line.written())
        .skip(after_tab)
        .filter_map(|p| match &p.piece {
            Piece::Glyph(glyph) => Some(glyph),
            _ => None,
        })
}

impl Layout<'_> {
    /// The free space of `line` spread by `shift` ([`super::PlacedLine::free_space`]), and what
    /// rounding to whole half-EMUs took from the advances of its glyphs from its last tab to
    /// its last visible piece, in thousandths of a half-EMU to the nearest one
    /// ([`super::PlacedLine::free_rounding_thousandths`]); both 0 when each stretched space's
    /// share `spread` is 0.
    fn free_space_and_rounding(&self, line: &Line, shift: &Shift, spread: Length) -> (Length, i64) {
        if spread == Length::ZERO {
            return (Length::ZERO, 0);
        }
        let thousandths = self
            .free_roundings(line)
            .map(|(lost, per)| {
                f_office_units::div_round(
                    lost.saturating_mul(f_office_units::scale::THOUSANDTHS),
                    per.max(1),
                )
            })
            .sum();
        (shift.spread, thousandths)
    }

    /// What rounding to whole half-EMUs took from the advance of each glyph of `line` from its
    /// last tab to its last visible piece, each as a numerator over a positive denominator in
    /// half-EMUs (`Shaper::advance_rounding`).
    fn free_roundings<'a>(&'a self, line: &'a Line) -> impl Iterator<Item = (i64, i64)> + 'a {
        free_glyphs(line).filter_map(|glyph| self.shaper.advance_rounding(glyph))
    }

    /// What rounding to whole half-EMUs took from the advances of the glyphs of `line` from its
    /// last tab to its last visible piece, with what the edge check counts in their character
    /// spacing beside the spacing (`grid::counted_spacing_excess`), as a numerator over a
    /// positive denominator in half-EMUs: the line's free space less this is the free space
    /// that their exact advances leave as the edge check counts them.
    fn free_rounding(&self, line: &Line) -> (i128, i128) {
        let spacing = free_glyphs(line)
            .filter(|glyph| glyph.spacing != Length::ZERO)
            .map(|glyph| crate::grid::counted_spacing_excess(&self.device, glyph.spacing));
        let bold = free_glyphs(line).filter_map(|glyph| {
            let (size, per) = self.shaper.bold_counted_extra(glyph)?;
            Some((size - glyph.counted.units() * per, per))
        });
        self.free_roundings(line).chain(spacing).chain(bold).fold(
            (0, 1),
            |(lost, per), (glyph_lost, glyph_per)| {
                let glyph_per = i128::from(glyph_per.max(1));
                f_office_units::lowest_terms(
                    lost * glyph_per + i128::from(glyph_lost) * per,
                    per * glyph_per,
                )
            },
        )
    }

    /// The shares of `line`'s free space that the edge check of right-edge steps counts on a
    /// target whose edge check counts Word's shares, where the line's `shift` spreads its free
    /// space with `shares` (and `mark_shrink`): nothing on another target.
    fn counted_shares(
        &self,
        line: &Line,
        place: LinePlace,
        shift: &Shift,
        shares: (shift::SpaceShares, MarkShrink),
    ) -> Option<CountedShares> {
        decisions::counted_edge_shares(&self.context.quirks, || {
            let mut lost = self.free_rounding(line);
            if line.fit_width() + shift.spread == place.width {
                let (w_lost, w_per) =
                    width_parts_rounding(self.column.width, place.start, place.width);
                lost =
                    f_office_units::lowest_terms(lost.0 * w_per + w_lost * lost.1, lost.1 * w_per);
            }
            shift.counted_shares(
                line,
                shares,
                lost,
                self.settings.mode_rules.share_rounding(),
            )
        })
    }

    /// The lowest bottom of any `wrapTopAndBottom` band overlapping a line of box `size` at
    /// `self.y`, or `None` when no band overlaps it. The first line of a paragraph tests from
    /// `self.y - self.own_space_before` (so a band inside the paragraph's own space before moves
    /// it down in every compatibility mode). From compatibility mode 15, the downward extent is
    /// [`Self::wrap_band`] (omitting multiple-spacing extra room under
    /// `LineWrapBand::SingleLine`); earlier modes test the line's full height plus the kept
    /// `spaceAfter` (`after`) on a paragraph's last line.
    pub(super) fn band_below(&self, size: &height::LineBox, after: Length) -> Option<Length> {
        self.band_below_with_room(size, after, Length::ZERO)
    }

    /// Like [`Self::band_below`], including `room` (such as a top or between paragraph border)
    /// directly above the first line box.
    pub(super) fn band_below_with_room(
        &self,
        size: &height::LineBox,
        after: Length,
        room: Length,
    ) -> Option<Length> {
        let base = if self.uses_modern_floating_layout() {
            self.wrap_band(size)
        } else {
            size.height + after
        };
        let before = self.own_space_before;
        let column = (self.column.left, self.column.left + self.column.width);
        top_below_bands(&self.bands, column, self.y - before, before + room + base)
    }

    /// Moves a line that would run into a band that a drawing keeps free below the bands
    /// ([`Self::band_below`]). The first line of a paragraph keeps the paragraph's own space
    /// before above it there; an empty line of a header before mode 15 or the empty last line of
    /// a paragraph ending a section before a continuous section stays.
    fn below_bands(
        &mut self,
        line: &Line,
        place: &LinePlace,
        size: &height::LineBox,
        after: Length,
    ) {
        let stays = (self.empty_lines() == super::EmptyLines::Stay
            || self.is_continuous_end_empty_line(place.paragraph, place.last))
            && line.placed.is_empty();
        if stays {
            return;
        }
        if let Some(below) = self.band_below(size, after) {
            self.move_to(below);
            self.y += std::mem::take(&mut self.own_space_before);
        }
    }

    /// Where the paragraph's part on the page and in the column of `line` start in its text
    /// (`(page_from, part_from)`): at the first glyph of the paragraph's first line on the page,
    /// and within that page at the first glyph of the paragraph's first line in a later column.
    fn text_from(&mut self, line: &Line) -> (u32, u32) {
        let page = self.output.pages.len();
        let area = (page, self.column_index);
        if self.text_part.0.0 != page {
            let from = first_text_place(line);
            self.text_part = (area, (from, from));
        } else if self.text_part.0.1 != self.column_index {
            self.text_part = (area, (self.text_part.1.0, first_text_place(line)));
        }
        self.text_part.1
    }

    /// The text-piece length for a paragraph with `props`, or `None` when pre-mode-15 paragraph
    /// shading (`w:shd`) or a non-zero paragraph border descriptor (`w:pBdr`) omit piece splits.
    pub(super) fn piece_length(&self, props: &ParaProps) -> Option<usize> {
        let shaded_or_bordered = props.shading.is_some() || props.has_border_descriptor();
        self.settings
            .mode_rules
            .text_piece_length(shaded_or_bordered)
    }

    /// The East Asian script governing punctuation compression and mark sides: the document's
    /// East Asian theme language, or the document default run's East Asian language when the
    /// theme language is absent.
    pub(super) fn east_asian_punctuation_script(&self) -> Option<EastAsianScript> {
        self.settings
            .east_asian_script
            .or(self.styles.default_run().east_asian_script())
    }

    /// Whether East Asian punctuation and automatic-space compression (`compressPunctuation`) is
    /// active for this document: `w:characterSpacingControl` is compressed with `w:useFELayout`,
    /// `w:docDefaults` names an East Asian font, and the document's East Asian script is not
    /// Korean (`ko-KR`).
    pub(super) fn compresses_punctuation(&self) -> bool {
        self.settings.punctuation == crate::styles::Punctuation::Compressed
            && self
                .shaper
                .names_east_asian_default(self.styles.default_run())
            && self.east_asian_punctuation_script() != Some(EastAsianScript::Korean)
    }

    /// Whether shrinkable spaces shrink down to a quarter of their scaled face size on every
    /// alignment under pre-mode-15 `compressPunctuation` (or `compressPunctuationAndJapaneseKana`):
    /// active whenever `w:characterSpacingControl` is compressed, `w:docDefaults` names an East
    /// Asian font, and `MarkShrinkBefore15::EveryLine` applies (before mode 15), regardless of
    /// `w:useFELayout` or East Asian script (including Korean).
    pub(super) fn compresses_spaces_every_line(&self) -> bool {
        self.settings.character_spacing == crate::styles::Punctuation::Compressed
            && self
                .shaper
                .names_east_asian_default(self.styles.default_run())
            && decisions::shrinks_marks_of_every_line(
                &self.context.quirks,
                self.settings.mode_rules,
            )
    }

    /// Which sides of the document's compressed marks give up their share: in Traditional
    /// Chinese, `，、。；：` split equally on both sides; in Japanese, `：；・` split equally on
    /// both sides (and `・` counts as a compressible blank half); other scripts use each mark's
    /// blank half.
    fn mark_sides(&self) -> MarkSides {
        match self.east_asian_punctuation_script() {
            Some(EastAsianScript::Traditional) => MarkSides::Centered,
            Some(EastAsianScript::Japanese) => MarkSides::Japanese,
            _ => MarkSides::BlankHalf,
        }
    }
}

/// The East Asian punctuation compression and gap-spread shares computed for a line.
#[derive(Clone, Copy, Default)]
struct EastAsianSteps {
    mark_shrink: MarkShrink,
    auto_space: AutoSpaceSpread,
    gap_extra: shift::GapExtra,
    end_share: EndMarkShare,
    space_spread: Option<Length>,
}

impl EastAsianSteps {
    /// Replaces `shift.spread` with the space-capped spread when East Asian justification spilled
    /// part of the line's free space into automatic spaces or full-width gaps.
    const fn apply_space_spread(self, shift: Shift) -> Shift {
        match self.space_spread {
            Some(spread) => Shift {
                offset: shift.offset,
                spread,
            },
            None => shift,
        }
    }

    /// The mark-shrink suppression value for [`Shift::space_shares`]: none when `space_spread`
    /// already holds the spaces' own share, else `self.mark_shrink`.
    const fn space_share_suppress(self) -> MarkShrink {
        if self.space_spread.is_some() {
            MarkShrink::None
        } else {
            self.mark_shrink
        }
    }
}

impl Layout<'_> {
    /// Whether the document's compatibility mode applies Word 2013+ width-based stretched-space
    /// sharing (`WIDTH_SHARE_MODE`, capping stretched spaces at `STRETCH_BY_WIDTH` of their width
    /// before equal or East Asian gap sharing).
    pub(super) fn uses_width_share_mode(&self) -> bool {
        self.settings.mode_rules.shares_stretched_spaces_by_quirk()
    }

    /// Whether the last visible glyph of `line` is a punctuation mark that hangs past the right
    /// margin in `props` (`OverflowPunct::Hang` and matched by its script's hanging set).
    fn end_mark_hangs(&self, line: &Line, props: &ParaProps) -> bool {
        if self.overflow_punct(props) != crate::lines::OverflowPunct::Hang {
            return false;
        }
        let Some(Piece::Glyph(mark)) = line
            .last_visible()
            .and_then(|i| line.placed.get(i))
            .map(|p| p.piece)
        else {
            return false;
        };
        match mark.east_asian_language {
            Some(crate::props::EastAsianLanguage::NonEastAsian) => false,
            Some(crate::props::EastAsianLanguage::Script(script)) => {
                crate::kinsoku::Kinsoku::of(script).hangs(mark.ch)
            }
            None => self
                .east_asian_punctuation_script()
                .is_some_and(|script| crate::kinsoku::Kinsoku::of(script).hangs(mark.ch)),
        }
    }

    /// What each inner blank half gives up and what each gap takes on a justified line: with
    /// compressed punctuation the halves shrink when the line runs past its width, and where
    /// the document spreads gaps the gaps share the room left on a line without spaces (or past
    /// the stretched spaces' cap). Both are 0 on other lines, except that the halves of a line of
    /// another alignment shrink by its negative `free` space where
    /// [`decisions::shrinks_marks_of_every_line`] says so. On an overfull line ending in a mark
    /// with a blank right part (`past = end_mark_blank`), that blank part hangs past the margin:
    /// when the overrun is at most `past`, inner marks do not shrink, and where the mark may hang
    /// the remaining room (`free + past`) stretches the line; past `past`, inner marks take the
    /// remaining overrun (or share it with a centered end mark).
    fn punctuation_steps(
        &self,
        line: &Line,
        props: &ParaProps,
        shift: &Shift,
        free: Length,
        last: bool,
    ) -> EastAsianSteps {
        let compressed = self.compresses_punctuation();
        let shrink_mode =
            decisions::punctuation_shrink(&self.context.quirks, self.settings.mode_rules);
        let every_line = compressed && shrink_mode == decisions::PunctuationShrink::EveryLine;
        let spaces_every_line = self.compresses_spaces_every_line();
        let past = if compressed
            && !line.hung
            && shrink_mode != decisions::PunctuationShrink::JustifiedOnly
        {
            end_mark_blank(line, self.mark_sides())
        } else {
            Length::ZERO
        };
        let end = if self.overflow_punct(props) == crate::lines::OverflowPunct::Hang {
            CenteredEnd::StaysIn
        } else {
            CenteredEnd::Shares
        };
        let justified =
            !props.internal.display_equation() && props.alignment.is_some_and(Alignment::justified);
        let space_cap = self.overfull_space_cap(line, every_line || spaces_every_line, justified);
        if !line.hung && !justified {
            if every_line {
                return self.overfull_end_mark_steps(
                    line,
                    props,
                    free,
                    past,
                    (end, true, false),
                    space_cap,
                );
            }
            return Self::overfull_space_only_steps(spaces_every_line, free, space_cap);
        }
        if compressed && shift.spread < Length::ZERO {
            let spread_as_justified = !(every_line && last);
            return self.overfull_end_mark_steps(
                line,
                props,
                shift.spread,
                past,
                (end, every_line, spread_as_justified),
                space_cap,
            );
        }
        if spaces_every_line && shift.spread < Length::ZERO {
            return Self::overfull_space_only_steps(true, shift.spread, space_cap);
        }
        if props.is_distributed() && shift.spread > Length::ZERO {
            let pre_mode15_cap =
                (!self.uses_width_share_mode()).then(|| self.pre_mode15_space_spread_cap(line));
            let (auto_space, gap_extra, space_spread) = distribute_gap_spread(
                line,
                (shift.spread, self.distributed_gaps(props)),
                pre_mode15_cap,
                |piece| self.legacy_space_kerning(piece),
            );
            return EastAsianSteps {
                auto_space,
                gap_extra,
                space_spread,
                ..EastAsianSteps::default()
            };
        }
        if let Some(steps) = Self::thai_distribute_steps(line, props, shift.spread) {
            return steps;
        }
        if self
            .shaper
            .names_east_asian_default(self.styles.default_run())
            || line.hung
        {
            let pre_mode15_cap =
                (!self.uses_width_share_mode()).then(|| self.pre_mode15_space_spread_cap(line));
            let (auto_space, gap_extra, space_spread) = east_asian_gap_spread(
                line,
                shift.spread,
                pre_mode15_cap,
                self.shaper.faces(),
                |piece| self.legacy_space_kerning(piece),
            );
            return EastAsianSteps {
                auto_space,
                gap_extra,
                space_spread,
                ..EastAsianSteps::default()
            };
        }
        EastAsianSteps::default()
    }

    /// Space-only shrink steps when pre-mode-15 `compressPunctuation` space shrinking applies
    /// without punctuation compression (e.g. Korean or without `w:useFELayout`).
    fn overfull_space_only_steps(
        active: bool,
        deficit: Length,
        space_cap: Length,
    ) -> EastAsianSteps {
        if active && deficit < Length::ZERO && -deficit <= space_cap {
            EastAsianSteps {
                space_spread: Some(deficit),
                ..EastAsianSteps::default()
            }
        } else {
            EastAsianSteps::default()
        }
    }

    /// Computes cluster-gap distribution steps for `w:jc="thaiDistribute"` when `line` contains
    /// Thai text and has positive free room (`spread > 0`).
    fn thai_distribute_steps(
        line: &Line,
        props: &ParaProps,
        spread: Length,
    ) -> Option<EastAsianSteps> {
        if props.alignment != Some(Alignment::ThaiDistribute)
            || spread <= Length::ZERO
            || !has_thai_glyph(line)
        {
            return None;
        }
        let (width, space_spread) = thai_distribute_gap_spread(line, spread);
        Some(EastAsianSteps {
            gap_extra: shift::GapExtra {
                width,
                mode: GapSpreadMode::ThaiDistribute,
                ..shift::GapExtra::default()
            },
            space_spread,
            ..EastAsianSteps::default()
        })
    }

    /// The pre-mode-15 Phase-1 expansion cap of stretched spaces on `line`: each stretched space
    /// expands up to its target width (`half_em` when `w:balanceSingleByteDoubleByteWidth` is set
    /// and the face uses `BalanceWidth::HalfEm`, or when the face itself is East Asian; otherwise
    /// `OS/2 xAvgCharWidth`).
    fn pre_mode15_space_spread_cap(&self, line: &Line) -> Length {
        let bounds = (line.first_stretched(), line.last_visible());
        let balanced = self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice;
        line.placed
            .iter()
            .enumerate()
            .filter(|&(index, p)| Line::is_stretched_space(&p.piece, index, bounds))
            .filter_map(|(_, p)| match p.piece {
                Piece::Glyph(g) => {
                    let face = self.shaper.faces().get(g.face)?;
                    let use_half_em = if balanced {
                        face.balance_width == crate::text::BalanceWidth::HalfEm
                    } else {
                        face.metrics.east_asian
                    };
                    let target = if use_half_em {
                        face.size.div_toward_zero(2)
                    } else {
                        self.shaper
                            .scaled_average_width(g.face)
                            .unwrap_or_else(|| face.size.div_toward_zero(2))
                    };
                    Some((target - p.advance).max(Length::ZERO))
                }
                _ => None,
            })
            .sum()
    }

    /// How much stretched spaces on `line` may shrink before punctuation marks compress on an
    /// overfull `compressPunctuation` line: before mode 15 (`every_line`), each space shrinks down
    /// to a quarter of its face size on every alignment; from mode 15, each space shrinks by
    /// `JUSTIFIED_SPACE_SHRINK` on justified lines only.
    fn overfull_space_cap(&self, line: &Line, every_line: bool, justified: bool) -> Length {
        let bounds = (line.first_stretched(), line.last_visible());
        let is_shrinkable =
            |piece: &Piece, index: usize| Line::is_adjusted_space(piece, index, bounds, true);
        if every_line {
            return line
                .placed
                .iter()
                .enumerate()
                .filter(|&(index, p)| is_shrinkable(&p.piece, index))
                .filter_map(|(_, p)| match p.piece {
                    Piece::Glyph(g) => Some(
                        self.shaper
                            .faces()
                            .get(g.face)?
                            .pre_mode15_space_shrink(p.advance),
                    ),
                    _ => None,
                })
                .sum();
        }
        if !justified {
            return Length::ZERO;
        }
        line.placed
            .iter()
            .enumerate()
            .filter(|&(index, p)| is_shrinkable(&p.piece, index))
            .map(|(_, p)| super::measure::JUSTIFIED_SHRINK.of(p.advance))
            .sum()
    }

    /// East Asian steps for an overfull (`free < 0`) `compressPunctuation` line: when `past`
    /// exceeds the overrun, spreads the positive room; otherwise shrinks stretched spaces up to
    /// `space_cap` first and passes the remaining overrun to centered end-mark sharing or inner
    /// mark and automatic-space compression.
    fn overfull_end_mark_steps(
        &self,
        line: &Line,
        props: &ParaProps,
        free: Length,
        past: Length,
        (end, every_line, spread_as_justified): (CenteredEnd, bool, bool),
        space_cap: Length,
    ) -> EastAsianSteps {
        if free >= Length::ZERO {
            return EastAsianSteps::default();
        }
        let end_hangs = self.end_mark_hangs(line, props);
        let room = free + past;
        if past > Length::ZERO && room >= Length::ZERO {
            return self.overfull_end_mark_room(line, room, end_hangs, spread_as_justified);
        }
        let sides = self.mark_sides();
        if has_centered_end_mark(line, sides) && (past > Length::ZERO || (line.hung && !every_line))
        {
            return self.overfull_centered_end_steps(
                line,
                free,
                past,
                (sides, end, every_line),
                space_cap,
            );
        }
        let effective = if past > Length::ZERO
            && !(end_hangs && -free <= space_cap + inner_shrink_capacity(line, sides))
        {
            free + past
        } else {
            free
        };
        let space_taken = (-effective).min(space_cap);
        let remaining = effective + space_taken;
        let (mark_shrink, auto_space, excess) =
            compressed_marks_and_auto_space(line, remaining, sides, !every_line)
                .unwrap_or_default();
        if past == Length::ZERO
            && mark_shrink.is_zero()
            && auto_space == AutoSpaceSpread::default()
            && remaining < Length::ZERO
        {
            return EastAsianSteps::default();
        }
        let end_share = if excess > Length::ZERO {
            widen_end_mark_room(line, excess, self.device.dots(1)).unwrap_or_default()
        } else {
            EndMarkShare::default()
        };
        EastAsianSteps {
            mark_shrink,
            auto_space,
            end_share,
            space_spread: Some(-space_taken),
            ..EastAsianSteps::default()
        }
    }

    /// Positive-room steps when an overfull line's trailing blank right part `past` exceeds the
    /// overrun by `room >= 0`.
    fn overfull_end_mark_room(
        &self,
        line: &Line,
        room: Length,
        end_hangs: bool,
        spread_as_justified: bool,
    ) -> EastAsianSteps {
        if room > Length::ZERO && end_hangs {
            if spread_as_justified {
                let pre_mode15_cap =
                    (!self.uses_width_share_mode()).then(|| self.pre_mode15_space_spread_cap(line));
                let (auto_space, gap_extra, space_spread) = east_asian_gap_spread(
                    line,
                    room,
                    pre_mode15_cap,
                    self.shaper.faces(),
                    |piece| self.legacy_space_kerning(piece),
                );
                return EastAsianSteps {
                    auto_space,
                    gap_extra,
                    space_spread: Some(space_spread.unwrap_or(room)),
                    ..EastAsianSteps::default()
                };
            }
            let end_share =
                widen_end_mark_room(line, room, self.device.dots(1)).unwrap_or_default();
            return EastAsianSteps {
                end_share,
                space_spread: Some(Length::ZERO),
                ..EastAsianSteps::default()
            };
        }
        EastAsianSteps {
            space_spread: Some(Length::ZERO),
            ..EastAsianSteps::default()
        }
    }

    /// Overfull steps for a line ending in a centered East Asian mark: shrinks stretched spaces up
    /// to `space_cap` first, then shares the remaining overrun via [`end_mark_share`] (before mode
    /// 15) or [`centered_end_mode15`] (from mode 15, including when the end mark hung).
    fn overfull_centered_end_steps(
        &self,
        line: &Line,
        free: Length,
        past: Length,
        (sides, end, every_line): (MarkSides, CenteredEnd, bool),
        space_cap: Length,
    ) -> EastAsianSteps {
        let hung_mode15 = line.hung && !every_line;
        let space_limit = if hung_mode15 || end == CenteredEnd::StaysIn {
            -free
        } else {
            (-free - past).max(Length::ZERO)
        };
        let space_taken = space_limit.min(space_cap);
        let remaining_over = -free - space_taken;
        let centered = if every_line {
            end_mark_share(line, remaining_over, sides, (end, self.device.dots(1)))
        } else {
            centered_end_mode15(
                line,
                remaining_over,
                sides,
                end,
                hung_mode15,
                self.device.dots(1),
            )
        };
        let (mark_shrink, auto_space, end_share) = centered.unwrap_or_default();
        EastAsianSteps {
            mark_shrink,
            auto_space,
            end_share,
            space_spread: Some(-space_taken),
            ..EastAsianSteps::default()
        }
    }

    /// The shift of `line` and how its stretched spaces share its free space, where the inner
    /// blank halves of its punctuation give up `mark_shrink` ([`Shift::space_shares`]), with
    /// how its pieces narrow beyond that: a justified line with the justification of
    /// `WordPerfect` that runs past its width narrows ([`shift::Narrowing::of`]), and its
    /// spaces share only what they give up. `shift` as it is, and no narrowing, for every other
    /// line.
    fn narrowed_shift(
        &self,
        line: &Line,
        props: &ParaProps,
        shift: Shift,
        ea: EastAsianSteps,
    ) -> (Shift, shift::SpaceShares, Option<shift::Narrowing>) {
        let shift = ea.apply_space_spread(shift);
        let word_perfect = !props.internal.display_equation()
            && props.alignment == Some(crate::props::Alignment::Both)
            && decisions::justification(&self.context.quirks, self.settings)
                == crate::styles::Justification::WordPerfect;
        let (shift, narrowing) = match word_perfect
            .then(|| shift::Narrowing::of(line, -shift.spread, self.device.dots(1)))
            .flatten()
        {
            Some((taken, narrowing)) => (
                Shift {
                    offset: shift.offset,
                    spread: -taken,
                },
                Some(narrowing),
            ),
            None => (shift, None),
        };
        let shares = shift.space_shares(line, ea.space_share_suppress());
        (shift, shares, narrowing)
    }

    /// A right-to-left line takes its place on the device grid from the column's right edge:
    /// how far that edge on the grid lies from the edge that `left`, the left edge on the grid,
    /// and the column's width give.
    fn right_edge_shift(&self, left: Length) -> Length {
        let width = self.column.width;
        self.device.snap(self.column.left + width) - self.device.snap(left + width)
    }

    /// How far right of their steps the device draws the glyphs of a right-to-left line whose
    /// column's left edge on the grid is `left` ([`Origin::right_to_left`]).
    fn right_to_left_shift(&self, left: Length) -> Length {
        self.device.dots(params::RIGHT_TO_LEFT_LINE_DOTS) + self.right_edge_shift(left)
    }

    /// The edge on the device grid that a line counts its start from, and its start past that
    /// edge: the dot of the column's left edge ([`Self::column_dot`]) and the line's whole start.
    /// On a target with `WrapEdgeDot::WrapEdge`, a left-to-right line of a column of the page
    /// that a drawing on its left moved to the wrap edge counts from the dot of the wrap edge
    /// as one length from the page's left edge, and its indent past it.
    fn line_edge(&self, place: &LinePlace, props: &ParaProps) -> (Length, Length) {
        if !props.flags().bidi
            && self.column.within == super::Within::Page
            && self.column.cell.is_none()
            && let Some(edge) = decisions::wrap_edge(&self.context.quirks, place.edge)
        {
            let dot = self
                .device
                .snap(self.device.line_start(self.column.left + edge));
            return (dot, place.start - edge);
        }
        (self.column_dot(), place.start)
    }

    /// Whether a line of a paragraph outside a table goes to the next column or page, as
    /// [`Self::line`] decides before it places the line, so that the paragraph can break the
    /// line for the wraps of that page.
    pub(super) fn leaves_page(
        &mut self,
        line: &Line,
        props: &ParaProps,
        (mark, index, last): (Option<FaceIndex>, usize, bool),
    ) -> bool {
        if self.column.cell.is_some()
            || props.flags().stays_at_foot()
            || self.page_has_no_line()
            || self.first_balanced_line()
        {
            return false;
        }
        let size = self.line_box_of(line, (mark, last), props);
        let (numbers, room) = self.new_notes(line);
        let after = self.kept_after(props, last);
        self.foot((&numbers, room), (&size, after), index) == Foot::Leaves
    }

    /// Whether a line at `y` of the box `size` with the space `after` below it ends below the
    /// room that the page has above its footnotes, those of the line with the height `room`
    /// among them. A line that brings footnotes needs its whole height above them in every
    /// mode; where whole footnotes take only the room of a line's text, that holds for the
    /// lines above the footnotes of earlier lines alone.
    pub(super) fn lacks_room_at(
        &self,
        y: Length,
        size: &height::LineBox,
        after: Length,
        room: Length,
        slack: Length,
    ) -> bool {
        let notice = self.endnote_notice.room;
        let notes = self.notes_height() + room - slack + notice;
        let fitted = self.fitted_notes(self.notes_height() + room) + notice;
        let needed = if room > Length::ZERO && fitted == Length::ZERO {
            size.height
        } else {
            needed_room(size, after, fitted)
        };
        y + needed > self.page_bottom() - notes
    }

    /// Finds the page of a line with the box `size` and the space `after`, which may start a
    /// new column or page (`moves`), and records the line's new footnotes on it. A footnote
    /// without room whole may stay in part. Gives the space before the line, `before` or what
    /// a new column or page leaves of it.
    fn find_page(
        &mut self,
        line: &Line,
        (size, after): (&height::LineBox, Length),
        (index, moves): (usize, bool),
        before: Length,
    ) -> Length {
        let (mut notes, mut room) = self.new_notes(line);
        let mut before = before;
        let mut slack = Length::ZERO;
        match self.foot((&notes, room), (size, after), index) {
            Foot::Leaves if moves => {
                before = self.leave_column(before);
                (notes, room) = self.new_notes(line);
            }
            Foot::Splits(with_part, part) if moves => {
                room = with_part;
                slack = part.slack;
                self.keep_part(part);
            }
            Foot::Stays => {
                slack = self.note_trailing_slack(&notes);
                self.count_bound_line();
            }
            _ => {}
        }
        self.add_notes(notes, room);
        self.record_note_slack(self.y + size.height, slack);
        before
    }

    /// The space after that a line of the paragraph being laid out has below it: none for a
    /// line that is not the last, and none where the next paragraph removes it.
    pub(super) fn kept_after(&self, props: &ParaProps, last: bool) -> Length {
        if !last {
            return Length::ZERO;
        }
        self.following_after.unwrap_or_else(|| props.space_after())
    }

    /// The space before that the box of a line holds, below `before` of its paragraph's own
    /// space before: on the paragraph's first line, the room of its top border as well, where
    /// the box holds that room (`HeldBorders`), except on an exact line `size` that the space
    /// after follows without a bottom border's room, whose own top rounds below the room
    /// (`FromBottom::ExactSpaced`).
    fn held_space_before(&self, before: Length, size: &LineBox) -> SpaceBefore {
        // quirk: BorderSpace::Held (src/quirks.rs)
        let border = if size.from_bottom == FromBottom::ExactSpaced && size.after == Length::ZERO {
            Length::ZERO
        } else {
            self.held_borders.top
        };
        SpaceBefore::of(self.first_space_before + border, before + border)
    }

    /// Moves the cursor down by a line's height and its height rest ([`LineBox::rest`]),
    /// carrying the rests into whole half-EMUs, so that the cursor stays the half-EMU nearest
    /// to the exact sum of the heights, a half up, with the part past it as its rest. The
    /// line's twips rest joins the cursor's ([`Self::twips_here`]).
    fn advance_line(&mut self, size: &LineBox) {
        self.last_line_text_end = self.y + size.text_bottom;
        if self.endnote.is_some() {
            self.endnote_notice.has_line = true;
        }
        let twips = self.twips_here();
        let rest = self.y_rest + size.rest;
        let carry = f_office_units::div_round(rest, REST_PARTS);
        self.y += size.height + Length::from_units(carry);
        self.y_rest = rest - carry * REST_PARTS;
        self.set_twips(twips.zip(size.twips).map(|(above, own)| above + own));
    }

    /// Moves the cursor down by a space between paragraphs or between a paragraph and a table,
    /// or by a table's bottom border, `length`, or up by a space that it takes back before its
    /// paragraph adds it, a negative `length`, with the length's twips rest ([`twips_rest`]).
    pub(super) fn advance_space(&mut self, length: Length) {
        let twips = self.twips_here();
        self.y += length;
        self.set_twips(
            twips
                .zip(twips_rest(&self.device, length))
                .map(|(a, b)| a + b),
        );
    }

    /// Starts the cursor's twips rest at the body's top on a page or at a table cell's text
    /// top, `top`, where the cursor stands: that of the length `top` from the page's top.
    pub(super) fn start_twips(&mut self, top: Length) {
        self.set_twips(twips_rest(&self.device, top));
    }

    /// The cursor's twips rest: the sum of the twips rests of the lengths from the body's top
    /// on the page down to the cursor, while each of them is whole twips or the height of a line
    /// in whole 1/4096 pt, which adds none, and the cursor stands where the last of them left
    /// it. `None` after any other length or move.
    pub(super) fn twips_here(&self) -> Option<i64> {
        self.y_twips
            .filter(|twips| twips.at == self.y)
            .map(|twips| twips.rest)
    }

    /// Sets the cursor's twips rest to `rest` at the place where the cursor stands.
    pub(super) fn set_twips(&mut self, rest: Option<i64>) {
        self.y_twips = rest.map(|rest| TwipsRest { at: self.y, rest });
    }

    /// Finds the page of a line of `place` with the box `size`, as [`Self::find_page`] does,
    /// and gives whether the line paginates, which a line outside table cells does, and the
    /// space before it.
    fn line_page(
        &mut self,
        line: &Line,
        props: &ParaProps,
        place: &LinePlace,
        size: &LineBox,
    ) -> (bool, Length) {
        // The line must fit above the footnotes of the page, its own ones included. A line in
        // a table cell never starts a page itself.
        let paginate = self.column.cell.is_none();
        // The empty paragraph that ends a section before a new page stays on its page, and so
        // does the one before a continuous section that the reader marks to stay.
        // So do a leading page break followed by text and an empty column-break line, which
        // execute their break on the current page/column rather than overflowing first.
        let stays = place.stays_on_page
            || props.flags().stays_at_foot()
            || line.starts_with_page_break(place.index, place.last)
            || line.holds_only_column_break();
        // The paragraph's own space before above its first line, which a new column or page
        // leaves out. The first line of a trial of balanced columns that takes it in any case
        // stays in the first column.
        let moves = !self.page_has_no_line() && !self.first_balanced_line() && paginate && !stays;
        let after = self.kept_after(props, place.last);
        if !paginate && self.fragment.is_some() {
            // In a row that splits, the last line of a paragraph stays on the page only with
            // the space after that the paragraph keeps, and its footnotes belong to the part
            // where the line lands.
            self.carry_line_with_notes(line, size, after);
            return (false, self.own_space_before);
        }
        let before = self.find_page(
            line,
            (size, after),
            (place.index, moves),
            self.own_space_before,
        );
        (paginate, before)
    }

    /// `line` with the spaces at its end that count as its written text in a paragraph of the
    /// properties `props` and East Asian script `run_script`: all trailing spaces on a hard-ended
    /// line under non-Korean East Asian `w:wordWrap w:val="0"`, opposite-direction trailing
    /// spaces that the target keeps at their runs' level ([`decisions::kept_end_spaces`]), and
    /// below `RTL_WRAP_SPACE_DROP_MODE` wrapped trailing spaces between right-to-left letters
    /// in runs without `w:rtl` beside left-to-right text. The line measures, aligns and
    /// justifies kept spaces with its other written pieces.
    pub(super) fn written_end_spaces<'l>(
        &self,
        line: &'l Line,
        next: Option<&Line>,
        props: &ParaProps,
        run_script: Option<crate::props::EastAsianScript>,
    ) -> Cow<'l, Line> {
        let bidi = props.flags().bidi;
        let word_wrap_kept =
            if self.east_asian_word_wrap_off(props, run_script) && line.wrapped.is_none() {
                line.placed
                    .iter()
                    .rev()
                    .take_while(|p| crate::lines::is_space(&p.piece))
                    .count()
            } else {
                0
            };
        let bidi_kept = decisions::kept_end_spaces(
            &self.context.quirks,
            || {
                line.wrapped.is_none()
                    || if bidi {
                        line.holds_right_to_left_text()
                    } else {
                        line.holds_left_to_right_text()
                    }
            },
            super::bidi::end_space_runs(line, !bidi),
        );
        let wraps_into_rtl_letter = decisions::end_space_fit(&self.context.quirks, bidi)
            == crate::lines::EndSpaceFit::WithRightToLeftSpaces
            && self.settings.mode_rules.keeps_wrapped_rtl_letter_spaces()
            && line.wrapped.is_some()
            && super::bidi::holds_rtl_letter(line)
            && next.is_some_and(super::bidi::starts_with_rtl_letter);
        let wrapped_rtl_kept = if wraps_into_rtl_letter {
            let units = decisions::mixed_run_units(&self.context.quirks);
            super::bidi::wrapped_rtl_letter_end_spaces(line, units)
        } else {
            0
        };
        let kept = word_wrap_kept.max(bidi_kept).max(wrapped_rtl_kept);
        if kept == 0 && !wraps_into_rtl_letter {
            Cow::Borrowed(line)
        } else {
            Cow::Owned(Line {
                written_end_spaces: kept,
                wraps_into_rtl_letter,
                ..line.clone()
            })
        }
    }

    /// Records this line's vertical band (including top/bottom paragraph border space) in the
    /// current paragraph's band for deferred inline picture clipping. Must run *after*
    /// [`Self::emit_for_line`] because aligned/tabbed lines run a trial draw and rewind via
    /// `PageItems::cut(entry_start)` inside `emit_for_line`.
    fn record_paragraph_band(
        &mut self,
        entry_start: usize,
        before: Length,
        height: Length,
        props: &ParaProps,
        last: bool,
    ) {
        let top = self.y - before - self.held_borders.top;
        let bottom = self.y + height + self.kept_after(props, last) + self.held_space_after(last);
        self.items.extend_paragraph_band(entry_start, top, bottom);
    }

    /// Draws one placed `line` of a paragraph with `props`, setting the per-line centered-middle
    /// and text-piece-length state for the duration of `emit_aligned`.
    fn emit_for_line(
        &mut self,
        line: &Line,
        props: &ParaProps,
        origin: &Origin,
        align: (Alignment, Length),
        place: &LinePlace,
    ) -> draw::DrawnSteps {
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        self.centered_middle = self.centered_line(line, props).map(|c| c.middle);
        self.text_piece_length = self.piece_length(props);
        self.aligned_parts = None;
        let has_kashida = props
            .kashidas
            .is_some_and(|k| k != crate::props::Kashidas::None);
        let display = props.internal.display_equation();
        let drawn = self.emit_aligned(line, origin, align, (place.width, has_kashida, display));
        self.text_piece_length = None;
        self.centered_middle = None;
        drawn
    }

    /// The line text of `line`, whose clusters start at `start` with the edges `edges` in the
    /// order `order`, with the edges of the column that holds it, its line column.
    fn placed_text(
        &self,
        line: &Line,
        (start, edges): (Length, &[(Length, Length)]),
        order: &[usize],
        last: bool,
    ) -> LineText {
        LineText {
            column: (self.column.left, self.column.left + self.column.width),
            ..line_text(line, (start, edges), order, last)
        }
    }

    pub(super) fn line(
        &mut self,
        line: &Line,
        props: &ParaProps,
        mark: Option<FaceIndex>,
        place: LinePlace,
    ) {
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        let size = self.line_box_of(line, (mark, place.last), props);
        self.below_bands(line, &place, &size, self.kept_after(props, place.last));
        let (paginate, before) = self.line_page(line, props, &place, &size);
        self.pre_wrap_column_end = None;
        let at = (self.y, self.held_space_before(before, &size));
        let rounding = (self.ties(), self.box_top(at));
        let rests = (self.y_rest, self.twips_here());
        let (base, form, unrounded_offset) =
            self.placed_line_baseline(line, rule, &size, at, rounding, rests);
        let (alignment, shift) = self.alignment_and_shift(line, props, place);
        let own = place.own_at_indent(alignment.starts_at_indent());
        // The left edge of the column lands on the device grid, and so does the line's start
        // past it, with the halves of `Device::line_start` (`Self::column_dot`); a line at a
        // drawing's wrap edge can count from that edge's own dot (`Self::line_edge`).
        let (left, from) = self.line_edge(&place, props);
        let last = self.line_aligned_as_last(line, place);
        let ea = self.punctuation_steps(line, props, &shift, place.width - line.fit_width(), last);
        let (shift, shares, narrowing) = self.narrowed_shift(line, props, shift, ea);
        let counted_shares = self.counted_shares(line, place, &shift, (shares, ea.mark_shrink));
        let origin = &Origin {
            x: left + self.device.first_line_start(from, own) + shift.offset,
            edge: left,
            start: place.start,
            own,
            baseline: base,
            unrounded_baseline: self.y + unrounded_offset,
            grid_shift: self.column.left + place.start - from - left,
            space_extra: shares.per_space,
            space_rest: shares.rest,
            counted_shares,
            mark_shrink: ea.mark_shrink,
            mark_sides: self.mark_sides(),
            end_share: ea.end_share,
            auto_space: ea.auto_space,
            gap_extra: ea.gap_extra,
            narrowing,
            drop: self.shape_drop(line, rule, &size),
            anchor_bottom: self.anchor_bottom(line, rule, &size),
            rule_bottom: self.rule_bottom(line, rule, &size, (base, self.y + unrounded_offset)),
            highlight_band: Some(self.line_highlight_band(line, &size, self.y + unrounded_offset)),
            text_from: self.text_from(line),
            mark: place.last,
            right_to_left: props.flags().bidi.then(|| self.right_to_left_shift(left)),
            starts_at_indent: alignment.starts_at_indent(),
            centered: alignment == Alignment::Center,
            segment_rest: Length::ZERO,
            line_steps: LineSteps::for_paragraph(props, last, self.settings.mode_rules),
            rtl_far_edge: None,
            rtl_tab_anchor: None,
        };
        let (free_space, free_rounding_thousandths) =
            self.free_space_and_rounding(line, &shift, origin.space_extra);
        let item = self.record_item();
        let entry_start = self.items.len();
        let drawn = self.emit_for_line(line, props, origin, (alignment, shift.offset), &place);
        self.record_paragraph_band(entry_start, before, size.height, props, place.last);
        self.note_line_comments(line, (&size, rule, base), &drawn, &place);
        self.output.placed.push(super::PlacedLine {
            paragraph: place.paragraph,
            page: self.output.pages.len(),
            story: super::LineStory::Body,
            part: self.output.story_parts.current,
            area: super::LineArea::of(paginate),
            cell: self.cell_place,
            item,
            top: self.y,
            top_rests: rests,
            height: size.height,
            height_rests: (size.rest, size.twips),
            baseline: base - self.y,
            unrounded_baseline: unrounded_offset,
            baseline_form: form,
            ascent: size.ascent,
            descent: size.descent,
            spacing: rule,
            index: place.index,
            last: place.last,
            after: self.kept_after(props, place.last),
            before,
            kept: line.kept.map(Box::new),
            wrapped: line.wrapped.map(Box::new),
            justified: !props.internal.display_equation()
                && props.alignment.is_some_and(Alignment::justified),
            alignment,
            steps: drawn.steps,
            drawn: drawn.glyphs,
            spread: origin.space_extra,
            free_space,
            free_rounding_thousandths,
            edge: origin.edge,
            column_left: self.column.left,
            column_origin: self.column.origin,
            cell_edge: self.column.within.cell_edge().map(Box::new),
            cell_frame: None,
            aligned: self.aligned_parts.take().map(Box::new),
            markup_scale: None,
            text: self.placed_text(line, (origin.x, &drawn.edges), &drawn.order, place.last),
        });
        self.line_number(props, line, base);
        let bar_args = ((mark, place.last), (before, size.height));
        self.line_change_bar(line, props, bar_args.0, bar_args.1, paginate);
        self.move_past_line(line, &size, &place, paginate);
    }

    /// Moves the cursor past the body line `line` of the box `size` at `place`: down by its
    /// height, below its paragraph's last line by the paragraph's fit room, and on to the next
    /// page or column after a break that the line takes when `paginate` holds.
    fn move_past_line(&mut self, line: &Line, size: &LineBox, place: &LinePlace, paginate: bool) {
        self.advance_line(size);
        self.add_fit_room(size.fit_room, (place.index, place.last));
        self.break_after_line(line, (paginate, place.last));
    }

    /// Adds the fit room `room` of a line of the paragraph being laid out, its line `index`,
    /// to the fit room of the paragraph's lines on the line's page, and below the paragraph's
    /// `last` line moves the cursor down by that sum: Word for Windows measures the height of a
    /// paragraph with the faces of its lines' fit, but places each line with the faces that draw
    /// it, so the room comes below the paragraph and no line of it moves.
    fn add_fit_room(&mut self, room: Length, (index, last): (usize, bool)) {
        let page = self.output.pages.len();
        let (on, held) = &mut self.paragraph_fit_room;
        if index == 0 || *on != page {
            *on = page;
            *held = Length::ZERO;
        }
        *held += room;
        if last {
            let room = std::mem::take(held);
            if room > Length::ZERO {
                self.advance_space(room);
            }
        }
    }

    /// Notes the anchors of the comments on `line` of the place `place` and the fills of their
    /// ranges: the line's box `size` with the spacing `rule` lies at the current top and draws
    /// on the baseline `base`, and its pieces lie where `drawn` drew them.
    fn note_line_comments(
        &mut self,
        line: &Line,
        (size, rule, base): (&height::LineBox, LineSpacing, Length),
        drawn: &draw::DrawnSteps,
        place: &LinePlace,
    ) {
        // A comment's fill takes the text's box from the baseline that the line draws on.
        let fill = super::decisions::comment_fill(
            &self.context.quirks,
            (self.y, self.y + size.height),
            rule,
            self.line_highlight_band(line, size, base),
        );
        // A comment's bracket takes the line's heights in whole pixels, where the line holds a
        // part of a comment's range.
        let bracket = self.comment_markup.holds_ranges(place.paragraph).then(|| {
            super::decisions::comment_bracket(
                &self.context.quirks,
                (self.y, self.y + size.height),
                base,
                || self.line_pixel_heights(line),
            )
        });
        let edges = super::markup::LineEdges::new(
            (self.y, size.height),
            (fill, bracket),
            &drawn.edges,
            &drawn.order,
        );
        self.note_comments(line, (place.paragraph, place.index, place.last), &edges);
    }

    /// The largest height above the baseline and the largest depth below it of the glyphs of
    /// `line`, each in whole pixels of the layout device at its face's size, the face's
    /// **pixel heights** with its external leading in whole pixels above; `None` for a line
    /// with no glyph of a face whose pixel heights are known.
    fn line_pixel_heights(&self, line: &Line) -> Option<(Length, Length)> {
        let mut faces: Vec<FaceIndex> = line
            .placed
            .iter()
            .filter_map(|placed| match &placed.piece {
                Piece::Glyph(glyph) => Some(glyph.face),
                _ => None,
            })
            .collect();
        faces.dedup();
        let shaper = &self.shaper;
        let (ascent, descent) = faces
            .into_iter()
            .filter_map(|index| {
                let face = shaper.faces().get(index)?;
                let pels = self.device.count(face.size, crate::grid::Rounding::HalfUp);
                let (ascent, descent) =
                    shaper.whole_pixel_heights(index, u16::try_from(pels).ok()?)?;
                let metrics = face.metrics;
                let leading = f_office_units::div_round(
                    i64::from(metrics.line_top.saturating_sub(metrics.script_top)) * pels,
                    i64::from(metrics.units_per_em.max(1)),
                );
                Some((ascent + leading, descent))
            })
            .reduce(|(a, d), (other_a, other_d)| (a.max(other_a), d.max(other_d)))?;
        Some((self.device.dots(ascent), self.device.dots(descent)))
    }

    /// The unified `(top, bottom)` vertical band for run highlights (`w:highlight`) and run
    /// shading (`w:rPr/w:shd`) on `line`, in whole device dots around `baseline`: the line's
    /// unrounded baseline for these, and the baseline that it draws on for a comment's fill.
    /// Covers the line's full text ascent (including non-rule inline objects) and descent.
    fn line_highlight_band(
        &self,
        line: &Line,
        size: &height::LineBox,
        baseline: Length,
    ) -> (Length, Length) {
        let object_ascent = line
            .placed
            .iter()
            .filter_map(|placed| match placed.piece {
                Piece::Object {
                    height,
                    raised,
                    drawing,
                    ..
                } if drawing
                    .is_none_or(|i| self.output.drawing(i).is_none_or(|d| d.rule.is_none())) =>
                {
                    Some(height + raised)
                }
                _ => None,
            })
            .max()
            .unwrap_or(Length::ZERO);
        let ascent = size.ascent.max(object_ascent);
        (
            self.device.snap(baseline - ascent),
            self.device.snap(baseline + size.descent),
        )
    }

    /// The change bar beside a line whose box is `height` high below the paragraph's own space
    /// `before` on its first line, with its space after on its `last` line, whose paragraph
    /// mark is `mark`; the bar of a paragraph's last line is kept as the last bar in a story
    /// that the page breaks (`paginate`).
    fn line_change_bar(
        &mut self,
        line: &Line,
        props: &ParaProps,
        (mark, last): (Option<FaceIndex>, bool),
        (before, height): (Length, Length),
        paginate: bool,
    ) {
        let after = if last {
            props.space_after()
        } else {
            Length::ZERO
        };
        // The bar covers the paragraph's own space before on its first line.
        let height = before + height + after;
        let bar = self.change_bar(line, mark.filter(|_| last), (self.y - before, height));
        if last {
            self.last_bar = bar
                .filter(|_| paginate)
                .map(|index| (self.output.pages.len(), index));
        }
    }

    /// Starts the next page or column after a line that ends with a page or column break, in a
    /// story that the page breaks (`paginate`). A page break that ends a paragraph's `last` line
    /// starts its page only after the paragraph closes where the target closes the paragraph on
    /// the page of the break ([`super::decisions::ends_before_page_break`]).
    fn break_after_line(&mut self, line: &Line, (paginate, last): (bool, bool)) {
        self.after_break = line.breaks_page_or_column() && paginate;
        if !self.after_break {
            return;
        }
        if line.end != LineEnd::PageBreak {
            self.next_column();
        } else if !(last && self.holds_page_break(line)) {
            self.start_break_page();
        }
    }

    /// Whether the page break that ends `line`, the last line of a paragraph outside table
    /// cells, waits until the paragraph closes on the page of the break
    /// ([`super::decisions::ends_before_page_break`]).
    pub(super) fn holds_page_break(&self, line: &Line) -> bool {
        self.column.cell.is_none()
            && line.end == LineEnd::PageBreak
            && super::decisions::ends_before_page_break(&self.context.quirks)
    }

    /// Starts the page that a page break begins.
    pub(super) fn start_break_page(&mut self) {
        self.new_page();
        self.page_from_break = Some(self.output.pages.len());
        self.break_numbers = (0, self.output.line_count);
    }
}

/// The room that a line needs above the end of the body on its page, from the line's top, when
/// footnotes of the height `notes` stand on the page. Without footnotes, the line's text must
/// fit. Above footnotes, the whole height of the line must fit, and with it `after`: for the
/// last line of a paragraph, the space after that the paragraph keeps before the next one.
pub(super) fn needed_room(size: &height::LineBox, after: Length, notes: Length) -> Length {
    if notes == Length::ZERO {
        return size.text_bottom;
    }
    size.height + after
}

/// The face of a piece that sizes its line, if any.
fn face_of(piece: &Piece) -> Option<FaceIndex> {
    match piece {
        Piece::Glyph(g) => (g.sizing != LineSizing::Nothing).then_some(g.face),
        Piece::Rule { face, .. } | Piece::CheckBox { face, .. } | Piece::Strut(face) => Some(*face),
        Piece::Tab(face) | Piece::LabelTab(face) | Piece::PositionTab(face, _) => *face,
        Piece::LineBreak(_)
        | Piece::PageBreak
        | Piece::ColumnBreak
        | Piece::BorderPad(_)
        | Piece::Shift(_)
        | Piece::Advance(_)
        | Piece::Bar { .. }
        | Piece::Vinculum { .. }
        | Piece::Diagonal { .. }
        | Piece::Object { .. }
        | Piece::Note(_, _)
        | Piece::Endnote(_)
        | Piece::NoteMarkEnd(_)
        | Piece::EndnoteMarkEnd(_)
        | Piece::DropDownEnd(_)
        | Piece::Comment(_)
        | Piece::Anchor(_)
        | Piece::DisplayLine(_)
        | Piece::Clear => None,
    }
}

/// Where the first glyph of `line` lies in its paragraph's text, or 0 for a line without one.
/// When a tab precedes that glyph on `line` and the glyph continues the tab's text piece
/// (`in_run == 1`), the line's text part starts at the tab (`in_paragraph - 1`).
pub(super) fn first_text_place(line: &Line) -> u32 {
    let mut saw_tab = false;
    for placed in &line.placed {
        match placed.piece {
            Piece::Tab(_) => saw_tab = true,
            Piece::Glyph(glyph) => {
                return if saw_tab && glyph.place.in_run == 1 {
                    glyph.place.in_paragraph.saturating_sub(1)
                } else {
                    glyph.place.in_paragraph
                };
            }
            _ => {}
        }
    }
    0
}

/// What rounding `column`, `start` (left indent), and the remaining right indent
/// `column - start - width` each to whole `1/4,096 pt` (`params::SHARE_PARTS_PER_POINT`, half away
/// from zero) takes from `width`, as a numerator over a positive denominator in half-EMUs:
/// subtracting this from `width` yields the line's available width in whole `1/4,096 pt` parts as
/// Word computes it for [`CountedShares`].
fn width_parts_rounding(column: Length, start: Length, width: Length) -> (i128, i128) {
    let parts = i128::from(params::SHARE_PARTS_PER_POINT);
    let whole = i128::from(Length::UNITS_PER_POINT);
    let round_parts = |length: Length| {
        let num = i128::from(length.units()) * parts;
        (2 * num + num.signum() * whole) / (2 * whole)
    };
    let right = column - start - width;
    let rounded = round_parts(column) - round_parts(start) - round_parts(right);
    f_office_units::lowest_terms(i128::from(width.units()) * parts - rounded * whole, parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_column_and_indents_separately_to_share_parts() {
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        let parts = i128::from(params::SHARE_PARTS_PER_POINT);
        let whole = i128::from(Length::UNITS_PER_POINT);
        let available_parts = |col: i64, start: i64, width: i64| {
            let (lost, per) = width_parts_rounding(twips(col), twips(start), twips(width));
            let exact = i128::from(twips(width).units()) * per - lost;
            assert_eq!((exact * parts) % (per * whole), 0);
            (exact * parts) / (per * whole)
        };
        // Net width 7,463 twips = 1,528,422.4 parts of 1/4,096 pt:
        // col=9,027 (.6 -> +0.4) minus left=1,564 (.2 -> -0.2) rounds to 1,528,423 (+0.6).
        assert_eq!(available_parts(9_027, 1_564, 7_463), 1_528_423);
        // Same net width with col=9,027 (.6), left=1,562 (.6), right=2 (.6) rounds to 1,528,422.
        assert_eq!(available_parts(9_027, 1_562, 7_463), 1_528_422);
        // Same net width with col=9,360 (.0), left=1,897 (.6), right=0 rounds to 1,528,422.
        assert_eq!(available_parts(9_360, 1_897, 7_463), 1_528_422);
        // Same net width with col=9,360 (.0), left=1,894 (.2), right=3 (.4) rounds to 1,528,423.
        assert_eq!(available_parts(9_360, 1_894, 7_463), 1_528_423);
    }
}
