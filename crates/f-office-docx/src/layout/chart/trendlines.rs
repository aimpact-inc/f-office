//! Layout and painting of the trendlines of a chart's series (`<c:trendline>`) and of their
//! labels, where the target's quirk `ChartTrendlines` is `LeastSquares`.

use std::ops::Range;

use f_office_paint::stroke::StrokeCap;
use f_office_paint::{Group, Item, Point, Rgb};
use f_office_units::scale::TENTHS;
use f_office_units::{Edges, Length};

use super::bars::plotted_values;
use super::labels::{ChartText, apply_point_layout, kept_in_frame, written_plain_text};
use super::regression::{Curve, Equation, Fit, correlation_squared, in_units, mean};
use super::{
    Across, BarDirection, BoxBorder, Clusters, LabelLines, ValueAxis, negated, path, share, sum,
};
use crate::chart::{
    ChartGroup, Columns, DataLabelTurn, Decimal, LabelFormat, Trendline, TrendlineKind,
    TrendlineLabel, TrendlineText,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_TRENDLINE_EXPONENT_RISE, CHART_TRENDLINE_EXPONENT_SIZE, CHART_TRENDLINE_LABEL_GAP,
    CHART_TRENDLINE_PIECE,
};
use crate::props::RunProps;

/// A point of a series as a trendline counts it: its x value and its value, `None` when blank.
type SeriesPoint = (f64, Option<f64>);

/// The line of a trendline of a drawn chart, in the values of its axes.
struct Trend<'a> {
    /// The trendline.
    line: &'a Trendline,
    /// Its line.
    form: TrendForm,
}

/// The form of a trendline's line.
enum TrendForm {
    /// Straight pieces through these points.
    Pieces(Vec<(f64, f64)>),
    /// A line of the least squares from the first x value to the last.
    Fitted(Fit, [f64; 2]),
    /// A curve of the least squares that the target does not draw ([`Fit::is_drawn`]), up to
    /// this x value, whose label stands at the low end of the value axis.
    Undrawn(f64),
}

impl Trend<'_> {
    /// The points that bound the line's values: the ends of a straight line, and points close
    /// together on a curve.
    fn bounds(&self) -> Vec<(f64, f64)> {
        match &self.form {
            // The means of a series' values lie between them.
            TrendForm::Pieces(_) | TrendForm::Undrawn(..) => Vec::new(),
            TrendForm::Fitted(fit, ends) => fit.samples(*ends, self.pieces(CURVE_SAMPLES)),
        }
    }

    /// The count of straight pieces of a line that has `curve` of them when it is a curve.
    fn pieces(&self, curve: u32) -> u32 {
        if self.line.kind == TrendlineKind::Linear {
            1
        } else {
            curve.max(1)
        }
    }
}

/// The pieces of a curve whose ends count in the automatic scale of its axis.
const CURVE_SAMPLES: u32 = 500;

/// The trendlines of `chart` that have a line, in their order: one whose points leave none, such
/// as those of a single point, keeps its legend entry alone.
fn trends(chart: &Columns) -> Vec<Trend<'_>> {
    if chart.trendlines.is_empty() {
        return Vec::new();
    }
    let Some(plotted) = plotted_values(chart) else {
        return Vec::new();
    };
    chart
        .trendlines
        .iter()
        .filter_map(|line| {
            let points = series_points(chart, (line.series, plotted.get(line.series)?));
            let form = match line.kind {
                TrendlineKind::MovingAverage(period) => {
                    TrendForm::Pieces(moving_average(&points, period))
                }
                TrendlineKind::Linear
                | TrendlineKind::Polynomial(_)
                | TrendlineKind::Exponential
                | TrendlineKind::Logarithmic
                | TrendlineKind::Power => {
                    let points = known(&points);
                    let ends = fitted_ends(chart, line, &points)?;
                    let fit = fitted(line, points, 1.0)?;
                    if fit.is_drawn(ends) {
                        TrendForm::Fitted(fit, ends)
                    } else {
                        TrendForm::Undrawn(ends[1])
                    }
                }
            };
            Some(Trend { line, form })
        })
        .collect()
}

/// The points of the series `index` of `chart`, whose points stand at `values`, in their order:
/// at the x values of a scatter chart, and else at those of the series' own categories
/// ([`Columns::category_places`]), without the days of a date axis on which no point stands.
fn series_points(
    chart: &Columns,
    (index, values): (usize, &[Option<Decimal>]),
) -> Vec<SeriesPoint> {
    if let ChartGroup::Scatter { x_values, .. } = &chart.group {
        let xs = x_values.get(index).map_or_default(Vec::as_slice);
        return (xs.iter().zip(values))
            .map(|(&x, value)| (float(x), value.map(float)))
            .collect();
    }
    let places = chart.category_places;
    let empty = chart.empty_date_slots.get(index);
    (places.origin..)
        .zip(values)
        .enumerate()
        .filter(|&(slot, (x, _))| {
            (places.first..=places.last).contains(&x)
                && !empty.is_some_and(|empty| empty.get(slot).copied().unwrap_or(false))
        })
        .map(|(_, (x, value))| (float(category(x)), value.map(float)))
        .collect()
}

/// The mean of each of `points` and the points before it, `period` together, from the first with
/// so many: of those that are not blank, and none where all are.
fn moving_average(points: &[SeriesPoint], period: usize) -> Vec<(f64, f64)> {
    points
        .windows(period.max(1))
        .filter_map(|window| {
            let values: Vec<f64> = window.iter().filter_map(|&(_, value)| value).collect();
            Some((window.last()?.0, mean(&values)?))
        })
        .collect()
}

/// The line of the least squares of the trendline `line` through `points`, whose values and its
/// intercept count times `unit`.
fn fitted(line: &Trendline, points: Vec<(f64, f64)>, unit: f64) -> Option<Fit> {
    let curve = match line.kind {
        TrendlineKind::Linear => Curve::Polynomial(1),
        TrendlineKind::Polynomial(order) => Curve::Polynomial(order),
        TrendlineKind::Exponential => Curve::Exponential,
        TrendlineKind::Logarithmic => Curve::Logarithmic,
        TrendlineKind::Power => Curve::Power,
        TrendlineKind::MovingAverage(_) => return None,
    };
    // The intercept is a value of the series, in the units of the others.
    let intercept = line.intercept.map(|value| vec![(0.0, float(value))]);
    let intercept = intercept.and_then(|point| in_units(point, unit).pop());
    let intercept = intercept.map(|(_, value)| value);
    Fit::of(&in_units(points, unit), curve, intercept)
}

/// The points of `points` that are not blank.
fn known(points: &[SeriesPoint]) -> Vec<(f64, f64)> {
    points
        .iter()
        .filter_map(|&(x, value)| Some((x, value?)))
        .collect()
}

/// The first and the last x value of the regression line `line`: those of the chart's own
/// categories, or of `points`, its series' in a scatter chart, and beyond them as far as it runs.
fn fitted_ends(chart: &Columns, line: &Trendline, points: &[(f64, f64)]) -> Option<[f64; 2]> {
    let (first, last) = if matches!(chart.group, ChartGroup::Scatter { .. }) {
        let xs = || points.iter().filter_map(|&(x, _)| decimal(x));
        (xs().min()?, xs().max()?)
    } else {
        let places = chart.category_places;
        (category(places.first), category(places.last))
    };
    let first = sum(first, negated(line.backward)?)?;
    Some([first, sum(last, line.forward)?].map(float))
}

/// The values that the trendlines of the series `series` of `chart` add to those of their value
/// axis: the lines' own.
pub(super) fn trend_axis_values(chart: &Columns, series: &Range<usize>) -> Vec<Decimal> {
    trends(chart)
        .iter()
        .filter(|trend| series.contains(&trend.line.series))
        .flat_map(Trend::bounds)
        .filter_map(|(_, value)| axis_decimal(value))
        .collect()
}

/// The x values that the trendlines of a scatter chart `chart` add to those of its x axis.
pub(super) fn trend_x_values(chart: &Columns) -> Vec<Decimal> {
    trends(chart)
        .iter()
        .filter_map(|trend| match &trend.form {
            TrendForm::Fitted(_, ends) => Some(ends.map(axis_decimal)),
            TrendForm::Pieces(_) | TrendForm::Undrawn(..) => None,
        })
        .flatten()
        .flatten()
        .collect()
}

/// The axes on which a chart's trendlines stand.
#[derive(Clone, Copy)]
pub(super) struct TrendAxes<'a> {
    /// The value axis.
    pub(super) value: &'a ValueAxis,
    /// The secondary value axis, with the first series that stands on it.
    pub(super) secondary: Option<(usize, &'a ValueAxis)>,
    /// What the x values count along.
    pub(super) across: Across<'a>,
    /// The direction of the value axis.
    pub(super) direction: BarDirection,
    /// The plot area.
    pub(super) plot: Edges<Length>,
}

impl<'a> TrendAxes<'a> {
    /// The exact place of the point `(x, value)` of the trendline `line`.
    fn place(self, chart: &Columns, line: &Trendline, (x, value): (f64, f64)) -> Option<Point> {
        let series = line.series;
        // A moving average stands on the bars of its series, and a line of the least squares in
        // the middles of the categories.
        let beside = if line.kind.is_regression() {
            Length::ZERO
        } else {
            self.bar_offset(chart, series).unwrap_or_default()
        };
        let run = self.run_place(chart, decimal(x)?, beside)?;
        let along = self
            .value_axis(series)
            .along_unclamped(self.direction.values(self.plot), decimal(value)?)?;
        Some(match self.direction {
            BarDirection::Up => Point { x: run, y: along },
            BarDirection::Right => Point { x: along, y: run },
        })
    }

    /// The value axis of the series `series`.
    const fn value_axis(self, series: usize) -> &'a ValueAxis {
        match self.secondary {
            Some((start, axis)) if series >= start => axis,
            _ => self.value,
        }
    }

    /// How far the middle of a bar of the series `series` stands along the run from the middle of
    /// its category, or `None` for a series of no bars.
    fn bar_offset(self, chart: &Columns, series: usize) -> Option<Length> {
        let (ChartGroup::Columns { gap, overlap, .. }
        | ChartGroup::Bars { gap, overlap, .. }
        | ChartGroup::Combo { gap, overlap, .. }) = chart.group
        else {
            return None;
        };
        if series >= chart.bar_series().len() {
            return None;
        }
        let span = self.direction.run(self.plot);
        let clusters = Clusters::of(chart, (gap, overlap), span)?;
        let start = clusters.start((0, i64::try_from(series).ok()?))?;
        let band = span.div_toward_zero(clusters.categories);
        Some(start + (clusters.thickness - band).div_toward_zero(2))
    }

    /// Where the x value `x` stands along the x axis, or `beside` after its place among the
    /// categories' bands, in whose middles those of the categories stand.
    fn run_place(self, chart: &Columns, x: Decimal, beside: Length) -> Option<Length> {
        if let Across::Values(axis, _) = self.across {
            return axis.along_unclamped((self.plot.left, self.plot.right), x);
        }
        let edge = Decimal {
            digits: (chart.category_places.origin)
                .checked_mul(TENTHS)?
                .checked_sub(TENTHS / 2)?,
            exponent: -1,
        };
        let bands = category(i64::try_from(chart.categories).ok()?);
        let passed = sum(x, negated(edge)?)?;
        let offset = share(self.direction.run(self.plot), passed, bands)? + beside;
        let reversed = chart.axis_forms.is_reversed();
        Some(self.direction.at_in(self.plot, offset, reversed))
    }

    /// Whether `point` stands in the plot area.
    fn holds(self, point: &Point) -> bool {
        (self.plot.left..=self.plot.right).contains(&point.x)
            && (self.plot.top..=self.plot.bottom).contains(&point.y)
    }
}

impl Layout<'_> {
    /// The lines of the trendlines of `chart` on `axes`, in their order, each inside the clip of
    /// the plot area ([`Self::lines_clip`]) when it runs beyond it.
    pub(super) fn trendlines(&self, chart: &Columns, axes: TrendAxes<'_>) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let mut items = Vec::new();
        for trend in trends(chart) {
            let Some((rgb, opacity, width)) = trend.line.look.line(theme) else {
                continue;
            };
            let run = axes.direction.run(axes.plot);
            let points = self.trend_points(chart, &trend, (axes, run));
            if points.len() < 2 {
                continue;
            }
            let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
            let commands = trend
                .line
                .look
                .polyline(&points, width, (StrokeCap::Round, theme));
            let line = paint.layered_item(path(commands, paint.color));
            items.push(if points.iter().all(|point| axes.holds(point)) {
                line
            } else {
                Item::Group(Group::of_page(vec![line], self.lines_clip(axes.plot)))
            });
        }
        items
    }

    /// The points of the line of `trend` on `axes`, whose x values run along `run`: a curve has
    /// one at the end of each piece of [`CHART_TRENDLINE_PIECE`], on the layout device but for
    /// its ends.
    fn trend_points(
        &self,
        chart: &Columns,
        trend: &Trend<'_>,
        (axes, run): (TrendAxes<'_>, Length),
    ) -> Vec<Point> {
        let pieces = run.units() / CHART_TRENDLINE_PIECE.units();
        let pieces = trend.pieces(u32::try_from(pieces).unwrap_or(1));
        let places = match &trend.form {
            TrendForm::Pieces(points) => points.clone(),
            TrendForm::Undrawn(..) => Vec::new(),
            TrendForm::Fitted(fit, ends) => fit.samples(*ends, pieces),
        };
        let last = places.len().saturating_sub(1);
        let snapped = matches!(trend.form, TrendForm::Fitted(..));
        (places.into_iter().enumerate())
            .filter_map(|(index, place)| {
                let point = axes.place(chart, trend.line, place)?;
                Some(if snapped && index > 0 && index < last {
                    Point {
                        x: self.device.snap(point.x),
                        y: self.device.snap(point.y),
                    }
                } else {
                    point
                })
            })
            .collect()
    }

    /// The labels of the trendlines of `chart` on `axes` in its frame `frame`, and whether they
    /// are all: each left of the last point of its line and centered on it, not above the plot
    /// area's top less a gap nor below its bottom, moved by its manual layout, and kept in the
    /// frame.
    pub(super) fn trendline_labels(
        &mut self,
        chart: &Columns,
        axes: TrendAxes<'_>,
        frame: Edges<Length>,
    ) -> (Vec<Item>, bool) {
        let mut items = Vec::new();
        let mut all = true;
        for trend in trends(chart) {
            let series = trend.line.series;
            let end = match &trend.form {
                TrendForm::Pieces(_) => continue,
                TrendForm::Fitted(fit, [_, end]) => (*end, fit.at(*end)),
                TrendForm::Undrawn(end) => (*end, float(axes.value_axis(series).low)),
            };
            let Some(label) = &trend.line.label else {
                continue;
            };
            let end = axes.place(chart, trend.line, end);
            let drawn = end.and_then(|end| {
                self.trendline_label((chart, trend.line, label), end, (axes.plot, frame))
            });
            all &= drawn.is_some();
            items.extend(drawn.into_iter().flatten());
        }
        (items, all)
    }

    /// The box and the lines of the label `label` of the trendline `line`, whose last point is
    /// `end`.
    fn trendline_label(
        &mut self,
        (chart, line, label): (&Columns, &Trendline, &TrendlineLabel),
        end: Point,
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let text = self.label_lines_of(label, &label_rows(chart, line, label)?)?;
        let (corner, text_box) = text.placed(label, end, (plot, frame))?;
        let mut items = Vec::new();
        if let Some(look) = label.box_look.as_deref() {
            self.push_text_box(look, (text_box, frame), BoxBorder::Dashed, &mut items);
        }
        text.push_items(corner, self.label_color(label.fill.as_ref()), &mut items)?;
        Some(items)
    }

    /// The shaped lines `rows` of the label `label`.
    fn label_lines_of(
        &mut self,
        label: &TrendlineLabel,
        rows: &[Vec<RowPiece>],
    ) -> Option<LabelText> {
        let (props, raised) = label_props(label)?;
        let mut shaped = Vec::with_capacity(rows.len());
        for row in rows {
            let pieces = row.iter().map(|piece| {
                let props = if piece.raised { &raised } else { &props };
                Some((self.chart_text(props, &piece.text)?, piece.raised))
            });
            shaped.push(LabelRow {
                pieces: pieces.collect::<Option<_>>()?,
            });
        }
        Some(LabelText {
            width: shaped.iter().map(LabelRow::width).max()?,
            rows: shaped,
            lines: self.lines_of(&props)?,
            rise: Length::from_half_points(label.size)?
                .checked_mul(CHART_TRENDLINE_EXPONENT_RISE.0)?
                .div_toward_zero(CHART_TRENDLINE_EXPONENT_RISE.1),
        })
    }
}

/// The shaped text of a trendline's label.
struct LabelText {
    rows: Vec<LabelRow>,
    /// The width of its widest line.
    width: Length,
    /// The measures of its lines.
    lines: LabelLines,
    /// How far an exponent stands above its line.
    rise: Length,
}

/// A shaped line of a trendline's label: its pieces, each with whether it is an exponent.
struct LabelRow {
    pieces: Vec<(ChartText, bool)>,
}

impl LabelRow {
    fn width(&self) -> Length {
        self.pieces.iter().map(|(text, _)| text.width()).sum()
    }
}

impl LabelText {
    /// The left edge and the first baseline of the text, and its box, beside `end`, the last
    /// point of its trendline.
    fn placed(
        &self,
        label: &TrendlineLabel,
        end: Point,
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<((Length, Length), Edges<Length>)> {
        let (insets, width, lines) = (label.insets, self.width, self.lines);
        let count = i64::try_from(self.rows.len()).ok()?;
        let height = insets.top + lines.line.checked_mul(count)? + insets.bottom;
        let top = (end.y - height.div_toward_zero(2))
            .max(plot.top + CHART_TRENDLINE_LABEL_GAP)
            .min(plot.bottom - height);
        let automatic = (
            end.x - CHART_TRENDLINE_LABEL_GAP - insets.right - width,
            top + insets.top + lines.top,
        );
        // The label's box counts the win lines of its text.
        let box_lines = LabelLines {
            single_line: lines.line,
            single_top: lines.top,
            ..lines
        };
        let (x, baseline) = apply_point_layout(
            automatic,
            label.layout,
            frame,
            (width, count, DataLabelTurn::None),
            (insets, box_lines),
        )?;
        let (left, top) = (x - insets.left, baseline - lines.top - insets.top);
        let text_box = Edges {
            left,
            top,
            right: x + width + insets.right,
            bottom: top + height,
        };
        let (text_box, (across, down)) = kept_in_frame(text_box, frame);
        Some(((x + across, baseline + down), text_box))
    }

    /// Appends the text in `color` from `x`, each line centered, with its first baseline at
    /// `baseline`.
    fn push_items(
        self,
        (x, baseline): (Length, Length),
        color: Rgb,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        for (index, row) in (0_i64..).zip(self.rows) {
            let mut x = x + (self.width - row.width()).div_toward_zero(2);
            let baseline = baseline + self.lines.line.checked_mul(index)?;
            for (text, raised) in row.pieces {
                let end = x + text.width();
                let up = if raised { self.rise } else { Length::ZERO };
                text.push_items(x, baseline - up, color, items)?;
                x = end;
            }
        }
        Some(())
    }
}

/// The looks of the text of the label `label` and of its raised text.
fn label_props(label: &TrendlineLabel) -> Option<(RunProps, RunProps)> {
    let props = RunProps {
        font_ascii: Some(label.font.clone()),
        font_hansi: Some(label.font.clone()),
        size: Some(label.size),
        bold: label.bold.then_some(true),
        italic: label.italic.then_some(true),
        ..RunProps::default()
    };
    let small = Length::from_half_points(label.size)?
        .checked_mul(CHART_TRENDLINE_EXPONENT_SIZE.0)?
        .div_toward_zero(CHART_TRENDLINE_EXPONENT_SIZE.1);
    let raised = RunProps {
        exact_size: Some(small),
        ..props.clone()
    };
    Some((props, raised))
}

/// A piece of a line of a trendline's label.
struct RowPiece {
    /// Its text.
    text: String,
    /// Whether it is an exponent, small and above the line.
    raised: bool,
}

impl RowPiece {
    /// A piece on the line.
    const fn plain(text: String) -> Self {
        Self {
            text,
            raised: false,
        }
    }
}

/// The lines of the label `label` of the trendline `line` of `chart`: its own text, else the
/// equation, whose values and intercept are in the undivided units, and R² below it. `None` when a
/// number has no form in the label's format.
fn label_rows(
    chart: &Columns,
    line: &Trendline,
    label: &TrendlineLabel,
) -> Option<Vec<Vec<RowPiece>>> {
    let (show_equation, show_r_squared) = match &label.text {
        TrendlineText::Computed {
            equation,
            r_squared,
        } => (*equation, *r_squared),
        TrendlineText::Own(lines) => {
            let row = |text: &String| match text.as_str() {
                "" => Vec::new(),
                text => vec![RowPiece::plain(text.to_owned())],
            };
            return Some(lines.iter().map(row).collect());
        }
    };
    let plotted = plotted_values(chart)?;
    let unit = line.unit.map_or(1.0, float);
    let points = known(&series_points(
        chart,
        (line.series, plotted.get(line.series)?),
    ));
    let fit = fitted(line, points.clone(), unit)?;
    let points = in_units(points, unit);
    let mut rows = Vec::new();
    if show_equation {
        rows.push(equation_row(&fit, label)?);
    }
    if show_r_squared {
        let pairs: Vec<(f64, f64)> = (points.iter())
            .map(|&(x, value)| (value, fit.at(x)))
            .collect();
        let value = match correlation_squared(&pairs) {
            Some(value) => written(&label.signed_format, value)?,
            None => "#N/A".to_owned(),
        };
        rows.push(vec![RowPiece::plain(format!("R\u{b2} = {value}"))]);
    }
    Some(rows)
}

/// The equation of `fit` in the label `label`.
fn equation_row(fit: &Fit, label: &TrendlineLabel) -> Option<Vec<RowPiece>> {
    match fit.equation() {
        Equation::Terms(terms) => equation(&terms, label),
        Equation::Logarithm(factor, constant) => logarithm(factor, constant, label),
        Equation::Growth {
            factor,
            power,
            of_power,
        } => growth(factor, (power, of_power), label),
    }
}

/// The equation of a line of the terms `terms`, each a power of x with its factor, without the
/// factor 1.
fn equation(terms: &[(usize, f64)], label: &TrendlineLabel) -> Option<Vec<RowPiece>> {
    let mut pieces = Vec::new();
    // The text on the line since the last exponent.
    let mut text = "y = ".to_owned();
    if terms.is_empty() {
        text.push('0');
    }
    for (index, &(power, factor)) in terms.iter().enumerate() {
        text.push_str(joint(index == 0, factor < 0.0));
        text.push_str(&term(power, factor.abs(), &label.format)?);
        if power > 1 {
            pieces.push(RowPiece::plain(std::mem::take(&mut text)));
            pieces.push(RowPiece {
                text: power.to_string(),
                raised: true,
            });
        }
    }
    if !text.is_empty() {
        pieces.push(RowPiece::plain(text));
    }
    Some(pieces)
}

/// The equation of the line of `factor` times the logarithm of x and the constant `constant`,
/// without the factor 1. The factor holds its sign, and the constant's stands apart.
fn logarithm(
    factor: Option<f64>,
    constant: Option<f64>,
    label: &TrendlineLabel,
) -> Option<Vec<RowPiece>> {
    let mut text = "y = ".to_owned();
    if let Some(factor) = factor {
        text.push_str(&factor_text(factor, &label.signed_format)?);
        text.push_str("ln(x)");
    }
    if let Some(constant) = constant {
        text.push_str(joint(factor.is_none(), constant < 0.0));
        text.push_str(&written(&label.format, constant.abs())?);
    } else if factor.is_none() {
        text.push('0');
    }
    Some(vec![RowPiece::plain(text)])
}

/// The equation of the line of `factor` times e raised to `power` times x, or times x raised to
/// `power` (`of_power`), each number with its sign: without the factor 1 and the power 1, and the
/// factor alone without a power.
fn growth(
    factor: f64,
    (power, of_power): (Option<f64>, bool),
    label: &TrendlineLabel,
) -> Option<Vec<RowPiece>> {
    let format = &label.signed_format;
    let Some(power) = power else {
        return Some(vec![RowPiece::plain(format!(
            "y = {}",
            written(format, factor)?
        ))]);
    };
    let factor = factor_text(factor, format)?;
    let base = if of_power { "x" } else { "e" };
    let mut pieces = vec![RowPiece::plain(format!("y = {factor}{base}"))];
    let raised = match (of_power, power.total_cmp(&1.0).is_eq()) {
        (true, true) => return Some(pieces),
        (true, false) => written(format, power)?,
        (false, _) => format!("{}x", factor_text(power, format)?),
    };
    pieces.push(RowPiece {
        text: raised,
        raised: true,
    });
    Some(pieces)
}

/// `factor` before what it multiplies, with its sign: nothing for 1, and the sign for -1.
fn factor_text(factor: f64, format: &LabelFormat) -> Option<String> {
    if factor.abs().total_cmp(&1.0).is_eq() {
        return Some(if factor < 0.0 { "-" } else { "" }.to_owned());
    }
    written(format, factor)
}

/// The sign before a term of a sum, whether it is the `first` one.
const fn joint(first: bool, negative: bool) -> &'static str {
    match (first, negative) {
        (true, true) => "-",
        (true, false) => "",
        (false, true) => " - ",
        (false, false) => " + ",
    }
}

/// The factor `factor` and x of a term of the power `power`, without the factor 1 of an x.
fn term(power: usize, factor: f64, format: &LabelFormat) -> Option<String> {
    if power == 0 {
        return written(format, factor);
    }
    if factor.total_cmp(&1.0).is_eq() {
        return Some("x".to_owned());
    }
    Some(format!("{}x", written(format, factor)?))
}

/// `value` in the number format `format`.
fn written(format: &LabelFormat, value: f64) -> Option<String> {
    Some(written_plain_text(format, decimal(value)?)?.0)
}

/// The looks of the labels of the trendlines of `chart` with their texts, for
/// [`super::chart_text_looks`].
pub(super) fn trendline_looks(chart: &Columns, each: &mut dyn FnMut(&RunProps, Option<&str>)) {
    for line in &chart.trendlines {
        let Some(label) = line.label.as_deref() else {
            continue;
        };
        let (Some((props, raised)), Some(rows)) =
            (label_props(label), label_rows(chart, line, label))
        else {
            continue;
        };
        each(&props, None);
        for piece in rows.iter().flatten() {
            let props = if piece.raised { &raised } else { &props };
            each(props, Some(&piece.text));
        }
    }
}

/// `value` in the arithmetic of the least squares.
fn float(value: Decimal) -> f64 {
    format!("{}e{}", value.digits, value.exponent)
        .parse()
        .unwrap_or(0.0)
}

/// The x value `value` of a category.
const fn category(value: i64) -> Decimal {
    Decimal {
        digits: value,
        exponent: 0,
    }
}

/// `value` with the digits that rounding leaves alone, or `None` when it is no number or leaves
/// the range of a decimal.
fn decimal(value: f64) -> Option<Decimal> {
    value
        .is_finite()
        .then(|| Decimal::parse(&format!("{value:.13e}")))
        .flatten()
}

/// `value` for the automatic scale of an axis, without the last digits, which are the rounding of
/// the least squares: a line that ends at 20/3 leaves the axis at 7 with its headroom of a
/// twentieth, and a digit more would carry it to the next unit.
fn axis_decimal(value: f64) -> Option<Decimal> {
    let written = format!("{value:.15e}");
    let (digits, exponent) = written.split_once('e')?;
    let kept = digits.get(..digits.len().checked_sub(AXIS_LOST_DIGITS)?)?;
    Decimal::parse(&format!("{kept}e{exponent}"))
}

/// The last digits of a value that [`axis_decimal`] leaves out.
const AXIS_LOST_DIGITS: usize = 3;
