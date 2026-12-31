//! Layout and painting of chart error bars (`<c:errBars>`) on 2-D Cartesian charts (`Columns`,
//! `Bars`, `Lines`, `Combo`, `Scatter`), computed in exact integer [`Decimal`] arithmetic.

use std::ops::Range;

use f_office_drawingml::shape::ShapeLook;
use f_office_paint::stroke::StrokeCap;
use f_office_paint::{Group, Item, Point};
use f_office_units::scale::PERCENT;
use f_office_units::{Edges, Length};

use super::bars::{SHARE_EXPONENT, SHARE_SCALE, plotted_values};
use super::{
    Across, BarDirection, Clusters, Layout, ValueAxis, ZERO, decimal_top_power, line_axis_for,
    negated, path, scale_decimal_to, sum, within_digits,
};
use crate::chart::{ChartGroup, Columns, Decimal, ErrorBarType, ErrorBarValue, ErrorBars};
use crate::layout::decisions;
use crate::params::CHART_ERROR_BAR_CAP_HALF;

/// Plotted extent of one point's error bar in value-axis units.
#[derive(Clone, Copy)]
struct ErrorSpan {
    /// The value from which the stem runs both ways.
    center: Decimal,
    low: Decimal,
    high: Decimal,
    cap_low: bool,
    cap_high: bool,
}

/// Sample statistics of a series' non-blank values: `(mean, sample_sd, sample_std_err)`.
#[derive(Clone, Copy)]
struct SeriesStats {
    mean: Decimal,
    sd: Decimal,
    std_err: Decimal,
}

fn decimal_from_i128(digits: i128, exponent: i32) -> Option<Decimal> {
    let (digits, exponent) = within_digits(digits, exponent)?;
    Some(Decimal { digits, exponent }.normalized())
}

fn abs_decimal(d: Decimal) -> Option<Decimal> {
    Some(Decimal {
        digits: d.digits.checked_abs()?,
        exponent: d.exponent,
    })
}

fn mul_decimal(a: Decimal, b: Decimal) -> Option<Decimal> {
    let digits = i128::from(a.digits).checked_mul(i128::from(b.digits))?;
    let exponent = a.exponent.checked_add(b.exponent)?;
    decimal_from_i128(digits, exponent)
}

fn scaled_sqrt(sum_sq: u128, denom: u128, scale_sq: u128, exponent: i32) -> Option<Decimal> {
    let radicand = match sum_sq.checked_mul(scale_sq) {
        Some(num) => num / denom,
        None => (sum_sq / denom).checked_mul(scale_sq)?,
    };
    let root = i128::try_from(radicand.isqrt()).ok()?;
    decimal_from_i128(root, exponent)
}

/// The values of a series that its error bars take: those of its points, of which a percentage
/// counts, and those at which the points stand, the sums of a stacked series.
#[derive(Clone, Copy)]
struct BarValues<'a> {
    own: &'a [Option<Decimal>],
    plotted: &'a [Option<Decimal>],
}

/// Scales all non-blank `values` of a series to a common exponent `low`, returning `(low, scaled)`
/// when at least 2 points exist.
fn scaled_series_values(values: &[Option<Decimal>]) -> Option<(i32, Vec<i128>)> {
    let vals: Vec<Decimal> = values.iter().copied().flatten().collect();
    if vals.len() < 2 {
        return None;
    }
    let min_exp = vals.iter().map(|d| d.exponent).min()?;
    let max_top = vals
        .iter()
        .filter(|d| d.digits != 0)
        .map(|&d| decimal_top_power(d))
        .max();
    let low = max_top.map_or(min_exp, |top| {
        min_exp.max(top.saturating_sub(-SHARE_EXPONENT))
    });
    let xs = vals
        .iter()
        .map(|&d| scale_decimal_to(d, low))
        .collect::<Option<Vec<_>>>()?;
    Some((low, xs))
}

fn rounded_mean(sum_x: i128, count: i128, out_exp: i32) -> Option<Decimal> {
    let half = count / 2;
    let scaled_sum = sum_x.checked_mul(SHARE_SCALE)?;
    let mean_digits = if scaled_sum >= 0 {
        scaled_sum.checked_add(half)? / count
    } else {
        scaled_sum.checked_sub(half)? / count
    };
    decimal_from_i128(mean_digits, out_exp)
}

/// Computes `(mean, sample_sd, sample_std_err)` of a series' non-blank `values` using `n - 1`
/// sample variance and integer `u128::isqrt`; `None` when fewer than 2 non-blank points exist.
fn series_stats(values: &[Option<Decimal>]) -> Option<SeriesStats> {
    let (low, xs) = scaled_series_values(values)?;
    let n_i = i128::try_from(xs.len()).ok()?;
    let n_u = u128::try_from(xs.len()).ok()?;
    let sum_x = xs.iter().try_fold(0_i128, |a, &x| a.checked_add(x))?;
    let out_exp = low.checked_add(SHARE_EXPONENT)?;
    let sum_sq = xs.iter().try_fold(0_u128, |acc, &x| {
        let dev = n_i.checked_mul(x)?.checked_sub(sum_x)?.unsigned_abs();
        acc.checked_add(dev.checked_mul(dev)?)
    })?;
    let variance_div = n_u.checked_mul(n_u)?.checked_mul(n_u - 1)?;
    let std_err_div = variance_div.checked_mul(n_u)?;
    let scale_u = u128::try_from(SHARE_SCALE).ok()?;
    let scale_sq = scale_u.checked_mul(scale_u)?;
    Some(SeriesStats {
        mean: rounded_mean(sum_x, n_i, out_exp)?,
        sd: scaled_sqrt(sum_sq, variance_div, scale_sq, out_exp)?,
        std_err: scaled_sqrt(sum_sq, std_err_div, scale_sq, out_exp)?,
    })
}

/// Computes per-point [`ErrorSpan`] values for the points of a series at `values` under `eb`,
/// indexed by point.
fn series_spans(values: BarValues<'_>, eb: &ErrorBars) -> Vec<Option<ErrorSpan>> {
    let stats = match eb.value {
        ErrorBarValue::StdErr | ErrorBarValue::StdDev(_) => series_stats(values.plotted),
        _ => None,
    };
    (values.own.iter().zip(values.plotted))
        .enumerate()
        .map(|(idx, (own, plotted))| {
            point_span((*own.as_ref()?, *plotted.as_ref()?), idx, eb, stats)
        })
        .collect()
}

fn raw_offsets(
    (own, value): (Decimal, Decimal),
    idx: usize,
    eb: &ErrorBars,
    stats: Option<SeriesStats>,
) -> Option<(Decimal, Decimal, Decimal)> {
    match &eb.value {
        ErrorBarValue::Fixed(v) => {
            let d = abs_decimal(*v)?;
            Some((value, d, d))
        }
        ErrorBarValue::Percentage(p) => {
            let prod = mul_decimal(abs_decimal(own)?, abs_decimal(*p)?)?;
            let pct_exp = i32::try_from(PERCENT.ilog10()).ok()?;
            let d = Decimal {
                digits: prod.digits,
                exponent: prod.exponent.checked_sub(pct_exp)?,
            }
            .normalized();
            Some((value, d, d))
        }
        ErrorBarValue::StdErr => {
            let d = stats?.std_err;
            Some((value, d, d))
        }
        ErrorBarValue::StdDev(mult) => {
            let st = stats?;
            let d = mul_decimal(abs_decimal(*mult)?, st.sd)?;
            Some((st.mean, d, d))
        }
        ErrorBarValue::Custom { plus, minus } => {
            let side = |list: &[Option<Decimal>]| {
                list.get(idx)
                    .copied()
                    .flatten()
                    .and_then(abs_decimal)
                    .unwrap_or(ZERO)
            };
            Some((value, side(plus), side(minus)))
        }
    }
}

fn point_span(
    value: (Decimal, Decimal),
    idx: usize,
    eb: &ErrorBars,
    stats: Option<SeriesStats>,
) -> Option<ErrorSpan> {
    let (center, plus, minus) = raw_offsets(value, idx, eb, stats)?;
    let (p, m, cap_high, cap_low) = match eb.bar_type {
        ErrorBarType::Both => (plus, minus, plus.digits > 0, minus.digits > 0),
        ErrorBarType::Plus => (plus, ZERO, plus.digits > 0, false),
        ErrorBarType::Minus => (ZERO, minus, false, minus.digits > 0),
    };
    if p.digits <= 0 && m.digits <= 0 {
        return None;
    }
    Some(ErrorSpan {
        center,
        low: sum(center, negated(m)?)?,
        high: sum(center, p)?,
        cap_low,
        cap_high,
    })
}

/// Returns all error-bar endpoint values (`low` and `high`) of the series `series` of `chart`, so
/// automatic [`ValueAxis`] scaling accommodates error-bar tips.
pub(super) fn error_bar_axis_values(chart: &Columns, series: &Range<usize>) -> Vec<Decimal> {
    if chart.series_error_bars.is_empty() {
        return Vec::new();
    }
    let plotted = plotted_values(chart).unwrap_or_default();
    let spans = (chart
        .series
        .iter()
        .zip(&plotted)
        .zip(&chart.series_error_bars))
    .enumerate();
    span_ends(
        spans
            .filter(|(index, _)| series.contains(index))
            .filter_map(|(_, ((one, plotted), eb))| {
                let values = BarValues {
                    own: &one.values,
                    plotted,
                };
                Some(series_spans(values, eb.as_ref()?))
            }),
    )
}

/// The x values of the points of the series `index` of a scatter chart `chart` that are not
/// blank.
fn x_points(chart: &Columns, index: usize) -> Vec<Option<Decimal>> {
    let ChartGroup::Scatter { x_values, .. } = &chart.group else {
        return Vec::new();
    };
    (x_values.get(index).into_iter().flatten())
        .zip(
            chart
                .series
                .get(index)
                .into_iter()
                .flat_map(|one| &one.values),
        )
        .map(|(&x, value)| value.map(|_| x))
        .collect()
}

/// The spans along the x axis of the error bars of the series `index` of a scatter chart `chart`.
fn x_spans(chart: &Columns, index: usize) -> Option<(&ErrorBars, Vec<Option<ErrorSpan>>)> {
    let eb = chart.x_error_bars.get(index)?.as_ref()?;
    let xs = x_points(chart, index);
    let values = BarValues {
        own: &xs,
        plotted: &xs,
    };
    Some((eb, series_spans(values, eb)))
}

/// Both ends of every error bar along the x axis of a scatter chart `chart`, for the axis'
/// automatic scale.
pub(super) fn x_error_bar_axis_values(chart: &Columns) -> Vec<Decimal> {
    let series = 0..chart.x_error_bars.len();
    span_ends(series.filter_map(|index| Some(x_spans(chart, index)?.1)))
}

/// Both ends of every one of `spans`.
fn span_ends(spans: impl Iterator<Item = Vec<Option<ErrorSpan>>>) -> Vec<Decimal> {
    spans
        .flatten()
        .flatten()
        .flat_map(|span| [span.low, span.high])
        .collect()
}

impl Layout<'_> {
    /// Emits error bars for the bar/column series of `chart`, painted after bars and before the
    /// category axis line.
    pub(super) fn bar_error_bars(
        &self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        if chart.series_error_bars.is_empty() {
            return Vec::new();
        }
        let Some(clusters) = Clusters::of(chart, (gap, overlap), direction.run(plot)) else {
            return Vec::new();
        };
        let reversed = chart.axis_forms.is_reversed();
        let plotted = plotted_values(chart).unwrap_or_default();
        let mut items = Vec::new();
        for (index, (one, plotted)) in chart.bar_series().iter().zip(&plotted).enumerate() {
            let Some(eb) = chart.series_error_bars.get(index).and_then(Option::as_ref) else {
                continue;
            };
            let Ok(series_i64) = i64::try_from(index) else {
                continue;
            };
            let values = BarValues {
                own: &one.values,
                plotted,
            };
            for (category, span) in (0_i64..).zip(series_spans(values, eb)) {
                let Some(span) = span else {
                    continue;
                };
                let Some(start) = clusters.start((category, series_i64)) else {
                    continue;
                };
                let (first, last) = direction.part_in(plot, start, clusters.thickness, reversed);
                let exact = first + (last - first).div_toward_zero(2);
                self.push_error_bar(
                    eb,
                    direction,
                    (self.device.snap(exact), exact),
                    (axis, plot),
                    span,
                    &mut items,
                );
            }
        }
        items
    }

    /// Emits error bars for the line series of `chart` (`Lines`, `Combo` or `Scatter`), painted
    /// after the category axis line and before the series lines and markers: of each series those
    /// along a scatter chart's x axis before those along the value axis.
    pub(super) fn line_error_bars(
        &self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        if chart.series_error_bars.is_empty() && chart.x_error_bars.is_empty() {
            return Vec::new();
        }
        let offset = match chart.group {
            ChartGroup::Combo { bar_count, .. } => bar_count,
            _ => 0,
        };
        let plotted = plotted_values(chart).unwrap_or_default();
        let mut items = Vec::new();
        for (local_idx, (one, plotted)) in
            (chart.line_series().iter().zip(plotted.iter().skip(offset))).enumerate()
        {
            if let Across::Values(x_axis, _) = across {
                self.x_error_bars(chart, (axis, &x_axis), (local_idx, plot), &mut items);
            }
            let Some(eb) = chart
                .series_error_bars
                .get(offset + local_idx)
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let series_axis = line_axis_for(chart, local_idx, axis, secondary);
            let values = BarValues {
                own: &one.values,
                plotted,
            };
            for (category, span) in (0_i64..).zip(series_spans(values, eb)) {
                let Some(span) = span else {
                    continue;
                };
                let Some(centers) = self.point_across(chart, across, plot, (local_idx, category))
                else {
                    continue;
                };
                self.push_error_bar(
                    eb,
                    BarDirection::Up,
                    centers,
                    (series_axis, plot),
                    span,
                    &mut items,
                );
            }
        }
        items
    }

    /// Emits the error bars along the x axis `x_axis` of the series `index` of a scatter chart.
    fn x_error_bars(
        &self,
        chart: &Columns,
        (axis, x_axis): (&ValueAxis, &ValueAxis),
        (index, plot): (usize, Edges<Length>),
        items: &mut Vec<Item>,
    ) {
        let Some((eb, spans)) = x_spans(chart, index) else {
            return;
        };
        let values = chart
            .series
            .get(index)
            .into_iter()
            .flat_map(|one| &one.values);
        for (value, span) in values.zip(spans) {
            let (Some(value), Some(span)) = (*value, span) else {
                continue;
            };
            let run = (plot.bottom, plot.top);
            let (Some(snapped), Some(exact)) = (
                self.place_unclamped(axis, run, value),
                axis.along_unclamped(run, value),
            ) else {
                continue;
            };
            let right = BarDirection::Right;
            self.push_error_bar(eb, right, (snapped, exact), (x_axis, plot), span, items);
        }
    }

    /// Paints one error bar's stem and active end caps into `items`, inside the clip of the plot
    /// area ([`Self::lines_clip`]) when it runs beyond it.
    fn push_error_bar(
        &self,
        eb: &ErrorBars,
        direction: BarDirection,
        (snapped_center, exact_center): (Length, Length),
        (axis, plot): (&ValueAxis, Edges<Length>),
        span: ErrorSpan,
        items: &mut Vec<Item>,
    ) {
        let val_span = direction.values(plot);
        let at = |value| axis.along_unclamped(val_span, value);
        let (Some(low), Some(center), Some(high)) = (at(span.low), at(span.center), at(span.high))
        else {
            return;
        };
        if low == high {
            return;
        }
        let cap = (
            exact_center - CHART_ERROR_BAR_CAP_HALF,
            exact_center + CHART_ERROR_BAR_CAP_HALF,
        );
        let mut strokes = Vec::new();
        if eb.look.has_dash() {
            // The dashes of both halves of the stem start at the point.
            let halves = [high, low].into_iter().filter(|&end| end != center);
            strokes.extend(halves.map(|end| (true, (center, end), snapped_center)));
        } else {
            strokes.push((true, (low.min(high), low.max(high)), snapped_center));
        }
        let caps = [(span.cap_low, low), (span.cap_high, high)];
        let drawn = caps.into_iter().filter(|&(drawn, _)| drawn && eb.end_cap);
        strokes.extend(drawn.map(|(_, end)| (false, cap, end)));
        let painted: Vec<Item> = strokes
            .into_iter()
            .flat_map(|(stem, ends, at)| {
                let upright = stem == matches!(direction, BarDirection::Up);
                self.error_bar_stroke(&eb.look, upright, ends, at)
            })
            .collect();
        let (first, last) = direction.value_ends(plot);
        let (from, to) = direction.run_ends(plot);
        let inside = [low, high].iter().all(|end| (first..=last).contains(end))
            && (from..=to).contains(&exact_center);
        if inside || painted.is_empty() {
            items.extend(painted);
        } else {
            items.push(Item::Group(Group::of_page(painted, self.lines_clip(plot))));
        }
    }

    /// One straight stroke of an error bar in `look` between `ends`, upright at the place `at`
    /// across or level at that place down.
    fn error_bar_stroke(
        &self,
        look: &ShapeLook,
        upright: bool,
        ends: (Length, Length),
        at: Length,
    ) -> Vec<Item> {
        if !look.has_dash() {
            return if upright {
                self.chart_upright(look, ends, at)
            } else {
                self.chart_rule(look, ends, at)
            };
        }
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, opacity, width)) = look.line(theme) else {
            return Vec::new();
        };
        let points = [ends.0, ends.1].map(|end| {
            if upright {
                Point { x: at, y: end }
            } else {
                Point { x: end, y: at }
            }
        });
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
        let commands = look.polyline(&points, width, (StrokeCap::Flat, theme));
        vec![paint.layered_item(path(commands, paint.color))]
    }
}
