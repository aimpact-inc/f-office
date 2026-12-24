//! The **cell slots** of a recorded layout of the body: for each cell of a table of the body
//! that a row lays out whole on one page, what the layout of the cell's content read from the
//! row and gave back to it, and where its items and its line records stand. After an edit of the
//! text of that one cell, the editable layout lays out the cell's content alone from its slot,
//! and keeps the pages when the cell gives the row what it gave before.

use std::ops::Range;
use std::rc::Rc;

use f_office_paint::Item;
use f_office_units::Length;

use super::borders::RowTop;
use super::row_starts::TableFrame;
use super::rows::{CellBottom, LaidCell};
use super::shape::PageEdges;
use super::{Shape, Slot, Table};
use crate::layout::page_items::BodyPlaces;
use crate::layout::{
    CellFrame, CellRests, FastPathBailout, Layout, MovedTop, PlacedLine, RowRests, decisions,
};
use crate::numbering::ListCounters;

/// Where the items of a cell slot stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CellItems {
    /// While the layout fills the cell's page: the entries of the page's items that hold them.
    Entries(Range<usize>),
    /// Among the finished page's items: the group under the cell's clip that holds each of
    /// them and no other item, by its place.
    Group(usize),
    /// Among the finished page's items: each of them alone, at these places.
    Flat(Range<usize>),
    /// Nowhere that a layout of the cell alone can take: a cell's group holds some of them with
    /// items of another cell, or an item of the cell stands alone between parts of its group.
    Mixed,
}

impl CellItems {
    /// The places among the finished page's items that hold the cell's items: one place for
    /// the cell's group.
    pub(crate) fn places(&self) -> Option<Range<usize>> {
        match self {
            Self::Entries(_) | Self::Mixed => None,
            Self::Group(at) => Some(*at..at + 1),
            Self::Flat(range) => Some(range.clone()),
        }
    }

    /// The places of a finished page's items moved by `delta`, after `delta` items more or fewer
    /// came before them.
    pub(crate) fn moved(&self, delta: isize) -> Self {
        match self {
            Self::Entries(range) => Self::Entries(range.clone()),
            Self::Mixed => Self::Mixed,
            Self::Group(at) => Self::Group(at.saturating_add_signed(delta)),
            Self::Flat(range) => Self::Flat(
                range.start.saturating_add_signed(delta)..range.end.saturating_add_signed(delta),
            ),
        }
    }
}

/// The place of a cell in its row on its page: the row's index, the cell's index among the
/// cells of the row and among the row's slots, what of the table stands above the row on the
/// page, the row's top with
/// its rests, the top of its cells below their top lines, the row's bottom, the part of its
/// height that its height rule leaves out, the cell's text top with the move of its vertical
/// alignment, and the rests that the row carries to its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellRow {
    row: usize,
    cell: usize,
    slot: usize,
    edges: PageEdges,
    top: RowTop,
    inner: Length,
    bottom: Length,
    outside_rule: Length,
    text_top: Length,
    moved: Option<MovedTop>,
    rests: Option<RowRests>,
}

/// What the layout of a cell's content gives its row: its two bottoms, its rests and the
/// second fills over its text lines. A layout of the cell alone that gives the same keeps the
/// row, and the rows after it, as they are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CellGives {
    bottom: CellBottom,
    rests: CellRests,
    line_fills: Vec<Item>,
}

impl CellGives {
    /// What `laid` gives its row.
    fn of(laid: LaidCell) -> (Self, Range<usize>, Range<usize>, bool) {
        let LaidCell {
            items,
            bottom,
            rests,
            lines,
            notes,
            line_fills,
            ..
        } = laid;
        let gives = Self {
            bottom,
            rests,
            line_fills,
        };
        (gives, items, lines, notes)
    }
}

/// A **cell slot**: the record of one cell of a table of the body that its row lays out whole
/// on one page.
#[derive(Clone, Debug)]
pub(crate) struct CellSlot {
    place: CellRow,
    frame: Rc<TableFrame>,
    gives: CellGives,
    /// The list counters before and after the cell, when its content changed them.
    numbering: Option<Box<(ListCounters, ListCounters)>>,
    /// Where the cell's items stand on its page.
    pub(crate) items: CellItems,
    /// The cell's line records, among those of the layout.
    pub(crate) lines: Range<usize>,
}

impl CellSlot {
    /// The number of the cell's table among the tables that the layout laid out.
    pub(crate) fn table_number(&self) -> usize {
        self.frame.table_number()
    }

    /// The index of the cell's row in its table.
    pub(crate) const fn row(&self) -> usize {
        self.place.row
    }

    /// The index of the cell among the cells of its row.
    pub(crate) const fn cell(&self) -> usize {
        self.place.cell
    }

    /// The band of the page from the top of the cell's row to its bottom.
    pub(crate) const fn row_band(&self) -> (Length, Length) {
        (self.place.top.at, self.place.bottom)
    }
}

/// A cell of a row of a table of the body as the row laid it out: the cell, its index among the
/// row's slots, its entries and line records, what it gives its row, whether it added notes, the
/// move of its vertical alignment and its list counters where it changed them.
pub(super) struct RowCell<'a, 's, 't> {
    pub(super) slot: &'s Slot<'t>,
    pub(super) index: usize,
    pub(super) items: Range<usize>,
    pub(super) lines: Range<usize>,
    pub(super) gives: (CellBottom, CellRests, &'a [Item]),
    pub(super) notes: bool,
    pub(super) shift: (Length, Option<MovedTop>),
    pub(super) numbering: Option<Box<(ListCounters, ListCounters)>>,
}

/// The geometry of a row of a table of the body as the row laid it out: its index, what of the
/// table stands above it on its page, its top with its rests, the top of its cells below their
/// top lines, its bottom, the part of its height that its height rule leaves out, and the rests
/// that it carries to its cells.
pub(super) struct RowPlace {
    pub(super) index: usize,
    pub(super) edges: PageEdges,
    pub(super) top: RowTop,
    pub(super) inner: Length,
    pub(super) bottom: Length,
    pub(super) outside_rule: Length,
    pub(super) rests: Option<RowRests>,
}

/// The layout of the content of one cell alone from its slot: the items of its page, grouped
/// under the cell's clip where the target cuts what a cell draws, whether they are one group
/// that holds each of the cell's items, what the cell gives its row, its line records, whether
/// it added notes, and whether the list counters after it are those after the cell of the slot.
pub(crate) struct CellAlone {
    pub(crate) items: Vec<Item>,
    pub(crate) grouped: bool,
    gives: CellGives,
    pub(crate) lines: Vec<PlacedLine>,
    notes: bool,
    counters_kept: bool,
}

impl CellAlone {
    /// Why the layout of the cell alone does not keep what its slot `slot` kept: notes, another
    /// bottom or other rests, other fills over its lines, or other list counters after it;
    /// `None` when it keeps them.
    pub(crate) fn kept_by(&self, slot: &CellSlot) -> Option<FastPathBailout> {
        let height_kept =
            self.gives.bottom == slot.gives.bottom && self.gives.rests == slot.gives.rests;
        [
            (!self.notes, FastPathBailout::Notes),
            (height_kept, FastPathBailout::HeightChanged),
            (
                self.gives.line_fills == slot.gives.line_fills,
                FastPathBailout::LineBoxesChanged,
            ),
            (self.counters_kept, FastPathBailout::NumberingChanged),
        ]
        .into_iter()
        .find_map(|(kept, bailout)| (!kept).then_some(bailout))
    }
}

/// The frame of the lines of `slot`'s cell in a row from `top` down to `bottom`, whose height
/// rule leaves `outside_rule` out of its height.
pub(super) fn own_frame(
    slot: &Slot,
    (top, bottom, outside_rule): (Length, Length, Length),
) -> CellFrame {
    CellFrame::new((slot.left, slot.right), (top, bottom), 1, outside_rule)
}

impl Layout<'_> {
    /// Whether `table`, the table of `slot` after an edit of the text of its cell, keeps the
    /// columns of the slot's table ([`Self::keeps_frame_columns`]).
    pub(crate) fn keeps_cell_columns(&mut self, table: &Table, slot: &CellSlot) -> bool {
        self.keeps_frame_columns(table, &slot.frame)
    }

    /// Whether the layout notes the cell slots of the rows that it lays out now: those of a
    /// table of the body whose rows stop at the pages that start between them, as a recorded
    /// layout of the body lays them out, outside the part of a row that splits.
    pub(super) fn cell_slots_on(&self) -> bool {
        self.fragment.is_none()
            && self.column.cell.is_none()
            && self
                .row_starts
                .frame()
                .is_some_and(|frame| frame.table_number() == self.table_number)
    }

    /// Notes the slot of `cell`, a cell of the row at `row` of the table of `shape`, when the
    /// layout notes cell slots and the row lays out the cell's content whole: a cell that is
    /// upright, outside every merged region, with no deleted mark, no notes and nothing that
    /// goes on to the next page, below a row that no header repeats, beside no band of a
    /// floating object.
    pub(super) fn note_cell_slot(
        &mut self,
        shape: &Shape,
        row: &RowPlace,
        cell: RowCell<'_, '_, '_>,
    ) {
        let Some(frame) = self.row_starts.frame().filter(|_| self.cell_slots_on()) else {
            return;
        };
        let slot = cell.slot;
        let header = (shape.grid.table.rows.get(row.index)).is_none_or(|row| row.header);
        let whole = slot.upright()
            && !slot.merged_above()
            && !slot.merged_below
            && slot.cell.deletion.is_none()
            && !cell.notes
            && !self.cell_carried
            && self.cell_bands(slot).is_empty();
        if header || !whole {
            return;
        }
        let cells = shape.grid.table.rows.get(row.index).map(|row| &row.cells);
        let Some(index) =
            cells.and_then(|cells| cells.iter().position(|cell| std::ptr::eq(cell, slot.cell)))
        else {
            return;
        };
        let (bottom, rests, line_fills) = cell.gives;
        let noted = CellSlot {
            place: CellRow {
                row: row.index,
                cell: index,
                slot: cell.index,
                edges: row.edges,
                top: row.top,
                inner: row.inner,
                bottom: row.bottom,
                outside_rule: row.outside_rule,
                text_top: row.inner + cell.shift.0,
                moved: cell.shift.1,
                rests: row.rests,
            },
            frame: Rc::clone(frame),
            gives: CellGives {
                bottom,
                rests,
                line_fills: line_fills.to_vec(),
            },
            numbering: cell.numbering,
            items: CellItems::Entries(cell.items),
            lines: cell.lines,
        };
        let page = self.output.pages.len();
        self.output.cell_slots.push((page, noted));
    }

    /// The flat items, among those of the body entries, of each cell slot of the page being
    /// filled whose items wait for their places, by the slot's index: the fills entries before
    /// a cell are full once the page is. A flat item is one item of an entry, a group of the
    /// dashes of a line too, as the walk of the cells' clips counts them.
    pub(in crate::layout) fn cell_slots_flat(&self) -> Vec<(usize, Range<usize>)> {
        let page = self.output.pages.len();
        let slots = self.output.cell_slots.iter().enumerate().rev();
        slots
            .take_while(|(_, (at, _))| *at == page)
            .filter_map(|(index, (_, slot))| match &slot.items {
                CellItems::Entries(entries) => {
                    Some((index, self.items.flat_range(entries.clone())?))
                }
                CellItems::Group(_) | CellItems::Flat(_) | CellItems::Mixed => None,
            })
            .collect()
    }

    /// Puts the items of the cell slots `flat`, as [`Self::cell_slots_flat`] gave them, at
    /// their places among the items of the page just finished, as `body` gives them: the
    /// group of each cell's items, or each item alone.
    pub(in crate::layout) fn place_cell_slots(
        &mut self,
        flat: Vec<(usize, Range<usize>)>,
        body: &BodyPlaces,
    ) {
        for (index, items) in flat {
            let place = match body.cell_group(&items) {
                Some(at) => CellItems::Group(at),
                None => body.range(items).map_or(CellItems::Mixed, CellItems::Flat),
            };
            if let Some((_, slot)) = self.output.cell_slots.get_mut(index) {
                slot.items = place;
            }
        }
    }

    /// Lays out the content of the cell of `slot` in `table`, the table of the slot's frame
    /// or that table after an edit of the text of that cell, alone from the slot, on a layout
    /// that stands in the section of the cell's page: in the slot's place in the row, with the
    /// list counters before the cell. Its items come grouped as those of the finished page,
    /// where the target cuts what a cell draws, and its lines carry the cell's frame. `None`
    /// when the table has no such cell.
    pub(crate) fn lay_out_cell_alone(
        &mut self,
        table: &Table,
        slot: &CellSlot,
    ) -> Option<CellAlone> {
        let frame = &slot.frame;
        let place = slot.place;
        let column = frame.place_column();
        self.column = column.clone();
        self.table_number = frame.table_number();
        self.table_prev_style = frame.table_prev().cloned();
        if let Some((before, _)) = slot.numbering.as_deref() {
            self.numbering.restore_counters(before);
        }
        let unchanged = slot
            .numbering
            .is_none()
            .then(|| self.numbering.counters().clone());
        let style = self.styles.table(table.props.style.as_deref());
        let join = frame.join().cloned().unwrap_or_default();
        let shape = Shape::new_with_join(
            table,
            style,
            &column,
            &self.shape_context(),
            frame.least(),
            join,
        );
        let slots = shape.slots_at(place.row, place.edges);
        let cell = slots.get(place.slot).filter(|cell| {
            table
                .rows
                .get(place.row)
                .and_then(|row| row.cells.get(place.cell))
                .is_some_and(|own| std::ptr::eq(own, cell.cell))
        })?;
        self.table_twips.row = place.rests;
        let laid = self.cell_content(cell, (place.text_top, place.moved), (None, false));
        let (gives, items, lines, notes) = CellGives::of(laid);
        let row = (place.top, place.inner, place.bottom);
        if decisions::clipped_cells(&self.context.quirks, cell).is_some() {
            self.clip_cell((&shape, place.row), cell, items.clone(), row);
        }
        let own = own_frame(cell, (place.top.at, place.bottom, place.outside_rule));
        self.frame_lines(lines, self.cell_place(cell), Some(own));
        let flat = self.items.flat_range(items)?;
        let counters_kept = match (&unchanged, slot.numbering.as_deref()) {
            (Some(before), _) => before == self.numbering.counters(),
            (None, Some((_, after))) => after == self.numbering.counters(),
            (None, None) => false,
        };
        let (taken, places) = self.items.take();
        let grouped = taken.len() == 1 && places.cell_group(&flat) == Some(0);
        Some(CellAlone {
            items: taken,
            grouped,
            gives,
            lines: std::mem::take(&mut self.output.placed),
            notes,
            counters_kept,
        })
    }
}
