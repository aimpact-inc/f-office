//! Rows that split between two pages.
//!
//! While a row splits, each of its cells lays out its content into a `Fragment`. The lines
//! that stay on this page put their items among the layout's items, as everywhere. At the
//! first line that goes to the next page, the cell stops on this page: the page's items go
//! aside into the fragment, and the layout's items, empty again, fill the part of the cell for
//! the next page, and then each part for a page after it. When the cell ends, the page's items
//! come back, and the last part takes the layout's items. So a count of the layout's items
//! taken before the stop, such as `Stop::items`, counts the items of this page, and a line
//! placed after the stop gets the record `FirstItem::Carried`, never an index into the items
//! of a part. `Fragment::stop_here` sets the items aside, and `Layout::fragment_content` gives
//! them back.

use std::ops::Range;

use f_office_paint::Item;
use f_office_units::Length;

use super::borders::{OutlineEnd, OutlinePart, RowTop};
use super::merges::{Carried, Merges, Open};
use super::rows::{cell_fills, stays_here};
use super::shape::{Above, PageEdges};
use super::{Shape, Slot, align, move_items, move_items_by};
use crate::layout::line::height::LineBox;
use crate::layout::notes::PageNotes;
use crate::layout::page_items::{FillsEntry, PageItems};
use crate::layout::{FirstItem, Layout, PlacedLine, decisions};
use crate::lines::{Line, NoteNumber};

/// The limit of a part that has none, as on the pages after a row with merged cells splits.
pub(super) const NO_LIMIT: Length = Length::from_units(i64::MAX);

/// Where the parts of a cell of a row that splits end and start across pages.
#[derive(Clone, Debug)]
pub(super) struct PartLimits {
    /// The lowest bottom of a line that stays on this page (part 0).
    pub(super) limit: Length,
    /// Where the content of the cell goes on on the next column/page (part 1).
    pub(super) next_top: Length,
    /// The lowest bottom of a line on the next column/page (part 1), or [`NO_LIMIT`].
    pub(super) later_limit: Length,
    /// Constant offset added to each later page's top (`headers + top_border + cell_margin.top`),
    /// or `None` when `next_top` is fixed.
    pub(super) top_inset: Option<Length>,
    /// Constant deduction subtracted from each later page's bottom (`foot_room + cell_margin.bottom`).
    pub(super) bottom_inset: Length,
    /// Part step of the enclosing split row when this fragment starts (`0` for a top-level split).
    pub(super) base_step: usize,
    /// Wrap-cleared page tops per `PageKind` slot (`[First, Even, Default]`) when header/footer
    /// wraps push a split table's continuation below `page_top`.
    pub(super) wrap_tops: Option<[Length; 3]>,
    /// Footnote height already subtracted from `limit` before laying out part 0.
    pub(super) base_notes: Length,
    /// Whether part 0 of a mode-15+ whole row (`w:cantSplit` or kept row) forced to split at
    /// the top of a page ignores footnotes on part 0 and defers them onto part 1.
    pub(super) defer_first_notes: bool,
    /// Horizontal span `(left, right)` of the cell when outer header/footer wrap bands apply on
    /// continuation parts (`None` for floating tables, whose cells ignore outer bands).
    pub(super) band_span: Option<(Length, Length)>,
    /// Whether part 0 keeps its first line even if taller than `limit` (used when re-cutting a
    /// vertically merged region whose starting row stays on the page).
    pub(super) keep_first_line: bool,
    /// Per-step line-bottom caps imposed by legacy (`mode < 15`) footnote-overflow retries.
    pub(super) fn_caps: Vec<(usize, Length)>,
}

impl PartLimits {
    /// Creates fixed-bound limits (e.g. for a merged region or single-break probe).
    fn fixed(limit: Length, next_top: Length, later_limit: Length, base_notes: Length) -> Self {
        Self {
            limit,
            next_top,
            later_limit,
            top_inset: None,
            bottom_inset: Length::ZERO,
            base_step: 0,
            wrap_tops: None,
            base_notes,
            defer_first_notes: false,
            band_span: None,
            keep_first_line: false,
            fn_caps: Vec::new(),
        }
    }

    /// Returns any legacy footnote-overflow line-bottom cap for `step`.
    fn cap_for(&self, step: usize) -> Option<Length> {
        self.fn_caps
            .iter()
            .find_map(|&(s, cap)| (s == step).then_some(cap))
    }

    /// Sets or updates the legacy footnote-overflow line-bottom cap for `step`.
    fn set_cap(&mut self, step: usize, cap: Length) {
        if let Some((_, existing)) = self.fn_caps.iter_mut().find(|(s, _)| *s == step) {
            *existing = cap;
        } else {
            self.fn_caps.push((step, cap));
        }
    }

    /// Translates row-coordinate `fn_caps` into cell-content coordinates by deducting `margin`.
    fn cell_fn_caps(&self, margin: Length) -> Vec<(usize, Length)> {
        self.fn_caps
            .iter()
            .map(|&(s, cap)| (s, cap - margin))
            .collect()
    }
}

/// Where a cell of a row that splits stopped on this page, once a line went to the next page.
#[derive(Clone, Copy, Debug)]
struct Stop {
    /// The bottom of the cell's content on this page.
    y: Length,
    /// The number of items on this page then.
    items: usize,
}

/// A cell of a row that splits, laid out over the pages that it needs: its part on this page
/// stays among the layout's items, and its parts for the pages after it are kept here, the
/// next page's first.
#[derive(Debug)]
pub(in crate::layout) struct Fragment {
    limits: PartLimits,
    /// Where the cell stopped on this page.
    ///
    /// `stop`, `drawn` and `kept` tell about the part on this page alone: where the cell
    /// ends there and whether it keeps a line there, which decides whether its row splits or
    /// moves whole. A part on a later page needs neither: it holds its first line, whatever
    /// its height.
    stop: Option<Stop>,
    /// The number of items of floating drawings on this page before the stop. A drawing
    /// alone does not keep a part of the cell on this page.
    drawn: usize,
    /// The number of lines that stay on this page, also lines that draw nothing.
    kept: usize,
    /// After the stop: the page items of this page, with their border lines and cell clips,
    /// which the layout holds again when the cell ends. Meanwhile the layout's page items
    /// fill the part being filled.
    page_items: PageItems,
    /// After the stop: the footnotes of this page, which the layout holds again when the cell
    /// ends. Meanwhile `layout.page_notes` holds the footnotes of the part being filled.
    page_notes: PageNotes,
    /// The parts that are full.
    parts: Vec<Part>,
    /// The number of line records when the part being filled started.
    part_start: usize,
    /// Whether a floating table in the cell holds the later parts back.
    held: bool,
    /// Whether a line in this cell split a footnote on the part currently being filled, so
    /// subsequent lines of this cell move to the next part.
    pub(super) note_split: bool,
    /// Earliest `(step, line_top)` where a line referencing a footnote overflowed with its
    /// footnote while fitting above the raw page bottom in legacy compatibility modes.
    fn_overflow: Option<(usize, Length)>,
    /// Highest line bottom per part step among lines that committed a footnote on that part.
    fn_note_floors: Vec<(usize, Length)>,
}

impl Fragment {
    fn new(limits: PartLimits) -> Self {
        Self {
            limits,
            stop: None,
            drawn: 0,
            kept: 0,
            page_items: PageItems::new(),
            page_notes: PageNotes::default(),
            parts: Vec::new(),
            part_start: 0,
            held: false,
            note_split: false,
            fn_overflow: None,
            fn_note_floors: Vec::new(),
        }
    }

    /// Records the earliest `(step, top)` legacy footnote overflow for this cell.
    fn record_fn_overflow(&mut self, step: usize, top: Length) {
        let replace = match self.fn_overflow {
            None => true,
            Some((prev_step, prev_top)) => {
                step < prev_step || (step == prev_step && top < prev_top)
            }
        };
        if replace {
            self.fn_overflow = Some((step, top));
        }
    }

    /// Raises the committed-footnote floor on `step` to at least `bottom`.
    fn record_note_floor(&mut self, step: usize, bottom: Length) {
        if let Some((_, floor)) = self.fn_note_floors.iter_mut().find(|(s, _)| *s == step) {
            *floor = (*floor).max(bottom);
        } else {
            self.fn_note_floors.push((step, bottom));
        }
    }

    /// The part step currently being filled: `0` on the starting page, `1` on the next
    /// column/page, `2` on the one after, and so on.
    pub(super) const fn step(&self) -> usize {
        if self.stop.is_none() {
            0
        } else {
            self.parts.len() + 1
        }
    }

    /// Whether the cell has stopped on this page and moved on to a later part.
    pub(super) const fn moved_on(&self) -> bool {
        self.stop.is_some()
    }

    /// Counts a row of a table in this cell that stays on the page where the row splits.
    pub(super) const fn keep_inner_row(&mut self) {
        if self.stop.is_none() {
            self.kept += 1;
        }
    }

    /// Stops the cell on this page at `y`, where its content ends there: the page's items,
    /// which `items` hold with their border lines and cell clips, and its `notes` go aside,
    /// and `items`, empty again, fill the part for the next page, whose lines start at line
    /// record `records`.
    fn stop_here(&mut self, y: Length, items: &mut PageItems, notes: PageNotes, records: usize) {
        self.stop = Some(Stop {
            y,
            items: items.count(),
        });
        std::mem::swap(items, &mut self.page_items);
        self.page_notes = notes;
        self.part_start = records;
        self.note_split = false;
    }

    /// Ends the part for a later page that `items` and `notes` hold, at its bottom `y` and
    /// before line record `records`, and starts the next part there, with `items` afresh: the
    /// parts on later pages show uncut.
    fn end_later_part(
        &mut self,
        y: Length,
        items: &mut PageItems,
        notes: PageNotes,
        records: usize,
    ) {
        self.parts.push(Part {
            items: std::mem::take(items).into_items(),
            records: self.part_start..records,
            bottom: y,
            notes,
        });
        self.part_start = records;
        self.note_split = false;
    }
}

/// Where a part of a row that splits ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartEnd {
    /// At the foot of its page, where the row goes on on the next page.
    PageFoot,
    /// With the row's last line, on the row's last page.
    RowEnd,
}

/// A part of a cell on a later page: its items, the records of its lines, its bottom, and
/// the footnotes referenced in it.
#[derive(Debug, Default)]
pub(super) struct Part {
    pub(super) items: Vec<Item>,
    pub(super) records: Range<usize>,
    pub(super) bottom: Length,
    pub(super) notes: PageNotes,
}

/// One cell of a row that splits.
pub(super) struct SplitCell {
    /// The bottom of the cell's part on this page.
    pub(super) end: Length,
    /// The bottom of the cell's part on the next page.
    pub(super) next_end: Length,
    /// Whether the cell keeps a line on this page.
    pub(super) keeps: bool,
    /// Whether lines of the cell go on on the next page, also lines that draw nothing.
    pub(super) continues: bool,
    /// For a cell that is not merged with the cell below: its item range and bottom on this page,
    /// used to apply vertical alignment (`w:vAlign`) within the row's part on this page.
    pub(super) page_part: Option<(Range<usize>, Length)>,
    /// Footnotes referenced by the cell's part on the next page.
    pub(super) next_notes: PageNotes,
    /// The parts of the cell for the pages after the next one, when the cell needs more than
    /// two pages, each with its own bottom.
    pub(super) later: Vec<Part>,
    /// For a cell that goes on: the index of the first line record of its part for the next
    /// page.
    pub(super) carried_from: usize,
    /// Earliest `(step, row_y)` legacy footnote overflow in row coordinates, if any.
    fn_overflow: Option<(usize, Length)>,
    /// Committed-footnote floors `(step, row_bottom)` in row coordinates.
    fn_note_floors: Vec<(usize, Length)>,
}

/// Output of [`Layout::split_cells`]: the part's fills entry before each cell's part on this
/// page, the cells, the range of each one's items in the items for the next page, and those items.
struct SplitParts {
    fills: Vec<Option<FillsEntry>>,
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
}

/// Output of a single `split_cells_with_fn_caps` pass before committing its trial.
struct SplitPass {
    trial: crate::layout::output::WarningsTrial,
    fills: Vec<Option<FillsEntry>>,
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
}

/// Output of [`Layout::split_cells_clearing_floating`] when a row keeps at least one line on the
/// starting page.
struct SplitTrial {
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
    fills: Vec<Option<FillsEntry>>,
    cont_height: Length,
}

impl Layout<'_> {
    /// Splits a row that does not fit between this page and the next. In each cell, the lines
    /// that fit with their full height, the cell's bottom margin and the border below the row
    /// stay on this page, and the rest go to the next page below the header rows. A row of
    /// which no line fits is not split. The part on this page draws its top line from the
    /// row's top `row_top` with its twips rest; the parts on later pages have none. On a target
    /// that fills the parts, each part fills its filled cells as a whole row does.
    pub(super) fn split_row(
        &mut self,
        shape: &mut Shape,
        index: usize,
        row_top: RowTop,
        merges: &mut Merges,
        defer_first_notes: bool,
    ) -> bool {
        let top = row_top.at;
        let start_left = shape.grid.left_edge();
        let mark = self.row_mark();
        let saved_y = (self.y, self.y_rest, self.twips_here());
        let next_start = self.split_continuation_start(shape);
        self.move_to(next_start.0);
        // The header rows are laid out here only to measure them, and again on the next page.
        let headers = self.headers(shape, index);
        self.back_to_row_mark(&mark);
        self.move_to(saved_y.0);
        self.y_rest = saved_y.1;
        self.set_twips(saved_y.2);
        let above = self.page_edges(index, merges).above;
        let (mut row_limits, later_above) =
            self.split_row_limits(shape, index, merges, next_start, headers, defer_first_notes);
        let next_above = later_above.unwrap_or(Above::Row);
        let Some(SplitTrial {
            mut cells,
            ranges,
            mut carried,
            fills,
            cont_height,
        }) = self.split_cells_clearing_floating(
            shape,
            (index, top, above),
            (&mark, merges, next_start.0),
            &mut row_limits,
        )
        else {
            return false;
        };
        let next = row_limits.next_top;
        let end = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            let min_end = (top + Self::minimum(shape, index)).min(row_limits.limit);
            let end = cells
                .iter()
                .map(|cell| cell.end)
                .max()
                .unwrap_or(top)
                .max(min_end);
            // Each cell that is not merged below takes its vertical alignment in the part of the row
            // on this page, whether it finishes on this page or continues onto the next.
            for (slot, cell) in slots.iter().zip(&cells) {
                if let Some((range, bottom)) = cell.page_part.clone() {
                    let shift = align(slot.align(), end - bottom);
                    self.shift(range, self.device.snap(shift));
                }
            }
            // The row above's vertical lines run on into the part on this page.
            let part = &shape.grid.table.part;
            let foot = (above, PartEnd::PageFoot);
            let (head, rest) = OutlinePart::around_cells(&self.context.quirks);
            if let Some(head) = head {
                self.part_outline(shape, (index, slots), (top, end), foot, head);
            }
            self.part_borders(slots, ((row_top, end), true), &merges.lines, part);
            // The lines that go on lie on this page until their part is placed.
            self.fill_part(slots, &fills, (top, end), (mark.lines, stays_here));
            self.part_outline(shape, (index, slots), (top, end), foot, rest);
            end
        };
        let Some(dx) = self.split_part_to_next_column(
            shape,
            merges,
            (index, end, cont_height),
            (start_left, mark.lines),
            (&cells, &mut carried),
        ) else {
            return true;
        };
        let (top, end, fills) = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            self.carry_region_records(merges, slots, next, dx);
            self.headers(shape, index);
            self.merge_split_next_notes(&mut cells);
            let top = self.y;
            let (fills, placed) = self.place_carried_cells(slots, merges, (&ranges, carried));
            // The part of the row on the next page is as tall as its cells that do not go on in
            // the next row; a region's content there makes only its last row taller.
            let end = cells
                .iter()
                .zip(slots)
                .filter(|(_, slot)| !(slot.merged_below && flows(slot, merges)))
                .map(|(cell, _)| cell.next_end)
                .max()
                .unwrap_or(top);
            merges.open = next_regions(merges, (slots, &cells, &placed), next);
            (top, end, fills)
        };
        // The part of the row on the next page has the row's minimum height again.
        let (top, end, fills) = self.later_parts(
            shape,
            (index, later_above, next_above),
            (start_left, mark.lines),
            &mut cells,
            (top, end, fills),
        );
        self.finish_split_row(
            shape,
            (index, later_above, next_above),
            (top, end, fills),
            (mark.lines, merges),
        );
        true
    }

    /// Ends the column at `end`, below the part of row `index` on it, and starts the next
    /// column, which the table there fills `cont_height` down; the records of the lines that go
    /// on, placed since `lines` by the split `cells`, and the `carried` items follow the table's
    /// left edge from `start_left`. Returns how far that edge moved across, or none where a trial
    /// that measures the table's part where it starts stops at the column's end, below the part
    /// of the row with the line that closes it there.
    fn split_part_to_next_column(
        &mut self,
        shape: &mut Shape,
        merges: &mut Merges,
        (index, end, cont_height): (usize, Length, Length),
        (start_left, lines): (Length, usize),
        (cells, carried): (&[SplitCell], &mut [Item]),
    ) -> Option<Length> {
        if merges.first_part.ends_at(end + shape.foot_border(index)) {
            return None;
        }
        // The records of the lines that go on on the next column or page get its index there.
        // The records that the page's end adds, such as those of its footnotes, stay on the page.
        let rows = lines..self.output.placed.len();
        self.end_turned_regions(shape, merges, end);
        self.move_to(end);
        self.next_column();
        self.realign_and_clear_continuation(shape, cont_height);
        let dx = self.device.snap(shape.grid.left_edge() - start_left);
        move_items_by(carried, dx, Length::ZERO);
        self.place_split_records(rows, cells, dx);
        Some(dx)
    }

    /// Runs [`Self::split_cells`] for row `index`, retrying with tighter per-part line caps when
    /// a legacy (`mode < 15`) footnote overflow occurs on any part.
    fn split_cells_with_fn_caps(
        &mut self,
        shape: &mut Shape,
        (index, top, above): (usize, Length, Above),
        (mark, merges): (&crate::layout::columns::RowMark, &Merges),
        row_limits: &mut PartLimits,
    ) -> SplitPass {
        loop {
            let trial = self.output.start_trial();
            let SplitParts {
                fills,
                cells,
                ranges,
                carried,
            } = {
                let here = shape.part_slots(index, above);
                let slots = &*here;
                let border = Shape::top_part(slots);
                self.split_cells(slots, merges, (top + border, row_limits))
            };
            if let Some((step, cap)) = next_legacy_fn_cap(&cells, &row_limits.fn_caps) {
                self.output.end_trial(trial, false);
                self.back_to_row_mark(mark);
                row_limits.set_cap(step, cap);
                continue;
            }
            return SplitPass {
                trial,
                fills,
                cells,
                ranges,
                carried,
            };
        }
    }

    /// Runs [`Self::split_cells`] for row `index`, re-laying out the continuation part below an
    /// earlier-pass floating-table wrap on the next page when the continuation's combined height
    /// collides with that wrap. Returns `None` if no line stays on this page.
    fn split_cells_clearing_floating(
        &mut self,
        shape: &mut Shape,
        (index, top, above): (usize, Length, Above),
        (mark, merges, next_top_base): (&crate::layout::columns::RowMark, &Merges, Length),
        row_limits: &mut PartLimits,
    ) -> Option<SplitTrial> {
        let SplitPass {
            trial,
            fills,
            cells,
            ranges,
            carried,
        } = self.split_cells_with_fn_caps(shape, (index, top, above), (mark, merges), row_limits);
        let part_height = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            let next_end = cells
                .iter()
                .zip(slots)
                .filter(|(_, slot)| !(slot.merged_below && flows(slot, merges)))
                .map(|(cell, _)| cell.next_end)
                .max()
                .unwrap_or(row_limits.next_top);
            (next_end - next_top_base).max(Length::ZERO)
        };
        if !keeps_lines(&cells) {
            self.output.end_trial(trial, false);
            self.back_to_row_mark(mark);
            return None;
        }
        let (next_page, same_page) = self.area_after(1);
        let cleared = (!same_page)
            .then(|| {
                self.split_floating_continuation_top(
                    shape,
                    index,
                    next_page,
                    next_top_base,
                    part_height,
                )
            })
            .flatten();
        let Some((cleared_y, cont_height)) = cleared else {
            self.output.end_trial(trial, true);
            return Some(SplitTrial {
                cells,
                ranges,
                carried,
                fills,
                cont_height: Length::ZERO,
            });
        };
        if cleared_y <= next_top_base {
            self.output.end_trial(trial, true);
            return Some(SplitTrial {
                cells,
                ranges,
                carried,
                fills,
                cont_height,
            });
        }
        self.output.end_trial(trial, false);
        self.back_to_row_mark(mark);
        row_limits.next_top += cleared_y - next_top_base;
        row_limits.fn_caps.retain(|&(step, _)| step == 0);
        let SplitPass {
            trial: trial2,
            fills: fills2,
            cells: cells2,
            ranges: ranges2,
            carried: carried2,
        } = self.split_cells_with_fn_caps(shape, (index, top, above), (mark, merges), row_limits);
        let splits = keeps_lines(&cells2);
        self.output.end_trial(trial2, splits);
        if !splits {
            self.back_to_row_mark(mark);
            return None;
        }
        Some(SplitTrial {
            cells: cells2,
            ranges: ranges2,
            carried: carried2,
            fills: fills2,
            cont_height,
        })
    }

    /// Closes the last part of a split row on its final page: borders, fills, outline, and cursor.
    fn finish_split_row(
        &mut self,
        shape: &Shape,
        (index, later_above, next_above): (usize, Option<Above>, Above),
        (top, end, fills): (Length, Length, Vec<Option<FillsEntry>>),
        (from, merges): (usize, &mut Merges),
    ) {
        let end = end.max(top + Self::minimum(shape, index));
        let last = index + 1 == shape.grid.table.rows.len();
        let next_slots = Self::next_page_slots(shape, index, later_above);
        // The row's last part starts a page: no vertical line runs on into it, and the row
        // below meets its vertical lines.
        let span = ((RowTop::without_rest(top), end), last);
        let part = (next_above, PartEnd::RowEnd);
        let (head, rest) = OutlinePart::around_cells(&self.context.quirks);
        if let Some(head) = head {
            self.part_outline(shape, (index, &next_slots), (top, end), part, head);
        }
        if let Some(lines) = self.part_borders(&next_slots, span, &[], &shape.grid.table.part) {
            merges.lines = lines;
        }
        self.fill_part(
            &next_slots,
            &fills,
            (top, end),
            (from, |_, _: &PlacedLine| true),
        );
        let end = self.part_outline(shape, (index, &next_slots), (top, end), part, rest);
        self.move_to(end);
    }

    /// Computes the per-page limits and continuation edge style for splitting row `index`.
    fn split_row_limits(
        &self,
        shape: &Shape,
        index: usize,
        merges: &Merges,
        (next_top, wrap_tops): (Length, Option<[Length; 3]>),
        headers: Length,
        defer_first_notes: bool,
    ) -> (PartLimits, Option<Above>) {
        let foot_room = shape.split_foot_room(index);
        let limit = self.body_end() - foot_room;
        let later_limit = self.later_limit(shape, index, merges);
        let later_above = self.later_above(shape, index);
        let top_inset =
            headers + Shape::top_part(&Self::next_page_slots(shape, index, later_above));
        let limits = PartLimits {
            limit,
            next_top: next_top + top_inset,
            later_limit,
            top_inset: Some(top_inset),
            bottom_inset: foot_room,
            base_step: 0,
            wrap_tops,
            base_notes: self.notes_height(),
            defer_first_notes,
            band_span: None,
            keep_first_line: false,
            fn_caps: Vec::new(),
        };
        (limits, later_above)
    }

    /// The slots of row `index` for its continuation parts on pages after the first.
    pub(super) fn next_page_slots<'a, 't>(
        shape: &'a Shape<'t>,
        index: usize,
        later_above: Option<Above>,
    ) -> std::borrow::Cow<'a, [Slot<'t>]> {
        match later_above {
            Some(above) => shape.slots_at(index, PageEdges { above, foot: false }),
            None => std::borrow::Cow::Borrowed(shape.slots(index)),
        }
    }

    /// Assigns the current page and horizontal shift `dx` to the carried line records of a split
    /// row's second-page part (excluding records belonging to `cell.later` parts on pages 3+).
    fn place_split_records(&mut self, rows: Range<usize>, cells: &[SplitCell], dx: Length) {
        let page = self.output.pages.len();
        for (idx, line) in self
            .output
            .placed
            .get_mut(rows.clone())
            .into_iter()
            .flatten()
            .enumerate()
        {
            if line.item != FirstItem::Carried {
                continue;
            }
            line.page = page;
            let pos = rows.start + idx;
            let in_later = cells
                .iter()
                .any(|c| c.later.iter().any(|p| p.records.contains(&pos)));
            if !in_later {
                line.move_right(dx);
            }
        }
    }

    /// Draws the table's own lines beside the part of row `index` of a table with cell spacing
    /// that stands from `top` to the end of its cells' content `end`, with its slots `slots`,
    /// where the target closes each page's part of such a table as a table of its own
    /// (`TableGrid::page_part_lines`): the line that opens the part where it meets `above`, the
    /// side lines, and below the boxes' bottom lines and the spacing, where the part ends, the
    /// line that closes the part at the page's foot or the outline's end below the row. Gives
    /// the bottom of the part with the boxes' bottom lines and the spacing, or `end` where the
    /// target draws no such lines.
    fn part_outline(
        &mut self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, end): (Length, Length),
        (above, part_end): (Above, PartEnd),
        part: OutlinePart,
    ) -> Length {
        let Some((_, foot)) = shape.grid.page_part_lines(index) else {
            return end;
        };
        let bottom = end + Shape::bottoms(slots);
        let close = match part_end {
            PartEnd::PageFoot => OutlineEnd::Page(foot),
            PartEnd::RowEnd => OutlineEnd::of_row(shape, index),
        };
        let opening = shape.grid.opening_line(index, above);
        self.table_outline(shape, (index, slots), (top, bottom), (opening, close), part);
        bottom
    }

    /// The fills entry of the part of a row that splits that starts here, under the part's
    /// content, on a target that fills the parts ([`decisions::split_part_fills`]).
    fn part_fills(&mut self) -> Option<FillsEntry> {
        decisions::split_part_fills(&self.context.quirks, &mut self.items)
            .map(PageItems::open_fills)
    }

    /// Fills the filled cells of the part of a row that splits from `top` to `end` into the
    /// part's fills entries `fills`, one before each cell's part, below the part's top line, as
    /// a whole row fills them ([`Layout::put_cell_fills`]), each with its second fills over its
    /// lines of this page from the record `from` on that `keep` keeps ([`Layout::line_fills`]).
    /// A cell that continues a merged region gets no fill there, and a target that leaves the
    /// parts unfilled has no entries.
    fn fill_part(
        &mut self,
        slots: &[Slot],
        fills: &[Option<FillsEntry>],
        (top, end): (Length, Length),
        (from, keep): (usize, impl Fn(usize, &PlacedLine) -> bool),
    ) {
        let entries: Vec<FillsEntry> = fills.iter().flatten().copied().collect();
        if entries.len() != fills.len() {
            return;
        }
        let lines: Vec<Vec<Item>> = slots
            .iter()
            .map(|slot| self.line_fills(slot, from, &keep))
            .collect();
        let device = self.device;
        let (fills, _) = cell_fills(
            (slots, &self.context.quirks, |place| device.snap(place)),
            (top, top + Shape::top_part(slots), end),
            &lines,
        );
        self.put_cell_fills(&entries, fills);
    }

    /// What lies above the parts of row `index` on later pages. They meet the last of the
    /// header rows that repeat there where the target's row meets it, with the room that the
    /// target gives a part there, and else take the row's top border again. Without header rows
    /// above them, they take the lines of a row that starts a page, and their content the room
    /// of its top line.
    fn later_above(&self, shape: &Shape, index: usize) -> Option<Above> {
        if shape.grid.has_headers_above(index) {
            self.part_below_headers(shape, index)
        } else {
            Some(Above::Nothing)
        }
    }

    /// Places the content that the cells of a row that split carry to the next page, `carried`
    /// with the part of each cell in `ranges`, and gives the part's fills entry before each
    /// cell's part ([`Self::part_fills`]) and the entries of each part. A region that goes on
    /// keeps a fills entry before its part.
    fn place_carried_cells(
        &mut self,
        slots: &[Slot],
        merges: &Merges,
        (ranges, carried): (&[Range<usize>], Vec<Item>),
    ) -> (Vec<Option<FillsEntry>>, Vec<Placed>) {
        let mut carried = carried.into_iter();
        let mut own = Vec::with_capacity(slots.len());
        let mut placed = Vec::new();
        for (slot, range) in slots.iter().zip(ranges) {
            own.push(self.part_fills());
            let region = slot.merged_below && flows(slot, merges);
            let fills = region.then(|| self.items.open_fills());
            let start = self.items.len();
            self.items.extend(carried.by_ref().take(range.len()));
            placed.push((fills, start..self.items.len()));
        }
        (own, placed)
    }

    /// Whether row `index`, with its top at `top`, splits there, as [`Self::split_row`] tests
    /// it, measured without placing it.
    pub(super) fn splits_with_lines(
        &mut self,
        shape: &Shape,
        (index, top): (usize, Length),
        merges: &Merges,
    ) -> bool {
        let mark = self.mark();
        let slots = shape.slots(index);
        let border = Shape::top_part(slots);
        let limit = self.body_end() - shape.split_foot_room(index);
        let next = self.next_area_top() + border;
        // The test asks only about the first break, so the later pages have no limit.
        let mut limits = PartLimits::fixed(limit, next, NO_LIMIT, self.notes_height());
        let mut cells = self
            .split_cells(slots, merges, (top + border, &limits))
            .cells;
        if let Some((0, cap)) = next_legacy_fn_cap(&cells, &limits.fn_caps) {
            self.rewind(&mark);
            limits.set_cap(0, cap);
            cells = self
                .split_cells(slots, merges, (top + border, &limits))
                .cells;
        }
        self.rewind(&mark);
        keeps_lines(&cells)
    }

    /// `(page_index, same_page_column)` after advancing `step` columns/pages from the current
    /// `(page, column_index)`.
    fn area_after(&self, step: usize) -> (usize, bool) {
        let ncols = self.columns.len().max(1);
        let total = self.column_index + step;
        let delta = total / ncols;
        (self.output.pages.len() + delta, delta == 0)
    }

    /// Computes `(next_top, wrap_tops)` for a splitting row's continuation pages.
    fn split_continuation_start(&mut self, shape: &Shape) -> (Length, Option<[Length; 3]>) {
        let wrap_tops = self.continuation_page_tops(shape);
        (self.continuation_area_top(1, wrap_tops), wrap_tops)
    }

    /// Top of the column/page `step` advances after the current one, including any precomputed
    /// header/footer wrap clearance for continuation pages.
    fn continuation_area_top(&self, step: usize, wrap_tops: Option<[Length; 3]>) -> Length {
        let (page, same_page) = self.area_after(step);
        if same_page {
            self.column_top
        } else {
            wrap_tops
                .and_then(|tops| tops.get(self.page_kind_slot(page)).copied())
                .unwrap_or_else(|| self.page_top(page))
        }
    }

    /// Bottom of the body area `step` advances after the current one.
    fn area_bottom_at(&self, step: usize) -> Length {
        let (page, same_page) = self.area_after(step);
        if same_page {
            self.page_bottom()
        } else {
            self.body_bottom_of(page)
        }
    }

    /// Content top for part `step` (`step >= 1`) of a fragment with `limits`.
    fn fragment_top_at(&self, limits: &PartLimits, step: usize) -> Length {
        if step == 1 {
            return limits.next_top;
        }
        match limits.top_inset {
            Some(inset) => {
                self.continuation_area_top(limits.base_step + step, limits.wrap_tops) + inset
            }
            None => limits.next_top,
        }
    }

    /// Lowest bottom of a line for part `step` of a fragment with `limits`, accounting for
    /// footnotes placed on the current part.
    fn fragment_limit_at(&self, limits: &PartLimits, step: usize) -> Length {
        if step == 0 {
            if limits.defer_first_notes {
                return limits.limit;
            }
            return limits
                .limit
                .saturating_sub(self.notes_height() - limits.base_notes);
        }
        if limits.later_limit == NO_LIMIT {
            return NO_LIMIT;
        }
        self.area_bottom_at(limits.base_step + step)
            .saturating_sub(limits.bottom_inset)
            .saturating_sub(self.notes_height())
    }

    /// Raw bottom of the body area for part `step` without deducting any footnotes.
    fn fragment_raw_limit_at(&self, limits: &PartLimits, step: usize) -> Length {
        if step == 0 {
            return limits.limit + limits.base_notes;
        }
        if limits.later_limit == NO_LIMIT {
            return NO_LIMIT;
        }
        self.area_bottom_at(limits.base_step + step)
            .saturating_sub(limits.bottom_inset)
    }

    /// Part limits for a nested table laid out inside the active part of `holder`.
    pub(super) fn part_limits_of(&self, holder: &Fragment) -> PartLimits {
        let step = holder.step();
        PartLimits {
            limit: self.fragment_limit_at(&holder.limits, step),
            next_top: self.fragment_top_at(&holder.limits, step + 1),
            later_limit: self.fragment_limit_at(&holder.limits, step + 1),
            top_inset: holder.limits.top_inset,
            bottom_inset: holder.limits.bottom_inset,
            base_step: holder.limits.base_step + step,
            wrap_tops: holder.limits.wrap_tops,
            base_notes: self.notes_height(),
            defer_first_notes: holder.limits.defer_first_notes && step == 0,
            band_span: holder.limits.band_span,
            keep_first_line: holder.limits.keep_first_line && step == 0,
            fn_caps: Vec::new(),
        }
    }

    /// The lowest bottom of a line of a row's part on the column/page after the one where the row
    /// splits. A row without merged cells goes on over as many pages as its content needs; a
    /// row with merged cells has no such limit, and its rest stays on the next page.
    fn later_limit(&self, shape: &Shape, index: usize, merges: &Merges) -> Length {
        let slots = shape.slots(index);
        let joined =
            !merges.open.is_empty() || slots.iter().any(|s| s.merged_above() || s.merged_below);
        if joined {
            NO_LIMIT
        } else {
            self.area_bottom_at(1) - shape.split_foot_room(index)
        }
    }

    /// Goes on with a row whose cells need more than two pages. The part of the row from
    /// `top` to `end` is the last one when no cell has a later part. Otherwise each part
    /// ends below the content of its tallest cell, and the next part starts on the page after
    /// it, below the header rows. Each part draws the borders of `slots`, the row's cells where
    /// it stands on those pages, and fills its filled cells into its fills entry, `fills` for
    /// the part from `top`, with the second fills over the lines of the row's records from
    /// `from` on that lie there. Gives the top, the end and the fills entry of the row's last
    /// part.
    fn later_parts(
        &mut self,
        shape: &mut Shape,
        (index, later_above, above): (usize, Option<Above>, Above),
        (start_left, from): (Length, usize),
        cells: &mut [SplitCell],
        (mut top, mut end, mut fills): (Length, Length, Vec<Option<FillsEntry>>),
    ) -> (Length, Length, Vec<Option<FillsEntry>>) {
        let parts = cells.iter().map(|c| c.later.len()).max().unwrap_or(0);
        for part in 0..parts {
            {
                let slots = Self::next_page_slots(shape, index, later_above);
                let span = ((RowTop::without_rest(top), end), true);
                let foot = (above, PartEnd::PageFoot);
                let (head, rest) = OutlinePart::around_cells(&self.context.quirks);
                if let Some(head) = head {
                    self.part_outline(shape, (index, &slots), (top, end), foot, head);
                }
                self.part_borders(&slots, span, &[], &shape.grid.table.part);
                // The records of the parts not yet placed keep the page of the part before.
                let placed = |record: usize, _: &PlacedLine| {
                    !cells.iter().any(|cell| {
                        (cell.later.iter().skip(part)).any(|later| later.records.contains(&record))
                    })
                };
                self.fill_part(&slots, &fills, (top, end), (from, placed));
                self.part_outline(shape, (index, &slots), (top, end), foot, rest);
            }
            self.move_to(end);
            self.next_column();
            self.realign_and_clear_continuation(shape, Length::ZERO);
            let dx = self.device.snap(shape.grid.left_edge() - start_left);
            self.headers(shape, index);
            top = self.y;
            end = top;
            fills.clear();
            for cell in cells.iter_mut() {
                fills.push(self.part_fills());
                end = end.max(self.later_part(cell, part, top, dx));
            }
        }
        (top, end, fills)
    }

    /// Merges the carried next-page footnotes of `cells` into the current page's notes.
    pub(super) fn merge_split_next_notes(&mut self, cells: &mut [SplitCell]) {
        for cell in cells {
            let notes = std::mem::take(&mut cell.next_notes);
            self.merge_page_notes(notes);
        }
    }

    /// Puts the part `part` of a cell on this page, shifted right by `dx`, with the records of
    /// its lines, and gives its bottom, or the row's `top` when the cell ended on a page before.
    fn later_part(&mut self, cell: &mut SplitCell, part: usize, top: Length, dx: Length) -> Length {
        let Some(Part {
            items,
            records,
            bottom,
            notes,
        }) = cell.later.get_mut(part)
        else {
            return top;
        };
        let notes = std::mem::take(notes);
        move_items_by(items, dx, Length::ZERO);
        self.items.append(items);
        let page = self.output.pages.len();
        for line in self
            .output
            .placed
            .get_mut(records.clone())
            .into_iter()
            .flatten()
        {
            if line.item == FirstItem::Carried {
                line.page = page;
                line.move_right(dx);
            }
        }
        let bottom = *bottom;
        self.merge_page_notes(notes);
        bottom
    }

    /// Lays out the cells of a row that splits, as [`Self::split_cell`] does, and gives the
    /// part's fills entry before each cell's part on this page ([`Self::part_fills`]), the
    /// cells, the range of each one's items in the items for the next page, and those items
    /// ([`SplitParts`]). A cell that continues a region whose content goes on on the next page carries that
    /// content there.
    fn split_cells(
        &mut self,
        slots: &[Slot],
        merges: &Merges,
        (top, limits): (Length, &PartLimits),
    ) -> SplitParts {
        let (y, y_rest, y_twips, column, previous) = (
            self.y,
            self.y_rest,
            self.twips_here(),
            self.column.clone(),
            self.previous.clone(),
        );
        let mut carried = Vec::new();
        let mut fills = Vec::with_capacity(slots.len());
        let mut cells = Vec::new();
        let mut ranges = Vec::new();
        for slot in slots {
            fills.push(self.part_fills());
            let from = carried.len();
            let region = merges
                .open
                .iter()
                .find(|open| slot.merged_above() && open.first == slot.first)
                .filter(|open| open.carried.is_some());
            cells.push(match region {
                Some(open) => region_part(slot, open, limits.next_top, &mut carried),
                None => self.split_cell(slot, (top, limits), &mut carried, false),
            });
            ranges.push(from..carried.len());
        }
        (self.y, self.y_rest, self.column, self.previous) = (y, y_rest, column, previous);
        self.set_twips(y_twips);
        SplitParts {
            fills,
            cells,
            ranges,
            carried,
        }
    }

    /// Gives the records of the lines that the regions open above a row of `slots` carry on
    /// their place below `next` on this page, for the regions that go on in the row.
    fn carry_region_records(&mut self, merges: &Merges, slots: &[Slot], next: Length, dx: Length) {
        for open in &merges.open {
            let continues = slots
                .iter()
                .any(|slot| slot.merged_above() && slot.first == open.first);
            if let Some(part) = open.carried.as_ref().filter(|_| continues) {
                self.carried_records(part.records.clone(), (dx, next - part.base));
            }
        }
    }

    /// Lays out one cell of a row that splits, with the content below `top`. The lines that
    /// end below `limit` and the cell's bottom margin go to `carried`, for the part of the row
    /// on the next page, whose content starts at `next`. `moved_on` is as for
    /// [`Self::content`].
    pub(super) fn split_cell(
        &mut self,
        slot: &Slot,
        (top, row_limits): (Length, &PartLimits),
        carried: &mut Vec<Item>,
        moved_on: bool,
    ) -> SplitCell {
        let limits = PartLimits {
            limit: row_limits.limit - slot.margins.bottom,
            next_top: row_limits.next_top + slot.margins.top,
            // Only `NO_LIMIT` reaches the bound, and it stays there.
            later_limit: row_limits.later_limit.saturating_sub(slot.margins.bottom),
            top_inset: row_limits.top_inset.map(|i| i + slot.margins.top),
            bottom_inset: row_limits.bottom_inset + slot.margins.bottom,
            base_step: row_limits.base_step,
            wrap_tops: row_limits.wrap_tops,
            base_notes: row_limits.base_notes,
            defer_first_notes: row_limits.defer_first_notes,
            band_span: (!slot.floating).then_some((slot.left, slot.right)),
            keep_first_line: row_limits.keep_first_line,
            fn_caps: row_limits.cell_fn_caps(slot.margins.bottom),
        };
        let (first, drawn) = (self.items.len(), self.items.count());
        let (bottom, fragment) = self.fragment_content(slot, top, limits, moved_on);
        let fn_overflow = fragment
            .fn_overflow
            .map(|(s, y)| (s, y + slot.margins.bottom));
        let fn_note_floors = fragment
            .fn_note_floors
            .into_iter()
            .map(|(s, y)| (s, y + slot.margins.bottom))
            .collect();
        // The first part goes to the next page, and the others to the pages after it.
        let mut parts = fragment.parts.into_iter();
        let next_part = parts.next().unwrap_or_default();
        carried.extend(next_part.items);
        match fragment.stop {
            // A line that draws nothing, such as that of an empty paragraph, counts as a line
            // on both sides of the split: it keeps the cell on this page, and it carries the
            // cell on to the next page.
            Some(stop) => {
                let end = stop.y + slot.margins.bottom;
                SplitCell {
                    end,
                    next_end: next_part.bottom,
                    keeps: fragment.kept > 0 || stop.items.saturating_sub(fragment.drawn) > drawn,
                    continues: true,
                    page_part: (!slot.merged_below).then_some((first..self.items.len(), end)),
                    next_notes: next_part.notes,
                    later: parts.collect(),
                    carried_from: next_part.records.start,
                    fn_overflow,
                    fn_note_floors,
                }
            }
            None => SplitCell {
                end: bottom,
                next_end: row_limits.next_top + slot.margins.top + slot.margins.bottom,
                keeps: true,
                continues: false,
                page_part: (!slot.merged_below).then_some((first..self.items.len(), bottom)),
                next_notes: PageNotes::default(),
                later: Vec::new(),
                carried_from: 0,
                fn_overflow,
                fn_note_floors,
            },
        }
    }

    /// Lays out the content of the first cell of a merged region below `top`, as a cell of a
    /// row that splits: the lines that end below `limit`, with the cell's bottom margin, go on
    /// below `base` on the next page. Gives the bottom of the content on this page, and the
    /// part that goes on. `moved_on` is as for [`Self::content`].
    pub(super) fn region_content(
        &mut self,
        slot: &Slot,
        top: Length,
        (limit, base): (Length, Length),
        moved_on: bool,
    ) -> (super::rows::CellBottom, Option<Carried>) {
        self.region_content_with(slot, top, (limit, base), (moved_on, false))
    }

    /// Re-fragments a vertically merged region at the bottom `row_bottom` of the last row on this
    /// page without deducting bottom cell margin at the internal row boundary and while keeping at
    /// least the first line on this page unless widow control moves it.
    pub(super) fn recut_region_content(
        &mut self,
        slot: &Slot,
        top: Length,
        (row_bottom, base): (Length, Length),
    ) -> (super::rows::CellBottom, Option<Carried>) {
        self.region_content_with(slot, top, (row_bottom, base), (false, true))
    }

    fn region_content_with(
        &mut self,
        slot: &Slot,
        top: Length,
        (limit, base): (Length, Length),
        (moved_on, internal_cut): (bool, bool),
    ) -> (super::rows::CellBottom, Option<Carried>) {
        let first_limit = if internal_cut {
            limit
        } else {
            limit - slot.margins.bottom
        };
        let mut limits = PartLimits::fixed(
            first_limit,
            base + slot.margins.top,
            NO_LIMIT,
            self.notes_height(),
        );
        limits.keep_first_line = internal_cut;
        let records = self.output.placed.len();
        let (bottom, mut fragment) = self.fragment_content_bottom(slot, top, limits, moved_on);
        let Some(stop) = fragment.stop else {
            return (bottom, None);
        };
        // The region's content has no later limit, so the part that goes on is its last.
        let last_part = fragment.parts.pop().unwrap_or_default();
        let part = Carried {
            items: last_part.items,
            base,
            bottom: bottom.row,
            records: records..self.output.placed.len(),
            notes: last_part.notes,
        };
        let stop_bottom = if internal_cut {
            stop.y
        } else {
            stop.y + slot.margins.bottom
        };
        (
            super::rows::CellBottom {
                row: stop_bottom,
                align: stop_bottom,
            },
            Some(part),
        )
    }

    /// Lays out the content of a cell below `top`, as [`Self::content`] does, as a cell of a
    /// row that splits, returning its [`super::rows::CellBottom`] and [`Fragment`].
    fn fragment_content_bottom(
        &mut self,
        slot: &Slot,
        top: Length,
        limits: PartLimits,
        moved_on: bool,
    ) -> (super::rows::CellBottom, Fragment) {
        self.fragment = Some(Fragment::new(limits));
        let bottom = self.content(slot, top, moved_on);
        let Some(mut fragment) = self.fragment.take() else {
            return (
                bottom,
                Fragment::new(PartLimits::fixed(
                    Length::ZERO,
                    Length::ZERO,
                    NO_LIMIT,
                    Length::ZERO,
                )),
            );
        };
        if fragment.stop.is_some() {
            for part in &mut fragment.parts {
                part.bottom += slot.margins.bottom;
            }
            let items =
                std::mem::replace(&mut self.items, std::mem::take(&mut fragment.page_items));
            let notes = std::mem::replace(
                &mut self.page_notes,
                std::mem::take(&mut fragment.page_notes),
            );
            fragment.parts.push(Part {
                items: items.into_items(),
                records: fragment.part_start..self.output.placed.len(),
                bottom: bottom.row,
                notes,
            });
        }
        (bottom, fragment)
    }

    /// Lays out the content of a cell below `top`, as [`Self::content`] does, as a cell of a
    /// row that splits, whose parts end and start at `limits`, the cell's margins taken off.
    /// Gives the bottom of the content with the cell's bottom margin, and the cell's fragment:
    /// once the cell stopped on this page, its parts for the pages after it, each with its
    /// bottom and the cell's bottom margin. `moved_on` is as for [`Self::content`].
    fn fragment_content(
        &mut self,
        slot: &Slot,
        top: Length,
        limits: PartLimits,
        moved_on: bool,
    ) -> (Length, Fragment) {
        let (bottom, fragment) = self.fragment_content_bottom(slot, top, limits, moved_on);
        (bottom.row, fragment)
    }

    /// Adds the items of a floating drawing in a table cell, in the order of the text, which
    /// lies in front of the text when `front` is true. No cell clip cuts them. A drawing behind
    /// the text that a shaded paragraph anchors goes into the paragraph's drawings entry, under
    /// its fill, while that entry is among the page items.
    pub(in crate::layout) fn cell_drawing(&mut self, items: Vec<Item>, front: bool) {
        if let Some(fragment) = self.fragment.as_mut().filter(|f| f.stop.is_none()) {
            fragment.drawn += items.len();
        }
        let under_fill =
            (self.drawings_under_fill).filter(|entry| !front && self.items.holds_fills(*entry));
        match under_fill {
            Some(entry) => self.items.put_fills(entry, items),
            None => self.items.push_drawing(items, front),
        }
    }

    /// Whether the active fragment ignores and defers footnotes on its current part (step 0 of
    /// a mode-15+ forced-split whole row).
    pub(in crate::layout) fn fragment_defers_notes(&self) -> bool {
        self.fragment
            .as_ref()
            .is_some_and(|f| f.step() == 0 && f.limits.defer_first_notes)
    }

    /// The lowest bottom of a line in the part being filled of the cell of a row that splits,
    /// for widow control there: the limit of this page while the cell has not yet moved on to
    /// the next page, and on a target that asks, the limit of the later pages once it has.
    pub(in crate::layout) fn carry_limit(&self) -> Option<Length> {
        let fragment = self.fragment.as_ref()?;
        let step = fragment.step();
        if step == 0 {
            return Some(self.fragment_limit_at(&fragment.limits, 0));
        }
        let later = self.fragment_limit_at(&fragment.limits, step);
        decisions::later_part_limit(&self.context.quirks, later).filter(|&later| later != NO_LIMIT)
    }

    /// Which part of the cell of a row that splits the layout fills now: 0 for the part on the
    /// row's first page, then 1, 2 and so on for its later parts; none outside such a cell.
    pub(in crate::layout) fn filled_part(&self) -> Option<usize> {
        self.fragment.as_ref().map(Fragment::step)
    }

    /// Moves the rest of a cell to the next page while its row splits, as for a line below
    /// the limit. A forced break (widow control or `w:keepLines`) always moves even line 0.
    pub(in crate::layout) fn carry_rest(&mut self) {
        let Some((step, limits)) = self.fragment.as_ref().map(|f| (f.step(), f.limits.clone()))
        else {
            return;
        };
        if step == 0 {
            self.advance_fragment_part(&limits, 0);
        } else if self.carry_limit().is_some() && self.y > self.fragment_top_at(&limits, step) {
            self.advance_fragment_part(&limits, step);
        }
    }

    /// Where the items of the line about to be placed lie for its record: carried
    /// ([`FirstItem::Carried`]) when it goes on on the next column or page as part of a row
    /// that splits, its own or that of a cell that holds it.
    pub(in crate::layout) fn record_item(&self) -> FirstItem {
        let stopped = self.fragment.as_ref().is_some_and(Fragment::moved_on);
        if stopped || self.cell_carried {
            FirstItem::Carried
        } else {
            FirstItem::At(self.items.len())
        }
    }

    /// Stops the cell of a row that splits from starting a part for a later page, and gives
    /// the limit to give back to [`Self::release_parts`].
    pub(in crate::layout) fn hold_parts(&mut self) -> Option<Length> {
        self.fragment.as_mut().map(|fragment| {
            fragment.held = true;
            std::mem::replace(&mut fragment.limits.later_limit, NO_LIMIT)
        })
    }

    /// Gives the cell of a row that splits the limit of its later parts back.
    pub(in crate::layout) fn release_parts(&mut self, held: Option<Length>) {
        if let (Some(fragment), Some(limit)) = (self.fragment.as_mut(), held) {
            fragment.limits.later_limit = limit;
            fragment.held = false;
        }
    }

    /// Takes the fragment of the cell of a row that splits while a table in the cell lays out
    /// its rows, which fill the parts of the cell row by row: the table's rows get it, and
    /// [`Self::give_holder_back`] gives it back. A floating table, which holds the later parts
    /// back, leaves it in place.
    pub(super) fn take_holder(&mut self) -> Option<Fragment> {
        self.fragment.take_if(|fragment| !fragment.held)
    }

    /// Gives the cell of a row that splits its fragment back after a table in it.
    pub(super) fn give_holder_back(&mut self, holder: Fragment) {
        self.fragment = Some(holder);
    }

    /// Whether the part of the cell `holder` that is being filled is one for a later page and
    /// holds nothing yet.
    pub(super) fn part_is_new(&self, holder: &Fragment) -> bool {
        self.items.is_empty() && holder.stop.is_some()
    }

    /// Closes the active part of `fragment` at `records`, saves its footnotes alongside its
    /// items, and initializes `self.page_notes` for the next part (carrying a split footnote's
    /// rest when one split on the ended part, or carrying part 0's deferred footnotes onto
    /// part 1 when `defer_first_notes` is set).
    fn finish_fragment_part(&mut self, fragment: &mut Fragment, records: usize) {
        if fragment.stop.is_none() && fragment.limits.defer_first_notes {
            fragment.stop_here(self.y, &mut self.items, PageNotes::default(), records);
            return;
        }
        let ended_notes = std::mem::take(&mut self.page_notes);
        let split_part = ended_notes.part;
        let carried = ended_notes.carried();
        if fragment.stop.is_none() {
            fragment.stop_here(self.y, &mut self.items, ended_notes, records);
        } else {
            fragment.end_later_part(self.y, &mut self.items, ended_notes, records);
        }
        if let Some(part) = split_part {
            self.carry_note_rest(part, &carried);
        }
    }

    /// Advances the active `self.fragment` from part `step` to `step + 1`, keeping the line's
    /// own space before at the top of the new part.
    fn advance_fragment_part(&mut self, limits: &PartLimits, step: usize) {
        let records = self.output.placed.len();
        let before = self.own_space_before;
        let next_top = self.fragment_top_at(limits, step + 1);
        if let Some(mut fragment) = self.fragment.take() {
            self.finish_fragment_part(&mut fragment, records);
            self.fragment = Some(fragment);
        }
        self.move_to_part(next_top, before, limits, step + 1);
    }

    /// Ends the part of the cell `holder` that is being filled, between two rows of a table in
    /// the cell or inside one, as [`Self::carry_line_with_notes`] ends it at a line. `records` is
    /// the number of line records that belong to the parts so far.
    pub(super) fn end_part(&mut self, holder: &mut Fragment, records: usize) {
        let limits = holder.limits.clone();
        let next_step = holder.step() + 1;
        let next_top = self.fragment_top_at(&limits, next_step);
        self.finish_fragment_part(holder, records);
        self.move_to_part(next_top, Length::ZERO, &limits, next_step);
    }

    /// The top of the content of the cell's part that the layout fills now, once a line of a
    /// cell of a row that splits went on to a later part; none before.
    pub(in crate::layout) fn part_top(&self) -> Option<Length> {
        let fragment = self.fragment.as_ref()?;
        let step = fragment.step();
        (step > 0).then(|| self.fragment_top_at(&fragment.limits, step))
    }

    /// The number of the part that the layout fills now of a cell of a row that splits; none
    /// elsewhere.
    pub(in crate::layout) fn part_step(&self) -> Option<usize> {
        self.fragment.as_ref().map(|fragment| fragment.step())
    }

    /// Places a line inside a splitting cell's fragment, keeping its footnotes on the part
    /// where the line lands and splitting the last footnote when part of it fits.
    pub(in crate::layout) fn carry_line_with_notes(
        &mut self,
        line: &Line,
        size: &LineBox,
        after: Length,
    ) {
        let Some((step, limits, note_split, kept)) = self
            .fragment
            .as_ref()
            .map(|f| (f.step(), f.limits.clone(), f.note_split, f.kept))
        else {
            return;
        };
        let cur_limit = self.fragment_limit_at(&limits, step);
        let can_leave = self.fragment_can_leave(&limits, step, note_split, kept);
        if note_split && can_leave {
            self.advance_and_add_fragment_notes(line, size, after, &limits, step);
            return;
        }
        let line_bottom = self.y + size.height + after;
        let (notes, room) = self.new_notes(line);
        let slack = self.note_trailing_slack(&notes);
        let defer = step == 0 && limits.defer_first_notes;
        let fit_bottom = if defer {
            line_bottom
        } else {
            line_bottom + room - slack
        };
        let fits_cap = limits.cap_for(step).is_none_or(|cap| line_bottom <= cap);
        if fits_cap && fit_bottom <= cur_limit {
            self.keep_fragment_line(step, notes, (room, slack, size.height, line_bottom));
            return;
        }
        if fits_cap
            && !defer
            && self.try_split_fragment_note((step, cur_limit), (&notes, room), (line_bottom, size))
        {
            return;
        }
        if !can_leave {
            self.keep_fragment_line(step, notes, (room, slack, size.height, line_bottom));
            return;
        }
        if fits_cap && !defer && !notes.is_empty() {
            self.maybe_record_legacy_fn_overflow(&limits, step, line_bottom);
        }
        self.advance_and_add_fragment_notes(line, size, after, &limits, step);
    }

    /// Whether a line on part `step` may move to the next part instead of staying on this part.
    fn fragment_can_leave(
        &self,
        limits: &PartLimits,
        step: usize,
        note_split: bool,
        kept: usize,
    ) -> bool {
        if step == 0 {
            !(limits.keep_first_line && kept == 0)
        } else {
            note_split || self.y > self.fragment_top_at(limits, step)
        }
    }

    /// Records a legacy (`mode < 15`) footnote overflow when a line with footnotes overflows its
    /// part with footnotes yet its own bottom fits above the raw page bottom.
    fn maybe_record_legacy_fn_overflow(
        &mut self,
        limits: &PartLimits,
        step: usize,
        line_bottom: Length,
    ) {
        if self.uses_modern_floating_layout() {
            return;
        }
        if line_bottom <= self.fragment_raw_limit_at(limits, step)
            && let Some(fragment) = self.fragment.as_mut()
        {
            fragment.record_fn_overflow(step, self.y);
        }
    }

    /// Records a line that fits on the current fragment part together with its footnotes.
    fn keep_fragment_line(
        &mut self,
        step: usize,
        notes: Vec<NoteNumber>,
        (room, slack, height, line_bottom): (Length, Length, Length, Length),
    ) {
        if let Some(fragment) = self.fragment.as_mut() {
            if step == 0 {
                fragment.kept += 1;
            }
            if !notes.is_empty() {
                fragment.record_note_floor(step, line_bottom);
            }
        }
        self.add_notes(notes, room);
        self.record_note_slack(self.y + height, slack);
    }

    /// Attempts to keep a line on the current fragment part by splitting its last footnote.
    fn try_split_fragment_note(
        &mut self,
        (step, cur_limit): (usize, Length),
        (notes, room): (&[NoteNumber], Length),
        (line_bottom, size): (Length, &LineBox),
    ) -> bool {
        if room <= Length::ZERO || line_bottom > cur_limit {
            return false;
        }
        let Some((with_part, part)) = self.split_part_for_limit(notes, line_bottom, cur_limit)
        else {
            return false;
        };
        if let Some(fragment) = self.fragment.as_mut() {
            if step == 0 {
                fragment.kept += 1;
            }
            fragment.note_split = true;
            fragment.record_note_floor(step, line_bottom);
        }
        self.keep_part(part);
        self.add_notes(notes.to_vec(), with_part);
        self.record_note_slack(self.y + size.height, part.slack);
        true
    }

    /// Moves a fragment line to the next part and attaches its footnotes on that new part
    /// (splitting the last footnote there if it still overflows a fresh page).
    fn advance_and_add_fragment_notes(
        &mut self,
        line: &Line,
        size: &LineBox,
        after: Length,
        limits: &PartLimits,
        step: usize,
    ) {
        self.advance_fragment_part(limits, step);
        let (notes, room) = self.new_notes(line);
        let new_limit = self.fragment_limit_at(limits, step + 1);
        let line_bottom = self.y + size.height + after;
        let slack = self.note_trailing_slack(&notes);
        if line_bottom + room - slack > new_limit
            && self.try_split_fragment_note(
                (step + 1, new_limit),
                (&notes, room),
                (line_bottom, size),
            )
        {
            return;
        }
        if !notes.is_empty()
            && let Some(fragment) = self.fragment.as_mut()
        {
            fragment.record_note_floor(step + 1, line_bottom);
        }
        self.add_notes(notes, room);
        self.record_note_slack(self.y + size.height, slack);
    }

    /// Moves the cursor to `top`, the text top of a cell's part on a later page in a row that
    /// splits, and then down by `before`, the space before of the line that starts the part.
    /// That text top, a length of whole twips from the page's top, starts the cursor's twips
    /// rest, as the text top of a cell that carries no rest does. The bands and the boxes of the
    /// page that the cell leaves keep no line of the part out, while an inline table cell picks
    /// up the continuation page's own outer wrap bands overlapping its horizontal span.
    fn move_to_part(&mut self, top: Length, before: Length, limits: &PartLimits, next_step: usize) {
        self.bands.clear();
        self.squares.clear();
        if let Some((left, right)) = limits.band_span {
            let ncols = self.columns.len().max(1);
            let total = self.column_index + limits.base_step + next_step;
            let page = self.output.pages.len() + total / ncols;
            let orig_left = self
                .columns
                .get(self.column_index)
                .map_or(Length::ZERO, |c| c.0);
            let next_left = self.columns.get(total % ncols).map_or(orig_left, |c| c.0);
            let shift = next_left - orig_left;
            let (bands, _) = self.wraps_for_page(page);
            self.bands.extend(
                bands
                    .into_iter()
                    .filter(|b| b.right > left + shift && b.left < right + shift),
            );
        }
        self.move_to(top);
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        self.start_twips(top);
        self.y += before;
    }
}

/// Whether a row splits with its cells as `cells` lay them out: some line goes on on the next
/// page, and each cell that goes on there keeps a line on this page. A row moves whole when
/// one of its cells that goes on on the next page keeps nothing on this page. A row splits
/// also when only lines that draw nothing, such as empty paragraphs, go on on the next page.
pub(super) fn keeps_lines(cells: &[SplitCell]) -> bool {
    cells.iter().any(|cell| cell.continues) && cells.iter().all(|cell| cell.keeps)
}

/// Computes the next tighter per-part line-bottom cap `(step, cap)` from legacy (`mode < 15`)
/// footnote overflows across `cells`, clamped so it never cuts above a line that already
/// committed a footnote on that part.
fn next_legacy_fn_cap(cells: &[SplitCell], caps: &[(usize, Length)]) -> Option<(usize, Length)> {
    let step = cells
        .iter()
        .filter_map(|cell| cell.fn_overflow.map(|(step, _)| step))
        .min()?;
    let min_top = cells
        .iter()
        .filter_map(|cell| cell.fn_overflow.filter(|&(s, _)| s == step).map(|(_, y)| y))
        .min()?;
    let max_floor = cells
        .iter()
        .flat_map(|cell| &cell.fn_note_floors)
        .filter(|&&(s, _)| s == step)
        .map(|&(_, y)| y)
        .max()
        .unwrap_or(Length::ZERO);
    let new_cap = (min_top - Length::from_units(Length::UNITS_PER_TWIP)).max(max_floor);
    let existing = caps.iter().find_map(|&(s, cap)| (s == step).then_some(cap));
    (new_cap < min_top && existing.is_none_or(|old| new_cap < old)).then_some((step, new_cap))
}

/// The part of a cell of a row that splits that continues `open`, a region whose content goes
/// on on the next page: that content goes to `carried`, below `next`. On this page the cell
/// reaches down to the region's content.
fn region_part(slot: &Slot, open: &Open, next: Length, carried: &mut Vec<Item>) -> SplitCell {
    let close_margin = if slot.merged_below {
        Length::ZERO
    } else {
        slot.margins.bottom
    };
    let Some(part) = &open.carried else {
        return SplitCell {
            end: open.bottom + close_margin,
            next_end: next + slot.margins.top + slot.margins.bottom,
            keeps: true,
            continues: false,
            page_part: None,
            next_notes: PageNotes::default(),
            later: Vec::new(),
            carried_from: 0,
            fn_overflow: None,
            fn_note_floors: Vec::new(),
        };
    };
    let dy = next - part.base;
    let mut items = part.items.clone();
    move_items(&mut items, dy);
    carried.extend(items);
    SplitCell {
        end: open.bottom,
        next_end: part.bottom + dy + close_margin,
        keeps: true,
        continues: true,
        page_part: None,
        next_notes: part.notes.clone(),
        later: Vec::new(),
        carried_from: 0,
        fn_overflow: None,
        fn_note_floors: Vec::new(),
    }
}

/// The entries of the carried content of a cell of a row that split, on the next page, after
/// the fills entry of a region that it starts or goes on with.
type Placed = (Option<FillsEntry>, Range<usize>);

/// The regions that are open below a row that split, on the next page, whose content starts
/// at `next` and whose carried items are the entries of `placed` there, each after the
/// fills entry of a region: those that start in the row or go on through it, each with the
/// bottom of its content on the next page, the entries of that content and its fills
/// entry.
fn next_regions(
    merges: &Merges,
    (slots, cells, placed): (&[Slot], &[SplitCell], &[Placed]),
    next: Length,
) -> Vec<Open> {
    slots
        .iter()
        .zip(cells)
        .zip(placed)
        .filter(|((slot, _), _)| slot.merged_below && flows(slot, merges))
        .map(|((slot, cell), (fills, range))| {
            let align = merges
                .open
                .iter()
                .find(|open| slot.merged_above() && open.first == slot.first)
                .map_or(slot.align(), |open| open.align);
            let bottom = if cell.continues { cell.next_end } else { next };
            Open {
                first: slot.first,
                bottom,
                align_bottom: bottom,
                items: range.clone(),
                fills: *fills,
                align,
                carried: None,
                // The parts of a row that splits show uncut.
                clip: None,
                turned: None,
                start: None,
            }
        })
        .collect()
}

/// Whether the content of the region that `slot` starts or goes on with flows on over a page
/// break: a region of upright text. The regions open above a row that splits are all such
/// regions.
fn flows(slot: &Slot, merges: &Merges) -> bool {
    if slot.merged_above() {
        merges.open.iter().any(|open| open.first == slot.first)
    } else {
        slot.upright()
    }
}
