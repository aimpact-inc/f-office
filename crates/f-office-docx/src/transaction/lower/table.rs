//! The edits of tables, on the table's own elements of any table of the source: a new table,
//! rows and columns inserted and removed, a table removed, and the properties of cells. Each
//! reads the table's grid first: the columns that each cell spans (`w:gridSpan`), the columns
//! that a row leaves out before and after its cells (`w:gridBefore`, `w:gridAfter`) and the
//! cells that a vertical merge joins (`w:vMerge`). A cell that spans a place where columns go or
//! go away keeps its place and grows or shrinks, and a vertical merge stays whole: a new row
//! inside it continues it, and a merge whose first row goes starts in its first row that stays.
//! The table's grid (`w:tblGrid`) and the widths of its cells and of the table follow. The
//! sizes of columns and rows and the borders of cells change in their own modules.

mod borders;
mod resize;

use std::fmt::Write as _;

use f_office_xml::{NodeKey, escaped};

pub use borders::CellBorderSides;

use super::super::markup::{check_removable, check_unlocked, index_in_parent, w_child, w_name};
use super::super::{BlockChange, Edit, EditPosition, EditRange, Refusal};
use super::order::{CELL, ROW, ROW_PROPERTIES, is_color, w_prefix};
use super::{Work, first_key};
use crate::ns::{W, W14};
use crate::params::{MAX_EDIT_TABLE_COLUMNS, MAX_EDIT_TABLE_ROWS};
use crate::text_source::Affinity;

/// A new table: its rows and columns, the width of its text column, which its columns share
/// equally, and its table style.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewTable {
    /// Its rows.
    pub rows: usize,
    /// Its columns, at most 63.
    pub columns: usize,
    /// The width in twips that its columns share.
    pub width: u32,
    /// Its table style (`w:tblStyle`), by style ID.
    pub style: Option<String>,
}

impl NewTable {
    /// A table of `rows` rows and `columns` columns that share `width` twips.
    #[must_use]
    pub const fn new(rows: usize, columns: usize, width: u32) -> Self {
        Self {
            rows,
            columns,
            width,
            style: None,
        }
    }

    /// The table with the table style `style`.
    #[must_use]
    pub fn with_style(mut self, style: &str) -> Self {
        self.style = Some(style.to_owned());
        self
    }
}

/// The vertical alignment of a cell's content (`w:vAlign`, ECMA-376 Part 1, 17.4.84).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellAlignment {
    /// At the top.
    Top,
    /// In the middle.
    Center,
    /// At the bottom.
    Bottom,
}

impl CellAlignment {
    /// The alignment's name in `ST_VerticalJc`.
    const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Center => "center",
            Self::Bottom => "bottom",
        }
    }
}

/// A direct property of cells that an edit sets, or removes for `None`: the element of
/// `CT_TcPr` (ECMA-376 Part 1, 17.4.70) that it names.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CellProperty {
    /// The fill of a clear shading (`w:shd`): six hexadecimal digits, or `auto`.
    Shading(Option<String>),
    /// The vertical alignment of the content (`w:vAlign`).
    VerticalAlignment(Option<CellAlignment>),
    /// The preferred width in twips (`w:tcW`).
    Width(Option<u32>),
}

/// How a cell takes part in a vertical merge (`w:vMerge`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Merge {
    /// It is in none.
    None,
    /// It starts one.
    Restart,
    /// It continues the one of the cell above.
    Continue,
}

/// A cell of a table's grid.
#[derive(Clone, Copy, Debug)]
struct GridCell {
    /// The `w:tc` element.
    node: NodeKey,
    /// The child of the row that holds it: the cell, or a content control around it.
    slot: NodeKey,
    /// The first column of the grid that it spans.
    start: usize,
    /// The columns that it spans.
    span: usize,
    merge: Merge,
}

impl GridCell {
    const fn end(&self) -> usize {
        self.start + self.span
    }
}

/// A row of a table's grid.
#[derive(Clone, Debug)]
struct GridRow {
    /// The `w:tr` element.
    node: NodeKey,
    /// The columns that it leaves out before its cells.
    before: usize,
    cells: Vec<GridCell>,
    /// The columns that it leaves out after its cells.
    after: usize,
}

impl GridRow {
    /// The column after its last cell.
    fn end(&self) -> usize {
        self.cells.last().map_or(self.before, GridCell::end)
    }

    /// Its cell that starts at the column `start`.
    fn starting_at(&self, start: usize) -> Option<&GridCell> {
        self.cells.iter().find(|cell| cell.start == start)
    }
}

/// A cell of a table found in its table's grid, with the grid.
#[derive(Clone, Debug)]
struct Located {
    /// The `w:tbl` element.
    table: NodeKey,
    grid: Vec<GridRow>,
    /// The index of the cell's row in the grid.
    row: usize,
    cell: GridCell,
}

/// The index of the row of `grid` that holds the cell `cell`, and the cell.
fn find_cell(grid: &[GridRow], cell: NodeKey) -> Option<(usize, GridCell)> {
    grid.iter().enumerate().find_map(|(index, row)| {
        (row.cells.iter())
            .find(|known| known.node == cell)
            .map(|known| (index, *known))
    })
}

/// A block of cells of a table: the rows from one cell's row to another's, and the columns of
/// the grid from those of the one cell to those of the other.
#[derive(Clone, Debug)]
struct CellBlock {
    /// The `w:tbl` element.
    table: NodeKey,
    /// The table's grid.
    grid: Vec<GridRow>,
    /// The index in the grid of the row of the cell that the block starts from.
    first_row: usize,
    /// The indexes of its first and its last row.
    rows: (usize, usize),
    /// Its first column and the column after its last.
    columns: (usize, usize),
}

/// The children of a cell's properties that a new cell does not copy from its neighbor: the
/// columns that it spans, its merges and its tracked changes.
const CELL_NOT_COPIED: [&str; 7] = [
    "gridSpan",
    "vMerge",
    "hMerge",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];

/// The elements around rows or cells that hold them as their own children: content controls,
/// their content and custom XML.
const WRAPPERS: [&str; 3] = ["sdt", "sdtContent", "customXml"];

/// The number of columns that `range` and `other` share.
fn overlap(range: (usize, usize), other: (usize, usize)) -> usize {
    range.1.min(other.1).saturating_sub(range.0.max(other.0))
}

/// The width in twips of the columns `range` of a grid whose columns have the widths `widths`.
fn width_sum(widths: &[i64], range: (usize, usize)) -> i64 {
    widths
        .get(range.0.min(widths.len())..range.1.min(widths.len()))
        .unwrap_or_default()
        .iter()
        .sum()
}

impl Work<'_> {
    /// Makes one edit of tables, and gives the selection after it.
    pub(super) fn table(&mut self, edit: &Edit) -> Result<EditRange, Refusal> {
        let caret = match edit {
            Edit::InsertTable { at, table } => {
                let at = self.positions.map(*at);
                self.insert_table(at, table)?
            }
            Edit::InsertRows { cell, below, count } => self.insert_rows(*cell, *below, *count)?,
            Edit::InsertColumns { cell, right, count } => {
                self.insert_columns(*cell, *right, *count)?
            }
            Edit::DeleteRows { first, last } => self.delete_rows(*first, *last)?,
            Edit::DeleteColumns { first, last } => self.delete_columns(*first, *last)?,
            Edit::DeleteTable { table } => {
                let table = self.ancestor(*table, "tbl").ok_or(Refusal::NoSuchElement)?;
                self.delete_table(table)?
            }
            Edit::SetCellProperties { cells, properties } => {
                return self.set_cell_properties(cells, properties);
            }
            _ => return Err(Refusal::NoSuchElement),
        };
        Ok(EditRange::caret(EditPosition::new(
            caret,
            0,
            Affinity::After,
        )))
    }

    /// Makes one edit of the sizes or the borders of a table, which moves no text.
    pub(super) fn table_look(&mut self, edit: &Edit) -> Result<(), Refusal> {
        match edit {
            Edit::ResizeTableColumn { cell, change } => self.resize_column(*cell, *change),
            Edit::ResizeTableRow { cell, height } => self.resize_row(*cell, *height),
            Edit::SetCellSize {
                first,
                last,
                height,
                width,
            } => self.set_cell_size((*first, *last), *height, *width),
            Edit::SetCellBorders {
                first,
                last,
                sides,
                line,
            } => self.set_cell_borders((*first, *last), *sides, line.as_ref()),
            _ => Err(Refusal::NoSuchElement),
        }
    }

    /// The element `w:{local}` that is `node` or holds it.
    pub(super) fn ancestor(&self, node: NodeKey, local: &str) -> Option<NodeKey> {
        let mut at = Some(node);
        while let Some(element) = at {
            if self.part.is(element, W, local) {
                return Some(element);
            }
            at = self.part.parent(element);
        }
        None
    }

    /// The number of the attribute `w:{attribute}` of the child `w:{local}` of `node`.
    fn child_number(&self, node: NodeKey, local: &str, attribute: &str) -> Option<i64> {
        w_child(&self.part, node, local)
            .and_then(|child| self.part.attribute(child, Some(W), attribute))
            .and_then(|value| value.parse().ok())
    }

    /// The elements `w:{local}` among the children of `node`, and within the content controls
    /// and custom XML among them, each with the child of `node` that holds it.
    fn wrapped(&self, node: NodeKey, local: &str) -> Vec<(NodeKey, NodeKey)> {
        let mut found = Vec::new();
        for child in self.part.children(node) {
            let mut stack = vec![child];
            while let Some(at) = stack.pop() {
                if self.part.is(at, W, local) {
                    found.push((at, child));
                } else if WRAPPERS.iter().any(|wrapper| self.part.is(at, W, wrapper)) {
                    let mut inner: Vec<NodeKey> = self.part.children(at).collect();
                    inner.reverse();
                    stack.extend(inner);
                }
            }
        }
        found
    }

    /// The grid of the table `table`: its rows, each with its cells and the columns that it
    /// leaves out.
    fn grid(&self, table: NodeKey) -> Vec<GridRow> {
        self.wrapped(table, "tr")
            .into_iter()
            .map(|(row, _)| {
                let properties = w_child(&self.part, row, "trPr");
                let leaves = |local| {
                    properties
                        .and_then(|properties| self.child_number(properties, local, "val"))
                        .and_then(|value| usize::try_from(value).ok())
                        .unwrap_or(0)
                };
                let before = leaves("gridBefore");
                let mut start = before;
                let cells = self
                    .wrapped(row, "tc")
                    .into_iter()
                    .map(|(cell, slot)| {
                        let properties = w_child(&self.part, cell, "tcPr");
                        let span = properties
                            .and_then(|properties| self.child_number(properties, "gridSpan", "val"))
                            .and_then(|value| usize::try_from(value).ok())
                            .unwrap_or(1)
                            .max(1);
                        let merge = match properties
                            .and_then(|properties| w_child(&self.part, properties, "vMerge"))
                        {
                            None => Merge::None,
                            Some(merge) => {
                                if self.part.attribute(merge, Some(W), "val") == Some("restart") {
                                    Merge::Restart
                                } else {
                                    Merge::Continue
                                }
                            }
                        };
                        let grid_cell = GridCell {
                            node: cell,
                            slot,
                            start,
                            span,
                            merge,
                        };
                        start += span;
                        grid_cell
                    })
                    .collect();
                GridRow {
                    node: row,
                    before,
                    cells,
                    after: leaves("gridAfter"),
                }
            })
            .collect()
    }

    /// The widths in twips of the columns of the grid of `table` (`w:gridCol`), with the
    /// elements.
    fn grid_columns(&self, table: NodeKey) -> Vec<(NodeKey, i64)> {
        w_child(&self.part, table, "tblGrid").map_or_else(Vec::new, |grid| {
            self.part
                .children(grid)
                .filter(|child| self.part.is(*child, W, "gridCol"))
                .map(|column| {
                    let width = self
                        .part
                        .attribute(column, Some(W), "w")
                        .and_then(|width| width.parse().ok())
                        .unwrap_or(0);
                    (column, width)
                })
                .collect()
        })
    }

    /// The properties of the cell `cell` (`w:tcPr`), added empty as its first child when it has
    /// none.
    fn cell_properties(&mut self, cell: NodeKey) -> Result<NodeKey, Refusal> {
        if let Some(properties) = w_child(&self.part, cell, "tcPr") {
            return Ok(properties);
        }
        let markup = format!("<{}/>", w_name(&self.part, cell, "tcPr")?);
        let keys = self.part.replace_children(cell, 0..0, &markup)?;
        first_key(&keys)
    }

    /// The properties of the row `row` (`w:trPr`), added empty after its exceptions of the
    /// table's properties (`w:tblPrEx`), or as its first child, when it has none.
    fn row_properties(&mut self, row: NodeKey) -> Result<NodeKey, Refusal> {
        if let Some(properties) = w_child(&self.part, row, "trPr") {
            return Ok(properties);
        }
        let index = w_child(&self.part, row, "tblPrEx")
            .and_then(|before| index_in_parent(&self.part, before))
            .map_or(0, |index| index + 1);
        let markup = format!("<{}/>", w_name(&self.part, row, "trPr")?);
        let keys = self.part.replace_children(row, index..index, &markup)?;
        first_key(&keys)
    }

    /// The cell that holds `node`, its row's index in the grid of its table, and the table.
    fn cell_place(&self, node: NodeKey) -> Result<(NodeKey, usize, NodeKey), Refusal> {
        let located = self.locate(node)?;
        Ok((located.cell.node, located.row, located.table))
    }

    /// The cell that holds `node` in the grid of its table, which it reads once.
    fn locate(&self, node: NodeKey) -> Result<Located, Refusal> {
        let cell = self.ancestor(node, "tc").ok_or(Refusal::NoSuchElement)?;
        let row = self.ancestor(cell, "tr").ok_or(Refusal::NoSuchElement)?;
        let table = self.ancestor(row, "tbl").ok_or(Refusal::NoSuchElement)?;
        let grid = self.grid(table);
        let (index, found) = find_cell(&grid, cell).ok_or(Refusal::NoSuchElement)?;
        Ok(Located {
            table,
            grid,
            row: index,
            cell: found,
        })
    }

    /// Inserts the new table `table` at `at`, and gives its first paragraph.
    fn insert_table(&mut self, at: EditPosition, table: &NewTable) -> Result<NodeKey, Refusal> {
        if table.rows == 0
            || table.rows > MAX_EDIT_TABLE_ROWS
            || table.columns == 0
            || table.columns > MAX_EDIT_TABLE_COLUMNS
            || table.style.as_deref().is_some_and(str::is_empty)
        {
            return Err(Refusal::InvalidValue);
        }
        let map = self.text_map(at.paragraph)?;
        super::check_range(&map, &(at.offset..at.offset))?;
        self.check_unjoined(at.paragraph)?;
        check_unlocked(&self.part, at.paragraph)?;
        let before = if at.offset == 0 {
            at.paragraph
        } else {
            self.split(at)?.paragraph
        };
        let parent = self.part.parent(before).ok_or(Refusal::NoSuchParagraph)?;
        let index = index_in_parent(&self.part, before).ok_or(Refusal::NoSuchParagraph)?;
        let markup = self.table_markup(parent, table)?;
        let keys = self.part.replace_children(parent, index..index, &markup)?;
        let new = first_key(&keys)?;
        self.changes.record(BlockChange::Inserted { node: new });
        self.first_paragraph_within(new)
            .ok_or(Refusal::NoSuchElement)
    }

    /// The markup of the new table `table` among the children of `parent`: a table of the
    /// width of its content (`auto`), with Word's look of a new table, each column and cell of
    /// an equal share of the width, and an empty paragraph in each cell.
    fn table_markup(&self, parent: NodeKey, table: &NewTable) -> Result<String, Refusal> {
        let name = w_name(&self.part, parent, "tbl")?;
        let w = w_prefix(&name)?;
        let columns = u32::try_from(table.columns).map_err(|_| Refusal::InvalidValue)?;
        let width = table.width / columns;
        let style = table.style.as_deref().map_or_else(String::new, |style| {
            format!(r#"<{w}tblStyle {w}val="{}"/>"#, escaped(style))
        });
        let mut markup = format!(
            concat!(
                r#"<{w}tbl><{w}tblPr>{style}<{w}tblW {w}w="0" {w}type="auto"/>"#,
                r#"<{w}tblLook {w}val="04A0" {w}firstRow="1" {w}lastRow="0" {w}firstColumn="1" {w}lastColumn="0" {w}noHBand="0" {w}noVBand="1"/>"#,
                r#"</{w}tblPr><{w}tblGrid>"#
            ),
            w = w,
            style = style
        );
        markup.push_str(&format!(r#"<{w}gridCol {w}w="{width}"/>"#).repeat(table.columns));
        let cell = format!(
            r#"<{w}tc><{w}tcPr><{w}tcW {w}w="{width}" {w}type="dxa"/></{w}tcPr><{w}p/></{w}tc>"#
        );
        let row = format!("<{w}tr>{}</{w}tr>", cell.repeat(table.columns));
        let _ = write!(markup, "</{w}tblGrid>{}</{w}tbl>", row.repeat(table.rows));
        Ok(markup)
    }

    /// Adds a row after the row `row` among the children of `parent` at `index`, with the
    /// attributes and the properties of `row` but its identity, and gives it.
    fn new_row(&mut self, row: NodeKey, parent: NodeKey, index: usize) -> Result<NodeKey, Refusal> {
        let new = self.part.copy_node(row, false, parent, index)?;
        self.part.remove_attribute(new, Some(W14), "paraId")?;
        self.part.remove_attribute(new, Some(W14), "textId")?;
        for local in ROW {
            if let Some(properties) = w_child(&self.part, row, local) {
                let count = self.part.child_count(new);
                let copy = self.part.copy_node(properties, true, new, count)?;
                self.remove_children(copy, &["ins", "del", "trPrChange", "tblPrExChange"])?;
            }
        }
        Ok(new)
    }

    /// Adds a cell among the children of `row` at `index` with the attributes and the
    /// properties of the cell `cell`, but its tracked changes, its vertical and horizontal
    /// merges and, unless `span`, the columns that it spans; continuing a vertical merge when
    /// `merged` and `width` twips wide when given. Its paragraph is empty, with the properties
    /// of the first paragraph of `cell`. Gives the paragraph.
    fn new_cell(
        &mut self,
        cell: NodeKey,
        (row, index): (NodeKey, usize),
        merged: bool,
        width: Option<i64>,
    ) -> Result<NodeKey, Refusal> {
        let new = self.part.copy_node(cell, false, row, index)?;
        let properties = if let Some(properties) = w_child(&self.part, cell, "tcPr") {
            let copy = self.part.copy_node(properties, true, new, 0)?;
            self.remove_children(copy, &CELL_NOT_COPIED)?;
            copy
        } else {
            self.cell_properties(new)?
        };
        if merged {
            self.set_child(properties, CELL, "vMerge", &[])?;
        }
        if let Some(width) = width {
            let width = width.to_string();
            self.set_child(properties, CELL, "tcW", &[("w", &width), ("type", "dxa")])?;
        }
        self.remove_if_empty(properties)?;
        let markup = format!("<{}/>", w_name(&self.part, new, "p")?);
        let count = self.part.child_count(new);
        let keys = self.part.replace_children(new, count..count, &markup)?;
        let paragraph = first_key(&keys)?;
        let source = self
            .first_paragraph_within(cell)
            .and_then(|first| w_child(&self.part, first, "pPr"));
        if let Some(source) = source {
            let copy = self.part.copy_node(source, true, paragraph, 0)?;
            self.remove_children(copy, &["pPrChange", "sectPr"])?;
            if let Some(mark) = w_child(&self.part, copy, "rPr") {
                self.remove_children(mark, &["ins", "del", "moveFrom", "moveTo", "rPrChange"])?;
            }
        }
        Ok(paragraph)
    }

    /// Inserts `count` rows above or below the row of the cell of `node`, and gives the first
    /// paragraph of the first new row.
    fn insert_rows(
        &mut self,
        node: NodeKey,
        below: bool,
        count: usize,
    ) -> Result<NodeKey, Refusal> {
        if count == 0 || count > MAX_EDIT_TABLE_ROWS {
            return Err(Refusal::InvalidValue);
        }
        let (_, index, table) = self.cell_place(node)?;
        check_unlocked(&self.part, table)?;
        let grid = self.grid(table);
        let row = grid.get(index).ok_or(Refusal::NoSuchElement)?;
        let next = if below { grid.get(index + 1) } else { None };
        let plan: Vec<(NodeKey, bool)> = row
            .cells
            .iter()
            .map(|cell| {
                let continues = next
                    .and_then(|next| next.starting_at(cell.start))
                    .is_some_and(|below_cell| below_cell.merge == Merge::Continue);
                let merged = match cell.merge {
                    Merge::None => false,
                    Merge::Restart => below && continues,
                    Merge::Continue => !below || continues,
                };
                (cell.node, merged)
            })
            .collect();
        let parent = self.part.parent(row.node).ok_or(Refusal::NoSuchElement)?;
        let at = index_in_parent(&self.part, row.node).ok_or(Refusal::NoSuchElement)?
            + usize::from(below);
        let mut first = None;
        for offset in 0..count {
            let new = self.new_row(row.node, parent, at + offset)?;
            for (cell, merged) in &plan {
                let place = (new, self.part.child_count(new));
                let paragraph = self.new_cell(*cell, place, *merged, None)?;
                first.get_or_insert(paragraph);
            }
        }
        self.changes.record(BlockChange::Changed { node: table });
        first.ok_or(Refusal::NoSuchElement)
    }

    /// Inserts `count` columns on the left or the right side of the cell of `node`, and gives
    /// the paragraph of the first new cell of its row.
    fn insert_columns(
        &mut self,
        node: NodeKey,
        right: bool,
        count: usize,
    ) -> Result<NodeKey, Refusal> {
        let (cell, index, table) = self.cell_place(node)?;
        check_unlocked(&self.part, table)?;
        let grid = self.grid(table);
        let columns = self.grid_columns(table);
        if count == 0 || columns.len() + count > MAX_EDIT_TABLE_COLUMNS {
            return Err(Refusal::InvalidValue);
        }
        let own = grid
            .get(index)
            .and_then(|row| row.cells.iter().find(|known| known.node == cell))
            .copied()
            .ok_or(Refusal::NoSuchElement)?;
        let place = if right { own.end() } else { own.start };
        let reference = if right {
            place.saturating_sub(1)
        } else {
            place
        };
        let width = columns
            .get(reference)
            .map(|(_, width)| *width)
            .filter(|width| *width > 0);
        let added = width.unwrap_or(0) * i64::try_from(count).map_err(|_| Refusal::InvalidValue)?;
        let mut first = None;
        for (row_index, row) in grid.iter().enumerate() {
            let new = self.widen_row(row, (place, right, count), width)?;
            if row_index == index {
                first = new;
            }
        }
        self.add_grid_columns(table, place, count, width)?;
        self.change_table_width(table, added)?;
        self.changes.record(BlockChange::Changed { node: table });
        first.ok_or(Refusal::NoSuchElement)
    }

    /// Gives the row `row` its part of `count` new columns at the column `place`: a cell that
    /// spans the place spans them, a place among the columns that the row leaves out leaves
    /// them out, else new cells `width` twips wide, each a copy of the cell on the side of
    /// `right`. Gives the paragraph of its first new cell.
    fn widen_row(
        &mut self,
        row: &GridRow,
        (place, right, count): (usize, bool, usize),
        width: Option<i64>,
    ) -> Result<Option<NodeKey>, Refusal> {
        let added = width.unwrap_or(0) * i64::try_from(count).map_err(|_| Refusal::InvalidValue)?;
        if let Some(spanning) = row
            .cells
            .iter()
            .find(|cell| cell.start < place && place < cell.end())
        {
            self.set_span(spanning.node, spanning.span + count, added)?;
            return Ok(None);
        }
        if place < row.before {
            self.set_left_out(row.node, "gridBefore", row.before + count)?;
            return Ok(None);
        }
        if place > row.end() {
            self.set_left_out(row.node, "gridAfter", row.after + count)?;
            return Ok(None);
        }
        let left = row.cells.iter().find(|cell| cell.end() == place);
        let after = row.cells.iter().find(|cell| cell.start == place);
        let reference = if right {
            left.or(after)
        } else {
            after.or(left)
        };
        let Some(reference) = reference.copied() else {
            return Ok(None);
        };
        let at = match (after, left) {
            (Some(after), _) => index_in_parent(&self.part, after.slot),
            (None, Some(left)) => index_in_parent(&self.part, left.slot).map(|index| index + 1),
            (None, None) => None,
        }
        .ok_or(Refusal::NoSuchElement)?;
        let mut first = None;
        for offset in 0..count {
            let paragraph = self.new_cell(reference.node, (row.node, at + offset), false, width)?;
            first.get_or_insert(paragraph);
        }
        Ok(first)
    }

    /// Sets the columns that the cell `cell` spans to `span`, and changes its width in twips by
    /// `change` when its width is in twips.
    fn set_span(&mut self, cell: NodeKey, span: usize, change: i64) -> Result<(), Refusal> {
        check_unlocked(&self.part, cell)?;
        let properties = self.cell_properties(cell)?;
        if span > 1 {
            let value = span.to_string();
            self.set_child(properties, CELL, "gridSpan", &[("val", &value)])?;
        } else {
            self.remove_children(properties, &["gridSpan"])?;
        }
        self.change_width(properties, "tcW", change)?;
        self.remove_if_empty(properties)
    }

    /// Changes the width `w:{local}` among `properties` by `change` twips when it is in twips.
    fn change_width(
        &mut self,
        properties: NodeKey,
        local: &str,
        change: i64,
    ) -> Result<(), Refusal> {
        let Some(width) = w_child(&self.part, properties, local) else {
            return Ok(());
        };
        if self.part.attribute(width, Some(W), "type") != Some("dxa") {
            return Ok(());
        }
        let current: i64 = self
            .part
            .attribute(width, Some(W), "w")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let value = (current + change).max(0).to_string();
        self.part.set_attribute(width, Some(W), "w", &value)?;
        Ok(())
    }

    /// Changes the width of the table `table` by `change` twips when it is in twips.
    fn change_table_width(&mut self, table: NodeKey, change: i64) -> Result<(), Refusal> {
        if let Some(properties) = w_child(&self.part, table, "tblPr") {
            self.change_width(properties, "tblW", change)?;
        }
        Ok(())
    }

    /// Sets the columns that the row `row` leaves out (`w:{local}` of its properties) to
    /// `columns`, removing the element for none.
    fn set_left_out(&mut self, row: NodeKey, local: &str, columns: usize) -> Result<(), Refusal> {
        check_unlocked(&self.part, row)?;
        if columns == 0 {
            if let Some(properties) = w_child(&self.part, row, "trPr") {
                self.remove_children(properties, &[local])?;
                self.remove_if_empty(properties)?;
            }
            return Ok(());
        }
        let properties = self.row_properties(row)?;
        let value = columns.to_string();
        self.set_child(properties, ROW_PROPERTIES, local, &[("val", &value)])?;
        Ok(())
    }

    /// Adds `count` columns of `width` twips, or of no width, to the grid of `table` before its
    /// column `place`.
    fn add_grid_columns(
        &mut self,
        table: NodeKey,
        place: usize,
        count: usize,
        width: Option<i64>,
    ) -> Result<(), Refusal> {
        let grid = w_child(&self.part, table, "tblGrid").ok_or(Refusal::NoSuchElement)?;
        let columns = self.grid_columns(table);
        let index = match columns.get(place) {
            Some((column, _)) => index_in_parent(&self.part, *column),
            None => match columns.last() {
                Some((column, _)) => index_in_parent(&self.part, *column).map(|index| index + 1),
                None => Some(0),
            },
        }
        .ok_or(Refusal::NoSuchElement)?;
        let width = width.map(|width| width.to_string());
        let attributes: &[(&str, &str)] = match &width {
            Some(width) => &[("w", width)],
            None => &[],
        };
        let column = self.w_element(grid, "gridCol", attributes)?;
        self.part
            .replace_children(grid, index..index, &column.repeat(count))?;
        Ok(())
    }

    /// The first paragraph of the row `row`.
    fn row_paragraph(&self, row: &GridRow) -> Option<NodeKey> {
        row.cells
            .iter()
            .find_map(|cell| self.first_paragraph_within(cell.node))
    }

    /// Moves the places of the paragraphs within `node`, which goes, to the start of `to`.
    fn forget_paragraphs(&mut self, node: NodeKey, to: NodeKey) {
        for paragraph in self.paragraphs_within(node) {
            let length = self.text_map(paragraph).map_or(0, |map| map.text().len());
            self.positions.replaced(paragraph, 0..length, 0);
            self.positions.moved((paragraph, 0), (to, 0), false);
        }
    }

    /// Removes the rows from the row of the cell of `first` to that of `last`, or the table
    /// when they are all its rows, and gives the paragraph of the row after them, or before.
    fn delete_rows(&mut self, first: NodeKey, last: NodeKey) -> Result<NodeKey, Refusal> {
        let (_, one, table) = self.cell_place(first)?;
        let (_, other, other_table) = self.cell_place(last)?;
        if table != other_table {
            return Err(Refusal::AcrossContainers);
        }
        let (from, to) = (one.min(other), one.max(other));
        let grid = self.grid(table);
        if from == 0 && to + 1 >= grid.len() {
            return self.delete_table(table);
        }
        check_unlocked(&self.part, table)?;
        let gone = grid.get(from..=to).ok_or(Refusal::NoSuchElement)?;
        for row in gone {
            check_removable(&self.part, row.node)?;
        }
        if let Some(next) = grid.get(to + 1) {
            for cell in next
                .cells
                .iter()
                .filter(|cell| cell.merge == Merge::Continue)
            {
                let starts_in_gone = (from..=to).rev().find_map(|index| {
                    let above = grid.get(index)?.starting_at(cell.start)?;
                    match above.merge {
                        Merge::Restart => Some(true),
                        Merge::Continue => None,
                        Merge::None => Some(false),
                    }
                });
                let starts_before = from > 0
                    && starts_in_gone.is_none()
                    && grid
                        .get(from - 1)
                        .and_then(|above| above.starting_at(cell.start))
                        .is_some_and(|above| above.merge != Merge::None);
                if starts_in_gone == Some(true) || (starts_in_gone.is_none() && !starts_before) {
                    let goes_on = grid
                        .get(to + 2)
                        .and_then(|below| below.starting_at(cell.start))
                        .is_some_and(|below| below.merge == Merge::Continue);
                    self.restart_merge(cell.node, goes_on)?;
                }
            }
        }
        let caret = grid
            .get(to + 1)
            .or_else(|| from.checked_sub(1).and_then(|index| grid.get(index)))
            .and_then(|row| self.row_paragraph(row))
            .ok_or(Refusal::NoSuchElement)?;
        for row in gone {
            self.forget_paragraphs(row.node, caret);
            self.remove(row.node)?;
        }
        self.changes.record(BlockChange::Changed { node: table });
        Ok(caret)
    }

    /// Makes the cell `cell` start a vertical merge when `goes_on`, else take part in none.
    fn restart_merge(&mut self, cell: NodeKey, goes_on: bool) -> Result<(), Refusal> {
        let Some(properties) = w_child(&self.part, cell, "tcPr") else {
            return Ok(());
        };
        if goes_on {
            self.set_child(properties, CELL, "vMerge", &[("val", "restart")])?;
        } else {
            self.remove_children(properties, &["vMerge"])?;
            self.remove_if_empty(properties)?;
        }
        Ok(())
    }

    /// The block of cells from the cell of `first` to the cell of `last`, of one table, whose
    /// grid it reads once.
    fn cell_block(&self, first: NodeKey, last: NodeKey) -> Result<CellBlock, Refusal> {
        let Located {
            table,
            grid,
            row,
            cell: one,
        } = self.locate(first)?;
        let other = self.ancestor(last, "tc").ok_or(Refusal::NoSuchElement)?;
        let (other_row, other) = find_cell(&grid, other).ok_or(Refusal::AcrossContainers)?;
        Ok(CellBlock {
            table,
            grid,
            first_row: row,
            rows: (row.min(other_row), row.max(other_row)),
            columns: (one.start.min(other.start), one.end().max(other.end())),
        })
    }

    /// Removes the columns of the grid from those of the cell of `first` to those of the cell
    /// of `last`, or the table when no cell stays, and gives the paragraph of the first cell
    /// that stays, in the row of `first` when one stays there.
    fn delete_columns(&mut self, first: NodeKey, last: NodeKey) -> Result<NodeKey, Refusal> {
        let CellBlock {
            table,
            grid,
            first_row: row_index,
            columns: gone,
            ..
        } = self.cell_block(first, last)?;
        let stays = |cell: &&GridCell| overlap((cell.start, cell.end()), gone) < cell.span;
        let kept = grid
            .get(row_index)
            .and_then(|row| row.cells.iter().find(stays))
            .or_else(|| grid.iter().flat_map(|row| &row.cells).find(stays));
        let Some(caret) = kept.and_then(|cell| self.first_paragraph_within(cell.node)) else {
            return self.delete_table(table);
        };
        check_unlocked(&self.part, table)?;
        let columns = self.grid_columns(table);
        let widths: Vec<i64> = columns.iter().map(|(_, width)| *width).collect();
        for row in &grid {
            self.narrow_row(row, gone, &widths, caret)?;
        }
        for (column, _) in columns
            .get(gone.0..gone.1.min(columns.len()))
            .unwrap_or_default()
        {
            self.remove(*column)?;
        }
        self.change_table_width(table, -width_sum(&widths, gone))?;
        self.changes.record(BlockChange::Changed { node: table });
        Ok(caret)
    }

    /// Takes the columns `gone` of the grid, whose widths are `widths`, out of the row `row`:
    /// the cells within them go, a cell that spans some of them spans the others, the columns
    /// that the row leaves out lose them, and a row left without cells goes. The places of the
    /// paragraphs that go move to the start of `caret`.
    fn narrow_row(
        &mut self,
        row: &GridRow,
        gone: (usize, usize),
        widths: &[i64],
        caret: NodeKey,
    ) -> Result<(), Refusal> {
        let mut remaining = row.cells.len();
        for cell in row.cells.iter().rev() {
            let shared = overlap((cell.start, cell.end()), gone);
            if shared == 0 {
                continue;
            }
            if shared == cell.span {
                check_removable(&self.part, cell.slot)?;
                remaining -= 1;
                self.forget_paragraphs(cell.slot, caret);
                self.remove(cell.slot)?;
            } else {
                let lost = width_sum(widths, (cell.start.max(gone.0), cell.end().min(gone.1)));
                self.set_span(cell.node, cell.span - shared, -lost)?;
            }
        }
        if remaining == 0 {
            check_removable(&self.part, row.node)?;
            return self.remove(row.node);
        }
        let before = overlap((0, row.before), gone);
        if before > 0 {
            self.set_left_out(row.node, "gridBefore", row.before - before)?;
        }
        let after = overlap((row.end(), row.end() + row.after), gone);
        if after > 0 {
            self.set_left_out(row.node, "gridAfter", row.after - after)?;
        }
        Ok(())
    }

    /// Removes the table `table`, and gives the first paragraph after it in its container, or
    /// else the last before it.
    fn delete_table(&mut self, table: NodeKey) -> Result<NodeKey, Refusal> {
        check_unlocked(&self.part, table)?;
        check_removable(&self.part, table)?;
        let parent = self.part.parent(table).ok_or(Refusal::NoSuchElement)?;
        let index = index_in_parent(&self.part, table).ok_or(Refusal::NoSuchElement)?;
        let after = self
            .part
            .children(parent)
            .skip(index + 1)
            .find_map(|sibling| self.first_paragraph_within(sibling));
        let before = || {
            let siblings: Vec<NodeKey> = self.part.children(parent).take(index).collect();
            siblings
                .into_iter()
                .rev()
                .find_map(|sibling| self.paragraphs_within(sibling).last().copied())
        };
        let caret = after.or_else(before).ok_or(Refusal::NoSuchElement)?;
        self.forget_paragraphs(table, caret);
        self.remove(table)?;
        self.changes.record(BlockChange::Removed { node: table });
        Ok(caret)
    }

    /// Sets or removes the properties `properties` of each cell of `cells`, and gives the
    /// selection after it: a caret at the start of the first cell.
    fn set_cell_properties(
        &mut self,
        cells: &[NodeKey],
        properties: &[CellProperty],
    ) -> Result<EditRange, Refusal> {
        for property in properties {
            if let CellProperty::Shading(Some(fill)) = property
                && !is_color(fill)
            {
                return Err(Refusal::InvalidValue);
            }
        }
        let mut caret = None;
        for node in cells {
            let (cell, _, table) = self.cell_place(*node)?;
            check_unlocked(&self.part, cell)?;
            let own = self.cell_properties(cell)?;
            for property in properties {
                match property {
                    CellProperty::Shading(fill) => self.set_shading(own, CELL, fill.as_deref())?,
                    CellProperty::VerticalAlignment(alignment) => {
                        let name = alignment.map(CellAlignment::name);
                        self.set_value(own, CELL, "vAlign", name)?;
                    }
                    CellProperty::Width(width) => match width {
                        Some(width) => {
                            let width = width.to_string();
                            self.set_child(own, CELL, "tcW", &[("w", &width), ("type", "dxa")])?;
                        }
                        None => self.remove_children(own, &["tcW"])?,
                    },
                }
            }
            self.remove_if_empty(own)?;
            self.changes.record(BlockChange::Changed { node: table });
            caret = caret.or_else(|| self.first_paragraph_within(cell));
        }
        let caret = caret.ok_or(Refusal::NoSuchElement)?;
        Ok(EditRange::caret(EditPosition::new(
            caret,
            0,
            Affinity::After,
        )))
    }
}
