//! The sizes of a table that an edit sets: a line of the grid moved, which the columns on its
//! two sides share, the height of a row, and the cell size of a block of cells.

use f_office_xml::NodeKey;

use super::super::super::markup::{check_unlocked, w_child};
use super::super::super::{BlockChange, Refusal};
use super::super::Work;
use super::super::order::{CELL, ROW_PROPERTIES};
use super::{CellBlock, GridCell, GridRow, Located, overlap, width_sum};
use crate::ns::W;
use crate::params::{MAX_EDIT_TABLE_LENGTH, MIN_EDIT_TABLE_COLUMN_WIDTH};

/// Checks that `width` twips is a width of a column of the grid that an edit sets, and gives it.
fn check_column(width: i64) -> Result<i64, Refusal> {
    if (MIN_EDIT_TABLE_COLUMN_WIDTH..=MAX_EDIT_TABLE_LENGTH).contains(&width) {
        Ok(width)
    } else {
        Err(Refusal::InvalidValue)
    }
}

impl Work<'_> {
    /// Moves the line of the grid on which the right side of the cell of `node` lies by
    /// `change` twips: the column on its left grows by the change and the column on its right
    /// shrinks by as much, or at the table's right edge the table's width changes too. The
    /// cells with a side on the line take the widths of their columns.
    pub(super) fn resize_column(&mut self, node: NodeKey, change: i32) -> Result<(), Refusal> {
        if change == 0 {
            return Err(Refusal::InvalidValue);
        }
        let Located {
            table, grid, cell, ..
        } = self.locate(node)?;
        check_unlocked(&self.part, table)?;
        let line = cell.end();
        let left = line.checked_sub(1).ok_or(Refusal::NoSuchElement)?;
        let columns = self.grid_columns(table);
        let mut widths: Vec<i64> = columns.iter().map(|(_, width)| *width).collect();
        let change = i64::from(change);
        let grown = widths.get_mut(left).ok_or(Refusal::NoSuchElement)?;
        *grown = check_column(*grown + change)?;
        match widths.get_mut(line) {
            Some(shrunk) => *shrunk = check_column(*shrunk - change)?,
            None => self.change_table_width(table, change)?,
        }
        let touching = |known: &GridCell| known.start == line || known.end() == line;
        self.write_widths(&grid, &columns, &widths, touching)?;
        self.changes.record(BlockChange::Changed { node: table });
        Ok(())
    }

    /// Sets the height of each row of the block of cells from the cell of `first` to the cell
    /// of `last` to `height` twips, and the width of each cell of its first row to `width`
    /// twips in its last column, which the table's width follows.
    pub(super) fn set_cell_size(
        &mut self,
        (first, last): (NodeKey, NodeKey),
        height: Option<u32>,
        width: Option<u32>,
    ) -> Result<(), Refusal> {
        if height.is_none() && width.is_none() {
            return Err(Refusal::InvalidValue);
        }
        let block = self.cell_block(first, last)?;
        check_unlocked(&self.part, block.table)?;
        if let Some(height) = height {
            let rows = block
                .grid
                .get(block.rows.0..=block.rows.1)
                .unwrap_or_default();
            for row in rows {
                check_unlocked(&self.part, row.node)?;
                self.set_row_height(row.node, height)?;
            }
        }
        if let Some(width) = width {
            self.set_block_width(&block, i64::from(width))?;
        }
        self.changes
            .record(BlockChange::Changed { node: block.table });
        Ok(())
    }

    /// Gives each cell of the first row of `block` the width `width` twips: the change goes to
    /// its last column of the grid, and the table's width changes by the changes' sum.
    fn set_block_width(&mut self, block: &CellBlock, width: i64) -> Result<(), Refusal> {
        let columns = self.grid_columns(block.table);
        let mut widths: Vec<i64> = columns.iter().map(|(_, width)| *width).collect();
        let top = block.grid.get(block.rows.0).ok_or(Refusal::NoSuchElement)?;
        let cells = (top.cells.iter())
            .filter(|known| overlap((known.start, known.end()), block.columns) > 0);
        let mut change = 0;
        for known in cells {
            let cell_change = width - width_sum(&widths, (known.start, known.end()));
            let last = known.end().checked_sub(1).ok_or(Refusal::NoSuchElement)?;
            let grown = widths.get_mut(last).ok_or(Refusal::NoSuchElement)?;
            *grown = check_column(*grown + cell_change)?;
            change += cell_change;
        }
        self.change_table_width(block.table, change)?;
        let changed = |known: &GridCell| {
            (known.start..known.end()).any(|index| {
                columns.get(index).map(|(_, width)| *width) != widths.get(index).copied()
            })
        };
        self.write_widths(&block.grid, &columns, &widths, changed)
    }

    /// Writes the widths `widths` of the grid's columns into those of its `w:gridCol` elements
    /// `columns` whose width changes, and gives each cell of `grid` for which `takes` holds the
    /// width of the columns that it spans.
    fn write_widths(
        &mut self,
        grid: &[GridRow],
        columns: &[(NodeKey, i64)],
        widths: &[i64],
        takes: impl Fn(&GridCell) -> bool,
    ) -> Result<(), Refusal> {
        for ((column, before), width) in columns.iter().zip(widths) {
            if before != width {
                self.part
                    .set_attribute(*column, Some(W), "w", &width.to_string())?;
            }
        }
        for known in grid
            .iter()
            .flat_map(|row| &row.cells)
            .filter(|known| takes(known))
        {
            let width = width_sum(widths, (known.start, known.end()));
            self.set_cell_width(known.node, width)?;
        }
        Ok(())
    }

    /// Sets the width of the cell `cell` to `width` twips (`w:tcW`).
    fn set_cell_width(&mut self, cell: NodeKey, width: i64) -> Result<(), Refusal> {
        check_unlocked(&self.part, cell)?;
        let properties = self.cell_properties(cell)?;
        let width = width.to_string();
        self.set_child(properties, CELL, "tcW", &[("w", &width), ("type", "dxa")])?;
        Ok(())
    }

    /// Sets the height of the row of the cell of `node` to `height` twips, or removes it for
    /// `None`.
    pub(super) fn resize_row(&mut self, node: NodeKey, height: Option<u32>) -> Result<(), Refusal> {
        let Located {
            table, grid, row, ..
        } = self.locate(node)?;
        let row = grid
            .get(row)
            .map(|row| row.node)
            .ok_or(Refusal::NoSuchElement)?;
        check_unlocked(&self.part, row)?;
        match height {
            Some(height) => self.set_row_height(row, height)?,
            None => self.remove_row_height(row)?,
        }
        self.changes.record(BlockChange::Changed { node: table });
        Ok(())
    }

    /// Sets the height of the row `row` to `height` twips (`w:trHeight`): its exact height when
    /// its height is exact, else its least height.
    fn set_row_height(&mut self, row: NodeKey, height: u32) -> Result<(), Refusal> {
        if height == 0 || i64::from(height) > MAX_EDIT_TABLE_LENGTH {
            return Err(Refusal::InvalidValue);
        }
        let properties = self.row_properties(row)?;
        let exact = w_child(&self.part, properties, "trHeight")
            .and_then(|own| self.part.attribute(own, Some(W), "hRule"))
            == Some("exact");
        let height = height.to_string();
        let mut attributes = vec![("val", height.as_str())];
        if exact {
            attributes.push(("hRule", "exact"));
        }
        self.set_child(properties, ROW_PROPERTIES, "trHeight", &attributes)?;
        Ok(())
    }

    /// Removes the height of the row `row`, and its properties when none is left.
    fn remove_row_height(&mut self, row: NodeKey) -> Result<(), Refusal> {
        if let Some(properties) = w_child(&self.part, row, "trPr") {
            self.remove_children(properties, &["trHeight"])?;
            self.remove_if_empty(properties)?;
        }
        Ok(())
    }
}
