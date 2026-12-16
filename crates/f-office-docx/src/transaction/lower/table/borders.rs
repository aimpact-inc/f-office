//! The borders of a block of a table's cells that an edit sets (`w:tcBorders`), as Word's
//! choices of borders name their sides: all of them, the outside, the inside, one side of the
//! outside, or the lines inside across or down. Each cell beside the block takes the same line
//! on its side that faces the block, so that the page shows the line whichever of two cells'
//! borders wins where they meet.

use f_office_units::Length;
use f_office_xml::NodeKey;

use super::super::super::markup::check_unlocked;
use super::super::super::{BlockChange, Refusal};
use super::super::Work;
use super::super::format::border_attributes;
use super::super::order::{CELL, CELL_BORDERS};
use super::{CellBlock, GridCell, GridRow, overlap};
use crate::BorderLine;

/// The sides of a block of table cells whose borders an edit sets (**Cell border sides**), as
/// Word's choices of borders name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellBorderSides {
    /// Every side of every cell of the block.
    All,
    /// The sides on the block's outer edge.
    Outside,
    /// The sides between the block's cells.
    Inside,
    /// The block's top edge.
    Top,
    /// The block's bottom edge.
    Bottom,
    /// The block's left edge.
    Left,
    /// The block's right edge.
    Right,
    /// The sides between the block's rows.
    InsideHorizontal,
    /// The sides between the block's columns.
    InsideVertical,
}

impl CellBorderSides {
    /// Whether the choice takes the side `side` of a cell of a block, which lies on the block's
    /// outer edge when `edge`.
    const fn takes(self, side: Side, edge: bool) -> bool {
        match self {
            Self::All => true,
            Self::Outside => edge,
            Self::Inside => !edge,
            Self::Top => edge && matches!(side, Side::Top),
            Self::Bottom => edge && matches!(side, Side::Bottom),
            Self::Left => edge && matches!(side, Side::Left),
            Self::Right => edge && matches!(side, Side::Right),
            Self::InsideHorizontal => !edge && side.across(),
            Self::InsideVertical => !edge && !side.across(),
        }
    }
}

/// A side of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Top,
    Left,
    Bottom,
    Right,
}

impl Side {
    /// The four sides.
    const ALL: [Self; 4] = [Self::Top, Self::Left, Self::Bottom, Self::Right];

    /// The local name of its element among a cell's borders, and the name of the same side in
    /// the strict schema.
    const fn names(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Top => ("top", None),
            Self::Left => ("left", Some("start")),
            Self::Bottom => ("bottom", None),
            Self::Right => ("right", Some("end")),
        }
    }

    /// The side of the cell beside that faces this side.
    const fn facing(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Left => Self::Right,
            Self::Bottom => Self::Top,
            Self::Right => Self::Left,
        }
    }

    /// Whether it runs across the table: a top or a bottom side.
    const fn across(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
}

impl CellBlock {
    /// Whether the cell `cell` takes part in the block: its columns and the block's overlap.
    fn holds(&self, cell: &GridCell) -> bool {
        overlap((cell.start, cell.end()), self.columns) > 0
    }

    /// Whether the side `side` of the cell `cell` of the block, of the row `row`, lies on the
    /// block's outer edge.
    const fn on_edge(&self, row: usize, cell: &GridCell, side: Side) -> bool {
        match side {
            Side::Top => row == self.rows.0,
            Side::Bottom => row == self.rows.1,
            Side::Left => cell.start <= self.columns.0,
            Side::Right => cell.end() >= self.columns.1,
        }
    }
}

/// The cells of `grid` beside the side `side` of the cell `cell` of its row `row`: those of the
/// row above or below whose columns overlap the cell's, or the cell of its own row that ends
/// where it starts or starts where it ends.
fn beside(grid: &[GridRow], row: usize, cell: &GridCell, side: Side) -> Vec<NodeKey> {
    let other = match side {
        Side::Top => row.checked_sub(1),
        Side::Bottom => row.checked_add(1),
        Side::Left | Side::Right => Some(row),
    };
    let Some(other) = other.and_then(|index| grid.get(index)) else {
        return Vec::new();
    };
    let span = (cell.start, cell.end());
    other
        .cells
        .iter()
        .filter(|known| match side {
            Side::Top | Side::Bottom => overlap((known.start, known.end()), span) > 0,
            Side::Left => known.end() == cell.start,
            Side::Right => known.start == cell.end(),
        })
        .map(|known| known.node)
        .collect()
}

/// The sides that the choice `sides` changes for the cell `cell` of the row `row` of `block`:
/// its own sides that the choice takes, and the facing sides of the cells beside those of them
/// on the block's edge.
fn cell_sides(
    grid: &[GridRow],
    (block, sides): (&CellBlock, CellBorderSides),
    (row, cell): (usize, &GridCell),
) -> Vec<(NodeKey, Side)> {
    let mut found = Vec::new();
    for side in Side::ALL {
        let edge = block.on_edge(row, cell, side);
        if !sides.takes(side, edge) {
            continue;
        }
        found.push((cell.node, side));
        if edge {
            let facing = side.facing();
            found.extend(
                beside(grid, row, cell, side)
                    .into_iter()
                    .map(|node| (node, facing)),
            );
        }
    }
    found
}

/// The sides of the cells of the table of `block` that the choice `sides` changes, each once.
fn changed_sides(block: &CellBlock, sides: CellBorderSides) -> Vec<(NodeKey, Side)> {
    let grid = &block.grid;
    let rows = grid
        .iter()
        .enumerate()
        .take(block.rows.1 + 1)
        .skip(block.rows.0);
    let cells = rows.flat_map(|(index, row)| {
        (row.cells.iter())
            .filter(|cell| block.holds(cell))
            .map(move |cell| (index, cell))
    });
    let mut plan: Vec<(NodeKey, Side)> = Vec::new();
    for entry in cells.flat_map(|place| cell_sides(grid, (block, sides), place)) {
        if !plan.contains(&entry) {
            plan.push(entry);
        }
    }
    plan
}

/// Checks that the line `line` is one that a border's side takes: a width of at least an eighth
/// of a point and a distance from the text of no less than none.
fn check_line(line: &BorderLine) -> Result<(), Refusal> {
    let width = line.width.div_round(Length::UNITS_PER_EIGHTH_POINT).units();
    if width > 0 && line.space >= Length::ZERO {
        Ok(())
    } else {
        Err(Refusal::InvalidValue)
    }
}

impl Work<'_> {
    /// Sets the borders `sides` of the block of cells from the cell of `first` to the cell of
    /// `last` to the line `line`, or to no line for `None`, and the facing sides of the cells
    /// beside the block.
    pub(super) fn set_cell_borders(
        &mut self,
        (first, last): (NodeKey, NodeKey),
        sides: CellBorderSides,
        line: Option<&BorderLine>,
    ) -> Result<(), Refusal> {
        if let Some(line) = line {
            check_line(line)?;
        }
        let block = self.cell_block(first, last)?;
        check_unlocked(&self.part, block.table)?;
        for (cell, side) in changed_sides(&block, sides) {
            self.set_cell_border(cell, side, line)?;
        }
        self.changes
            .record(BlockChange::Changed { node: block.table });
        Ok(())
    }

    /// Sets the side `side` of the borders of the cell `cell` to the line `line`, or to no line
    /// (`nil`) for `None`, in place of the same side under its strict name.
    fn set_cell_border(
        &mut self,
        cell: NodeKey,
        side: Side,
        line: Option<&BorderLine>,
    ) -> Result<(), Refusal> {
        check_unlocked(&self.part, cell)?;
        let properties = self.cell_properties(cell)?;
        let borders = self.ensure_child(properties, CELL, "tcBorders")?;
        let (local, strict) = side.names();
        if let Some(strict) = strict {
            self.remove_children(borders, &[strict])?;
        }
        let values = line.map_or_else(
            || vec![("val", "nil".to_owned())],
            |line| border_attributes(line).to_vec(),
        );
        let attributes: Vec<(&str, &str)> = (values.iter())
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        self.set_child(borders, CELL_BORDERS, local, &attributes)?;
        Ok(())
    }
}
