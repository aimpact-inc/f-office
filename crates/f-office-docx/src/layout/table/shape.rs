//! The table after the cascade: its grid lines, the regions and styles of its cells, and
//! their margins and borders.

use std::borrow::Cow;
use std::cell::OnceCell;

use f_office_units::Length;

use super::borders::SideLines;
use super::columns::CellContent;
use super::join::{SeamCell, TableJoin};
use super::{
    ClosingStart, Gaps, MergeAbove, Sides, Slot, Span, TopPart, drawn_line, heavier, line_room,
    width,
};
use crate::layout::Column;
use crate::layout::decisions::TableRules;
use crate::mode::ModeRules;
use crate::props::{Border, Color};
use crate::styles::TableStyle;
use crate::table::{Merge, Region, Side, Table, TableAlignment, TableBorders, TableProps};

/// Where a row stands at a page break. A row that starts a page, below no row of its table,
/// takes the line of the table's top edge; a row below the header rows that repeat at the top
/// of a page meets the last of them; and a row that ends a page, above the next row of its
/// table, takes the line of its bottom edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PageEdges {
    /// What of its table stands above the row on its page.
    pub(super) above: Above,
    /// Whether the row ends a page above the next row of its table.
    pub(super) foot: bool,
}

/// What of its table stands above a row on its page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Above {
    /// The row before it in the table.
    #[default]
    Row,
    /// No row: the row starts a page.
    Nothing,
    /// The header rows that repeat at the top of the page, of which the row meets the last as
    /// it meets the row before it on one page, with the room that the line drawn there gets.
    Headers(HeaderRoom),
}

/// The room of the row below the header rows that repeat at the top of a page, where the line
/// drawn above it is the wider of its own top line and the last header row's bottom line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeaderRoom {
    /// The room of that drawn line, as below the row before it on one page.
    Line,
    /// The room of the line between it and the row before it in the table, which stands at
    /// the foot of the page before.
    RowBefore,
    /// The room of the line that a row that starts a page takes: the top line that its cells
    /// set, else the table's top line. The part of a split row on a later page takes it where
    /// the row would take [`HeaderRoom::RowBefore`] and the target says so.
    PageTop,
}

/// A table after the cascade, with the x of its grid lines: the cells of each row with their
/// grid lines, margins and borders, which it builds each time that it is asked, since it keeps
/// no slots.
pub(super) struct TableGrid<'t> {
    pub(super) table: &'t Table,
    pub(super) props: TableProps,
    pub(super) style: TableStyle,
    pub(super) lines: Vec<Length>,
    /// The number of grid columns.
    pub(super) columns: usize,
    /// The number of rows at the top that repeat on each page.
    pub(super) headers: usize,
    /// For a left-aligned table, how far the left edge of the text column lies right of the
    /// device grid: Word draws the lines inside the table from the column edge rounded to the
    /// grid, a half up or down as the target's quirk `TableLines` says. For a centered table
    /// under `CenteredTableLines::FromOuterEdge`, how far the outer edge of its left border
    /// lies right of its rounded dot, and under `CenteredTableLinesBefore15::FromColumnEdge`,
    /// how far the left edge of the text column lies right of its rounded dot. Any other table
    /// has none.
    pub(super) rounding: Option<Length>,
    /// For a left-aligned table whose cells run from left to right, or a centered one that
    /// takes a rounding from its outer edge, what the shift of its grid right of its indent or
    /// outer edge gains when it is rounded up to whole twips; for a centered one that takes a
    /// rounding from the column edge, the half twip that the half of an odd free width loses
    /// when it is rounded down to whole twips, as a length of zero or less. A target whose
    /// table lines are centered on their grid lines, rounded to the device, centers them that
    /// much further right (`TableLines::RoundsCenters`).
    pub(super) twip_rest: Length,
    /// For a centered table that takes a rounding from the column edge, that edge's dot: a
    /// line whose center lies left of it on exactly half a dot takes the dot below. A center
    /// on exactly half a dot takes the dot above in every other case.
    pub(super) halves_away_from: Option<Length>,
    /// What the start of its cells' text takes from the table.
    pub(super) text_start: TextStart,
    /// For a centered table from mode 15 whose cells run from left to right, under
    /// `CenteredTablePlace::FixedPointHalf`, the outer edge of its left border in fixed-point
    /// points, from which its lines and the text edges of its cells take their dots. Any other
    /// table has none.
    pub(super) outer_place: Option<crate::grid::FixedPlace>,
    /// What the shape takes from the target: how the first cell sets the grid, the columns of a
    /// table with cell spacing, the room of the line between two rows, what a merged cell takes
    /// over its rows, and the borders of the outer cells and of the style regions.
    pub(super) table_rules: TableRules,
    /// The layout device, which draws the cells' side lines.
    pub(super) device: crate::grid::Device,
    /// Whether `w:compat/w:alignTablesRowByRow` aligns each row's actual cell span independently
    /// of `w:gridBefore` and `w:gridAfter`.
    pub(super) align_rows: bool,
    /// Adjacent-table joining context for this table.
    pub(super) join: TableJoin,
    /// The cells of each row with the grid columns that they cover.
    pub(super) spans: Vec<Vec<Span<'t>>>,
}

/// A table after the cascade with its grid lines ([`TableGrid`]), which keeps the slots of each
/// row between two rows of the table on one page, each row's built once, when it is first
/// asked for. It is made from the finished grid, so that no slot is asked for before the grid
/// lines are set.
pub(super) struct Shape<'t> {
    /// The table with its grid lines.
    pub(super) grid: TableGrid<'t>,
    /// The kept slots, one cell for each row of the table.
    slots: Vec<OnceCell<Vec<Slot<'t>>>>,
    /// `column.left` of the column this shape's grid lines currently sit in.
    column_left: Length,
    /// Whether the table follows `self.column` across column/page breaks (inline body table).
    follows_column: bool,
    /// Whether the grid lines moved from the column where the table started.
    moved: bool,
}

/// What the start of a cell's text takes from its table.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TextStart {
    /// For a centered table before mode 15 under `CenteredTableTextBefore15::WholeTwip`, whose
    /// cells run from left to right, the half twip that its place loses when the half of an
    /// odd free width is rounded down to whole twips, as a length of zero or less; for a
    /// left-aligned or centered table from mode 15 under `EdgeTableText::WholeTwipBorder`, what
    /// half its left border gains when it is rounded up to whole twips. The upright text of its
    /// cells starts that much further right. Any other table has none.
    pub(super) rest: Length,
    /// Whether the table lays out in the edge-aligned mode, from mode 15, which decides how far
    /// right of its left grid line the text of a cell starts whose left margin is less than
    /// half its left line ([`crate::layout::decisions::cell_text_room`]).
    pub(super) edge_aligned: bool,
}

/// The cells of a row with the grid columns that they cover.
/// The half twip that a centered table's first grid line `start` loses when it is put on a
/// whole twip past the left edge `left` of its text column: zero for an even free width, minus
/// half a twip for an odd one, the half dropped toward the left.
fn half_twip_rest(start: Length, left: Length) -> Length {
    Length::from_units(-(start - left).units().rem_euclid(Length::UNITS_PER_TWIP))
}

/// The space of a border side of `none` that names one ([`Side::Spaced`]), else zero.
fn side_space(side: Option<Side>) -> Length {
    match side {
        Some(Side::Spaced(space)) => space,
        _ => Length::ZERO,
    }
}

pub(super) fn row_spans(row: &crate::table::Row) -> Vec<Span<'_>> {
    let mut end = row.grid_before;
    row.cells
        .iter()
        .map(|cell| {
            let first = end;
            end += cell.span.get();
            Span { cell, first, end }
        })
        .collect()
}

/// What a table's shape takes from the layout.
#[derive(Clone, Copy)]
pub(super) struct Context {
    /// The rules of the compatibility mode.
    pub(super) rules: ModeRules,
    /// The layout device.
    pub(super) device: crate::grid::Device,
    /// What the shape takes from the target: how the first cell sets the grid, the columns of a
    /// table with cell spacing, the room of the line between two rows, what a merged cell takes
    /// over its rows, and the borders of the outer cells and of the style regions.
    pub(super) table_rules: TableRules,
    /// Whether the section runs from right to left (`w:bidi`).
    pub(super) right_to_left: bool,
    /// Whether `w:compat/w:alignTablesRowByRow` aligns each row independently.
    pub(super) align_rows: bool,
}

/// Resolved cell style and horizontal margins needed to measure cell content before column
/// widths are solved.
#[derive(Clone, Default)]
pub(super) struct CellMeasureStyle {
    pub(super) style: TableStyle,
    pub(super) margin_left: Length,
    pub(super) margin_right: Length,
}

/// Computes the resolved [`CellMeasureStyle`] for every cell of `table` before column widths are
/// solved.
pub(super) fn cell_styles_and_margins(
    table: &Table,
    style: &TableStyle,
    context: &Context,
) -> Vec<Vec<CellMeasureStyle>> {
    let mut props = style.table.clone();
    props.apply(&table.props);
    let columns = table.region_columns();
    let grid = TableGrid {
        table,
        props,
        style: style.clone(),
        lines: Vec::new(),
        columns,
        headers: 0,
        rounding: None,
        twip_rest: Length::ZERO,
        halves_away_from: None,
        text_start: TextStart::default(),
        outer_place: None,
        table_rules: context.table_rules,
        device: context.device,
        align_rows: false,
        join: TableJoin::default(),
        spans: table.rows.iter().map(row_spans).collect(),
    };
    grid.spans
        .iter()
        .enumerate()
        .map(|(row, spans)| {
            spans
                .iter()
                .map(|span| {
                    let margins = grid.own_margins(row, *span);
                    CellMeasureStyle {
                        style: grid.region_style(row, *span),
                        margin_left: margins.left,
                        margin_right: margins.right,
                    }
                })
                .collect()
        })
        .collect()
}

impl<'t> Shape<'t> {
    /// The shape of `table` in `column`, with the grid lines of [`TableGrid::new`] and a cell
    /// of kept slots for each row.
    pub(super) fn new(
        table: &'t Table,
        style: TableStyle,
        column: &Column,
        context: &Context,
        cells: &[Vec<CellContent>],
    ) -> Self {
        Self::new_with_join(table, style, column, context, cells, TableJoin::default())
    }

    pub(super) fn new_with_join(
        table: &'t Table,
        style: TableStyle,
        column: &Column,
        context: &Context,
        cells: &[Vec<CellContent>],
        join: TableJoin,
    ) -> Self {
        Self {
            grid: TableGrid::new_with_join(table, style, column, *context, cells, join),
            slots: table.rows.iter().map(|_| OnceCell::new()).collect(),
            column_left: column.left,
            follows_column: table.props.placement.is_none() && column.cell.is_none(),
            moved: false,
        }
    }

    /// Whether this table follows the body's column across column and page breaks.
    pub(super) const fn follows_column(&self) -> bool {
        self.follows_column
    }

    /// Whether the grid lines moved from the column where the table started to another.
    pub(super) const fn moved(&self) -> bool {
        self.moved
    }

    /// Realigns an inline body table's grid lines and cached slots to `column` after moving to a
    /// new column or mirrored page. Returns the horizontal shift of the table's left edge.
    pub(super) fn realign_to(&mut self, column: &Column, context: &Context) -> Length {
        if !self.follows_column || column.left == self.column_left {
            return Length::ZERO;
        }
        let old_left = self.grid.left_edge();
        let widths = self.grid.column_widths_drawn();
        let rules = context.rules.for_table(column.cell.is_some());
        self.grid.place_in(column, &widths, rules, *context);
        for cell in &mut self.slots {
            cell.take();
        }
        self.column_left = column.left;
        self.moved = true;
        self.grid.left_edge() - old_left
    }

    /// The cells of a row with their grid lines, margins and borders, between two rows of the
    /// table on one page.
    pub(super) fn slots(&self, row: usize) -> &[Slot<'t>] {
        self.slots.get(row).map_or(&[], |slots| {
            slots.get_or_init(|| self.grid.build_slots(row, PageEdges::default()))
        })
    }

    /// The cells of a row with their grid lines, margins and borders, where the row stands at
    /// the page's edges `edges`: the kept slots between two rows on one page, and slots built
    /// for the row at a page's top or foot.
    pub(super) fn slots_at(&self, row: usize, edges: PageEdges) -> Cow<'_, [Slot<'t>]> {
        if edges == PageEdges::default() {
            Cow::Borrowed(self.slots(row))
        } else {
            Cow::Owned(self.grid.build_slots(row, edges))
        }
    }

    /// The cells of row `row` for its part that meets `above` on its page: in a table with
    /// cell spacing whose own outline opens each page's part (`TableGrid::page_part_lines`),
    /// with the room of the line that opens a part at a page's top; else the row's cells.
    pub(super) fn part_slots(&self, row: usize, above: Above) -> Cow<'_, [Slot<'t>]> {
        if self.grid.page_part_lines(row).is_some() {
            self.slots_at(row, PageEdges { above, foot: false })
        } else {
            Cow::Borrowed(self.slots(row))
        }
    }

    /// The room of the border below a row.
    pub(super) fn bottom_border(&self, row: usize) -> Length {
        // With cell spacing, a row holds its cells' bottom lines and the spacing below them,
        // and the table's bottom line follows the spacing again below the last row.
        if let Some(spacing) = self.grid.spacing() {
            let last = row + 1 >= self.grid.table.rows.len() && !self.grid.continues_after();
            let bottom = if last {
                width(self.grid.outline(row).bottom)
            } else {
                Length::ZERO
            };
            return spacing + bottom;
        }
        if row + 1 >= self.grid.table.rows.len() && self.grid.continues_after() {
            return Length::ZERO;
        }
        self.slots(row)
            .iter()
            .map(|slot| slot.bottom_room)
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// The room of the line below a row that ends a page: the line of the row's outer edge,
    /// the cell's own bottom line or the table's, as below the table's last row.
    pub(super) fn foot_border(&self, row: usize) -> Length {
        if self.grid.spacing().is_some() {
            // Below a row other than the table's last, a part of the table that the page's
            // foot ends takes the line that closes it there, where the target draws one.
            let last = row + 1 >= self.grid.table.rows.len();
            return match self.grid.page_part_lines(row) {
                Some((_, foot)) if !last => width(foot),
                _ => self.bottom_border(row),
            };
        }
        let foot = PageEdges {
            foot: true,
            ..PageEdges::default()
        };
        self.slots_at(row, foot)
            .iter()
            .map(|slot| slot.bottom_room)
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// The room below the content of a row that splits at a page's foot: the border below the
    /// row, and in a table with cell spacing whose page parts the target closes as tables of
    /// their own, the cells' bottom lines with the spacing below them and the line that closes
    /// the part there (`TableGrid::page_part_lines`).
    pub(super) fn split_foot_room(&self, row: usize) -> Length {
        match self.grid.page_part_lines(row) {
            Some((_, foot)) => Self::bottoms(self.slots(row)) + width(foot),
            None => self.bottom_border(row),
        }
    }

    /// What a row of a table with cell spacing holds below its cells' content: the largest of
    /// its cells' bottom lines with the spacing below them. Zero without cell spacing.
    pub(super) fn bottoms(slots: &[Slot]) -> Length {
        slots
            .iter()
            .filter_map(|slot| Some(slot.gaps?.bottom + width(slot.borders.bottom)))
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// The part of a row above the content of its cells: the largest room of the cells' top
    /// borders, and with cell spacing the gap above the cells' boxes too.
    pub(super) fn top_part(slots: &[Slot]) -> Length {
        slots
            .iter()
            .map(|slot| slot.gaps.map_or(Length::ZERO, |gaps| gaps.top) + slot.top_room)
            .max()
            .unwrap_or(Length::ZERO)
    }
}

impl<'t> TableGrid<'t> {
    /// The widths of the grid columns between the grid lines, from the leading edge: of a
    /// right-to-left table, from its right edge.
    pub(super) fn column_widths_drawn(&self) -> Vec<Length> {
        self.lines
            .windows(2)
            .filter_map(|pair| match pair {
                [a, b] => Some(if b >= a { *b - *a } else { *a - *b }),
                _ => None,
            })
            .collect()
    }

    /// The table after the cascade in `column`, with its grid lines and adjacent-table join context.
    pub(super) fn new_with_join(
        table: &'t Table,
        style: TableStyle,
        column: &Column,
        Context {
            rules,
            device,
            table_rules,
            right_to_left,
            align_rows,
        }: Context,
        content: &[Vec<CellContent>],
        join: TableJoin,
    ) -> Self {
        let mut props = style.table.clone();
        props.apply(&table.props);
        if let Some(anchor) = join.anchor {
            props.alignment = anchor.alignment;
            props.indent = anchor.indent;
        }
        let headers = if join.suppress_own_headers {
            0
        } else {
            table.rows.iter().take_while(|row| row.header).count()
        };
        let mut grid = Self {
            table,
            props,
            style,
            lines: Vec::new(),
            columns: 0,
            headers,
            rounding: None,
            twip_rest: Length::ZERO,
            halves_away_from: None,
            text_start: TextStart::default(),
            outer_place: None,
            table_rules,
            device,
            align_rows,
            join,
            spans: table.rows.iter().map(row_spans).collect(),
        };
        // A nested table takes the rule from mode 15 in every mode.
        let rules = rules.for_table(column.cell.is_some());
        let widths = grid.solve_columns(column, rules, content);
        grid.place_in(
            column,
            &widths,
            rules,
            Context {
                rules,
                device,
                table_rules,
                right_to_left,
                align_rows,
            },
        );
        grid
    }

    /// Places the grid lines and device-rounding state of `self` for `widths` inside `column`.
    fn place_in(
        &mut self,
        column: &Column,
        widths: &[Length],
        rules: ModeRules,
        Context {
            device,
            right_to_left,
            ..
        }: Context,
    ) {
        self.rounding = None;
        self.twip_rest = Length::ZERO;
        self.halves_away_from = None;
        self.text_start = TextStart {
            rest: Length::ZERO,
            edge_aligned: rules.aligns_table_edge(),
        };
        self.outer_place = None;
        let total: Length = widths.iter().copied().sum();
        let left_extra = if !self.right_to_left()
            && matches!(self.props.alignment, None | Some(TableAlignment::Start))
        {
            self.join.left_extra()
        } else {
            Length::ZERO
        };
        let start = self.start(column, total, rules) + left_extra;
        // The lines of a left-aligned table are drawn from the column edge rounded to the
        // device grid: to the nearest dot, a half as the target's quirks `TableLines` and
        // `TableEdgeHalves` say.
        match self.props.alignment {
            Some(TableAlignment::Start) | None => {
                let left = column.left;
                let rounded = device.table_line_edge(left, self.takes_edge_halves(column));
                self.rounding = Some(left - rounded);
                if !self.right_to_left() {
                    let shift = self.edge_shift(rules);
                    self.twip_rest = shift.up_to_whole(Length::UNITS_PER_TWIP) - shift;
                }
                self.text_start.rest = self.whole_twip_border_text(&device, rules);
            }
            Some(TableAlignment::Center) if !self.right_to_left() => {
                if rules.aligns_table_edge() {
                    self.outer_place = self.fixed_outer_edge(&device, column, total);
                    self.round_outer_edge(&device, start, rules);
                    self.text_start.rest = device.edge_text_gain(self.edge_shift(rules));
                } else {
                    self.round_column_edge(&device, column, start);
                    self.text_start.rest = self.whole_twip_text(&device, column, start);
                }
            }
            Some(TableAlignment::Center | TableAlignment::End) => {}
        }
        self.lines = std::iter::once(start)
            .chain(widths.iter().scan(start, |x, &width| {
                *x += width;
                Some(*x)
            }))
            .collect();
        if self.right_to_left() {
            self.mirror(column, rules, right_to_left);
        }
    }

    /// Mirrors the grid of a right-to-left table across the text column, so that its cells
    /// run from the right and its leading edge, with the indent, is at the right. In a
    /// right-to-left `section`, from mode 15, a table that then starts left of the column
    /// starts at the column's left edge and goes over its right edge instead, whatever its
    /// indent and alignment.
    fn mirror(&mut self, column: &Column, rules: ModeRules, section: bool) {
        let axis = column.left * 2 + column.width;
        for line in &mut self.lines {
            *line = axis - *line;
        }
        let over = column.left - self.left_edge();
        if over > Length::ZERO && section && rules.starts_wide_right_to_left_table_at_left() {
            for line in &mut self.lines {
                *line += over;
            }
        }
    }

    /// Whether the cells run from right to left (`w:bidiVisual`).
    pub(super) fn right_to_left(&self) -> bool {
        self.props.right_to_left == Some(true)
    }

    /// The x of the first grid line. In a mode before 15, the text of the first cell lines up
    /// with the indent, so the grid line sits one cell margin further left, and a right-aligned
    /// table extends its trailing cell margin past the trailing column edge. From mode 15, the
    /// outer edge of the border sits at the alignment edge: left-aligned shifts right by half
    /// the left border (or `leading_shift` for RTL), centered shifts by half the difference of
    /// half outer borders (or half `leading_shift` for RTL), and LTR right-aligned shifts left
    /// by half the right border.
    fn start(&self, column: &Column, total: Length, rules: ModeRules) -> Length {
        let (left, width) = (column.left, column.width);
        match self.props.alignment {
            Some(TableAlignment::Center) => {
                left + (width - total).div_toward_zero(2)
                    + self.align_shift(crate::props::Align::Center, false, rules)
            }
            Some(TableAlignment::End) => {
                left + width - total + self.align_shift(crate::props::Align::End, false, rules)
            }
            Some(TableAlignment::Start) | None => {
                let mut indent = self.props.indent.unwrap_or(Length::ZERO);
                if column.cell.is_some() {
                    indent = indent.max(Length::ZERO);
                }
                left + indent + self.indent_shift(rules)
            }
        }
    }

    /// Horizontal shift of an aligned table's first grid line (`floating = false` for inline
    /// `Center`/`End` before RTL mirroring; `floating = true` for floating `Start`/`Center`/`End`
    /// already resolved for page parity).
    pub(super) fn align_shift(
        &self,
        align: crate::props::Align,
        floating: bool,
        rules: ModeRules,
    ) -> Length {
        let slots = self.build_slots(0, PageEdges::default());
        let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
            return Length::ZERO;
        };
        if rules.aligns_table_edge() {
            if self.right_to_left() {
                self.rtl_edge_align_shift(align, floating, first, rules)
            } else {
                self.ltr_edge_align_shift(align, floating, first, last)
            }
        } else {
            self.margin_align_shift(align, floating, first, last)
        }
    }

    /// Border shift for an LTR aligned inline or floating table from mode 15 on.
    fn ltr_edge_align_shift(
        &self,
        align: crate::props::Align,
        floating: bool,
        first: &Slot,
        last: &Slot,
    ) -> Length {
        use crate::props::Align;
        let half_left = width(first.borders.left).div_toward_zero(2);
        let half_right = if floating {
            self.floating_max_half_right()
        } else {
            width(last.borders.right).div_toward_zero(2)
        };
        match align {
            Align::Start | Align::Inside => half_left,
            Align::Center => (half_left - half_right).div_toward_zero(2),
            Align::End | Align::Outside => -half_right,
        }
    }

    /// Maximum right-edge overhang across all rows of an aligned LTR floating table from mode 15:
    /// each row's last cell contributes half its drawn right border width, or
    /// `FLOATING_UNBORDERED_RIGHT_HALF` (15 twips) when that cell has no drawn right border and
    /// either the row's table-level right border is not `nil` or the cell sets `w:tcBorders/w:right`.
    fn floating_max_half_right(&self) -> Length {
        (0..self.table.rows.len())
            .filter_map(|row| {
                let last = *self.spans(row).last()?;
                let drawn = self.own_borders(row, last, PageEdges::default()).right;
                let half = if let Some(border) = drawn {
                    border.width.div_toward_zero(2)
                } else if self.row_borders(row).right != Some(Side::Nil)
                    || last.cell.borders.right.is_some()
                {
                    crate::params::FLOATING_UNBORDERED_RIGHT_HALF
                } else {
                    Length::ZERO
                };
                Some(half)
            })
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// Border shift for an RTL aligned inline or floating table from mode 15 on.
    fn rtl_edge_align_shift(
        &self,
        align: crate::props::Align,
        floating: bool,
        first: &Slot,
        rules: ModeRules,
    ) -> Length {
        use crate::props::Align;
        if !floating {
            return match align {
                Align::Center => self
                    .leading_shift(rules)
                    .map_or(Length::ZERO, |shift| shift.div_toward_zero(2)),
                _ => Length::ZERO,
            };
        }
        let inside = self.floating_inside_shift(rules).unwrap_or(Length::ZERO);
        let half_leading = self
            .table_rules
            .leading_and_inside(|| width(first.borders.right).div_toward_zero(2))
            .unwrap_or(Length::ZERO);
        match align {
            Align::Start | Align::Inside => inside,
            Align::Center => inside - half_leading.div_toward_zero(2),
            Align::End | Align::Outside => inside - half_leading,
        }
    }

    /// Cell-margin shift for an aligned inline or floating table before mode 15.
    fn margin_align_shift(
        &self,
        align: crate::props::Align,
        floating: bool,
        first: &Slot,
        last: &Slot,
    ) -> Length {
        use crate::props::Align;
        if self.right_to_left() {
            match (floating, align) {
                (false, Align::End | Align::Outside) => last.margins.left,
                (true, Align::Center) => first.margins.right.div_toward_zero(2),
                (true, Align::End | Align::Outside) => first.margins.right,
                _ => Length::ZERO,
            }
        } else {
            match align {
                Align::Start | Align::Inside => -first.margins.left,
                Align::Center => Length::ZERO,
                Align::End | Align::Outside => last.margins.right,
            }
        }
    }

    /// How far the first grid line of a table in the text at its leading edge lies in from its
    /// indent (`rules`): [`Self::leading_shift`] for a right-to-left table where the target
    /// takes it, else [`Self::edge_shift`].
    pub(super) fn indent_shift(&self, rules: ModeRules) -> Length {
        self.leading_shift(rules)
            .unwrap_or_else(|| self.edge_shift(rules))
    }

    /// How far the leading grid line of a right-to-left table at its leading edge lies in from
    /// the indent from mode 15 (`rules`), where the target places it by the lines of its first
    /// row's first and last cell: half the first cell's line at the leading edge, its own or
    /// else the table's, plus half the last cell's line that the file calls left, its own or
    /// else the table's vertical line between cells, which in a row of one cell is the line at
    /// the leading edge again. `None` for another table, before mode 15 and where the target
    /// takes the rule of a table from the left ([`Self::edge_shift`]).
    ///
    /// The slots of a right-to-left table are mirrored: a cell's line that the file calls left
    /// is on its slot's right.
    fn leading_shift(&self, rules: ModeRules) -> Option<Length> {
        if !self.right_to_left() || !rules.aligns_table_edge() {
            return None;
        }
        let slots = self.build_slots(0, PageEdges::default());
        let (first, last) = (slots.first()?, slots.last()?);
        self.table_rules.leading_and_inside(|| {
            width(first.borders.right).div_toward_zero(2)
                + width(last.own_borders.right).div_toward_zero(2)
        })
    }

    /// How far the leftmost grid line of a floating table placed at an offset from its anchor
    /// lies right of that offset (`rules`): [`Self::floating_inside_shift`] for a right-to-left
    /// table where the target takes it, else [`Self::edge_shift`].
    pub(super) fn offset_shift(&self, rules: ModeRules) -> Length {
        self.floating_inside_shift(rules)
            .unwrap_or_else(|| self.edge_shift(rules))
    }

    /// How far the leftmost grid line of a floating right-to-left table placed at an offset lies
    /// left of that offset from mode 15 (`rules`), as a negative length, where the target places
    /// it by the lines of its first row's cells: half the last cell's line that the file calls
    /// left, its own or else the table's vertical line between cells, which in a row of one cell
    /// is the line at the leading edge. The line at the leading edge does not count, as it does
    /// for a table in the text ([`Self::leading_shift`]). `None` for another table, before mode
    /// 15 and where the target takes the rule of a table from the left ([`Self::edge_shift`]).
    fn floating_inside_shift(&self, rules: ModeRules) -> Option<Length> {
        if !self.right_to_left() || !rules.aligns_table_edge() {
            return None;
        }
        let slots = self.build_slots(0, PageEdges::default());
        let last = slots.last()?;
        self.table_rules
            .leading_and_inside(|| -width(last.own_borders.right).div_toward_zero(2))
    }

    /// A centered table whose outer edge sits at its place (`rules`) and whose cells run from
    /// left to right takes its lines from the dot that [`crate::grid::Device::outer_edge_dot`]
    /// gives the outer edge of its left border, half the border left of its first grid line
    /// `start`, with its fixed-point place ([`Self::outer_place`]). The half border is rounded
    /// up to whole twips, as in a left-aligned table.
    fn round_outer_edge(&mut self, device: &crate::grid::Device, start: Length, rules: ModeRules) {
        let shift = self.edge_shift(rules);
        let outer = start - shift;
        let Some(rounded) = device.outer_edge_dot(outer, self.outer_place) else {
            return;
        };
        self.rounding = Some(outer - rounded);
        self.twip_rest = shift.up_to_whole(Length::UNITS_PER_TWIP) - shift;
    }

    /// The outer edge of a centered table whose outer edge sits at its place and whose cells
    /// run from left to right, in fixed-point points where the device keeps one: half of the
    /// free width of `column` less the average outer half border, a grid `total` wide
    /// ([`crate::grid::Device::centered_outer_edge`]).
    fn fixed_outer_edge(
        &self,
        device: &crate::grid::Device,
        column: &Column,
        total: Length,
    ) -> Option<crate::grid::FixedPlace> {
        let slots = self.build_slots(0, PageEdges::default());
        let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
            return None;
        };
        let half_left = width(first.borders.left).div_toward_zero(2);
        let half_right = width(last.borders.right).div_toward_zero(2);
        device.centered_outer_edge(
            (column.origin, column.left),
            (column.width, total),
            (half_left + half_right).div_toward_zero(2),
        )
    }

    /// Whether `column`'s left edge on exactly half a dot takes the dot that the target's
    /// `TableEdgeHalves` says: the edge of the page's text column for a table in it, and the
    /// table's own place for a floating table placed at an offset across. Not a floating table
    /// aligned across, such as a centered one, whose place lies apart from F-Office's by a
    /// fraction of a twip, and not a nested table, whose column's edge is a cell's text edge.
    fn takes_edge_halves(&self, column: &Column) -> bool {
        column.cell.is_none()
            && self
                .props
                .placement
                .is_none_or(|place| place.x_align.is_none())
    }

    /// A centered table before mode 15 whose cells run from left to right takes its lines from
    /// the dot that [`crate::grid::Device::column_edge_dot`] gives the left edge of the text
    /// column. Its first grid line `start` lies half the free width right of that edge; the
    /// half twip of an odd free width is dropped toward the left, and a line's center on
    /// exactly half a dot is rounded away from the edge's dot.
    fn round_column_edge(&mut self, device: &crate::grid::Device, column: &Column, start: Length) {
        let left = column.left;
        let Some(rounded) = device.column_edge_dot(left, self.takes_edge_halves(column)) else {
            return;
        };
        self.rounding = Some(left - rounded);
        self.twip_rest = half_twip_rest(start, left);
        self.halves_away_from = Some(rounded);
    }

    /// What the text of a centered table's cells before mode 15, whose cells run from left to
    /// right, loses when the table's first grid line `start` is put on a whole twip past the
    /// left edge of the text column: the half twip of an odd free width, dropped toward the
    /// left, as [`crate::grid::Device::centered_text_loss`] says.
    fn whole_twip_text(
        &self,
        device: &crate::grid::Device,
        column: &Column,
        start: Length,
    ) -> Length {
        let _ = self;
        device.centered_text_loss(half_twip_rest(start, column.left))
    }

    /// What the upright text of the cells of a table whose outer edge sits at its place
    /// (`rules`) and whose cells run from left to right gains when half its left border, by
    /// which its first grid line lies right of its outer edge, is rounded up to whole twips, as
    /// [`crate::grid::Device::edge_text_gain`] says. Any other table gains nothing.
    fn whole_twip_border_text(&self, device: &crate::grid::Device, rules: ModeRules) -> Length {
        if !rules.aligns_table_edge() || self.right_to_left() {
            return Length::ZERO;
        }
        device.edge_text_gain(self.edge_shift(rules))
    }

    /// How far the first grid line of a left-aligned table lies right of its indent.
    ///
    /// [`TableGrid::new`] asks for it before the grid lines are set; it reads none of the
    /// fields of the first row's slots that the lines give.
    pub(super) fn edge_shift(&self, rules: ModeRules) -> Length {
        if let Some(shift) = self.join.anchor.and_then(|anchor| anchor.edge_shift) {
            return shift;
        }
        match self.build_slots(0, PageEdges::default()).first() {
            Some(slot) if rules.aligns_table_edge() => width(slot.borders.left).div_toward_zero(2),
            // An explicit indent fixes the first cell text start; an absent indent fixes
            // the grid at the column edge. Cell spacing keeps its earlier rule unless the
            // quirk extends the rule to it.
            Some(slot)
                if let Some(slot) =
                    self.table_rules.fixed_text_start(slot, slot.gaps.is_some())
                    && slot.left_margin_set =>
            {
                match (self.props.indent, slot.gaps) {
                    (None, _) => Length::ZERO,
                    (Some(_), None) => {
                        let half = width(slot.borders.left).div_toward_zero(2);
                        let half = self
                            .table_rules
                            .whole_twip_line_half(|| super::columns::ceil_twip(half))
                            .unwrap_or(half);
                        -slot.margins.left.max(half)
                    }
                    (Some(_), Some(gaps)) => {
                        -(slot.margins.left + gaps.left + width(slot.borders.left))
                    }
                }
            }
            Some(slot) => -slot.margins.left,
            None => Length::ZERO,
        }
    }

    /// The x of the table's leftmost grid line.
    pub(super) fn left_edge(&self) -> Length {
        self.lines.iter().copied().min().unwrap_or(Length::ZERO)
    }

    /// The width of the table between its outer grid lines.
    pub(super) fn width(&self) -> Length {
        self.lines.iter().copied().max().unwrap_or(Length::ZERO) - self.left_edge()
    }

    fn line(&self, index: usize) -> Length {
        self.lines
            .get(index)
            .or(self.lines.last())
            .copied()
            .unwrap_or(Length::ZERO)
    }

    /// The cells of a row with the grid columns that they cover.
    fn spans(&self, row: usize) -> &[Span<'t>] {
        self.spans.get(row).map_or(&[], Vec::as_slice)
    }

    /// The first cell of a row in the order of the markup, with what the table style gives
    /// the paragraphs of the cell.
    pub(super) fn first_cell(&self, row: usize) -> Option<(&'t crate::table::Cell, TableStyle)> {
        let span = *self.spans(row).first()?;
        Some((span.cell, self.region_style(row, span)))
    }

    /// The line whose room the content of the cell `span` of a row below `above` keeps, for a
    /// cell with its own top line `own` that meets the line `top` there.
    ///
    /// Below the header rows, from the mode that keeps it, the row's content keeps the room of
    /// the line between it and the row before it in the table. Below the row before it on one
    /// page, a cell meets the bottom line of each cell above it, and on a target that gives it
    /// their room, its content starts below the widest of them.
    fn room_line(
        &self,
        row: usize,
        span: Span<'t>,
        above: Above,
        (own, top): (Option<Border>, Option<Border>),
    ) -> Option<Border> {
        match above {
            Above::Headers(HeaderRoom::RowBefore) => {
                heavier(own, self.bottom_above(row, span.first, Above::Row))
            }
            Above::Headers(HeaderRoom::PageTop) => own,
            Above::Row => self
                .table_rules
                .cells_above(|| heavier(own, self.widest_bottom_above(row, span)))
                .unwrap_or(top),
            _ => top,
        }
    }

    /// Horizontal shift applied to `row`'s cells under `w:compat/w:alignTablesRowByRow`,
    /// aligning the row's actual cell span independently of `w:gridBefore` / `w:gridAfter`.
    /// Works identically in LTR (`lines` increasing) and RTL (`lines` mirrored/decreasing).
    fn row_shift(&self, row: usize) -> Length {
        if !self.align_rows
            || self.table.props.placement.is_some()
            || self.lines.len() <= self.columns
        {
            return Length::ZERO;
        }
        let spans = self.spans(row);
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
            return Length::ZERO;
        };
        let before = self.line(first.first) - self.line(0);
        let after = self.line(self.columns) - self.line(last.end);
        match self.props.alignment {
            Some(TableAlignment::Center) => (after - before).div_toward_zero(2),
            Some(TableAlignment::End) => after,
            Some(TableAlignment::Start) | None => Length::ZERO,
        }
    }

    /// Builds the slots of a row that stands at the page's edges `edges`.
    pub(super) fn build_slots(&self, row: usize, edges: PageEdges) -> Vec<Slot<'t>> {
        let spans = self.spans(row);
        let shift = self.row_shift(row);
        let own: Vec<Sides<Option<Border>>> = spans
            .iter()
            .map(|span| self.own_borders(row, *span, edges))
            .collect();
        let spacing = self.spacing();
        let edge = spans.len().saturating_sub(1);
        let largest = self.largest_margins(row, spans, &own);
        let closing_start = self.closing_start(row, spans);
        spans
            .iter()
            .enumerate()
            .map(|(i, span)| {
                let mine = own.get(i).copied().unwrap_or_default();
                let merged_above = row > 0 && self.merge_joins(row - 1, span.first);
                // A row that starts a page meets no line of the row above it there, and a row
                // below the header rows that repeat at the top of a page meets the bottom line
                // of the last of them.
                let above = self.bottom_above(row, span.first, edges.above);
                let top = heavier(mine.top, above);
                // The part of a split row that takes the room of a row that starts a page keeps
                // the room of that row's top line, under the line drawn above it.
                let room_top = match edges.above {
                    Above::Headers(HeaderRoom::PageTop) => self.page_top_line(row, *span),
                    _ => mine.top,
                };
                let room_line = self.room_line(row, *span, edges.above, (room_top, top));
                // A cell that goes on with a merge below the cell above it has no top line, but
                // at the top of a page, or below the header rows that repeat there, it starts
                // the region's part there and takes its own top line, as every cell of a row
                // that starts a page does.
                let joined_above = merged_above && edges.above == Above::Row;
                let margins = self.margins(row, *span, largest);
                let (own_room, edge_room) =
                    self.top_rooms(row, *span, edges, (room_top, room_line));
                let style = self.region_style(row, *span);
                let shading = self.fill_shading(row, *span, &style, merged_above);
                let left_margin_set = self.left_margin_set(row, span.cell, &style);
                let (borders, box_lines) =
                    self.slot_lines((row, i, *span), &own, above, joined_above);
                Slot {
                    cell: span.cell,
                    prev_cell: i.checked_sub(1).and_then(|j| spans.get(j)).map(|s| s.cell),
                    next_cell: spans.get(i + 1).map(|s| s.cell),
                    style,
                    shading,
                    first: span.first,
                    row,
                    merge_above: MergeAbove::of(merged_above, joined_above),
                    floating: self.table.props.placement.is_some(),
                    merged_below: self.merge_joins(row, span.first),
                    closing_start,
                    left: self.line(span.first) + shift,
                    right: self.line(span.end) + shift,
                    edge: self.left_edge() + shift,
                    rounding: self.rounding,
                    twip_rest: self.twip_rest,
                    halves_away_from: self.halves_away_from,
                    text_start: self.text_start,
                    outer_place: self.outer_place,
                    margins,
                    left_margin_set,
                    // With cell spacing, each cell keeps its own borders. Its box lies twice
                    // the spacing inside the table's lines and the spacing inside the grid
                    // lines between cells, so neighbor boxes are twice the spacing apart.
                    // Word draws the line between two rows, the wider of the two, from the upper
                    // row's bottom down, and the cell's content starts below that line or below
                    // the cell's own top line and its top margin, whichever is lower.
                    // A cell that goes on with a merged cell draws no line there, and on a target
                    // that gives it the room of that line all the same, its row takes it.
                    top_room: {
                        let room = if spacing.is_some() {
                            width(mine.top)
                        } else {
                            own_room.max(edge_room - margins.top)
                        };
                        if joined_above {
                            self.table_rules
                                .merged_top_room(room)
                                .unwrap_or(Length::ZERO)
                        } else {
                            room
                        }
                    },
                    bottom_room: self.bottom_room(row, *span, mine.bottom),
                    borders,
                    own_borders: mine,
                    logical_own_left: width(mine.left),
                    box_lines,
                    top_parts: self.slot_top_parts(row, *span, mine.top, (joined_above, edges)),
                    gaps: spacing.map(|s| Gaps {
                        left: if i == 0 { s * 2 } else { s },
                        right: if i == edge { s * 2 } else { s },
                        // The first row's boxes lie twice the spacing below the table's top
                        // line, and those of a part that a page's top starts one spacing below
                        // the line that opens the part there, if any.
                        top: if row == 0 && !self.joined_above() {
                            s * 2
                        } else {
                            s
                        } + width(self.opening_line(row, edges.above)),
                        bottom: s,
                        closing: self.closing_width(row),
                        spacing: s,
                    }),
                    sides: SideLines::default(),
                    table_layout: self.props.layout,
                }
            })
            .map(|slot| {
                let mut slot = if self.right_to_left() {
                    slot.mirrored()
                } else {
                    slot
                };
                // The side lines follow the slot's left and right as they stand, mirrored or not.
                slot.sides = SideLines::of(&self.device, &slot);
                slot
            })
            .collect()
    }

    /// The regions of the table style that format a cell, in the order in which they apply
    /// ([`crate::table::style_regions`]).
    fn regions(&self, row: usize, span: Span) -> Vec<Region> {
        let spans = self.spans(row);
        let before = |cell: &&Span| cell.first < span.first;
        let place = (spans.iter().filter(before).count(), spans.len());
        let formats = |region| self.style.formats(region);
        crate::table::style_regions(
            &self.props,
            formats,
            (
                self.join.row_offset + row,
                self.join.row_count(self.table.rows.len()),
            ),
            place,
        )
    }

    /// The paragraph and run properties that the table style gives a cell, with the
    /// formatting of its regions ([`TableStyle::for_regions`]).
    fn region_style(&self, row: usize, span: Span) -> TableStyle {
        self.style.for_regions(&self.regions(row, span))
    }

    /// Whether the cell, table style, row, table, or target default sets the cell's left margin.
    fn left_margin_set(&self, row: usize, cell: &crate::table::Cell, style: &TableStyle) -> bool {
        cell.margins.left.is_some()
            || style.cell_margins.left.is_some()
            || self.row_margins(row).left.is_some()
            || self.table_rules.unset_side_margin().is_some()
    }

    /// The cell margins set by the table style's `w:tcPr/w:tcMar` and its active conditional
    /// regions (`w:tblStylePr/w:tcPr/w:tcMar`) for a cell.
    fn style_cell_margins(&self, row: usize, span: Span) -> crate::table::Margins {
        let mut margins = self.style.cell_margins;
        for region in self.regions(row, span) {
            if let Some(region) = self.style.region(region) {
                margins.apply(&region.margins);
            }
        }
        margins
    }

    /// The cell of a row that covers a grid column.
    /// The shading that a cell's fill draws: its own, else the one that its table style gives
    /// it, as the target's [`TableRules::cell_fill`] chooses between them. A cell that goes on
    /// with a merged cell draws its first cell's instead, on a target whose merged cells take
    /// their first cell's fill over all their rows.
    fn fill_shading(
        &self,
        row: usize,
        span: Span<'t>,
        style: &TableStyle,
        merged_above: bool,
    ) -> Option<Color> {
        let first_fill = || {
            let (start, first) = self.region_start(row, span);
            let style = self.region_style(start, first).shading;
            self.table_rules.cell_fill(first.cell.shading, style)
        };
        merged_above
            .then(|| self.table_rules.first_cell_fill(first_fill))
            .flatten()
            .unwrap_or_else(|| self.table_rules.cell_fill(span.cell.shading, style.shading))
    }

    /// The row and the cell that start the merged cell that the cell `span` of `row` goes on
    /// with: the nearest cell above it in its first grid column that does not go on with a
    /// merged cell above it.
    fn region_start(&self, row: usize, span: Span<'t>) -> (usize, Span<'t>) {
        let mut start = row;
        while start > 0 && self.merge_joins(start - 1, span.first) {
            start -= 1;
        }
        let first = self
            .spans(start)
            .iter()
            .find(|above| above.first == span.first)
            .copied()
            .unwrap_or(span);
        (start, first)
    }

    fn span_at(&self, row: usize, column: usize) -> Option<Span<'t>> {
        let spans = self.spans(row);
        let index = spans.partition_point(|span| span.end <= column);
        spans
            .get(index)
            .filter(|span| span.first <= column)
            .copied()
    }

    /// How a line that closes the table or its part below row `row`, whose cells are `spans`,
    /// starts its dashes where the target starts such lines early: with the lead when the cells
    /// run from left to right and no merged region comes down into the row from the row above
    /// or goes on from it into the row below, as at a page's foot, else in place.
    fn closing_start(&self, row: usize, spans: &[Span<'t>]) -> ClosingStart {
        let merged = |row: usize| spans.iter().any(|span| self.merge_joins(row, span.first));
        let merged_above = row.checked_sub(1).is_some_and(merged);
        if self.right_to_left() || merged_above || merged(row) {
            ClosingStart::InPlace
        } else {
            ClosingStart::Lead
        }
    }

    /// Whether the cell of `row` that starts at the grid column `first` and the cell of the next
    /// row that starts there form one merged region: the cell of `row` is merged (`w:vMerge`)
    /// and the cell below goes on with it. A cell that goes on with a merge below a cell of the
    /// same column that merges nothing, or below no cell of that column, stands on its own. The
    /// flags of a slot that the cell is merged above and below both take this.
    fn merge_joins(&self, row: usize, first: usize) -> bool {
        let starts = |row: usize| {
            let spans = self.spans(row);
            spans
                .binary_search_by_key(&first, |span| span.first)
                .ok()
                .and_then(|index| spans.get(index))
                .map(|span| span.cell.merge)
        };
        matches!(starts(row), Some(Some(_))) && starts(row + 1) == Some(Some(Merge::Continue))
    }

    /// Whether the row below a row with this slot has cells, but none over the slot's grid
    /// columns, as below a cell over the columns that a shorter row leaves out
    /// (`w:gridBefore`, `w:gridAfter`).
    pub(super) fn open_below(&self, row: usize, slot: &Slot) -> bool {
        let below = self.spans(row + 1);
        let end = slot.first + slot.cell.span.get();
        let start = below.partition_point(|span| span.end <= slot.first);
        !below.is_empty() && below.get(start).is_none_or(|span| span.first >= end)
    }

    /// The bottom border of the cell above a grid column of a row, in the row that stands
    /// above it on its page (`above`): the row before it, none, or the last of the header rows
    /// that repeat at the top of the page.
    fn bottom_above(&self, row: usize, column: usize, above: Above) -> Option<Border> {
        match above {
            Above::Row if row == 0 => {
                let seam = self.join.seam.as_ref()?;
                let shift = self.row_shift(0);
                let (x0, x1) = (self.line(column) + shift, self.line(column + 1) + shift);
                seam.cells
                    .iter()
                    .find(|cell| cell.overlaps(x0, x1))
                    .and_then(|cell| cell.bottom)
            }
            Above::Row => {
                let above = row.checked_sub(1)?;
                let span = self.span_at(above, column)?;
                self.own_borders(above, span, PageEdges::default()).bottom
            }
            Above::Nothing => None,
            Above::Headers(_) => {
                if self.join.suppress_own_headers {
                    let headers = self.join.joined_headers.as_ref()?;
                    let shift = self.row_shift(row);
                    let (x0, x1) = (self.line(column) + shift, self.line(column + 1) + shift);
                    return headers
                        .cells
                        .iter()
                        .find(|cell| cell.overlaps(x0, x1))
                        .and_then(|cell| cell.bottom);
                }
                let above = self.has_headers_above(row).then(|| self.headers - 1)?;
                let span = self.span_at(above, column)?;
                self.own_borders(above, span, PageEdges::default()).bottom
            }
        }
    }

    /// The rooms above the content of the cell of `span` in row `row`: that of its own top side
    /// `own_top`, and that of the edge at the row's top. The edge's is the largest width and
    /// space of the sides that meet there, whichever line `line` the edge draws: the cell's own
    /// and, below the row before it, the bottom side of the cell above.
    fn top_rooms(
        &self,
        row: usize,
        span: Span,
        edges: PageEdges,
        (own_top, line): (Option<Border>, Option<Border>),
    ) -> (Length, Length) {
        let own = line_room(own_top).max(self.own_spaces(row, span).0);
        let above = if edges.above == Above::Row {
            self.bottom_room_above(row, span.first)
        } else {
            Length::ZERO
        };
        (own, above.max(line_room(line)).max(own))
    }

    /// The room that the bottom side of the cell of `span` in row `row` takes below a row at the
    /// bottom of the table or page.
    fn bottom_room(&self, row: usize, span: Span, bottom: Option<Border>) -> Length {
        if self.spacing().is_some() {
            width(bottom)
        } else {
            line_room(bottom).max(self.own_spaces(row, span).1)
        }
    }

    /// The room that the bottom side of the cell above grid column `column`, in the row before
    /// `row`, keeps above the content of row `row`: the width and the space of its line, or the
    /// space of its side of `none`.
    fn bottom_room_above(&self, row: usize, column: usize) -> Length {
        let Some(above) = row.checked_sub(1) else {
            let Some(seam) = self.join.seam.as_ref() else {
                return Length::ZERO;
            };
            let shift = self.row_shift(0);
            let (x0, x1) = (self.line(column) + shift, self.line(column + 1) + shift);
            return seam
                .cells
                .iter()
                .find(|cell| cell.overlaps(x0, x1))
                .map_or(Length::ZERO, |cell| cell.bottom_room());
        };
        self.span_at(above, column).map_or(Length::ZERO, |span| {
            let line = self.own_borders(above, span, PageEdges::default()).bottom;
            line_room(line).max(self.own_spaces(above, span).1)
        })
    }

    /// The widest bottom border of the cells of the row before `row` that cover one of the
    /// grid columns of `span`, by the rule of two lines that meet ([`heavier`]).
    fn widest_bottom_above(&self, row: usize, span: Span) -> Option<Border> {
        let Some(above) = row.checked_sub(1) else {
            let seam = self.join.seam.as_ref()?;
            let shift = self.row_shift(0);
            let (x0, x1) = (self.line(span.first) + shift, self.line(span.end) + shift);
            return seam
                .cells
                .iter()
                .filter(|cell| cell.overlaps(x0, x1))
                .map(|cell| cell.bottom)
                .fold(None, heavier);
        };
        let cells = self.spans(above);
        let start = cells.partition_point(|cell| cell.end <= span.first);
        cells
            .get(start..)?
            .iter()
            .take_while(|cell| cell.first < span.end)
            .map(|cell| self.own_borders(above, *cell, PageEdges::default()).bottom)
            .fold(None, heavier)
    }

    /// The lines whose room the cell `i` of `row`, at `span`, keeps and the lines of its own box,
    /// without a top line where it goes on with a merge below the cell above it
    /// (`joined_above`), of the cells' own lines `own` and the bottom line `above` of the cell
    /// above it. With cell spacing, the room is that of its own lines and its box draws the
    /// lines that the target gives a box ([`TableRules::inside_box_sides`]), else its own;
    /// without, the room is that of the lines that the table draws ([`Self::drawn_borders`]).
    fn slot_lines(
        &self,
        (row, i, span): (usize, usize, Span),
        own: &[Sides<Option<Border>>],
        above: Option<Border>,
        joined_above: bool,
    ) -> (Sides<Option<Border>>, Sides<Option<Border>>) {
        let mine = own.get(i).copied().unwrap_or_default();
        let (kept, lines) = if self.spacing().is_some() {
            let lines = self
                .table_rules
                .inside_box_sides(|| self.inside_box_sides(row, span))
                .unwrap_or(mine);
            (mine, lines)
        } else {
            (self.drawn_borders(own, i, above), mine)
        };
        let cut = |sides: Sides<Option<Border>>| Sides {
            top: sides.top.filter(|_| !joined_above),
            ..sides
        };
        (cut(kept), cut(lines))
    }

    /// The lines that the cell `i` of a row draws without cell spacing, of the cells' own lines
    /// `own`: its top line against the bottom line `above` of the cell above it, its left and
    /// right lines against the right line of the cell before it and the left line of the cell
    /// after it, each the line that the table draws where two cells meet ([`drawn_line`]), and
    /// its own bottom line. The room above its content takes the wider line as [`heavier`]
    /// picks it, which of two of one width is the cell's own.
    fn drawn_borders(
        &self,
        own: &[Sides<Option<Border>>],
        i: usize,
        above: Option<Border>,
    ) -> Sides<Option<Border>> {
        let side = |at: Option<usize>, pick: fn(&Sides<Option<Border>>) -> Option<Border>| {
            at.and_then(|at| own.get(at)).and_then(pick)
        };
        let mine = own.get(i).copied().unwrap_or_default();
        let rules = &self.table_rules;
        Sides {
            top: drawn_line(rules, mine.top, above),
            left: drawn_line(rules, mine.left, side(i.checked_sub(1), |s| s.right)),
            bottom: mine.bottom,
            right: drawn_line(rules, mine.right, side(Some(i + 1), |s| s.left)),
        }
    }

    /// The parts of the top line of the cell `span` of `row`, on a target whose cells above
    /// draw their own bottom lines along their widths ([`Self::top_parts`]): none with cell
    /// spacing, in a cell `joined_above` by a merge, or where the row meets no row above it.
    fn slot_top_parts(
        &self,
        row: usize,
        span: Span,
        own: Option<Border>,
        (joined_above, edges): (bool, PageEdges),
    ) -> Vec<TopPart> {
        if self.spacing().is_some() || joined_above || edges.above != Above::Row {
            return Vec::new();
        }
        self.table_rules
            .cells_above(|| self.top_parts(row, span, own))
            .unwrap_or_default()
    }

    /// The parts of the top line of the cell `span` of `row`, with its own top line `own`, where
    /// each cell of the row before it draws its own bottom line along its width: one part for
    /// each cell above, with that cell's grid lines and vertical lines, and one for each run of
    /// grid columns that no cell above covers, each the heavier of `own` and that cell's bottom
    /// line, with no part where neither is a line. None where one cell above covers the whole
    /// cell, whose top line is drawn whole.
    fn top_parts(&self, row: usize, span: Span, own: Option<Border>) -> Vec<TopPart> {
        let Some(above) = row.checked_sub(1) else {
            return self.seam_top_parts(span, own);
        };
        let shift = self.row_shift(row);
        let cells = self.spans(above);
        if shift != self.row_shift(above)
            || cells
                .iter()
                .any(|cell| cell.first <= span.first && span.end <= cell.end)
        {
            return Vec::new();
        }
        let lines: Vec<Sides<Option<Border>>> = cells
            .iter()
            .map(|cell| self.own_borders(above, *cell, PageEdges::default()))
            .collect();
        let line = |i: Option<usize>, pick: fn(&Sides<Option<Border>>) -> Option<Border>| {
            i.and_then(|i| lines.get(i)).and_then(pick)
        };
        let mut parts = Vec::new();
        let mut column = span.first;
        while column < span.end {
            let at = cells
                .iter()
                .position(|cell| (cell.first..cell.end).contains(&column));
            let (first, end, bottom, sides) =
                if let Some((i, cell)) = at.and_then(|i| cells.get(i).map(|cell| (i, cell))) {
                    (
                        cell.first,
                        cell.end,
                        line(Some(i), |s| s.bottom),
                        (
                            drawn_line(
                                &self.table_rules,
                                line(Some(i), |s| s.left),
                                line(i.checked_sub(1), |s| s.right),
                            ),
                            drawn_line(
                                &self.table_rules,
                                line(Some(i), |s| s.right),
                                line(Some(i + 1), |s| s.left),
                            ),
                        ),
                    )
                } else {
                    let next = cells.iter().position(|cell| cell.first > column);
                    let before = next.unwrap_or(cells.len()).checked_sub(1);
                    (
                        before.and_then(|i| cells.get(i)).map_or(0, |cell| cell.end),
                        next.and_then(|i| cells.get(i))
                            .map_or(span.end, |cell| cell.first),
                        None,
                        (line(before, |s| s.right), line(next, |s| s.left)),
                    )
                };
            if let Some(border) = drawn_line(&self.table_rules, own, bottom) {
                parts.push(TopPart {
                    left: self.line(first) + shift,
                    right: self.line(end) + shift,
                    sides,
                    border,
                });
            }
            column = end.min(span.end);
        }
        parts
    }

    /// The cell margins of a row: the table's, with the row's exceptions over them.
    fn row_margins(&self, row: usize) -> crate::table::Margins {
        let mut margins = self.props.margins;
        if let Some(row) = self.table.rows.get(row) {
            margins.apply(&row.exceptions.margins);
        }
        margins
    }

    /// The borders of the table for a row: the table's, with the row's exceptions over them.
    fn row_borders(&self, row: usize) -> TableBorders {
        let mut borders = self.props.borders;
        if let Some(row) = self.table.rows.get(row) {
            borders.apply(&row.exceptions.borders);
        }
        borders
    }

    /// The margins of a cell of a row, cascading table/row `w:tblCellMar`, table-style and
    /// conditional-region `w:tcPr/w:tcMar`, and finally the cell's direct `w:tcPr/w:tcMar`. A top
    /// or bottom side that none of them sets is 0; a left or right side takes the target's
    /// default side margin ([`TableRules::unset_side_margin`]) only when the table has no defined
    /// table style, else 0.
    pub(super) fn own_margins(&self, row: usize, span: Span) -> Sides<Length> {
        let mut margins = self.row_margins(row);
        margins.apply(&self.style_cell_margins(row, span));
        margins.apply(&span.cell.margins);
        let unset_side = (!self.style.resolved)
            .then(|| self.table_rules.unset_side_margin())
            .flatten();
        let length = |m: Option<Length>| m.unwrap_or(Length::ZERO);
        Sides {
            top: length(margins.top),
            left: length(margins.left.or(unset_side)),
            bottom: length(margins.bottom),
            right: length(margins.right.or(unset_side)),
        }
    }

    /// The row's effective top and bottom cell margins beyond its widest own top and bottom
    /// borders. Each cell's own border and own margin sum together, so an unbordered cell's
    /// larger margin overlaps a neighbor cell's thicker border instead of stacking on top of it.
    /// On the bottom side, Word falls back to the table's outer bottom border (`tblBorders.bottom`)
    /// rather than `insideH` on every row.
    fn largest_margins(
        &self,
        row: usize,
        spans: &[Span<'t>],
        own_borders: &[Sides<Option<Border>>],
    ) -> (Length, Length) {
        let spacing = self.spacing().is_some();
        let table_bottom = self.row_borders(row).bottom;
        let border_room = |side: Option<Border>, space: Length| {
            if spacing {
                width(side)
            } else {
                line_room(side).max(space)
            }
        };
        let (mut max_top_b, mut max_bot_b) = (Length::ZERO, Length::ZERO);
        let (mut need_top, mut need_bot) = (Length::ZERO, Length::ZERO);
        for (span, borders) in spans.iter().zip(own_borders) {
            let own = self.own_sides(row, *span);
            let bottom = own
                .bottom
                .filter(|side| *side != Side::None)
                .or(table_bottom)
                .and_then(Side::line)
                .map(|border| self.table_rules.table_border(border));
            let top_b = border_room(borders.top, side_space(own.top));
            let bot_b = border_room(bottom, side_space(own.bottom));
            let m = self.own_margins(row, *span);
            max_top_b = max_top_b.max(top_b);
            max_bot_b = max_bot_b.max(bot_b);
            need_top = need_top.max(top_b + m.top);
            need_bot = need_bot.max(bot_b + m.bottom);
        }
        (
            need_top.saturating_sub(max_top_b),
            need_bot.saturating_sub(max_bot_b),
        )
    }

    /// The margins of a cell: its own left and right margins, and the row's effective top and
    /// bottom margins `largest` ([`TableGrid::largest_margins`]).
    fn margins(&self, row: usize, span: Span, (top, bottom): (Length, Length)) -> Sides<Length> {
        let own = self.own_margins(row, span);
        Sides { top, bottom, ..own }
    }

    /// The borders that a cell sets or takes from the table: the outer borders at the table
    /// edge, at the page's edges `edges` and, as the target's quirk `RowEndBorders` says, on the
    /// outer sides of the row's first and last cell, and the inside borders elsewhere. A cell at
    /// the top of a page below no row of a table whose own outline opens each page's part there
    /// (`page_part_lines`) takes the inside border on top: the table's top line lies above it.
    /// The style regions that format the cell give it their lines first, as the target's quirk
    /// `StyleRegionBorders` says.
    pub(super) fn own_borders(
        &self,
        row: usize,
        span: Span,
        edges: PageEdges,
    ) -> Sides<Option<Border>> {
        let table = &self.row_borders(row);
        let own = self.own_sides(row, span);
        let (first_cell, last_cell) = self.row_end_sides(row, span);
        let last_row = (row + 1 >= self.table.rows.len() && !self.continues_after()) || edges.foot;
        let pick = |own: Option<Side>, outer: bool, edge: Option<Side>, inside: Option<Side>| {
            self.side_or_table(own, if outer { edge } else { inside })
        };
        Sides {
            top: pick(
                own.top,
                (row == 0 && !self.joined_above())
                    || (edges.above == Above::Nothing && self.page_part_lines(row).is_none()),
                table.top,
                table.inside_h,
            ),
            left: pick(own.left, first_cell, table.left, table.inside_v),
            bottom: pick(own.bottom, last_row, table.bottom, table.inside_h),
            right: pick(own.right, last_cell, table.right, table.inside_v),
        }
    }

    /// The top line that the cell of `span` in row `row` takes where the row starts a page: the
    /// top line that the cell sets, else the table's top line.
    fn page_top_line(&self, row: usize, span: Span) -> Option<Border> {
        let edges = PageEdges {
            above: Above::Nothing,
            foot: false,
        };
        self.own_borders(row, span, edges).top
    }

    /// The line of a cell's side whose own side is `own`, else the table's line `table` there.
    /// A side of the empty `none` gives way to the table's line, over the line of a region.
    fn side_or_table(&self, own: Option<Side>, table: Option<Side>) -> Option<Border> {
        own.filter(|side| *side != Side::None)
            .or(table)
            .and_then(Side::line)
            .map(|border| self.table_rules.table_border(border))
    }

    /// The lines of the own box of the cell of `span` in row `row` of a table with cell
    /// spacing, where each side that the cell does not set takes the table's inside line of its
    /// direction, the inside horizontal line on top and at the bottom and the inside vertical
    /// line on the left and right, at the table's edges as well; none where the table has no
    /// such line.
    fn inside_box_sides(&self, row: usize, span: Span) -> Sides<Option<Border>> {
        let table = &self.row_borders(row);
        let own = self.own_sides(row, span);
        Sides {
            top: self.side_or_table(own.top, table.inside_h),
            left: self.side_or_table(own.left, table.inside_v),
            bottom: self.side_or_table(own.bottom, table.inside_h),
            right: self.side_or_table(own.right, table.inside_v),
        }
    }

    /// The sides that the cell of `span` in row `row` sets: those of the style regions that
    /// format it, as the target's quirk `StyleRegionBorders` gives them, with its own over them.
    fn own_sides(&self, row: usize, span: Span) -> TableBorders {
        let mut own = TableBorders::default();
        for region in self.regions(row, span) {
            if let Some(style) = self.style.region(region) {
                let blocks = || self.block_sides(region, &style.borders, row, span);
                match self.table_rules.block_sides(blocks) {
                    Some(sides) => own.apply(&sides),
                    None => own.apply(&style.borders),
                }
            }
        }
        own.apply(&span.cell.borders);
        own
    }

    /// The spaces of the top and the bottom side of the cell of `span` in row `row` that are
    /// `none` and name one ([`Side::Spaced`]).
    fn own_spaces(&self, row: usize, span: Span) -> (Length, Length) {
        let own = self.own_sides(row, span);
        (side_space(own.top), side_space(own.bottom))
    }

    /// The side lines that the style region `region`, whose borders are `lines`, gives the cell
    /// of `span` in row `row` as one block of its cells: on each side, the region's line of
    /// that side where the cell across it is not in the region or there is none, else the
    /// region's line between rows or between columns. A column band and the first and the last
    /// column run on through every row, also where merged cells shift the cells of a row.
    fn block_sides(
        &self,
        region: Region,
        lines: &TableBorders,
        row: usize,
        span: Span,
    ) -> TableBorders {
        let spans = self.spans(row);
        let index = spans.iter().position(|other| other.first == span.first);
        let beside = |step: fn(usize) -> Option<usize>| {
            index
                .and_then(step)
                .and_then(|i| spans.get(i))
                .is_some_and(|other| self.regions(row, *other).contains(&region))
        };
        let down = matches!(
            region,
            Region::Band1Vert | Region::Band2Vert | Region::FirstCol | Region::LastCol
        );
        let across = |other: Option<usize>| {
            other.is_some_and(|other| {
                if down {
                    return other < self.table.rows.len();
                }
                self.span_at(other, span.first)
                    .is_some_and(|cell| self.regions(other, cell).contains(&region))
            })
        };
        let pick = |within: bool, side: Option<Side>, between: Option<Side>| {
            if within { between } else { side }
        };
        TableBorders {
            top: pick(across(row.checked_sub(1)), lines.top, lines.inside_h),
            left: pick(beside(|i| i.checked_sub(1)), lines.left, lines.inside_v),
            bottom: pick(across(Some(row + 1)), lines.bottom, lines.inside_h),
            right: pick(beside(|i| i.checked_add(1)), lines.right, lines.inside_v),
            ..*lines
        }
    }

    /// Whether the cell of `span` in row `row` takes the table's outer left and outer right
    /// border: at the grid's first and last column, and under `RowEndBorders::RowEnds` also as
    /// the row's first and last cell.
    fn row_end_sides(&self, row: usize, span: Span) -> (bool, bool) {
        let (first, last) = (span.first == 0, span.end >= self.columns);
        let ends = || {
            let cells = self.spans(row);
            (
                first || cells.first().is_some_and(|cell| cell.first == span.first),
                last || cells.last().is_some_and(|cell| cell.end == span.end),
            )
        };
        self.table_rules
            .row_end_cells(ends)
            .unwrap_or((first, last))
    }

    /// Whether header rows of the table stand above `row`, and so repeat above it at the top of
    /// a new page. Header rows repeat only above body rows (`row >= self.headers`), never above
    /// another header row when the header block itself splits across a page break.
    pub(super) fn has_headers_above(&self, row: usize) -> bool {
        self.join.has_headers(self.headers, row)
    }

    pub(super) fn joined_above(&self) -> bool {
        self.join.joined_above()
    }

    pub(super) const fn continues_after(&self) -> bool {
        self.join.continues_after
    }

    pub(super) fn spans_of(&self, row: usize) -> &[Span<'t>] {
        self.spans(row)
    }

    pub(super) fn row_shift_of(&self, row: usize) -> Length {
        self.row_shift(row)
    }

    pub(super) fn line_at(&self, index: usize) -> Length {
        self.line(index)
    }

    pub(super) fn is_rtl(&self) -> bool {
        self.right_to_left()
    }

    pub(super) fn own_spaces_of(&self, row: usize, span: Span) -> (Length, Length) {
        self.own_spaces(row, span)
    }

    /// Top border parts of row 0 built from the overlapping bottom cells of a joined table above.
    fn seam_top_parts(&self, span: Span, own: Option<Border>) -> Vec<TopPart> {
        let Some(seam) = self.join.seam.as_ref() else {
            return Vec::new();
        };
        let shift = self.row_shift(0);
        let (raw_left, raw_right) = (self.line(span.first) + shift, self.line(span.end) + shift);
        let (slot_left, slot_right) = (raw_left.min(raw_right), raw_left.max(raw_right));
        let mut overlapping: Vec<&SeamCell> = seam
            .cells
            .iter()
            .filter(|cell| cell.overlaps(slot_left, slot_right))
            .collect();
        if overlapping.is_empty()
            || (overlapping.len() == 1
                && overlapping
                    .first()
                    .is_some_and(|c| c.left <= slot_left && slot_right <= c.right))
        {
            return Vec::new();
        }
        overlapping.sort_by_key(|cell| (cell.left, cell.right));
        let rtl = self.right_to_left();
        let make_part = |left: Length,
                         right: Length,
                         sides: (Option<Border>, Option<Border>),
                         border: Border| {
            let (l, r, sides) = if rtl {
                (right, left, (sides.1, sides.0))
            } else {
                (left, right, sides)
            };
            TopPart {
                left: l,
                right: r,
                sides,
                border,
            }
        };
        let mut parts = Vec::new();
        let mut cursor = slot_left;
        for cell in overlapping {
            let left = cell.left.max(slot_left);
            let right = cell.right.min(slot_right);
            if left > cursor
                && let Some(border) = own
            {
                parts.push(make_part(cursor, left, (None, None), border));
            }
            if right > left
                && let Some(border) = drawn_line(&self.table_rules, own, cell.bottom)
            {
                parts.push(make_part(
                    left,
                    right,
                    (cell.left_border, cell.right_border),
                    border,
                ));
            }
            cursor = cursor.max(right);
        }
        if slot_right > cursor
            && let Some(border) = own
        {
            parts.push(make_part(cursor, slot_right, (None, None), border));
        }
        parts
    }

    /// The table's cell spacing, when it has one.
    pub(super) const fn spacing(&self) -> Option<Length> {
        self.props.cell_spacing
    }

    /// The table's own top and bottom lines with which each page's part of a table with cell
    /// spacing opens and closes at a page break, where the target draws them there
    /// (`TableRules::page_part_lines`), for row `row`. `None` for a table without cell spacing
    /// and where the target draws the table's outline around the whole table only.
    pub(super) fn page_part_lines(&self, row: usize) -> Option<(Option<Border>, Option<Border>)> {
        self.spacing()?;
        let outline = self.outline(row);
        self.table_rules
            .page_part_lines((outline.top, outline.bottom))
    }

    /// The table's own line that a table with cell spacing draws above row `row`, which meets
    /// `above` on its page: the table's top line above its first row, and the line that opens a
    /// part of the table at the top of a page below no row of the table (`page_part_lines`).
    pub(super) fn opening_line(&self, row: usize, above: Above) -> Option<Border> {
        if row == 0 && !self.joined_above() {
            self.outline(row).top
        } else if above == Above::Nothing {
            self.page_part_lines(row).and_then(|(top, _)| top)
        } else {
            None
        }
    }

    /// The width of the table's own line that closes the table below row `row`: that of its
    /// bottom line in the last row, and zero in the other rows or when joined to a table below.
    fn closing_width(&self, row: usize) -> Length {
        if row + 1 == self.table.rows.len() && !self.continues_after() {
            width(self.outline(row).bottom)
        } else {
            Length::ZERO
        }
    }

    /// The lines of the table's own outline in a row, for a table with cell spacing.
    pub(super) fn outline(&self, row: usize) -> Sides<Option<Border>> {
        let borders = self.row_borders(row);
        let line = |side: Option<Side>| {
            side.and_then(Side::line)
                .map(|border| self.table_rules.table_border(border))
        };
        Sides {
            top: line(borders.top),
            left: line(borders.left),
            bottom: line(borders.bottom),
            right: line(borders.right),
        }
    }

    /// The fill color of the table's cell-spacing gutters on `row`, from `w:tblPrEx/w:shd` over
    /// the resolved table `w:tblPr/w:shd` (direct over table style).
    pub(super) fn table_shading(&self, row: usize) -> Option<f_office_paint::Rgb> {
        let row_shading = self
            .table
            .rows
            .get(row)
            .and_then(|row| row.exceptions.shading);
        row_shading.or(self.props.shading)?.color()?.rgb()
    }
}
