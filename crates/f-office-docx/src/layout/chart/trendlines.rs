//! Layout and painting of the trendlines of a chart's series (`<c:trendline>`) and of their
//! labels, where the target's quirk `ChartTrendlines` is `LeastSquares`.

use std::ops::Range;

use f_office_paint::stroke::StrokeCap;
use f_office_paint::{Group, Item, Point, Rgb};
use f_office_units::scale::TENTHS;
use f_office_units::{Edges, Length};

use super::bars::plotted_values;
use super::labels::{ChartText, apply_point_layout, kept_in_frame, written_plain_text};
use super::regression::{Regression, correlation_squared, in_units, mean};
use super::{Across, BarDirection, BoxBorder, LabelLines, ValueAxis, negated, path, share, sum};
use crate::chart::{
    ChartGroup, Columns, DataLabelTurn, Decimal, LabelFormat, Trendline, TrendlineKind,
    TrendlineLabel, TrendlineText,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_TRENDLINE_EXPONENT_RISE, CHART_TRENDLINE_EXPONENT_SIZE, CHART_TRENDLINE_LABEL_GAP,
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
    Fitted(Regression, [f64; 2]),
}

impl Trend<'_> {
    /// The points that bound the line's values.
    fn bounds(&self) -> Vec<(f64, f64)> {
        match &self.form {
            // The means of a series' values lie between them.
            TrendForm::Pieces(_) => Vec::new(),
            TrendForm::Fitted(fit, ends) => ends.map(|x| (x, fit.at(x))).to_vec(),
        }
    }
}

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
                TrendlineKind::Linear => {
                    let points = known(&points);
                    let ends = fitted_ends(chart, line, &points)?;
                    TrendForm::Fitted(fitted(line, points, 1.0)?, ends)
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
fn fitted(line: &Trendline, points: Vec<(f64, f64)>, unit: f64) -> Option<Regression> {
    let order = match line.kind {
        TrendlineKind::Linear => 1,
        TrendlineKind::MovingAverage(_) => return None,
    };
    // The intercept is the value of a point at x = 0.
    let intercept = line.intercept.map(|value| vec![(0.0, float(value))]);
    let intercept = intercept.and_then(|point| in_units(point, unit).pop());
    let intercept = intercept.map(|(_, value)| value);
    Regression::of(&in_units(points, unit), order, intercept)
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
/// axis: the lines' own at their ends.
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
            TrendForm::Pieces(_) => None,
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

impl TrendAxes<'_> {
    /// The exact place of the point `(x, value)` of a trendline of the series `series`.
    fn place(self, chart: &Columns, series: usize, (x, value): (f64, f64)) -> Option<Point> {
        let run = self.run_place(chart, decimal(x)?)?;
        let axis = match self.secondary {
            Some((start, axis)) if series >= start => axis,
            _ => self.value,
        };
        let along = axis.along_unclamped(self.direction.values(self.plot), decimal(value)?)?;
        Some(match self.direction {
            BarDirection::Up => Point { x: run, y: along },
            BarDirection::Right => Point { x: along, y: run },
        })
    }

    /// Where the x value `x` stands along the x axis, or among the categories' bands, in whose
    /// middles those of the categories stand.
    fn run_place(self, chart: &Columns, x: Decimal) -> Option<Length> {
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
        let offset = share(self.direction.run(self.plot), passed, bands)?;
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
            let places = match &trend.form {
                TrendForm::Pieces(points) => points.clone(),
                TrendForm::Fitted(..) => trend.bounds(),
            };
            let points: Vec<Point> = places
                .into_iter()
                .filter_map(|point| axes.place(chart, trend.line.series, point))
                .collect();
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
            let (Some(label), TrendForm::Fitted(fit, [_, end])) = (&trend.line.label, &trend.form)
            else {
                continue;
            };
            let end = axes.place(chart, trend.line.series, (*end, fit.at(*end)));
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
        rows.push(equation(&fit.terms(&points), label)?);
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
