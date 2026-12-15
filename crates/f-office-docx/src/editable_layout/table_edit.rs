//! The edits of the content of the cells of a table of the body, such as typing in a cell: the
//! rows that an edit changed, the page from which the layout goes on with them, and the text
//! map of the paragraphs of those rows. The table comes as XML, or read again from the
//! document's source by the change projection.

use std::ops::RangeInclusive;

use f_office_fonts::FontDb;

use super::{DirtyBlocks, EditableLayoutEngine, IncrementalEditUpdate, tail};
use crate::body::{Block, Paragraph};
use crate::layout::{EarlierPass, FastPathBailout, FlowPlace, ReflowReason};
use crate::table::{Cell, Row, Table};
use crate::{ArtPictures, Error, text_addresses};

/// What an edit of a table changed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TableChange {
    /// Nothing that the layout reads.
    Nothing,
    /// The content of the cells of the rows from the first to the last of the range, below the
    /// header rows: the table, its rows and its cells keep their properties and their number.
    Rows(RangeInclusive<usize>),
    /// Something else, such as the table's properties, its grid, the number of its rows, the
    /// properties of a row or a cell, or a header row.
    Table,
}

impl TableChange {
    /// What changed from `old` to `new`, whose paragraphs have the IDs of the paragraphs at the
    /// same places of `old`.
    fn of(old: &Table, new: &Table) -> Self {
        if old.props != new.props
            || old.grid != new.grid
            || old.part != new.part
            || old.rows.len() != new.rows.len()
        {
            return Self::Table;
        }
        let pairs = || old.rows.iter().zip(&new.rows);
        let Some(first) = pairs().position(|(a, b)| a != b) else {
            return Self::Nothing;
        };
        let last = pairs().rposition(|(a, b)| a != b).unwrap_or(first);
        let headers = new.rows.iter().take_while(|row| row.header).count();
        let same_cells = pairs()
            .take(last + 1)
            .skip(first)
            .all(|(a, b)| without_content(a) == without_content(b));
        if first < headers || !same_cells {
            return Self::Table;
        }
        Self::Rows(first..=last)
    }
}

/// `row` with no content in its cells: its properties and those of its cells.
fn without_content(row: &Row) -> Row {
    let mut shell = row.clone();
    for cell in &mut shell.cells {
        cell.blocks.clear();
        cell.deleted_paragraphs.clear();
    }
    shell
}

/// Where the IDs of the paragraphs of an edited table come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeptIds {
    /// From the paragraphs at the same places of the table before the edit.
    ByPlace,
    /// From the reading: each paragraph read from the element of a paragraph before the edit
    /// already has that paragraph's ID.
    AsRead,
}

/// Gives each paragraph of `table` the ID of the paragraph at the same place of `old`, the same
/// row, cell and place among the cell's blocks, also in the tables in cells, when `ids` says so,
/// and each run of a paragraph with the ID of the paragraph at its place the text buffer mark of
/// the run at the same place, so that the rows that the edit left as they were are equal to
/// those of `old`.
fn keep_from(table: &mut Table, old: &Table, ids: KeptIds) {
    for (row, old_row) in table.rows.iter_mut().zip(&old.rows) {
        for (cell, old_cell) in row.cells.iter_mut().zip(&old_row.cells) {
            keep_cell(cell, old_cell, ids);
        }
    }
}

/// [`keep_from`] for the cell `cell`, whose place `old` had before the edit.
fn keep_cell(cell: &mut Cell, old: &Cell, ids: KeptIds) {
    for (block, old_block) in cell.blocks.iter_mut().zip(&old.blocks) {
        match (block, old_block) {
            (Block::Paragraph(paragraph), Block::Paragraph(old)) => {
                keep_paragraph(paragraph, old, ids);
            }
            (Block::Table(inner), Block::Table(old)) => keep_from(inner, old, ids),
            _ => {}
        }
    }
    let deleted = cell.deleted_paragraphs.iter_mut();
    for (paragraph, old) in deleted.zip(&old.deleted_paragraphs) {
        paragraph.id = old.id;
    }
}

/// [`keep_from`] for the paragraph `paragraph`, whose place `old` had before the edit.
fn keep_paragraph(paragraph: &mut Paragraph, old: &Paragraph, ids: KeptIds) {
    if ids == KeptIds::ByPlace {
        paragraph.id = old.id;
    }
    if paragraph.id != old.id {
        return;
    }
    for (run, old_run) in paragraph.runs.iter_mut().zip(&old.runs) {
        run.starts_buffer = old_run.starts_buffer;
    }
}

impl EditableLayoutEngine {
    /// Applies an edit of body table `block_idx` from its serialized `<w:tbl>...</w:tbl>` XML,
    /// such as typing in one of its cells.
    ///
    /// When the edit changed only the content of the cells of rows below the header rows, and
    /// the table keeps its column widths, lays out the table's rows again from the page on
    /// which the first changed row is laid out, and stops once a page that starts after the
    /// last changed row converges with the page before the edit, or pauses past the viewport
    /// horizon. Otherwise lays out the table again from its start.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `table_xml` is not well-formed WordprocessingML or layout fails.
    pub fn update_table(
        &mut self,
        block_idx: usize,
        table_xml: &str,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let Some(Block::Table(old)) = self.parsed.body.blocks.get(block_idx) else {
            return Ok(self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art)));
        };
        let Some(Block::Table(mut table)) = self.parse_single_block(table_xml, "tbl")? else {
            return Ok(self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art)));
        };
        keep_from(&mut table, old, KeptIds::ByPlace);
        Ok(self
            .lay_out_table(block_idx, *table, (fonts, art))
            .off_fast_path(FastPathBailout::NotParagraph))
    }

    /// Puts `table`, the body table `block_idx` as the change projection read it again, in its
    /// place, and lays it out as [`Self::update_table`] does.
    pub(super) fn replace_table(
        &mut self,
        block_idx: usize,
        mut table: Table,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        if let Some(Block::Table(old)) = self.parsed.body.blocks.get(block_idx) {
            keep_from(&mut table, old, KeptIds::AsRead);
        }
        self.lay_out_table(block_idx, table, (fonts, art))
            .off_fast_path(FastPathBailout::NotParagraph)
    }

    /// Puts `table`, whose paragraphs and runs keep the IDs and the text buffer marks of the
    /// body table `block_idx` where the edit left them, in that table's place, and lays out
    /// again the rows that changed, or the whole table.
    fn lay_out_table(
        &mut self,
        block_idx: usize,
        mut table: Table,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let Some(Block::Table(old)) = self.parsed.body.blocks.get(block_idx) else {
            return self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art));
        };
        let mut change = TableChange::of(old, &table);
        if let TableChange::Rows(rows) = &change {
            change = self.mark_changed_rows(block_idx, &mut table, rows);
        }
        let through = match &change {
            TableChange::Nothing => return self.unchanged_update(),
            TableChange::Rows(rows) => FlowPlace::before_row(block_idx, *rows.end()),
            TableChange::Table => FlowPlace::through(block_idx),
        };
        let settled = self.reflow_through_place(through, (fonts, art));
        let update = self.update_table_settled(block_idx, table, &change, (fonts, art));
        tail::merge_updates(settled, update)
    }

    /// Marks the runs of `table`, which takes the place of body table `block_idx` and whose
    /// content an edit changed only in the cells of `rows`, that start a text buffer, and gives
    /// the rows whose layout the edit changes: those of `rows` and those after them through the
    /// last whose marks that the layout reads moved. A document with text boxes marks them
    /// with the rest of its text, which changes the whole table.
    fn mark_changed_rows(
        &self,
        block_idx: usize,
        table: &mut Table,
        rows: &RangeInclusive<usize>,
    ) -> TableChange {
        let with_boxes = self.doc_flags.text_boxes
            || table
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .flat_map(|cell| &cell.blocks)
                .any(crate::buffers::block_has_text_boxes);
        if with_boxes {
            return TableChange::Table;
        }
        let target = |id: &str| super::rel_target_len(&self.rel_target_lens, id);
        let counting = crate::buffers::Counting {
            settings: self.parsed.reader,
            target: &target,
        };
        let mut filled = block_idx
            .checked_sub(1)
            .and_then(|before| self.buffer_fills.get(before).copied())
            .unwrap_or(crate::params::TEXT_BUFFER_FIRST_FILL);
        let moved = crate::buffers::mark_table_rows_from(table, &mut filled, &counting);
        let last = moved.map_or(*rows.end(), |moved| moved.max(*rows.end()));
        TableChange::Rows(*rows.start()..=last)
    }

    /// [`Self::update_table`] once no paragraph or row waits for its layout before the rows that
    /// `change` names.
    fn update_table_settled(
        &mut self,
        block_idx: usize,
        table: Table,
        change: &TableChange,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let rows = match change {
            TableChange::Rows(rows) => *rows.start()..rows.end() + 1,
            TableChange::Nothing | TableChange::Table => 0..table.rows.len(),
        };
        let table_number = self
            .parsed
            .body
            .blocks
            .iter()
            .take(block_idx)
            .filter(|block| matches!(block, Block::Table(_)))
            .count()
            + 1;
        let ((addresses, mut marks), open_after) =
            text_addresses::table_rows_paragraphs(&table, table_number, rows.clone());
        let opened_before = match self.parsed.body.blocks.get(block_idx) {
            Some(Block::Table(old)) => text_addresses::table_rows_leave_link_open(old, rows.end),
            _ => true,
        };
        if let Some(slot) = self.parsed.body.blocks.get_mut(block_idx) {
            *slot = Block::Table(Box::new(table));
        }
        // A hyperlink that runs on past the changed rows gives the paragraphs after them their
        // marks: the text map is read again whole.
        if open_after || opened_before {
            self.mark_buffers_from(block_idx, 1, 1);
            return self.run_full_layout(ReflowReason::OpenLink, (fonts, art));
        }
        for (id, address) in addresses {
            let paragraph_marks = marks.remove(&id);
            self.text_map
                .upsert_paragraph_meta(id, address, paragraph_marks);
        }
        let moved = self.mark_buffers_from(block_idx, 1, 1);
        let (first_dirty, dirty) = match change {
            TableChange::Rows(changed) => self.rows_dirty(block_idx, changed, moved, (fonts, art)),
            TableChange::Nothing | TableChange::Table => (
                FlowPlace::start(block_idx),
                DirtyBlocks::through(block_idx, moved, 0),
            ),
        };
        self.reflow_dirty_range(first_dirty, dirty, (fonts, art))
    }

    /// The place from which the layout of an edit of the content of the cells of rows
    /// `changed` of body table `block_idx` goes on, and what the edit changed, with the last
    /// block whose text buffer marks the edit moved (`moved`).
    fn rows_dirty(
        &mut self,
        block_idx: usize,
        changed: &RangeInclusive<usize>,
        moved: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> (FlowPlace, DirtyBlocks) {
        let (first, last) = (*changed.start(), *changed.end());
        let last_spliced = FlowPlace::before_row(block_idx, last);
        // The paragraphs before the table decide the place of its first row, with the chain of
        // kept blocks that may run into it: an edit of the first row lays out the table from
        // its start.
        let (first_dirty, last_dirty) = if first == 0 {
            (FlowPlace::start(block_idx), last_spliced)
        } else if self.table_columns_hold(block_idx, first, (fonts, art)) {
            (FlowPlace::before_row(block_idx, first), last_spliced)
        } else {
            (FlowPlace::start(block_idx), FlowPlace::through(block_idx))
        };
        let moved_through = moved.map(FlowPlace::through);
        let dirty = DirtyBlocks {
            last_spliced,
            last_dirty: moved_through.map_or(last_dirty, |m| m.max(last_dirty)),
            block_delta: 0,
        };
        (first_dirty, dirty)
    }

    /// Whether a reflow after an edit that changed only the content of the cells of body table
    /// `block_idx` from row `row` on may go on from the page on which that row is laid out: the
    /// checkpoint of that page holds no row start of the table, or the table keeps the columns
    /// that the row start's frame holds.
    fn table_columns_hold(
        &mut self,
        block_idx: usize,
        row: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> bool {
        let Some(page) = self.choose_reflow_start_page(FlowPlace::before_row(block_idx, row))
        else {
            return true;
        };
        let Some(ckpt) = self.checkpoints.get(page).cloned() else {
            return true;
        };
        if ckpt.first_block_idx != block_idx || ckpt.table_row.is_none() {
            return true;
        }
        let (_, _, keeps) = self.with_layout(
            (fonts, art),
            EarlierPass::default(),
            |parsed, _, recorded_notes, _, layout| match parsed.body.blocks.get(block_idx) {
                Some(Block::Table(table)) => {
                    layout.table_keeps_columns((&parsed.body, table), (&ckpt, page), recorded_notes)
                }
                _ => false,
            },
        );
        keeps
    }
}
