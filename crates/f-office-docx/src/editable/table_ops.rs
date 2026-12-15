//! Changes of the rows, the columns and the whole of an editable table, and the caret's moves
//! from cell to cell.
//!
//! Only tables that the editor inserted are editable ([`TableNode`]); a table read from a file
//! stays opaque XML, so its merged cells (`w:gridSpan`, `w:vMerge`) are never rewritten. An
//! editable table has no merged cells: every row holds one cell for each grid column, which each
//! operation checks before it changes anything.
//!
//! A new row copies the cells of the row it is made from, and a new column the cells of the
//! column it is made from: their widths and their first paragraph's properties, with empty text.
//! The other columns keep their widths, so a new column widens the table and a deleted one makes
//! it narrower.

use std::ops::RangeInclusive;

use super::nodes::{
    BlockNode, DocPosition, DocRange, EditRefusal, ParagraphNode, StoryId, TableCellNode,
    TableEdit, TableNode, TableRowNode,
};
use super::ops::next_paragraph_props;
use super::{EditableDoc, NodeLoc};

/// The cells of one editable table that a selection covers.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CellSpan {
    story: StoryId,
    /// The table's top-level block index in its story.
    block_idx: usize,
    /// The rows from the selection's first row to its last.
    rows: RangeInclusive<usize>,
    /// The columns from the selection's first column to its last.
    columns: RangeInclusive<usize>,
}

/// One cell of an editable table: its row and its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellAt {
    block_idx: usize,
    row: usize,
    col: usize,
}

/// The refusal of a table edit or a cell move whose caret is not in an editable table.
fn not_in_table() -> EditRefusal {
    EditRefusal::InvalidArgument("Place the cursor in a table first.".to_owned())
}

impl EditableDoc {
    /// Applies `edit` to the editable table that holds `range`, at the rows and the columns that
    /// `range` covers, and returns the caret's new place: the first new cell for an insert, the
    /// cell that takes the place of the first deleted one for a delete, and the start of the
    /// block after the table when the table goes.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidArgument`] when `range` is not inside one editable table,
    /// when the table's rows do not each hold one cell for each grid column, when changes are
    /// tracked, or when deleting the table would leave its story without an editable block;
    /// position refusals when `range` names no paragraph of the document, and
    /// [`EditRefusal::CrossStorySelection`] when its ends lie in two stories.
    pub fn edit_table(
        &mut self,
        range: DocRange,
        edit: TableEdit,
    ) -> Result<DocPosition, EditRefusal> {
        let span = self.cell_span(range)?;
        if self.track_changes.is_some() {
            return Err(EditRefusal::InvalidArgument(
                "Rows, columns and tables cannot be changed while changes are tracked.".to_owned(),
            ));
        }
        let mut table = self.table_at(span.story, span.block_idx)?.clone();
        let width = table.col_widths_twips.len();
        if table.rows.iter().any(|row| row.cells.len() != width) {
            return Err(EditRefusal::InvalidArgument(
                "The cells of this table do not form a grid.".to_owned(),
            ));
        }
        let (first_row, last_row) = (*span.rows.start(), *span.rows.end());
        let (first_col, last_col) = (*span.columns.start(), *span.columns.end());
        let caret = match edit {
            TableEdit::InsertRowAbove => {
                self.insert_rows(&mut table, span.rows.clone(), first_row);
                (first_row, first_col)
            }
            TableEdit::InsertRowBelow => {
                self.insert_rows(&mut table, span.rows.clone(), last_row + 1);
                (last_row + 1, first_col)
            }
            TableEdit::InsertColumnLeft => {
                self.insert_columns(&mut table, span.columns.clone(), first_col);
                (first_row, first_col)
            }
            TableEdit::InsertColumnRight => {
                self.insert_columns(&mut table, span.columns.clone(), last_col + 1);
                (first_row, last_col + 1)
            }
            TableEdit::DeleteRow if span.rows.clone().count() < table.rows.len() => {
                table.rows.drain(span.rows.clone());
                (first_row.min(table.rows.len() - 1), first_col)
            }
            TableEdit::DeleteColumn if span.columns.clone().count() < width => {
                table.col_widths_twips.drain(span.columns.clone());
                for row in &mut table.rows {
                    row.cells.drain(span.columns.clone());
                }
                (
                    first_row,
                    first_col.min(width - span.columns.clone().count() - 1),
                )
            }
            TableEdit::DeleteRow | TableEdit::DeleteColumn | TableEdit::DeleteTable => {
                return self.delete_table_block(span.story, span.block_idx);
            }
        };
        let place =
            cell_start(&table, span.story, caret.0, caret.1).ok_or(EditRefusal::InvalidPosition)?;
        table.dirty = true;
        if let Some(story) = self.stories.get_mut(&span.story) {
            story.splice_blocks(
                span.block_idx..span.block_idx + 1,
                vec![BlockNode::Table(table)],
            );
        }
        self.mark_story_dirty(span.story);
        Ok(place)
    }

    /// The contents of the cell after the one that holds `pos`, in reading order (along the row,
    /// then the next row's first cell), from the start of its first paragraph to the end of its
    /// last; `None` when `pos` is in the table's last cell or not in an editable table.
    #[must_use]
    pub fn next_cell_contents(&self, pos: DocPosition) -> Option<DocRange> {
        let cell = self.cell_at(pos).ok()?;
        let table = self.table_at(pos.story, cell.block_idx).ok()?;
        let row_len = table.rows.get(cell.row)?.cells.len();
        let (row, col) = if cell.col + 1 < row_len {
            (cell.row, cell.col + 1)
        } else {
            (cell.row + 1, 0)
        };
        cell_contents(table, pos.story, row, col)
    }

    /// The contents of the cell before the one that holds `pos`, in reading order (back along
    /// the row, then the previous row's last cell); `None` when `pos` is in the table's first
    /// cell or not in an editable table.
    #[must_use]
    pub fn previous_cell_contents(&self, pos: DocPosition) -> Option<DocRange> {
        let cell = self.cell_at(pos).ok()?;
        let table = self.table_at(pos.story, cell.block_idx).ok()?;
        let (row, col) = if cell.col > 0 {
            (cell.row, cell.col - 1)
        } else {
            let row = cell.row.checked_sub(1)?;
            (row, table.rows.get(row)?.cells.len().checked_sub(1)?)
        };
        cell_contents(table, pos.story, row, col)
    }

    /// Whether `pos` lies in a cell of an editable table.
    #[must_use]
    pub fn is_in_table_cell(&self, pos: DocPosition) -> bool {
        self.cell_at(pos).is_ok()
    }

    /// The cell that holds `pos`.
    fn cell_at(&self, pos: DocPosition) -> Result<CellAt, EditRefusal> {
        let loc = self
            .stories
            .get(&pos.story)
            .and_then(|story| story.node_loc(pos.node_id))
            .ok_or(EditRefusal::InvalidPosition)?;
        match loc {
            NodeLoc::Cell {
                block_idx,
                row,
                col,
                ..
            } => Ok(CellAt {
                block_idx,
                row,
                col,
            }),
            NodeLoc::Top(_) => {
                // A position on an opaque block refuses as that block does.
                self.paragraph_at_loc(pos.story, loc)?;
                Err(not_in_table())
            }
        }
    }

    /// The cells of one editable table that `range` covers.
    fn cell_span(&self, range: DocRange) -> Result<CellSpan, EditRefusal> {
        if range.anchor.story != range.focus.story {
            return Err(EditRefusal::CrossStorySelection);
        }
        let anchor = self.cell_at(range.anchor)?;
        let focus = self.cell_at(range.focus)?;
        if anchor.block_idx != focus.block_idx {
            return Err(EditRefusal::InvalidArgument(
                "Select cells of one table only.".to_owned(),
            ));
        }
        Ok(CellSpan {
            story: range.anchor.story,
            block_idx: anchor.block_idx,
            rows: anchor.row.min(focus.row)..=anchor.row.max(focus.row),
            columns: anchor.col.min(focus.col)..=anchor.col.max(focus.col),
        })
    }

    /// The editable table at top-level block `block_idx` of `story`.
    fn table_at(&self, story: StoryId, block_idx: usize) -> Result<&TableNode, EditRefusal> {
        match self.block_at(story, block_idx)? {
            BlockNode::Table(table) => Ok(table),
            BlockNode::Paragraph(_) | BlockNode::Opaque(_) => Err(not_in_table()),
        }
    }

    /// Inserts at row index `at` one empty row for each row of `sources`, each a copy of its
    /// source row's cells.
    fn insert_rows(&mut self, table: &mut TableNode, sources: RangeInclusive<usize>, at: usize) {
        let copies: Vec<TableRowNode> = table
            .rows
            .get(sources)
            .unwrap_or_default()
            .iter()
            .map(|row| TableRowNode {
                cells: row.cells.iter().map(|cell| self.empty_cell(cell)).collect(),
            })
            .collect();
        table.rows.splice(at..at, copies);
    }

    /// Inserts at column index `at` one empty column for each column of `sources`, each a copy
    /// of its source column's grid width and cells.
    fn insert_columns(&mut self, table: &mut TableNode, sources: RangeInclusive<usize>, at: usize) {
        let widths = table
            .col_widths_twips
            .get(sources.clone())
            .unwrap_or_default()
            .to_vec();
        table.col_widths_twips.splice(at..at, widths);
        for row in &mut table.rows {
            let copies: Vec<TableCellNode> = row
                .cells
                .get(sources.clone())
                .unwrap_or_default()
                .iter()
                .map(|cell| self.empty_cell(cell))
                .collect();
            row.cells.splice(at..at, copies);
        }
    }

    /// An empty cell with the width of `source` and one paragraph with the properties of
    /// `source`'s first paragraph.
    fn empty_cell(&mut self, source: &TableCellNode) -> TableCellNode {
        let props = source
            .paragraphs
            .first()
            .map_or_default(|para| next_paragraph_props(&para.props, false));
        TableCellNode {
            width_twips: source.width_twips,
            paragraphs: vec![ParagraphNode {
                id: self.alloc_node_id(),
                props,
                children: Vec::new(),
                raw_xml: None,
                dirty: true,
            }],
        }
    }

    /// Deletes the table at top-level block `block_idx` of `story` and returns the start of the
    /// block after it, or the end of the block before it when no editable block follows.
    fn delete_table_block(
        &mut self,
        story: StoryId,
        block_idx: usize,
    ) -> Result<DocPosition, EditRefusal> {
        let tree = self
            .stories
            .get(&story)
            .ok_or(EditRefusal::InvalidPosition)?;
        let after = tree
            .blocks
            .get(block_idx + 1..)
            .unwrap_or_default()
            .iter()
            .find_map(|block| block_start(block, story));
        let caret = after
            .or_else(|| {
                tree.blocks
                    .get(..block_idx)
                    .unwrap_or_default()
                    .iter()
                    .rev()
                    .find_map(|block| block_end(block, story))
            })
            .ok_or_else(|| {
                EditRefusal::InvalidArgument(
                    "The table cannot be deleted because no text would remain.".to_owned(),
                )
            })?;
        if let Some(tree) = self.stories.get_mut(&story) {
            tree.drain_blocks(block_idx..=block_idx);
        }
        self.mark_story_dirty(story);
        Ok(caret)
    }
}

/// The start of the first paragraph of cell (`row`, `col`) of `table`.
fn cell_start(table: &TableNode, story: StoryId, row: usize, col: usize) -> Option<DocPosition> {
    cell_contents(table, story, row, col).map(|range| range.anchor)
}

/// The contents of cell (`row`, `col`) of `table`: from the start of its first paragraph to the
/// end of its last.
fn cell_contents(table: &TableNode, story: StoryId, row: usize, col: usize) -> Option<DocRange> {
    let cell = table.rows.get(row)?.cells.get(col)?;
    let first = cell.paragraphs.first()?;
    let last = cell.paragraphs.last()?;
    Some(DocRange::new(
        DocPosition::new(story, first.id, 0),
        DocPosition::new(story, last.id, last.text_len()),
    ))
}

/// The first editable place of `block`, if it has one.
fn block_start(block: &BlockNode, story: StoryId) -> Option<DocPosition> {
    match block {
        BlockNode::Paragraph(para) => Some(DocPosition::new(story, para.id, 0)),
        BlockNode::Table(table) => table
            .paragraphs()
            .next()
            .map(|para| DocPosition::new(story, para.id, 0)),
        BlockNode::Opaque(_) => None,
    }
}

/// The last editable place of `block`, if it has one.
fn block_end(block: &BlockNode, story: StoryId) -> Option<DocPosition> {
    match block {
        BlockNode::Paragraph(para) => Some(DocPosition::new(story, para.id, para.text_len())),
        BlockNode::Table(table) => table
            .paragraphs()
            .last()
            .map(|para| DocPosition::new(story, para.id, para.text_len())),
        BlockNode::Opaque(_) => None,
    }
}
