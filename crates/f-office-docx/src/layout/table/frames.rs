//! The frames of a table's cells on their pages (**Cell frame**), which the lines of each upright
//! cell carry for an editor's handles of the table's grid lines. A row gives the lines of each
//! cell that it holds whole the cell's frame when it ends; a merged region gives its lines the
//! frame over all of its rows when its last row ends on the page where its content stands. A
//! row that splits between pages, and a region whose content goes on to the next page, give
//! their lines none.

use std::ops::Range;

use f_office_units::Length;

use super::Slot;
use super::merges::Open;
use crate::layout::{CellFrame, CellPlace, Layout};

impl Layout<'_> {
    /// Gives the lines of each upright cell of a row whose cells are `slots`, which stands from
    /// `top` down to `bottom` and whose height rule leaves `outside_rule` out of its height, the
    /// cell's frame: the lines that the cell placed, `records`. The cells of a merged region
    /// wait for its end ([`Self::frame_regions`]).
    pub(super) fn frame_cells(
        &mut self,
        slots: &[Slot],
        records: &[(Range<usize>, bool)],
        (top, bottom, outside_rule): (Length, Length, Length),
    ) {
        for (slot, (lines, _)) in slots.iter().zip(records) {
            if slot.merged_below || slot.merged_above() || !slot.upright() {
                continue;
            }
            let frame = super::cell_slots::own_frame(slot, (top, bottom, outside_rule));
            self.frame_lines(lines.clone(), self.cell_place(slot), Some(frame));
        }
    }

    /// Gives the lines of each merged region of `closed`, which end in row `index` at `bottom`,
    /// a row whose height rule leaves `outside_rule` out of its height, the region's frame, when
    /// its content stands where it was laid out: on this page, with none of it going on to the
    /// next.
    pub(super) fn frame_regions(
        &mut self,
        closed: &[Open],
        index: usize,
        (bottom, outside_rule): (Length, Length),
    ) {
        let page = self.output.pages.len();
        for region in closed {
            let Some(start) = (region.start.as_ref())
                .filter(|start| start.pages == page && region.carried.is_none())
            else {
                continue;
            };
            let rows = index.saturating_sub(start.row) + 1;
            let frame = CellFrame::new(start.sides, (start.row_top, bottom), rows, outside_rule);
            let place = self.region_place(start.row, region.first);
            self.frame_lines(start.records.clone(), place, Some(frame));
        }
    }

    /// Takes the frames from the lines of the merged regions `open`, which are open again after
    /// a trial of the row that closed them: a region gives its lines a frame only when it ends.
    pub(super) fn unframe_regions(&mut self, open: &[Open]) {
        for region in open {
            if let Some(start) = &region.start {
                let place = self.region_place(start.row, region.first);
                self.frame_lines(start.records.clone(), place, None);
            }
        }
    }

    /// The place of the cell of row `row` that starts at grid column `first`, in the table being
    /// laid out.
    const fn region_place(&self, row: usize, first: usize) -> CellPlace {
        CellPlace {
            table: self.table_number,
            row: row + 1,
            column: first + 1,
        }
    }

    /// Sets the frame of each line among the line records `lines` that lies upright in the cell
    /// `place` on this page to `frame`. The lines of a table nested in the cell keep their own.
    pub(super) fn frame_lines(
        &mut self,
        lines: Range<usize>,
        place: CellPlace,
        frame: Option<CellFrame>,
    ) {
        let page = self.output.pages.len();
        for line in self.output.placed.get_mut(lines).into_iter().flatten() {
            if line.cell == Some(place) && line.page == page && line.upright() {
                line.cell_frame = frame.map(Box::new);
            }
        }
    }
}
