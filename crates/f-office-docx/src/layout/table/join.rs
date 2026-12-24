//! Joining adjacent tables that Word for Windows lays out as one table (`AdjacentTables::Joined`).
//!
//! The model and text map keep each `Block::Table` separate so block addresses, cell targets, and
//! hit-testing stay unchanged. Only layout and painting share the anchor, row numbering, repeating
//! header rows, and seam borders between consecutive matching tables.

use std::rc::Rc;

use f_office_units::Length;

use super::borders::LineAbove;
use super::columns::CellContent;
use super::line_room;
use super::shape::{PageEdges, Shape, TableGrid};
use crate::body::Block;
use crate::layout::{Column, Layout, RowRests};
use crate::props::Border;
use crate::styles::TableStyle;
use crate::table::{Table, TableAlignment, TableLayout, TablePlacement};

/// The table properties that must match for two adjacent tables to join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::layout) struct JoinKey {
    style: Option<String>,
    layout: Option<TableLayout>,
    right_to_left: bool,
    placement: Option<TablePlacement>,
}

impl JoinKey {
    pub(super) fn of(table: &Table) -> Self {
        Self {
            style: table.props.style.clone(),
            layout: table.props.layout,
            right_to_left: table.props.right_to_left.unwrap_or(false),
            placement: table.props.placement,
        }
    }
}

/// Whether two directly adjacent tables join into one table in Word for Windows.
pub(in crate::layout) fn tables_join(first: &Table, second: &Table) -> bool {
    JoinKey::of(first) == JoinKey::of(second)
}

/// Alignment and indent inherited from the first table of a joined chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TableAnchor {
    pub(super) alignment: Option<TableAlignment>,
    pub(super) indent: Option<Length>,
}

/// Bottom border geometry of one cell in the row immediately above a joined seam or header edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SeamCell {
    pub(super) left: Length,
    pub(super) right: Length,
    pub(super) bottom: Option<Border>,
    pub(super) bottom_space: Length,
    pub(super) left_border: Option<Border>,
    pub(super) right_border: Option<Border>,
}

impl SeamCell {
    pub(super) fn bottom_room(self) -> Length {
        line_room(self.bottom).max(self.bottom_space)
    }

    pub(super) fn overlaps(self, start: Length, end: Length) -> bool {
        let (a, b) = (start.min(end), start.max(end));
        self.left < b && self.right > a
    }
}

/// Snapshot of the last row of a joined table so a following table can draw closing borders on
/// page breaks right at the seam (`t-pages-seam27`) and under overhanging cells (`t-cols3`).
#[derive(Debug)]
pub(super) struct SeamLastRow {
    pub(super) table: Rc<Table>,
    pub(super) style: TableStyle,
    pub(super) column: Column,
    pub(super) least: Vec<Vec<CellContent>>,
    pub(super) join: Box<TableJoin>,
    pub(super) row_index: usize,
}

impl PartialEq for SeamLastRow {
    fn eq(&self, other: &Self) -> bool {
        self.row_index == other.row_index && self.table == other.table
    }
}

/// State carried from the last row of a joined table into row 0 of the next table.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::layout) struct JoinSeam {
    pub(super) page: (usize, usize),
    pub(super) lines: Vec<LineAbove>,
    pub(super) row_twips: Option<RowRests>,
    pub(super) spacing: Option<Length>,
    pub(super) cells: Vec<SeamCell>,
    pub(super) last_row: Option<Rc<SeamLastRow>>,
}

/// Header rows captured from the first table of a joined chain so later tables in the chain
/// repeat them at page breaks instead of their own `tblHeader` rows. Keeps the full table and
/// `least` widths so autofit column widths match the original table.
#[derive(Debug)]
pub(super) struct JoinedHeaders {
    pub(super) table: Rc<Table>,
    pub(super) header_count: usize,
    pub(super) style: TableStyle,
    pub(super) column: Column,
    pub(super) least: Vec<Vec<CellContent>>,
    pub(super) cells: Vec<SeamCell>,
    pub(super) join: Box<TableJoin>,
}

impl PartialEq for JoinedHeaders {
    fn eq(&self, other: &Self) -> bool {
        self.header_count == other.header_count
            && self.table == other.table
            && self.cells == other.cells
            && self.join.row_offset == other.join.row_offset
            && self.join.total_rows == other.join.total_rows
    }
}

/// Per-table join context used by `TableGrid`, `Shape`, border drawing, and `TableFrame`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::layout) struct TableJoin {
    pub(super) row_offset: usize,
    pub(super) total_rows: usize,
    pub(super) continues_after: bool,
    pub(super) anchor: Option<TableAnchor>,
    pub(super) seam: Option<JoinSeam>,
    pub(super) suppress_own_headers: bool,
    pub(super) joined_headers: Option<Rc<JoinedHeaders>>,
}

impl TableJoin {
    pub(super) fn is_default(&self) -> bool {
        self.row_offset == 0
            && self.total_rows == 0
            && !self.continues_after
            && self.anchor.is_none()
            && self.seam.is_none()
            && !self.suppress_own_headers
            && self.joined_headers.is_none()
    }

    pub(super) fn joined_above(&self) -> bool {
        self.seam.is_some()
    }

    pub(super) fn row_count(&self, own: usize) -> usize {
        if self.total_rows > 0 {
            self.total_rows
        } else {
            own
        }
    }

    pub(super) fn seam_for_page(&self, page: (usize, usize)) -> Option<&JoinSeam> {
        self.seam.as_ref().filter(|seam| seam.page == page)
    }

    pub(super) fn has_headers(&self, own_headers: usize, row: usize) -> bool {
        if self.suppress_own_headers {
            self.joined_headers.is_some()
        } else {
            own_headers > 0 && row >= own_headers
        }
    }
}

/// Mutable chain state carried on [`Layout`] between directly adjacent joined inline tables.
#[derive(Clone, Debug)]
pub(in crate::layout) struct JoinedChain {
    key: JoinKey,
    row_offset: usize,
    total_rows: usize,
    anchor: TableAnchor,
    headers: Option<Rc<JoinedHeaders>>,
    seam: Option<JoinSeam>,
}

/// Total row count across `table` and consecutive joining table chunks following it.
pub(in crate::layout) fn chain_total_rows(table: &Table, chunks: &[&[Block]]) -> usize {
    let mut total = table.rows.len();
    for chunk in chunks {
        let Some(Block::Table(next)) = chunk.first() else {
            break;
        };
        if !tables_join(table, next) {
            break;
        }
        total += next.rows.len();
    }
    total
}

/// Captures the seam cell descriptors of row `row` of `grid` resolved with `last_row = false`
/// so a subsequent table treats the boundary as an interior row edge.
pub(super) fn capture_seam_cells(grid: &TableGrid<'_>, row: usize) -> Vec<SeamCell> {
    let spans = grid.spans_of(row);
    let shift = grid.row_shift_of(row);
    let edges = PageEdges::default();
    let borders: Vec<_> = spans
        .iter()
        .map(|span| grid.own_borders(row, *span, edges))
        .collect();
    spans
        .iter()
        .enumerate()
        .map(|(i, span)| {
            let own = borders.get(i).copied().unwrap_or_default();
            let left_x = grid.line_at(span.first) + shift;
            let right_x = grid.line_at(span.end) + shift;
            let (left, right) = (left_x.min(right_x), left_x.max(right_x));
            let (left_b, right_b) = if grid.is_rtl() {
                (own.right, own.left)
            } else {
                (own.left, own.right)
            };
            let bottom_space = grid.own_spaces_of(row, *span).1;
            SeamCell {
                left,
                right,
                bottom: own.bottom,
                bottom_space,
                left_border: left_b,
                right_border: right_b,
            }
        })
        .collect()
}

/// Captures the repeating header rows of the chain's first table if it has `headers > 0`.
pub(super) fn capture_headers(
    table: &Rc<Table>,
    style: &TableStyle,
    column: &Column,
    least: &[Vec<CellContent>],
    shape: &Shape<'_>,
) -> Option<Rc<JoinedHeaders>> {
    let count = shape.grid.headers;
    if count == 0 || count > table.rows.len() {
        return None;
    }
    let cells = capture_seam_cells(&shape.grid, count - 1);
    let join = TableJoin {
        row_offset: 0,
        total_rows: shape.grid.join.total_rows,
        continues_after: true,
        anchor: None,
        seam: None,
        suppress_own_headers: false,
        joined_headers: None,
    };
    Some(Rc::new(JoinedHeaders {
        table: Rc::clone(table),
        header_count: count,
        style: style.clone(),
        column: column.clone(),
        least: least.to_vec(),
        cells,
        join: Box::new(join),
    }))
}

impl Layout<'_> {
    /// Whether `table` can join the inline table immediately following it.
    pub(in crate::layout) fn table_joins_next(&self, table: &Table, next: Option<&Block>) -> bool {
        table.props.placement.is_none()
            && crate::layout::decisions::join_adjacent_tables(&self.context.quirks)
            && matches!(next, Some(Block::Table(next)) if tables_join(table, next))
    }

    /// Computes the [`TableJoin`] for `table`, given `next` and any trailing chunks, consuming
    /// the prior [`JoinedChain`] when compatible or starting a fresh one when `table` joins `next`.
    pub(in crate::layout) fn begin_joined_table(
        &mut self,
        table: &Table,
        next: Option<&Block>,
        rest: &[&[Block]],
    ) -> TableJoin {
        if table.props.placement.is_some()
            || !crate::layout::decisions::join_adjacent_tables(&self.context.quirks)
        {
            self.joined_table_chain = None;
            return TableJoin::default();
        }
        let continues_after = matches!(next, Some(Block::Table(n)) if tables_join(table, n));
        let key = JoinKey::of(table);
        let prior = self.joined_table_chain.take();
        if let Some(chain) = prior.filter(|c| c.key == key) {
            let page = (self.output.pages.len(), self.column_index);
            let seam = chain.seam.filter(|s| s.page == page);
            TableJoin {
                row_offset: chain.row_offset,
                total_rows: chain.total_rows,
                continues_after,
                anchor: Some(chain.anchor),
                seam,
                suppress_own_headers: true,
                joined_headers: chain.headers,
            }
        } else if continues_after {
            TableJoin {
                row_offset: 0,
                total_rows: chain_total_rows(table, rest),
                continues_after: true,
                anchor: None,
                seam: None,
                suppress_own_headers: false,
                joined_headers: None,
            }
        } else {
            TableJoin::default()
        }
    }

    /// Stores the [`JoinedChain`] state left by `table`'s last row for the following joined table.
    pub(super) fn finish_joined_table(
        &mut self,
        table: &Table,
        style: &TableStyle,
        column: &Column,
        least: &[Vec<CellContent>],
        shape: &Shape<'_>,
        seam: Option<JoinSeam>,
    ) {
        if !shape.grid.join.continues_after {
            self.joined_table_chain = None;
            return;
        }
        let anchor = shape.grid.join.anchor.unwrap_or(TableAnchor {
            alignment: shape.grid.props.alignment,
            indent: shape.grid.props.indent,
        });
        let table_rc = (!shape.grid.join.suppress_own_headers || seam.is_some())
            .then(|| Rc::new(table.clone()));
        let headers = if shape.grid.join.suppress_own_headers {
            shape.grid.join.joined_headers.clone()
        } else {
            table_rc
                .as_ref()
                .and_then(|rc| capture_headers(rc, style, column, least, shape))
        };
        let seam = seam.map(|mut seam| {
            if let (Some(rc), Some(row_index)) =
                (table_rc.as_ref(), table.rows.len().checked_sub(1))
            {
                let mut prev_join = shape.grid.join.clone();
                prev_join.seam = None;
                seam.last_row = Some(Rc::new(SeamLastRow {
                    table: Rc::clone(rc),
                    style: style.clone(),
                    column: column.clone(),
                    least: least.to_vec(),
                    join: Box::new(prev_join),
                    row_index,
                }));
            }
            seam
        });
        self.joined_table_chain = Some(JoinedChain {
            key: JoinKey::of(table),
            row_offset: shape.grid.join.row_offset + table.rows.len(),
            total_rows: shape.grid.join.total_rows,
            anchor,
            headers,
            seam,
        });
    }

    /// Clears any pending adjacent-table chain when a non-table block or incompatible break occurs.
    pub(in crate::layout) fn clear_joined_table_chain(&mut self) {
        self.joined_table_chain = None;
    }
}
