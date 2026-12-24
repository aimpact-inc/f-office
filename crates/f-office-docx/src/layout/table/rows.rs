//! The rows of a table: their cells, heights and page breaks.

use std::ops::Range;

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::{Edges, Length};

use super::borders::{OutlineEnd, OutlinePart, RowLines, RowTop};
use super::cell_slots::{RowCell, RowPlace};
use super::merges::{Carried, Merges, Open, RegionStart, Regions};
use super::shape::{Above, HeaderRoom, PageEdges};
use super::{
    RowVia, Shape, Sides, Slot, align, exact_row_margin, least_row_height, outside_rule,
    row_height, width,
};
use crate::body::Block;
use crate::layout::decisions;
use crate::layout::floating::Square;
use crate::layout::line::height::{REST_PARTS, REST_PER_PART, twips_rest};
use crate::layout::page_items::FillsEntry;
use crate::layout::{CellRests, FirstItem, Layout, MovedTop, PlacedLine, RowRests, TwipsRest};
use crate::numbering::ListCounters;
use crate::quirks::Quirks;
use crate::styles::Styles;
use crate::table::{HeightRule, VerticalAlign};

/// The two bottoms of a laid-out table cell: `row` sets row height (including wrapping floating
/// drawings, excluding `wp:wrapNone`), and `align` sets vertical alignment extent (including
/// `wp:wrapNone` drawings in centered or bottom-aligned cells).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CellBottom {
    pub(super) row: Length,
    pub(super) align: Length,
}

/// What [`Layout::contents`] gives for each cell of a row: its entries and row-height bottom,
/// its vertical-alignment bottom, the lines that go on on the next page, the fills entry before
/// its content for a merged region that it starts, and its rests.
struct RowContents {
    laid: Vec<(Range<usize>, Length)>,
    /// The second fills of each cell over its text lines ([`Layout::line_fills`]).
    line_fills: Vec<Vec<Item>>,
    align: Vec<Length>,
    carried: Vec<Option<Carried>>,
    /// The fills entry just before each cell's content, for the fills of the row's cells that
    /// lie under it ([`Layout::put_cell_fills`]).
    own: Vec<FillsEntry>,
    fills: Vec<Option<FillsEntry>>,
    rests: Vec<CellRests>,
    /// Line records and note-addition flag per cell for re-cutting vertically merged regions.
    records: Vec<(Range<usize>, bool)>,
    /// The list counters before and after each cell whose content changed them, where the
    /// layout notes cell slots ([`Layout::cell_slots_on`]).
    counters: Vec<Option<Box<(ListCounters, ListCounters)>>>,
}

/// What the layout of the content of one table cell gives: its entries, its two bottoms, its
/// rests, its line records and whether it added notes, the second fills over its text lines
/// ([`Layout::line_fills`]), and the lines that go on on the next page.
pub(super) struct LaidCell {
    pub(super) items: Range<usize>,
    pub(super) bottom: CellBottom,
    pub(super) rests: CellRests,
    pub(super) lines: Range<usize>,
    pub(super) notes: bool,
    pub(super) line_fills: Vec<Item>,
    carried: Option<Carried>,
}

/// The lowest bottoms of the drawings anchored in a table cell that are placed from their
/// paragraph, which the cell's content reaches down to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum CellFloor {
    /// No such drawing yet: the content alone reaches down.
    Clear,
    /// Only drawings that do not wrap text: the lowest bottom of them.
    Unwrapped(Length),
    /// The lowest bottom of the drawings that wrap text, and that of all of them.
    Wrapped {
        /// The lowest bottom of the drawings that wrap text.
        wrapping: Length,
        /// The lowest bottom of all of them.
        every: Length,
    },
}

impl CellFloor {
    /// The floor with a drawing whose bottom is `bottom`, which wraps text or not.
    pub(in crate::layout) fn lowered(self, bottom: Length, wraps: bool) -> Self {
        self.lowered_by(wraps.then_some(bottom), bottom)
    }

    /// The floor with a drawing whose row-growing bottom is `wrapping` (when it wraps text) and
    /// whose vertical-alignment bottom is `every`.
    pub(in crate::layout) fn lowered_by(self, wrapping: Option<Length>, every: Length) -> Self {
        match (self, wrapping) {
            (Self::Clear, None) => Self::Unwrapped(every),
            (Self::Unwrapped(prev), None) => Self::Unwrapped(prev.max(every)),
            (
                Self::Wrapped {
                    wrapping: prev_w,
                    every: prev_e,
                },
                None,
            ) => Self::Wrapped {
                wrapping: prev_w,
                every: prev_e.max(every),
            },
            (Self::Clear, Some(w)) => Self::Wrapped {
                wrapping: w,
                every: every.max(w),
            },
            (Self::Unwrapped(prev), Some(w)) => Self::Wrapped {
                wrapping: w,
                every: prev.max(every).max(w),
            },
            (
                Self::Wrapped {
                    wrapping: prev_w,
                    every: prev_e,
                },
                Some(w),
            ) => Self::Wrapped {
                wrapping: prev_w.max(w),
                every: prev_e.max(every).max(w),
            },
        }
    }

    /// The bottom that the content reaches down to: that of the drawings that wrap text, or
    /// with `every`, that of all of them.
    pub(super) const fn reach(self, every: bool) -> Option<Length> {
        match self {
            Self::Clear => None,
            Self::Unwrapped(bottom) => {
                if every {
                    Some(bottom)
                } else {
                    None
                }
            }
            Self::Wrapped {
                wrapping,
                every: all,
            } => Some(if every { all } else { wrapping }),
        }
    }
}

/// What the content of a table cell starts afresh, and gives back to the flow that holds the
/// cell when it ends: the floor of its drawings, its place for the line records, the boxes
/// that its text flows beside, the bands that its text keeps below, and whether its lines are
/// carried lines because a cell that holds it has moved on.
struct CellState {
    floor: Option<CellFloor>,
    top: Option<Length>,
    sides: Option<(Length, Length)>,
    place: Option<crate::layout::CellPlace>,
    prev_style: Option<String>,
    start: crate::layout::CellStart,
    floatings: usize,
    upward_earlier: Vec<crate::layout::UpwardWrap>,
    upward_found: Vec<crate::layout::UpwardWrap>,
    squares: Vec<Square>,
    bands: Vec<crate::layout::Band>,
    carried: bool,
    joined_table_chain: Option<super::JoinedChain>,
}

/// Returns the sub-intervals of `span` not covered by any slot in `slots`.
fn uncovered_intervals(span: (Length, Length), slots: &[Slot]) -> Vec<(Length, Length)> {
    let mut uncovered = vec![span];
    for slot in slots {
        let (sl, sr) = (slot.left.min(slot.right), slot.left.max(slot.right));
        let mut next = Vec::with_capacity(uncovered.len());
        for (ul, ur) in uncovered {
            if sr <= ul || sl >= ur {
                next.push((ul, ur));
            } else {
                if ul < sl {
                    next.push((ul, sl));
                }
                if sr < ur {
                    next.push((sr, ur));
                }
            }
        }
        uncovered = next;
        if uncovered.is_empty() {
            break;
        }
    }
    uncovered
}

/// Whether the placed line `line` stands on the page being laid out: a line of a cell that goes
/// on to a later page waits for it there ([`FirstItem::Carried`]).
pub(super) fn stays_here(_: usize, line: &PlacedLine) -> bool {
    line.item != FirstItem::Carried
}

impl Layout<'_> {
    /// Whether a non-carrying row at `top` with `height` and outer bottom border `below` fits on
    /// the current page under `merges`'s paging mode and starting-page flow cap.
    fn row_fits(
        &self,
        merges: &Merges,
        index: usize,
        (top, height, below): (Length, Length, Length),
        carries: bool,
    ) -> bool {
        if carries {
            return false;
        }
        let end = self.body_end();
        if merges.start_flow_shift > Length::ZERO && index > 0 {
            top + height + below <= end - merges.start_flow_shift
        } else if merges.fits_by_top {
            top < end
        } else {
            top + height + below <= end
        }
    }

    /// Lays out a row. A row that does not fit on the page moves to the next page, unless it
    /// is the first thing on the page. The header rows repeat above it there.
    pub(super) fn row(
        &mut self,
        shape: &mut Shape,
        index: usize,
        paginate: bool,
        merges: &mut Merges,
    ) {
        let mark = self.row_mark();
        let top = self.y;
        let rest = self.twips_here();
        // Whether the row is the first thing on its page, before its own lines stand there.
        let first = self.page_has_no_line();
        let open = merges.open.clone();
        // The vertical lines of the row above, which the trial replaces with the row's own.
        let lines_above = merges.lines.clone();
        // A row that ends a merged region whose content goes on on the next page splits, so
        // that its part there holds the rest of the content.
        let carries = merges.ends_carried(shape.slots(index));
        let trial = self.output.start_trial();
        let height = self.row_at(shape, index, top, merges, false);
        // A row that ends the page needs room for the line of its outer edge below it.
        let below = shape.foot_border(index);
        // A row ends above the footnotes of its page, as a line does.
        let flow_capped = merges.start_flow_shift > Length::ZERO && index > 0;
        let fits = !paginate || self.row_fits(merges, index, (top, height, below), carries);
        self.output.end_trial(trial, fits);
        if fits {
            self.move_to(top + height);
            self.carry_row_twips();
            return;
        }
        // On a target that aligns a merged cell in its part on the page, the trial leaves the
        // content of the regions that the row ended where it stood before the row. Their
        // places are the trial's, which still holds the fills that the row put under them.
        let aligned = std::mem::take(&mut merges.aligned);
        if let Some(aligned) = decisions::page_part_merges(&self.context.quirks, aligned) {
            for (items, shift) in aligned {
                self.shift(items, -shift);
            }
        }
        self.back_to_row_mark(&mark);
        self.move_to(top);
        self.set_twips(rest);
        merges.open = open;
        merges.lines = lines_above;
        self.unframe_regions(&merges.open);
        // A region of turned text does not stay open over the page break: its text turns over
        // its part on this page, and its part on the next page holds none.
        merges.cut_turned();
        // From mode 15, `w:cantSplit` does not keep a row whole in a table with `w:tblpPr`,
        // while a kept inline body row stays whole rather than splitting on a non-empty page.
        // A row that is the first thing on its page splits with `w:cantSplit` or keep-next too:
        // it is taller than the page.
        let placed = shape.grid.table.props.placement.is_some()
            && self.settings.mode_rules.splits_placed_rows();
        let (kept_whole, modern) = self.kept_row_stays_whole(shape, index);
        let cant_split = shape
            .grid
            .table
            .rows
            .get(index)
            .is_some_and(|row| row.cant_split);
        let splits = !flow_capped
            && shape
                .grid
                .table
                .rows
                .get(index)
                .is_some_and(|_| placed || first || (!cant_split && !kept_whole))
            && (first || self.minimum_fits(shape, index, top));
        let defer_first_notes =
            !placed && first && (cant_split || kept_whole) && modern && self.page_notes.is_empty();
        if splits
            && self.split_row(
                shape,
                index,
                RowTop { at: top, rest },
                merges,
                defer_first_notes,
            )
        {
            return;
        }
        self.back_to_row_mark(&mark);
        if !first {
            self.row_to_next_page(shape, (index, top), merges, RowVia::Moved);
            // The rows stopped at the start of the new page, from which the layout goes on.
            if self.row_starts.stopped() {
                return;
            }
            return self.row_on_new_page(shape, index, paginate, merges);
        }
        self.row_here(shape, index, merges);
    }

    /// Lays out row `index`, which did not fit at the foot of the page before and moved to the
    /// page that starts with it.
    pub(super) fn row_on_new_page(
        &mut self,
        shape: &mut Shape,
        index: usize,
        paginate: bool,
        merges: &mut Merges,
    ) {
        if index == 0 && merges.whole_overflow_offset > Length::ZERO {
            let shifted = self.column_top + merges.whole_overflow_offset;
            self.move_to(shifted);
            merges.moved_whole = Some(((self.output.pages.len(), self.column_index), shifted));
        }
        // A row that is taller than the page splits at the top of the new page, also
        // with `w:cantSplit`.
        if self.page_has_no_line() {
            return self.row(shape, index, paginate, merges);
        }
        self.row_here(shape, index, merges);
    }

    /// Lays out row `index` at the current place, where it stays whole.
    fn row_here(&mut self, shape: &Shape, index: usize, merges: &mut Merges) {
        let top = self.y;
        let height = self.row_at(shape, index, top, merges, false);
        self.move_to(top + height);
        self.carry_row_twips();
    }

    /// The rests at a row's end, `end`, from the rests `top` at its top above its top border
    /// `border`, its parts entered one by one: an exact height adds the height and the largest
    /// margin that it leaves out to the twips rest, and keeps the top's height rest; a minimum
    /// that sets the height adds the border, the minimum and the largest pair of top and bottom
    /// margins; any other row takes the rests at the bottom of a cell's content, or of the
    /// content of a merged region that ends in the row, that ends there (`ends`, each with its
    /// bottom), also where its top has no rest and its cells started theirs anew: the twips rest
    /// of one, and the largest height rest of those whose content ends there. `None` where a
    /// part is not whole twips, an exact or set height has no rest at its top, or no such
    /// cell's twips rest is known.
    fn row_end_rest(
        &self,
        (top, border): (Option<RowRests>, Length),
        cells: &[(Length, Sides<Length>)],
        ends: &[(Length, CellRests)],
        (rule, end): (Option<(Length, HeightRule)>, Length),
    ) -> Option<RowRests> {
        let rest = |length| twips_rest(&self.device, length);
        let top_rest = top.map(|top| top.twips);
        let fixed = |twips: Option<i64>| {
            Some(RowRests {
                at: end,
                twips: twips?,
                height: top?.height,
            })
        };
        let content = cells.iter().map(|c| c.0).max().unwrap_or(Length::ZERO);
        let pair = cells
            .iter()
            .map(|c| (c.1.top + c.1.bottom, c.1.top, c.1.bottom))
            .max_by_key(|pair| pair.0);
        match rule {
            Some((height, HeightRule::Exact)) => {
                let margin = exact_row_margin(cells, &self.context.quirks);
                fixed([top_rest, rest(height), rest(margin)].into_iter().sum())
            }
            Some((height, HeightRule::AtLeast))
                if pair.is_some_and(|(both, _, _)| height + both >= content) =>
            {
                let (_, over, under) = pair?;
                let parts = [
                    top_rest,
                    rest(border),
                    rest(height),
                    rest(over),
                    rest(under),
                ];
                fixed(parts.into_iter().sum())
            }
            _ => {
                // quirk: LineHeightUnit::Whole4096ths (src/quirks.rs)
                let height = ends
                    .iter()
                    .filter(|(bottom, _)| *bottom == end)
                    .map(|(_, cell)| cell.end_height.unwrap_or(0))
                    .max()
                    .unwrap_or(0);
                ends.iter()
                    .filter_map(|(_, cell)| cell.end)
                    .find(|cell| cell.at == end)
                    .map(|cell| RowRests {
                        at: end,
                        twips: cell.rest,
                        height,
                    })
            }
        }
    }

    /// Gives the cells of a row at `top` with the top border `border` the rests at their text
    /// top above their margins, and returns the rests at the row's top and the cells' rests of
    /// the row that holds the table, which [`Self::end_row_twips`] puts back. The rows of a
    /// table carry the cursor's twips rest down from the table's top, and its height rest with
    /// it.
    fn start_row_twips(
        &mut self,
        top: Length,
        border: Length,
    ) -> (Option<RowRests>, Option<RowRests>) {
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        let height = if self.y == top { self.y_rest } else { 0 };
        let top_rests = self
            .y_twips
            .filter(|twips| twips.at == top)
            .map(|twips| RowRests {
                at: top,
                twips: twips.rest,
                height,
            });
        let row = top_rests
            .zip(twips_rest(&self.device, border))
            .map(|(above, own)| RowRests {
                at: top + border,
                twips: above.twips + own,
                height: above.height,
            });
        (top_rests, std::mem::replace(&mut self.table_twips.row, row))
    }

    /// Puts back the cells' rests `outer` of the row that holds the table, and keeps the rests
    /// `end` at the row's end. A row with cell spacing has none: the spacing adds lengths that
    /// the rests do not hold.
    fn end_row_twips(&mut self, outer: Option<RowRests>, end: Option<RowRests>) {
        self.table_twips.row = outer;
        self.table_twips.row_end = end;
    }

    /// Gives the cursor, at the end of the row laid out last, the row's rests there.
    fn carry_row_twips(&mut self) {
        if let Some(end) = self.table_twips.row_end.filter(|end| end.at == self.y) {
            self.set_twips(Some(end.twips));
            self.y_rest = end.height;
        }
    }

    /// How far each cell of a row moves down for its vertical alignment, from its bottom and its
    /// rests laid out at the row's text top, in a row that ends at `row_end` with the rests
    /// `end`, and the rests that its moved text top takes ([`Self::moved_top`]). A cell that
    /// starts a merged region does not move with its row.
    fn moves(
        &self,
        slots: &[Slot],
        (align_bottoms, cells): (&[Length], &[CellRests]),
        (row_end, end): (Length, Option<RowRests>),
    ) -> Vec<(Length, Option<MovedTop>)> {
        slots
            .iter()
            .zip(align_bottoms)
            .zip(cells)
            .map(|((slot, &bottom), cell)| {
                if slot.merged_below {
                    return (Length::ZERO, None);
                }
                let free = row_end - bottom;
                let shift = align(slot.align(), free);
                let moved = self.moved_top(slot.align(), (free, shift), cell, end);
                (shift, moved)
            })
            .collect()
    }

    /// The bottom of the content of each merged region of `closed` that ends in a row of
    /// `slots`, with the bottom margin of its last cell, and the rests that its first cell had
    /// there, with that margin's in its twips rest: for a region whose content lies on this page
    /// where it was laid out, whole.
    fn region_ends(&self, slots: &[Slot], closed: &[Open]) -> Vec<(Length, CellRests)> {
        closed
            .iter()
            .filter(|open| open.carried.is_none())
            .filter_map(|open| {
                let start = open
                    .start
                    .as_ref()
                    .filter(|start| start.pages == self.output.pages.len())?;
                let margin = slots
                    .iter()
                    .find(|slot| slot.first == open.first)?
                    .margins
                    .bottom;
                let bottom = open.bottom + margin;
                let end = start.rests.end?;
                let rest = end.rest + twips_rest(&self.device, margin)?;
                let end = Some(TwipsRest { at: bottom, rest });
                Some((bottom, CellRests { end, ..start.rests }))
            })
            .collect()
    }

    /// The rests that the text top of a cell, or of a merged region, aligned to `align` takes
    /// where it moves down by `shift` for its alignment, from its rests (`cell`) and its free
    /// room (`free`) before the move, below which the row's end, or the region's, has the
    /// rests `end`. The content keeps the rests that it had and takes those of the move
    /// ([`moved_rest`]), also where the moved text top is whole twips, and where the content
    /// moves only by the room that the rests leave below it, with no shift. `None` where a rest
    /// is not known, or where the content moves by none.
    fn moved_top(
        &self,
        align: Option<VerticalAlign>,
        (free, shift): (Length, Length),
        cell: &CellRests,
        end: Option<RowRests>,
    ) -> Option<MovedTop> {
        self.device.in_twip_parts(())?;
        let end = end?;
        let gap = end.twips + end.height - cell.bottom?;
        let rest = moved_rest(align, gap, (free, shift))?;
        if shift == Length::ZERO && rest <= 0 {
            return None;
        }
        Some(MovedTop {
            twips: cell.top,
            rest: cell.top_height + rest,
        })
    }

    /// Ends the page at `top`, above row `index`, which comes to the next page `via` a chain of
    /// kept rows or by itself, and starts the next page with the header rows and the content
    /// that the open regions carry, so that the row starts there. A recorded layout may stop
    /// the rows at the start of the page ([`Self::stops_at_row_start`]).
    pub(super) fn row_to_next_page(
        &mut self,
        shape: &mut Shape,
        (index, top): (usize, Length),
        merges: &mut Merges,
        via: RowVia,
    ) {
        if merges.part_ends_at(top + shape.foot_border(index.saturating_sub(1))) {
            return;
        }
        merges.start_flow_shift = Length::ZERO;
        // The row above, now the last on its page, draws the bottom border of its outer edge
        // below it, as the last row of the table does.
        if let Some(above) = index
            .checked_sub(1)
            .filter(|_| shape.grid.spacing().is_none())
        {
            self.page_foot_line(shape, above, top);
        } else if index == 0 {
            self.close_seam_page_foot(shape, top);
        }
        // Any open merged region that started on this page and ran below the bottom `top` of
        // this page's last row is re-cut at `top` so lines belonging to later rows move onto the
        // next page.
        let recut = self.recut_open_merges(shape, merges, top);
        // On a target that aligns a merged cell in its part on the page, the content of a
        // region that stays on this page takes its alignment in the region's rows here, above
        // the last row's bottom cell margin.
        if let Some(open) = decisions::page_part_merges(&self.context.quirks, &merges.open) {
            let pad = index
                .checked_sub(1)
                .and_then(|above| shape.slots(above).first())
                .map_or(Length::ZERO, |slot| slot.margins.bottom);
            for (idx, open) in open.iter().enumerate() {
                let is_recut = recut.contains(&idx);
                if open.items.is_empty() || (open.carried.is_some() && !is_recut) {
                    continue;
                }
                let bottom_limit = if is_recut { top } else { top - pad };
                let shift = align(open.align, bottom_limit - open.bottom);
                self.shift(open.items.clone(), self.device.snap(shift));
            }
        }
        self.close_page_part(shape, index, top);
        self.end_turned_regions(shape, merges, top);
        self.move_to(top);
        self.next_column();
        if self.stops_at_row_start(shape, (index, via), merges) {
            return;
        }
        self.start_row_part(shape, index, merges);
    }

    /// Closes the previous joined table's last row at `top` when row 0 of the next table breaks
    /// onto a new page right at the seam.
    fn close_seam_page_foot(&mut self, shape: &Shape, top: Length) {
        let Some(prev) = shape
            .grid
            .join
            .seam_for_page((self.output.pages.len(), self.column_index))
            .and_then(|seam| seam.last_row.as_ref())
        else {
            return;
        };
        let prev_shape = Shape::new_with_join(
            &prev.table,
            prev.style.clone(),
            &prev.column,
            &self.shape_context(),
            &prev.least,
            (*prev.join).clone(),
        );
        if prev_shape.grid.spacing().is_none() {
            self.page_foot_line(&prev_shape, prev.row_index, top);
        }
        self.close_page_part(&prev_shape, prev.row_index + 1, top);
    }

    /// Starts the part of `shape`'s table on the page or column that starts now with row
    /// `index`: the header rows, and the content that the open regions carry.
    pub(super) fn start_row_part(&mut self, shape: &mut Shape, index: usize, merges: &mut Merges) {
        let at_page_top = self.page_has_no_line();
        let cont_height = self.continuation_floating_height(shape, index, Length::ZERO);
        let dx = self
            .device
            .snap(self.realign_and_clear_continuation(shape, cont_height));
        self.headers(shape, index);
        // The content that the open regions carry goes on at the top of the row's part on the
        // new page.
        // The row and that content take the same top border, also when the content stands
        // on the page before the row. Below the header rows that repeat there, the row meets
        // the last of them.
        merges.page_start = match self.below_headers(shape, index) {
            Some(above) => Some((index, above)),
            None => {
                ((index > 0 || shape.grid.joined_above()) && at_page_top && self.page_is_empty())
                    .then_some((index, Above::Nothing))
            }
        };
        if index == 0 && shape.grid.joined_above() {
            merges.lines.clear();
        }
        let base = self.y + Shape::top_part(&shape.slots_at(index, self.page_edges(index, merges)));
        self.place_carried(merges, base, dx);
    }

    /// Draws the line below row `above` at `top`, where the row ends its table's part on a page
    /// or in a cell's part: the bottom border of the row's outer edge, as below the table's last
    /// row. The line that the row drew there below a cell with no cell below it in this row
    /// (`row_borders`) gives way to that line.
    pub(super) fn page_foot_line(&mut self, shape: &Shape, above: usize, top: Length) {
        for slot in shape.slots_at(above, PageEdges::default()).iter() {
            if slot.gaps.is_none() && shape.grid.open_below(above, slot) {
                self.take_back_bottom_line(slot, top);
            }
        }
        let foot = PageEdges {
            foot: true,
            ..PageEdges::default()
        };
        let slots = shape.slots_at(above, foot);
        self.foot_line(&slots, top, &shape.grid.table.part);
    }

    /// In a table with cell spacing, closes the part of the table that the page's foot ends at
    /// `top`, below the row before row `index`, with the line that the target draws there
    /// (`TableGrid::page_part_lines`), where it draws one.
    fn close_page_part(&mut self, shape: &Shape, index: usize, top: Length) {
        if let Some(above) = index.checked_sub(1)
            && let Some((_, Some(line))) = shape.grid.page_part_lines(above)
        {
            let slots = shape.slots(above);
            let closing = (None, OutlineEnd::Page(Some(line)));
            self.table_outline(
                shape,
                (above, slots),
                (top, top),
                closing,
                OutlinePart::Whole,
            );
        }
    }

    /// Where row `index` stands: below the header rows that repeat at the top of the page it
    /// moved to; at the top of a page, below no row of its table, when no line stands on the
    /// page yet, or when the row moved to a page where only the content that open regions
    /// carry stands above it; else below the row before it.
    pub(super) fn page_edges(&self, index: usize, merges: &Merges) -> PageEdges {
        let above = match merges.page_start {
            Some((row, above)) if row == index => above,
            _ if index > 0 && self.page_has_no_line() => Above::Nothing,
            _ => Above::Row,
        };
        PageEdges { above, foot: false }
    }

    /// What row `index`, or the part of it, meets at the top of a new page below the header
    /// rows that repeat there, when it meets the last of them (`RowBelowHeaders::LastHeader`):
    /// that header row, with the room that the document's mode gives the line drawn there.
    /// None when the table has no header rows above the row, or when the target's row meets
    /// the row before it there (`RowBelowHeaders::RowBefore`).
    pub(super) fn below_headers(&self, shape: &Shape, index: usize) -> Option<Above> {
        if !shape.grid.has_headers_above(index) {
            return None;
        }
        decisions::last_header_above(&self.context.quirks, || {
            Above::Headers(if self.settings.mode_rules.gives_header_line_room() {
                HeaderRoom::Line
            } else {
                HeaderRoom::RowBefore
            })
        })
    }

    /// What the part of the split row `index` meets on a later page below the header rows that
    /// repeat there: what a row that moves whole there meets ([`Self::below_headers`]), but with
    /// the room of the line of a row that starts a page in place of the room of the line between
    /// it and the row before it, where the target says so.
    pub(super) fn part_below_headers(&self, shape: &Shape, index: usize) -> Option<Above> {
        let above = self.below_headers(shape, index)?;
        if above != Above::Headers(HeaderRoom::RowBefore) {
            return Some(above);
        }
        Some(
            decisions::split_part_page_top(&self.context.quirks, || {
                Above::Headers(HeaderRoom::PageTop)
            })
            .unwrap_or(above),
        )
    }

    /// Whether the minimum height of a row, with its top at `top`, fits on the page. A row
    /// whose minimum height does not fit does not split there: it moves whole to the next
    /// page. At the top of a page the row has no other place, and it can split.
    pub(super) fn minimum_fits(&self, shape: &Shape, index: usize, top: Length) -> bool {
        let height = Self::minimum(shape, index);
        self.page_has_no_line() || top + height + shape.bottom_border(index) <= self.body_end()
    }

    /// The height that a row with a minimum height has without content: its top border, the
    /// minimum height and the cell margins. Zero for a row with another height rule.
    pub(super) fn minimum(shape: &Shape, index: usize) -> Length {
        let rule = shape.grid.table.rows.get(index).and_then(|row| row.height);
        let Some((height, HeightRule::AtLeast)) = rule else {
            return Length::ZERO;
        };
        let slots = shape.slots(index);
        let cells: Vec<(Length, Sides<Length>)> = slots
            .iter()
            .map(|slot| (Length::ZERO, slot.margins))
            .collect();
        least_row_height(Shape::top_part(slots), &cells, height)
    }

    /// Lays out the header rows at the top of a new page, above the row `index`, and returns
    /// their height. The rows warned where the table starts, so their repetition adds no
    /// warnings (**Warnings trial**). A cell merged over several header rows ends and aligns
    /// in the last of them, as it does where the table starts.
    pub(super) fn headers(&mut self, shape: &Shape, index: usize) -> Length {
        if !shape.grid.has_headers_above(index) {
            return Length::ZERO;
        }
        if shape.grid.join.suppress_own_headers {
            let Some(joined) = shape.grid.join.joined_headers.as_ref() else {
                return Length::ZERO;
            };
            return self.layout_without_warnings(|layout| {
                let header_shape = Shape::new_with_join(
                    &joined.table,
                    joined.style.clone(),
                    &joined.column,
                    &layout.shape_context(),
                    &joined.least,
                    (*joined.join).clone(),
                );
                let top = layout.y;
                let mut merges = Merges::default();
                for header in 0..joined.header_count {
                    let row_top = layout.y;
                    let height = layout.row_at(&header_shape, header, row_top, &mut merges, false);
                    layout.move_to(row_top + height);
                    // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
                    layout.carry_row_twips();
                }
                layout.y - top
            });
        }
        self.layout_without_warnings(|layout| {
            let top = layout.y;
            let mut merges = Merges::default();
            for header in 0..shape.grid.headers {
                let row_top = layout.y;
                let height = layout.row_at(shape, header, row_top, &mut merges, false);
                layout.move_to(row_top + height);
                // The rows that repeat carry the rests to the next row, as the other rows do.
                // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
                layout.carry_row_twips();
            }
            layout.y - top
        })
    }

    /// Lays out the cells of a row with its top at `top`, draws its borders and returns its
    /// height. The top border comes first. Below it, the row is as tall as its tallest cell,
    /// within the limits of the row height rule. A cell that is not at the top of its column
    /// moves down for its vertical alignment, and is then laid out again. `moved_on` says that
    /// the cell that holds the table, in a row that splits, has moved on to a later part.
    pub(super) fn row_at(
        &mut self,
        shape: &Shape,
        index: usize,
        top: Length,
        merges: &mut Merges,
        moved_on: bool,
    ) -> Length {
        let edges = self.page_edges(index, merges);
        let slots = shape.slots_at(index, edges);
        let border = Shape::top_part(&slots);
        let inner = top + border;
        let (top_rests, outer) = self.start_row_twips(top, border);
        let row_top = RowTop {
            at: top,
            rest: top_rests.map(|rests| rests.twips),
        };
        let mark = self.row_mark();
        let row_rests = self.table_twips.row;
        // The content of a merged region breaks at the page's foot as the lines of a row do,
        // and the lines below it go on on the next page.
        let carry = (merges.paginate && self.fragment.is_none()).then(|| {
            (
                self.body_end() - shape.bottom_border(index),
                self.next_area_top(),
            )
        });
        // A cell that moves for its vertical alignment is laid out again, which gives its
        // warnings again.
        let trial = self.output.start_trial();
        let mut row_contents = self.contents(&slots, inner, &[], (carry, moved_on));
        let mut regions = Regions::default();
        let cells: Vec<(Length, Sides<Length>)> = slots
            .iter()
            .enumerate()
            .zip(&row_contents.laid)
            .map(|(slot, &(_, bottom))| {
                let needed = merges.needed(slot, bottom - inner, inner, &mut regions);
                (needed, slot.1.margins)
            })
            .collect();
        let rule = shape.grid.table.rows.get(index).and_then(|row| row.height);
        let height = row_height(border, &cells, rule, &self.context.quirks);
        let outside = outside_rule(border, &cells, rule, &self.context.quirks);
        // The rests at the bottom of each cell's content, and of each region's that ends here.
        let ends: Vec<(Length, CellRests)> = (row_contents.laid.iter())
            .map(|(_, bottom)| *bottom)
            .zip(row_contents.rests.iter().copied())
            .chain(self.region_ends(&slots, &regions.closed))
            .collect();
        let end = self.row_end_rest((top_rests, border), &cells, &ends, (rule, top + height));
        let moves = self.moves(
            &slots,
            (&row_contents.align, &row_contents.rests),
            (top + height, end),
        );
        let shifted =
            (moves.iter()).any(|(shift, moved)| *shift != Length::ZERO || moved.is_some());
        self.output.end_trial(trial, !shifted);
        if shifted {
            self.back_to_row_mark(&mark);
            row_contents = self.contents(&slots, inner, &moves, (carry, moved_on));
        }
        self.turned_contents(&slots, (inner, top + height));
        self.turned_regions(shape, merges, &regions.closed, top + height);
        // The fills of the cells lie under their content and their borders, below the line
        // that the row above draws at the top of the row. A cell that continues a merged
        // region has no line at its top: its fill starts at the top of the row and lies under
        // the region's content, which the region's first cell holds.
        let device = self.device;
        let (fills, under) = cell_fills(
            (&slots, &self.context.quirks, |place| device.snap(place)),
            (top, inner, top + height),
            &row_contents.line_fills,
        );
        // While a row splits, the items of the next page take the place of this page's, and
        // the cells of the split row get no fill: their fills entries are not among them.
        self.put_cell_fills(&row_contents.own, fills);
        self.fill_under_regions(under, (merges, &regions));
        self.open_started_regions(
            (&slots, index, row_top, inner),
            &mut row_contents,
            regions.started,
            carry.map(|(_, base)| base),
            merges,
        );
        let laid = std::mem::take(&mut row_contents.laid);
        self.align_closed_regions(
            shape,
            merges,
            &regions.closed,
            (top + height, end, moved_on),
        );
        // The lines of each cell that the row holds whole, and of each region that it ends,
        // stand where they stay: they take their cell's frame.
        self.frame_cells(&slots, &row_contents.records, (top, top + height, outside));
        self.frame_regions(&regions.closed, index, (top + height, outside));
        let place = RowPlace {
            index,
            edges,
            top: row_top,
            inner,
            bottom: top + height,
            outside_rule: outside,
            rests: row_rests,
        };
        let bottoms = self.row_lines(shape, (&place, &slots), merges, end);
        // Each cell cuts what it draws at its clip, on a target that does.
        self.clip_row(
            (shape, index),
            (&slots, &laid),
            (row_top, inner, top + height),
            &regions.closed,
        );
        if self.cell_slots_on() {
            self.note_row_cell_slots(shape, &place, (&slots, &moves), &mut row_contents, laid);
        }
        self.end_row_twips(outer, end.filter(|_| bottoms == Length::ZERO));
        height + bottoms
    }

    /// Draws the lines of the row at `place`, whose cells are `slots`, with the rests `end` at
    /// its end: the table's outline beside the row, the row's borders, cut where the lines of
    /// the cells meet the lines of the row above, which `merges` holds, and the top bands of
    /// its filled cells. Returns the height of the cells' bottom lines and of the spacing below
    /// them, which cell spacing adds to the row.
    fn row_lines(
        &mut self,
        shape: &Shape,
        (place, slots): (&RowPlace, &[Slot]),
        merges: &mut Merges,
        end: Option<RowRests>,
    ) -> Length {
        let (index, top, bottom) = (place.index, place.top.at, place.bottom);
        // With cell spacing, the row also holds its cells' bottom lines and the spacing below
        // them; the table's own lines beside the row's top may come before the cells' lines.
        let bottoms = Shape::bottoms(slots);
        let opening = shape.grid.opening_line(index, place.edges.above);
        let outline = (top, bottom + bottoms);
        let closing = (opening, OutlineEnd::of_row(shape, index));
        let (head, rest) = OutlinePart::around_cells(&self.context.quirks);
        if let Some(head) = head {
            self.table_outline(shape, (index, slots), outline, closing, head);
        }
        let spaced_seam =
            index == 0 && place.edges.above == Above::Row && shape.grid.spacing().is_some();
        if spaced_seam
            && let Some(prev) = shape
                .grid
                .join
                .seam
                .as_ref()
                .and_then(|seam| seam.last_row.as_ref())
        {
            self.seam_prev_bottoms(prev, slots, top, true);
        }
        let lines_from = self.items.len();
        // The bottom lines below the row round a half dot by the rests at its end.
        self.table_twips.row_end = end.filter(|_| slots.iter().all(|slot| slot.gaps.is_none()));
        self.row_borders(shape, index, slots, (place.top, bottom));
        if index == 0
            && place.edges.above == Above::Row
            && shape.grid.spacing().is_none()
            && let Some(prev) = shape
                .grid
                .join
                .seam
                .as_ref()
                .and_then(|seam| seam.last_row.as_ref())
        {
            self.seam_prev_bottoms(prev, slots, top, false);
        }
        // The lines of the cells meet at junctions, unless cell spacing gives each cell a box
        // of its own.
        let above = std::mem::take(&mut merges.lines);
        let row = RowLines {
            above: &above,
            band: Some(self.top_line_dot(place.top, place.inner - top)),
            foot: false,
            first: (index == 0 && !shape.grid.joined_above())
                || place.edges.above == Above::Nothing,
        };
        let part = &shape.grid.table.part;
        merges.lines = self.cut_at_junctions(lines_from, row, slots, part);
        // Word paints each filled cell's top margin again after the row's borders.
        self.top_bands(slots, (place.top, place.inner), lines_from);
        self.table_outline(shape, (index, slots), outline, closing, rest);
        bottoms
    }

    /// Notes the slot of each cell of the row at `place`, whose cells `slots` moved by `moves`
    /// for their vertical alignment, from the content that the row laid out in them
    /// (`contents`, whose list counters it takes) and its entries and bottoms (`laid`)
    /// ([`Self::note_cell_slot`]).
    fn note_row_cell_slots(
        &mut self,
        shape: &Shape,
        place: &RowPlace,
        (slots, moves): (&[Slot], &[(Length, Option<MovedTop>)]),
        contents: &mut RowContents,
        laid: Vec<(Range<usize>, Length)>,
    ) {
        let counters = std::mem::take(&mut contents.counters);
        let cells = slots.iter().zip(laid).zip(counters).enumerate();
        for (i, ((slot, (items, bottom)), numbering)) in cells {
            let (Some((lines, notes)), Some(&align), Some(rests), Some(fills)) = (
                contents.records.get(i),
                contents.align.get(i),
                contents.rests.get(i),
                contents.line_fills.get(i),
            ) else {
                continue;
            };
            let cell = RowCell {
                slot,
                index: i,
                items,
                lines: lines.clone(),
                gives: (CellBottom { row: bottom, align }, *rests, fills),
                notes: *notes,
                shift: moves.get(i).copied().unwrap_or((Length::ZERO, None)),
                numbering,
            };
            self.note_cell_slot(shape, place, cell);
        }
    }

    /// Re-cuts open vertically merged regions that started on this page and overflowed below `top`
    /// (the bottom of this page's last fitted row), returning the indices in `merges.open` that
    /// were re-cut.
    fn recut_open_merges(&mut self, shape: &Shape, merges: &mut Merges, top: Length) -> Vec<usize> {
        let page = self.output.pages.len();
        let mut recut = Vec::new();
        for idx in 0..merges.open.len() {
            if self.recut_one_open_merge(shape, merges, idx, page, top) {
                recut.push(idx);
            }
        }
        recut
    }

    fn recut_one_open_merge(
        &mut self,
        shape: &Shape,
        merges: &mut Merges,
        idx: usize,
        page: usize,
        top: Length,
    ) -> bool {
        let Some(open) = merges.open.get(idx) else {
            return false;
        };
        let Some(start) = open
            .start
            .clone()
            .filter(|s| s.pages == page && !s.has_notes)
        else {
            return false;
        };
        let Some(base) = start.base else {
            return false;
        };
        if open.carried.as_ref().is_some_and(|c| !c.notes.is_empty()) {
            return false;
        }
        let slots = shape.slots_at(start.row, self.page_edges(start.row, merges));
        let Some(slot) = slots.iter().find(|slot| slot.first == open.first) else {
            return false;
        };
        let text_bottom = if open.carried.is_some() {
            open.bottom - slot.margins.bottom
        } else {
            open.bottom
        };
        if text_bottom <= top {
            return false;
        }
        let old_items = open.items.clone();
        self.items.clear_range(old_items);
        self.drain_region_records(merges, &start.records);
        let (y, column, previous, table_twips) = (
            self.y,
            self.column.clone(),
            self.previous.clone(),
            std::mem::take(&mut self.table_twips),
        );
        let new_items_start = self.items.len();
        let new_records_start = self.output.placed.len();
        let (new_bottom, new_carried) = self.layout_without_warnings(|layout| {
            layout.recut_region_content(slot, start.top, (top, base))
        });
        let new_items = new_items_start..self.items.len();
        let new_records = new_records_start..self.output.placed.len();
        (self.y, self.column, self.previous, self.table_twips) = (y, column, previous, table_twips);
        if let Some(open) = merges.open.get_mut(idx) {
            open.items = new_items;
            open.bottom = new_bottom.row;
            open.align_bottom = new_bottom.align;
            open.carried = new_carried;
            // The content laid out again starts its rests anew, so its move takes none.
            open.start = Some(RegionStart {
                records: new_records,
                rests: CellRests::default(),
                ..start
            });
        }
        true
    }

    /// Removes `records` from `self.output.placed` and shifts subsequent record ranges stored on
    /// `merges.open` so their indices stay valid.
    fn drain_region_records(&mut self, merges: &mut Merges, records: &Range<usize>) {
        if records.is_empty() || records.end > self.output.placed.len() {
            return;
        }
        let removed = records.len();
        self.output.placed.drain(records.clone());
        let shift = |r: &mut Range<usize>| {
            if r.start >= records.end {
                r.start -= removed;
                r.end -= removed;
            }
        };
        for open in &mut merges.open {
            if let Some(start) = open.start.as_mut() {
                shift(&mut start.records);
            }
            if let Some(carried) = open.carried.as_mut() {
                shift(&mut carried.records);
            }
        }
    }

    /// Opens each merged region that row `index` started in `merges.open`.
    fn open_started_regions(
        &self,
        (slots, index, row_top, inner): (&[Slot], usize, RowTop, Length),
        contents: &mut RowContents,
        started: Vec<(usize, Length)>,
        base: Option<Length>,
        merges: &mut Merges,
    ) {
        for (i, bottom) in started {
            if let (Some(slot), Some((items, _))) = (slots.get(i), contents.laid.get(i)) {
                let (records, has_notes) =
                    contents.records.get(i).cloned().unwrap_or((0..0, false));
                merges.open.push(Open {
                    first: slot.first,
                    bottom,
                    align_bottom: contents.align.get(i).copied().unwrap_or(bottom),
                    items: items.clone(),
                    align: slot.align(),
                    carried: contents.carried.get_mut(i).and_then(Option::take),
                    fills: contents.fills.get(i).copied().flatten(),
                    clip: self.region_clip(slot, (row_top, inner)),
                    turned: (!slot.upright()).then_some((index, inner)),
                    start: slot.upright().then_some(RegionStart {
                        row: index,
                        row_top: row_top.at,
                        sides: (slot.left, slot.right),
                        top: inner,
                        pages: self.output.pages.len(),
                        records,
                        base,
                        has_notes,
                        rests: contents.rests.get(i).copied().unwrap_or_default(),
                    }),
                });
            }
        }
    }

    /// Draws the borders of the cells of row `index` from `top` to `bottom`. A cell with no
    /// cell below it draws its bottom border where the next row starts, because no top border
    /// of that row lies there.
    fn row_borders(
        &mut self,
        shape: &Shape,
        index: usize,
        slots: &[Slot],
        (top, bottom): (RowTop, Length),
    ) {
        let last = index + 1 == shape.grid.table.rows.len() && !shape.grid.continues_after();
        for slot in slots {
            self.cell_borders(slot, (top, bottom), last);
            if !last && slot.gaps.is_none() && shape.grid.open_below(index, slot) {
                self.inner_bottom_line(slot, bottom);
            }
        }
    }

    /// Draws the bottom borders of cells in the previous unspaced joined table's last row when
    /// the current table has cell spacing or leaves those cells uncovered.
    fn seam_prev_bottoms(
        &mut self,
        prev: &super::join::SeamLastRow,
        slots: &[Slot],
        top: Length,
        all: bool,
    ) {
        let prev_shape = Shape::new_with_join(
            &prev.table,
            prev.style.clone(),
            &prev.column,
            &self.shape_context(),
            &prev.least,
            (*prev.join).clone(),
        );
        if prev_shape.grid.spacing().is_some() {
            return;
        }
        for prev_slot in prev_shape
            .slots_at(prev.row_index, PageEdges::default())
            .iter()
        {
            if all {
                self.inner_bottom_line(prev_slot, top);
                continue;
            }
            let (pl, pr) = (
                prev_slot.left.min(prev_slot.right),
                prev_slot.left.max(prev_slot.right),
            );
            let uncovered = uncovered_intervals((pl, pr), slots);
            if matches!(uncovered.as_slice(), &[only] if only == (pl, pr)) {
                self.inner_bottom_line(prev_slot, top);
            } else {
                for (ul, ur) in uncovered {
                    self.inner_bottom_span(prev_slot, ul, ur, top);
                }
            }
        }
    }

    /// Lays out the text of each region of turned text of `regions` over the region, from the
    /// top of the region's first row to `bottom` ([`Self::turned_content`]).
    /// Moves the content of each merged region that ends in the row whose bottom is `bottom`,
    /// with the rests `end`, for its alignment, and notes each move, which a trial of the row
    /// takes back.
    fn align_closed_regions(
        &mut self,
        shape: &Shape,
        merges: &mut Merges,
        closed: &[Open],
        (bottom, end, moved_on): (Length, Option<RowRests>, bool),
    ) {
        merges.aligned.clear();
        for open in closed {
            let free = bottom - open.align_bottom;
            let shift = align(open.align, free);
            let moved = open
                .start
                .as_ref()
                .and_then(|start| self.moved_top(open.align, (free, shift), &start.rests, end));
            for (items, dy) in self.region_moves(shape, merges, open, (shift, moved, moved_on)) {
                self.shift(items.clone(), dy);
                merges.aligned.push((items, dy));
            }
        }
    }

    /// How the items of a merged region that ends move for its alignment, `shift` down from
    /// its top: as one block by the shift rounded to the dot, or, on a target whose profile
    /// names `MergedCellLines::FromAlignedTop`, each item to its place in a trial layout of
    /// the content from the exact aligned top, whose text top takes the rests `aligned_top` of
    /// the move where they are known. The trial counts only when it gives as many items as the
    /// region holds, each within a dot of the block's move.
    fn region_moves(
        &mut self,
        shape: &Shape,
        merges: &Merges,
        open: &Open,
        (shift, aligned_top, moved_on): (Length, Option<MovedTop>, bool),
    ) -> Vec<(Range<usize>, Length)> {
        let block = self.device.snap(shift);
        let whole = vec![(open.items.clone(), block)];
        if decisions::lines_from_aligned_top(&self.context.quirks, open).is_none()
            || (shift == Length::ZERO && aligned_top.is_none())
            || open.carried.is_some()
        {
            return whole;
        }
        let Some(start) = open
            .start
            .as_ref()
            .filter(|start| start.pages == self.output.pages.len())
        else {
            return whole;
        };
        let slots = shape.slots_at(start.row, self.page_edges(start.row, merges));
        let Some(slot) = slots.iter().find(|slot| slot.first == open.first) else {
            return whole;
        };
        let (mark, trial) = (self.row_mark(), self.output.start_trial());
        let (y, column, previous) = (self.y, self.column.clone(), self.previous.clone());
        let table_twips = self.table_twips;
        self.table_twips.moved = aligned_top;
        let from = self.items.len();
        self.content(slot, start.top + shift, moved_on);
        self.table_twips = table_twips;
        let laid: Vec<Option<Length>> = self
            .items
            .placed(from..self.items.len())
            .map(|(_, item)| item.first_place().map(|place| place.y))
            .collect();
        self.back_to_row_mark(&mark);
        self.output.end_trial(trial, false);
        (self.y, self.column, self.previous) = (y, column, previous);
        let held: Vec<(usize, Option<Length>)> = self
            .items
            .placed(open.items.clone())
            .map(|(at, item)| (at, item.first_place().map(|place| place.y)))
            .collect();
        if laid.len() != held.len() {
            return whole;
        }
        let dot = self.device.dots(1);
        let mut moves: Vec<(Range<usize>, Length)> = Vec::new();
        for (new, &(at, old)) in laid.iter().zip(&held) {
            let dy = match (new, old) {
                (Some(new), Some(old)) => *new - old,
                _ => block,
            };
            if (dy - block).units().abs() > dot.units() {
                return whole;
            }
            // A move takes whole entries: the items of one entry move as one, and the places
            // before an item that paint nothing go with its move.
            let from = match moves.last_mut() {
                Some((range, last)) if *last == dy => {
                    range.end = at + 1;
                    continue;
                }
                Some((range, _)) if range.end > at => return whole,
                Some((range, _)) => range.end,
                None => open.items.start,
            };
            moves.push((from..at + 1, dy));
        }
        if let Some((range, _)) = moves.last_mut() {
            range.end = range.end.max(open.items.end);
        }
        moves
    }

    fn turned_regions(&mut self, shape: &Shape, merges: &Merges, regions: &[Open], bottom: Length) {
        for open in regions {
            let Some((row, top)) = open.turned else {
                continue;
            };
            let slots = shape.slots_at(row, self.page_edges(row, merges));
            if let Some(slot) = slots.iter().find(|slot| slot.first == open.first) {
                self.turned_content(slot, (top, bottom));
            }
        }
    }

    /// Lays out the text of the regions of turned text that a page break ended
    /// ([`Merges::cut_turned`]) over their part on the page, which ends at `bottom`.
    pub(super) fn end_turned_regions(
        &mut self,
        shape: &Shape,
        merges: &mut Merges,
        bottom: Length,
    ) {
        let cut = std::mem::take(&mut merges.cut);
        self.turned_regions(shape, merges, &cut, bottom);
    }

    /// Lays out the content of each cell of a row, moved down by its shift, and returns the
    /// items and the bottom of each on this page. With `carry`, the lowest bottom of a line on
    /// the page and the top of the next page, the first cell of a merged region keeps its
    /// lines down to that bottom on this page, and the part of its content that goes on on
    /// the next page comes back too. `moved_on` is as for [`Self::row_at`].
    fn contents(
        &mut self,
        slots: &[Slot],
        inner: Length,
        shifts: &[(Length, Option<MovedTop>)],
        (carry, moved_on): (Option<(Length, Length)>, bool),
    ) -> RowContents {
        let mut contents = RowContents {
            laid: Vec::new(),
            line_fills: Vec::new(),
            align: Vec::new(),
            carried: Vec::new(),
            own: Vec::new(),
            fills: Vec::new(),
            rests: Vec::new(),
            records: Vec::new(),
            counters: Vec::new(),
        };
        let noted = self.cell_slots_on();
        for (i, slot) in slots.iter().enumerate() {
            // Each cell keeps a fills entry before its content, for the fills that the target
            // paints there ([`Self::put_cell_fills`]), and a cell that a merged region may go
            // on below keeps one after it, for the fills of the region's later cells.
            contents.own.push(self.items.open_fills());
            contents
                .fills
                .push(slot.merged_below.then(|| self.items.open_fills()));
            let before = noted.then(|| self.numbering.counters().clone());
            let (shift, moved) = shifts.get(i).copied().unwrap_or((Length::ZERO, None));
            let laid = self.cell_content(slot, (inner + shift, moved), (carry, moved_on));
            contents.counters.push(
                before
                    .filter(|before| before != self.numbering.counters())
                    .map(|before| Box::new((before, self.numbering.counters().clone()))),
            );
            contents.rests.push(laid.rests);
            contents.laid.push((laid.items, laid.bottom.row));
            contents.records.push((laid.lines, laid.notes));
            contents.line_fills.push(laid.line_fills);
            contents.align.push(laid.bottom.align);
            contents.carried.push(laid.carried);
        }
        contents
    }

    /// Lays out the content of the cell `slot` with its top at `top`, below which its top
    /// margin lies, where its vertical alignment moved it `moved`, as [`Self::contents`] does
    /// for each cell of a row: with `carry`, the first cell of a merged region keeps its lines
    /// down to the lowest bottom on this page.
    pub(super) fn cell_content(
        &mut self,
        slot: &Slot,
        (top, moved): (Length, Option<MovedTop>),
        (carry, moved_on): (Option<(Length, Length)>, bool),
    ) -> LaidCell {
        let start = self.items.len();
        let lines = self.output.placed.len();
        let notes_before = self.notes_height();
        let starts_region = slot.merged_below && !slot.merged_above() && slot.upright();
        self.table_twips.cell = CellRests::default();
        self.table_twips.moved = moved;
        let (bottom, carried) = match carry.filter(|_| starts_region) {
            Some(limits) => self.region_content(slot, top, limits, moved_on),
            None => (self.content(slot, top, moved_on), None),
        };
        self.table_twips.moved = None;
        let cell = std::mem::take(&mut self.table_twips.cell);
        LaidCell {
            items: start..self.items.len(),
            bottom,
            rests: CellRests {
                end: cell.end.filter(|end| end.at == bottom.row),
                ..cell
            },
            lines: lines..self.output.placed.len(),
            notes: self.notes_height() != notes_before,
            // The lines of a merged region that go on to a later page wait for it.
            line_fills: self.line_fills(slot, lines, stays_here),
            carried,
        }
    }

    /// Lays out the content of a cell below `top` and its top margin, and returns its row-height
    /// bottom (including wrapping floating drawings, excluding `wp:wrapNone`) and its alignment
    /// bottom (including `wp:wrapNone` drawings in centered or bottom-aligned cells). A cell that
    /// continues a merged region above it shows nothing. `moved_on` says that the cell that holds
    /// the cell's table, in a row that splits, has moved on to a later part.
    pub(super) fn content(&mut self, slot: &Slot, top: Length, moved_on: bool) -> CellBottom {
        // A turned cell's text adds nothing to the row's height; it follows once the row has
        // its height, or once the region that it starts has its height.
        if slot.merged_above() || !slot.upright() {
            let empty = top + slot.margins.top + slot.margins.bottom;
            return CellBottom {
                row: empty,
                align: empty,
            };
        }
        let origin = self.column.origin;
        let outer_column = std::mem::replace(&mut self.column, slot.column(&self.context.quirks));
        self.column.origin = origin;
        let carried = self
            .table_twips
            .row
            .filter(|row| row.at == top)
            .zip(twips_rest(&self.device, slot.margins.top))
            .map(|(row, own)| (row.twips + own, row.height));
        let moved = self.table_twips.moved.take();
        self.move_to(top + slot.margins.top);
        // The cell's text top carries the rest of the row's top with its top margin's. Where
        // that rest is not known, the cell's text top, a length of whole twips from the page's
        // top, starts the cursor's twips rest, as the body's top does. A text top that the
        // cell's vertical alignment moved keeps the rests that it had before the move, with
        // the height rest of the move.
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        match (moved, carried) {
            (Some(moved), _) => {
                self.set_twips(moved.twips);
                self.y_rest = moved.rest;
            }
            (None, Some((twips, height))) => {
                self.set_twips(Some(twips));
                self.y_rest = height;
            }
            (None, None) => self.start_twips(top + slot.margins.top),
        }
        let (top_rest, top_height) = (self.twips_here(), self.y_rest);
        // The single lines of a cell whose rest the row carries round their box tops with it.
        let outer_carried = std::mem::replace(
            &mut self.table_twips.carried,
            carried.is_some() || moved.is_some(),
        );
        self.previous = None;
        let (items, lines, page) = (
            self.items.len(),
            self.output.placed.len(),
            self.output.pages.len(),
        );
        // The text of a cell keeps out of the floating tables and the wraps of the drawings of
        // that cell only, and below the bands that intrude into the cell horizontally.
        let outer = self.swap_cell_state(self.cell_state(slot, top, moved_on));
        let first_top = self.y;
        // A cell that hides its end-of-cell mark leaves out an empty unnumbered last paragraph.
        self.cell_blocks(self.cell_shown_blocks(slot.cell), page);
        // A deleted cell shows a balloon beside its first line.
        if let Some(deletion) = &slot.cell.deletion {
            self.note_deleted_cell(deletion, (page, first_top, lines));
        }
        // Automatic space after the last paragraph adds nothing to the cell, but where the
        // paragraph keeps it there.
        // Contextual spacing compares the cell's last paragraph against the next paragraph in
        // document stream order: the first paragraph of the next cell in the same row, or the
        // row-end mark (the default paragraph style) after the last cell of the row.
        let previous = self.previous.take();
        let next_style = self.cell_next_style(slot);
        let after = previous
            .filter(|p| p.keeps_after_at_cell_end(&self.context.quirks))
            .filter(|p| !p.drops_after_before(next_style))
            .map_or(Length::ZERO, |p| p.after);
        self.end_cell_lines(slot, lines, after);
        // Drawings that wrap text extend the row height; in a cell aligned to the center or
        // bottom, `wp:wrapNone` drawings also count in the extent used for vertical alignment
        // without growing the row height.
        let own = self.swap_cell_state(outer);
        let every = matches!(
            slot.align(),
            Some(VerticalAlign::Center | VerticalAlign::Bottom)
        );
        let content = self.y + after;
        let row_floor = own.floor.and_then(|floor| floor.reach(false));
        let align_floor = own.floor.and_then(|floor| floor.reach(every));
        // A cell continuing into the row below defers its bottom margin to the closing row.
        let bottom_margin = cell_bottom_margin(slot);
        let row_bottom = row_floor.map_or(content, |floor| content.max(floor)) + bottom_margin;
        let align_bottom = align_floor.map_or(content, |floor| content.max(floor)) + bottom_margin;
        // The cell's bottom carries the rest of its last line with the space after kept there
        // and its bottom margin, where the content sets it.
        let sets = row_floor.is_none_or(|floor| floor <= content);
        let align_sets = align_floor.is_none_or(|floor| floor <= content);
        let end = self
            .twips_here()
            .filter(|_| sets)
            .zip(twips_rest(&self.device, after))
            .zip(twips_rest(&self.device, bottom_margin))
            .map(|((above, after), margin)| TwipsRest {
                at: row_bottom,
                rest: above + after + margin,
            });
        // A target may leave out a cell that lies wholly outside the page, such as one beyond
        // its right edge in a table wider than the page. The cell keeps its place and its
        // height in the row.
        let page_size = (self.section.width, self.section.height);
        let bounds = Edges {
            left: slot.left,
            top,
            right: slot.right,
            bottom: row_bottom,
        };
        let whole = self.output.pages.len() == page && self.fragment.is_none();
        if whole && !self.device.draws_object(bounds, page_size) {
            self.items.cut(items);
            self.output.placed.truncate(lines);
        }
        self.table_twips.cell = CellRests {
            end,
            top: top_rest,
            top_height,
            end_height: sets.then_some(self.y_rest),
            bottom: align_sets.then(|| self.y_rest + end.map_or(0, |end| end.rest)),
        };
        self.table_twips.carried = outer_carried;
        self.column = outer_column;
        CellBottom {
            row: row_bottom,
            align: align_bottom,
        }
    }

    /// Blocks of `cell` that take room in the row: like [`crate::table::Cell::shown_blocks`],
    /// except a trailing empty paragraph with resolved list numbering (`numId != 0`, direct or
    /// style-inherited) stays visible under `w:hideMark` so its label, line height, and list
    /// counter remain active. A trailing empty paragraph directly after a nested table still
    /// collapses.
    pub(super) fn cell_shown_blocks<'c>(&self, cell: &'c crate::table::Cell) -> &'c [Block] {
        let shown = cell.shown_blocks();
        if shown.len() == cell.blocks.len() || matches!(shown.last(), Some(Block::Table(_))) {
            return shown;
        }
        if let Some(Block::Paragraph(last)) = cell.blocks.last()
            && self.paragraph_has_list_level(last)
        {
            return &cell.blocks;
        }
        shown
    }

    /// Whether `paragraph` resolves to a list level (direct or style-inherited `w:numPr` whose
    /// `numId != 0` matches a level in `numbering.xml`), without advancing any list counters.
    fn paragraph_has_list_level(&self, paragraph: &crate::body::Paragraph) -> bool {
        let (mut props, _) = self.styles.paragraph(
            paragraph.props.style.as_deref(),
            self.column.cell.as_deref(),
        );
        props.apply(&paragraph.props);
        let list = props.numbering.and_then(crate::props::ListRef::id);
        let ilvl = props
            .numbering_level
            .unwrap_or(crate::props::ListLevel::FIRST)
            .index();
        list.zip(ilvl)
            .and_then(|(num_id, ilvl)| self.numbering.level(num_id, ilvl))
            .is_some()
    }

    /// The outer `wrapTopAndBottom` / `notBeside` bands that overlap `slot` horizontally.
    /// Cells of a floating table ignore outer bands from outside the table.
    pub(super) fn cell_bands(&self, slot: &Slot) -> Vec<crate::layout::Band> {
        if slot.floating {
            return Vec::new();
        }
        self.bands
            .iter()
            .copied()
            .filter(|b| b.right > slot.left && b.left < slot.right)
            .collect()
    }

    /// The place of `slot` in the table being laid out, which the records of its lines carry.
    pub(super) const fn cell_place(&self, slot: &Slot) -> crate::layout::CellPlace {
        crate::layout::CellPlace {
            table: self.table_number,
            row: slot.row + 1,
            column: slot.first + 1,
        }
    }

    /// Gives the record of the last line of `slot`, placed from the line `from` on, the space
    /// after that stays at the cell's end, `after`, where the cell ends with a line of its own:
    /// the cell's end removes an automatic space after that the reading drops there.
    fn end_cell_lines(&mut self, slot: &Slot, from: usize, after: Length) {
        let place = self.cell_place(slot);
        if let Some(line) = self
            .output
            .placed
            .get_mut(from..)
            .and_then(<[PlacedLine]>::last_mut)
            .filter(|line| line.cell == Some(place))
        {
            line.after = after;
        }
    }

    /// Builds the fresh [`CellState`] for laying out `slot` at `top`.
    fn cell_state(&self, slot: &Slot, top: Length, moved_on: bool) -> CellState {
        CellState {
            floor: Some(CellFloor::Clear),
            top: Some(top + slot.margins.top),
            sides: Some(inner_sides(slot)),
            place: Some(self.cell_place(slot)),
            prev_style: self.cell_prev_style(slot),
            start: crate::layout::CellStart::Top,
            floatings: 0,
            upward_earlier: Vec::new(),
            upward_found: Vec::new(),
            squares: Vec::new(),
            bands: self.cell_bands(slot),
            carried: moved_on || self.cell_carried,
            joined_table_chain: None,
        }
    }

    /// Lays out `shown` in the current table cell, running a second pass when a wrapped
    /// paragraph- or line-anchored drawing reaches above its anchor so earlier paragraphs in the
    /// cell wrap around it.
    fn cell_blocks(&mut self, shown: &[Block], page: usize) {
        let cell_mark =
            (self.fragment.is_none() && blocks_have_floating(shown)).then(|| self.mark());
        self.blocks(shown);
        let Some(mark) = cell_mark else {
            return;
        };
        if self.cell_upward_found.is_empty() || self.output.pages.len() != page {
            return;
        }
        let upward = std::mem::take(&mut self.cell_upward_found);
        self.rewind(&mark);
        self.cell_floor = Some(CellFloor::Clear);
        self.cell_floatings = 0;
        for u in &upward {
            match &u.wrap {
                crate::layout::UpwardShape::Band(b) => self.bands.push(*b),
                crate::layout::UpwardShape::Square(s) => self.squares.push(s.clone()),
            }
        }
        self.cell_upward_earlier = upward;
        self.clear_joined_table_chain();
        self.blocks(shown);
    }

    /// The effective paragraph style ID of the paragraph immediately before `slot` in document
    /// stream order: the previous cell's last paragraph in the same row, the paragraph before the
    /// table for the first cell of row 0, or the previous row's end-of-row mark (the default
    /// paragraph style) for the first cell of later rows.
    pub(super) fn cell_prev_style(&self, slot: &Slot) -> Option<String> {
        if let Some(prev) = slot.prev_cell {
            return last_paragraph_style(&prev.blocks, self.styles).map(str::to_owned);
        }
        if slot.row == 0 {
            self.table_prev_style
                .clone()
                .or_else(|| self.styles.default_paragraph_style().map(str::to_owned))
        } else {
            self.styles.default_paragraph_style().map(str::to_owned)
        }
    }

    /// The effective paragraph style ID of the paragraph immediately after `slot` in document
    /// stream order: the first paragraph of the next cell in the same row, or the row-end mark
    /// (the default paragraph style) after the row's last cell.
    pub(super) fn cell_next_style<'s>(&'s self, slot: &Slot<'s>) -> Option<&'s str> {
        slot.next_cell.map_or_else(
            || self.styles.default_paragraph_style(),
            |next| first_paragraph_style(&next.blocks, self.styles),
        )
    }

    /// Puts `state` in the place of the state that a table cell starts afresh, and gives the
    /// state that was there.
    fn swap_cell_state(&mut self, state: CellState) -> CellState {
        CellState {
            floor: std::mem::replace(&mut self.cell_floor, state.floor),
            top: std::mem::replace(&mut self.cell_top, state.top),
            sides: std::mem::replace(&mut self.cell_sides, state.sides),
            place: std::mem::replace(&mut self.cell_place, state.place),
            prev_style: std::mem::replace(&mut self.cell_prev_style, state.prev_style),
            start: std::mem::replace(&mut self.cell_start, state.start),
            floatings: std::mem::replace(&mut self.cell_floatings, state.floatings),
            upward_earlier: std::mem::replace(&mut self.cell_upward_earlier, state.upward_earlier),
            upward_found: std::mem::replace(&mut self.cell_upward_found, state.upward_found),
            squares: std::mem::replace(&mut self.squares, state.squares),
            bands: std::mem::replace(&mut self.bands, state.bands),
            carried: std::mem::replace(&mut self.cell_carried, state.carried),
            joined_table_chain: std::mem::replace(
                &mut self.joined_table_chain,
                state.joined_table_chain,
            ),
        }
    }

    /// The second fills of the filled cell `slot` over each of its own text lines on this
    /// page, from the placed line `from` on, of those that `keep` keeps by their index and
    /// record, where the target draws them ([`decisions::cell_line_fills`]): across between the
    /// cell's margins on whole dots ([`Slot::line_fill`]), and down from the top of the space
    /// before that the line holds to the bottom of the space after below it, each on its nearest
    /// device dot. The lines of a table nested in the cell belong to the nested table's cells.
    pub(super) fn line_fills(
        &self,
        slot: &Slot,
        from: usize,
        keep: impl Fn(usize, &PlacedLine) -> bool,
    ) -> Vec<Item> {
        let Some(color) = cell_fill_color(slot) else {
            return Vec::new();
        };
        let device = self.device;
        let (left, right) = slot.line_fill(&self.context.quirks, |margin| device.snap(margin));
        let width = right - left;
        if width <= Length::ZERO {
            return Vec::new();
        }
        let place = self.cell_place(slot);
        let page = self.output.pages.len();
        decisions::cell_line_fills(&self.context.quirks, || {
            self.output
                .placed
                .iter()
                .enumerate()
                .skip(from)
                .filter(|&(index, line)| {
                    line.cell == Some(place) && line.page == page && keep(index, line)
                })
                .map(|(_, line)| {
                    let top = device.snap(line.top - line.before);
                    let bottom = device.snap(line.top + line.height + line.after);
                    Item::Rect(Rect {
                        x: left,
                        y: top,
                        width,
                        height: bottom - top,
                        color,
                    })
                })
                .collect()
        })
    }

    /// Puts the fills of each cell of a row, `fills` as [`cell_fills`] gives them, into the
    /// fills entry of `entries`, one before each cell's content, where the target paints them
    /// ([`decisions::cell_fills_entry`]): each before its own cell's content, so that a later
    /// cell's fill lies over what an earlier cell draws past its side, or all of them before the
    /// first cell's content. An entry that is not among the page items, as while a row splits,
    /// gets none.
    pub(super) fn put_cell_fills(&mut self, entries: &[FillsEntry], fills: Vec<Vec<Item>>) {
        for (cell, items) in fills.into_iter().enumerate() {
            let at = decisions::cell_fills_entry(&self.context.quirks, cell);
            if let Some(&entry) = entries.get(at) {
                self.items.put_fills(entry, items);
            }
        }
    }

    /// Puts the fills of the cells that continue merged regions, each with the region's
    /// first grid column, into the regions' fills entries, under the regions' content. A
    /// region whose fills entry is not among the page items, as while a row splits, gets
    /// none.
    fn fill_under_regions(
        &mut self,
        fills: Vec<(usize, Item)>,
        (merges, regions): (&Merges, &Regions),
    ) {
        for (first, fill) in fills {
            let entry = (merges.open.iter().chain(&regions.closed))
                .find(|open| open.first == first)
                .and_then(|open| open.fills);
            if let Some(entry) = entry {
                self.items.put_region_fill(entry, fill);
            }
        }
    }
}

/// The fills of a row's cells from `top`, or from `inner` below the row's top line, down to
/// `bottom`, each across as the target's `quirks` say ([`Slot::fill`]) and down on the dots
/// that `snap` gives where they say so ([`decisions::fill_row_edge`]): those that lie under the
/// row's own content, one list for each slot, each cell's fill followed by its second fills over
/// its lines of `line_fills` (empty for a cell without a fill), and those of cells that continue
/// a merged region, with the region's first grid column, which lie under the region's content.
pub(super) fn cell_fills(
    (slots, quirks, snap): (&[Slot], &Quirks, impl Fn(Length) -> Length),
    (top, inner, bottom): (Length, Length, Length),
    line_fills: &[Vec<Item>],
) -> (Vec<Vec<Item>>, Vec<(usize, Item)>) {
    let mut fills = Vec::with_capacity(slots.len());
    let mut under = Vec::new();
    let edge = |place| decisions::fill_row_edge(quirks, place, &snap);
    for (index, slot) in slots.iter().enumerate() {
        let mut own = Vec::new();
        let Some(rgb) = cell_fill_color(slot) else {
            fills.push(own);
            continue;
        };
        let from = edge(if slot.merged_above() { top } else { inner });
        let (left, right) = slot.fill(quirks);
        let fill = Item::Rect(Rect {
            x: left,
            y: from,
            width: right - left,
            height: edge(bottom) - from,
            color: rgb,
        });
        if slot.merged_above() {
            under.push((slot.first, fill));
        } else {
            own.push(fill);
            own.extend(line_fills.get(index).into_iter().flatten().cloned());
        }
        fills.push(own);
    }
    (fills, under)
}

/// The color of a cell's fill, or `None` for no fill. A white fill is drawn too: it covers
/// what lies under the cell, such as a drawing behind the text, and the bands that Word paints
/// again after a cell's lines take the same color, since a white band still lightens the edge
/// of a line it touches.
pub(super) fn cell_fill_color(slot: &Slot) -> Option<Rgb> {
    slot.shading?.rgb()
}

/// The height rest that a cell's text top takes where the cell moves down by `shift` for its
/// vertical alignment `align`, in 1/[`REST_PARTS`] of a half-EMU, where its free room is `free`
/// and the twips rest at the row's end lies `gap` past the sum of the rests at the cell's
/// bottom before the move. Word moves the content by its free room in whole parts of a point:
/// the row end's sum less the cell bottom's. A cell aligned to the bottom takes all of it, so
/// that its bottom takes the row end's rest; a cell aligned to the center takes half of it,
/// rounded down to a whole part. The rest is that move less `shift`. `None` for a cell that
/// does not move.
pub(super) fn moved_rest(
    align: Option<VerticalAlign>,
    gap: i64,
    (free, shift): (Length, Length),
) -> Option<i64> {
    let room = free.units() * REST_PARTS + gap;
    let moved = match align {
        Some(VerticalAlign::Bottom) => room,
        Some(VerticalAlign::Center) => room.div_euclid(2 * REST_PER_PART) * REST_PER_PART,
        Some(VerticalAlign::Top) | None => return None,
    };
    Some(moved - shift.units() * REST_PARTS)
}

/// The inner edges of the side lines of the cell `slot`. Each side line of a cell is centered on
/// its grid line, so the inner edge of the left one lies half its width right of the cell's left
/// grid line, and that of the right one half its width left of the cell's right grid line.
fn inner_sides(slot: &Slot) -> (Length, Length) {
    (
        slot.left + width(slot.borders.left).div_toward_zero(2),
        slot.right - width(slot.borders.right).div_toward_zero(2),
    )
}

/// The effective paragraph style ID of the first paragraph in `blocks` in document stream order,
/// descending into a leading nested table, or the default paragraph style when none exists.
fn first_paragraph_style<'s>(blocks: &'s [Block], styles: &'s Styles) -> Option<&'s str> {
    match blocks.first() {
        Some(Block::Paragraph(p)) => styles.paragraph_style_id(p.props.style.as_deref()),
        Some(Block::Table(t)) => t
            .rows
            .first()
            .and_then(|r| r.cells.first())
            .and_then(|c| first_paragraph_style(&c.blocks, styles))
            .or_else(|| styles.default_paragraph_style()),
        None => styles.default_paragraph_style(),
    }
}

/// The effective paragraph style ID of the last paragraph in `blocks` in document stream order,
/// or the default paragraph style when a nested table ends `blocks` (its row-end mark) or none
/// exists.
fn last_paragraph_style<'s>(blocks: &'s [Block], styles: &'s Styles) -> Option<&'s str> {
    match blocks.last() {
        Some(Block::Paragraph(p)) => styles.paragraph_style_id(p.props.style.as_deref()),
        Some(Block::Table(_)) | None => styles.default_paragraph_style(),
    }
}

/// Whether any paragraph or floating nested table directly in `blocks` can place a wrap above its
/// text anchor, so the cell may need a second pass for earlier lines to wrap around it.
fn blocks_have_floating(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(p) => p.runs.iter().any(|r| {
            r.content.iter().any(|c| {
                matches!(
                    c,
                    crate::body::Content::Floating(f) if f.v.from.follows_text() && f.wrap.is_some()
                )
            })
        }),
        Block::Table(t) => t
            .props
            .placement
            .is_some_and(|p| p.vertical == crate::props::Anchor::Text && p.y < Length::ZERO),
    })
}

/// Bottom margin contributed by `slot` when laying out its own content: a cell that continues into
/// the row below defers its bottom margin to the closing row of its vertically merged region.
fn cell_bottom_margin(slot: &Slot) -> Length {
    if slot.merged_below {
        Length::ZERO
    } else {
        slot.margins.bottom
    }
}
