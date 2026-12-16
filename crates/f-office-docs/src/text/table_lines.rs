//! The lines of a table's grid near a point of a page that the pointer can take and drag
//! (**Table line**): the line on the right side of each cell, from the top of its row to the
//! bottom of its last row, and the line below each row, across its cells. They come from the
//! frames of the cells that the lines of the body's text map carry ([`f_office::CellFrame`]),
//! so a cell of a row that splits between pages offers none.

use std::collections::HashSet;

use f_office::{CellPlace, TextStory};

use super::{Frame, Line, TextPlace, Texts};

/// Which way a table line runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TableLineKind {
    /// The line on the right side of a cell, between two columns or at the table's right edge:
    /// it runs down the page and moves across it.
    Column,
    /// The line below a row: it runs across the page and moves down it.
    Row,
}

/// A line of a table's grid that the pointer can take (**Table line**), in points of its page.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TableLine {
    /// Which way it runs.
    pub kind: TableLineKind,
    /// The index of its page, from 0.
    pub page: usize,
    /// Where it lies: the x of a column line, or the y of a row line.
    pub at: f64,
    /// Where it starts and ends along its run: the top and the bottom of a column line's cell,
    /// or the left and the right of a row line's row.
    pub span: (f64, f64),
    /// What lies before it, the least place that it can move to: the x of the left side of a
    /// column line's cell, or for a row line where it lies for a row height of zero by the
    /// row's height rule (`w:trHeight`): the row's top, and the part of its height that the rule
    /// leaves out, such as its top border and its cell margins. A row line that moves to `y`
    /// sets the rule's height to `y - before`.
    pub before: f64,
    /// For a column line between two cells, the x of the right side of the cell on its right,
    /// the most place that it can move to. None at the table's right edge and for a row line.
    pub after: Option<f64>,
    /// A place in the cell on its left or above it, which names the line to the commands that
    /// move it.
    pub cell: TextPlace,
}

/// A cell of a page's tables with its frame, and the first of its lines on the page.
#[derive(Clone, Copy)]
struct FramedCell<'a> {
    line: &'a Line,
    place: CellPlace,
    frame: Frame,
}

impl FramedCell<'_> {
    /// Whether `other` lies in the same table.
    fn beside(&self, other: &Self) -> bool {
        self.place.table == other.place.table
    }

    /// The place at the start of its first line.
    fn start(&self) -> TextPlace {
        self.line.place(self.line.start)
    }
}

/// How near two places on a page lie that are one place of the grid, in points.
const SAME_PLACE: f64 = 0.01;

impl Texts {
    /// The table line of the body nearest to the point `point` in points of page `page`, within
    /// `reach` points of it, and along its run. None away from the tables of the body.
    pub(crate) fn table_line_at(
        &self,
        page: usize,
        point: (f64, f64),
        reach: f64,
    ) -> Option<TableLine> {
        let cells = self.framed_cells(page);
        let columns = (cells.iter()).filter_map(|cell| column_line(cell, &cells, point, reach));
        let rows = (cells.iter()).filter_map(|cell| row_line(cell, &cells, point, reach));
        columns
            .chain(rows)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, line)| TableLine { page, ..line })
    }

    /// The width of the cell of the body's tables that holds `place`, and the height of its row
    /// by the row's height rule (`w:trHeight`), in points, from the frame of its first line that
    /// holds the place: the height that a **Table line** below the row sets where it lies, and
    /// none for a cell of a merged region over more rows. None away from the body's tables, on
    /// the pages whose text map the viewer lacks, and in a row that splits between pages.
    pub(crate) fn cell_size(&self, place: TextPlace) -> Option<(f64, Option<f64>)> {
        if place.story != TextStory::Body {
            return None;
        }
        let at = place.at;
        let holds = |line: &&Line| {
            line.story == TextStory::Body
                && line.paragraph == at.paragraph
                && line.start <= at.offset
                && at.offset <= line.text_end()
        };
        let frame = (self.given_pages())
            .flat_map(|(_, lines)| lines.iter().filter(holds))
            .find_map(|line| line.frame)?;
        let height = (frame.rows == 1).then_some(frame.bottom - frame.top - frame.outside_rule);
        Some((frame.right - frame.left, height))
    }

    /// The cells of the body's tables on page `page` whose lines carry a frame, each with its
    /// first line there.
    fn framed_cells(&self, page: usize) -> Vec<FramedCell<'_>> {
        let mut seen: HashSet<CellPlace> = HashSet::new();
        let mut cells = Vec::new();
        for line in self.lines(page) {
            let (Some(place), Some(frame)) = (line.cell, line.frame) else {
                continue;
            };
            if line.story == TextStory::Body && seen.insert(place) {
                cells.push(FramedCell { line, place, frame });
            }
        }
        cells
    }
}

/// The line on the right side of `cell` among the cells `cells` of its page, with its distance
/// from the point `(x, y)`, when that lies within `reach` of it and beside the cell.
fn column_line(
    cell: &FramedCell<'_>,
    cells: &[FramedCell<'_>],
    (x, y): (f64, f64),
    reach: f64,
) -> Option<(f64, TableLine)> {
    let frame = cell.frame;
    let distance = (x - frame.right).abs();
    if distance > reach || y < frame.top || y > frame.bottom {
        return None;
    }
    let next = |other: &&FramedCell<'_>| {
        other.beside(cell)
            && (other.frame.left - frame.right).abs() < SAME_PLACE
            && (other.frame.top..=other.frame.bottom).contains(&y)
    };
    let line = TableLine {
        kind: TableLineKind::Column,
        page: 0,
        at: frame.right,
        span: (frame.top, frame.bottom),
        before: frame.left,
        after: cells.iter().find(next).map(|other| other.frame.right),
        cell: cell.start(),
    };
    Some((distance, line))
}

/// The line below the row of `cell` among the cells `cells` of its page, with its distance from
/// the point `(x, y)`, when that lies within `reach` of it and below the cell. A merged region
/// offers the lines of its rows through their other cells.
fn row_line(
    cell: &FramedCell<'_>,
    cells: &[FramedCell<'_>],
    (x, y): (f64, f64),
    reach: f64,
) -> Option<(f64, TableLine)> {
    let frame = cell.frame;
    let distance = (y - frame.bottom).abs();
    if frame.rows != 1 || distance > reach || x < frame.left || x > frame.right {
        return None;
    }
    let row = (cells.iter()).filter(|other| {
        other.beside(cell) && other.place.row == cell.place.row && other.frame.rows == 1
    });
    let span = row.fold((frame.left, frame.right), |(left, right), other| {
        (left.min(other.frame.left), right.max(other.frame.right))
    });
    let line = TableLine {
        kind: TableLineKind::Row,
        page: 0,
        at: frame.bottom,
        span,
        before: frame.top + frame.outside_rule,
        after: None,
        cell: cell.start(),
    };
    Some((distance, line))
}

#[cfg(test)]
mod tests;
