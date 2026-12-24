//! Joining adjacent tables that Word for Windows lays out as one table (`AdjacentTables::Joined`).
//!
//! The model and text map keep each `Block::Table` separate so block addresses, cell targets, and
//! hit-testing stay unchanged. Only layout and painting share the anchor, row numbering, repeating
//! header rows, and seam borders between consecutive matching tables.

use std::collections::VecDeque;
use std::rc::Rc;

use f_office_units::Length;

use super::borders::LineAbove;
use super::columns::{CellContent, round_twip, scale_fixed_twips, twips_to_lengths};
use super::line_room;
use super::shape::{PageEdges, Shape, TableGrid};
use crate::body::Block;
use crate::layout::{Column, Layout, RowRests};
use crate::props::Border;
use crate::styles::TableStyle;
use crate::table::{PreferredWidth, Table, TableAlignment, TableLayout, TablePlacement};

/// Left-edge differences up to this many twips snap together in Word's joined-table grid
/// (`t-borders`, `t-cell`); larger differences split a leading phantom column (`t-none`, `t-ind`).
const GRID_SNAP_TWIPS: i64 = 7;
/// Initial width of the leading phantom column before fixed-table scaling.
const PHANTOM_LEFT_TWIPS: i64 = 6;
/// Default left + right cell margin fallback when extending padding beyond `T_0`'s columns.
const DEFAULT_PAIR_PAD_TWIPS: i64 = 216;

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

/// Alignment, indent, border origin, and spacing mode inherited from the first table of a chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TableAnchor {
    pub(super) alignment: Option<TableAlignment>,
    pub(super) indent: Option<Length>,
    pub(super) edge_shift: Option<Length>,
    pub(super) unspaced_chain: bool,
}

/// Precomputed column widths and leading grid offset for one table in a rescaled joined chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::layout) struct TableColumnPlan {
    pub(super) widths: Vec<Length>,
    pub(super) left_extra: Length,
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
    pub(super) column_plan: Option<TableColumnPlan>,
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
            && self.column_plan.is_none()
    }

    pub(super) fn left_extra(&self) -> Length {
        self.column_plan
            .as_ref()
            .map_or(Length::ZERO, |plan| plan.left_extra)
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
    plans: VecDeque<Option<TableColumnPlan>>,
}

/// Collects `table` and consecutive following tables that join with it.
fn collect_chain_tables<'a>(table: &'a Table, chunks: &[&'a [Block]]) -> Vec<&'a Table> {
    let mut tables = vec![table];
    for chunk in chunks {
        let Some(Block::Table(next)) = chunk.first() else {
            break;
        };
        if !tables_join(table, next) {
            break;
        }
        tables.push(next);
    }
    tables
}

/// Raw column widths in whole twips for a fixed-layout probe table.
fn raw_table_twips(table: &Table) -> Vec<i64> {
    if !table.grid.is_empty() {
        return table.grid.iter().map(|&w| round_twip(w)).collect();
    }
    table.rows.first().map_or_else(Vec::new, |row| {
        row.cells
            .iter()
            .map(|cell| {
                cell.width
                    .and_then(PreferredWidth::length)
                    .map_or(0, round_twip)
            })
            .collect()
    })
}

/// Builds Case A plans when tables in a left-aligned chain differ in left border/indent origin.
fn plan_shifted_chain(
    raw_widths: &[Vec<i64>],
    raw_left: &[i64],
    base: &[i64],
    pads: &[i64],
    target_t: i64,
    (min_left, spread): (i64, i64),
) -> VecDeque<Option<TableColumnPlan>> {
    let max_cols = base.len();
    let mut weights = Vec::with_capacity(max_cols + 2);
    weights.push(PHANTOM_LEFT_TWIPS);
    weights.extend_from_slice(base);
    weights.push(spread);
    let mut all_pads = Vec::with_capacity(max_cols + 2);
    all_pads.push(0);
    all_pads.extend_from_slice(pads);
    all_pads.push(0);
    let scaled = scale_fixed_twips(&weights, &all_pads, target_t);
    let phantom_left = scaled.first().copied().unwrap_or(0);
    let right_overhang = scaled.get(max_cols + 1).copied().unwrap_or(0);
    let core = scaled.get(1..=max_cols).unwrap_or(&[]);
    raw_widths
        .iter()
        .zip(raw_left)
        .map(|(raw, &left)| {
            let count = raw.len();
            let diff = left - min_left;
            let mut twips = core.get(..count).unwrap_or(core).to_vec();
            let left_extra = if diff <= GRID_SNAP_TWIPS {
                if let Some(first) = twips.first_mut() {
                    *first += phantom_left;
                }
                Length::ZERO
            } else {
                let extra_right = if diff == spread {
                    right_overhang
                } else {
                    (right_overhang * diff + spread / 2) / spread
                };
                if let Some(last) = twips.last_mut() {
                    *last += extra_right;
                }
                Length::from_twips(phantom_left).unwrap_or(Length::ZERO)
            };
            Some(TableColumnPlan {
                widths: twips_to_lengths(twips),
                left_extra,
            })
        })
        .collect()
}

/// Builds Case B plans when a later table adds columns that overflow `T_0`'s target width.
fn plan_widened_chain(
    raw_widths: &[Vec<i64>],
    base: &[i64],
    pads: &[i64],
    target_t: i64,
    base_sum: i64,
) -> VecDeque<Option<TableColumnPlan>> {
    let scaled = scale_fixed_twips(base, pads, target_t);
    raw_widths
        .iter()
        .map(|raw| {
            let count = raw.len();
            let twips = if base.get(..count) == Some(raw.as_slice()) {
                scaled.get(..count).unwrap_or(&scaled).to_vec()
            } else {
                let sum_k: i64 = raw.iter().sum();
                let target_k = (sum_k * target_t + base_sum / 2) / base_sum;
                let table_pads = pads.get(..count.min(pads.len())).unwrap_or(pads);
                scale_fixed_twips(raw, table_pads, target_k)
            };
            Some(TableColumnPlan {
                widths: twips_to_lengths(twips),
                left_extra: Length::ZERO,
            })
        })
        .collect()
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
        anchor: shape.grid.join.anchor,
        seam: None,
        suppress_own_headers: false,
        joined_headers: None,
        column_plan: shape.grid.join.column_plan.clone(),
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

    /// Computes the [`TableJoin`] and remaining per-table column plans for `table`, given `next`
    /// and trailing chunks, consuming the prior [`JoinedChain`] when compatible or starting a
    /// fresh one when `table` joins `next`.
    pub(in crate::layout) fn begin_joined_table(
        &mut self,
        table: &Table,
        next: Option<&Block>,
        rest: &[&[Block]],
    ) -> (TableJoin, VecDeque<Option<TableColumnPlan>>) {
        if table.props.placement.is_some()
            || !crate::layout::decisions::join_adjacent_tables(&self.context.quirks)
        {
            self.joined_table_chain = None;
            return (TableJoin::default(), VecDeque::new());
        }
        let continues_after = matches!(next, Some(Block::Table(n)) if tables_join(table, n));
        let key = JoinKey::of(table);
        let prior = self.joined_table_chain.take();
        if let Some(mut chain) = prior.filter(|c| c.key == key) {
            let page = (self.output.pages.len(), self.column_index);
            let seam = chain.seam.filter(|s| s.page == page);
            let column_plan = chain.plans.pop_front().flatten();
            let join = TableJoin {
                row_offset: chain.row_offset,
                total_rows: chain.total_rows,
                continues_after,
                anchor: Some(chain.anchor),
                seam,
                suppress_own_headers: true,
                joined_headers: chain.headers,
                column_plan,
            };
            (join, chain.plans)
        } else if continues_after {
            let tables = collect_chain_tables(table, rest);
            let mut plans = self.plan_chain_columns(&tables);
            let column_plan = plans.pop_front().flatten();
            let join = TableJoin {
                row_offset: 0,
                total_rows: chain_total_rows(table, rest),
                continues_after: true,
                anchor: None,
                seam: None,
                suppress_own_headers: false,
                joined_headers: None,
                column_plan,
            };
            (join, plans)
        } else {
            (TableJoin::default(), VecDeque::new())
        }
    }

    /// Probes every table in a fixed-layout chain for its raw column widths and left origin.
    fn probe_chain_tables(
        &self,
        tables: &[&Table],
        context: &super::shape::Context,
        rules: crate::mode::ModeRules,
    ) -> Option<(Vec<Vec<i64>>, Vec<i64>)> {
        let mut raw_widths = Vec::with_capacity(tables.len());
        let mut raw_left = Vec::with_capacity(tables.len());
        for &tbl in tables {
            let widths = raw_table_twips(tbl);
            if widths.is_empty() || widths.iter().any(|&w| w <= 0) {
                return None;
            }
            let style = self.styles.table(tbl.props.style.as_deref());
            let grid = TableGrid::new_with_join(
                tbl,
                style,
                &self.column,
                *context,
                &[],
                TableJoin::default(),
            );
            let mut indent = grid.props.indent.unwrap_or(Length::ZERO);
            if self.column.cell.is_some() {
                indent = indent.max(Length::ZERO);
            }
            let left = (indent + grid.edge_shift(rules)).units() / Length::UNITS_PER_TWIP;
            raw_widths.push(widths);
            raw_left.push(left);
        }
        Some((raw_widths, raw_left))
    }

    /// Computes shared fixed-layout column plans across a joining chain when tables differ in
    /// left origin (`t-ind`, `t-none`, `t-thickbelow`, `t-dbl`, `t-three`) or overflow `T_0`'s
    /// target width via extra columns (`t-cols3first`).
    fn plan_chain_columns(&self, tables: &[&Table]) -> VecDeque<Option<TableColumnPlan>> {
        let none = || VecDeque::from(vec![None; tables.len()]);
        let Some(&first) = tables.first() else {
            return none();
        };
        let style0 = self.styles.table(first.props.style.as_deref());
        let mut props0 = style0.table.clone();
        props0.apply(&first.props);
        let is_fixed = props0.layout == Some(TableLayout::Fixed)
            || (props0.layout.is_none() && self.column.in_fixed_table);
        if !is_fixed
            || props0.cell_spacing.is_some()
            || props0.right_to_left.unwrap_or(false)
            || !matches!(props0.alignment, None | Some(TableAlignment::Start))
        {
            return none();
        }
        let context = self.shape_context();
        let rules = self
            .settings
            .mode_rules
            .for_table(self.column.cell.is_some());
        let grid0 = TableGrid::new_with_join(
            first,
            style0,
            &self.column,
            context,
            &[],
            TableJoin::default(),
        );
        let Some(target) = grid0.preferred_table_width(self.column.width, rules) else {
            return none();
        };
        let target_t = round_twip(target);
        if target_t <= 0 {
            return none();
        }
        let pads0 = grid0.fixed_column_pads();
        let Some((raw_widths, raw_left)) = self.probe_chain_tables(tables, &context, rules) else {
            return none();
        };
        let max_cols = raw_widths.iter().map(Vec::len).max().unwrap_or(0);
        let mut base = vec![0i64; max_cols];
        for widths in &raw_widths {
            for (slot, &w) in base.iter_mut().zip(widths) {
                if *slot == 0 {
                    *slot = w;
                }
            }
        }
        let pad_fallback = pads0.last().copied().unwrap_or(DEFAULT_PAIR_PAD_TWIPS);
        let pads: Vec<i64> = (0..max_cols)
            .map(|idx| pads0.get(idx).copied().unwrap_or(pad_fallback))
            .collect();
        let min_left = raw_left.iter().copied().min().unwrap_or(0);
        let max_left = raw_left.iter().copied().max().unwrap_or(0);
        let spread = max_left - min_left;
        if spread > GRID_SNAP_TWIPS {
            return plan_shifted_chain(
                &raw_widths,
                &raw_left,
                &base,
                &pads,
                target_t,
                (min_left, spread),
            );
        }
        let base_sum: i64 = base.iter().sum();
        if base_sum > target_t {
            return plan_widened_chain(&raw_widths, &base, &pads, target_t, base_sum);
        }
        none()
    }

    /// Stores the [`JoinedChain`] state left by `table`'s last row for the following joined table.
    pub(super) fn finish_joined_table(
        &mut self,
        table: &Table,
        style: &TableStyle,
        column: &Column,
        least: &[Vec<CellContent>],
        shape: &Shape<'_>,
        (seam, plans): (Option<JoinSeam>, VecDeque<Option<TableColumnPlan>>),
    ) {
        if !shape.grid.join.continues_after {
            self.joined_table_chain = None;
            return;
        }
        let rules = self.settings.mode_rules.for_table(column.cell.is_some());
        let anchor = shape.grid.join.anchor.unwrap_or_else(|| TableAnchor {
            alignment: shape.grid.props.alignment,
            indent: shape.grid.props.indent,
            edge_shift: (!shape.grid.right_to_left()
                && matches!(
                    shape.grid.props.alignment,
                    None | Some(TableAlignment::Start)
                ))
            .then(|| shape.grid.edge_shift(rules)),
            unspaced_chain: shape.grid.spacing().is_none(),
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
            plans,
        });
    }

    /// Clears any pending adjacent-table chain when a non-table block or incompatible break occurs.
    pub(in crate::layout) fn clear_joined_table_chain(&mut self) {
        self.joined_table_chain = None;
    }
}
