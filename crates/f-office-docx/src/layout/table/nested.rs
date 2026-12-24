//! A table in a cell of a row that splits. Its rows fill the parts of the cell, one part for
//! each page, as the rows of a table of the body fill pages: a row that has room stays, a
//! row without room splits between its lines, and a row that cannot split starts the next
//! part. A header row of such a table does not repeat.

use std::ops::Range;

use f_office_units::Length;

use super::borders::RowTop;
use super::merges::Merges;
use super::shape::Above;
use super::split::{Fragment, Part, SplitCell, keeps_lines};
use super::{Shape, Slot, align};
use crate::layout::{Layout, PlacedLine, decisions};

impl Layout<'_> {
    /// Lays out row `index` of a table in a cell of a row that splits, whose fragment is
    /// `holder`.
    pub(super) fn carried_row(
        &mut self,
        shape: &Shape,
        index: usize,
        merges: &mut Merges,
        holder: &mut Fragment,
    ) {
        let mark = self.mark();
        let open = merges.open.clone();
        let top = self.y;
        let new = self.part_is_new(holder);
        // On a target that starts a cell's later part as a page, the row that starts it, and
        // each later part of a row that splits, take the lines of a row that starts a page.
        let later = decisions::nested_part_top(&self.context.quirks, || Above::Nothing);
        if !new && holder.note_split {
            self.finish_carried_part(shape, index, top, merges, later, holder);
            return self.carried_row(shape, index, merges, holder);
        }
        let first = later.filter(|_| new);
        if let Some(above) = first {
            merges.page_start = Some((index, above));
        }
        let height = self.row_at(shape, index, top, merges, holder.moved_on());
        let limit = self.part_limits_of(holder).limit;
        if top + height + shape.foot_border(index) <= limit {
            self.move_to(top + height);
            holder.keep_inner_row();
            return;
        }
        self.rewind(&mark);
        merges.open.clone_from(&open);
        // A row at the top of a part for a later page splits also with `w:cantSplit`: it is
        // taller than the page. A row with vertically merged cells stays whole.
        let slots = shape.slots(index);
        let joined = !open.is_empty() || slots.iter().any(|s| s.merged_above() || s.merged_below);
        let whole = shape
            .grid
            .table
            .rows
            .get(index)
            .is_none_or(|row| row.cant_split);
        // On a target where a row moves whole when its minimum height does not fit, as a row of
        // the body does, it splits only when that height fits in the part.
        let limit = self.part_limits_of(holder).limit;
        let fits = || top + Self::minimum(shape, index) + shape.bottom_border(index) <= limit;
        let minimum =
            new || decisions::whole_nested_rows(&self.context.quirks, fits).unwrap_or(true);
        if !joined
            && (new || !whole)
            && minimum
            && self.split_carried_row(shape, (index, top), (first, later), holder)
        {
            return;
        }
        self.rewind(&mark);
        merges.open = open;
        if new {
            // Nothing of the row has room in a whole part: it stays and runs over.
            let height = self.row_at(shape, index, top, merges, holder.moved_on());
            self.move_to(top + height);
            return;
        }
        self.finish_carried_part(shape, index, top, merges, later, holder);
        self.carried_row(shape, index, merges, holder);
    }

    /// Closes the active part of `holder` before nested row `index` at `top`, advances to the
    /// next part, and resets open vertical merges to start at that new part's top.
    fn finish_carried_part(
        &mut self,
        shape: &Shape,
        index: usize,
        top: Length,
        merges: &mut Merges,
        later: Option<Above>,
        holder: &mut Fragment,
    ) {
        let foot = self.carried_part_foot(shape, index, top);
        // On a target that aligns a merged cell in its part on the page, the content of a
        // region that stays on this part takes its alignment in the region's rows here.
        if let Some(open) = decisions::page_part_merges(&self.context.quirks, &merges.open) {
            for open in open.iter().filter(|open| open.carried.is_none()) {
                let shift = align(open.align, top - open.bottom);
                self.shift(open.items.clone(), self.device.snap(shift));
            }
        }
        self.end_turned_regions(shape, merges, top);
        self.move_to(foot);
        self.end_part(holder, self.output.placed.len());
        // The part after it fills page items of its own: each region that goes on resets its
        // bounds to this part's top (so its closing row measures from this part rather than the
        // previous page's bottom) and opens a fills entry before the row for its later cells.
        let base = self.y + Shape::top_part(&Self::next_page_slots(shape, index, later));
        for open in &mut merges.open {
            open.fills = Some(self.items.open_fills());
            let start = self.items.len();
            open.bottom = base;
            open.items = start..start;
        }
    }

    /// Draws the line below the row before row `index`, now the last of its part of the cell, at
    /// `top`, the bottom border of its outer edge, and gives the end of the cell's part: `top`,
    /// or below that line where the target closes the part as a page's foot.
    fn carried_part_foot(&mut self, shape: &Shape, index: usize, top: Length) -> Length {
        let Some(above) = index
            .checked_sub(1)
            .filter(|_| shape.grid.spacing().is_none())
        else {
            return top;
        };
        let room = shape.foot_border(above);
        if let Some(room) = decisions::nested_part_foot(&self.context.quirks, room) {
            self.page_foot_line(shape, above, top);
            return top + room;
        }
        for slot in shape.slots(above) {
            self.bottom_line(slot, top);
        }
        top
    }

    /// Splits row `index` of a table in a cell between the part of the cell that is being
    /// filled and the parts after it, as [`Self::split_row`] splits a row between pages, with
    /// what lies above its part here and above its later parts (`first`, `later`; the row before
    /// it where none). Says whether a line of each cell that goes on stays in the part being
    /// filled.
    fn split_carried_row(
        &mut self,
        shape: &Shape,
        (index, top): (usize, Length),
        (first, later): (Option<Above>, Option<Above>),
        holder: &mut Fragment,
    ) -> bool {
        let holder_limits = self.part_limits_of(holder);
        let records = self.output.placed.len();
        let here = Self::next_page_slots(shape, index, first);
        let slots = &*here;
        let border = Shape::top_part(slots);
        let later_slots = Self::next_page_slots(shape, index, later);
        let later_border = Shape::top_part(&later_slots);
        let below = shape.bottom_border(index);
        // Only `NO_LIMIT` reaches the bound, and it stays there.
        let row_limits = super::split::PartLimits {
            limit: holder_limits.limit - below,
            next_top: holder_limits.next_top + later_border,
            later_limit: holder_limits.later_limit.saturating_sub(below),
            top_inset: holder_limits.top_inset.map(|i| i + later_border),
            bottom_inset: holder_limits.bottom_inset + below,
            base_step: holder_limits.base_step,
            wrap_tops: holder_limits.wrap_tops,
            base_notes: holder_limits.base_notes,
            defer_first_notes: holder_limits.defer_first_notes,
            band_span: holder_limits.band_span,
            keep_first_line: holder_limits.keep_first_line,
            fn_caps: Vec::new(),
        };
        let had_note_split = self.page_notes.part.is_some();
        let mut carried = Vec::new();
        let mut cells = Vec::new();
        let mut spans = Vec::new();
        let moved_on = holder.moved_on();
        for slot in slots {
            let from = self.output.placed.len();
            let bounds = (top + border, &row_limits);
            cells.push(self.split_cell(slot, bounds, &mut carried, moved_on));
            spans.push(from..self.output.placed.len());
        }
        let min_end = (top + Self::minimum(shape, index)).min(row_limits.limit);
        if !keeps_lines(&cells) {
            if !had_note_split
                && self.page_notes.part.is_some()
                && cells.iter().all(|cell| cell.keeps)
            {
                let end = self.first_part(slots, &cells, (top, min_end));
                self.move_to(end);
                holder.keep_inner_row();
                holder.note_split = true;
                return true;
            }
            return false;
        }
        let end = self.first_part(slots, &cells, (top, min_end));
        // On a target that ends the cell's part below the line that closes the row's part,
        // each part of the cell ends below the row's bottom line.
        let foot = decisions::nested_part_foot(&self.context.quirks, below).unwrap_or(Length::ZERO);
        self.move_to(end + foot);
        let mut bounds = self.order_records(records, &cells, &spans).into_iter();
        self.end_part(holder, bounds.next().unwrap_or(records));
        let mut top = self.y;
        self.items.append(&mut carried);
        self.merge_split_next_notes(&mut cells);
        let mut end = cells.iter().map(|cell| cell.next_end).max().unwrap_or(top);
        let parts = cells.iter().map(|c| c.later.len()).max().unwrap_or(0);
        for part in 0..parts {
            for slot in later_slots.iter() {
                self.cell_borders(slot, (RowTop::without_rest(top), end), true);
            }
            self.move_to(end + foot);
            self.end_part(holder, bounds.next().unwrap_or(records));
            top = self.y;
            end = self.later_part_of(&mut cells, part, top);
        }
        let end = end.max(top + Self::minimum(shape, index));
        let last = index + 1 == shape.grid.table.rows.len() && !shape.grid.continues_after();
        for slot in later_slots.iter() {
            self.cell_borders(slot, (RowTop::without_rest(top), end), last);
        }
        self.move_to(end);
        true
    }

    /// Ends the part of a row that splits in the part of the cell that is being filled: a
    /// cell that stays whole takes its vertical alignment there, and the cells get their
    /// borders. Gives the bottom of the part.
    fn first_part(
        &mut self,
        slots: &[Slot],
        cells: &[SplitCell],
        (top, min_end): (Length, Length),
    ) -> Length {
        let end = cells
            .iter()
            .map(|cell| cell.end)
            .max()
            .unwrap_or(top)
            .max(min_end);
        for (slot, cell) in slots.iter().zip(cells) {
            if let Some((range, bottom)) = cell.page_part.clone() {
                let shift = align(slot.align(), end - bottom);
                self.shift(range, self.device.snap(shift));
            }
        }
        for slot in slots {
            self.cell_borders(slot, (RowTop::without_rest(top), end), true);
        }
        end
    }

    /// Puts the part `part` of each cell of a row that splits into the part of the outer
    /// cell that starts at `top`, and gives the lowest bottom.
    fn later_part_of(&mut self, cells: &mut [SplitCell], part: usize, top: Length) -> Length {
        let mut end = top;
        for cell in cells {
            if let Some(Part {
                items,
                bottom,
                notes,
                ..
            }) = cell.later.get_mut(part)
            {
                let notes = std::mem::take(notes);
                self.items.append(items);
                end = end.max(*bottom);
                self.merge_page_notes(notes);
            }
        }
        end
    }

    /// Puts the line records from `first` on, those of the cells of a row that split, in the
    /// order of the parts that they belong to: the cells lay out their lines one cell after
    /// the other, and the cell of the outer row keeps the records of each part together.
    /// `spans` are the records of each cell. Gives the number of records at the end of each
    /// part but the last.
    fn order_records(
        &mut self,
        first: usize,
        cells: &[SplitCell],
        spans: &[Range<usize>],
    ) -> Vec<usize> {
        let lines = self.output.placed.split_off(first);
        let mut parts = vec![0_usize; lines.len()];
        for (cell, span) in cells.iter().zip(spans).filter(|(cell, _)| cell.continues) {
            let later = cell.later.iter().map(|part| part.records.start);
            let starts: Vec<usize> = std::iter::once(cell.carried_from).chain(later).collect();
            for (part, start) in starts.iter().enumerate() {
                let stop = starts.get(part + 1).copied().unwrap_or(span.end);
                for record in *start..stop {
                    if let Some(slot) = record.checked_sub(first).and_then(|i| parts.get_mut(i)) {
                        *slot = part + 1;
                    }
                }
            }
        }
        let count = parts.iter().copied().max().unwrap_or(0);
        let mut tagged: Vec<(usize, PlacedLine)> = parts.into_iter().zip(lines).collect();
        tagged.sort_by_key(|(part, _)| *part);
        let mut bounds = Vec::new();
        for part in 0..count {
            let size = tagged.iter().filter(|(of, _)| *of <= part).count();
            bounds.push(first + size);
        }
        self.output
            .placed
            .extend(tagged.into_iter().map(|(_, line)| line));
        bounds
    }
}
