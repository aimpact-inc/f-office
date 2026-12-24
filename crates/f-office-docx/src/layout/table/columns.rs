//! Unified table column-width solver (`solve_columns`) for both fixed-layout (`w:tblLayout="fixed"`)
//! and autofit (`w:tblLayout` absent or `"autofit"`) tables.
//!
//! Autofit column widths are solved from cell content bounds (`min`, `max`), explicit cell widths
//! (`dxa` and `pct`), multi-column spans (`gridSpan`, `gridBefore`, `gridAfter`), and table width
//! constraints (`w:tblW` and room) rather than relying on cached `w:tblGrid` widths, so Word-saved
//! and generator-authored tables follow the same rules.

use std::num::NonZeroUsize;

use f_office_units::{Length, div_round, div_round_i128};

use super::shape::{Context, PageEdges, TableGrid, row_spans};
use super::{Slot, Span, width};
use crate::layout::Column;
use crate::layout::decisions::TableRules;
use crate::mode::ModeRules;
use crate::params::{
    FIXED_TABLE_GRID_TOLERANCE, MAX_TABLE_UNBROKEN_CONTENT, MIN_TABLE_CELL_CONTENT,
};
use crate::styles::TableStyle;
use crate::table::{PreferredWidth, Table, TableAlignment, TableLayout};

/// 100% in OOXML fiftieths of a percent (`5,000`).
const FULL_PERCENT: i64 =
    f_office_units::scale::FIFTIETHS_PER_PERCENT * f_office_units::scale::PERCENT;

/// Measured content widths of one table cell (without its own margins or borders).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct CellContent {
    /// Minimum unbreakable width (widest word with margin-clamped indents), or `None` if empty.
    pub(super) min: Option<Length>,
    /// Unwrapped content width (widest unbroken line with indents).
    pub(super) max: Length,
}

/// How a grid column's preferred width was specified or deduced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AskedWidth {
    /// No explicit width (`w:tcW` absent or `auto`).
    #[default]
    Auto,
    /// Explicit width in twips (`w:tcW w:type="dxa"`) or deduced from a multi-column span.
    Fixed { width: Length, from_span: bool },
    /// Percentage width (`w:tcW w:type="pct"`), resolved to twips against the target width.
    Percent { fiftieths: i64, width: Length },
}

impl AskedWidth {
    const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    const fn is_pct(self) -> bool {
        matches!(self, Self::Percent { .. })
    }

    const fn is_span_deduced(self) -> bool {
        matches!(
            self,
            Self::Fixed {
                from_span: true,
                ..
            }
        )
    }

    const fn explicit(self) -> Option<Length> {
        match self {
            Self::Auto => None,
            Self::Fixed { width, .. } | Self::Percent { width, .. } => Some(width),
        }
    }

    fn add_explicit(&mut self, delta: Length) {
        if let Self::Fixed { width, .. } | Self::Percent { width, .. } = self {
            *width += delta;
        }
    }

    const fn percent_fiftieths(self) -> Option<i64> {
        match self {
            Self::Percent { fiftieths, .. } => Some(fiftieths),
            _ => None,
        }
    }
}

/// Per-column bounds and preferred width collected for an autofit table.
#[derive(Clone, Copy, Debug, Default)]
struct ColumnSpec {
    /// Minimum unbreakable column width (including margins, borders, and cell spacing).
    min: Length,
    /// Widest unwrapped content width across all cells in this column (including margins/spacing).
    max: Length,
    /// Widest unwrapped content width contributed specifically by `tcW="auto"` cells.
    auto_max: Length,
    /// Maximum cell padding (margins, borders, and spacing) for overflow `min` scaling.
    pad: Length,
    /// Resolved preferred width (`Auto`, `Fixed`, or `Percent`).
    asked: AskedWidth,
    /// Explicit `tcW dxa` width locked as a floor by `w:noWrap`.
    nowrap_floor: Option<Length>,
    /// The part of the widths that cell spacing takes, which stays when the column widens.
    gap: Length,
}

impl ColumnSpec {
    /// Column's requested width during final fitting: explicit `pct` ignores `auto_max`, explicit
    /// `dxa` yields to wider `auto` cells in the same column, and `Auto` uses `max`. Always at
    /// least `min`.
    fn effective_asked(&self) -> Length {
        match self.asked {
            AskedWidth::Auto => self.max.max(self.min),
            AskedWidth::Fixed { width, .. } => width.max(self.auto_max).max(self.min),
            AskedWidth::Percent { width, .. } => width.max(self.min),
        }
    }

    /// Column's requested width during multi-column span constraint propagation.
    fn span_asked(&self) -> Length {
        self.asked.explicit().unwrap_or(self.max).max(self.min)
    }
}

/// A multi-column cell or phantom (`gridBefore` / `gridAfter`) constraint over `first..end`.
#[derive(Clone, Copy, Debug)]
struct SpanConstraint {
    first: usize,
    end: usize,
    dxa: Option<Length>,
    pct: Option<i64>,
    min: Length,
    max: Length,
}

impl SpanConstraint {
    /// Resolved span target width in twips, including `w:tblCellSpacing` if set.
    fn resolved_width(
        &self,
        ncols: usize,
        spacing: Option<Length>,
        preferred: Option<Length>,
    ) -> Option<Length> {
        let mut span_w = self.dxa.or_else(|| {
            let target = preferred?;
            PreferredWidth::Percent(self.pct?).of(target)
        })?;
        if let Some(s) = spacing {
            let edges = i64::from(self.first == 0) + i64::from(self.end == ncols);
            span_w += s * (2 + edges);
        }
        Some(span_w)
    }
}

/// Raw single-column observations and multi-column span constraints scanned from table rows.
struct ScannedTable {
    specs: Vec<ColumnSpec>,
    raw_dxa: Vec<Option<Length>>,
    phantom_dxa: Vec<Option<Length>>,
    raw_pct: Vec<Option<i64>>,
    multi_spans: Vec<SpanConstraint>,
    spacing: Option<Length>,
}

/// Rounds a non-negative length up to whole twips (`ceil`).
pub(super) fn ceil_twip(len: Length) -> Length {
    let units = len.units();
    if units <= 0 {
        return Length::ZERO;
    }
    let twips = (units + Length::UNITS_PER_TWIP - 1) / Length::UNITS_PER_TWIP;
    Length::from_twips(twips).unwrap_or(len)
}

/// Rounds a length to the nearest whole twip.
pub(super) fn round_twip(len: Length) -> i64 {
    div_round(len.units(), Length::UNITS_PER_TWIP)
}

/// Converts whole-twip counts to `Length`s, falling back to `Length::ZERO` on overflow.
pub(super) fn twips_to_lengths(twips: Vec<i64>) -> Vec<Length> {
    twips
        .into_iter()
        .map(|t| Length::from_twips(t).unwrap_or(Length::ZERO))
        .collect()
}

/// Updates an optional maximum value in place.
fn update_max<T: Ord + Copy>(slot: &mut Option<T>, value: T) {
    *slot = Some(slot.map_or(value, |cur| cur.max(value)));
}

/// The share `part / whole` of `length`, to the nearest unit of the display list. `None` when
/// `whole` is not above zero or the share does not fit.
fn share(length: Length, part: Length, whole: Length) -> Option<Length> {
    if whole <= Length::ZERO {
        return None;
    }
    let units = div_round_i128(
        i128::from(length.units()) * i128::from(part.units()),
        i128::from(whole.units()),
    );
    i64::try_from(units).ok().map(Length::from_units)
}

/// Distributes `total_twips` across `weights` in whole twips using largest-remainder (Hamilton)
/// rounding so the sum equals `total_twips` exactly.
fn distribute_twips(total_twips: i64, weights: &[i64]) -> Vec<i64> {
    distribute_twips_with(total_twips, weights, false)
}

/// Distributes `total_twips` across `weights` in whole twips using floor division plus `+1`
/// right-to-left for any remainder, matching Word's all-percent widening when `sum(pct) < 5000`.
fn distribute_twips_rl(total_twips: i64, weights: &[i64]) -> Vec<i64> {
    distribute_twips_with(total_twips, weights, true)
}

/// Equal distribution of `total_twips` across `n` buckets, adding `+1` left-to-right for remainder.
fn distribute_equal(total_twips: i64, n: usize) -> Vec<i64> {
    let count = i64::try_from(n).unwrap_or(1);
    let base = total_twips / count;
    let rem = total_twips - base * count;
    (0..n)
        .map(|i| base + i64::from(i64::try_from(i).unwrap_or(0) < rem))
        .collect()
}

/// Shared whole-twip proportional distribution with either Hamilton (`right_to_left = false`) or
/// right-to-left (`right_to_left = true`) remainder allocation.
fn distribute_twips_with(total_twips: i64, weights: &[i64], right_to_left: bool) -> Vec<i64> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    let sum: i128 = weights.iter().map(|&w| i128::from(w.max(0))).sum();
    if sum <= 0 {
        return distribute_equal(total_twips, n);
    }
    let mut out = Vec::with_capacity(n);
    let mut rems = Vec::with_capacity(n);
    let mut assigned = 0_i64;
    for (i, &w) in weights.iter().enumerate() {
        let num = i128::from(total_twips) * i128::from(w.max(0));
        let q = i64::try_from(num / sum).unwrap_or(0);
        out.push(q);
        rems.push((num % sum, i));
        assigned += q;
    }
    let extra = (total_twips - assigned).max(0);
    allocate_remainder(&mut out, weights, &mut rems, extra, right_to_left);
    out
}

fn allocate_remainder(
    out: &mut [i64],
    weights: &[i64],
    rems: &mut [(i128, usize)],
    mut extra: i64,
    right_to_left: bool,
) {
    if right_to_left {
        for (v, &w) in out.iter_mut().zip(weights).rev() {
            if extra <= 0 {
                break;
            }
            if w > 0 {
                *v += 1;
                extra -= 1;
            }
        }
        return;
    }
    rems.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, idx) in rems.iter().take(usize::try_from(extra).unwrap_or(0)) {
        if let Some(slot) = out.get_mut(idx) {
            *slot += 1;
        }
    }
}

/// Distributes `total_twips` across `caps` (`0 <= take_i <= cap_i`) using half-up rounding per
/// column followed by left-to-right `+/- 1` adjustment so the sum equals `total_twips` exactly.
fn distribute_capped_round_lr(total_twips: i64, caps: &[i64]) -> Vec<i64> {
    let total_cap: i64 = caps.iter().copied().sum();
    if total_cap <= 0 {
        return vec![0_i64; caps.len()];
    }
    let den = i128::from(total_cap);
    let mut takes: Vec<i64> = caps
        .iter()
        .map(|&cap| {
            let num = i128::from(total_twips) * i128::from(cap);
            i64::try_from((num + den / 2) / den).unwrap_or(0).min(cap)
        })
        .collect();
    let rem = total_twips - takes.iter().copied().sum::<i64>();
    adjust_capped_remainder(&mut takes, caps, rem);
    takes
}

fn adjust_capped_remainder(takes: &mut [i64], caps: &[i64], rem: i64) {
    if rem > 0 {
        add_capped_remainder(takes, caps, rem);
    } else if rem < 0 {
        sub_capped_remainder(takes, -rem);
    }
}

fn add_capped_remainder(takes: &mut [i64], caps: &[i64], mut rem: i64) {
    for (take, &cap) in takes.iter_mut().zip(caps) {
        if rem == 0 {
            break;
        }
        if *take < cap {
            *take += 1;
            rem -= 1;
        }
    }
}

fn sub_capped_remainder(takes: &mut [i64], mut rem: i64) {
    for take in takes {
        if rem == 0 {
            break;
        }
        if *take > 0 {
            *take -= 1;
            rem -= 1;
        }
    }
}

/// Extra width that `w:tblCellSpacing` adds to column `col` of `ncols`.
fn spacing_for_column(col: usize, ncols: usize, spacing: Option<Length>) -> Length {
    let Some(s) = spacing else {
        return Length::ZERO;
    };
    let edges = i64::from(col == 0) + i64::from(col + 1 == ncols);
    s * (2 + edges)
}

/// The widths of `widths` cut down to one level, from the widest, so that they add up to
/// `total`: the widths below the level stay.
fn cut_widest(widths: &[Length], total: Length) -> Vec<Length> {
    let mut sorted: Vec<Length> = widths.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut above = 0_i64;
    let mut kept: Length = sorted.iter().copied().sum();
    let mut level = Length::ZERO;
    for (index, &w) in sorted.iter().enumerate() {
        kept -= w;
        above += 1;
        let next = sorted.get(index + 1).copied().unwrap_or(Length::ZERO);
        let room = total - kept;
        if room.units() >= next.units().saturating_mul(above) {
            level = Length::from_units(room.units().div_euclid(above.max(1)));
            break;
        }
    }
    let mut extra = total.units() - kept.units() - level.units().saturating_mul(above);
    widths
        .iter()
        .map(|&w| {
            if w > level {
                let one = i64::from(extra > 0);
                extra -= one;
                level + Length::from_units(one)
            } else {
                w
            }
        })
        .collect()
}

/// Fits `(min_w, asked)` to `target` in whole twips:
/// - widens proportionally when `target >= sum(asked)`,
/// - shrinks `asked - min_w` proportionally when `sum(min_w) < target < sum(asked)`,
/// - keeps `min_w` (when `allow_exceed_for_min`) or cuts widest columns when `target <= sum(min_w)`.
fn fit_columns_to_target(
    min_w: &[Length],
    asked: &[Length],
    target: Length,
    allow_exceed_for_min: bool,
) -> Vec<Length> {
    if asked.is_empty() {
        return Vec::new();
    }
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let asked_t: Vec<i64> = asked
        .iter()
        .zip(&min_t)
        .map(|(&a, &m)| round_twip(a).max(m))
        .collect();
    let asked_total: i64 = asked_t.iter().copied().sum();
    if target_t >= asked_total {
        return twips_to_lengths(distribute_twips(target_t, &asked_t));
    }
    let min_total: i64 = min_t.iter().copied().sum();
    if target_t <= min_total {
        return if allow_exceed_for_min {
            twips_to_lengths(min_t)
        } else {
            let min_lens = twips_to_lengths(min_t);
            let target_len = Length::from_twips(target_t).unwrap_or(target);
            cut_widest(&min_lens, target_len)
        };
    }
    let slacks: Vec<i64> = asked_t
        .iter()
        .zip(&min_t)
        .map(|(&a, &m)| (a - m).max(0))
        .collect();
    if slacks.iter().copied().sum::<i64>() <= 0 {
        return twips_to_lengths(asked_t);
    }
    let takes = distribute_capped_round_lr(asked_total - target_t, &slacks);
    twips_to_lengths(asked_t.into_iter().zip(takes).map(|(a, t)| a - t).collect())
}

/// Scales `min_w` down to `target` when `sum(min_w) > target`.
/// Word scales the content part `min_w - pad_w` proportionally while preserving per-column `pad_w`.
fn scale_overflow_min(min_w: &[Length], pad_w: &[Length], target: Length) -> Vec<Length> {
    if min_w.is_empty() {
        return Vec::new();
    }
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let pad_t: Vec<i64> = pad_w
        .iter()
        .zip(&min_t)
        .map(|(&p, &m)| round_twip(p).clamp(0, m))
        .collect();
    let pad_sum: i64 = pad_t.iter().copied().sum();
    let out_t = if pad_sum < target_t {
        let content: Vec<i64> = min_t.iter().zip(&pad_t).map(|(&m, &p)| m - p).collect();
        let scaled = distribute_twips(target_t - pad_sum, &content);
        pad_t.into_iter().zip(scaled).map(|(p, c)| p + c).collect()
    } else {
        distribute_twips(target_t, &min_t)
    };
    twips_to_lengths(out_t)
}

/// When percentage columns under an explicit `tblW` overflow `min_w > pct_w` (while
/// `sum(min_w) <= target`), subtracts the overflow equally from sibling columns that still have
/// slack (`w > min_w`), clamping each at `min_w`.
fn fit_pct_overflow(min_w: &[Length], pct_w: &[Length], target: Length) -> Vec<Length> {
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let mut out_t: Vec<i64> = pct_w
        .iter()
        .zip(&min_t)
        .map(|(&p, &m)| round_twip(p).max(m))
        .collect();
    let mut excess: i64 = out_t.iter().copied().sum::<i64>() - target_t;
    while excess > 0 {
        let reduced = subtract_pct_overflow_round(&mut out_t, &min_t, excess);
        if reduced == 0 {
            break;
        }
        excess -= reduced;
    }
    twips_to_lengths(out_t)
}

fn subtract_pct_overflow_round(out_t: &mut [i64], min_t: &[i64], excess: i64) -> i64 {
    let active_count = out_t.iter().zip(min_t).filter(|&(&w, &m)| w > m).count();
    if active_count == 0 {
        return 0;
    }
    let count = i64::try_from(active_count).unwrap_or(1).max(1);
    let base = excess / count;
    let rem = excess - base * count;
    let mut pos = 0_i64;
    let mut reduced = 0_i64;
    for (w, &m) in out_t.iter_mut().zip(min_t) {
        if *w <= m {
            continue;
        }
        let want = base + i64::from(pos < rem);
        pos += 1;
        let take = want.min(*w - m);
        *w -= take;
        reduced += take;
    }
    reduced
}

/// The outer left and right room adjustments of a table's first and last cells for `rules`:
/// from mode 15 on, minus half the outer borders (rounded up to whole twips) so borders sit
/// inside the text column; before mode 15, plus the outer cell margins (or half outer borders)
/// and cell-spacing gaps so the cells' text reaches the text column's edges.
fn outer_room_edges(first: &Slot, last: &Slot, rules: ModeRules) -> (Length, Length) {
    if rules.aligns_table_edge() {
        (
            -ceil_twip(width(first.borders.left).div_toward_zero(2)),
            -ceil_twip(width(last.borders.right).div_toward_zero(2)),
        )
    } else {
        let half_left = ceil_twip(width(first.borders.left).div_toward_zero(2));
        let half_right = ceil_twip(width(last.borders.right).div_toward_zero(2));
        let gap_left = first.gaps.map_or(Length::ZERO, |g| g.left);
        let gap_right = last.gaps.map_or(Length::ZERO, |g| g.right);
        (
            first.margins.left.max(half_left) + gap_left,
            last.margins.right.max(half_right) + gap_right,
        )
    }
}

/// Intrinsic `(min, max)` outer width of a nested table, used to contribute to its enclosing cell.
pub(super) fn intrinsic_table_bounds(
    table: &Table,
    style: &TableStyle,
    context: &Context,
    cells: &[Vec<CellContent>],
) -> CellContent {
    let mut props = style.table.clone();
    props.apply(&table.props);
    let ncols = table.column_count();
    if ncols == 0 {
        return CellContent::default();
    }
    let grid = TableGrid {
        table,
        props,
        style: style.clone(),
        lines: Vec::new(),
        columns: ncols,
        headers: 0,
        rounding: None,
        twip_rest: Length::ZERO,
        halves_away_from: None,
        text_start: super::shape::TextStart::default(),
        outer_place: None,
        table_rules: context.table_rules,
        device: context.device,
        align_rows: false,
        spans: table.rows.iter().map(row_spans).collect(),
        join: super::join::TableJoin::default(),
    };
    let rules = context.rules.for_table(true);
    let outer_extra = nested_outer_extra(&grid, rules);
    if grid.props.layout == Some(TableLayout::Fixed) {
        let total = grid
            .props
            .width
            .and_then(PreferredWidth::length)
            .filter(|w| *w > Length::ZERO)
            .unwrap_or_else(|| table.grid.iter().copied().sum());
        return CellContent {
            min: Some(total + outer_extra),
            max: total + outer_extra,
        };
    }
    let specs = grid.collect_autofit_columns(ncols, None, Length::ZERO, cells);
    let min_sum: Length = specs.iter().map(|c| c.min).sum();
    let asked_sum: Length = specs
        .iter()
        .map(|c| {
            c.asked
                .explicit()
                .map_or(c.max, |e| e.max(c.auto_max))
                .max(c.min)
        })
        .sum();
    let explicit_tblw = grid
        .props
        .width
        .and_then(PreferredWidth::length)
        .filter(|w| *w > Length::ZERO);
    let min_total = explicit_tblw.map_or(min_sum, |w| w.max(min_sum));
    let max_total = explicit_tblw.unwrap_or(asked_sum).max(min_total);
    CellContent {
        min: Some(min_total + outer_extra),
        max: max_total + outer_extra,
    }
}

fn nested_outer_extra(grid: &TableGrid<'_>, rules: ModeRules) -> Length {
    let slots = grid.build_slots(0, PageEdges::default());
    let outer_borders = match (slots.first(), slots.last()) {
        (Some(first), Some(last)) if rules.aligns_table_edge() => {
            ceil_twip(width(first.borders.left).div_toward_zero(2))
                + ceil_twip(width(last.borders.right).div_toward_zero(2))
        }
        _ => Length::ZERO,
    };
    let indent = match grid.props.alignment {
        Some(TableAlignment::End) => Length::ZERO,
        _ => grid.props.indent.unwrap_or(Length::ZERO).max(Length::ZERO),
    };
    outer_borders + indent
}

/// Pass 1: scans every row's `gridBefore`, cells, and `gridAfter` to collect single-column bounds
/// (`min`, `max`, `auto_max`, `pad`, `raw_dxa`, `raw_pct`, `nowrap_floor`) and multi-column
/// `SpanConstraint`s.
fn scan_rows(grid: &TableGrid<'_>, ncols: usize, cells: &[Vec<CellContent>]) -> ScannedTable {
    let spacing = grid.table_rules.cell_width_spacing(grid.spacing());
    let mut scanned = ScannedTable {
        specs: vec![ColumnSpec::default(); ncols],
        raw_dxa: vec![None; ncols],
        phantom_dxa: vec![None; ncols],
        raw_pct: vec![None; ncols],
        multi_spans: Vec::new(),
        spacing,
    };

    for (row_idx, (row, spans)) in grid.table.rows.iter().zip(&grid.spans).enumerate() {
        let mut row_rem_pct = FULL_PERCENT;
        if row.grid_before > 0
            && let Some(pw) = row.width_before
        {
            record_phantom_span(
                &mut scanned,
                0,
                row.grid_before.min(ncols),
                pw,
                &mut row_rem_pct,
                true,
            );
        }
        let mut row_end = row.grid_before;
        for (cell_idx, span) in spans.iter().enumerate() {
            let end = span.end.min(ncols);
            row_end = end;
            if span.first >= ncols || end <= span.first {
                continue;
            }
            let cell_c = cells
                .get(row_idx)
                .and_then(|r| r.get(cell_idx))
                .copied()
                .unwrap_or_default();
            record_cell(
                grid,
                &mut scanned,
                row_idx,
                *span,
                end,
                cell_c,
                &mut row_rem_pct,
            );
        }
        if row.grid_after > 0
            && row_end < ncols
            && let Some(pw) = row.width_after
        {
            record_phantom_span(
                &mut scanned,
                row_end,
                (row_end + row.grid_after).min(ncols),
                pw,
                &mut row_rem_pct,
                false,
            );
        }
    }

    scanned
        .multi_spans
        .sort_by_key(|s| (s.first, s.end - s.first));
    scanned
}

fn record_phantom_span(
    scanned: &mut ScannedTable,
    first: usize,
    end: usize,
    pw: PreferredWidth,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) {
    if end <= first {
        return;
    }
    if end - first == 1 {
        record_single_phantom(scanned, first, pw, row_rem_pct, consume_pct);
        return;
    }
    let (dxa, pct) = split_span_preferred(Some(pw), row_rem_pct, consume_pct);
    if dxa.is_some() || pct.is_some() {
        scanned.multi_spans.push(SpanConstraint {
            first,
            end,
            dxa,
            pct,
            min: Length::ZERO,
            max: Length::ZERO,
        });
    }
}

fn record_single_phantom(
    scanned: &mut ScannedTable,
    col: usize,
    pw: PreferredWidth,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) {
    let ncols = scanned.specs.len();
    match pw {
        PreferredWidth::Length(w) if w > Length::ZERO => {
            let w = w + spacing_for_column(col, ncols, scanned.spacing);
            if let Some(slot) = scanned.phantom_dxa.get_mut(col) {
                update_max(slot, w);
            }
        }
        PreferredWidth::Percent(p) if p > 0 => {
            if consume_pct {
                *row_rem_pct -= p.min(*row_rem_pct);
            }
            if let Some(slot) = scanned.raw_pct.get_mut(col) {
                update_max(slot, p);
            }
        }
        _ => {}
    }
}

fn split_span_preferred(
    pw: Option<PreferredWidth>,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) -> (Option<Length>, Option<i64>) {
    match pw {
        Some(PreferredWidth::Length(w)) if w > Length::ZERO => (Some(w), None),
        Some(PreferredWidth::Percent(p)) if p > 0 => {
            let take = p.min(*row_rem_pct);
            if consume_pct {
                *row_rem_pct -= take;
            }
            (None, (take > 0).then_some(take))
        }
        _ => (None, None),
    }
}

fn record_cell(
    grid: &TableGrid<'_>,
    scanned: &mut ScannedTable,
    row_idx: usize,
    span: Span<'_>,
    end: usize,
    cell_c: CellContent,
    row_rem_pct: &mut i64,
) {
    let pad = cell_padding(grid, row_idx, span);
    let c_min = match cell_c.min {
        Some(w) => ceil_twip((w + pad).max(MIN_TABLE_CELL_CONTENT)),
        None => ceil_twip(MIN_TABLE_CELL_CONTENT + pad),
    };
    let c_max = ceil_twip(
        (cell_c
            .max
            .min(MAX_TABLE_UNBROKEN_CONTENT)
            .max(MIN_TABLE_CELL_CONTENT)
            + pad)
            .max(c_min),
    );
    if end - span.first == 1 {
        record_single_column_cell(grid, scanned, span, c_min, c_max, pad, row_rem_pct);
        return;
    }
    let (dxa, pct) = split_span_preferred(span.cell.width, row_rem_pct, true);
    let min = if span.cell.no_wrap && dxa.is_none() {
        c_max
    } else {
        c_min
    };
    scanned.multi_spans.push(SpanConstraint {
        first: span.first,
        end,
        dxa,
        pct,
        min,
        max: c_max,
    });
}

fn cell_padding(grid: &TableGrid<'_>, row_idx: usize, span: Span<'_>) -> Length {
    let margins = grid.own_margins(row_idx, span);
    let borders = grid.own_borders(row_idx, span, PageEdges::default());
    let border_pad = Length::from_units(i64::midpoint(
        width(borders.left).units(),
        width(borders.right).units(),
    ));
    if grid.spacing().is_some() {
        margins.left + margins.right + width(borders.left) + width(borders.right)
    } else {
        (margins.left + margins.right).max(border_pad)
    }
}

fn record_single_column_cell(
    grid: &TableGrid<'_>,
    scanned: &mut ScannedTable,
    span: Span<'_>,
    c_min: Length,
    c_max: Length,
    pad: Length,
    row_rem_pct: &mut i64,
) {
    let col = span.first;
    let ncols = scanned.specs.len();
    let sp_col = spacing_for_column(col, ncols, scanned.spacing);
    let is_explicit_dxa = matches!(
        span.cell.width,
        Some(PreferredWidth::Length(w)) if w > Length::ZERO
    );
    let is_auto_width = span.cell.width.is_none();
    let base_min = if span.cell.no_wrap && !is_explicit_dxa {
        c_max
    } else {
        c_min
    };
    let fit_grid = (span.cell.fit_text && is_auto_width)
        .then(|| {
            grid.table
                .grid
                .get(col)
                .copied()
                .filter(|&w| w > Length::ZERO)
        })
        .flatten();
    let cell_min = fit_grid.map_or(base_min, |g| base_min.max(g));
    let cell_max = fit_grid.map_or(c_max, |g| c_max.max(g));

    let Some(spec) = scanned.specs.get_mut(col) else {
        return;
    };
    spec.min = spec.min.max(cell_min + sp_col);
    spec.max = spec.max.max(cell_max + sp_col);
    if is_auto_width {
        spec.auto_max = spec.auto_max.max(cell_max + sp_col);
    }
    spec.pad = spec.pad.max(ceil_twip(pad) + sp_col);
    spec.gap = sp_col;
    record_single_column_preferred(
        spec,
        scanned.raw_dxa.get_mut(col),
        scanned.raw_pct.get_mut(col),
        span.cell,
        sp_col,
        row_rem_pct,
    );
}

fn record_single_column_preferred(
    spec: &mut ColumnSpec,
    raw_dxa: Option<&mut Option<Length>>,
    raw_pct: Option<&mut Option<i64>>,
    cell: &crate::table::Cell,
    sp_col: Length,
    row_rem_pct: &mut i64,
) {
    match cell.width {
        Some(PreferredWidth::Length(w)) if w > Length::ZERO => {
            let w = w + sp_col;
            if let Some(slot) = raw_dxa {
                update_max(slot, w);
            }
            if cell.no_wrap {
                update_max(&mut spec.nowrap_floor, w);
            }
        }
        Some(PreferredWidth::Percent(p)) if p > 0 => {
            let take = p.min(*row_rem_pct);
            *row_rem_pct -= take;
            if take > 0
                && let Some(slot) = raw_pct
            {
                update_max(slot, take);
            }
        }
        _ => {}
    }
}

/// Pass 2: propagates multi-column `pct` constraints in exact fiftieths before clamping at 5000,
/// then resolves `raw_pct` and `raw_dxa` into each column's `AskedWidth`. Returns whether every
/// column resolved to a percentage width.
fn resolve_percent_widths(
    scanned: &mut ScannedTable,
    preferred: Option<Length>,
    room: Length,
    rules: &TableRules,
) -> bool {
    if preferred.is_some() {
        propagate_exact_percent_spans(scanned);
    }
    let all_pct = scanned.raw_pct.iter().all(Option::is_some)
        && scanned.raw_dxa.iter().all(Option::is_none)
        && scanned.phantom_dxa.iter().all(Option::is_none);
    let pct_target = preferred.or_else(|| implied_auto_pct_target(scanned, all_pct, room));
    match pct_target {
        Some(target) => assign_percent_widths(scanned, target, all_pct, rules),
        None => assign_dxa_widths(scanned),
    }
    all_pct
}

fn propagate_exact_percent_spans(scanned: &mut ScannedTable) {
    let ncols = scanned.specs.len();
    for _ in 0..ncols {
        let mut changed = false;
        for sc in &scanned.multi_spans {
            if deduce_single_unknown_pct(
                &mut scanned.specs,
                &scanned.raw_dxa,
                &mut scanned.raw_pct,
                *sc,
            ) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if scanned.raw_pct.iter().all(Option::is_some) && scanned.raw_dxa.iter().all(Option::is_none) {
        for sc in &scanned.multi_spans {
            let Some(sp) = sc.pct else { continue };
            let cur_sum: i64 = scanned
                .raw_pct
                .get(sc.first..sc.end)
                .unwrap_or(&[])
                .iter()
                .flatten()
                .copied()
                .sum();
            if sp > cur_sum
                && let Some(Some(p)) = sc
                    .end
                    .checked_sub(1)
                    .and_then(|i| scanned.raw_pct.get_mut(i))
            {
                *p += sp - cur_sum;
            }
        }
    }
}

fn deduce_single_unknown_pct(
    specs: &mut [ColumnSpec],
    raw_dxa: &[Option<Length>],
    raw_pct: &mut [Option<i64>],
    sc: SpanConstraint,
) -> bool {
    let Some(sp) = sc.pct else {
        return false;
    };
    let mut unknown: Option<usize> = None;
    let mut known_sum = 0_i64;
    for j in sc.first..sc.end {
        if raw_dxa.get(j).copied().flatten().is_some() {
            return false;
        }
        if let Some(p) = raw_pct.get(j).copied().flatten() {
            known_sum += p;
        } else if unknown.is_none() {
            unknown = Some(j);
        } else {
            return false;
        }
    }
    if let Some(u) = unknown
        && sp > known_sum
    {
        if let Some(slot) = raw_pct.get_mut(u) {
            *slot = Some(sp - known_sum);
        }
        if let Some(spec) = specs.get_mut(u) {
            spec.auto_max = Length::ZERO;
        }
        return true;
    }
    false
}

/// Under `tblW = auto` with `tcW pct`, computes the implied table width
/// `max_j(asked_j * denom / pct_j)` capped at `room`.
fn implied_auto_pct_target(scanned: &ScannedTable, all_pct: bool, room: Length) -> Option<Length> {
    if !scanned.raw_pct.iter().any(Option::is_some) || room <= Length::ZERO {
        return None;
    }
    let sum_pct: i64 = scanned.raw_pct.iter().flatten().copied().sum();
    let denom = if all_pct && sum_pct > 0 && sum_pct < FULL_PERCENT {
        sum_pct
    } else {
        FULL_PERCENT
    };
    let mut implied = Length::ZERO;
    for (spec, pct) in scanned.specs.iter().zip(&scanned.raw_pct) {
        if let Some(p) = *pct
            && p > 0
            && let Some(len) = ceil_ratio_twips(spec.max.max(spec.min), denom, p)
        {
            implied = implied.max(len);
        }
    }
    let non_pct_sum: Length = scanned
        .specs
        .iter()
        .zip(&scanned.raw_pct)
        .zip(&scanned.raw_dxa)
        .filter(|&((_, pct), _)| pct.is_none())
        .map(|((spec, _), dxa)| dxa.unwrap_or(spec.max).max(spec.min))
        .sum();
    let rem_pct = (FULL_PERCENT - sum_pct.min(FULL_PERCENT)).max(0);
    if non_pct_sum > Length::ZERO
        && rem_pct > 0
        && let Some(len) = ceil_ratio_twips(non_pct_sum, FULL_PERCENT, rem_pct)
    {
        implied = implied.max(len);
    }
    let clamped = implied.min(room);
    (clamped > Length::ZERO).then_some(clamped)
}

fn ceil_ratio_twips(len: Length, num: i64, den: i64) -> Option<Length> {
    let needed = (i128::from(round_twip(len).max(0)) * i128::from(num) + i128::from(den) - 1)
        / i128::from(den);
    Length::from_twips(i64::try_from(needed).ok()?)
}

/// The fiftieths that each of `percents` takes, in their order: its percent, as much as the
/// percents before it leave of the whole.
fn clamped_percents(percents: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut remaining = FULL_PERCENT;
    percents
        .map(|pct| {
            let take = pct.min(remaining);
            remaining -= take;
            take
        })
        .collect()
}

/// Sets the asked width of the percent column `col` of `ncols`, of `pct` fiftieths, to `twips`
/// and the cell spacing beside it.
fn assign_percent_twips(
    spec: &mut ColumnSpec,
    (col, ncols): (usize, usize),
    spacing: Option<Length>,
    pct: i64,
    twips: i64,
) {
    if let Some(len) = Length::from_twips(twips) {
        spec.asked = AskedWidth::Percent {
            fiftieths: pct,
            width: len + spacing_for_column(col, ncols, spacing),
        };
    }
}

/// Resolves the percent and twip widths of the columns against the table's width `target`. A
/// table whose every column is a percent rounds each share alone, and the fit fills it to its
/// width later; a table with other columns rounds its percent shares by the target's rules.
fn assign_percent_widths(
    scanned: &mut ScannedTable,
    target: Length,
    all_pct: bool,
    rules: &TableRules,
) {
    let ncols = scanned.specs.len();
    let total_spacing: Length = (0..ncols)
        .map(|j| spacing_for_column(j, ncols, scanned.spacing))
        .sum();
    let table_twips = round_twip((target - total_spacing).max(Length::ZERO));
    if all_pct {
        assign_all_percent_widths(scanned, table_twips);
        return;
    }
    let takes = clamped_percents(scanned.raw_pct.iter().flatten().copied());
    let mut widths = rules
        .percent_twips(table_twips, &takes, FULL_PERCENT)
        .into_iter();
    for (j, ((spec, pct), dxa)) in scanned
        .specs
        .iter_mut()
        .zip(&scanned.raw_pct)
        .zip(&scanned.raw_dxa)
        .enumerate()
    {
        if let Some(pct) = *pct {
            if let Some(twips) = widths.next() {
                assign_percent_twips(spec, (j, ncols), scanned.spacing, pct, twips);
            }
        } else if let Some(dxa) = *dxa {
            spec.asked = AskedWidth::Fixed {
                width: dxa,
                from_span: false,
            };
        }
    }
}

fn assign_all_percent_widths(scanned: &mut ScannedTable, table_twips: i64) {
    let ncols = scanned.specs.len();
    let pcts: Vec<i64> = scanned.raw_pct.iter().map(|p| p.unwrap_or(0)).collect();
    let sum_pct: i64 = pcts.iter().copied().sum();
    if sum_pct > 0 && sum_pct < FULL_PERCENT {
        let clamped_sum: i64 = pcts
            .iter()
            .map(|&p| div_round(table_twips.saturating_mul(p), FULL_PERCENT))
            .sum();
        if table_twips - clamped_sum > i64::try_from(ncols).unwrap_or(0) {
            let parts = distribute_twips_rl(table_twips, &pcts);
            for (j, ((spec, pct), part)) in
                scanned.specs.iter_mut().zip(pcts).zip(parts).enumerate()
            {
                if let Some(len) = Length::from_twips(part) {
                    spec.asked = AskedWidth::Percent {
                        fiftieths: pct,
                        width: len + spacing_for_column(j, ncols, scanned.spacing),
                    };
                }
            }
            return;
        }
    }
    let takes = clamped_percents(pcts.iter().copied());
    for (j, ((spec, pct), take)) in scanned.specs.iter_mut().zip(pcts).zip(takes).enumerate() {
        let twips = div_round(table_twips.saturating_mul(take), FULL_PERCENT);
        assign_percent_twips(spec, (j, ncols), scanned.spacing, pct, twips);
    }
}

fn assign_dxa_widths(scanned: &mut ScannedTable) {
    for (spec, dxa) in scanned.specs.iter_mut().zip(&scanned.raw_dxa) {
        if let Some(dxa) = *dxa {
            spec.asked = AskedWidth::Fixed {
                width: dxa,
                from_span: false,
            };
        }
    }
}

/// Pass 3: propagates multi-column span `tcW` constraints into `ColumnSpec::asked`:
/// - Pass 3a: iteratively deduces any single unknown column from its known siblings, then merges
///   single-column `gridBefore`/`gridAfter` widths so phantom margins do not shadow real cell spans.
/// - Pass 3b: distributes remaining span `tcW` over multiple unknown columns (widest span first
///   per start column), or widens the last column when all spanned columns are already known.
///   When a `dxa` span crosses a mix of `pct` and non-`pct` columns, scales those columns in their
///   pre-`pct` widths so non-`pct` columns reflect the span before percentage columns lock.
fn propagate_span_widths(
    scanned: &mut ScannedTable,
    preferred: Option<Length>,
    all_pct_resolved: bool,
) -> Option<Vec<Length>> {
    propagate_single_unknown_spans(
        &mut scanned.specs,
        &scanned.multi_spans,
        scanned.spacing,
        preferred,
    );
    merge_phantom_dxa(&mut scanned.specs, &scanned.phantom_dxa);
    propagate_single_unknown_spans(
        &mut scanned.specs,
        &scanned.multi_spans,
        scanned.spacing,
        preferred,
    );
    let mut pre_pct = init_pre_pct_widths(scanned, preferred);
    let mut order: Vec<usize> = (0..scanned.multi_spans.len()).collect();
    order.sort_by_key(|&i| {
        scanned
            .multi_spans
            .get(i)
            .map_or((0, std::cmp::Reverse(0)), |s| {
                (s.first, std::cmp::Reverse(s.end - s.first))
            })
    });
    for idx in order {
        let Some(&sc) = scanned.multi_spans.get(idx) else {
            continue;
        };
        if all_pct_resolved && sc.dxa.is_none() {
            continue;
        }
        let Some(span_w) = sc.resolved_width(scanned.specs.len(), scanned.spacing, preferred)
        else {
            continue;
        };
        if sc.dxa.is_some()
            && let Some(pre) = pre_pct.as_deref_mut()
            && scale_mixed_pct_span(&mut scanned.specs, pre, sc, span_w)
        {
            continue;
        }
        distribute_span_unknowns_only(&mut scanned.specs, sc, span_w);
    }
    widen_known_spans_narrowest_first(scanned, all_pct_resolved, preferred);
    pre_pct
}

fn widen_known_spans_narrowest_first(
    scanned: &mut ScannedTable,
    all_pct_resolved: bool,
    preferred: Option<Length>,
) {
    let mut widen_order: Vec<usize> = (0..scanned.multi_spans.len()).collect();
    widen_order.sort_by_key(|&i| {
        scanned
            .multi_spans
            .get(i)
            .map_or((0, 0), |s| (s.end - s.first, s.first))
    });
    for idx in widen_order {
        let Some(&sc) = scanned.multi_spans.get(idx) else {
            continue;
        };
        if all_pct_resolved && sc.dxa.is_none() {
            continue;
        }
        let Some(span_w) = sc.resolved_width(scanned.specs.len(), scanned.spacing, preferred)
        else {
            continue;
        };
        let slice = scanned.specs.get(sc.first..sc.end).unwrap_or(&[]);
        if slice.iter().any(|s| s.asked.is_auto()) {
            continue;
        }
        let known_sum: Length = slice.iter().filter_map(|s| s.asked.explicit()).sum();
        if span_w > known_sum {
            widen_span_last_column(&mut scanned.specs, sc, span_w - known_sum);
        }
    }
}

fn merge_phantom_dxa(specs: &mut [ColumnSpec], phantom_dxa: &[Option<Length>]) {
    for (spec, dxa) in specs.iter_mut().zip(phantom_dxa) {
        let Some(w) = *dxa else {
            continue;
        };
        match &mut spec.asked {
            AskedWidth::Auto => {
                spec.asked = AskedWidth::Fixed {
                    width: w,
                    from_span: false,
                };
            }
            AskedWidth::Fixed { width, .. } => {
                *width = (*width).max(w);
            }
            AskedWidth::Percent { .. } => {}
        }
    }
}

fn init_pre_pct_widths(scanned: &ScannedTable, preferred: Option<Length>) -> Option<Vec<Length>> {
    preferred?;
    let has_pct = scanned.specs.iter().any(|s| s.asked.is_pct());
    let has_non_pct = scanned.specs.iter().any(|s| !s.asked.is_pct());
    if !has_pct || !has_non_pct {
        return None;
    }
    Some(
        scanned
            .specs
            .iter()
            .zip(&scanned.raw_dxa)
            .map(|(spec, dxa)| {
                if spec.asked.is_pct() {
                    dxa.unwrap_or(Length::ZERO).max(spec.max).max(spec.min)
                } else {
                    spec.span_asked()
                }
            })
            .collect(),
    )
}

fn scale_mixed_pct_span(
    specs: &mut [ColumnSpec],
    pre_pct: &mut [Length],
    sc: SpanConstraint,
    target_w: Length,
) -> bool {
    let Some(slice) = specs.get(sc.first..sc.end) else {
        return false;
    };
    let mixed = slice.iter().any(|s| s.asked.is_pct())
        && slice.iter().any(|s| !s.asked.is_pct())
        && !slice.iter().any(|s| s.asked.is_auto());
    if !mixed {
        return false;
    }
    let Some(pre_slice) = pre_pct.get_mut(sc.first..sc.end) else {
        return false;
    };
    let cur_sum: Length = pre_slice.iter().copied().sum();
    if target_w <= cur_sum || cur_sum <= Length::ZERO {
        return true;
    }
    let weights: Vec<i64> = pre_slice.iter().map(|&w| round_twip(w).max(0)).collect();
    let parts = distribute_twips(round_twip(target_w).max(0), &weights);
    if let Some(mut_slice) = specs.get_mut(sc.first..sc.end) {
        for ((spec, pre_slot), part_t) in mut_slice.iter_mut().zip(pre_slice.iter_mut()).zip(parts)
        {
            if let Some(part) = Length::from_twips(part_t) {
                *pre_slot = (*pre_slot).max(part);
                if let AskedWidth::Fixed { width, .. } = &mut spec.asked {
                    *width = (*width).max(part);
                }
            }
        }
    }
    true
}

fn propagate_single_unknown_spans(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    spacing: Option<Length>,
    preferred: Option<Length>,
) {
    let ncols = specs.len();
    for _ in 0..ncols {
        let mut changed = false;
        for sc in multi_spans {
            if deduce_single_unknown_width(specs, *sc, spacing, preferred) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn deduce_single_unknown_width(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    spacing: Option<Length>,
    preferred: Option<Length>,
) -> bool {
    let Some(span_w) = sc.resolved_width(specs.len(), spacing, preferred) else {
        return false;
    };
    let mut unknown: Option<usize> = None;
    let mut unknown_count = 0usize;
    let mut known_sum = Length::ZERO;
    for (j, spec) in specs.iter().enumerate().take(sc.end).skip(sc.first) {
        if let Some(ew) = spec.asked.explicit() {
            known_sum += ew;
        } else {
            unknown = Some(j);
            unknown_count += 1;
        }
    }
    if unknown_count == 1
        && let Some(k) = unknown
        && span_w > known_sum
        && let Some(spec) = specs.get_mut(k)
    {
        spec.asked = AskedWidth::Fixed {
            width: span_w - known_sum,
            from_span: false,
        };
        spec.auto_max = Length::ZERO;
        return true;
    }
    false
}

fn distribute_span_unknowns_only(specs: &mut [ColumnSpec], sc: SpanConstraint, span_w: Length) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let unknowns: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| s.asked.is_auto().then_some(sc.first + off))
        .collect();
    let known_sum: Length = slice.iter().filter_map(|s| s.asked.explicit()).sum();
    if !unknowns.is_empty() && span_w > known_sum {
        distribute_span_over_unknowns(specs, sc, span_w, known_sum, &unknowns);
    }
}

fn distribute_span_over_unknowns(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    span_w: Length,
    known_sum: Length,
    unknowns: &[usize],
) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let non_pct: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| (!s.asked.is_pct()).then_some(sc.first + off))
        .collect();
    let pct_sum: Length = slice
        .iter()
        .filter(|s| s.asked.is_pct())
        .filter_map(|s| s.asked.explicit())
        .sum();
    let cur_non_pct_sum: Length = non_pct
        .iter()
        .filter_map(|&j| specs.get(j).map(ColumnSpec::span_asked))
        .sum();
    let target_non_pct = (span_w - pct_sum).max(Length::ZERO);
    if non_pct.len() > unknowns.len() && target_non_pct > cur_non_pct_sum {
        let weights: Vec<i64> = non_pct
            .iter()
            .filter_map(|&j| specs.get(j).map(|s| round_twip(s.span_asked()).max(0)))
            .collect();
        let parts = distribute_twips(round_twip(target_non_pct).max(0), &weights);
        for (&j, part_t) in non_pct.iter().zip(parts) {
            if let (Some(spec), Some(part)) = (specs.get_mut(j), Length::from_twips(part_t)) {
                let from_span = spec.asked.is_auto() || spec.asked.is_span_deduced();
                spec.asked = AskedWidth::Fixed {
                    width: part,
                    from_span,
                };
                spec.auto_max = Length::ZERO;
            }
        }
        return;
    }
    let rem = span_w - known_sum;
    let max_sum: Length = unknowns
        .iter()
        .filter_map(|&j| specs.get(j).map(|s| s.max))
        .sum();
    if rem < max_sum {
        return;
    }
    let count = i64::try_from(unknowns.len()).unwrap_or(1).max(1);
    for &j in unknowns {
        if let Some(spec) = specs.get_mut(j) {
            let part = if max_sum > Length::ZERO {
                share(rem, spec.max, max_sum).unwrap_or(Length::ZERO)
            } else {
                rem.div_toward_zero(count)
            };
            spec.asked = AskedWidth::Fixed {
                width: part,
                from_span: true,
            };
            spec.auto_max = Length::ZERO;
        }
    }
}

fn widen_span_last_column(specs: &mut [ColumnSpec], sc: SpanConstraint, deficit: Length) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let skip_pct_rounding = sc.pct.is_some_and(|p| {
        slice.iter().all(|s| s.asked.is_pct())
            && p <= slice
                .iter()
                .filter_map(|s| s.asked.percent_fiftieths())
                .sum::<i64>()
    });
    let crosses_mixed_pct = sc.dxa.is_some()
        && slice.iter().any(|s| s.asked.is_pct())
        && slice.iter().any(|s| !s.asked.is_pct());
    if !skip_pct_rounding
        && !crosses_mixed_pct
        && let Some(spec) = sc.end.checked_sub(1).and_then(|last| specs.get_mut(last))
    {
        spec.asked.add_explicit(deficit);
    }
}

/// Pass 4: propagates multi-column content `max` and `min` bounds into `ColumnSpec`, and ensures
/// span-only columns with a positive deduced explicit width keep Word's 6-twip content floor.
fn propagate_span_bounds(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    mut pre_pct: Option<Vec<Length>>,
    preferred: Option<Length>,
    room: Length,
) {
    for sc in multi_spans {
        if sc.dxa.is_none()
            && sc.pct.is_none()
            && let Some(pre) = pre_pct.as_deref_mut()
            && scale_mixed_pct_span(specs, pre, *sc, sc.max)
        {
            continue;
        }
        propagate_one_span_max(specs, *sc);
    }
    let raw_mins: Vec<Length> = specs.iter().map(|s| s.min).collect();
    for spec in specs.iter_mut() {
        if spec.min == Length::ZERO
            && let Some(e) = spec.asked.explicit()
            && e > Length::ZERO
        {
            spec.min = MIN_TABLE_CELL_CONTENT.min(e);
        }
    }
    let span_min_cap = if preferred.is_none_or(|p| p <= room) {
        room.max(preferred.unwrap_or(Length::ZERO))
    } else {
        Length::ZERO
    };
    for &sc in multi_spans {
        propagate_one_span_min(specs, &raw_mins, sc, span_min_cap);
    }
}

fn propagate_one_span_max(specs: &mut [ColumnSpec], sc: SpanConstraint) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let cur_asked: Length = slice.iter().map(ColumnSpec::span_asked).sum();
    if sc.max <= cur_asked {
        return;
    }
    let deficit = sc.max - cur_asked;
    let auto_cols: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| {
            (s.asked.is_auto() || s.asked.is_span_deduced()).then_some(sc.first + off)
        })
        .collect();
    let targets: Vec<usize> = if auto_cols.is_empty() {
        (sc.first..sc.end).collect()
    } else {
        auto_cols
    };
    let w_sum: Length = targets
        .iter()
        .filter_map(|&j| specs.get(j).map(ColumnSpec::span_asked))
        .sum();
    let count = i64::try_from(targets.len()).unwrap_or(1).max(1);
    for &j in &targets {
        if let Some(spec) = specs.get_mut(j) {
            let cur_j = spec.span_asked();
            let add = if w_sum > Length::ZERO {
                share(deficit, cur_j, w_sum).unwrap_or(Length::ZERO)
            } else {
                deficit.div_toward_zero(count)
            };
            spec.max = spec.max.max(cur_j) + add;
            if spec.asked.is_span_deduced() {
                spec.asked.add_explicit(add);
            }
        }
    }
}

fn propagate_one_span_min(
    specs: &mut [ColumnSpec],
    raw_mins: &[Length],
    sc: SpanConstraint,
    span_min_cap: Length,
) {
    let Some(slice) = specs.get(sc.first..sc.end) else {
        return;
    };
    let raw_slice = raw_mins.get(sc.first..sc.end).unwrap_or(&[]);
    let orig_min: Vec<Length> = slice.iter().map(|s| s.min).collect();
    let cur_min: Length = orig_min.iter().copied().sum();
    let cur_asked: Length = slice.iter().map(ColumnSpec::span_asked).sum();
    let all_have_single_min =
        raw_slice.len() == slice.len() && raw_slice.iter().all(|&m| m > Length::ZERO);
    let any_has_single_min = raw_slice.iter().any(|&m| m > Length::ZERO);
    let all_pct = slice.iter().all(|s| s.asked.is_pct());

    if !all_pct && sc.min > cur_asked && any_has_single_min {
        let weights: Vec<i64> = slice
            .iter()
            .map(|s| round_twip(s.span_asked() + s.min).max(0))
            .collect();
        if let Some(mut_slice) = specs.get_mut(sc.first..sc.end) {
            apply_weighted_span_min(mut_slice, sc.min, &weights);
        }
        return;
    }

    let eff_min = if span_min_cap > Length::ZERO {
        sc.min.min(span_min_cap)
    } else {
        sc.min
    };
    if eff_min <= cur_min {
        return;
    }
    let Some(mut_slice) = specs.get_mut(sc.first..sc.end) else {
        return;
    };
    if all_pct && eff_min > cur_asked {
        let weights: Vec<i64> = mut_slice
            .iter()
            .map(|spec| spec.asked.percent_fiftieths().unwrap_or(0).max(0))
            .collect();
        apply_weighted_span_min_ceil(mut_slice, eff_min, &weights);
        return;
    }
    let use_min_weights = !all_pct && all_have_single_min;
    let remaining = if !all_pct && !all_have_single_min {
        absorb_span_min_sequential(mut_slice, eff_min - cur_min)
    } else {
        absorb_span_min_into_slack(mut_slice, eff_min - cur_min, use_min_weights)
    };
    if remaining > Length::ZERO {
        distribute_span_min_overflow(mut_slice, &orig_min, remaining);
    }
}

fn absorb_span_min_sequential(slice: &mut [ColumnSpec], mut deficit: Length) -> Length {
    let active: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
        .collect();
    let weight_sum: Length = active
        .iter()
        .filter_map(|&k| slice.get(k).map(|s| s.span_asked() + s.min))
        .sum();
    if weight_sum <= Length::ZERO {
        return deficit;
    }
    for &k in &active {
        if deficit <= Length::ZERO {
            break;
        }
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let a = spec.span_asked();
        let w = a + spec.min;
        let slack = (a - spec.min).max(Length::ZERO);
        let add = share(deficit, w, weight_sum)
            .unwrap_or(Length::ZERO)
            .min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            deficit -= add;
        }
    }
    absorb_slack_equal(slice, deficit)
}

fn absorb_slack_equal(slice: &mut [ColumnSpec], mut deficit: Length) -> Length {
    while deficit > Length::ZERO {
        let active: Vec<usize> = slice
            .iter()
            .enumerate()
            .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
            .collect();
        if active.is_empty() {
            break;
        }
        let parts = distribute_equal(round_twip(deficit).max(0), active.len());
        let mut taken = Length::ZERO;
        for (&k, part_t) in active.iter().zip(parts) {
            let Some(spec) = slice.get_mut(k) else {
                continue;
            };
            let slack = (spec.span_asked() - spec.min).max(Length::ZERO);
            let want = Length::from_twips(part_t).unwrap_or(Length::ZERO);
            let add = want.min(slack).min(deficit - taken);
            if add > Length::ZERO {
                spec.min += add;
                spec.max = spec.max.max(spec.min);
                taken += add;
            }
        }
        if taken == Length::ZERO {
            return absorb_slack_fallback(slice, &active, deficit);
        }
        deficit -= taken;
    }
    deficit
}

fn apply_weighted_span_min(slice: &mut [ColumnSpec], total: Length, weights: &[i64]) {
    let parts = distribute_twips(round_twip(total).max(0), weights);
    for (spec, part_t) in slice.iter_mut().zip(parts) {
        if let Some(part) = Length::from_twips(part_t) {
            spec.min = spec.min.max(part);
            spec.max = spec.max.max(spec.min);
        }
    }
}

fn apply_weighted_span_min_ceil(slice: &mut [ColumnSpec], total: Length, weights: &[i64]) {
    let w_sum: i64 = weights.iter().copied().filter(|&w| w > 0).sum();
    let total_t = round_twip(total).max(0);
    if w_sum <= 0 {
        return;
    }
    for (spec, &w) in slice.iter_mut().zip(weights) {
        if w <= 0 {
            continue;
        }
        let part_t = (total_t * w + w_sum - 1) / w_sum;
        if let Some(part) = Length::from_twips(part_t) {
            spec.min = spec.min.max(part);
            spec.max = spec.max.max(spec.min);
        }
    }
}

fn absorb_span_min_into_slack(
    slice: &mut [ColumnSpec],
    mut deficit: Length,
    use_min_weights: bool,
) -> Length {
    let mut active: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
        .collect();
    while deficit > Length::ZERO && !active.is_empty() {
        let weight_sum: Length = active
            .iter()
            .filter_map(|&k| {
                slice.get(k).map(|s| {
                    if use_min_weights {
                        s.min
                    } else {
                        s.span_asked()
                    }
                })
            })
            .sum();
        if weight_sum <= Length::ZERO {
            break;
        }
        let (taken, next) = absorb_slack_step(slice, &active, deficit, weight_sum, use_min_weights);
        if taken == Length::ZERO {
            deficit = absorb_slack_fallback(slice, &active, deficit);
            break;
        }
        deficit -= taken;
        active = next;
    }
    deficit
}

fn absorb_slack_step(
    slice: &mut [ColumnSpec],
    active: &[usize],
    deficit: Length,
    weight_sum: Length,
    use_min_weights: bool,
) -> (Length, Vec<usize>) {
    let mut taken = Length::ZERO;
    let mut next = Vec::with_capacity(active.len());
    for &k in active {
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let a = spec.span_asked();
        let w = if use_min_weights { spec.min } else { a };
        let slack = (a - spec.min).max(Length::ZERO);
        let want = share(deficit, w, weight_sum).unwrap_or(Length::ZERO);
        let add = want.min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            taken += add;
        }
        if slack > add {
            next.push(k);
        }
    }
    (taken, next)
}

fn absorb_slack_fallback(
    slice: &mut [ColumnSpec],
    active: &[usize],
    mut deficit: Length,
) -> Length {
    for &k in active {
        if deficit <= Length::ZERO {
            break;
        }
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let slack = (spec.span_asked() - spec.min).max(Length::ZERO);
        let add = deficit.min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            deficit -= add;
        }
    }
    deficit
}

fn distribute_span_min_overflow(slice: &mut [ColumnSpec], orig_min: &[Length], deficit: Length) {
    let weights: Vec<i64> = slice
        .iter()
        .zip(orig_min)
        .map(|(spec, &om)| round_twip(spec.span_asked() + om).max(0))
        .collect();
    let adds = distribute_twips(round_twip(deficit).max(0), &weights);
    for (spec, add_t) in slice.iter_mut().zip(adds) {
        if let Some(add) = Length::from_twips(add_t) {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
        }
    }
}

/// Pass 5: fits the resolved `ColumnSpec`s to `preferred` (or `room` when `preferred` is absent),
/// respecting `noWrap` floors, overflow scaling, percentage tiers, and explicit/auto tier locking.
fn fit_autofit_columns(
    specs: &mut [ColumnSpec],
    preferred: Option<Length>,
    room: Length,
    is_nested: bool,
) -> Vec<Length> {
    let asked_raw: Vec<Length> = specs.iter().map(ColumnSpec::effective_asked).collect();
    let target = if let Some(w) = preferred {
        w
    } else {
        if asked_raw.iter().copied().sum::<Length>() <= room {
            return asked_raw;
        }
        room
    };

    for spec in specs.iter_mut() {
        if let Some(nw) = spec.nowrap_floor {
            spec.min = spec.min.max(nw);
        }
    }

    let min_w: Vec<Length> = specs.iter().map(|c| c.min).collect();
    let pad_w: Vec<Length> = specs.iter().map(|c| c.pad).collect();
    let min_total: Length = min_w.iter().copied().sum();

    if min_total > room && (target <= room || is_nested) && room > Length::ZERO {
        return scale_overflow_min(&min_w, &pad_w, room);
    }
    if preferred.is_some()
        && let Some(widths) = fit_percent_tier(specs, &min_w, min_total, target)
    {
        return widths;
    }
    if let Some(widths) = fit_explicit_auto_tier(specs, target) {
        return widths;
    }
    let asked: Vec<Length> = specs.iter().map(ColumnSpec::effective_asked).collect();
    // Only the cells' own widths widen, not the spacing beside them.
    let gaps: Vec<Length> = specs.iter().map(|c| c.gap).collect();
    let own = |widths: &[Length]| -> Vec<Length> {
        widths.iter().zip(&gaps).map(|(&w, &gap)| w - gap).collect()
    };
    let target = target - gaps.iter().copied().sum();
    fit_columns_to_target(&own(&min_w), &own(&asked), target, preferred.is_some())
        .into_iter()
        .zip(&gaps)
        .map(|(w, &gap)| w + gap)
        .collect()
}

fn fit_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    target: Length,
) -> Option<Vec<Length>> {
    let has_pct = specs.iter().any(|c| c.asked.is_pct());
    let has_non_pct = specs.iter().any(|c| !c.asked.is_pct());
    if has_pct && !has_non_pct && min_total <= target {
        return fit_all_percent_tier(specs, min_w, target);
    }
    if has_pct && has_non_pct {
        return fit_mixed_percent_tier(specs, min_w, min_total, target);
    }
    None
}

fn fit_all_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    target: Length,
) -> Option<Vec<Length>> {
    let pct_w: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().unwrap_or(Length::ZERO))
        .collect();
    let pct_asked: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().unwrap_or(Length::ZERO).max(c.min))
        .collect();
    let pct_asked_sum: Length = pct_asked.iter().copied().sum();
    if pct_asked_sum > target {
        return Some(fit_pct_overflow(min_w, &pct_w, target));
    }
    let deficit_t = round_twip(target) - round_twip(pct_asked_sum);
    if deficit_t > 0 && deficit_t <= i64::try_from(specs.len()).unwrap_or(0) {
        let mut out_t: Vec<i64> = pct_asked.iter().map(|&w| round_twip(w)).collect();
        for slot in out_t
            .iter_mut()
            .take(usize::try_from(deficit_t).unwrap_or(0))
        {
            *slot += 1;
        }
        return Some(twips_to_lengths(out_t));
    }
    None
}

fn fit_mixed_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    target: Length,
) -> Option<Vec<Length>> {
    let pct_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| c.asked.is_pct().then_some(j))
        .collect();
    let other_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| (!c.asked.is_pct()).then_some(j))
        .collect();
    let pure_pct_sum: Length = pct_indices
        .iter()
        .filter_map(|&j| specs.get(j).and_then(|c| c.asked.explicit()))
        .sum();
    let other_min_sum: Length = other_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .sum();
    if pure_pct_sum + other_min_sum <= target {
        return Some(fit_other_columns_around_pct(
            specs,
            min_w,
            min_total,
            &pct_indices,
            &other_indices,
            target,
            target - pure_pct_sum,
        ));
    }
    if other_min_sum < target {
        return scale_pct_around_other_min(
            specs,
            &pct_indices,
            &other_indices,
            target - other_min_sum,
        );
    }
    None
}

fn fit_other_columns_around_pct(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    pct_indices: &[usize],
    other_indices: &[usize],
    target: Length,
    rem: Length,
) -> Vec<Length> {
    let other_min: Vec<Length> = other_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .collect();
    let other_asked: Vec<Length> = other_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(ColumnSpec::span_asked))
        .collect();
    let fitted_other = fit_columns_to_target(&other_min, &other_asked, rem, true);
    let mut out = vec![Length::ZERO; specs.len()];
    for &j in pct_indices {
        if let (Some(slot), Some(spec)) = (out.get_mut(j), specs.get(j)) {
            *slot = spec.asked.explicit().unwrap_or(Length::ZERO);
        }
    }
    for (&idx, w) in other_indices.iter().zip(fitted_other) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = w;
        }
    }
    if out.iter().zip(min_w).any(|(&w, &m)| m > w) && min_total <= target {
        return fit_pct_overflow(min_w, &out, target);
    }
    for (slot, &m) in out.iter_mut().zip(min_w) {
        *slot = (*slot).max(m);
    }
    out
}

fn scale_pct_around_other_min(
    specs: &[ColumnSpec],
    pct_indices: &[usize],
    other_indices: &[usize],
    rem: Length,
) -> Option<Vec<Length>> {
    let pct_min: Vec<Length> = pct_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .collect();
    if pct_min.iter().copied().sum::<Length>() > rem {
        return None;
    }
    let weights: Vec<i64> = pct_indices
        .iter()
        .filter_map(|&j| {
            specs.get(j).map(|c| {
                let a = c.asked.explicit().unwrap_or(Length::ZERO).max(c.min);
                round_twip(a).max(0)
            })
        })
        .collect();
    let scaled = distribute_twips(round_twip(rem).max(0), &weights);
    if !scaled
        .iter()
        .zip(&pct_min)
        .all(|(&s, &m)| s >= round_twip(m))
    {
        return None;
    }
    let mut out = vec![Length::ZERO; specs.len()];
    for &j in other_indices {
        if let (Some(slot), Some(spec)) = (out.get_mut(j), specs.get(j)) {
            *slot = spec.min;
        }
    }
    for (&idx, t) in pct_indices.iter().zip(scaled) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = Length::from_twips(t).unwrap_or(Length::ZERO);
        }
    }
    Some(out)
}

fn fit_explicit_auto_tier(specs: &[ColumnSpec], target: Length) -> Option<Vec<Length>> {
    let has_explicit = specs.iter().any(|c| !c.asked.is_auto());
    let has_auto = specs.iter().any(|c| c.asked.is_auto());
    if !has_explicit || !has_auto {
        return None;
    }
    let exp_sum: Length = specs
        .iter()
        .filter_map(|c| c.asked.explicit().map(|w| w.max(c.min)))
        .sum();
    let auto_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| c.asked.is_auto().then_some(j))
        .collect();
    let auto_min: Vec<Length> = auto_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .collect();
    if exp_sum + auto_min.iter().copied().sum::<Length>() > target {
        return None;
    }
    let auto_asked: Vec<Length> = auto_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.max.max(c.min)))
        .collect();
    let fitted_auto = fit_columns_to_target(&auto_min, &auto_asked, target - exp_sum, true);
    let mut out: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().map_or(Length::ZERO, |w| w.max(c.min)))
        .collect();
    for (idx, w) in auto_indices.into_iter().zip(fitted_auto) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = w;
        }
    }
    Some(out)
}

impl TableGrid<'_> {
    /// Unified table column-width solver for both fixed-layout and autofit tables.
    pub(super) fn solve_columns(
        &mut self,
        column: &Column,
        rules: ModeRules,
        cells: &[Vec<CellContent>],
    ) -> Vec<Length> {
        let ncols = self.table.region_columns();
        self.columns = ncols;
        if ncols == 0 {
            return Vec::new();
        }
        if let Some(plan) = self.join.column_plan.as_ref()
            && !plan.widths.is_empty()
        {
            self.columns = plan.widths.len();
            return plan.widths.clone();
        }
        if self.props.layout.is_none() && column.in_fixed_table {
            self.props.layout = Some(TableLayout::Fixed);
        }
        let unspaced_chain = self.join.anchor.is_some_and(|a| a.unspaced_chain);
        if self.props.layout == Some(TableLayout::Fixed) {
            // The cells' widths and the spacing fit the table's own width as in a table that
            // fits its columns to their content, but the content counts for nothing.
            let spaced = self
                .table_rules
                .cell_width_spacing(self.spacing())
                .is_some();
            if spaced
                && !unspaced_chain
                && self.has_explicit_table_width()
                && (0..ncols).all(|column| self.cell_length(column).is_some())
            {
                return self.solve_autofit(ncols, column, rules, &[]);
            }
            return self.solve_fixed(column.width, rules);
        }
        self.solve_autofit(ncols, column, rules, cells)
    }

    /// Fixed-layout column solver (`w:tblLayout="fixed"`).
    fn solve_fixed(&mut self, room: Length, rules: ModeRules) -> Vec<Length> {
        let mut widths = if self.has_explicit_table_width() {
            self.solve_fixed_with_table_width(room, rules)
        } else {
            self.solve_fixed_unbounded(room, rules)
        };
        let unspaced_chain = self.join.anchor.is_some_and(|a| a.unspaced_chain);
        if !unspaced_chain
            && let Some(spacing) = self.table_rules.cell_width_spacing(self.spacing())
        {
            let last = widths.len().saturating_sub(1);
            for (column, width) in widths.iter_mut().enumerate() {
                if let Some(cell) = self.cell_length(column) {
                    let edges = i64::from(column == 0) + i64::from(column == last);
                    *width = cell + spacing * (2 + edges);
                }
            }
        }
        widths
    }

    fn solve_fixed_with_table_width(&self, room: Length, rules: ModeRules) -> Vec<Length> {
        let table = self.preferred_table_width(room, rules).unwrap_or(room);
        let grid_sum: Length = self.table.grid.iter().copied().sum();
        let table_t = round_twip(table);
        let grid_t = round_twip(grid_sum);
        let tolerance = if matches!(self.props.width, Some(PreferredWidth::Length(_))) {
            0
        } else {
            FIXED_TABLE_GRID_TOLERANCE
        };
        if grid_sum > Length::ZERO && (grid_t - table_t).abs() <= tolerance {
            return self.table.grid.clone();
        }
        if let Some(scaled) = self.scaled_percent_columns(self.columns, table) {
            return scaled;
        }
        let tcws: Vec<Length> = (0..self.columns)
            .map(|col| self.asked_width(col, table))
            .collect();
        let all_tcw = tcws.iter().all(|w| *w > Length::ZERO);
        let mut base: Vec<Length> = (0..self.columns)
            .map(|col| {
                let grid_w = self.table.grid.get(col).copied().unwrap_or(Length::ZERO);
                if grid_sum > Length::ZERO && !all_tcw {
                    grid_w
                } else {
                    tcws.get(col)
                        .copied()
                        .filter(|w| *w > Length::ZERO)
                        .unwrap_or(grid_w)
                }
            })
            .collect();
        fill_missing_columns(&mut base, table);
        let total: Length = base.iter().copied().sum();
        if total > Length::ZERO && total != table {
            let weights: Vec<i64> = base.iter().map(|w| round_twip(*w).max(0)).collect();
            let pads = self.fixed_column_pads();
            twips_to_lengths(scale_fixed_twips(&weights, &pads, table_t.max(0)))
        } else {
            base
        }
    }

    /// Horizontal cell margins (left + right, in whole twips) for each column of a fixed table,
    /// used as the non-shrinking padding floor when scaling fixed columns down to `w:tblW`.
    pub(super) fn fixed_column_pads(&self) -> Vec<i64> {
        let unset_side = (!self.style.resolved)
            .then(|| self.table_rules.unset_side_margin())
            .flatten();
        let default_pad = round_twip(
            self.props
                .margins
                .left
                .or(unset_side)
                .unwrap_or(Length::ZERO)
                + self
                    .props
                    .margins
                    .right
                    .or(unset_side)
                    .unwrap_or(Length::ZERO),
        )
        .max(0);
        let mut pads = vec![None; self.columns];
        for (row_idx, row) in self.spans.iter().enumerate() {
            for &span in row {
                if span.end - span.first == 1
                    && let Some(slot) = pads.get_mut(span.first)
                    && slot.is_none()
                {
                    let m = self.own_margins(row_idx, span);
                    *slot = Some(round_twip(m.left + m.right).max(0));
                }
            }
        }
        pads.into_iter().map(|p| p.unwrap_or(default_pad)).collect()
    }

    /// Fixed-layout fallback when `w:tblW` is absent or `auto`: takes `w:tblGrid` (or the first
    /// row's cell widths without a grid) and fills any zero-width columns from `room`.
    fn solve_fixed_unbounded(&mut self, room: Length, rules: ModeRules) -> Vec<Length> {
        let mut widths: Vec<Length> = if self.table.grid.is_empty() {
            self.table.rows.first().map_or_else(Vec::new, |row| {
                row.cells
                    .iter()
                    .map(|cell| {
                        cell.width
                            .and_then(PreferredWidth::length)
                            .unwrap_or(Length::ZERO)
                    })
                    .collect()
            })
        } else {
            self.table.grid.clone()
        };
        self.columns = widths.len();
        if widths.iter().all(|w| *w > Length::ZERO) {
            return widths;
        }
        let table = self.preferred_table_width(room, rules).unwrap_or(room);
        for (column, width) in widths.iter_mut().enumerate() {
            if *width <= Length::ZERO {
                *width = self.asked_width(column, table);
            }
        }
        fill_missing_columns(&mut widths, table);
        widths
    }

    /// Autofit column solver (`w:tblLayout` absent or `autofit`), ignoring saved `w:tblGrid` widths.
    fn solve_autofit(
        &self,
        ncols: usize,
        column: &Column,
        rules: ModeRules,
        cells: &[Vec<CellContent>],
    ) -> Vec<Length> {
        let room = self.room_from_start(column, rules).unwrap_or(column.width);
        let preferred = self
            .has_explicit_table_width()
            .then(|| self.preferred_table_width(column.width, rules))
            .flatten()
            .filter(|w| *w > Length::ZERO);

        let mut specs = self.collect_autofit_columns(ncols, preferred, room, cells);
        fit_autofit_columns(&mut specs, preferred, room, column.cell.is_some())
    }

    /// Runs passes 1 through 4 to produce resolved per-column `ColumnSpec`s for an autofit table.
    fn collect_autofit_columns(
        &self,
        ncols: usize,
        preferred: Option<Length>,
        room: Length,
        cells: &[Vec<CellContent>],
    ) -> Vec<ColumnSpec> {
        let mut scanned = scan_rows(self, ncols, cells);
        let all_pct_resolved =
            resolve_percent_widths(&mut scanned, preferred, room, &self.table_rules);
        let pre_pct = propagate_span_widths(&mut scanned, preferred, all_pct_resolved);
        propagate_span_bounds(
            &mut scanned.specs,
            &scanned.multi_spans,
            pre_pct,
            preferred,
            room,
        );
        scanned.specs
    }

    /// The room of the columns of a table that fits them to their content, from the table's
    /// start to the trailing edge of `column`: from mode 15 (`rules`) less half the outer
    /// leading and trailing borders; before mode 15, from the table's indent + shift to the
    /// column's trailing edge plus the trailing cell margin.
    fn room_from_start(&self, column: &Column, rules: ModeRules) -> Option<Length> {
        let slots = self.build_slots(0, PageEdges::default());
        let (first, end) = (slots.first()?, slots.last()?);
        let indent = match self.props.alignment {
            Some(TableAlignment::End) => Length::ZERO,
            _ if column.cell.is_some() => {
                self.props.indent.unwrap_or(Length::ZERO).max(Length::ZERO)
            }
            _ => self.props.indent.unwrap_or(Length::ZERO),
        };
        if self.right_to_left() {
            if rules.aligns_table_edge() {
                let half_leading = ceil_twip(width(first.borders.right).div_toward_zero(2));
                let half_trailing = ceil_twip(width(end.borders.left).div_toward_zero(2));
                return Some(column.width - half_leading - half_trailing - indent);
            }
            return Some(column.width + end.margins.left - indent - self.edge_shift(rules));
        }
        let (left, right) = outer_room_edges(first, end, rules);
        if !rules.aligns_table_edge() && self.props.alignment == Some(TableAlignment::Center) {
            return Some(column.width + left + right - indent);
        }
        Some(column.width + right - indent - self.indent_shift(rules))
    }

    /// Whether the table sets an explicit positive preferred width (`w:tblW`).
    fn has_explicit_table_width(&self) -> bool {
        match self.props.width {
            Some(PreferredWidth::Length(length)) => length > Length::ZERO,
            Some(PreferredWidth::Percent(pct)) => pct > 0,
            None => false,
        }
    }

    /// The table's preferred width resolved against its room: for `w:type="pct"`, from mode 15
    /// the room minus half the outer left and right borders, and before mode 15 the room plus
    /// the first cell's left margin and the last cell's right margin.
    pub(super) fn preferred_table_width(&self, room: Length, rules: ModeRules) -> Option<Length> {
        let base = match self.props.width? {
            PreferredWidth::Length(length) => return Some(length),
            PreferredWidth::Percent(_) => self.percent_room(room, rules),
        };
        self.props.width?.of(base)
    }

    /// The 100% width against which a percentage `w:tblW` resolves for `rules`.
    fn percent_room(&self, room: Length, rules: ModeRules) -> Length {
        let slots = self.build_slots(0, PageEdges::default());
        let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
            return room;
        };
        let (left, right) = outer_room_edges(first, last, rules);
        (room + left + right).max(Length::ZERO)
    }

    /// When every column asks for a positive percentage width (`w:tcW w:type="pct"`), resolves
    /// them against `table` in whole twips: sums below 5,000 (100%) scale proportionally to fill
    /// `table`, and sums above 5,000 clamp left to right at 5,000.
    fn scaled_percent_columns(&self, count: usize, table: Length) -> Option<Vec<Length>> {
        let pcts: Vec<i64> = (0..count)
            .map(|column| match self.asked_preferred(column) {
                Some(PreferredWidth::Percent(p)) if p > 0 => Some(p),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let sum: i64 = pcts.iter().copied().sum();
        let table_twips = round_twip(table);
        let denom = sum.clamp(1, FULL_PERCENT);
        let mut remaining = FULL_PERCENT;
        pcts.into_iter()
            .map(|pct| {
                let kept = if sum <= FULL_PERCENT {
                    pct
                } else {
                    let take = pct.min(remaining);
                    remaining -= take;
                    take
                };
                let twips = div_round(table_twips.checked_mul(kept)?, denom);
                Length::from_twips(twips)
            })
            .collect()
    }

    /// The length that a cell of one column gives the grid column `column`, from the first row
    /// with one, or none.
    fn cell_length(&self, column: usize) -> Option<Length> {
        self.table.rows.iter().find_map(|row| {
            let mut start = row.grid_before;
            row.cells.iter().find_map(|cell| {
                let here = start;
                start += cell.span.get();
                cell.width.and_then(PreferredWidth::length).filter(|width| {
                    here == column && cell.span == NonZeroUsize::MIN && *width > Length::ZERO
                })
            })
        })
    }

    /// The preferred width that a cell asks for which starts at a grid column and spans only it.
    fn asked_preferred(&self, column: usize) -> Option<PreferredWidth> {
        self.table.rows.iter().find_map(|row| {
            let mut start = row.grid_before;
            row.cells.iter().find_map(|cell| {
                let here = start;
                start += cell.span.get();
                cell.width
                    .filter(|_| here == column && cell.span == NonZeroUsize::MIN)
            })
        })
    }

    /// The width that a cell asks for which starts at a grid column and spans only it, with a
    /// percent of the table's width, or 0.
    fn asked_width(&self, column: usize, table: Length) -> Length {
        self.asked_preferred(column)
            .and_then(|width| width.of(table))
            .unwrap_or(Length::ZERO)
    }
}

fn fill_missing_columns(widths: &mut [Length], table: Length) {
    let missing = widths.iter().filter(|w| **w <= Length::ZERO).count();
    let known: Length = widths.iter().copied().filter(|w| *w > Length::ZERO).sum();
    if let Ok(missing @ 1..) = i64::try_from(missing) {
        let share = (table - known).max(Length::ZERO).div_toward_zero(missing);
        for w in widths.iter_mut().filter(|w| **w <= Length::ZERO) {
            *w = share;
        }
    }
}

/// Scales fixed-table column widths `weights` (in whole twips) to `target` using half-away-from-
/// zero proportional rounding (`div_round_i128`) and assigning any rounding residual to column 0.
/// When shrinking (`target < sum`), distributes the reduction proportionally to each column's
/// content width (`weight - pad`) so horizontal cell margins are preserved.
pub(super) fn scale_fixed_twips(weights: &[i64], pads: &[i64], target: i64) -> Vec<i64> {
    let sum: i64 = weights.iter().sum();
    if weights.is_empty() || sum <= 0 || sum == target {
        return weights.to_vec();
    }
    let delta = target - sum;
    let content: Vec<i64> = if delta < 0 {
        weights
            .iter()
            .zip(pads)
            .map(|(&w, &p)| (w - p).max(0))
            .collect()
    } else {
        Vec::new()
    };
    let content_sum: i64 = content.iter().sum();
    let mut out: Vec<i64> = if delta < 0 && content_sum > 0 {
        weights
            .iter()
            .zip(&content)
            .map(|(&w, &c)| {
                w + i64::try_from(f_office_units::div_round_i128(
                    i128::from(c) * i128::from(delta),
                    i128::from(content_sum),
                ))
                .unwrap_or(0)
            })
            .collect()
    } else {
        weights
            .iter()
            .map(|&w| {
                i64::try_from(f_office_units::div_round_i128(
                    i128::from(w) * i128::from(target),
                    i128::from(sum),
                ))
                .unwrap_or(w)
            })
            .collect()
    };
    let assigned: i64 = out.iter().sum();
    if let Some(first) = out.first_mut() {
        *first = (*first + target - assigned).max(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tw(n: i64) -> Length {
        Length::from_twips(n).unwrap()
    }

    #[test]
    fn distributes_whole_twips_with_hamilton_rounding() {
        assert_eq!(distribute_twips(100, &[1, 1, 1]), vec![34, 33, 33]);
        assert_eq!(distribute_twips(100, &[1, 2, 1]), vec![25, 50, 25]);
        assert_eq!(distribute_twips(10, &[1, 2, 3]), vec![2, 3, 5]);
    }

    #[test]
    fn scales_fixed_table_twips_with_first_column_residual() {
        let pads = [216; 4];
        // +1 twip when no column reaches 0.5 goes to column 0 even when column 0 is narrowest.
        assert_eq!(
            scale_fixed_twips(&[601, 3000, 2004, 1404], &pads, 7010),
            vec![602, 3000, 2004, 1404]
        );
        // +2 twips rounds columns 1 and 2 up, leaving 0 residual for column 0.
        assert_eq!(
            scale_fixed_twips(&[601, 3000, 2004, 1404], &pads, 7011),
            vec![601, 3001, 2005, 1404]
        );
        // +3 twips across four near-equal columns rounds all 4 up, so -1 residual hits column 0.
        assert_eq!(
            scale_fixed_twips(&[1501, 1500, 1500, 1500], &pads, 6004),
            vec![1501, 1501, 1501, 1501]
        );
        // Shrinking distributes proportionally to content width (weight - pad) with residual on col 0.
        assert_eq!(
            scale_fixed_twips(&[602, 3000, 2004, 1404], &pads, 7000),
            vec![602, 2995, 2001, 1402]
        );
        // Large widening (+100 twips) scales total widths without subtracting padding.
        assert_eq!(
            scale_fixed_twips(&[601, 3000, 2004, 1404], &pads, 7109),
            vec![609, 3043, 2033, 1424]
        );
    }

    #[test]
    fn capped_round_lr_respects_caps_and_exact_sum() {
        let caps = [10, 20, 30];
        let takes = distribute_capped_round_lr(25, &caps);
        assert_eq!(takes.iter().sum::<i64>(), 25);
        for (t, c) in takes.iter().zip(&caps) {
            assert!(*t >= 0 && *t <= *c);
        }
    }

    #[test]
    fn fit_columns_widens_shrinks_and_clamps_to_min() {
        let wide = fit_columns_to_target(&[tw(100), tw(100)], &[tw(200), tw(600)], tw(1600), true);
        assert_eq!(wide, vec![tw(400), tw(1200)]);
        let shrunk =
            fit_columns_to_target(&[tw(1000), tw(1000)], &[tw(5000), tw(3000)], tw(5000), true);
        assert_eq!(shrunk, vec![tw(3000), tw(2000)]);
        let floor =
            fit_columns_to_target(&[tw(3000), tw(3000)], &[tw(4000), tw(4000)], tw(4000), true);
        assert_eq!(floor, vec![tw(3000), tw(3000)]);
    }

    #[test]
    fn scale_overflow_min_preserves_padding_and_scales_content() {
        let out = scale_overflow_min(&[tw(6216), tw(2216)], &[tw(216), tw(216)], tw(4432));
        assert_eq!(out, vec![tw(3216), tw(1216)]);
    }

    #[test]
    fn fit_pct_overflow_subtracts_equally_from_siblings_with_slack() {
        let out = fit_pct_overflow(
            &[tw(4000), tw(500), tw(500)],
            &[tw(2000), tw(4000), tw(4000)],
            tw(10000),
        );
        assert_eq!(out, vec![tw(4000), tw(3000), tw(3000)]);
    }

    #[test]
    fn fit_autofit_locks_explicit_columns_and_fits_auto_into_remainder() {
        let mut specs = vec![
            ColumnSpec {
                min: tw(500),
                max: tw(800),
                pad: tw(216),
                asked: AskedWidth::Fixed {
                    width: tw(2000),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                min: tw(500),
                max: tw(3000),
                pad: tw(216),
                asked: AskedWidth::Auto,
                ..ColumnSpec::default()
            },
        ];
        let out = fit_autofit_columns(&mut specs, Some(tw(8000)), tw(9360), false);
        assert_eq!(out, vec![tw(2000), tw(6000)]);
    }

    #[test]
    fn fits_a_content_autofit_balance_sheet_to_word_s_column_edges() {
        // The first table of a balance sheet (9 pt Calibri, 108-twip margins, no preferred
        // widths, 9,016 twips of room): a wrapping label column, five amount columns and three
        // short columns, with the least and widest widths that Calibri's metrics give. The amount
        // columns keep their content width and the label column takes the rest. Word 16 (Windows,
        // compatibility mode 15) puts the text starts of the columns at the edges below, which
        // its layout dump gives to the nearest 15 twips: the solved edges lie within that step.
        let column = |min: i64, max: i64| ColumnSpec {
            min: tw(min),
            max: tw(max),
            pad: tw(216),
            asked: AskedWidth::Auto,
            ..ColumnSpec::default()
        };
        let mut specs = vec![
            column(1339, 4713),
            column(918, 918),
            column(1054, 1054),
            column(918, 918),
            column(1054, 1054),
            column(918, 918),
            column(672, 719),
            column(809, 809),
            column(585, 585),
        ];
        let out = fit_autofit_columns(&mut specs, None, tw(9016), false);
        let word_edges = [2070, 2985, 4050, 4965, 6015, 6930, 7620, 8430];
        let mut edge = Length::ZERO;
        for (width, word) in out.iter().zip(word_edges) {
            edge += *width;
            assert!(
                (edge - tw(word)).units().abs() <= tw(15).units(),
                "{edge:?} against {word}"
            );
        }
        assert_eq!(edge + out.last().copied().unwrap_or_default(), tw(9016));
    }

    #[test]
    fn distribute_twips_rl_assigns_remainders_right_to_left() {
        assert_eq!(
            distribute_twips_rl(10820, &[1650, 1650, 1650]),
            vec![3606, 3607, 3607]
        );
        assert_eq!(
            distribute_twips_rl(9352, &[1650, 1650, 1650]),
            vec![3117, 3117, 3118]
        );
        assert_eq!(
            distribute_twips_rl(9380, &[1000, 2000, 1950]),
            vec![1894, 3790, 3696]
        );
        assert_eq!(distribute_twips_rl(8504, &[50, 50]), vec![4252, 4252]);
    }

    #[test]
    fn absorb_span_min_sequential_biases_leading_column_and_splits_rest_equally() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(201),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(2389),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
        ];
        let rem = absorb_span_min_sequential(&mut specs, tw(1592));
        assert_eq!(rem, Length::ZERO);
        assert_eq!(specs[0].min + specs[1].min, tw(1592));
        // First column receives more than pure proportional share (124 twips) because the
        // sequential pass subtracts from deficit in place and splits the remainder equally.
        assert!(specs[0].min > tw(170) && specs[0].min < tw(195));
    }

    #[test]
    fn propagate_span_bounds_weights_overflow_with_partial_single_min_in_row_order() {
        let mut specs = vec![
            ColumnSpec {
                min: tw(222),
                max: tw(222),
                asked: AskedWidth::Fixed {
                    width: tw(407),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(861),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
        ];
        let spans = vec![
            SpanConstraint {
                first: 0,
                end: 2,
                dxa: Some(tw(1268)),
                pct: None,
                min: tw(1150),
                max: tw(1150),
            },
            SpanConstraint {
                first: 0,
                end: 2,
                dxa: Some(tw(1268)),
                pct: None,
                min: tw(1396),
                max: tw(1396),
            },
        ];
        propagate_span_bounds(&mut specs, &spans, None, None, tw(9000));
        assert_eq!(specs[0].min + specs[1].min, tw(1396));
        assert!(specs[0].min < tw(520) && specs[1].min > tw(876));
    }

    #[test]
    fn widen_known_spans_narrowest_first_avoids_double_widening_outer_span() {
        let mut scanned = ScannedTable {
            specs: vec![
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
            ],
            raw_dxa: vec![None; 3],
            phantom_dxa: vec![None; 3],
            raw_pct: vec![None; 3],
            multi_spans: vec![
                // Outer 3-col span appears before inner 2-col span; both ask for +1 twip.
                SpanConstraint {
                    first: 0,
                    end: 3,
                    dxa: Some(tw(3001)),
                    pct: None,
                    min: Length::ZERO,
                    max: Length::ZERO,
                },
                SpanConstraint {
                    first: 0,
                    end: 2,
                    dxa: Some(tw(2001)),
                    pct: None,
                    min: Length::ZERO,
                    max: Length::ZERO,
                },
            ],
            spacing: None,
        };
        widen_known_spans_narrowest_first(&mut scanned, false, None);
        // Inner span widens col 1 to 1001, which already satisfies outer span (3001).
        assert_eq!(scanned.specs[0].asked.explicit(), Some(tw(1000)));
        assert_eq!(scanned.specs[1].asked.explicit(), Some(tw(1001)));
        assert_eq!(scanned.specs[2].asked.explicit(), Some(tw(1000)));
    }

    #[test]
    fn apply_weighted_span_min_ceil_rounds_up_each_percent_column_share() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Percent {
                    fiftieths: 435,
                    width: tw(833),
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Percent {
                    fiftieths: 26,
                    width: tw(50),
                },
                ..ColumnSpec::default()
            },
        ];
        apply_weighted_span_min_ceil(&mut specs, tw(898), &[435, 26]);
        assert_eq!(specs[0].min, tw(848));
        assert_eq!(specs[1].min, tw(51));
    }

    #[test]
    fn propagate_span_bounds_seeds_span_only_content_floor_before_span_min() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(201),
                    from_span: true,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(2389),
                    from_span: true,
                },
                ..ColumnSpec::default()
            },
        ];
        let spans = vec![SpanConstraint {
            first: 0,
            end: 2,
            dxa: Some(tw(2590)),
            pct: None,
            min: tw(1582),
            max: tw(2300),
        }];
        propagate_span_bounds(&mut specs, &spans, None, None, tw(9352));
        assert_eq!(specs[0].min + specs[1].min, tw(1582));
        // Seeding the 6-twip content floor before sequential absorption gives the narrow
        // span-only column a higher share than starting from 0.
        assert!(specs[0].min >= tw(185));
    }
}
