//! A drawn chart of horizontal bars, on a target whose quirk `ChartHorizontalBars` is
//! `Turned`: its column chart twin turned. The plot area keeps the twin's top and bottom and
//! starts after the widest category label as the twin's starts after the widest value label.
//! The value axis across the bottom takes its units and the plot area's right edge as a scatter
//! chart's x axis does ([`super::scatter`]). The categories' bands run up from the bottom, and
//! in each band the series' bars stand from the bottom up as a column chart's stand from the
//! left. The legend names the series in the reverse order ([`legend_order`]).

use std::borrow::Cow;

use f_office_paint::Item;
use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Edges, Length};

use super::categories::UPWARD;
use super::scatter::{x_units, x_units_in_span};
use super::trendlines::TrendAxes;
use super::wrap::{WrapOutcome, WrapRules, WrappedLines, truncate_with_ellipsis, wrap_text};
use super::{
    Across, BarDirection, DECIMAL_SCALE_PRECISION, DrawnParts, LabelLines, UnitParts, ValueAxis,
    ZERO, category_props, chart_props, decimal_top_power, holds_all_data_labels, layout_edges,
    scale_decimal_to, sum,
};
use crate::chart::{
    BarStacking, CategoryLevels, ChartGroup, Columns, Decimal, LeftOutExtras, LegendPlace,
    PlotPlace, Series,
};
use crate::layout::{Layout, decisions};
use crate::params::{CHART_LINES_LABEL_START, CHART_MULTI_LEVEL_PAD, CHART_PLOT_RIGHT};

/// The decimal scale (`10^9`) used for 100%-stacked bar shares so each segment endpoint keeps
/// nine decimal places of precision and normalizes exact `1` and `-1` back to exponent 0.
pub(super) const SHARE_SCALE: i128 =
    (THOUSANDTHS as i128) * (THOUSANDTHS as i128) * (THOUSANDTHS as i128);
/// The exponent matching [`SHARE_SCALE`].
pub(super) const SHARE_EXPONENT: i32 = -(THOUSANDTHS.ilog10().cast_signed()
    + THOUSANDTHS.ilog10().cast_signed()
    + THOUSANDTHS.ilog10().cast_signed());

/// A grid of `(from, to)` value-axis endpoints for each `(series, category)` bar of a stacked or
/// 100%-stacked chart; `None` at a blank point.
pub(super) struct BarSegments(Vec<Vec<Option<(Decimal, Decimal)>>>);

impl BarSegments {
    /// Allocates an empty grid for `series` series and `categories` categories.
    fn empty(series: usize, categories: usize) -> Self {
        Self(vec![vec![None; categories]; series])
    }

    /// Writes `segment` for `(series, category)` when in bounds.
    fn set(&mut self, series: usize, category: usize, segment: (Decimal, Decimal)) {
        if let Some(slot) = self.0.get_mut(series).and_then(|row| row.get_mut(category)) {
            *slot = Some(segment);
        }
    }

    /// Reads the segment of `(series, category)`, or `None` when blank or out of bounds.
    pub(super) fn get(&self, series: i64, category: i64) -> Option<(Decimal, Decimal)> {
        let s = usize::try_from(series).ok()?;
        let c = usize::try_from(category).ok()?;
        *self.0.get(s)?.get(c)?
    }

    /// Every segment's outer cumulative endpoint `to`, for value-axis scaling.
    pub(super) fn outer_ends(&self) -> impl Iterator<Item = Decimal> + Clone + '_ {
        self.0.iter().flatten().flatten().map(|&(_, to)| to)
    }
}

/// Whether bars run individually from the crossing axis or between stacked segments.
pub(super) enum BarSpans {
    /// Clustered bars: each bar runs from `axis.crossing` to its value.
    Clustered,
    /// Stacked or 100%-stacked bars: each bar runs between its precomputed `(from, to)`.
    Stacked(BarSegments),
}

impl BarSpans {
    /// Computes the bar spans of `chart`, or `None` when stacked segment arithmetic overflows.
    pub(super) fn of(chart: &Columns) -> Option<Self> {
        match chart.group.stacking() {
            Some(BarStacking::Stacked | BarStacking::PercentStacked) => {
                Some(Self::Stacked(stacked_segments(chart)?))
            }
            _ => Some(Self::Clustered),
        }
    }

    /// The `(from, to)` value-axis endpoints of `(series, category)` with raw `value` and
    /// `crossing`, or `None` when stacked and out of bounds.
    pub(super) fn endpoints(
        &self,
        (series, category): (i64, i64),
        (crossing, value): (Decimal, Decimal),
    ) -> Option<(Decimal, Decimal)> {
        match self {
            Self::Clustered => Some((crossing, value)),
            Self::Stacked(segments) => segments.get(series, category),
        }
    }
}

/// The stacked `(from, to)` value-axis segments of `chart` when its group is stacked or
/// 100%-stacked, or `None` when a calculation overflows or the chart is not stacked.
pub(super) fn stacked_segments(chart: &Columns) -> Option<BarSegments> {
    match chart.group.stacking()? {
        BarStacking::Clustered => None,
        BarStacking::Stacked => sum_segments(chart),
        BarStacking::PercentStacked => percent_segments(chart),
    }
}

/// Cumulative `(from, to)` segments for a `stacked` chart: positive values stack above zero and
/// negative values stack below zero in series order, skipping blank points.
fn sum_segments(chart: &Columns) -> Option<BarSegments> {
    let bars = chart.bar_series();
    let mut segments = BarSegments::empty(bars.len(), chart.categories);
    for category in 0..chart.categories {
        let (mut pos, mut neg) = (ZERO, ZERO);
        for (series_idx, series) in bars.iter().enumerate() {
            let Some(value) = series.values.get(category).copied().flatten() else {
                continue;
            };
            let acc = if value.digits < 0 { &mut neg } else { &mut pos };
            let next = sum(*acc, value)?;
            segments.set(series_idx, category, (*acc, next));
            *acc = next;
        }
    }
    Some(segments)
}

/// Cumulative `(from, to)` share segments for a `percentStacked` chart: each category divides its
/// non-blank values by the sum of their magnitudes, stacking positive shares above zero and
/// negative shares below zero.
fn percent_segments(chart: &Columns) -> Option<BarSegments> {
    let mut segments = BarSegments::empty(chart.bar_series().len(), chart.categories);
    for category in 0..chart.categories {
        fill_percent_category(chart, category, &mut segments)?;
    }
    Some(segments)
}

/// Scaled non-blank values of one category for a 100%-stacked chart.
enum ScaledCategory {
    /// Every series is blank at this category.
    Empty,
    /// Scaled signed integer values (at a common exponent) and the sum of their absolute values.
    Values(Vec<Option<i128>>, i128),
}

/// Scales one category's non-blank series values to a common exponent and returns the scaled
/// values alongside the sum of their absolute magnitudes, or `None` on overflow.
fn scale_percent_category(series: &[Series], category: usize) -> Option<ScaledCategory> {
    let min_exp = series
        .iter()
        .filter_map(|s| s.values.get(category).copied().flatten())
        .map(|v| v.exponent)
        .min();
    let Some(min_exp) = min_exp else {
        return Some(ScaledCategory::Empty);
    };
    let max_top = series
        .iter()
        .filter_map(|s| s.values.get(category).copied().flatten())
        .filter(|v| v.digits != 0)
        .map(decimal_top_power)
        .max();
    let low = max_top.map_or(min_exp, |top| {
        min_exp.max(top.saturating_sub(DECIMAL_SCALE_PRECISION))
    });
    let mut scaled = Vec::with_capacity(series.len());
    let mut total = 0_i128;
    for one in series {
        let Some(value) = one.values.get(category).copied().flatten() else {
            scaled.push(None);
            continue;
        };
        let v = scale_decimal_to(value, low)?;
        total = total.checked_add(v.checked_abs()?)?;
        scaled.push(Some(v));
    }
    Some(ScaledCategory::Values(scaled, total))
}

/// Computes one category's cumulative share segments into `segments`.
fn fill_percent_category(
    chart: &Columns,
    category: usize,
    segments: &mut BarSegments,
) -> Option<()> {
    let ScaledCategory::Values(scaled, total) =
        scale_percent_category(chart.bar_series(), category)?
    else {
        return Some(());
    };
    let (mut pos, mut neg) = (0_i128, 0_i128);
    for (series_idx, value) in scaled.into_iter().enumerate() {
        let Some(v) = value else {
            continue;
        };
        if total == 0 {
            segments.set(series_idx, category, (ZERO, ZERO));
            continue;
        }
        let acc = if v < 0 { &mut neg } else { &mut pos };
        let next = acc.checked_add(v)?;
        segments.set(
            series_idx,
            category,
            (share_decimal(*acc, total)?, share_decimal(next, total)?),
        );
        *acc = next;
    }
    Some(())
}

/// Cumulative plotted values for one line slice `lines` under `stacking`, returning an empty
/// `Vec` when `stacking == BarStacking::Clustered`, or `None` on decimal overflow.
pub(super) fn group_stacked_line_values(
    lines: &[Series],
    stacking: BarStacking,
    categories: usize,
) -> Option<Vec<Vec<Option<Decimal>>>> {
    match stacking {
        BarStacking::Stacked => sum_line_values(lines, categories),
        BarStacking::PercentStacked => percent_line_values(lines, categories),
        BarStacking::Clustered => Some(Vec::new()),
    }
}

/// Cumulative plotted values for a stacked or 100%-stacked line group (`ChartGroup::Lines` or
/// the line group of `ChartGroup::Combo`), indexed `[line_series][category]`. Unlike stacked
/// bars, stacked lines accumulate algebraically across series in series order, treating blank
/// points in any non-empty category as zero. Returns an empty `Vec` when the line group is
/// unstacked, or `None` when decimal arithmetic overflows.
pub(super) fn stacked_line_values(chart: &Columns) -> Option<Vec<Vec<Option<Decimal>>>> {
    if let ChartGroup::Lines {
        stacking,
        secondary: Some((start, sec_stack)),
        ..
    } = chart.group
    {
        if stacking == BarStacking::Clustered && sec_stack == BarStacking::Clustered {
            return Some(Vec::new());
        }
        let pri_slice = chart.series.get(..start).unwrap_or_default();
        let sec_slice = chart.series.get(start..).unwrap_or_default();
        let mut out = if stacking == BarStacking::Clustered {
            pri_slice.iter().map(|s| s.values.clone()).collect()
        } else {
            group_stacked_line_values(pri_slice, stacking, chart.categories)?
        };
        if sec_stack == BarStacking::Clustered {
            out.extend(sec_slice.iter().map(|s| s.values.clone()));
        } else {
            out.extend(group_stacked_line_values(
                sec_slice,
                sec_stack,
                chart.categories,
            )?);
        }
        return Some(out);
    }
    match chart.group.line_stacking() {
        Some(stacking) => {
            group_stacked_line_values(chart.line_series(), stacking, chart.categories)
        }
        None => Some(Vec::new()),
    }
}

/// The values at which the points of each series of `chart` stand, in the order of its series:
/// their own, or for a stacked series the sums or shares with the series before it. `None` when
/// decimal arithmetic overflows.
pub(super) fn plotted_values(chart: &Columns) -> Option<Vec<Vec<Option<Decimal>>>> {
    let own = |series: &[Series]| series.iter().map(|one| one.values.clone()).collect();
    let mut plotted: Vec<Vec<Option<Decimal>>> = match BarSpans::of(chart)? {
        BarSpans::Clustered => own(chart.bar_series()),
        BarSpans::Stacked(segments) => (segments.0.iter())
            .map(|row| row.iter().map(|span| span.map(|(_, to)| to)).collect())
            .collect(),
    };
    let stacked = stacked_line_values(chart)?;
    plotted.extend(if stacked.is_empty() {
        own(chart.line_series())
    } else {
        stacked
    });
    Some(plotted)
}

/// Algebraic cumulative sums for a `stacked` line group.
fn sum_line_values(lines: &[Series], categories: usize) -> Option<Vec<Vec<Option<Decimal>>>> {
    let mut out = vec![vec![None; categories]; lines.len()];
    for category in 0..categories {
        if lines
            .iter()
            .all(|s| s.values.get(category).copied().flatten().is_none())
        {
            continue;
        }
        let mut acc = ZERO;
        for (series, row) in lines.iter().zip(&mut out) {
            if category >= series.values.len() {
                continue;
            }
            if let Some(value) = series.values.get(category).copied().flatten() {
                acc = sum(acc, value)?;
            }
            if let Some(slot) = row.get_mut(category) {
                *slot = Some(acc);
            }
        }
    }
    Some(out)
}

/// Algebraic cumulative shares for a `percentStacked` line group.
fn percent_line_values(lines: &[Series], categories: usize) -> Option<Vec<Vec<Option<Decimal>>>> {
    let mut out = vec![vec![None; categories]; lines.len()];
    for category in 0..categories {
        let ScaledCategory::Values(scaled, total) = scale_percent_category(lines, category)? else {
            continue;
        };
        accumulate_percent_category(lines, &scaled, total, category, &mut out)?;
    }
    Some(out)
}

/// Writes cumulative percentage-stacked values for one `category` across `lines` into `out`,
/// stopping each shorter series at its own length.
fn accumulate_percent_category(
    lines: &[Series],
    scaled: &[Option<i128>],
    total: i128,
    category: usize,
    out: &mut [Vec<Option<Decimal>>],
) -> Option<()> {
    let mut acc = 0_i128;
    for ((series, &value), row) in lines.iter().zip(scaled).zip(out) {
        if category >= series.values.len() {
            continue;
        }
        if let Some(v) = value {
            acc = acc.checked_add(v)?;
        }
        let plotted = if total == 0 {
            ZERO
        } else {
            share_decimal(acc, total)?
        };
        if let Some(slot) = row.get_mut(category) {
            *slot = Some(plotted);
        }
    }
    Some(())
}

/// `acc / total` as a normalized [`Decimal`] rounded half away from zero to nine decimal places.
fn share_decimal(acc: i128, total: i128) -> Option<Decimal> {
    let scaled = acc.checked_mul(SHARE_SCALE)?;
    let half = total / 2;
    let rounded = if scaled >= 0 {
        scaled.checked_add(half)? / total
    } else {
        scaled.checked_sub(half)? / total
    };
    Some(
        Decimal {
            digits: i64::try_from(rounded).ok()?,
            exponent: SHARE_EXPONENT,
        }
        .normalized(),
    )
}

/// Resolved axis, plot, legend-twin, crossing, left-label anchor, and wrapped category lines for
/// a horizontal bar chart.
struct HorizontalGeometry {
    axis: ValueAxis,
    plot: Edges<Length>,
    twin: Edges<Length>,
    crossing: Length,
    label_anchor: Length,
    category_rows: Vec<WrappedLines>,
    category_cap: Option<Length>,
}

impl Layout<'_> {
    /// The items of a chart of clustered horizontal bars with the gap and overlap
    /// `(gap, overlap)` in its frame `frame`, and which of its text they hold, as
    /// [`Self::columns`] gives them for a column chart. Under an automatic layout, the value axis
    /// takes at most the units of [`x_units`] for the frame's width and the advance of the labels'
    /// zero; the plot area is the twin's ([`Self::label_plot`]) with the widest category label in
    /// the place of the widest value label, ending half the width of the last value label left of
    /// the twin's right edge (or at the twin's right edge when the value axis is deleted). Under
    /// a manual `inner` layout, the plot area is `layout_edges(frame, layout.edges)` verbatim,
    /// the value axis takes at most [`x_units_in_span`] for that box's width, and a right legend
    /// stays beside the automatic plot area's right edge. `None` when a step gives no place, for
    /// an axis that the category axis crosses above its lowest value, or for an `outer`/other
    /// manual layout.
    pub(super) fn horizontal_bars(
        &mut self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let HorizontalGeometry {
            axis,
            plot,
            twin,
            crossing,
            label_anchor,
            category_rows,
            category_cap,
        } = self.horizontal_geometry(chart, frame)?;
        let right = BarDirection::Right;
        let mut items = self.plot_area_fill(chart, plot);
        items.extend(self.minor_gridlines(chart, (&axis, right), plot));
        items.extend(self.gridlines(chart, (&axis, right), plot));
        items.extend(self.category_gridlines(chart, right, plot));
        items.extend(self.plot_area_border(chart, plot));
        items.extend(self.bars(chart, (gap, overlap), (&axis, right), (plot, crossing)));
        items.extend(self.bar_error_bars(chart, (gap, overlap), (&axis, right), plot));
        items.extend(self.value_axis(chart, (&axis, right), plot));
        items.extend(self.chart_upright(&chart.axis, (plot.top, plot.bottom), crossing));
        items.extend(self.category_ticks(chart, (plot, right), crossing));
        let trends = TrendAxes {
            value: &axis,
            secondary: None,
            across: Across::Bands,
            direction: right,
            plot,
        };
        items.extend(self.trendlines(chart, trends));
        let context = self.context;
        let data_labels = decisions::chart_data_labels(&context.quirks, || {
            self.data_labels(chart, (gap, overlap), (&axis, right), (plot, frame))
        });
        let all_data_labels = holds_all_data_labels(chart, data_labels.is_some());
        items.extend(data_labels.into_iter().flatten());
        let (labels, all_trendline_labels) = self.trendline_labels(chart, trends, frame);
        items.extend(labels);
        let axes_and_legend = self.bar_texts(
            chart,
            (&axis, plot, twin, label_anchor),
            (&category_rows, category_cap),
            frame,
            &mut items,
        );
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels: all_data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
                extras: LeftOutExtras {
                    trendline_labels: !all_trendline_labels,
                    ..LeftOutExtras::default()
                },
            },
        ))
    }

    /// Resolves the manual `inner` box (if any) and horizontal value axis for `chart` in `frame`.
    fn horizontal_axis(
        &mut self,
        chart: &Columns,
        props: &crate::props::RunProps,
        frame: Edges<Length>,
    ) -> Option<(Option<Edges<Length>>, ValueAxis)> {
        let manual_inner = match chart.plot_place {
            PlotPlace::Automatic => None,
            PlotPlace::Manual(layout) if layout.inner => Some(layout_edges(frame, layout.edges)?),
            PlotPlace::Manual(_) | PlotPlace::Other => return None,
        };
        let zero = self.chart_text(props, "0")?.width();
        let most = match manual_inner {
            Some(plot) => x_units_in_span(plot.right - plot.left, zero),
            None => x_units(frame.right - frame.left, zero),
        };
        let axis = ValueAxis::for_chart(chart, most)?;
        if axis.crossing == axis.high
            && !chart.axis_forms.low_labels
            && !chart.axis_forms.category_hidden
        {
            return None;
        }
        Some((manual_inner, axis))
    }

    /// Resolves the value axis, `(plot, twin)`, category-axis crossing, left category-label
    /// anchor, and wrapped left category lines for a horizontal bar chart (automatic or manual
    /// `inner`), or `None` when unsupported or without room.
    fn horizontal_geometry(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<HorizontalGeometry> {
        let props = chart_props(chart, chart.value_label_size);
        let (manual_inner, axis) = self.horizontal_axis(chart, &props, frame)?;
        let labels_at_left = !chart.axis_forms.category_hidden
            && (axis.crossing == axis.low || chart.axis_forms.low_labels);
        let (widest, category_rows, category_cap) =
            self.horizontal_categories(chart, manual_inner, labels_at_left, frame)?;
        let (plot, twin) = match manual_inner {
            Some(plot) => self.manual_horizontal_plot(chart, plot, frame)?,
            None => self.horizontal_plot(chart, &axis, &props, (widest, labels_at_left), frame)?,
        };
        let crossing = self.place(&axis, BarDirection::Right.values(plot), axis.crossing)?;
        let label_anchor = self.horizontal_label_anchor(
            chart,
            (plot.left, crossing, widest, labels_at_left),
            frame.left,
        )?;
        Some(HorizontalGeometry {
            axis,
            plot,
            twin,
            crossing,
            label_anchor,
            category_rows,
            category_cap,
        })
    }

    /// Resolves `(widest_line, wrapped_rows, wrap_cap)` for horizontal bar category labels.
    /// Left-edge labels wrap at spaces and after hyphens to [`Self::horizontal_label_cap`];
    /// interior labels stay unwrapped on one line.
    pub(super) fn horizontal_categories(
        &mut self,
        chart: &Columns,
        manual_inner: Option<Edges<Length>>,
        labels_at_left: bool,
        frame: Edges<Length>,
    ) -> Option<(Length, Vec<WrappedLines>, Option<Length>)> {
        if chart.axis_forms.category_hidden {
            return Some((Length::ZERO, Vec::new(), None));
        }
        let names = chart.category_names.as_ref()?;
        if names.iter().all(String::is_empty) {
            return None;
        }
        let props = category_props(chart, chart.label_size);
        if !labels_at_left {
            let widest = self.widest_category(chart)?;
            let mut rows = Vec::with_capacity(names.len());
            for name in names {
                if name.is_empty() {
                    rows.push(WrappedLines::default());
                } else {
                    let line_w = self.chart_text(&props, name)?.width();
                    rows.push(WrappedLines {
                        lines: vec![name.clone()],
                        widest: line_w,
                    });
                }
            }
            return Some((widest, rows, None));
        }
        let cap = self.horizontal_label_cap(chart, manual_inner, frame)?;
        let mut widest = Length::ZERO;
        let mut rows = Vec::with_capacity(names.len());
        for name in names {
            let WrapOutcome::Lines(wrapped) =
                wrap_text(name, cap, WrapRules::LEFT_CATEGORY, |text| {
                    self.chart_text(&props, text).map(|shaped| shaped.width())
                })?
            else {
                return None;
            };
            widest = widest.max(wrapped.widest);
            rows.push(wrapped);
        }
        Some((widest, rows, Some(cap)))
    }

    /// Maximum line width Word allows for left-edge horizontal bar category labels before
    /// wrapping: half of the frame width outside any side legend and left axis title less
    /// [`CHART_PLOT_RIGHT`] when the value axis is deleted (or [`CHART_LINES_LABEL_START`] and
    /// the label gap when the value axis is shown) under an automatic layout, or the room left
    /// of the plot box less the label gap under a manual `inner` layout.
    pub(super) fn horizontal_label_cap(
        &mut self,
        chart: &Columns,
        manual_inner: Option<Edges<Length>>,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let gap = lines.label_gap()?;
        let multi_extra = bar_multilevel_left_extra(chart, lines)?;
        let cap = if let Some(plot) = manual_inner {
            plot.left - frame.left - gap - multi_extra
        } else {
            let side_legend = if chart.legend_overlay {
                Length::ZERO
            } else {
                match chart.legend {
                    Some(LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight) => {
                        let legend = self.legend_lines(chart)?;
                        self.side_legend(chart, legend)?
                    }
                    _ => Length::ZERO,
                }
            };
            let (left_title, _) = self.axis_title_rooms(chart)?;
            let half = (frame.right - frame.left - side_legend - left_title).div_toward_zero(2);
            let inset = if chart.axis_forms.value_labels.absent() {
                CHART_PLOT_RIGHT
            } else {
                CHART_LINES_LABEL_START + gap
            };
            half - inset - multi_extra
        };
        (cap > Length::ZERO).then_some(cap)
    }

    /// Validates a manual `inner` horizontal plot box and computes the `twin` box beside which a
    /// right legend stands (the automatic right edge, not the manual box's right edge).
    pub(super) fn manual_horizontal_plot(
        &mut self,
        chart: &Columns,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<(Edges<Length>, Edges<Length>)> {
        if plot.right <= plot.left || plot.bottom <= plot.top {
            return None;
        }
        let mut twin = plot;
        if !chart.legend_overlay
            && matches!(
                chart.legend,
                Some(LegendPlace::Right | LegendPlace::TopRight)
            )
        {
            let legend = self.legend_lines(chart)?;
            twin.right = frame.right - CHART_PLOT_RIGHT - self.side_legend(chart, legend)?;
        }
        Some((plot, twin))
    }

    /// Additional top room for a horizontal bar chart's value labels when `<c:catAx>` reverses
    /// order (`maxMin`), moving the value-label band from the bottom edge to the top edge.
    fn top_value_label_room(&mut self, chart: &Columns) -> Option<Length> {
        if chart.axis_forms.value_labels.absent() || !chart.axis_forms.is_reversed() {
            return Some(Length::ZERO);
        }
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        Some(self.below_base(chart)? - (lines.legend_room()? + sides.untitled_edge()))
    }

    /// Trims `plot.left`/`plot.right` so the first and last horizontal value labels stay inside
    /// `frame` when the value axis is shown.
    fn trim_horizontal_value_overhang(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        props: &crate::props::RunProps,
        labels_at_left: bool,
        mut plot: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if chart.axis_forms.value_labels.absent() {
            return Some(plot);
        }
        let format = chart.value_format.as_ref()?;
        if !labels_at_left {
            let (first, _) = self.written_text(props, (format, axis.label(0)?))?;
            plot.left += first.room().div_toward_zero(2);
        }
        let (last, _) = self.written_text(props, (format, axis.label(axis.steps)?))?;
        plot.right -= last.room().div_toward_zero(2);
        Some(plot)
    }

    /// Computes `(plot, twin)` for horizontal bars, adjusting `plot.right` for the last value
    /// label and `plot.left` for the first value label when category labels stand inside the plot.
    pub(super) fn horizontal_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        props: &crate::props::RunProps,
        (widest, labels_at_left): (Length, bool),
        frame: Edges<Length>,
    ) -> Option<(Edges<Length>, Edges<Length>)> {
        let deleted = chart.axis_forms.value_labels.absent();
        let multi_extra = if labels_at_left {
            let lines = self.label_lines(chart)?;
            bar_multilevel_left_extra(chart, lines)?
        } else {
            Length::ZERO
        };
        let mut twin = self.label_plot(
            chart,
            (labels_at_left.then_some(widest + multi_extra), None),
            (
                !deleted && !chart.axis_forms.is_reversed(),
                super::BelowLines::Drawn,
            ),
            frame,
        )?;
        twin.top += self.top_value_label_room(chart)?;
        let plot = self.trim_horizontal_value_overhang(chart, axis, props, labels_at_left, twin)?;
        (plot.right > plot.left && plot.bottom > plot.top).then_some((plot, twin))
    }

    /// The horizontal anchor for left-side category labels (`plot.left` when labels stand at the
    /// left edge, else `crossing`), or `None` when shifted interior labels would clip past the
    /// frame's left margin.
    fn horizontal_label_anchor(
        &mut self,
        chart: &Columns,
        (plot_left, crossing, widest, labels_at_left): (Length, Length, Length, bool),
        frame_left: Length,
    ) -> Option<Length> {
        if labels_at_left || chart.axis_forms.category_hidden {
            return Some(plot_left);
        }
        let gap = self.label_lines(chart)?.label_gap()?;
        (crossing - gap - widest >= frame_left + CHART_LINES_LABEL_START).then_some(crossing)
    }

    /// The width of the widest category label at the label size, or `None` when no category
    /// has a name.
    pub(super) fn widest_category(&mut self, chart: &Columns) -> Option<Length> {
        let props = category_props(chart, chart.label_size);
        let names = chart.category_names.as_ref()?;
        if names.iter().all(String::is_empty) {
            return None;
        }
        names.iter().map(|name| self.text_width(&props, name)).max()
    }

    /// The text of a chart of horizontal bars in `plot`: the value labels across the bottom
    /// as a scatter chart's x labels ([`Self::x_labels`]) unless the value axis is deleted, the category labels at the left
    /// ([`Self::left_category_labels`]), the title, and the legend at its place beside the
    /// twin's plot area `twin`, whose right edge the last value label does not move; added to
    /// `items`; and whether they are all of the chart's text.
    fn bar_texts(
        &mut self,
        chart: &Columns,
        (axis, plot, twin, crossing): (&ValueAxis, Edges<Length>, Edges<Length>, Length),
        (category_rows, category_cap): (&[WrappedLines], Option<Length>),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        // A deleted value axis draws no labels.
        let values = if chart.axis_forms.value_labels.absent() {
            Some(Vec::new())
        } else {
            chart.value_format.as_ref().and_then(|format| {
                let props = chart_props(chart, chart.value_label_size);
                let color = self.label_color(chart.value_label_fill.as_ref());
                let above = chart.axis_forms.is_reversed();
                let anchor = if above { plot.top } else { plot.bottom };
                self.x_labels(
                    (axis, format, &props, color),
                    (plot, anchor, above),
                    value_lines,
                )
            })
        };
        let categories = if chart.axis_forms.category_hidden {
            Some(Vec::new())
        } else {
            self.left_category_labels(
                chart,
                (plot, crossing),
                (category_rows, category_cap),
                lines,
            )
        };
        let all = values.is_some() && categories.is_some();
        items.extend(values.into_iter().flatten());
        items.extend(categories.into_iter().flatten());
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let axis_titles = self
            .axis_title_items(chart, (axis, plot), frame)
            .map(|titles| items.extend(titles));
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && axis_titles.is_some() && legend.is_some()
    }

    /// One label (or wrapped stack of lines) for each drawn category (`index % skip == 0` with a
    /// name), in its band from the bottom up: its widest line ends at the labels' gap before
    /// `crossing`, narrower wrapped lines of that category center horizontally inside its widest
    /// line, and the lines' baselines step by `lines.line` centered vertically on
    /// `middle + lines.value_baseline()`. When dense categories exceed the plot height, draws
    /// every `skip`-th category (`horizontal_category_skip`) and truncates wrapped stacks taller
    /// than their skipped band (`max_lines`) with an ellipsis; `None` when the plot height cannot
    /// fit even a single label line.
    pub(super) fn left_category_labels(
        &mut self,
        chart: &Columns,
        (plot, crossing): (Edges<Length>, Length),
        (category_rows, category_cap): (&[WrappedLines], Option<Length>),
        lines: LabelLines,
    ) -> Option<Vec<Item>> {
        if category_rows.is_empty() {
            return None;
        }
        let (gap, down) = (lines.label_gap()?, lines.value_baseline()?);
        let count = i64::try_from(category_rows.len()).ok()?.max(1);
        let span = plot.bottom - plot.top;
        let skip = horizontal_category_skip(chart, category_rows, span, lines.line)?;
        let max_lines = horizontal_category_max_lines(span, count, skip, lines.line)?;
        let end = crossing - gap;
        let color = self.label_color(chart.category_label_fill.as_ref());
        let mut items = Vec::with_capacity(category_rows.len());
        for (idx, rows) in category_rows.iter().enumerate().step_by(skip) {
            if rows.lines.is_empty() {
                continue;
            }
            self.push_left_category_entry(
                chart,
                (idx, rows, max_lines, category_cap),
                (plot, span, count, down),
                (end, lines.line, color),
                &mut items,
            )?;
        }
        self.paint_bar_outer_category_levels(
            chart,
            category_rows,
            (plot, crossing),
            (color, lines),
            &mut items,
        )?;
        Some(items)
    }

    /// Truncates `rows` when taller than `max_lines` and paints one horizontal bar category label.
    fn push_left_category_entry(
        &mut self,
        chart: &Columns,
        (idx, rows, max_lines, category_cap): (usize, &WrappedLines, usize, Option<Length>),
        (plot, span, count, down): (Edges<Length>, Length, i64, Length),
        (end, line, color): (Length, Length, f_office_paint::Rgb),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let index = i64::try_from(idx).ok()?;
        let rise = span
            .checked_mul(index.checked_mul(2)?.checked_add(1)?)?
            .div_toward_zero(count.checked_mul(2)?);
        let center_baseline = if chart.axis_forms.is_reversed() {
            plot.top + rise + down
        } else {
            plot.bottom - rise + down
        };
        let drawn = self.truncate_left_category(chart, rows, max_lines, category_cap)?;
        self.push_left_category_stack(chart, &drawn, (end, center_baseline, line, color), items)
    }

    /// Truncates `rows` to at most `max_lines` with a trailing ellipsis when wrapped left-edge
    /// lines exceed their skipped vertical band, borrowing `rows` unchanged otherwise.
    fn truncate_left_category<'a>(
        &mut self,
        chart: &Columns,
        rows: &'a WrappedLines,
        max_lines: usize,
        category_cap: Option<Length>,
    ) -> Option<Cow<'a, WrappedLines>> {
        let Some(cap) = category_cap.filter(|_| rows.lines.len() > max_lines) else {
            return Some(Cow::Borrowed(rows));
        };
        let props = category_props(chart, chart.label_size);
        let mut truncated = rows.clone();
        truncate_with_ellipsis(&mut truncated, max_lines, cap, |text| {
            self.chart_text(&props, text).map(|shaped| shaped.width())
        })?;
        Some(Cow::Owned(truncated))
    }

    /// Paints outer rotated (`-90°`) category levels and horizontal divider lines to the left of
    /// a horizontal bar chart's inner category labels.
    fn paint_bar_outer_category_levels(
        &mut self,
        chart: &Columns,
        category_rows: &[WrappedLines],
        (plot, crossing): (Edges<Length>, Length),
        (color, lines): (f_office_paint::Rgb, LabelLines),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let Some(levels) = &chart.category_levels else {
            return Some(());
        };
        if levels.flattened || levels.levels.len() < 2 {
            return Some(());
        }
        let widest_inner = category_rows
            .iter()
            .map(|r| r.widest)
            .max()
            .unwrap_or(Length::ZERO);
        let inner_w = widest_inner + lines.label_gap()? + CHART_MULTI_LEVEL_PAD;
        let outer_w = bar_multilevel_outer_width(lines)?;
        self.paint_bar_outer_level_labels(
            chart,
            levels,
            (plot, crossing, inner_w, outer_w),
            (color, lines),
            items,
        )?;
        self.paint_bar_outer_dividers(chart, levels, (plot, crossing, inner_w, outer_w), items)
    }

    /// Paints the upward-turned (`-90°`) outer level spans for a horizontal bar chart.
    fn paint_bar_outer_level_labels(
        &mut self,
        chart: &Columns,
        levels: &CategoryLevels,
        (plot, crossing, inner_w, outer_w): (Edges<Length>, Length, Length, Length),
        (color, lines): (f_office_paint::Rgb, LabelLines),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let count = chart.categories;
        let count_i64 = i64::try_from(count).ok()?.max(1);
        let span = plot.bottom - plot.top;
        let props = category_props(chart, chart.label_size);
        for level in 1..levels.levels.len() {
            let level_i64 = i64::try_from(level).ok()?;
            let x_left = crossing - inner_w - outer_w.checked_mul(level_i64)?;
            let baseline_x = x_left + CHART_MULTI_LEVEL_PAD + lines.top;
            for (start, end, text) in levels.spans(level, count) {
                let start_i64 = i64::try_from(start).ok()?;
                let end_i64 = i64::try_from(end).ok()?;
                let y_mid = plot.bottom
                    - span
                        .checked_mul(start_i64 + end_i64)?
                        .div_toward_zero(count_i64 * 2);
                let shaped = self.chart_text(&props, text)?;
                let start_y = y_mid + shaped.width().div_toward_zero(2);
                shaped.push_turned_items(
                    (baseline_x, start_y),
                    (UPWARD, color),
                    |reached| Some((Length::ZERO, -reached)),
                    items,
                )?;
            }
        }
        Some(())
    }

    /// Paints the horizontal divider strokes between outer category groups for a horizontal bar
    /// chart.
    fn paint_bar_outer_dividers(
        &mut self,
        chart: &Columns,
        levels: &CategoryLevels,
        (plot, crossing, inner_w, outer_w): (Edges<Length>, Length, Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let count = chart.categories;
        let count_i64 = i64::try_from(count).ok()?.max(1);
        let span = plot.bottom - plot.top;
        for edge in 0..=count {
            let Some(depth) = levels.boundary_depth(edge, count) else {
                continue;
            };
            let edge_i64 = i64::try_from(edge).ok()?;
            let depth_i64 = i64::try_from(depth).ok()?;
            let y = plot.bottom - span.checked_mul(edge_i64)?.div_toward_zero(count_i64);
            let x_left = crossing - inner_w - outer_w.checked_mul(depth_i64)?;
            items.extend(self.chart_rule(&chart.axis, (x_left, crossing), y));
        }
        Some(())
    }

    /// Emits the stacked wrapped lines of one left category label into `items`, with the widest
    /// line ending at `end`, narrower lines centered inside it, and baselines stepping by `step`
    /// centered vertically on `center_baseline`.
    fn push_left_category_stack(
        &mut self,
        chart: &Columns,
        rows: &WrappedLines,
        (end, center_baseline, step, color): (Length, Length, Length, f_office_paint::Rgb),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let row_count = i64::try_from(rows.lines.len()).ok()?;
        let first_baseline = center_baseline - step.checked_mul(row_count - 1)?.div_toward_zero(2);
        let widest_row = rows.widest;
        for (row, text) in (0_i64..).zip(&rows.lines) {
            let baseline = first_baseline + step.checked_mul(row)?;
            items.extend(self.chart_label(chart, text, color, |width| {
                let aligned = width.min(widest_row);
                Some((
                    end - widest_row + (widest_row - aligned).div_toward_zero(2),
                    baseline,
                ))
            })?);
        }
        Some(())
    }
}

/// Category label skip stride (`>= 1`) for a horizontal bar chart of height `span` with label
/// win line `line`. Honors explicit `<c:tickLblSkip>` when set; otherwise picks the smallest
/// stride `k >= 1` whose drawn non-empty categories fit within `span` (`drawn * line <= span`),
/// returning `None` when `span < line`.
fn horizontal_category_skip(
    chart: &Columns,
    category_rows: &[WrappedLines],
    span: Length,
    line: Length,
) -> Option<usize> {
    if let Some(explicit) = chart
        .axis_forms
        .category_label_skip
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n >= 1)
    {
        return Some(explicit);
    }
    if line <= Length::ZERO || span < line {
        return None;
    }
    let max_labels = usize::try_from(span.units() / line.units()).ok()?;
    for step in 1..=category_rows.len() {
        let drawn = category_rows
            .iter()
            .step_by(step)
            .filter(|rows| !rows.lines.is_empty())
            .count();
        if drawn <= max_labels {
            return Some(step);
        }
    }
    Some(category_rows.len().max(1))
}

/// Maximum stacked lines allowed for one drawn horizontal bar category label inside its skipped
/// vertical band (`floor(span * skip / (count * line))`, at least `1`).
fn horizontal_category_max_lines(
    span: Length,
    count: i64,
    skip: usize,
    line: Length,
) -> Option<usize> {
    let denom = count.checked_mul(line.units())?;
    if denom <= 0 {
        return None;
    }
    let step = i64::try_from(skip).ok()?;
    let lines = span.units().checked_mul(step)? / denom;
    Some(usize::try_from(lines).ok().unwrap_or(1).max(1))
}

/// Width of one outer rotated category tier to the left of a horizontal bar chart:
/// `win_line + label_gap + CHART_MULTI_LEVEL_PAD` (`0.75 pt`).
fn bar_multilevel_outer_width(lines: LabelLines) -> Option<Length> {
    Some(lines.line + lines.label_gap()? + CHART_MULTI_LEVEL_PAD)
}

/// Extra left room beyond `widest_inner` reserved for outer multi-level category tiers on a
/// horizontal bar chart (`(L - 1) * outer_w - CHART_MULTI_LEVEL_PAD`, or zero for single-level or
/// flattened labels).
fn bar_multilevel_left_extra(chart: &Columns, lines: LabelLines) -> Option<Length> {
    let Some(levels) = &chart.category_levels else {
        return Some(Length::ZERO);
    };
    if levels.flattened || levels.levels.len() < 2 {
        return Some(Length::ZERO);
    }
    let outer_w = bar_multilevel_outer_width(lines)?;
    let extra_tiers = i64::try_from(levels.levels.len() - 1).ok()?;
    Some(outer_w.checked_mul(extra_tiers)? - CHART_MULTI_LEVEL_PAD)
}

/// Whether a stacked or 100%-stacked line or 3-D column chart reverses its legend entries to
/// match the top-down stacking order in a vertical side legend (`LegendPlace::Left`, `Right`, or
/// `TopRight`).
pub(super) const fn reverses_line_legend(chart: &Columns) -> bool {
    matches!(
        chart.group,
        ChartGroup::Lines {
            stacking: BarStacking::Stacked | BarStacking::PercentStacked,
            ..
        } | ChartGroup::Columns3D {
            horizontal: false,
            stacking: BarStacking::Stacked | BarStacking::PercentStacked,
            ..
        }
    ) && matches!(
        chart.legend,
        Some(LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight)
    )
}

/// The series in the order of the legend's entries: the reverse order for a chart of clustered
/// horizontal bars (whose first series stands lowest in each band) and for a stacked line chart
/// with a side legend (whose last series stands highest), and their forward order for every other
/// chart.
pub(super) fn legend_order(chart: &Columns) -> Vec<&Series> {
    if reverses_line_legend(chart) {
        return chart.series.iter().rev().collect();
    }
    match chart.group {
        // quirk: ChartHorizontalBars::Turned (src/quirks.rs)
        ChartGroup::Bars {
            stacking: BarStacking::Clustered,
            ..
        }
        | ChartGroup::Columns3D {
            horizontal: true,
            stacking: BarStacking::Clustered,
            ..
        } if !chart.axis_forms.is_reversed() => chart.series.iter().rev().collect(),
        ChartGroup::Bars { .. }
        | ChartGroup::Columns { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Lines { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Combo { .. } => chart.series.iter().collect(),
    }
}
