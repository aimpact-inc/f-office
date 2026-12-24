//! The pages that start between two rows of a table in the flow of the body (**row checkpoint**).
//! A recorded layout stops at the start of such a page, so that the page gets a checkpoint
//! there, and then goes on with the rows from what the stop holds. A later layout goes on from
//! that checkpoint in the same way, without the rows before it.

use std::rc::Rc;

use f_office_units::Length;

use super::borders::LineAbove;
use super::columns::CellContent;
use super::join::TableJoin;
use super::keeps::Around;
use super::merges::{FirstPart, Merges};
use super::{Shape, Table};
use crate::body::{Block, Content, Paragraph};
use crate::layout::{Column, Layout, Rest, Within};
use crate::numbering::Numbering;

/// How the row that starts a page came to the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowVia {
    /// The chain of kept rows from this row did not fit on the page before, and moved before
    /// the row was laid out: the row is laid out from its start on the page.
    Chain,
    /// The row did not fit at the foot of the page before and did not split there: it stands
    /// where the page starts, or splits there when no line stands above it.
    Moved,
}

/// The place of the text column of the body that holds a table: what the layout of its rows
/// reads of the column, which holds no cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ColumnPlace {
    left: Length,
    width: Length,
    origin: Length,
    in_fixed_table: bool,
}

impl ColumnPlace {
    /// The place of `column`, a text column of the page, or `None` for the column of a cell.
    fn of(column: &Column) -> Option<Self> {
        let page = column.within == Within::Page && column.cell.is_none();
        (page && column.cell_box.is_none()).then_some(Self {
            left: column.left,
            width: column.width,
            origin: column.origin,
            in_fixed_table: column.in_fixed_table,
        })
    }

    /// The column at this place.
    fn column(self) -> Column {
        Column {
            origin: self.origin,
            in_fixed_table: self.in_fixed_table,
            ..Column::page(self.left, self.width)
        }
    }
}

/// What a table of the body takes at its start and keeps for its rows on later pages: the
/// column that it stands in, the widths of its cells' content and of the columns that they
/// give, the list counters before it, the chain of kept paragraphs before it, the style of the
/// paragraph before it, and its number among the tables of its story. Two frames are equal
/// when they give the rows the same columns, whatever their cells' content measured.
#[derive(Debug)]
pub(crate) struct TableFrame {
    column: ColumnPlace,
    least: Vec<Vec<CellContent>>,
    widths: Vec<Length>,
    numbering: Numbering,
    kept_before: bool,
    table_prev: Option<String>,
    outer_table_prev: Option<String>,
    table_number: usize,
    outer_table_number: usize,
    join: Option<TableJoin>,
}

impl TableFrame {
    /// The adjacent-table join context captured at the table's start, if any.
    pub(super) const fn join(&self) -> Option<&TableJoin> {
        self.join.as_ref()
    }

    /// The table's number among the tables of its story.
    pub(crate) const fn table_number(&self) -> usize {
        self.table_number
    }

    /// The text column of the body that holds the table.
    pub(super) fn place_column(&self) -> Column {
        self.column.column()
    }

    /// The style of the paragraph before the table.
    pub(super) const fn table_prev(&self) -> Option<&String> {
        self.table_prev.as_ref()
    }

    /// The widths of the cells' content, as the table measured them at its start.
    pub(super) fn least(&self) -> &[Vec<CellContent>] {
        &self.least
    }
}

impl PartialEq for TableFrame {
    fn eq(&self, other: &Self) -> bool {
        self.column == other.column
            && self.widths == other.widths
            && self.numbering.counters_eq(&other.numbering)
            && self.kept_before == other.kept_before
            && self.table_prev == other.table_prev
            && self.outer_table_prev == other.outer_table_prev
            && self.table_number == other.table_number
            && self.outer_table_number == other.outer_table_number
            && self.join == other.join
    }
}

/// A page that starts between two rows of a table of the body: the row that starts it, how the
/// row came there, whether the row above it is kept with it (or, for the first row, the
/// paragraph before the table), the vertical lines of the row above it, and the table's frame.
#[derive(Clone, Debug)]
pub(crate) struct RowStart {
    row: usize,
    via: RowVia,
    kept_above: bool,
    lines: Vec<LineAbove>,
    frame: Rc<TableFrame>,
}

impl PartialEq for RowStart {
    fn eq(&self, other: &Self) -> bool {
        self.row == other.row
            && self.via == other.via
            && self.kept_above == other.kept_above
            && self.lines == other.lines
            && (Rc::ptr_eq(&self.frame, &other.frame) || self.frame == other.frame)
    }
}

impl RowStart {
    /// The row of its table that starts the page, from 0.
    pub(crate) const fn row(&self) -> usize {
        self.row
    }

    /// The number of the row's table among the tables of its story.
    pub(crate) fn table_number(&self) -> usize {
        self.frame.table_number
    }

    /// The frame of the row's table.
    pub(crate) fn frame(&self) -> &TableFrame {
        &self.frame
    }

    /// Whether the row came to the page in a chain of kept rows, whose place the page before
    /// decided: the chain moved from the row, or a chain from above holds the row.
    pub(crate) const fn in_kept_chain(&self) -> bool {
        matches!(self.via, RowVia::Chain) || self.kept_above
    }
}

/// Where the layout stands with the row checkpoints: whether the tables that it lays out next
/// stop at the pages that start between their rows (a recorded layout of the body), the frame
/// of the table whose rows it lays out when they can stop, and the stop.
#[derive(Debug, Default)]
pub(crate) struct RowStarts {
    on: bool,
    frame: Option<Rc<TableFrame>>,
    stopped: Option<RowStart>,
}

impl RowStarts {
    /// Makes the tables that the layout lays out next stop at the pages that start between
    /// their rows, or not; returns what it was.
    pub(crate) const fn set_on(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.on, on)
    }

    /// Whether the rows stopped at the start of a page.
    pub(crate) const fn stopped(&self) -> bool {
        self.stopped.is_some()
    }

    /// Takes the row start at which the rows stopped.
    pub(crate) const fn take_stop(&mut self) -> Option<RowStart> {
        self.stopped.take()
    }

    /// The frame of the table whose rows the layout lays out now, when they can stop.
    pub(super) const fn frame(&self) -> Option<&Rc<TableFrame>> {
        self.frame.as_ref()
    }

    /// Sets the frame of a table whose rows the layout lays out now, and stops no table that
    /// the rows hold; returns what it replaced, for [`Self::leave`].
    fn enter(&mut self, frame: Option<Rc<TableFrame>>) -> (bool, Option<Rc<TableFrame>>) {
        (
            std::mem::replace(&mut self.on, false),
            std::mem::replace(&mut self.frame, frame),
        )
    }

    /// Puts back what [`Self::enter`] replaced.
    fn leave(&mut self, (on, frame): (bool, Option<Rc<TableFrame>>)) {
        self.on = on;
        self.frame = frame;
    }
}

/// What the start of a table gives its frame.
pub(super) struct TableStart<'a, 't> {
    pub(super) column: &'a Column,
    pub(super) least: &'a [Vec<CellContent>],
    pub(super) shape: &'a Shape<'t>,
    pub(super) numbering: &'a Numbering,
    pub(super) kept_before: bool,
    pub(super) table_prev: Option<&'a String>,
    pub(super) outer_table_prev: Option<&'a String>,
    pub(super) join: Option<TableJoin>,
}

impl Layout<'_> {
    /// The frame of a table of the body that starts now, with the rows that it shows
    /// (`shown`), whose rows the layout stops at the pages that start between them: `None`
    /// when the layout stops no row, or when the table is not in the flow of the body with a
    /// column of its own, hides rows (`hides_rows`), or stands beside a drawing that narrows it
    /// (`narrowed`).
    pub(super) fn table_frame(
        &self,
        (shown, hides_rows): (&Table, bool),
        start: &TableStart<'_, '_>,
        narrowed: bool,
    ) -> Option<Rc<TableFrame>> {
        let in_flow = self.row_starts.on
            && !narrowed
            && !hides_rows
            && shown.props.placement.is_none()
            && self.page.is_none()
            && self.story.is_none()
            && self.fragment.is_none()
            && self.balance.is_none()
            && self.section.columns.count <= 1;
        if !in_flow {
            return None;
        }
        Some(Rc::new(TableFrame {
            column: ColumnPlace::of(start.column)?,
            least: start.least.to_vec(),
            widths: start.shape.grid.column_widths_drawn(),
            numbering: start.numbering.clone(),
            kept_before: start.kept_before,
            table_prev: start.table_prev.cloned(),
            outer_table_prev: start.outer_table_prev.cloned(),
            table_number: self.output.tables + 1,
            outer_table_number: self.table_number,
            join: start.join.clone(),
        }))
    }

    /// Sets the frame of the table whose rows the layout lays out now; returns what it
    /// replaced, for [`Self::leave_table_rows`].
    pub(super) fn enter_table_rows(
        &mut self,
        frame: Option<Rc<TableFrame>>,
    ) -> (bool, Option<Rc<TableFrame>>) {
        self.row_starts.enter(frame)
    }

    /// Puts back what [`Self::enter_table_rows`] replaced.
    pub(super) fn leave_table_rows(&mut self, outer: (bool, Option<Rc<TableFrame>>)) {
        self.row_starts.leave(outer);
    }

    /// Stops the rows of `shape`'s table at the page that starts now, after `next_column`, with
    /// row `index`, which came there `via`, when the table has a frame and nothing of a row
    /// above stays open over the break: no merged region, part of a cell or turned text. The
    /// table must lie where it lay when it started.
    pub(super) fn stops_at_row_start(
        &mut self,
        shape: &Shape,
        (index, via): (usize, RowVia),
        merges: &Merges,
    ) -> bool {
        let Some(frame) = self.row_starts.frame.as_ref() else {
            return false;
        };
        let clear = merges.open.is_empty()
            && merges.cut.is_empty()
            && merges.aligned.is_empty()
            && merges.paginate
            && !merges.fits_by_top
            && merges.first_part == FirstPart::GoesOn
            && merges.moved_whole.is_none()
            && merges.start_part_bottom.is_none()
            && merges.whole_overflow_offset == Length::ZERO
            && merges.start_flow_shift == Length::ZERO;
        let in_place = shape.follows_column()
            && !shape.moved()
            && !shape.grid.continues_after()
            && shape.grid.join.joined_headers.is_none()
            && self.column.cell.is_none()
            && self.fragment.is_none()
            && self.table_number == frame.table_number;
        if !clear || !in_place {
            return false;
        }
        let kept_above = index
            .checked_sub(1)
            .map_or(frame.kept_before, |above| self.row_kept(shape, above));
        self.row_starts.stopped = Some(RowStart {
            row: index,
            via,
            kept_above,
            lines: merges.lines.clone(),
            frame: Rc::clone(frame),
        });
        true
    }

    /// Lays out the rows of `table`, a table of the body whose rows stopped at the start of
    /// the page that starts now with them, from `start`, and ends the table as
    /// [`Self::table`] does, with `rest` the blocks after it. The rows may stop again at a
    /// later page.
    pub(crate) fn table_resumed(&mut self, table: &Table, rest: Rest<'_>, start: &RowStart) {
        let frame = &start.frame;
        let style = self.styles.table(table.props.style.as_deref());
        let column = frame.column.column();
        let mut shape = Shape::new_with_join(
            table,
            style,
            &column,
            &self.shape_context(),
            &frame.least,
            frame.join.clone().unwrap_or_default(),
        );
        self.table_prev_style.clone_from(&frame.table_prev);
        self.table_number = frame.table_number;
        let around = Around {
            column: &column,
            kept_before: frame.kept_before,
            rest,
        };
        let mut merges = Merges {
            paginate: true,
            lines: start.lines.clone(),
            ..Merges::default()
        };
        let outer = self.enter_table_rows(Some(Rc::clone(frame)));
        self.start_row_part(&mut shape, start.row, &mut merges);
        match start.via {
            RowVia::Chain => self.row(&mut shape, start.row, true, &mut merges),
            RowVia::Moved => self.row_on_new_page(&mut shape, start.row, true, &mut merges),
        }
        if !self.row_starts.stopped() {
            self.rows_from(&mut shape, Some(around), &mut merges, start.row + 1);
        }
        self.leave_table_rows(outer);
        if self.row_starts.stopped() {
            return;
        }
        self.end_rows(&shape, frame.outer_table_number);
        self.end_table(
            table,
            &shape,
            (column, frame.outer_table_prev.clone()),
            true,
        );
    }

    /// Whether `table`, after an edit that changed only the content of the cells of its rows,
    /// takes the columns that `frame`, the frame of the table before the edit, holds, so that
    /// the rows that the edit left stay as they lie: its cells' content measured as at the
    /// table's start, in the frame's column from the list counters before the table, gives the
    /// same column widths. The layout must stand in the section of a page of the table. A
    /// table whose cells show text that depends on the page where it is measured, such as a
    /// page number, measures differently there than at its start, and takes no columns from a
    /// frame.
    pub(crate) fn keeps_frame_columns(&mut self, table: &Table, frame: &TableFrame) -> bool {
        if table_shows_place_text(table) {
            return false;
        }
        let style = self.styles.table(table.props.style.as_deref());
        let column = frame.column.column();
        self.column = column.clone();
        self.numbering.clone_from(&frame.numbering);
        let least = self.least_widths_for(table, &style);
        let shape = Shape::new_with_join(
            table,
            style,
            &column,
            &self.shape_context(),
            &least,
            frame.join.clone().unwrap_or_default(),
        );
        shape.grid.column_widths_drawn() == frame.widths
    }
}

/// Whether a cell of `table`, or of a table in one, shows the text of a field that depends on
/// where it stands: the page number or count, or the text of a paragraph of a style before it.
/// The paragraphs that a cell keeps from a tracked deletion count too: they are measured.
fn table_shows_place_text(table: &Table) -> bool {
    table.rows.iter().flat_map(|row| &row.cells).any(|cell| {
        cell.deleted_paragraphs.iter().any(shows_place_text)
            || cell.blocks.iter().any(|block| match block {
                Block::Paragraph(paragraph) => shows_place_text(paragraph),
                Block::Table(inner) => table_shows_place_text(inner),
            })
    })
}

/// Whether `paragraph` shows the text of a field that depends on where it stands.
fn shows_place_text(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .flat_map(|run| &run.content)
        .any(|content| {
            matches!(
                content,
                Content::PageNumber | Content::PageCount | Content::StyleRef(_)
            )
        })
}
