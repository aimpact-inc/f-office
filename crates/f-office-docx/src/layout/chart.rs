//! Charts in their frames: the plot area, the bars and the axis labels of a clustered column
//! chart, and of the charts that F-Office draws from its rules: line charts, scatter charts and
//! charts of horizontal bars.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::effect::OuterShadow;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::{CompoundLine, ShapeLook};
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::stroke::StrokeCap;
use f_office_paint::{
    FillRule, Group, GroupClip, Item, Opacity, PathCommand, PathItem, Point, Rect, Rgb, stroke,
};
use f_office_units::scale::{PERCENT, TENTHS, THOUSANDTHS};
use f_office_units::{Edges, Length};
use std::borrow::Cow;
use std::ops::Range;

use super::decisions::{self, ChartUnits, SolidPaint};
use super::floating::compound_parts;
use super::{Layout, shadow};
use crate::chart::{
    AxisForms, AxisTitles, BarPointFill, BarStacking, CategoryCrossing, ChartGroup, Columns,
    DataLabelBox, Decimal, LabelFormat, LabelPiece, LayoutBox, LayoutCorner, LeftOutExtras,
    LegendPlace, LineDash, LineExtras, LineLook, Marker, MarkerSymbol, PlotLayout, PlotPlace,
    PlotRule, SecondaryValueAxis, SeriesFill, SeriesLabels, SetScale, StyleWidth, ValueLabels,
    WrittenLabel,
};
use crate::grid::{Device, Rounding};
use crate::params::{
    CHART_AXIS_HEADROOM, CHART_AXIS_LABEL_ROOM, CHART_AXIS_NONZERO_RATIO, CHART_AXIS_STEP_LIMIT,
    CHART_AXIS_STEPS, CHART_AXIS_UNITS, CHART_BOTTOM, CHART_BOTTOM_PER_SIZE,
    CHART_DATA_TABLE_BOTTOM, CHART_DATA_TABLE_LEFT, CHART_DATA_TABLE_MANUAL_LEFT,
    CHART_DELETED_AXIS_LINES, CHART_LINES_BAND_ASCENT_PARTS, CHART_LINES_BOTTOM,
    CHART_LINES_CATEGORY_TOP_PARTS, CHART_LINES_LABEL_GAP_LINE, CHART_LINES_LABEL_START,
    CHART_LINES_LEGEND_PAD, CHART_LINES_LEGEND_ROOM, CHART_LINES_OUTER_GAP,
    CHART_LINES_TITLE_LABEL_TOP, CHART_LINES_UNTITLED_LABEL_TOP, CHART_LINES_UNTITLED_TOP,
    CHART_LINES_VALUE_BASELINE_DESCENTS, CHART_LINES_VALUE_BASELINE_PARTS,
    CHART_MINOR_GRID_SUBDIVISIONS, CHART_PLOT_RIGHT, CHART_STYLE_LINE_STYLES,
    CHART_STYLE_MARKER_BASE, CHART_STYLE_MARKER_LINES, CHART_TITLE_LABEL_TOP, CHART_TITLE_TOP,
    CHART_TURNED_LABEL_LEFT, CHART_VALUE_LABEL_GAP, CHART_VALUE_LABEL_LEFT, MAX_CHART_LINE_DASHES,
    MAX_CHART_MINOR_GRIDLINES,
};
use crate::props::RunProps;
use crate::quirks::Quirks;
use crate::styles::Theme;

/// The automatic scale of a value axis that starts at zero: its major unit and the number of
/// units up to its top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scale {
    /// The major unit, the distance between two gridlines.
    pub(super) unit: Decimal,
    /// The number of units from zero to the axis' top.
    pub(super) steps: i64,
}

impl Scale {
    /// The scale for values whose largest is `max`, above zero: the smallest major unit of
    /// [`CHART_AXIS_UNITS`] times a power of ten for which the largest value times the
    /// headroom takes at most [`CHART_AXIS_STEPS`] units, and the units that it takes,
    /// rounded up.
    pub(super) fn of(max: Decimal) -> Option<Self> {
        if !max.is_positive() {
            return None;
        }
        // The largest value with the headroom, in thousandths: `need` × 10^`exponent`.
        let need = i128::from(max.digits) * i128::from(CHART_AXIS_HEADROOM);
        let exponent = max.exponent;
        // The unit must reach a tenth of `need` at most steps; start a few powers below it.
        let magnitude = i32::try_from(need.unsigned_abs().checked_ilog10()?).ok()?;
        let first = exponent
            .checked_add(magnitude)?
            .checked_sub(i32::try_from(THOUSANDTHS.ilog10()).ok()?)?
            .checked_sub(TEN_POWERS)?;
        (first..first.checked_add(TEN_POWERS * 2)?).find_map(|power| {
            CHART_AXIS_UNITS.into_iter().find_map(|multiple| {
                let unit = Decimal {
                    digits: multiple,
                    exponent: power,
                };
                let steps = steps_for(need, exponent, unit)?;
                (steps <= CHART_AXIS_STEPS).then_some(Self {
                    unit: unit.normalized(),
                    steps,
                })
            })
        })
    }

    /// The axis' top value.
    pub(super) fn top(self) -> Decimal {
        Decimal {
            digits: self.unit.digits * self.steps,
            exponent: self.unit.exponent,
        }
        .normalized()
    }
}

/// How many powers of ten [`Scale::of`] tries on each side of the largest value's.
const TEN_POWERS: i32 = 2;

/// The units of `unit` that `need` thousandths × 10^`exponent` takes, rounded up.
fn steps_for(need: i128, exponent: i32, unit: Decimal) -> Option<i64> {
    let low = exponent.min(unit.exponent);
    let numerator = need.checked_mul(ten_power(exponent, low)?)?;
    let denominator = i128::from(unit.digits)
        .checked_mul(i128::from(THOUSANDTHS))?
        .checked_mul(ten_power(unit.exponent, low)?)?;
    i64::try_from(numerator.checked_add(denominator - 1)? / denominator).ok()
}

/// Significant digits retained when aligning chart decimals of widely separated exponents into
/// `i128` (`18`, matching `i64::MAX.ilog10()`, exceeding IEEE-754 `f64` precision while leaving
/// ample `i128` headroom for axis bounds, headroom, and length products).
pub(super) const DECIMAL_SCALE_PRECISION: i32 = i64::MAX.ilog10().cast_signed();

/// Order of magnitude (`floor(log10(|value|))`) of a non-zero [`Decimal`].
pub(super) fn decimal_top_power(value: Decimal) -> i32 {
    let digits = i32::try_from(value.digits.unsigned_abs().ilog10()).unwrap_or(0);
    value.exponent.saturating_add(digits)
}

/// Scales `value` to `10^low` units, preserving its sign and truncating digits below `10^low`.
pub(super) fn scale_decimal_to(value: Decimal, low: i32) -> Option<i128> {
    if value.digits == 0 {
        return Some(0);
    }
    if value.exponent >= low {
        return i128::from(value.digits).checked_mul(ten_power(value.exponent, low)?);
    }
    let Some(divisor) = ten_power(low, value.exponent) else {
        return Some(0);
    };
    Some(i128::from(value.digits) / divisor)
}

/// 10^(`exponent` − `low`): the factor that brings a decimal of `exponent` to the lower
/// exponent `low` of two, so that both count in the same unit. `None` when `exponent` lies
/// below `low` or the power leaves an `i128`.
fn ten_power(exponent: i32, low: i32) -> Option<i128> {
    i128::from(TENTHS).checked_pow(u32::try_from(exponent - low).ok()?)
}

/// The value axis of a drawn chart: its lowest and highest values, its major unit, the number
/// of units from its lowest value that its labels and gridlines take, and the value at which
/// the category axis crosses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ValueAxis {
    /// The lowest value, at the plot area's bottom.
    pub(super) low: Decimal,
    /// The highest value, at the plot area's top.
    pub(super) high: Decimal,
    /// The major unit, the distance between two gridlines.
    pub(super) unit: Decimal,
    /// The number of units from the lowest value to the last label, at or below the highest.
    pub(super) steps: i64,
    /// The value at which the category axis crosses.
    pub(super) crossing: Decimal,
}

/// The digits that [`ValueAxis::of`] adds below the lowest power of ten of the chart's numbers:
/// those of a thousandth, the unit of [`CHART_AXIS_HEADROOM`], so that the headroom counts in
/// whole units.
const HEADROOM_PLACES: u32 = THOUSANDTHS.ilog10();

impl ValueAxis {
    /// The automatic axis of Word's default chart: from zero to the top of [`Scale::of`] for
    /// the largest value, crossed at zero.
    pub(super) fn from_zero(chart: &Columns) -> Option<Self> {
        let scale = Scale::of(values(chart).max()?)?;
        Some(Self {
            low: ZERO,
            high: scale.top(),
            unit: scale.unit,
            steps: scale.steps,
            crossing: ZERO,
        })
    }

    /// The axis of `chart` from the values and what the axis sets: the
    /// highest value is the largest value with the headroom of [`CHART_AXIS_HEADROOM`] over
    /// its distance from the smallest value or zero, and zero when no value is above zero; the
    /// lowest is zero when no value is below zero, else the smallest value less the same
    /// headroom over its distance from the largest value or zero. The major unit is the
    /// smallest of [`CHART_AXIS_UNITS`] times a power of ten at which the axis, rounded out to
    /// whole units, takes at most [`CHART_AXIS_STEPS`] units. A set minimum, maximum or major
    /// unit (`c:min`, `c:max` and `c:majorUnit` of the value axis) takes the place of the
    /// automatic one, and a set minimum is the start of the units. The category axis crosses
    /// at zero, or at the end of the axis nearer to zero when zero is not on it
    /// (`c:crosses val="autoZero"`). `None` when a number leaves an `i128`, when the highest value
    /// does not lie above the lowest, or when the units are more than
    /// [`CHART_AXIS_STEP_LIMIT`].
    pub(super) fn of(chart: &Columns) -> Option<Self> {
        Self::with_most(chart, CHART_AXIS_STEPS)
    }

    /// The axis of [`Self::of`] whose automatic major unit takes at most `most` units in
    /// place of [`CHART_AXIS_STEPS`].
    fn with_most(chart: &Columns, most: i64) -> Option<Self> {
        Self::for_chart(chart, most)
    }

    /// The value axis of `chart` whose automatic major unit takes at most `most` units: for
    /// stacked and 100%-stacked bars or lines, over their cumulative category totals (with
    /// automatic ends capped at `[-1, 1]` for 100%-stacked charts); for other charts, over their
    /// series values.
    pub(super) fn for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let mut axis = Self::unadjusted_for_chart(chart, most)?;
        match chart.category_crossing {
            Some(CategoryCrossing::AutoZero) | None => {}
            Some(CategoryCrossing::Min) => axis.crossing = axis.low,
            Some(CategoryCrossing::At(value)) => axis.crossing = value.clamp(axis.low, axis.high),
        }
        Some(axis)
    }

    /// Computes the value axis bounds of `chart` before applying `chart.category_crossing`.
    fn unadjusted_for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let is_stacked = |s: Option<BarStacking>| {
            matches!(s, Some(BarStacking::Stacked | BarStacking::PercentStacked))
        };
        let stacked_bars = is_stacked(chart.group.stacking());
        if chart.secondary_axis.is_some() {
            if let ChartGroup::Lines {
                stacking,
                secondary: Some((start, _)),
                ..
            } = chart.group
            {
                let stacked = is_stacked(Some(stacking));
                let clamp_unit = stacking == BarStacking::PercentStacked;
                let vals = line_slice_axis_values((chart, 0..start), stacking)?;
                return Self::over_with(
                    vals.into_iter(),
                    chart.scale,
                    most,
                    (clamp_unit, !stacked),
                );
            }
            let clamp_unit = matches!(chart.group.stacking(), Some(BarStacking::PercentStacked));
            let bar_vals = axis_bar_values(chart, stacked_bars)?;
            return Self::over_with(
                bar_vals.into_iter(),
                chart.scale,
                most,
                (clamp_unit, !stacked_bars),
            );
        }
        let stacked_lines = is_stacked(chart.group.line_stacking());
        if !stacked_bars && !stacked_lines {
            let mut all: Vec<Decimal> = values(chart).collect();
            all.extend(extra_axis_values(chart, &(0..chart.series.len())));
            return Self::over(all.into_iter(), chart.scale, most);
        }
        let clamp_unit = [chart.group.stacking(), chart.group.line_stacking()]
            .contains(&Some(BarStacking::PercentStacked));
        let mut combined = axis_bar_values(chart, stacked_bars)?;
        combined.extend(axis_line_values(chart, stacked_lines)?);
        Self::over_with(combined.into_iter(), chart.scale, most, (clamp_unit, false))
    }

    /// Computes the secondary right value axis over `chart`'s secondary line series.
    fn for_secondary(chart: &Columns, sec: &SecondaryValueAxis, most: i64) -> Option<Self> {
        if let ChartGroup::Lines {
            secondary: Some((start, stacking)),
            ..
        } = chart.group
        {
            let stacked = matches!(stacking, BarStacking::Stacked | BarStacking::PercentStacked);
            let clamp_unit = stacking == BarStacking::PercentStacked;
            let vals = line_slice_axis_values((chart, start..chart.series.len()), stacking)?;
            return Self::over_with(vals.into_iter(), sec.scale, most, (clamp_unit, !stacked));
        }
        let stacked = matches!(
            chart.group.secondary_line_stacking(),
            Some(BarStacking::Stacked | BarStacking::PercentStacked)
        );
        let clamp_unit = matches!(
            chart.group.secondary_line_stacking(),
            Some(BarStacking::PercentStacked)
        );
        let vals = axis_line_values(chart, stacked)?;
        Self::over_with(vals.into_iter(), sec.scale, most, (clamp_unit, !stacked))
    }

    /// The axis of [`Self::with_most`] over `values`, with what the axis sets `set`.
    pub(super) fn over(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
    ) -> Option<Self> {
        Self::over_with(values, set, most, (false, true))
    }

    /// The axis of [`Self::over`], clamping automatic headroom to `[-1, 1]` when `clamp_unit`
    /// is set (100%-stacked charts), and allowing a non-zero automatic inner bound when
    /// `allow_nonzero` is set (unstacked charts).
    fn over_with(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        most: i64,
        (clamp_unit, allow_nonzero): (bool, bool),
    ) -> Option<Self> {
        let needs = AxisNeeds::of(values, set, (clamp_unit, true, allow_nonzero))?;
        Self::of_needs(&needs, most)
    }

    /// The axis of `chart`'s series values whose automatic major unit takes at most `most`
    /// units, without headroom: its highest value is the largest value, or zero when no value
    /// lies above zero, and its lowest the smallest value, or zero when no value lies below
    /// zero, each rounded out to whole units; a 3-D column chart's axis
    /// (`ChartColumns3D::Picture`). `None` as [`Self::over`] gives it.
    pub(super) fn flush_for_chart(chart: &Columns, most: i64) -> Option<Self> {
        let stacked = matches!(
            chart.group.stacking(),
            Some(BarStacking::Stacked | BarStacking::PercentStacked)
        );
        let vals = axis_bar_values(chart, stacked)?;
        let needs = AxisNeeds::of(vals.into_iter(), chart.scale, (false, false, false))?;
        Self::of_needs(&needs, most)
    }

    /// The axis that `needs` ask for, whose automatic major unit takes at most `most` units.
    fn of_needs(needs: &AxisNeeds, most: i64) -> Option<Self> {
        let (unit, (low, high, units)) = needs.unit_and_ends(most)?;
        if units > i128::from(CHART_AXIS_STEP_LIMIT) {
            return None;
        }
        Some(Self {
            low: needs.decimal(low)?,
            high: needs.decimal(high)?,
            unit: needs.decimal(unit)?,
            steps: i64::try_from(high.checked_sub(low)?.div_euclid(unit)).ok()?,
            crossing: needs.decimal(0_i128.clamp(low, high))?,
        })
    }

    /// The value of the label `step` units above the lowest value.
    pub(super) fn label(&self, step: i64) -> Option<Decimal> {
        let rise = Decimal {
            digits: self.unit.digits.checked_mul(step)?,
            exponent: self.unit.exponent,
        };
        sum(self.low, rise)
    }

    /// The labels' values, from the lowest.
    pub(super) fn labels(&self) -> impl Iterator<Item = Decimal> + '_ {
        (0..=self.steps).map_while(|step| self.label(step))
    }

    /// Minor gridline values strictly between `self.low` and `self.high` at step `explicit_minor`
    /// (or `self.unit / CHART_MINOR_GRID_SUBDIVISIONS` when omitted), omitting values that
    /// coincide with any major gridline or `self.crossing`.
    pub(super) fn minor_labels(&self, explicit_minor: Option<Decimal>) -> Vec<Decimal> {
        let minor_unit = match explicit_minor {
            Some(unit) if unit.is_positive() => unit,
            _ => {
                let five = Decimal {
                    digits: CHART_MINOR_GRID_SUBDIVISIONS,
                    exponent: 0,
                };
                let Some(unit) = self.unit.divided_by(five) else {
                    return Vec::new();
                };
                unit
            }
        };
        let majors: Vec<Decimal> = self.labels().collect();
        let mut out = Vec::new();
        for step in 1..=MAX_CHART_MINOR_GRIDLINES {
            let Some(digits) = minor_unit.digits.checked_mul(step) else {
                break;
            };
            let rise = Decimal {
                digits,
                exponent: minor_unit.exponent,
            };
            let Some(value) = sum(self.low, rise) else {
                break;
            };
            if value >= self.high {
                break;
            }
            if value != self.crossing && !majors.contains(&value) {
                out.push(value);
            }
        }
        out
    }

    /// Where `value` lies on the axis drawn from `from`, the place of its lowest value, to
    /// `to`, the place of its highest, such as from a plot area's bottom up to its top: its
    /// share of the axis from `from`, rounded toward `from`, for a value on the axis or beyond
    /// it at its nearer end.
    pub(super) fn along(&self, (from, to): (Length, Length), value: Decimal) -> Option<Length> {
        self.along_unclamped((from, to), value.clamp(self.low, self.high))
    }

    /// Where `value` lies linearly along `(from, to)` without clamping to `[self.low, self.high]`,
    /// so clipped line and scatter segments keep their true slope across the plot boundary.
    pub(super) fn along_unclamped(
        &self,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let span = sum(self.high, negated(self.low)?)?;
        Some(from + share(to - from, sum(value, negated(self.low)?)?, span)?)
    }
}

/// What stands across the bottom of a drawn chart's plot area.
#[derive(Clone, Copy)]
pub(super) enum Across<'a> {
    /// The categories, each a band of the plot area's width.
    Bands,
    /// The x axis of a scatter chart, and the x values of each series.
    Values(ValueAxis, &'a [Vec<Decimal>]),
}

/// Whether a vertical 2-D chart's primary value axis stands on the right edge (`plot.right`)
/// because its category axis reverses order (`<c:orientation val="maxMin"/>`) without a secondary
/// right value axis.
pub(super) const fn primary_value_at_right(chart: &Columns) -> bool {
    chart.axis_forms.is_reversed() && chart.secondary_axis.is_none()
}

/// The direction in which a drawn chart's bars run from the category axis to their values.
/// The categories' bands share the plot area's other side, their **run**, from its start.
#[derive(Clone, Copy)]
enum BarDirection {
    /// Up, as a column chart's bars stand: the value axis from the plot area's bottom up to
    /// its top, and the run from its left edge across to its right edge.
    Up,
    /// Right, as the bars of a horizontal bar chart lie: the value axis from the plot area's
    /// left edge across to its right edge, and the run from its bottom up to its top.
    Right,
}

impl BarDirection {
    /// The places in the plot area `plot` of the value axis' lowest and highest values, as
    /// [`ValueAxis::along`] takes them.
    fn values(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.bottom, plot.top),
            Self::Right => (plot.left, plot.right),
        }
    }

    /// The edges of the plot area `plot` at the value axis' two ends, the upper or the left
    /// one first.
    fn value_ends(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.top, plot.bottom),
            Self::Right => (plot.left, plot.right),
        }
    }

    /// The length of the run of the plot area `plot`.
    fn run(self, plot: Edges<Length>) -> Length {
        match self {
            Self::Up => plot.right - plot.left,
            Self::Right => plot.bottom - plot.top,
        }
    }

    /// The edges of the plot area `plot` at the run's two ends, the left or the upper one
    /// first.
    fn run_ends(self, plot: Edges<Length>) -> (Length, Length) {
        match self {
            Self::Up => (plot.left, plot.right),
            Self::Right => (plot.top, plot.bottom),
        }
    }

    /// The place `offset` along the run of the plot area `plot` from its start, mirrored from the
    /// opposite end when `reversed` is true.
    fn at_in(self, plot: Edges<Length>, offset: Length, reversed: bool) -> Length {
        match (self, reversed) {
            (Self::Up, false) => plot.left + offset,
            (Self::Up, true) => plot.right - offset,
            (Self::Right, false) => plot.bottom - offset,
            (Self::Right, true) => plot.top + offset,
        }
    }

    /// The edges of the part of the run of the plot area `plot` that starts `offset` from the
    /// run's start and is `length` long, the left or the upper one first, mirrored from the
    /// opposite end when `reversed` is true.
    fn part_in(
        self,
        plot: Edges<Length>,
        offset: Length,
        length: Length,
        reversed: bool,
    ) -> (Length, Length) {
        match (self, reversed) {
            (Self::Up, false) => {
                let start = plot.left + offset;
                (start, start + length)
            }
            (Self::Up, true) => {
                let start = plot.right - offset;
                (start - length, start)
            }
            (Self::Right, false) => {
                let start = plot.bottom - offset;
                (start - length, start)
            }
            (Self::Right, true) => {
                let start = plot.top + offset;
                (start, start + length)
            }
        }
    }

    /// The edges of the part `length` long outside the plot area `plot` before the run's start,
    /// the left or the upper one first, mirrored to the opposite edge when `reversed` is true.
    fn before_run_in(
        self,
        plot: Edges<Length>,
        length: Length,
        reversed: bool,
    ) -> (Length, Length) {
        match (self, reversed) {
            (Self::Up, false) => (plot.left - length, plot.left),
            (Self::Up, true) => (plot.right, plot.right + length),
            (Self::Right, false) => (plot.bottom, plot.bottom + length),
            (Self::Right, true) => (plot.top - length, plot.top),
        }
    }

    /// The edges of the part `length` long from the value axis' place `at` toward its lowest
    /// value, the left or the upper one first.
    fn below(self, at: Length, length: Length) -> (Length, Length) {
        match self {
            Self::Up => (at, at + length),
            Self::Right => (at - length, at),
        }
    }

    /// The rectangle in `color` between the edges `run` along the run and the edges `values`
    /// along the value axis, each pair the left or the upper one first.
    fn rect(self, run: (Length, Length), values: (Length, Length), color: Rgb) -> Rect {
        let (top_left, bottom_right) = self.corners(run, values);
        Rect {
            x: top_left.x,
            y: top_left.y,
            width: bottom_right.x - top_left.x,
            height: bottom_right.y - top_left.y,
            color,
        }
    }

    /// The top left and the bottom right corner of the box between the edges `run` along the
    /// run and the edges `values` along the value axis, each pair the left or the upper one
    /// first.
    fn corners(self, run: (Length, Length), values: (Length, Length)) -> (Point, Point) {
        let ((x0, x1), (y0, y1)) = match self {
            Self::Up => (run, values),
            Self::Right => (values, run),
        };
        (Point { x: x0, y: y0 }, Point { x: x1, y: y1 })
    }
}

/// What paints the bars of a series: a color, a gradient over each bar's box, or an 8x8 preset
/// pattern tiled on the global 6.0 pt page grid.
#[derive(Clone, Copy)]
enum BarPaint<'a> {
    /// The paint of a series in a color ([`decisions::translucent_paint`]).
    Color(SolidPaint),
    /// The gradient of a series of a gradient fill.
    Gradient(&'a LinearGradient),
    /// A preset 8x8 pattern fill (`<a:pattFill>`).
    Pattern(&'a PatternFill),
}

/// Resolves `fill` for `category` into a [`BarPaint`] against `theme`, a solid color as the
/// target paints it (`quirks`), or `None` when a solid fill has no color.
fn bar_paint<'a>(
    fill: &'a SeriesFill,
    category: i64,
    (theme, quirks): (&ShapeTheme, &Quirks),
) -> Option<BarPaint<'a>> {
    let color = match fill {
        SeriesFill::Color(color) => color,
        SeriesFill::Gradient(gradient) => return Some(BarPaint::Gradient(gradient)),
        SeriesFill::Pattern(pattern) => return Some(BarPaint::Pattern(pattern)),
        SeriesFill::None => return None,
        SeriesFill::Points(colors) => colors.get(usize::try_from(category).ok()?)?,
        SeriesFill::BarPoints { points, .. } => {
            match points.get(usize::try_from(category).ok()?)? {
                BarPointFill::Color(color) => color,
                BarPointFill::Pattern(pattern) => return Some(BarPaint::Pattern(pattern)),
                BarPointFill::None => return None,
            }
        }
    };
    let color = color.resolve(&theme.colors)?;
    Some(BarPaint::Color(decisions::translucent_paint(quirks, color)))
}

/// Paints one bar rectangle, gradient, or pattern group from its `run` and `values` edges.
fn bar_paint_item(
    direction: BarDirection,
    run: (Length, Length),
    values: (Length, Length),
    (paint, theme): (BarPaint<'_>, &ShapeTheme),
) -> Option<Item> {
    match paint {
        BarPaint::Color(paint) => {
            Some(paint.layered_item(Item::Rect(direction.rect(run, values, paint.color))))
        }
        BarPaint::Gradient(gradient) => gradient
            .item(direction.corners(run, values), &theme.colors)
            .map(Item::Gradient),
        BarPaint::Pattern(pattern) => pattern_item(
            rect_commands(&direction.rect(run, values, Rgb::WHITE))?,
            pattern,
            theme,
        ),
    }
}

/// Appends four non-overlapping axis-aligned rectangles stroking `rect`'s perimeter centered on
/// its edges at `width` in `paint`, laid over what is under them as one stroke
/// ([`SolidPaint::layered`]).
pub(super) fn push_rect_outline(
    rect: Edges<Length>,
    paint: SolidPaint,
    width: Length,
    items: &mut Vec<Item>,
) {
    if width <= Length::ZERO || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let color = paint.color;
    let half = width.div_toward_zero(2);
    let other_half = width - half;
    let outer_left = rect.left - half;
    let outer_width = (rect.right + other_half) - outer_left;
    let mut sides = Vec::new();
    sides.push(Item::Rect(Rect {
        x: outer_left,
        y: rect.top - half,
        width: outer_width,
        height: width,
        color,
    }));
    sides.push(Item::Rect(Rect {
        x: outer_left,
        y: rect.bottom - half,
        width: outer_width,
        height: width,
        color,
    }));
    let inner_top = rect.top + other_half;
    let inner_height = (rect.bottom - half) - inner_top;
    if inner_height > Length::ZERO {
        sides.push(Item::Rect(Rect {
            x: outer_left,
            y: inner_top,
            width,
            height: inner_height,
            color,
        }));
        sides.push(Item::Rect(Rect {
            x: rect.right - half,
            y: inner_top,
            width,
            height: inner_height,
            color,
        }));
    }
    items.extend(paint.layered(sides));
}

/// Appends the solid fill of `look` across `rect` when `look` carries a resolvable fill, as the
/// target paints it (`quirks`, [`decisions::translucent_paint`]).
pub(super) fn push_box_fill(
    look: &ShapeLook,
    rect: Edges<Length>,
    (theme, quirks): (&ShapeTheme, &Quirks),
    items: &mut Vec<Item>,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let mut filled = Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
        color: Rgb::WHITE,
    };
    if let Some(pattern) = look.pattern() {
        items.extend(
            rect_commands(&filled).and_then(|commands| pattern_item(commands, pattern, theme)),
        );
    } else if let Some(color) = look.fill(theme) {
        let paint = decisions::translucent_paint(quirks, color);
        filled.color = paint.color;
        items.push(paint.layered_item(Item::Rect(filled)));
    }
}

/// Appends the centered perimeter stroke of `look` around `rect` when `look` carries a line, as
/// the target paints it (`quirks`, [`decisions::translucent_paint`]).
pub(super) fn push_box_border(
    look: &ShapeLook,
    rect: Edges<Length>,
    (theme, quirks): (&ShapeTheme, &Quirks),
    items: &mut Vec<Item>,
) {
    if let Some((rgb, opacity, width)) = look.line(theme) {
        let paint = decisions::translucent_paint(quirks, (rgb, opacity));
        push_rect_outline(rect, paint, width, items);
    }
}

/// How the border of a text's box is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoxBorder {
    /// As one line, whatever its dash.
    Undashed,
    /// In its dash.
    Dashed,
}

/// Appends the border of [`push_box_border`] in the dash of the line of `look`, whose first dash
/// starts at the bottom left corner and runs along the bottom.
fn push_dashed_border(
    look: &ShapeLook,
    rect: Edges<Length>,
    (theme, quirks): (&ShapeTheme, &Quirks),
    items: &mut Vec<Item>,
) {
    if !look.has_dash() {
        return push_box_border(look, rect, (theme, quirks), items);
    }
    let Some((rgb, opacity, width)) = look.line(theme) else {
        return;
    };
    let around = [
        (rect.left, rect.bottom),
        (rect.right, rect.bottom),
        (rect.right, rect.top),
        (rect.left, rect.top),
        (rect.left, rect.bottom),
    ]
    .map(|(x, y)| Point { x, y });
    let paint = decisions::translucent_paint(quirks, (rgb, opacity));
    let commands = look.polyline(&around, width, (StrokeCap::Flat, theme));
    items.push(paint.layered_item(path(commands, paint.color)));
}

/// The path of `commands` filled with `pattern` as a shape's pattern fill is, with its colors
/// resolved against `theme`, or `None` when a color does not resolve.
pub(super) fn pattern_item(
    commands: Vec<PathCommand>,
    pattern: &PatternFill,
    theme: &ShapeTheme,
) -> Option<Item> {
    let image = super::pattern_fills::picture(pattern, &theme.colors)?;
    Some(super::pattern_fills::tiling(
        commands,
        FillRule::NonZero,
        image,
    ))
}

/// The outline of the rectangle `rect`, or `None` when it has no area.
pub(super) fn rect_commands(rect: &Rect) -> Option<Vec<PathCommand>> {
    if rect.width <= Length::ZERO || rect.height <= Length::ZERO {
        return None;
    }
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    Some(vec![
        PathCommand::MoveTo(Point { x: left, y: top }),
        PathCommand::LineTo(Point { x: right, y: top }),
        PathCommand::LineTo(Point {
            x: right,
            y: bottom,
        }),
        PathCommand::LineTo(Point { x: left, y: bottom }),
        PathCommand::Close,
    ])
}

/// What a chart's numbers ask of its automatic value axis ([`ValueAxis::of`]), each a count of
/// 10^`exponent`.
struct AxisNeeds {
    /// The power of ten that the counts count.
    exponent: i32,
    /// The lowest value that the axis must reach: the smallest value with its headroom.
    low: i128,
    /// The highest value that the axis must reach: the largest value with its headroom.
    high: i128,
    /// What the axis sets: its lowest value, its highest value and its major unit.
    set: [Option<i128>; 3],
}

impl AxisNeeds {
    /// The needs of `values` with what the axis sets `set`, counted [`HEADROOM_PLACES`] below
    /// the lowest power of ten of their numbers; when `clamp_unit` is set, automatic ends stay
    /// within `[-1, 1]`; without `headroom`, the automatic ends are the values' own, or zero.
    fn of(
        values: impl Iterator<Item = Decimal> + Clone,
        set: SetScale,
        (clamp_unit, headroom, allow_nonzero): (bool, bool, bool),
    ) -> Option<Self> {
        let all = values
            .clone()
            .chain(set.min)
            .chain(set.max)
            .chain(set.major_unit);
        let min_exp = all.clone().map(|d| d.exponent).min()?;
        let max_top = all
            .filter(|d| d.digits != 0)
            .map(decimal_top_power)
            .chain(clamp_unit.then_some(0))
            .max();
        let clamped_min = max_top.map_or(min_exp, |top| {
            min_exp.max(top.saturating_sub(DECIMAL_SCALE_PRECISION))
        });
        let base_exp = if clamp_unit {
            clamped_min.min(0)
        } else {
            clamped_min
        };
        let exponent = base_exp.checked_sub_unsigned(HEADROOM_PLACES)?;
        let count = |d: Decimal| scale_decimal_to(d, exponent);
        let counts = values.map(count).collect::<Option<Vec<_>>>()?;
        let (least, most) = (*counts.iter().min()?, *counts.iter().max()?);
        let set_count = |d: Option<Decimal>| d.map_or(Some(None), |d| count(d).map(Some));
        let set_min = set_count(set.min)?;
        let set_max = set_count(set.max)?;
        let set_unit = set_count(set.major_unit)?;
        let (low, high) = if headroom {
            need_bounds(
                (least, most),
                (set_min, set_max),
                (exponent, clamp_unit, allow_nonzero),
            )?
        } else {
            (least.min(0), most.max(0))
        };
        Some(Self {
            exponent,
            low,
            high,
            set: [set_min, set_max, set_unit],
        })
    }

    /// The major unit, and the axis' lowest and highest values and the units between them at
    /// it: the set unit, or the smallest automatic one at which the axis takes at most `most`
    /// units.
    fn unit_and_ends(&self, most: i64) -> Option<(i128, (i128, i128, i128))> {
        if let [_, _, Some(unit)] = self.set {
            return Some((unit, self.ends(unit)?));
        }
        (0_u32..)
            .map_while(|power| i128::from(TENTHS).checked_pow(power))
            .flat_map(|power| {
                CHART_AXIS_UNITS.map(|multiple| power.checked_mul(i128::from(multiple)))
            })
            .map_while(std::convert::identity)
            .find_map(|unit| {
                let ends = self.ends(unit)?;
                (ends.2 <= i128::from(most)).then_some((unit, ends))
            })
    }

    /// The axis' lowest and highest values at `unit`, each the set one or the needed one
    /// rounded out to whole units from the lowest, and the units between them, rounded up;
    /// `None` when the highest does not lie above the lowest.
    fn ends(&self, unit: i128) -> Option<(i128, i128, i128)> {
        let [set_low, set_high, _] = self.set;
        let low = set_low.map_or_else(|| self.low.div_euclid(unit).checked_mul(unit), Some)?;
        let high = set_high.map_or_else(
            || low.checked_add(units_up(self.high.checked_sub(low)?, unit)?.checked_mul(unit)?),
            Some,
        )?;
        let units = units_up(high.checked_sub(low)?, unit)?;
        (high > low).then_some((low, high, units))
    }

    /// A count as a decimal, without the count's trailing zeros: a cache that writes a value
    /// with 17 digits, such as `4.4000000000000004`, counts every value at a power of ten so
    /// low that the axis' ends, as counts, need more digits than a decimal holds, and only
    /// their zeros do.
    fn decimal(&self, digits: i128) -> Option<Decimal> {
        let ten = i128::from(TENTHS);
        let (mut digits, mut exponent) = (digits, self.exponent);
        while digits != 0 && digits % ten == 0 {
            digits /= ten;
            exponent = exponent.checked_add(1)?;
        }
        Some(
            Decimal {
                digits: i64::try_from(digits).ok()?,
                exponent,
            }
            .normalized(),
        )
    }
}

/// The most major units whose labels' single lines, each `line` high, fit a plot area of
/// `height` less [`CHART_AXIS_LABEL_ROOM`]: at least one, and at most [`CHART_AXIS_STEPS`].
fn room_units(height: Length, line: Length) -> i64 {
    if line <= Length::ZERO {
        return CHART_AXIS_STEPS;
    }
    (height - CHART_AXIS_LABEL_ROOM)
        .units()
        .div_euclid(line.units())
        .clamp(1, CHART_AXIS_STEPS)
}

/// The most major units of a deleted value axis whose chart text's single line is `line` high,
/// in a plot area of `height` without category labels below it: as many as leave room for
/// [`CHART_DELETED_AXIS_LINES`] more lines, at least one, and at most [`CHART_AXIS_STEPS`].
fn deleted_room_units(height: Length, line: Length) -> i64 {
    if line <= Length::ZERO {
        return CHART_AXIS_STEPS;
    }
    (height.units().div_euclid(line.units()) - CHART_DELETED_AXIS_LINES).clamp(1, CHART_AXIS_STEPS)
}

/// The units of `unit` in `span`, rounded up.
fn units_up(span: i128, unit: i128) -> Option<i128> {
    Some(span.checked_add(unit.checked_sub(1)?)?.div_euclid(unit))
}

/// The headroom of [`CHART_AXIS_HEADROOM`] over a distance between values.
fn headroom(span: i128) -> Option<i128> {
    Some(span.checked_mul(i128::from(CHART_AXIS_HEADROOM - THOUSANDTHS))? / i128::from(THOUSANDTHS))
}

/// Whether positive `(inner, outer)` strictly exceeds [`CHART_AXIS_NONZERO_RATIO`] (`5/6`).
fn exceeds_nonzero_ratio(inner: i128, outer: i128) -> Option<bool> {
    let [num, den] = CHART_AXIS_NONZERO_RATIO.map(i128::from);
    Some(inner > 0 && outer > inner && inner.checked_mul(den)? > outer.checked_mul(num)?)
}

/// Computes positive non-zero `(low_need, high_need)` when `least / eff_most > 5/6`:
/// `least - (eff_most - least) / 2` and `most + headroom(most - least)`.
fn nonzero_positive_bounds((least, most): (i128, i128), eff_most: i128) -> Option<(i128, i128)> {
    let low = least.checked_sub(eff_most.checked_sub(least)?.div_euclid(2))?;
    let high = most.checked_add(headroom(most.checked_sub(least)?)?)?;
    Some((low, high))
}

/// Computes automatic `(low, high)` bounds with headroom before optional `[-1, 1]` clamping.
fn raw_need_bounds(
    (least, most): (i128, i128),
    (set_min, set_max): (Option<i128>, Option<i128>),
    allow_nonzero: bool,
) -> Option<(i128, i128)> {
    let eff_most = set_max.unwrap_or(most);
    if allow_nonzero && set_min.is_none() && exceeds_nonzero_ratio(least, eff_most)? {
        return nonzero_positive_bounds((least, most), eff_most);
    }
    let eff_least = set_min.unwrap_or(least);
    if allow_nonzero
        && set_max.is_none()
        && exceeds_nonzero_ratio(most.checked_neg()?, eff_least.checked_neg()?)?
    {
        let (high_neg, low_neg) = nonzero_positive_bounds(
            (most.checked_neg()?, least.checked_neg()?),
            eff_least.checked_neg()?,
        )?;
        return Some((low_neg.checked_neg()?, high_neg.checked_neg()?));
    }
    Some((
        low_need(least, set_max.unwrap_or_else(|| most.max(0)))?,
        high_need(most, set_min.unwrap_or_else(|| least.min(0)))?,
    ))
}

/// Automatic `(low, high)` bounds with headroom, applying [`CHART_AXIS_NONZERO_RATIO`] (`5/6`) on
/// unstacked single-sign data (`allow_nonzero`) and explicit-bound headroom (`set_min` / `set_max`),
/// optionally clamped to `[-1, 1]` at `exponent`.
fn need_bounds(
    data: (i128, i128),
    explicit: (Option<i128>, Option<i128>),
    (exponent, clamp_unit, allow_nonzero): (i32, bool, bool),
) -> Option<(i128, i128)> {
    let (low, high) = raw_need_bounds(data, explicit, allow_nonzero)?;
    if !clamp_unit {
        return Some((low, high));
    }
    let one = ten_power(0, exponent)?;
    Some((low.max(-one), high.min(one)))
}

/// The highest value that an axis must reach for values up to `most` above `base_low`: the
/// largest value and its headroom over `most - base_low`, and zero when no value is above zero.
fn high_need(most: i128, base_low: i128) -> Option<i128> {
    if most > 0 {
        most.checked_add(headroom(most.checked_sub(base_low)?.max(0))?)
    } else {
        Some(0)
    }
}

/// The lowest value that an axis must reach for values down to `least` below `base_high`: the
/// smallest value less its headroom over `base_high - least`, and zero when no value is below zero.
fn low_need(least: i128, base_high: i128) -> Option<i128> {
    if least < 0 {
        least.checked_sub(headroom(base_high.checked_sub(least)?.max(0))?)
    } else {
        Some(0)
    }
}

/// Zero as a decimal.
pub(super) const ZERO: Decimal = Decimal {
    digits: 0,
    exponent: 0,
};

/// The non-blank values of the chart's series, all together.
fn values(chart: &Columns) -> impl Iterator<Item = Decimal> + Clone + '_ {
    chart
        .series
        .iter()
        .flat_map(|s| s.values.iter().copied().flatten())
}

/// The value-axis inputs from `chart`'s bar series: stacked outer ends when `stacked` is set,
/// else raw non-blank bar values.
fn axis_bar_values(chart: &Columns, stacked: bool) -> Option<Vec<Decimal>> {
    let mut vals: Vec<Decimal> = if stacked {
        bars::stacked_segments(chart)?.outer_ends().collect()
    } else {
        chart
            .bar_series()
            .iter()
            .flat_map(|s| s.values.iter().copied().flatten())
            .collect()
    };
    vals.extend(extra_axis_values(chart, &(0..chart.bar_series().len())));
    Some(vals)
}

/// The values that the error bars and the trendlines of the series `series` of `chart` add to
/// those of their value axis.
fn extra_axis_values(chart: &Columns, series: &Range<usize>) -> Vec<Decimal> {
    let mut values = error_bars::error_bar_axis_values(chart, series);
    values.extend(trendlines::trend_axis_values(chart, series));
    values
}

/// Value-axis inputs for the line series `range` of `chart` under `stacking`: stacked cumulative
/// values when stacked, else raw non-blank values, and those of their error bars and trendlines.
fn line_slice_axis_values(
    (chart, range): (&Columns, Range<usize>),
    stacking: BarStacking,
) -> Option<Vec<Decimal>> {
    let series = chart.series.get(range.clone()).unwrap_or_default();
    let mut vals: Vec<Decimal> = if stacking == BarStacking::Clustered {
        series
            .iter()
            .flat_map(|s| s.values.iter().copied().flatten())
            .collect()
    } else {
        bars::group_stacked_line_values(series, stacking, chart.categories)?
            .into_iter()
            .flatten()
            .flatten()
            .collect()
    };
    vals.extend(extra_axis_values(chart, &range));
    Some(vals)
}

/// Selects the value axis for line series `index` (`secondary` for the second `<c:lineChart>`
/// group in a dual-axis line chart, `primary` otherwise).
pub(super) fn line_axis_for<'a>(
    chart: &Columns,
    index: usize,
    primary: &'a ValueAxis,
    secondary: Option<&'a ValueAxis>,
) -> &'a ValueAxis {
    match chart.group {
        ChartGroup::Lines {
            secondary: Some((start, _)),
            ..
        } if index >= start => secondary.unwrap_or(primary),
        _ => primary,
    }
}

/// The value-axis inputs from `chart`'s line series: cumulative stacked values when `stacked` is
/// set, else raw non-blank line values, and those of their error bars and trendlines.
fn axis_line_values(chart: &Columns, stacked: bool) -> Option<Vec<Decimal>> {
    let mut vals: Vec<Decimal> = if stacked {
        bars::stacked_line_values(chart)?
            .into_iter()
            .flatten()
            .flatten()
            .collect()
    } else {
        chart
            .line_series()
            .iter()
            .flat_map(|s| s.values.iter().copied().flatten())
            .collect()
    };
    let offset = chart.bar_series().len();
    vals.extend(extra_axis_values(chart, &(offset..chart.series.len())));
    Some(vals)
}

/// `a` + `b`, with as many of its highest digits as a decimal holds ([`within_digits`]).
pub(super) fn sum(a: Decimal, b: Decimal) -> Option<Decimal> {
    if a.digits == 0 {
        return Some(b.normalized());
    }
    if b.digits == 0 {
        return Some(a.normalized());
    }
    let max_top = decimal_top_power(a).max(decimal_top_power(b));
    let low = a
        .exponent
        .min(b.exponent)
        .max(max_top.saturating_sub(DECIMAL_SCALE_PRECISION));
    let total = scale_decimal_to(a, low)?.checked_add(scale_decimal_to(b, low)?)?;
    let (digits, exponent) = within_digits(total, low)?;
    Some(Decimal { digits, exponent }.normalized())
}

/// `digits` × 10^`exponent` with as many of its highest digits as 64 bits hold, the rest
/// rounded half away from zero: a cache's 17 digits of a value and a value of other powers of
/// ten can sum to more.
pub(super) fn within_digits(digits: i128, exponent: i32) -> Option<(i64, i32)> {
    let fits = |drop: u32| {
        i128::from(TENTHS)
            .checked_pow(drop)
            .and_then(|power| digits.checked_div(power))
            .is_some_and(|kept| i64::try_from(kept).is_ok())
    };
    let drop = (0..=u32::MAX).find(|&drop| fits(drop))?;
    let power = i128::from(TENTHS).checked_pow(drop)?;
    let rest = digits.checked_rem(power)?.checked_abs()?;
    let away = if rest.checked_mul(2)? >= power {
        digits.signum()
    } else {
        0
    };
    let kept = digits.checked_div(power)?.checked_add(away)?;
    Some((
        i64::try_from(kept).ok()?,
        exponent.checked_add(i32::try_from(drop).ok()?)?,
    ))
}

/// −`value`, or `None` for the lowest digits, which have no opposite.
pub(super) fn negated(value: Decimal) -> Option<Decimal> {
    Some(Decimal {
        digits: value.digits.checked_neg()?,
        exponent: value.exponent,
    })
}

/// `value` × `length` / `whole` for two decimals, rounded toward zero. The product of the
/// decimals counts in `i128`, beyond the range of a length.
pub(super) fn share(length: Length, value: Decimal, whole: Decimal) -> Option<Length> {
    if whole.digits == 0 {
        return None;
    }
    if value.digits == 0 || length == Length::ZERO {
        return Some(Length::ZERO);
    }
    let len_digits = i32::try_from(length.units().unsigned_abs().ilog10()).unwrap_or(0) + 1;
    let val_top = decimal_top_power(value);
    let whole_top = decimal_top_power(whole);
    if val_top.saturating_add(len_digits) < whole_top {
        return Some(Length::ZERO);
    }
    let max_top = val_top.max(whole_top);
    let prec =
        (i128::MAX.ilog10().cast_signed() - len_digits - 2).clamp(1, DECIMAL_SCALE_PRECISION);
    let low = value
        .exponent
        .min(whole.exponent)
        .max(max_top.saturating_sub(prec));
    let numerator = i128::from(length.units()).checked_mul(scale_decimal_to(value, low)?)?;
    let denominator = scale_decimal_to(whole, low)?;
    i64::try_from(numerator.checked_div(denominator)?)
        .ok()
        .map(Length::from_units)
}

/// A path item filled under the nonzero rule.
fn path(commands: Vec<PathCommand>, color: Rgb) -> Item {
    Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    })
}

/// The width that `width` gives: its own, or `styles` times the width of the theme's first line
/// style for the chart style's. `None` when the theme has no first line style.
fn line_width(width: StyleWidth, theme: &ShapeTheme, styles: i64) -> Option<Length> {
    match width {
        StyleWidth::Set(width) => Some(width),
        StyleWidth::Automatic => theme.line_width(1)?.checked_mul(styles),
    }
}

/// The items of each contiguous run of two or more non-blank points of a series line in `look`,
/// `width` wide, in `paint` and inside `clip` when there is one. An isolated point between blanks
/// draws no line stroke. `None` when a run's outlines have none ([`line_commands`]).
fn line_runs_items(
    look: &LineLook,
    points: &[Option<(Point, Point)>],
    empty_date_slots: Option<&[bool]>,
    width: Option<Length>,
    (paint, clip): (SolidPaint, Option<&GroupClip>),
) -> Option<Vec<Item>> {
    let filtered: Vec<Option<(Point, Point)>>;
    let slice = if let Some(empty) = empty_date_slots {
        filtered = points
            .iter()
            .enumerate()
            .filter(|(slot, _)| !empty.get(*slot).copied().unwrap_or(false))
            .map(|(_, &pt)| pt)
            .collect();
        filtered.as_slice()
    } else {
        points
    };
    let mut items = Vec::new();
    for run in slice.split(Option::is_none) {
        let drawn: Vec<Point> = run
            .iter()
            .filter_map(|point| point.map(|(drawn, _)| drawn))
            .collect();
        if drawn.len() >= 2 {
            items.extend(line_item(look, drawn, width, (paint, clip))?);
        }
    }
    Some(items)
}

/// The items of the series line of `look` through `points`, `width` wide, in `paint` and
/// inside `clip` when there is one: none for a series without a line, and `None` when its
/// outlines have none ([`line_commands`]).
fn line_item(
    look: &LineLook,
    points: Vec<Point>,
    width: Option<Length>,
    (paint, clip): (SolidPaint, Option<&GroupClip>),
) -> Option<Vec<Item>> {
    let Some(width) = width else {
        return Some(Vec::new());
    };
    let points = smooth::form_points(look.form, points);
    let line = paint.layered_item(path(line_commands(&points, width, look)?, paint.color));
    Some(vec![match clip {
        Some(clip) => Item::Group(Group::of_page(vec![line], clip.clone())),
        None => line,
    }])
}

/// The outlines of the series line of `look` through `points`, `width` wide, with round caps
/// and round joins: one line or the bands of its compound type ([`compound_edges`]), whole or
/// cut into the dashes of its dash. `None` when the dashes would be more than
/// [`MAX_CHART_LINE_DASHES`].
fn line_commands(points: &[Point], width: Length, look: &LineLook) -> Option<Vec<PathCommand>> {
    let half = width.div_toward_zero(2);
    let edges = compound_edges(look.compound, half);
    match (look.dash, edges.is_empty()) {
        (None, true) => Some(stroke::round_line(points, half)),
        (None, false) => Some(stroke::compound_round_line(points, half, &edges)),
        (Some(dash), _) => stroke::compound_round_dashes(
            points,
            half,
            &edges,
            &dash_lengths(dash, width)?,
            MAX_CHART_LINE_DASHES,
        ),
    }
}

/// The signed distances of the edges of the bands of a series line of the compound type
/// `compound`, `half` thick on each side, across it toward the normal `(-dy, dx)` of its
/// direction, two for each band in turn: the parts of a straight compound line
/// ([`compound_parts`]) from `-half` to `half`, each edge cut toward zero as a straight compound
/// line's. None for one line.
fn compound_edges(compound: CompoundLine, half: Length) -> Vec<Length> {
    let parts = compound_parts(compound);
    let total: i64 = parts.iter().sum();
    if parts.len() < 2 || total <= 0 {
        return Vec::new();
    }
    let mut used = 0;
    let mut edges = Vec::with_capacity(parts.len() + 1);
    for (index, part) in parts.iter().enumerate() {
        let low = (half * (2 * used)).div_toward_zero(total) - half;
        used += part;
        if index % 2 == 0 {
            edges.extend([low, (half * (2 * used)).div_toward_zero(total) - half]);
        }
    }
    edges
}

/// The lengths along a series line of the preset dash `dash` that are on and off in turn, for a
/// line `width` wide: the preset's dashes and gaps in widths of the line, each dash one width
/// shorter and each gap one width longer, so that a dash with its round caps covers its length
/// and a dot is a dash of length 0. `None` when a length leaves `Length`.
// quirk: ChartLineStrokes::StyleRound (src/quirks.rs)
fn dash_lengths(dash: LineDash, width: Length) -> Option<Vec<Length>> {
    (0..)
        .zip(dash.pattern())
        .map(|(index, &widths)| {
            let length = width.checked_mul(widths)?;
            if index % 2 == 0 {
                length.checked_sub(width)
            } else {
                length.checked_add(width)
            }
        })
        .collect()
}

/// The size of a marker: its own, or the chart style's, [`CHART_STYLE_MARKER_BASE`] points and
/// [`CHART_STYLE_MARKER_LINES`] times the width of the theme's first line style, cut to a whole
/// point.
fn marker_size(marker: &Marker, theme: &ShapeTheme) -> Option<Length> {
    if let Some(size) = marker.size {
        return Some(size);
    }
    let size = Length::from_points(CHART_STYLE_MARKER_BASE)?
        + theme.line_width(1)?.checked_mul(CHART_STYLE_MARKER_LINES)?;
    Length::from_points(size.units() / Length::UNITS_PER_POINT)
}

/// The kinds of a marker's parts, which take their size and their place on the layout device's
/// dots each in their own way ([`marker_span`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerPart {
    /// A square or a circle.
    Whole,
    /// A diamond, a triangle, or the box of an x or a star.
    Even,
    /// The lines of an x or a star.
    Lines,
}

/// The start and the length of a marker's part on one axis of `device`, for a marker `size`
/// across whose outline is an odd number of dots wide (`odd_outline`) or not, around the series
/// point's exact place `point` on that axis. The marker's middle is the dot nearest to the
/// point; under an odd outline, the middle of the dot that holds the point, and for a point on
/// a dot the dot after it (`after`, across) or before it (down). With the size in whole dots, a
/// half up: a square or a circle is that size, one dot less under an odd outline, and starts
/// half the size in dots, a half up, before the middle; a diamond, a triangle and a box are the
/// size made even downward, around the middle; the lines of an x or a star are as long as the
/// box, one dot longer under an odd outline, around the middle.
fn marker_span(
    device: &Device,
    part: MarkerPart,
    size: Length,
    odd_outline: bool,
    (point, after): (Length, bool),
) -> (Length, Length) {
    let whole = device.count(size, Rounding::HalfUp);
    let half_dot = device.dots(1).div_toward_zero(2);
    let middle = match (odd_outline, after) {
        (false, _) => device.snap(point),
        (true, true) => device.dots(device.count(point, Rounding::Down)) + half_dot,
        (true, false) => device.dots(device.count(point, Rounding::Up)) - half_dot,
    };
    let odd = i64::from(odd_outline);
    let even = whole.div_euclid(2);
    let (reach, length) = match part {
        MarkerPart::Whole => (
            device.dots(device.count(size.div_toward_zero(2), Rounding::HalfUp)),
            device.dots(whole - odd),
        ),
        MarkerPart::Even => (device.dots(even), device.dots(even * 2)),
        MarkerPart::Lines => (
            device.dots(even) + if odd_outline { half_dot } else { Length::ZERO },
            device.dots(even * 2 + odd),
        ),
    };
    (middle - reach, length)
}

/// Interior paint of a chart marker: solid RGB or a linear gradient resolved against `theme`.
#[derive(Clone, Copy)]
enum MarkerPaint<'a> {
    Solid(SolidPaint),
    Gradient(
        &'a LinearGradient,
        &'a f_office_drawingml::color::SchemeColors,
    ),
}

impl MarkerPaint<'_> {
    /// Emits the filled interior item for `commands` inside `bounds`.
    fn fill_item(self, commands: Vec<PathCommand>, bounds: (Point, Point)) -> Option<Item> {
        match self {
            Self::Solid(paint) => Some(paint.layered_item(path(commands, paint.color))),
            Self::Gradient(gradient, colors) => gradient
                .fill_path(commands, FillRule::NonZero, bounds, colors)
                .map(Item::Gradient),
        }
    }
}

/// The items of `marker` at a series point whose exact place is `point`: its fill, then its
/// outline with flat ends and round joins when it has one, each in its own color or the
/// series' (`series`, as the file gives it and as drawn), each as the target paints it
/// (`quirks`, [`decisions::translucent_paint`]), on the dots of `device` as [`marker_span`]
/// places each part. The x and the star are strokes of the outline without a fill, over a
/// filled and outlined square box when the marker has a fill of its own.
fn marker_items(
    marker: &Marker,
    point: Point,
    series: (&DrawColor, SolidPaint),
    (theme, quirks): (&ShapeTheme, &Quirks),
    device: &Device,
) -> Vec<Item> {
    let resolved = |color: &Option<DrawColor>| match color {
        Some(color) => color
            .resolve(&theme.colors)
            .map(|color| decisions::translucent_paint(quirks, color)),
        None => Some(series.1),
    };
    let outline = match &marker.outline {
        Some(outline) => match (
            resolved(&outline.color),
            line_width(outline.width, theme, 1),
        ) {
            (Some(color), Some(width)) => Some((color, width)),
            _ => return Vec::new(),
        },
        None => None,
    };
    let Some(size) = marker_size(marker, theme) else {
        return Vec::new();
    };
    let interior = match &marker.gradient {
        Some(gradient) => MarkerPaint::Gradient(gradient, &theme.colors),
        None => match resolved(&marker.fill) {
            Some(color) => MarkerPaint::Solid(color),
            None => return Vec::new(),
        },
    };
    let width = outline.map_or(Length::ZERO, |(_, width)| width);
    let w = width.div_toward_zero(2);
    let edge = outline.map(|(color, _)| (color, w));
    let odd_outline = device.count(width, Rounding::HalfUp).rem_euclid(2) == 1;
    let span = |part: MarkerPart| {
        let (left, across) = marker_span(device, part, size, odd_outline, (point.x, true));
        let (top, down) = marker_span(device, part, size, odd_outline, (point.y, false));
        (
            Point { x: left, y: top },
            Point {
                x: left + across,
                y: top + down,
            },
        )
    };
    let middle = |(a, b): (Point, Point)| Point {
        x: a.x + (b.x - a.x).div_toward_zero(2),
        y: a.y + (b.y - a.y).div_toward_zero(2),
    };
    let square =
        |(a, b): (Point, Point)| vec![a, Point { x: b.x, y: a.y }, b, Point { x: a.x, y: b.y }];
    match marker.symbol {
        MarkerSymbol::Circle => {
            let (a, b) = span(MarkerPart::Whole);
            let (center, r) = (middle((a, b)), (b.x - a.x).div_toward_zero(2));
            circle_items(center, r, interior, edge)
        }
        MarkerSymbol::X | MarkerSymbol::Star => {
            let box_span = span(MarkerPart::Even);
            let mut items = if marker.fill.is_some() || marker.gradient.is_some() {
                outlined(&square(box_span), box_span, interior, edge)
            } else {
                Vec::new()
            };
            if let Some((paint, _)) = outline {
                let (a, b) = span(MarkerPart::Lines);
                items.push(paint.layered_item(path(
                    cross_marker_commands((a, b), marker.symbol == MarkerSymbol::Star, w),
                    paint.color,
                )));
            }
            items
        }
        MarkerSymbol::Square => {
            let b = span(MarkerPart::Whole);
            outlined(&square(b), b, interior, edge)
        }
        MarkerSymbol::Diamond => {
            let (a, b) = span(MarkerPart::Even);
            let m = middle((a, b));
            let corners = [
                Point { x: m.x, y: a.y },
                Point { x: b.x, y: m.y },
                Point { x: m.x, y: b.y },
                Point { x: a.x, y: m.y },
            ];
            outlined(&corners, (a, b), interior, edge)
        }
        MarkerSymbol::Triangle => {
            let (a, b) = span(MarkerPart::Even);
            let corners = [
                Point {
                    x: middle((a, b)).x,
                    y: a.y,
                },
                b,
                Point { x: a.x, y: b.y },
            ];
            outlined(&corners, (a, b), interior, edge)
        }
    }
}

/// Stroke bands for an `X` or `Star` marker inside `(a, b)` with half-width `w`.
fn cross_marker_commands((a, b): (Point, Point), star: bool, w: Length) -> Vec<PathCommand> {
    let mut strokes = vec![(a, b), (Point { x: a.x, y: b.y }, Point { x: b.x, y: a.y })];
    if star {
        let x = a.x + (b.x - a.x).div_toward_zero(2);
        strokes.push((Point { x, y: a.y }, Point { x, y: b.y }));
    }
    strokes
        .into_iter()
        .filter_map(|(from, to)| stroke::band(from, to, w))
        .flatten()
        .collect()
}

/// The items of a circle marker around `center` with the radius `r`: a disc filled with `paint`,
/// then, when `edge` gives its paint and half width, a ring that wide on each side of its edge
/// in that paint, or one wider disc when an opaque solid fill matches the outline's paint.
fn circle_items(
    center: Point,
    r: Length,
    paint: MarkerPaint<'_>,
    edge: Option<(SolidPaint, Length)>,
) -> Vec<Item> {
    let bounds = (
        Point {
            x: center.x - r,
            y: center.y - r,
        },
        Point {
            x: center.x + r,
            y: center.y + r,
        },
    );
    let Some((edge_paint, w)) = edge else {
        return paint
            .fill_item(stroke::disc(center, r).to_vec(), bounds)
            .into_iter()
            .collect();
    };
    if matches!(paint, MarkerPaint::Solid(fill) if fill == edge_paint && fill.opacity >= Opacity::FULL)
    {
        return vec![path(stroke::disc(center, r + w).to_vec(), edge_paint.color)];
    }
    let mut ring = stroke::disc(center, r + w).to_vec();
    ring.extend(stroke::disc(center, r - w));
    let mut items: Vec<Item> = paint
        .fill_item(stroke::disc(center, r).to_vec(), bounds)
        .into_iter()
        .collect();
    items.push(edge_paint.layered_item(Item::Path(PathItem {
        commands: ring,
        color: edge_paint.color,
        fill_rule: FillRule::EvenOdd,
    })));
    items
}

/// The shape of `corners` filled with `paint` over `bounds`, then, when `edge` gives its paint
/// and half width, its outline that wide on each side of its edge, with round joins, in that
/// paint.
fn outlined(
    corners: &[Point],
    bounds: (Point, Point),
    paint: MarkerPaint<'_>,
    edge: Option<(SolidPaint, Length)>,
) -> Vec<Item> {
    let mut shape: Vec<PathCommand> = corners
        .iter()
        .enumerate()
        .map(|(index, &corner)| {
            if index == 0 {
                PathCommand::MoveTo(corner)
            } else {
                PathCommand::LineTo(corner)
            }
        })
        .collect();
    shape.push(PathCommand::Close);
    let mut items: Vec<Item> = paint.fill_item(shape, bounds).into_iter().collect();
    if let Some((edge_paint, half)) = edge {
        items.push(
            edge_paint.layered_item(path(stroke::round_outline(corners, half), edge_paint.color)),
        );
    }
    items
}

/// Where the bars of a clustered chart lie along a run `span` long ([`BarDirection`]): one
/// band for each category, and in a band the bars of the series side by side with the overlap
/// between them and the gap shared on both sides of them. The run counts `parts`: in each
/// band, a hundred for each series, less the overlap between two neighbours, plus the gap, all
/// as percentages of a bar's thickness (ECMA-376 Part 1, 21.2.2.75 and 21.2.2.131).
struct Clusters {
    /// The file's gap between the bands, a percentage of a bar's thickness.
    gap: i64,
    /// The file's overlap of two neighbouring bars, a percentage of a bar's thickness.
    overlap: i64,
    /// The count of categories, each a band.
    categories: i64,
    /// The run's length.
    span: Length,
    /// The run's parts.
    parts: i64,
    /// A bar's thickness, a hundred parts.
    thickness: Length,
}

impl Clusters {
    /// The bars of `chart` with the file's gap and overlap `(gap, overlap)` along a run `span`
    /// long. `None` when the file's overlap or gap makes the count of parts leave an `i64`,
    /// when the run has no parts, or when a bar's thickness does not fit in a length.
    fn of(chart: &Columns, (gap, overlap): (i64, i64), span: Length) -> Option<Self> {
        let series = i64::try_from(chart.bar_series().len()).ok()?;
        let categories = i64::try_from(chart.categories).ok()?;
        let overlaps = (series - 1).checked_mul(overlap)?;
        let band = (PERCENT * series).checked_sub(overlaps)?.checked_add(gap)?;
        let parts = categories.checked_mul(band).filter(|&parts| parts > 0)?;
        let thickness = span.checked_mul(PERCENT)?.div_toward_zero(parts);
        Some(Self {
            gap,
            overlap,
            categories,
            span,
            parts,
            thickness,
        })
    }

    /// How far the bar of the series `index` in the category `category` starts from the run's
    /// start. `None` when a product with the file's gap, overlap or counts does not fit in a
    /// length.
    fn start(&self, (category, index): (i64, i64)) -> Option<Length> {
        let band = self
            .span
            .checked_mul(category)?
            .div_toward_zero(self.categories);
        let gap = self
            .span
            .checked_mul(self.gap)?
            .div_toward_zero(self.parts.checked_mul(2)?);
        let beside = self
            .span
            .checked_mul(index)?
            .checked_mul(PERCENT.checked_sub(self.overlap)?)?
            .div_toward_zero(self.parts);
        Some(band + gap + beside)
    }
}

/// Whether a bar chart's items hold all of its data labels ([`DrawnParts::data_labels`]): it has
/// no labels of other kinds, and the labels of its values are drawn (`drawn`) or no series
/// shows them.
fn holds_all_data_labels(chart: &Columns, drawn: bool) -> bool {
    let shows_values = chart
        .series
        .iter()
        .any(|series| matches!(series.labels, SeriesLabels::Values(_)));
    !chart.other_labels && (drawn || !shows_values)
}

/// The lengths of a font's text that place a plot area and its labels: the win line of the
/// labels and the top of their font without a line gap, at their size.
#[derive(Clone, Copy)]
struct LabelLines {
    /// The labels' size, the length of their em.
    size: Length,
    /// The labels' win line.
    line: Length,
    /// The top of the labels' font without a line gap.
    top: Length,
    /// The part of the face's single line above the baseline, which holds the line gap of a
    /// taller hhea line above the top.
    single_top: Length,
    /// The face's single line.
    single_line: Length,
    /// The face's taller line, the taller of its `hhea` line with its gap and its win line,
    /// without the room of a font made for East Asian text.
    taller_line: Length,
}

impl LabelLines {
    /// The part of the top in a band ([`CHART_LINES_BAND_ASCENT_PARTS`]).
    fn top_part(self) -> Length {
        self.top.div_toward_zero(CHART_LINES_BAND_ASCENT_PARTS)
    }

    /// A band of chart text: a line and a part of the top.
    fn band(self) -> Length {
        self.line + self.top_part()
    }

    /// `per_thousand` thousandths of the line.
    fn of_line(self, per_thousand: i64) -> Option<Length> {
        Some(
            self.line
                .checked_mul(per_thousand)?
                .div_toward_zero(THOUSANDTHS),
        )
    }

    /// The room of a legend at the bottom or the top:
    /// [`CHART_LINES_LEGEND_PAD`] and [`CHART_LINES_LEGEND_ROOM`] of the line.
    fn legend_room(self) -> Option<Length> {
        Some(CHART_LINES_LEGEND_PAD + self.of_line(CHART_LINES_LEGEND_ROOM)?)
    }

    /// The distance of the plot area's edge from the frame's top without a title, or
    /// from the legend's room at the bottom when the category labels stand inside the plot
    /// area: [`CHART_LINES_UNTITLED_TOP`], or
    /// [`CHART_LINES_UNTITLED_LABEL_TOP`] and half a line when that is more.
    fn untitled_edge(self) -> Length {
        CHART_LINES_UNTITLED_TOP.max(CHART_LINES_UNTITLED_LABEL_TOP + self.line.div_toward_zero(2))
    }

    /// The gap from the end of each value label to the plot area: half a line
    /// ([`CHART_LINES_LABEL_GAP_LINE`]) and a part of the top.
    fn label_gap(self) -> Option<Length> {
        Some(self.of_line(CHART_LINES_LABEL_GAP_LINE)? + self.top_part())
    }

    /// How far a value label's baseline lies below the place of its value: the em and
    /// the win top less [`CHART_LINES_VALUE_BASELINE_DESCENTS`] win descents, over
    /// [`CHART_LINES_VALUE_BASELINE_PARTS`].
    fn value_baseline(self) -> Option<Length> {
        self.value_baseline_with(CHART_LINES_VALUE_BASELINE_DESCENTS)
    }

    /// How far a value label's baseline lies below the place of its value with `descents` win
    /// descents taken off the em and the win top, over [`CHART_LINES_VALUE_BASELINE_PARTS`].
    fn value_baseline_with(self, descents: i64) -> Option<Length> {
        let descents = (self.line - self.top).checked_mul(descents)?;
        Some((self.size + self.top - descents).div_toward_zero(CHART_LINES_VALUE_BASELINE_PARTS))
    }

    /// How far a category label's baseline lies below the plot area: the win top and
    /// [`CHART_LINES_CATEGORY_TOP_PARTS`] parts of it.
    fn category_baseline(self) -> Option<Length> {
        Some(
            self.top
                + self
                    .top_part()
                    .checked_mul(CHART_LINES_CATEGORY_TOP_PARTS)?,
        )
    }
}

/// The lines of the labels on two sides of a plot area, each at its own size.
#[derive(Clone, Copy)]
struct SideLines {
    /// The lines of the labels at the left (the value labels, also where they stand at the
    /// right), or `None` where the chart draws no such labels: the value labels of a deleted
    /// value axis or of one whose labels are none.
    left: Option<LabelLines>,
    /// The lines of the labels below.
    below: LabelLines,
}

impl SideLines {
    /// Half a line of the labels at the left, or zero without them.
    fn left_half_line(self) -> Length {
        self.left
            .map_or(Length::ZERO, |left| left.line.div_toward_zero(2))
    }

    /// The untitled edge of the labels at the left ([`LabelLines::untitled_edge`]), or
    /// [`CHART_LINES_UNTITLED_TOP`] without them, which take no half line.
    fn untitled_edge(self) -> Length {
        self.left
            .map_or(CHART_LINES_UNTITLED_TOP, LabelLines::untitled_edge)
    }

    /// The gap from the end of the widest label at the left to the plot area
    /// ([`LabelLines::label_gap`]), or `None` without labels at the left.
    fn left_gap(self) -> Option<Length> {
        self.left?.label_gap()
    }
}

/// Which of a drawn chart's parts that a warning can name its items hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DrawnParts {
    /// Whether they hold the axis labels, the title and the legend.
    pub(super) axes_and_legend: bool,
    /// Whether they hold the data labels of every series that shows them.
    pub(super) data_labels: bool,
    /// Whether they hold the outline of each slice of a pie that writes one.
    pub(super) slice_outlines: bool,
    /// What they show of the display units of the value axes.
    pub(super) units: UnitParts,
    /// Which trendlines and error bars of the series they leave out.
    pub(super) extras: LeftOutExtras,
}

impl DrawnParts {
    /// The features of the chart that the items leave out, each as the feature that warns of it.
    pub(super) fn left_out(self) -> impl Iterator<Item = crate::Feature> {
        [
            (self.axes_and_legend, crate::Feature::ChartLabels),
            (self.data_labels, crate::Feature::DataLabels),
            (self.slice_outlines, crate::Feature::SliceOutline),
            (self.units.values, crate::Feature::DisplayUnits),
            (self.units.labels, crate::Feature::DisplayUnitLabel),
            (!self.extras.trendlines, crate::Feature::Trendline),
            (
                !self.extras.trendline_labels,
                crate::Feature::TrendlineLabel,
            ),
            (!self.extras.error_bars, crate::Feature::ErrorBars),
        ]
        .into_iter()
        .filter(|&(drawn, _)| !drawn)
        .map(|(_, feature)| feature)
    }
}

/// What the items of a chart show of the display units of its value axes ([`DrawnParts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UnitParts {
    /// Whether they show the values in the display units of the value axes that write them.
    pub(super) values: bool,
    /// Whether they hold the label of the display units of each value axis that shows one.
    pub(super) labels: bool,
}

impl UnitParts {
    /// The values in their units and every label of the units, or a chart without display
    /// units.
    pub(super) const ALL: Self = Self {
        values: true,
        labels: true,
    };
}

/// How the category labels below a plot area take their room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BelowLines {
    /// The room of the form in which they are drawn: wrapped, turned or cut.
    Drawn,
    /// The room of one upright line, whatever their form, of the value labels' band and part of
    /// the top ([`Layout::unit_side_lines`]): the plot area for which the target picks the
    /// automatic unit of a value axis, before it lays the labels out.
    One,
    /// No room: the plot area for which the target picks the automatic unit of a deleted value
    /// axis, as if no category labels stood below it, in the automatic layout of the frame also
    /// where the plot area has a manual inner box.
    Absent,
}

/// Whether the chart reserves room for secondary right value-axis labels at `plot.right`.
enum RightLabels {
    /// No shown secondary right value-axis labels.
    Absent,
    /// Secondary right value-axis labels reserving `widest_label + label_gap`.
    Shown(Length),
}

/// Dispatch result of [`Layout::special_chart_group`].
enum SpecialLayout {
    /// Chart group laid out by its own handler (`Pie`, `Doughnut`, or `Bars`).
    Handled(Option<(Vec<Item>, DrawnParts)>),
    /// Standard vertical column, line, or scatter chart.
    Standard,
}

impl Layout<'_> {
    /// The items of a clustered column chart in its box on the page, `frame`: the value
    /// axis' gridlines, the bars and the category axis' line in the plot area, which the rule
    /// that the target's quirk `ChartPlotArea` gives the chart places
    /// ([`crate::reader::settings::PlotRules::rule`]); `None` when a step gives no place, such
    /// as an axis whose numbers leave the digits of a decimal or a plot area without room in the
    /// frame, which the caller leaves out with a warning. Says too which of the chart's text the
    /// items hold ([`DrawnParts`]): F-Office draws the axis labels, the title and the legend only
    /// where the rule `FontLines` places them, and each only where its rules hold, and the data
    /// labels of the bars only where the target's quirk `ChartDataLabels` draws them. A chart
    /// whose value axis writes display units is laid out with the values that the target's quirk
    /// `ChartDisplayUnits` gives it ([`decisions::chart_units`]), and with the label of the units
    /// that the target's quirk `ChartUnitLabel` draws ([`decisions::chart_unit_label`]).
    pub(super) fn columns(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let units = decisions::chart_units(&self.context.quirks, chart);
        let values = units != ChartUnits::LeftOut;
        let (shown, labels) = match units {
            ChartUnits::Divided(mut divided) => {
                let labels = decisions::chart_unit_label(&self.context.quirks, &mut divided);
                (Cow::Owned(*divided), labels)
            }
            ChartUnits::Whole => (Cow::Borrowed(chart), true),
            ChartUnits::LeftOut => (Cow::Borrowed(chart), !chart.shows_unit_label()),
        };
        let (items, mut drawn) = self.columns_with_extras(&shown, frame)?;
        drawn.units = UnitParts { values, labels };
        Some((items, drawn))
    }

    /// The items of `chart` with its trendlines and error bars, or without those for which its
    /// axes have no place, such as an x axis that they carry below zero: without the error bars
    /// along the x axis, without the trendlines, or without both ([`LeftOutExtras`]).
    fn columns_with_extras(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let (across, lines) = (!chart.x_error_bars.is_empty(), !chart.trendlines.is_empty());
        [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .filter(|&(no_across, no_lines)| (across || !no_across) && (lines || !no_lines))
            .find_map(|(no_across, no_lines)| {
                let mut shown = Cow::Borrowed(chart);
                if no_across {
                    let shown = shown.to_mut();
                    shown.x_error_bars.clear();
                    shown.left_out.error_bars = true;
                }
                if no_lines {
                    let shown = shown.to_mut();
                    shown.trendlines.clear();
                    shown.left_out.trendlines = true;
                }
                let (items, mut drawn) = self.columns_in_units(&shown, frame)?;
                drawn.extras.trendlines |= shown.left_out.trendlines;
                drawn.extras.trendline_labels |= shown.left_out.trendline_labels;
                drawn.extras.error_bars |= shown.left_out.error_bars;
                Some((items, drawn))
            })
    }

    /// The items of the clustered column chart `chart`, whose values are those that it shows,
    /// in its box on the page, `frame`, and which of its text they hold, as [`Self::columns`]
    /// says.
    fn columns_in_units(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let rule = decisions::chart_plot_rule(&self.context.quirks, chart)?;
        if let SpecialLayout::Handled(result) = self.special_chart_group(chart, rule, frame) {
            return result;
        }
        let (axis, secondary, mut plot) = match rule {
            // quirk: ChartPlotArea::DefaultChart (src/quirks.rs)
            PlotRule::DefaultChart => {
                let axis = ValueAxis::from_zero(chart)?;
                (axis, None, self.default_plot(chart, &axis, frame)?)
            }
            // quirk: ChartPlotArea::FontLines (src/quirks.rs)
            PlotRule::FontLines => self.font_line_axes_and_plot(chart, frame)?,
        };
        let legend_plot = self.legend_plot_for(chart, (&axis, secondary.as_ref()), plot)?;
        let across = self.axis_across(chart, frame, &mut plot)?;
        if plot.right <= plot.left
            || plot.bottom <= plot.top
            || Self::flips_top_labels(chart, &axis)
        {
            return None;
        }
        let up = BarDirection::Up;
        let mut items = self.plot_area_fill(chart, plot);
        items.extend(self.minor_gridlines(chart, (&axis, up), plot));
        items.extend(self.gridlines(chart, (&axis, up), plot));
        match &across {
            Across::Values(x_axis, _) => {
                items.extend(self.x_minor_gridlines(chart, x_axis, plot));
                items.extend(self.x_gridlines(chart, x_axis, plot));
            }
            Across::Bands => items.extend(self.category_gridlines(chart, up, plot)),
        }
        items.extend(self.plot_area_border(chart, plot));
        let crossing = self.place(&axis, up.values(plot), axis.crossing)?;
        let (group, data_labels) = self.group_and_axes(
            chart,
            (&axis, secondary.as_ref(), across),
            (plot, frame),
            crossing,
        )?;
        items.extend(group);
        items.extend(self.ticks_across(chart, across, plot, crossing));
        let trends = trendlines::TrendAxes {
            value: &axis,
            secondary: chart.group.secondary_start().zip(secondary.as_ref()),
            across,
            direction: up,
            plot,
        };
        items.extend(self.trendlines(chart, trends));
        let all_data_labels = holds_all_data_labels(chart, data_labels.is_some());
        items.extend(data_labels.into_iter().flatten());
        let (labels, all_trendline_labels) = self.trendline_labels(chart, trends, frame);
        items.extend(labels);
        // Only the plot area of the font's lines draws the axis labels, the title and the
        // legend.
        // quirk: ChartPlotArea::FontLines (src/quirks.rs)
        let axes_and_legend = rule == PlotRule::FontLines
            && self.chart_texts(
                chart,
                (&axis, secondary.as_ref(), across, plot, crossing),
                (legend_plot, frame),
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

    /// Whether `chart`'s `nextTo` category labels would flip above the plot top because the category
    /// axis crosses at the value axis' highest value.
    fn flips_top_labels(chart: &Columns, axis: &ValueAxis) -> bool {
        chart.data_table.is_none()
            && axis.crossing == axis.high
            && !chart.axis_forms.low_labels
            && !matches!(chart.group, ChartGroup::Scatter { .. })
    }

    /// Dispatches chart groups that have their own plot layout (`Pie`, `Doughnut`, `Bars`,
    /// `Columns3D`), all of which require `PlotRule::FontLines`, returning
    /// [`SpecialLayout::Standard`] for vertical column/line/scatter charts.
    fn special_chart_group(
        &mut self,
        chart: &Columns,
        rule: PlotRule,
        frame: Edges<Length>,
    ) -> SpecialLayout {
        // quirk: ChartPlotArea::FontLines (src/quirks.rs)
        let allowed = rule == PlotRule::FontLines;
        match &chart.group {
            ChartGroup::Pie {
                first_angle,
                view,
                fills,
                outlines,
                labels,
                explosion,
                leaders,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| {
                        self.pie(
                            chart,
                            (*first_angle, *view, (fills, outlines), *labels),
                            (explosion, leaders.as_deref()),
                            frame,
                        )
                    })
                    .flatten(),
            ),
            ChartGroup::Doughnut {
                first_angle,
                hole_size,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| self.doughnut(chart, (*first_angle, *hole_size), frame))
                    .flatten(),
            ),
            ChartGroup::Bars { gap, overlap, .. } => SpecialLayout::Handled(
                allowed
                    .then(|| self.horizontal_bars(chart, (*gap, *overlap), frame))
                    .flatten(),
            ),
            ChartGroup::Columns3D {
                horizontal,
                gap,
                gap_depth,
                stacking,
                view,
                walls,
                shapes,
            } => SpecialLayout::Handled(
                allowed
                    .then(|| {
                        self.columns_3d(
                            chart,
                            (
                                *horizontal,
                                *gap,
                                *gap_depth,
                                *stacking,
                                *view,
                                walls,
                                shapes,
                            ),
                            frame,
                        )
                    })
                    .flatten(),
            ),
            ChartGroup::Columns { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Combo { .. } => SpecialLayout::Standard,
        }
    }

    /// The items of the chart group of `chart` in its plot area `plot` and of its axes' lines,
    /// the axis across at `crossing`, in painting order, and the data labels of a column chart
    /// on a target that draws them. A column chart paints its bars, the value axis and the axis
    /// across; a chart of lines or of scatter points paints its series' lines and markers in
    /// the place of the bars, or after the axis across on a target that paints it first
    /// ([`decisions::chart_axis_before_lines`]); a combination chart paints its columns before
    /// its lines.
    fn group_and_axes(
        &mut self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, frame): (Edges<Length>, Edges<Length>),
        crossing: Length,
    ) -> Option<(Vec<Item>, Option<Vec<Item>>)> {
        let axis_line = self.chart_rule(&chart.axis, (plot.left, plot.right), crossing);
        let mut items = Vec::new();
        match &chart.group {
            ChartGroup::Columns { gap, overlap, .. } => {
                let up = (axis, BarDirection::Up);
                items.extend(self.bars(chart, (*gap, *overlap), up, (plot, crossing)));
                items.extend(self.bar_error_bars(chart, (*gap, *overlap), up, plot));
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.data_labels(chart, (*gap, *overlap), up, (plot, frame))
                });
                items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
                items.extend(axis_line);
                Some((items, data_labels))
            }
            // Horizontal bars, 3-D columns, pies, and doughnuts have their own layouts.
            ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => Some((Vec::new(), None)),
            ChartGroup::Lines { looks, extras, .. } => {
                let mut lines = self.line_error_bars(chart, (axis, secondary, across), plot);
                lines.extend(self.series_lines(chart, looks, (axis, secondary, across), plot)?);
                if let Some(extras) = extras.as_deref() {
                    self.append_line_extras(chart, extras, (axis, plot, crossing), &mut lines)?;
                }
                self.append_lines_and_axes(chart, axis, plot, (lines, axis_line), &mut items);
                if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
                    items.extend(self.secondary_value_axis(sec, sec_axis, plot));
                }
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.line_data_labels(chart, looks, (axis, secondary, across), (plot, frame))
                });
                Some((items, data_labels))
            }
            ChartGroup::Areas {
                stacking,
                mid_cat,
                outlines,
                drop_lines,
            } => {
                let areas = self.areas(
                    chart,
                    (axis, plot, crossing),
                    (*stacking, *mid_cat, outlines, drop_lines.as_deref()),
                )?;
                items.extend(areas);
                items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
                items.extend(axis_line);
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.area_data_labels(chart, axis, (plot, frame), (*stacking, *mid_cat))
                });
                Some((items, data_labels))
            }
            ChartGroup::Scatter { looks, .. } => {
                let mut lines = self.line_error_bars(chart, (axis, None, across), plot);
                lines.extend(self.series_lines(chart, looks, (axis, None, across), plot)?);
                self.append_lines_and_axes(chart, axis, plot, (lines, axis_line), &mut items);
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    self.line_data_labels(chart, looks, (axis, None, across), (plot, frame))
                });
                Some((items, data_labels))
            }
            ChartGroup::Combo {
                gap,
                overlap,
                looks,
                ..
            } => {
                let up = (axis, BarDirection::Up);
                let line_axis = secondary.unwrap_or(axis);
                items.extend(self.bars(chart, (*gap, *overlap), up, (plot, crossing)));
                items.extend(self.bar_error_bars(chart, (*gap, *overlap), up, plot));
                let context = self.context;
                let data_labels = decisions::chart_data_labels(&context.quirks, || {
                    let mut all = self.data_labels(chart, (*gap, *overlap), up, (plot, frame))?;
                    all.extend(self.line_data_labels(
                        chart,
                        looks,
                        (line_axis, None, across),
                        (plot, frame),
                    )?);
                    Some(all)
                });
                let mut lines = self.line_error_bars(chart, (line_axis, None, across), plot);
                lines.extend(self.series_lines(chart, looks, (line_axis, None, across), plot)?);
                self.append_lines_and_axes(chart, axis, plot, (lines, axis_line), &mut items);
                if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
                    items.extend(self.secondary_value_axis(sec, sec_axis, plot));
                }
                Some((items, data_labels))
            }
        }
    }

    /// Appends `lines` and `axis_line` in target order, followed by the value axis.
    fn append_lines_and_axes(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        (lines, axis_line): (Vec<Item>, Vec<Item>),
        items: &mut Vec<Item>,
    ) {
        // quirk: ChartAxisOrder::BeforeLines (src/quirks.rs)
        if decisions::chart_axis_before_lines(&self.context.quirks) {
            items.extend(axis_line);
            items.extend(lines);
            items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
        } else {
            items.extend(lines);
            items.extend(self.value_axis(chart, (axis, BarDirection::Up), plot));
            items.extend(axis_line);
        }
    }

    /// What stands across the bottom of the plot area `plot` of a chart in its frame `frame`:
    /// the bands of its categories, or a scatter chart's x axis ([`Self::x_axis`]), whose last
    /// label moves the plot area's right edge. `None` when the x axis has no place.
    fn axis_across<'a>(
        &mut self,
        chart: &'a Columns,
        frame: Edges<Length>,
        plot: &mut Edges<Length>,
    ) -> Option<Across<'a>> {
        match &chart.group {
            ChartGroup::Scatter {
                x_values, x_scale, ..
            } => {
                let (x_axis, right) = self.x_axis(chart, (x_values, *x_scale), (frame, *plot))?;
                plot.right = right;
                Some(Across::Values(x_axis, x_values))
            }
            ChartGroup::Columns { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Combo { .. } => Some(Across::Bands),
            // Horizontal bars, 3-D columns, pies, and doughnuts have their own layouts.
            ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => None,
        }
    }

    /// The plot area of Word's default chart in Calibri: it ends [`CHART_PLOT_RIGHT`] left of
    /// the frame's right edge, starts after the widest value label, below the title, and
    /// above the category labels and the legend. `None` for a deleted value axis or low
    /// category labels, which only the plot area of the font's lines places.
    fn default_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if chart.axis_forms != AxisForms::default() {
            return None;
        }
        let title = chart.title.as_ref().filter(|title| !title.overlay)?;
        let size = Length::from_half_points(chart.label_size)?;
        let value_size = Length::from_half_points(chart.value_label_size)?;
        let widest = self.widest_label(chart, axis)?;
        let left = frame.left
            + CHART_VALUE_LABEL_LEFT
            + widest
            + value_size
                .checked_mul(CHART_VALUE_LABEL_GAP)?
                .div_toward_zero(THOUSANDTHS);
        let right = frame.right - CHART_PLOT_RIGHT;
        let title_height =
            self.title_block_height(title, frame, |layout, sz| layout.chart_line_at(chart, sz))?;
        let below_title = CHART_TITLE_TOP + title_height;
        let below_label = CHART_TITLE_LABEL_TOP
            + self
                .chart_line(chart, chart.value_label_size)?
                .div_toward_zero(2);
        let top = frame.top + below_title.max(below_label);
        let bottom = frame.bottom
            - (CHART_BOTTOM
                + size
                    .checked_mul(CHART_BOTTOM_PER_SIZE)?
                    .div_toward_zero(THOUSANDTHS));
        Some(Edges {
            left,
            top,
            right,
            bottom,
        })
    }

    /// The primary value axis, the secondary right value axis if any, and the plot area of a
    /// chart whose plot area comes from its labels' lines: the axes of at most
    /// [`CHART_AXIS_STEPS`] units and their plot area, with fewer units where the plot area's
    /// height does not hold them ([`Self::roomed_axis`]).
    fn font_line_axes_and_plot(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(ValueAxis, Option<ValueAxis>, Edges<Length>)> {
        let axis = ValueAxis::of(chart)?;
        let secondary = match chart.secondary_axis.as_deref() {
            Some(sec) => Some(ValueAxis::for_secondary(chart, sec, CHART_AXIS_STEPS)?),
            None => None,
        };
        let plot = self.font_line_plot_with(chart, (&axis, secondary.as_ref()), frame)?;
        self.roomed_axis(chart, (axis, secondary, plot), frame)
    }

    /// From `fitted`, the axes of at most [`CHART_AXIS_STEPS`] units and their plot area: on a
    /// target whose variant is `ChartAxisRoom::LabelLines`, each automatic axis takes at most as
    /// many units as [`room_units`] gives for its labels' single line and the height of the plot
    /// area whose category labels below take one upright line ([`BelowLines::One`]), since the
    /// target picks the unit before it wraps or turns those labels, and in which every label
    /// takes the value labels' lines ([`Self::unit_side_lines`]). A deleted value axis, which
    /// has no labels, takes at most as many as [`deleted_room_units`] gives for the chart text's
    /// single line and the height of the plot area without category labels below it
    /// ([`BelowLines::Absent`]). The plot area is laid out again when a unit changes, because
    /// the new labels' widths move its left edge.
    fn roomed_axis(
        &mut self,
        chart: &Columns,
        fitted: (ValueAxis, Option<ValueAxis>, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<(ValueAxis, Option<ValueAxis>, Edges<Length>)> {
        let context = self.context;
        decisions::chart_axis_room(&context.quirks, fitted, |fitted| {
            let (mut axis, mut secondary, mut plot) = fitted;
            let one_line =
                self.font_line_plot_in(chart, (&axis, secondary.as_ref()), frame, BelowLines::One)?;
            let height = one_line.bottom - one_line.top;
            let mut changed = false;
            let most = self.primary_room(chart, (&axis, secondary.as_ref()), frame, height)?;
            if axis.steps > most {
                axis = ValueAxis::with_most(chart, most)?;
                changed = true;
            }
            if let (Some(sec), Some(sec_axis)) =
                (chart.secondary_axis.as_deref(), secondary.as_ref())
            {
                let sec_line = self.line_of(&styled_props(&sec.font, sec.label_size, sec.style))?;
                let sec_most = room_units(height, sec_line);
                if sec_axis.steps > sec_most {
                    secondary = Some(ValueAxis::for_secondary(chart, sec, sec_most)?);
                    changed = true;
                }
            }
            if changed {
                plot = self.font_line_plot_with(chart, (&axis, secondary.as_ref()), frame)?;
            }
            Some((axis, secondary, plot))
        })
    }

    /// The most major units of the primary value axis `axis` in `frame` ([`Self::roomed_axis`]):
    /// [`room_units`] of its labels' single line in the plot area of one line of category
    /// labels, `height` high, or for a deleted value axis [`deleted_room_units`] of the chart
    /// text's single line in the plot area without category labels below it.
    fn primary_room(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
        height: Length,
    ) -> Option<i64> {
        if chart.axis_forms.value_labels != ValueLabels::Deleted {
            return Some(room_units(
                height,
                self.chart_line(chart, chart.value_label_size)?,
            ));
        }
        let bare = self.font_line_plot_in(chart, (axis, secondary), frame, BelowLines::Absent)?;
        let text = styled_props(
            &chart.text_font,
            chart.text_size,
            crate::chart::AxisTextStyle::default(),
        );
        Some(deleted_room_units(
            bare.bottom - bare.top,
            self.line_of(&text)?,
        ))
    }

    /// The anchor plot box passed to `chart_legend`: `plot`, with `right` restored past any
    /// secondary right value-axis label room so a right legend stands to the right of the
    /// secondary labels at its normal non-secondary anchor.
    fn legend_plot_for(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        mut plot: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if let RightLabels::Shown(right_room) = self.right_labels_room(chart, secondary)? {
            plot.right = plot.right + right_room + CHART_LINES_LABEL_START - CHART_PLOT_RIGHT;
        } else if primary_value_at_right(chart) && !chart.axis_forms.value_labels.absent() {
            let widest = self.widest_label(chart, axis)?;
            let gap = self.value_lines(chart)?.label_gap()?;
            plot.right = plot.right + widest + gap + CHART_LINES_LABEL_START - CHART_PLOT_RIGHT;
        }
        plot.right += self.secondary_axis_title_room(chart)?;
        Some(plot)
    }

    /// The width of the secondary right value axis' widest label plus its gap, or
    /// [`RightLabels::Absent`] when `chart` has no shown secondary right value labels.
    fn right_labels_room(
        &mut self,
        chart: &Columns,
        secondary: Option<&ValueAxis>,
    ) -> Option<RightLabels> {
        let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) else {
            return Some(RightLabels::Absent);
        };
        if sec.labels_hidden {
            return Some(RightLabels::Absent);
        }
        let sec_lines = self.lines_of(&styled_props(&sec.font, sec.label_size, sec.style))?;
        let widest = self.widest_formatted_label(
            sec_axis,
            (&sec.format, &sec.font, sec.label_size, sec.style),
        )?;
        Some(RightLabels::Shown(widest + sec_lines.label_gap()?))
    }

    #[cfg(test)]
    fn font_line_plot(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        self.font_line_plot_with(chart, (axis, None), frame)
    }

    fn font_line_plot_with(
        &mut self,
        chart: &Columns,
        axes: (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        self.font_line_plot_in(chart, axes, frame, BelowLines::Drawn)
    }

    /// The plot area of [`Self::font_line_plot_with`] whose category labels below take the room
    /// that `below` gives.
    fn font_line_plot_in(
        &mut self,
        chart: &Columns,
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        frame: Edges<Length>,
        below: BelowLines,
    ) -> Option<Edges<Length>> {
        let widest = if chart.axis_forms.value_labels.absent() {
            None
        } else {
            Some(self.widest_label(chart, axis)?)
        };
        let (left_widest, right_room) = if primary_value_at_right(chart) {
            let room = match widest {
                Some(w) => Some(w + self.value_lines(chart)?.label_gap()?),
                None => None,
            };
            (None, room)
        } else {
            let room = match self.right_labels_room(chart, secondary)? {
                RightLabels::Absent => None,
                RightLabels::Shown(room) => Some(room),
            };
            (widest, room)
        };
        let labels_below = below != BelowLines::Absent
            && !chart.axis_forms.category_hidden
            && (axis.crossing == axis.low || chart.axis_forms.low_labels);
        self.label_plot(
            chart,
            (left_widest, right_room),
            (labels_below, below),
            frame,
        )
    }

    /// The plot area of [`Self::font_line_axes_and_plot`] whose labels at the left are `widest` wide at
    /// most, or that has no labels at the left when `widest` is `None`, with a band of labels
    /// below it when `labels_below`. Each side's labels take their own lines
    /// ([`Self::plot_side_lines`]): the gap, the half line at the top and the untitled edges
    /// come from the labels at the left, the band and the part of the top at the bottom from
    /// the labels below, and the legend's line and room from the category labels', the
    /// legend's size. In the plot area of the unit ([`BelowLines::One`]) the value labels' lines
    /// stand at the left and below ([`Self::unit_side_lines`]). `None` for
    /// a plot area without labels at the left in the outer box of a manual layout, which these
    /// rules do not place.
    fn label_plot(
        &mut self,
        chart: &Columns,
        (widest, right_room): (Option<Length>, Option<Length>),
        (labels_below, below): (bool, BelowLines),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let lines = self.label_lines(chart)?;
        let sides = self.side_lines_of(chart, lines, below)?;
        let labels = match widest {
            Some(widest) => Some(widest + sides.left_gap()?),
            None => None,
        };
        // The unit of a deleted value axis comes from the automatic plot area of the frame, also
        // where the plot area has a manual inner box.
        if let PlotPlace::Manual(layout) = chart.plot_place
            && (below != BelowLines::Absent || !layout.inner)
        {
            let left_labels = labels;
            let labels = left_labels.or_else(|| layout.inner.then_some(Length::ZERO))?;
            let plot = manual_plot(layout, frame, labels, sides)?;
            return self.clamp_manual_inner(
                chart,
                layout.inner,
                plot,
                (left_labels, right_room, labels_below, sides),
                frame,
            );
        }
        let title_room = self.title_room(chart, sides, frame)?;
        let (value_title, category_title) = self.axis_title_rooms(chart)?;
        let right_title = self.secondary_axis_title_room(chart)?;
        let left = labels.map_or(frame.left + CHART_PLOT_RIGHT, |labels| {
            frame.left + CHART_LINES_LABEL_START + labels
        }) + value_title;
        let right = right_room.map_or(frame.right - CHART_PLOT_RIGHT, |room| {
            frame.right - CHART_LINES_LABEL_START - room
        }) - right_title;
        let (left, right, bottom_room) = self.plot_below_room(
            chart,
            (left, right, right_room.is_some()),
            (lines, sides),
            (labels_below, below),
            frame,
        )?;
        let plot = Edges {
            left,
            top: frame.top + title_room,
            right,
            bottom: frame.bottom - bottom_room - category_title,
        };
        self.with_legend(chart, lines, plot, frame)
    }

    /// Clamps a manual `inner` plot box inside `frame` so left/right value labels, a data-table
    /// stub, top value labels, and bottom category labels do not cross the chart frame boundary.
    /// Shifts the box first to preserve its manual width and height, shrinking a side only when
    /// the clamped bounds leave less room than the requested span.
    fn clamp_manual_inner(
        &mut self,
        chart: &Columns,
        inner: bool,
        plot: Edges<Length>,
        (left_labels, right_room, labels_below, sides): (
            Option<Length>,
            Option<Length>,
            bool,
            SideLines,
        ),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if !inner {
            return Some(plot);
        }
        let mut min_left =
            left_labels.map_or(frame.left, |w| frame.left + CHART_LINES_OUTER_GAP + w);
        if let Some(table) = chart.data_table.as_deref() {
            let metrics = self.data_table_metrics(chart, table, None)?;
            min_left = min_left.max(frame.left + CHART_DATA_TABLE_MANUAL_LEFT + metrics.stub_width);
        }
        let max_right = right_room.map_or(frame.right, |room| {
            frame.right - CHART_LINES_OUTER_GAP - room
        });
        let min_top = if left_labels.is_some() {
            frame.top + sides.left_half_line()
        } else {
            frame.top
        };
        let max_bottom = if labels_below && chart.data_table.is_none() {
            frame.bottom - (CHART_LINES_OUTER_GAP + sides.below.band() + sides.below.top_part())
        } else {
            frame.bottom
        };
        let (left, right) = clamp_span((plot.left, plot.right), (min_left, max_right))?;
        let (top, bottom) = clamp_span((plot.top, plot.bottom), (min_top, max_bottom))?;
        Some(Edges {
            left,
            top,
            right,
            bottom,
        })
    }

    /// Computes `(plot_left, plot_right, bottom_room)` below the plot area for a data table,
    /// category labels, or bare bottom edge.
    fn plot_below_room(
        &mut self,
        chart: &Columns,
        (left, right, has_right_axis): (Length, Length, bool),
        (lines, sides): (LabelLines, SideLines),
        (labels_below, room_of): (bool, BelowLines),
        frame: Edges<Length>,
    ) -> Option<(Length, Length, Length)> {
        if let Some(table) = chart.data_table.as_deref() {
            let base = self.data_table_metrics(chart, table, None)?;
            let plot_left = left.max(frame.left + CHART_DATA_TABLE_LEFT + base.stub_width);
            let metrics = if matches!(chart.group, ChartGroup::Columns3D { .. }) {
                base
            } else {
                self.data_table_metrics(chart, table, Some((plot_left, right)))?
            };
            return Some((
                plot_left,
                right,
                lines.legend_room()? + metrics.total_height + CHART_DATA_TABLE_BOTTOM,
            ));
        }
        if labels_below {
            self.below_room(
                chart,
                (left, right, has_right_axis),
                frame,
                (sides.below, room_of),
            )
        } else {
            Some((left, right, lines.legend_room()? + sides.untitled_edge()))
        }
    }

    /// The plot area's left edge, right edge, and distance from the frame's bottom with category
    /// labels below it in `frame`, from the edges `left` and `right` of [`Self::label_plot`] and
    /// the lines of the labels below (`below`): the left edge moves right to
    /// [`CHART_TURNED_LABEL_LEFT`] beyond the reach of labels turned 45 degrees
    /// ([`categories::CategoryLayout::left_reach`] with the span from the frame's left edge) when
    /// that lies further right; without a secondary right value axis, the right edge moves left
    /// by any right overhang of skipped category labels ([`categories::CategoryLayout::right_overhang`]);
    /// and the distance is [`Self::below_base`] and the labels' room beyond one line
    /// ([`categories::CategoryLayout::room`] of [`Self::below_form`]), which
    /// [`BelowLines::One`] leaves out.
    fn below_room(
        &mut self,
        chart: &Columns,
        (left, right, has_right_axis): (Length, Length, bool),
        frame: Edges<Length>,
        (below, room_of): (LabelLines, BelowLines),
    ) -> Option<(Length, Length, Length)> {
        let layout = self.below_form(chart, right - left, frame);
        let inner_room = match (&layout, room_of) {
            (Some(layout), BelowLines::Drawn) => layout.room(below)?,
            (None, _) | (_, BelowLines::One | BelowLines::Absent) => Length::ZERO,
        };
        let room = categories::multi_level_bottom_extra(chart, inner_room, below)?;
        let reach = layout
            .as_ref()
            .and_then(|layout| layout.left_reach(right - frame.left));
        let left = reach.map_or(left, |reach| {
            left.max(frame.left + CHART_TURNED_LABEL_LEFT + reach)
        });
        let right_shrink = if has_right_axis {
            Length::ZERO
        } else if chart.group.is_mid_cat() {
            self.mid_cat_right_overhang(chart, layout.as_ref(), below)
                .unwrap_or(Length::ZERO)
        } else {
            let count = chart
                .category_names
                .as_ref()
                .and_then(|names| i64::try_from(names.len()).ok())
                .unwrap_or(1)
                .max(1);
            let cat_width = (right - left).div_toward_zero(count);
            layout
                .as_ref()
                .and_then(|layout| layout.right_overhang(cat_width, below))
                .unwrap_or(Length::ZERO)
        };
        Some((
            left,
            right - right_shrink,
            self.below_base_of(chart, below)? + room,
        ))
    }

    /// The distance from the plot area's bottom to the frame's bottom with one upright line of
    /// category labels and the legend below it: [`CHART_LINES_BOTTOM`], a band and a part of
    /// the top of the labels below, and a line of the legend.
    fn below_base(&mut self, chart: &Columns) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        self.below_base_of(chart, sides.below)
    }

    /// [`Self::below_base`] with the band and the part of the top of the lines `below`.
    fn below_base_of(&mut self, chart: &Columns, below: LabelLines) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        Some(CHART_LINES_BOTTOM + below.band() + below.top_part() + lines.line)
    }

    /// The height of `frame` of which the turned line box of labels turned 45 degrees below an
    /// automatic plot area takes at most half: the frame's height less the plot area's distance
    /// from the frame's top before any labels ([`Self::title_room`], and the room of a legend at
    /// the top or the top right), less as much at the bottom as that distance without a title
    /// ([`LabelLines::untitled_edge`] of the labels at the left), and less the rooms of a
    /// legend at the bottom (or the bottom pad of one at the top right) and of the category
    /// axis' title.
    fn diagonal_label_height(&mut self, chart: &Columns, frame: Edges<Length>) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let mut top = self.title_room(chart, sides, frame)?;
        let (_, category_title) = self.axis_title_rooms(chart)?;
        let mut bottom = sides.untitled_edge() + category_title;
        if let Some(place) = chart.legend.filter(|_| !chart.legend_overlay) {
            let legend = self.legend_lines(chart)?;
            match place {
                LegendPlace::Top => top += self.horizontal_legend_room(chart, legend, frame)?,
                LegendPlace::Bottom => {
                    bottom += self.horizontal_legend_room(chart, legend, frame)?;
                }
                LegendPlace::TopRight => {
                    let (top_room, bottom_pad) = self.top_right_legend_room(chart, legend)?;
                    top += top_room;
                    bottom += bottom_pad;
                }
                LegendPlace::Left | LegendPlace::Right => {}
            }
        }
        Some(frame.bottom - frame.top - top - bottom)
    }

    /// The distance of the plot area's top from the frame's top, from the lines `sides` of the
    /// labels: below the title's lines and [`CHART_TITLE_TOP`], or
    /// [`CHART_LINES_TITLE_LABEL_TOP`] and half a line of the labels at the left when that is
    /// more, or without a title [`SideLines::untitled_edge`]. Without labels at the left the top
    /// takes no half line.
    fn title_room(
        &mut self,
        chart: &Columns,
        sides: SideLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let Some(title) = chart.title.as_ref().filter(|title| !title.overlay) else {
            return Some(sides.untitled_edge());
        };
        let half_line = sides.left_half_line();
        let title_height =
            self.title_block_height(title, frame, |layout, sz| layout.chart_line_at(chart, sz))?;
        Some(title_height + CHART_TITLE_TOP.max(CHART_LINES_TITLE_LABEL_TOP + half_line))
    }

    /// The plot area of a chart whose legend stands at its place, from `plot`, the plot area
    /// with the legend at the bottom, whose room comes from the labels' lines `lines`. The
    /// legend's own lines ([`Self::legend_lines`]) give the room on its side: a legend at the
    /// bottom moves the bottom by the difference of their [`LabelLines::legend_room`], and a
    /// chart without a legend at the bottom moves the bottom down by the labels' room
    /// ([`Self::legend_bottom`]); a legend at the top moves the top down by its room, and a
    /// legend at the left or the right takes [`Self::side_legend`] from that side.
    fn with_legend(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        mut plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        plot.bottom -= self.legend_bottom(chart, lines, frame)?;
        if chart.legend_overlay {
            return Some(plot);
        }
        let legend = match chart.legend {
            Some(_) => self.legend_lines(chart)?,
            None => lines,
        };
        match chart.legend {
            Some(LegendPlace::Top) => {
                plot.top += self.horizontal_legend_room(chart, legend, frame)?;
            }
            Some(LegendPlace::Left) => plot.left += self.side_legend(chart, legend)?,
            Some(LegendPlace::Right) => plot.right -= self.side_legend(chart, legend)?,
            Some(LegendPlace::TopRight) => {
                let (top_room, bottom_pad) = self.top_right_legend_room(chart, legend)?;
                plot.right -= self.side_legend(chart, legend)?;
                plot.top += top_room;
                plot.bottom -= bottom_pad;
            }
            Some(LegendPlace::Bottom) | None => {}
        }
        Some(plot)
    }

    /// How much farther the plot area's bottom lies from the frame's bottom than the room
    /// that [`Self::label_plot`] gives it, whose legend's room is that of the labels' lines
    /// `lines`: a legend at the bottom's own room less that room, or less that room for a
    /// legend at another place, an overlaid legend, or no legend.
    fn legend_bottom(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let room = lines.legend_room()?;
        if !chart.legend_overlay && chart.legend == Some(LegendPlace::Bottom) {
            let legend = self.legend_lines(chart)?;
            Some(self.horizontal_legend_room(chart, legend, frame)? - room)
        } else {
            Some(Length::ZERO - room)
        }
    }

    /// The vertical room taken from the plot area by a bottom or top legend in `frame`: one
    /// [`LabelLines::legend_room`] when all entries fit on one row (or under a manual legend box),
    /// or `legend_room + (rows - 1) * row_step - CHART_LEGEND_MULTI_ROW_TRIM` when automatic
    /// wrapping puts the entries onto `rows >= 2` rows.
    fn horizontal_legend_room(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let single = lines.legend_room()?;
        if chart.legend_box != crate::chart::LegendBox::Automatic
            || chart.legend_text.unsupported_entries
            || !matches!(chart.legend, Some(LegendPlace::Bottom | LegendPlace::Top))
        {
            return Some(single);
        }
        let Some(rows) = self.horizontal_legend_row_count(chart, lines, frame) else {
            return Some(single);
        };
        if rows == 0 {
            return Some(CHART_LINES_LEGEND_PAD);
        }
        if rows <= 1 {
            return Some(single);
        }
        let step = legend::row_step(lines)?;
        let extra = step.checked_mul(i64::try_from(rows - 1).ok()?)?;
        Some(single + extra - crate::params::CHART_LEGEND_MULTI_ROW_TRIM)
    }

    /// The width that a legend at the left or the right takes from the plot area: its widest
    /// entry's name ([`legend::legend_entries`]) in the legend's face ([`legend_props`]),
    /// [`CHART_LINES_LEGEND_PAD`] and what its keys add ([`legend::Keys::side_room`]:
    /// [`crate::params::CHART_LINES_SIDE_LEGEND`] of the legend's line `lines`, or a line
    /// key's area).
    fn side_legend(&mut self, chart: &Columns, lines: LabelLines) -> Option<Length> {
        let entries = legend::legend_entries(chart);
        let mut widest: Option<Length> = None;
        for entry in entries {
            let props = legend_entry_props(chart, entry.style);
            let width = self.text_width(&props, entry.name?);
            widest = Some(widest.map_or(width, |best| best.max(width)));
        }
        Some(widest? + CHART_LINES_LEGEND_PAD + legend::Keys::of(chart).side_room(lines)?)
    }

    /// The width of the left tick labels and their gap, or zero when the left axis draws no
    /// labels.
    pub(super) fn left_labels_room(&mut self, chart: &Columns, axis: &ValueAxis) -> Option<Length> {
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let widest = if chart.group.is_horizontal_bars() {
            if chart.axis_forms.category_hidden {
                None
            } else {
                self.widest_category(chart)
            }
        } else if chart.axis_forms.value_labels.absent() {
            None
        } else {
            self.widest_label(chart, axis)
        };
        match widest {
            Some(widest) => Some(widest + sides.left_gap()?),
            None => Some(Length::ZERO),
        }
    }

    /// The vertical room below `plot.bottom` occupied by the bottom tick labels without any
    /// bottom legend.
    pub(super) fn below_labels_room(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if let Some(table) = chart.data_table.as_deref() {
            let metrics = self.data_table_metrics(chart, table, Some((plot.left, plot.right)))?;
            return Some(metrics.total_height + CHART_DATA_TABLE_BOTTOM);
        }
        let lines = self.label_lines(chart)?;
        let sides = self.plot_side_lines(chart, lines)?;
        let labels_below = if chart.group.is_horizontal_bars() {
            !chart.axis_forms.value_labels.absent()
        } else {
            !chart.axis_forms.category_hidden
                && (axis.crossing == axis.low || chart.axis_forms.low_labels)
        };
        if labels_below {
            let (_, _, room) = self.below_room(
                chart,
                (plot.left, plot.right, false),
                frame,
                (sides.below, BelowLines::Drawn),
            )?;
            Some(room - lines.legend_room()?)
        } else {
            Some(sides.untitled_edge())
        }
    }

    /// The width of the widest value label in the chart's label format, or `None` when the
    /// target does not write a label in it.
    fn widest_label(&mut self, chart: &Columns, axis: &ValueAxis) -> Option<Length> {
        let format = chart.value_format.as_ref()?;
        self.widest_formatted_label(
            axis,
            (
                format,
                &chart.font,
                chart.value_label_size,
                chart.axis_styles.value,
            ),
        )
    }

    /// The width of the widest label of `axis` in `format` with `font`, `size`, and `style`.
    fn widest_formatted_label(
        &mut self,
        axis: &ValueAxis,
        (format, font, size, style): (
            &LabelFormat,
            &crate::props::FontRef,
            i64,
            crate::chart::AxisTextStyle,
        ),
    ) -> Option<Length> {
        let props = styled_props(font, size, style);
        let widths = axis
            .labels()
            .map(|value| Some(self.written_width(&props, &format.write(value)?)))
            .collect::<Option<Vec<_>>>()?;
        widths.into_iter().max()
    }

    /// The room of the written label `written` in the look `props`: its text pieces together
    /// as [`Self::text_width`] measures them, and each blank as wide as a space.
    fn written_width(&mut self, props: &RunProps, written: &WrittenLabel) -> Length {
        let mut text = String::new();
        let mut blanks = Length::ZERO;
        for piece in &written.pieces {
            match piece {
                LabelPiece::Text(own) => text.push_str(own),
                LabelPiece::Blank(_) => blanks += self.text_width(props, " "),
            }
        }
        self.text_width(props, &text) + blanks
    }

    /// Where `value` lies on the value axis `axis` drawn from `from` to `to`
    /// ([`ValueAxis::along`]), as the axis' gridlines and its crossing and a scatter chart's
    /// points lie: at the axis' end for its lowest and highest values, and centered on the
    /// layout device between them.
    fn place(
        &self,
        axis: &ValueAxis,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let exact = axis.along((from, to), value)?;
        Some(if value == axis.low || value == axis.high {
            exact
        } else {
            self.device.snap(exact)
        })
    }

    /// Where `value` lies along `(from, to)` on `axis` on the layout device, without clamping to
    /// `[axis.low, axis.high]`.
    fn place_unclamped(
        &self,
        axis: &ValueAxis,
        (from, to): (Length, Length),
        value: Decimal,
    ) -> Option<Length> {
        let exact = axis.along_unclamped((from, to), value)?;
        Some(if value == axis.low || value == axis.high {
            exact
        } else {
            self.device.snap(exact)
        })
    }

    /// The bars of the chart in its plot area `plot`, which run in the direction `direction`
    /// ([`BarDirection`]) and lie along its run as [`Clusters`] places them. A clustered bar runs
    /// from the category axis at `crossing` to its value; a stacked or 100%-stacked bar runs
    /// between its cumulative endpoints ([`bars::stacked_segments`]). A bar in a color has its
    /// value endpoints and its edges along the run on the layout device; a bar of a gradient has
    /// them at their exact places, with the gradient over its own box. When any bar series carries
    /// an explicit `<c:ser><c:spPr><a:ln>` outline, each series paints its filled bars and then
    /// its centered bar outlines, clipped to [`Self::lines_clip`]. On a target that draws the
    /// shadows of a chart's shapes ([`decisions::chart_shadows`]), the outer shadow of each series
    /// that casts one comes first, all its bars casting it together, every series' shadow before
    /// the first bar, inside [`Self::lines_clip`].
    fn bars(
        &self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        (axis, direction): (&ValueAxis, BarDirection),
        (plot, crossing): (Edges<Length>, Length),
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let (Some(clusters), Some(spans)) = (
            Clusters::of(chart, (gap, overlap), direction.run(plot)),
            bars::BarSpans::of(chart),
        ) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        let mut any_outlined = false;
        let mut casts = Vec::new();
        for (index, one) in (0_i64..).zip(chart.bar_series()) {
            let slot = usize::try_from(index).ok();
            let outline = slot
                .and_then(|slot| chart.series_outlines.get(slot))
                .and_then(|look| look.as_ref())
                .and_then(|look| look.line(theme));
            let first = items.len();
            any_outlined |= self.push_series_bars(
                (&clusters, &spans),
                (axis, direction, plot, crossing),
                (index, one, outline, chart.axis_forms.is_reversed()),
                theme,
                &mut items,
            );
            if let Some(shadow) = slot
                .and_then(|slot| chart.series_shadows.get(slot))
                .and_then(|shadows| shadows.series.as_ref())
            {
                casts.push((shadow, first..items.len()));
            }
        }
        let mut drawn = Vec::new();
        if decisions::chart_shadows(&self.context.quirks) {
            let clip = self.lines_clip_edges(plot);
            let shadows: Vec<Item> = casts
                .into_iter()
                .filter_map(|(shadow, range)| self.chart_shadow(shadow, clip, items.get(range)?))
                .flat_map(shadow::ChartShadow::into_items)
                .collect();
            if !shadows.is_empty() {
                drawn.push(Item::Group(Group {
                    clip: Some(self.lines_clip(plot)),
                    items: shadows,
                    places: f_office_paint::GroupPlaces::Own,
                    opacity: f_office_paint::Opacity::FULL,
                }));
            }
        }
        if any_outlined {
            drawn.push(Item::Group(Group {
                clip: Some(self.lines_clip(plot)),
                items,
                places: f_office_paint::GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
            }));
        } else {
            drawn.extend(items);
        }
        drawn
    }

    /// The outer shadow `shadow` that a chart's shape of the items `items` casts, with its
    /// picture's box held inside the clip `clip` ([`shadow::chart_items`]), or `None` when the
    /// theme does not give its color or it casts nothing.
    pub(super) fn chart_shadow(
        &self,
        shadow: &OuterShadow,
        clip: Edges<Length>,
        items: &[Item],
    ) -> Option<shadow::ChartShadow> {
        let cast = shadow::ChartCast {
            blur: shadow.blur,
            offset: shadow.offset(),
            scale: shadow.scale,
            color: shadow.color(&self.shaper.theme().shapes)?,
            clip,
        };
        shadow::chart_items(&cast, items)
    }

    /// The chart frame `frame` drawn inward to whole device dots, used to clip slice and data
    /// label shadows.
    pub(super) fn frame_shadow_clip(&self, frame: Edges<Length>) -> Edges<Length> {
        Edges {
            left: self.device.ceil(frame.left),
            top: self.device.ceil(frame.top),
            right: self.device.floor(frame.right),
            bottom: self.device.floor(frame.bottom),
        }
    }

    /// Appends the painted shape box of a data label (`box_look`) at `rect` inside chart `frame`:
    /// optional outer shadow clipped to [`Self::frame_shadow_clip`] when the target draws chart
    /// shadows, followed by its fill (linear gradient, preset pattern, or solid color) and its
    /// perimeter border.
    pub(super) fn push_label_box(
        &self,
        box_look: &DataLabelBox,
        rect: Edges<Length>,
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) {
        self.push_text_box(box_look, (rect, frame), BoxBorder::Undashed, items);
    }

    /// Appends the painted shape box of a data label ([`Self::push_label_box`]) or of another
    /// text at `rect` inside the chart's `frame`, with the border `border`.
    pub(super) fn push_text_box(
        &self,
        box_look: &DataLabelBox,
        (rect, frame): (Edges<Length>, Edges<Length>),
        border: BoxBorder,
        items: &mut Vec<Item>,
    ) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let looks = (&self.shaper.theme().shapes, &self.context.quirks);
        let mut box_items = Vec::new();
        if let Some(gradient) = &box_look.gradient {
            let corners = (
                Point {
                    x: rect.left,
                    y: rect.top,
                },
                Point {
                    x: rect.right,
                    y: rect.bottom,
                },
            );
            box_items.extend(gradient.item(corners, &looks.0.colors).map(Item::Gradient));
        } else {
            push_box_fill(&box_look.look, rect, looks, &mut box_items);
        }
        match border {
            BoxBorder::Undashed => push_box_border(&box_look.look, rect, looks, &mut box_items),
            BoxBorder::Dashed => push_dashed_border(&box_look.look, rect, looks, &mut box_items),
        }
        if box_items.is_empty() {
            return;
        }
        if decisions::chart_shadows(looks.1)
            && let Some(shadow) = &box_look.shadow
        {
            let clip = self.frame_shadow_clip(frame);
            if let Some(cast) = self.chart_shadow(shadow, clip, &box_items) {
                let shadow_items = match cast {
                    shadow::ChartShadow::Picture(pic) => vec![pic],
                    shadow::ChartShadow::Paths(paths) => paths,
                };
                items.push(Item::Group(Group {
                    clip: Some(GroupClip::rect(
                        clip.left,
                        clip.top,
                        clip.width(),
                        clip.height(),
                    )),
                    items: shadow_items,
                    places: f_office_paint::GroupPlaces::Own,
                    opacity: Opacity::FULL,
                }));
            }
        }
        items.extend(box_items);
    }

    /// Appends one bar series' filled bars and optional centered outlines to `items`; returns
    /// whether any outline was emitted.
    fn push_series_bars(
        &self,
        (clusters, spans): (&Clusters, &bars::BarSpans),
        (axis, direction, plot, crossing): (&ValueAxis, BarDirection, Edges<Length>, Length),
        (index, one, outline, reversed): (
            i64,
            &crate::chart::Series,
            Option<(Rgb, f_office_paint::Opacity, Length)>,
            bool,
        ),
        theme: &ShapeTheme,
        items: &mut Vec<Item>,
    ) -> bool {
        let mut series_outlines = Vec::new();
        for (category, value) in (0_i64..).zip(&one.values) {
            let Some(value) = *value else {
                continue;
            };
            let paint = bar_paint(&one.fill, category, (theme, &self.context.quirks));
            if paint.is_none() && outline.is_none() {
                continue;
            }
            let exact = matches!(paint, Some(BarPaint::Gradient(_)));
            let Some((run, values)) = self.bar_bounds(
                (clusters, spans),
                (axis, direction, plot, crossing),
                (index, category, value),
                (exact, reversed),
            ) else {
                continue;
            };
            if let Some(paint) = paint
                && let Some(item) = bar_paint_item(direction, run, values, (paint, theme))
            {
                items.push(item);
            }
            if let Some((rgb, opacity, width)) = outline {
                let rect = direction.rect(run, values, Rgb::WHITE);
                let edges = Edges {
                    left: rect.x,
                    top: rect.y,
                    right: rect.x + rect.width,
                    bottom: rect.y + rect.height,
                };
                let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
                push_rect_outline(edges, paint, width, &mut series_outlines);
            }
        }
        let drew_outline = !series_outlines.is_empty();
        items.extend(series_outlines);
        drew_outline
    }

    /// The `(run, values)` bounds of one bar of series `index` at `category`, or `None` when empty
    /// or out of bounds. When `exact` is true (gradient fill), coordinates stay unsnapped.
    fn bar_bounds(
        &self,
        (clusters, spans): (&Clusters, &bars::BarSpans),
        (axis, direction, plot, crossing): (&ValueAxis, BarDirection, Edges<Length>, Length),
        (index, category, value): (i64, i64, Decimal),
        (exact, reversed): (bool, bool),
    ) -> Option<((Length, Length), (Length, Length))> {
        let start = clusters.start((category, index))?;
        let (from_val, to_val) = spans.endpoints((index, category), (axis.crossing, value))?;
        let span = direction.values(plot);
        let snap = |at: Length| if exact { at } else { self.device.snap(at) };
        let from_px = if from_val == axis.crossing {
            crossing
        } else {
            snap(axis.along(span, from_val)?)
        };
        let to_px = snap(axis.along(span, to_val)?);
        let (first, last) = direction.part_in(plot, start, clusters.thickness, reversed);
        let (run, values) = (
            (snap(first), snap(last)),
            (from_px.min(to_px), from_px.max(to_px)),
        );
        (run.1 > run.0 && values.1 > values.0).then_some((run, values))
    }

    /// The line of each series in the plot area, in the width of its look with round caps and
    /// round joins, through its points at their values' heights and across at
    /// [`Self::point_across`], each placed on the layout device as [`Self::place`] places the
    /// gridlines, in straight pieces or in a smooth line's curves ([`smooth::curves`]) as its
    /// look's form says, and after it the series' markers on the device's dots around its points'
    /// exact places ([`marker_items`]). A series without a line draws its markers alone. A
    /// scatter chart's lines, and not its markers, show only inside [`Self::lines_clip`], and a
    /// line chart's too on a target that clips them ([`decisions::chart_line_clip`]). A line of
    /// a preset dash is its dashes ([`dash_lengths`]); `None` when one would take more than
    /// [`MAX_CHART_LINE_DASHES`].
    fn series_lines(
        &self,
        chart: &Columns,
        looks: &[LineLook],
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        plot: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let theme = &self.shaper.theme().shapes;
        let clip = match across {
            Across::Bands => {
                decisions::chart_line_clip(&self.context.quirks).then(|| self.lines_clip(plot))
            }
            Across::Values(..) => Some(self.lines_clip(plot)),
        };
        let stacked = bars::stacked_line_values(chart)?;
        let offset = chart.bar_series().len();
        let mut items = Vec::new();
        for (index, (one, look)) in chart.line_series().iter().zip(looks).enumerate() {
            // A line takes no gradient ([`SeriesFill`]).
            let Some(fill) = one.fill.color() else {
                continue;
            };
            let Some((rgb, alpha)) = fill.resolve(&theme.colors) else {
                continue;
            };
            let width = look
                .width
                .map(|width| line_width(width, theme, CHART_STYLE_LINE_STYLES));
            if width == Some(None) {
                continue;
            }
            let values = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            let series_axis = line_axis_for(chart, index, axis, secondary);
            let Some(points) = self.series_points(
                chart,
                (series_axis, across),
                plot,
                (offset + index, values, clip.is_some()),
            ) else {
                continue;
            };
            let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
            items.extend(line_runs_items(
                look,
                &points,
                chart
                    .empty_date_slots
                    .get(offset + index)
                    .map(Vec::as_slice),
                width.flatten(),
                (paint, clip.as_ref()),
            )?);
            if let Some(marker) = &look.marker {
                for (_, place) in points.into_iter().flatten() {
                    if clip.is_some()
                        && (place.x < plot.left
                            || place.x > plot.right
                            || place.y < plot.top
                            || place.y > plot.bottom)
                    {
                        continue;
                    }
                    items.extend(marker_items(
                        marker,
                        place,
                        (fill, paint),
                        (theme, &self.context.quirks),
                        &self.device,
                    ));
                }
            }
        }
        Some(items)
    }

    /// Vertical `(min_y, max_y, count)` span of all non-blank plotted line values at category `cat`
    /// in `plot`, using `stacked` values when the line chart stacks. Returns `Err(())` if placing a
    /// non-blank value fails.
    fn line_category_span(
        &self,
        chart: &Columns,
        stacked: &[Vec<Option<Decimal>>],
        (axis, plot): (&ValueAxis, Edges<Length>),
        cat: usize,
    ) -> Result<Option<(Length, Length, usize)>, ()> {
        let mut span: Option<(Length, Length, usize)> = None;
        for (index, one) in chart.line_series().iter().enumerate() {
            let values = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            let Some(value) = values.get(cat).copied().flatten() else {
                continue;
            };
            let y = self.place(axis, (plot.bottom, plot.top), value).ok_or(())?;
            span = Some(match span {
                Some((lo, hi, n)) => (lo.min(y), hi.max(y), n + 1),
                None => (y, y, 1),
            });
        }
        Ok(span)
    }

    /// Appends drop lines (`c:dropLines`) and then high-low lines (`c:hiLowLines`) of a line chart
    /// onto `items`, painted after the series lines.
    fn append_line_extras(
        &self,
        chart: &Columns,
        extras: &LineExtras,
        (axis, plot, crossing): (&ValueAxis, Edges<Length>, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let stacked = bars::stacked_line_values(chart)?;
        let mut drop_items = Vec::new();
        let mut hi_low_items = Vec::new();
        for cat in 0..chart.categories {
            let Some((min_y, max_y, count)) = self
                .line_category_span(chart, &stacked, (axis, plot), cat)
                .ok()?
            else {
                continue;
            };
            let (x, _) =
                self.point_across(chart, Across::Bands, plot, (0, i64::try_from(cat).ok()?))?;
            if let Some(look) = &extras.drop_lines {
                let y0 = crossing.min(min_y).max(plot.top);
                let y1 = crossing.max(max_y).min(plot.bottom);
                if y1 > y0 {
                    drop_items.extend(self.chart_upright(look, (y0, y1), x));
                }
            }
            if let Some(look) = extras.hi_low_lines.as_ref().filter(|_| count >= 2) {
                let y0 = min_y.max(plot.top);
                let y1 = max_y.min(plot.bottom);
                if y1 > y0 {
                    hi_low_items.extend(self.chart_upright(look, (y0, y1), x));
                }
            }
        }
        items.extend(drop_items);
        items.extend(hi_low_items);
        Some(())
    }

    /// Each point of the series `index` as drawn on its line, and its exact place, in the plot
    /// area `plot`, `None` at a blank point; outer `None` when a non-blank point has no place.
    fn series_points(
        &self,
        chart: &Columns,
        (axis, across): (&ValueAxis, Across<'_>),
        plot: Edges<Length>,
        (index, values, unclamped): (usize, &[Option<Decimal>], bool),
    ) -> Option<Vec<Option<(Point, Point)>>> {
        (0_i64..)
            .zip(values)
            .map(|(point, value)| {
                let Some(value) = *value else {
                    return Some(None);
                };
                let (x, exact_x) = self.point_across(chart, across, plot, (index, point))?;
                let (y, exact_y) = if unclamped {
                    (
                        self.place_unclamped(axis, (plot.bottom, plot.top), value)?,
                        axis.along_unclamped((plot.bottom, plot.top), value)?,
                    )
                } else {
                    (
                        self.place(axis, (plot.bottom, plot.top), value)?,
                        axis.along((plot.bottom, plot.top), value)?,
                    )
                };
                Some(Some((
                    Point { x, y },
                    Point {
                        x: exact_x,
                        y: exact_y,
                    },
                )))
            })
            .collect()
    }

    /// Where the point `point` of the series `index` lies across the plot area `plot`, as drawn
    /// on the layout device and exactly: in the middle of its category's band, the drawn place
    /// on the device; or at its x value's place on a scatter chart's x axis
    /// ([`Self::place`]). `None` for a chart without categories or a point without an x
    /// value.
    fn point_across(
        &self,
        chart: &Columns,
        across: Across<'_>,
        plot: Edges<Length>,
        (index, point): (usize, i64),
    ) -> Option<(Length, Length)> {
        match across {
            Across::Bands => {
                let bands = i64::try_from(chart.categories)
                    .ok()?
                    .checked_mul(2)
                    .filter(|&bands| bands > 0)?;
                let middle = (plot.right - plot.left)
                    .checked_mul(point.checked_mul(2)?.checked_add(1)?)?
                    .div_toward_zero(bands);
                let exact = if chart.axis_forms.is_reversed() {
                    plot.right - middle
                } else {
                    plot.left + middle
                };
                Some((self.device.snap(exact), exact))
            }
            Across::Values(x_axis, x_values) => {
                let x = *x_values.get(index)?.get(usize::try_from(point).ok()?)?;
                let span = (plot.left, plot.right);
                Some((
                    self.place_unclamped(&x_axis, span, x)?,
                    x_axis.along_unclamped(span, x)?,
                ))
            }
        }
    }

    /// The `<c:plotArea><c:spPr>` fill across `plot`, painted before gridlines.
    pub(super) fn plot_area_fill(&self, chart: &Columns, plot: Edges<Length>) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(look) = &chart.plot_area_look {
            push_box_fill(
                look,
                plot,
                (&self.shaper.theme().shapes, &self.context.quirks),
                &mut items,
            );
        }
        items
    }

    /// The `<c:plotArea><c:spPr>` border centered on `plot`, painted after gridlines and before
    /// series bars, lines, or areas.
    pub(super) fn plot_area_border(&self, chart: &Columns, plot: Edges<Length>) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(look) = &chart.plot_area_look {
            push_box_border(
                look,
                plot,
                (&self.shaper.theme().shapes, &self.context.quirks),
                &mut items,
            );
        }
        items
    }

    /// The value axis' minor gridlines in `plot`, painted immediately before major gridlines.
    fn minor_gridlines(
        &self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.minor_gridlines else {
            return Vec::new();
        };
        self.axis_minor_gridlines(look, (axis, chart.scale.minor_unit, direction), plot)
    }

    /// A scatter chart's vertical x-axis minor gridlines in `plot`, painted immediately before
    /// scatter x-axis major gridlines.
    fn x_minor_gridlines(
        &self,
        chart: &Columns,
        x_axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.x_minor_gridlines else {
            return Vec::new();
        };
        let minor_unit = match chart.group {
            ChartGroup::Scatter { x_scale, .. } => x_scale.minor_unit,
            _ => None,
        };
        self.axis_minor_gridlines(look, (x_axis, minor_unit, BarDirection::Right), plot)
    }

    /// Minor gridlines of `axis` in `look`, running across `direction.run_ends(plot)` at each
    /// minor tick from [`ValueAxis::minor_labels`].
    fn axis_minor_gridlines(
        &self,
        look: &ShapeLook,
        (axis, explicit_minor, direction): (&ValueAxis, Option<Decimal>, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        axis.minor_labels(explicit_minor)
            .into_iter()
            .filter_map(|value| self.place(axis, direction.values(plot), value))
            .flat_map(|at| self.value_line(look, direction, direction.run_ends(plot), at))
            .collect()
    }

    /// The value axis' major gridlines in the plot area `plot` across its run, one at each
    /// label but the crossing, before the bars, placed as [`Self::place`] places them on the
    /// value axis that runs in the direction `direction`.
    fn gridlines(
        &self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.gridlines else {
            return Vec::new();
        };
        let axis_drawn = chart.axis.line(&self.shaper.theme().shapes).is_some();
        self.axis_gridlines(look, axis_drawn, (axis, direction), plot)
    }

    /// A scatter chart's vertical x-axis major gridlines in `plot` from `plot.top` to
    /// `plot.bottom`, skipping `x_axis.crossing` when the left value-axis line is drawn.
    fn x_gridlines(&self, chart: &Columns, x_axis: &ValueAxis, plot: Edges<Length>) -> Vec<Item> {
        let Some(look) = &chart.x_gridlines else {
            return Vec::new();
        };
        let axis_drawn = chart.value_axis.line(&self.shaper.theme().shapes).is_some();
        self.axis_gridlines(look, axis_drawn, (x_axis, BarDirection::Right), plot)
    }

    /// A 2-D category chart's major gridlines (`<c:catAx><c:majorGridlines>`) running along the
    /// value-axis span (`direction.value_ends(plot)`): at the `n + 1` category slot boundaries for
    /// `crossBetween="between"` (`0..=n`), or at the `n` point positions for `crossBetween="midCat"`
    /// (`0..n` across `n - 1` intervals), omitting edge `0` when the value-axis line is drawn.
    fn category_gridlines(
        &self,
        chart: &Columns,
        direction: BarDirection,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let Some(look) = &chart.x_gridlines else {
            return Vec::new();
        };
        let Ok(count) = i64::try_from(chart.categories) else {
            return Vec::new();
        };
        let steps = if chart.group.is_mid_cat() {
            count - 1
        } else {
            count
        };
        if steps <= 0 {
            return Vec::new();
        }
        let reversed = chart.axis_forms.is_reversed();
        let axis_drawn = chart.value_axis.line(&self.shaper.theme().shapes).is_some();
        let run = direction.run(plot);
        let span = direction.value_ends(plot);
        let start = i64::from(axis_drawn);
        (start..=steps)
            .filter_map(|edge| {
                Some(direction.at_in(
                    plot,
                    run.checked_mul(edge)?.div_toward_zero(steps),
                    reversed,
                ))
            })
            .flat_map(|at| self.run_line(look, direction, span, at))
            .collect()
    }

    /// Major gridlines of `axis` in `look`, running across `direction.run_ends(plot)` at each
    /// major label placed by [`Self::place`], omitting `axis.crossing` when `axis_drawn`.
    fn axis_gridlines(
        &self,
        look: &ShapeLook,
        axis_drawn: bool,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        axis.labels()
            .filter(|&value| !axis_drawn || value != axis.crossing)
            .filter_map(|value| self.place(axis, direction.values(plot), value))
            .flat_map(|at| self.value_line(look, direction, direction.run_ends(plot), at))
            .collect()
    }

    /// The value axis' line along the plot area's edge at the start of its run, the left edge
    /// for bars that run up and the bottom for bars that run right ([`BarDirection`]), then its
    /// tick marks outside the plot area when it draws them ([`Columns::ticks`]): one at each
    /// label, the crossing too, placed as [`Self::place`] places them,
    /// [`LabelLines::top_part`] of the labels long, in the axis line's look.
    fn value_axis(
        &mut self,
        chart: &Columns,
        (axis, direction): (&ValueAxis, BarDirection),
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let reversed = match direction {
            BarDirection::Up => primary_value_at_right(chart),
            BarDirection::Right => chart.axis_forms.is_reversed(),
        };
        let mut items = self.run_line(
            &chart.value_axis,
            direction,
            direction.value_ends(plot),
            direction.at_in(plot, Length::ZERO, reversed),
        );
        if !chart.ticks.value {
            return items;
        }
        let Some(length) = self.value_lines(chart).map(LabelLines::top_part) else {
            return items;
        };
        for value in axis.labels() {
            if let Some(at) = self.place(axis, direction.values(plot), value) {
                let outside = direction.before_run_in(plot, length, reversed);
                items.extend(self.value_line(&chart.value_axis, direction, outside, at));
            }
        }
        items
    }

    /// The axis line and outside tick marks of a combination chart's secondary right value axis
    /// along `plot.right`.
    fn secondary_value_axis(
        &mut self,
        sec: &SecondaryValueAxis,
        axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> Vec<Item> {
        let mut items = self.chart_upright(&sec.line, (plot.top, plot.bottom), plot.right);
        if !sec.ticks {
            return items;
        }
        let Some(length) = self
            .lines_of(&styled_props(&sec.font, sec.label_size, sec.style))
            .map(LabelLines::top_part)
        else {
            return items;
        };
        for value in axis.labels() {
            if let Some(y) = self.place(axis, (plot.bottom, plot.top), value) {
                items.extend(self.chart_rule(&sec.line, (plot.right, plot.right + length), y));
            }
        }
        items
    }

    /// The tick marks of the axis across below the axis at `crossing`: the category axis' at
    /// the edges of the bands ([`Self::category_ticks`]), or a scatter chart's x axis' at its
    /// labels ([`Self::x_ticks`]).
    fn ticks_across(
        &mut self,
        chart: &Columns,
        across: Across<'_>,
        plot: Edges<Length>,
        crossing: Length,
    ) -> Vec<Item> {
        match across {
            Across::Bands => self.category_ticks(chart, (plot, BarDirection::Up), crossing),
            Across::Values(x_axis, _) => self.x_ticks(chart, &x_axis, plot, crossing),
        }
    }

    /// The category axis' tick marks outside the plot area, from its line at `crossing` toward
    /// the value axis' lowest value, when it draws them ([`Columns::ticks`]): one at each edge
    /// of a category's band along the run of the plot area `plot` in the direction
    /// `direction`, [`LabelLines::top_part`] of the labels long, in the axis line's look.
    fn category_ticks(
        &mut self,
        chart: &Columns,
        (plot, direction): (Edges<Length>, BarDirection),
        crossing: Length,
    ) -> Vec<Item> {
        if !chart.ticks.category || chart.data_table.is_some() {
            return Vec::new();
        }
        let Some(length) = self.label_lines(chart).map(LabelLines::top_part) else {
            return Vec::new();
        };
        let Ok(count) = i64::try_from(chart.categories) else {
            return Vec::new();
        };
        if count == 0 {
            return Vec::new();
        }
        let reversed = chart.axis_forms.is_reversed();
        let run = direction.run(plot);
        let ticks = direction.below(crossing, length);
        (0..=count)
            .filter_map(|edge| {
                Some(direction.at_in(
                    plot,
                    run.checked_mul(edge)?.div_toward_zero(count),
                    reversed,
                ))
            })
            .flat_map(|at| self.run_line(&chart.axis, direction, ticks, at))
            .collect()
    }

    /// A line of a chart in `look` at the value axis' place `at`, from `from` to `to` along the
    /// run ([`BarDirection`]): across a plot area whose bars run up, up one whose bars run
    /// right.
    fn value_line(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        direction: BarDirection,
        (from, to): (Length, Length),
        at: Length,
    ) -> Vec<Item> {
        match direction {
            BarDirection::Up => self.chart_rule(look, (from, to), at),
            BarDirection::Right => self.chart_upright(look, (from, to), at),
        }
    }

    /// A line of a chart in `look` at the run's place `at`, from `from` to `to` along the value
    /// axis ([`BarDirection`]): up a plot area whose bars run up, across one whose bars run
    /// right.
    fn run_line(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        direction: BarDirection,
        (from, to): (Length, Length),
        at: Length,
    ) -> Vec<Item> {
        match direction {
            BarDirection::Up => self.chart_upright(look, (from, to), at),
            BarDirection::Right => self.chart_rule(look, (from, to), at),
        }
    }

    /// A line of a chart from `top` to `bottom` down, centered on `x`, in the color and the
    /// width of `look`'s line, or nothing for a look without a line.
    pub(super) fn chart_upright(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        (top, bottom): (Length, Length),
        x: Length,
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, width)) = look.line(theme) else {
            return Vec::new();
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        vec![paint.layered_item(Item::Rect(Rect {
            x: x - width.div_toward_zero(2),
            y: top,
            width,
            height: bottom - top,
            color: paint.color,
        }))]
    }

    /// A line of a chart from `left` to `right` across, centered on `y`, in the color and the
    /// width of `look`'s line, or nothing for a look without a line.
    pub(super) fn chart_rule(
        &self,
        look: &f_office_drawingml::shape::ShapeLook,
        (left, right): (Length, Length),
        y: Length,
    ) -> Vec<Item> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, width)) = look.line(theme) else {
            return Vec::new();
        };
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        vec![paint.layered_item(Item::Rect(Rect {
            x: left,
            y: y - width.div_toward_zero(2),
            width: right - left,
            height: width,
            color: paint.color,
        }))]
    }

    /// The width of a chart's text in the run properties `props`, the sum of its advances: for
    /// a text of Arabic or Hebrew letters in the faces that draw its pieces
    /// ([`Self::chart_text`]).
    fn text_width(&mut self, props: &RunProps, text: &str) -> Length {
        if order::holds_right_to_left(text) {
            return self
                .chart_text(props, text)
                .map_or(Length::ZERO, |shaped| shaped.width());
        }
        let mut glyphs = Vec::new();
        self.shaper.measure(props, text, &mut glyphs);
        glyphs.iter().map(|g| g.advance).sum()
    }

    /// The single line height of the chart's font at `size` half-points.
    fn chart_line(&mut self, chart: &Columns, size: i64) -> Option<Length> {
        self.line_of(&chart_props(chart, size))
    }

    /// The single line height of the chart's font at the exact length `size`.
    pub(super) fn chart_line_at(&mut self, chart: &Columns, size: Length) -> Option<Length> {
        let mut props = styled_props(&chart.font, 0, crate::chart::AxisTextStyle::default());
        props.exact_size = Some(size);
        self.line_of(&props)
    }

    /// The line height of the face that `props` choose.
    fn line_of(&mut self, props: &RunProps) -> Option<Length> {
        let face = self.shaper.face(props, true)?;
        Some(self.shaper.faces().get(face)?.line_height())
    }

    /// The win line and the top of the category axis' font at the label size.
    fn label_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        self.lines_of(&category_props(chart, chart.label_size))
    }

    /// The win line and the top of the value axis' font at the value labels' size.
    fn value_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        self.lines_of(&chart_props(chart, chart.value_label_size))
    }

    /// The lines of the labels at the left of the plot area and below it, from the category
    /// labels' lines `category`: the value labels stand at the left and the category labels
    /// below, but for horizontal bars, whose category labels stand at the left. A deleted value
    /// axis, or one whose labels are none, has no labels at the left.
    fn plot_side_lines(&mut self, chart: &Columns, category: LabelLines) -> Option<SideLines> {
        let value = self.value_lines(chart)?;
        Some(if chart.group.is_horizontal_bars() {
            SideLines {
                left: Some(category),
                below: value,
            }
        } else {
            SideLines {
                left: (!chart.axis_forms.value_labels.absent()).then_some(value),
                below: self.category_row(chart, category)?,
            }
        })
    }

    /// The lines of the labels of the plot area whose category labels take their room by
    /// `below`: [`Self::unit_side_lines`] for the plot area of the unit ([`BelowLines::One`]),
    /// else [`Self::plot_side_lines`].
    fn side_lines_of(
        &mut self,
        chart: &Columns,
        category: LabelLines,
        below: BelowLines,
    ) -> Option<SideLines> {
        if below == BelowLines::One {
            self.unit_side_lines(chart, category)
        } else {
            self.plot_side_lines(chart, category)
        }
    }

    /// The lines of the labels of the plot area in which the target counts the units of a shown
    /// value axis, or of one whose labels are none ([`BelowLines::One`]): the value labels'
    /// lines stand at the left, also where the labels are none, and below in place of the
    /// category labels' band and part of the top. Horizontal bars and a deleted value axis keep
    /// the lines of the drawn plot area ([`Self::plot_side_lines`]).
    fn unit_side_lines(&mut self, chart: &Columns, category: LabelLines) -> Option<SideLines> {
        let drawn = self.plot_side_lines(chart, category)?;
        if chart.group.is_horizontal_bars() || chart.axis_forms.value_labels == ValueLabels::Deleted
        {
            return Some(drawn);
        }
        let value = self.value_lines(chart)?;
        Some(SideLines {
            left: Some(value),
            below: value,
        })
    }

    /// The win line and the top of the legend's face at the largest size of its surviving
    /// entries (`chart.legend_size` when no surviving `<c:legendEntry>` sets a larger `sz`).
    fn legend_lines(&mut self, chart: &Columns) -> Option<LabelLines> {
        let mut props = legend_props(chart);
        let max_size = legend::legend_entries(chart)
            .into_iter()
            .filter_map(|entry| entry.style.and_then(|s| s.size))
            .fold(chart.legend_size, i64::max);
        props.size = Some(max_size);
        self.lines_of(&props)
    }

    /// The win line and the top of the face that `props` choose.
    fn lines_of(&mut self, props: &RunProps) -> Option<LabelLines> {
        let face = self.shaper.face(props, true)?;
        let face = self.shaper.faces().get(face)?;
        Some(LabelLines {
            size: face.size,
            line: face.win_line(),
            top: face.win_top(),
            single_top: face.ascent(),
            single_line: face.line_height(),
            taller_line: face.taller_line(),
        })
    }
}

/// Clamps `[start, end]` into `[min_start, max_end]`, shifting the interval first to preserve
/// its span and shrinking it only when the span exceeds `max_end - min_start`.
fn clamp_span(
    (mut start, mut end): (Length, Length),
    (min_start, max_end): (Length, Length),
) -> Option<(Length, Length)> {
    if max_end <= min_start {
        return None;
    }
    if end > max_end {
        let shift = end - max_end;
        start -= shift;
        end = max_end;
    }
    if start < min_start {
        let shift = min_start - start;
        start = min_start;
        end = (end + shift).min(max_end);
    }
    (end > start).then_some((start, end))
}

/// The plot area of a manual layout in the edge mode: its box as parts of the frame's width
/// and height from its top left corner (ECMA-376 Part 1, 21.2.2.95), which is the plot area
/// itself when the layout is `inner`. When it is `outer`, the box holds the plot area
/// and its labels: [`CHART_LINES_OUTER_GAP`] and the value labels' region
/// (`labels`) at its left, half a line for the highest value label at its top, and
/// [`CHART_LINES_OUTER_GAP`], a band of category labels and a part of the top at its bottom.
fn manual_plot(
    layout: PlotLayout,
    frame: Edges<Length>,
    labels: Length,
    sides: SideLines,
) -> Option<Edges<Length>> {
    let layout_box = layout_edges(frame, layout.edges)?;
    if layout.inner {
        return Some(layout_box);
    }
    let below = sides.below;
    Some(Edges {
        left: layout_box.left + CHART_LINES_OUTER_GAP + labels,
        top: layout_box.top + sides.left_half_line(),
        right: layout_box.right,
        bottom: layout_box.bottom - (CHART_LINES_OUTER_GAP + below.band() + below.top_part()),
    })
}

/// One, the whole of a frame's width or height in a manual layout.
pub(super) const ONE: Decimal = Decimal {
    digits: 1,
    exponent: 0,
};

/// The box of a manual layout in the edge mode in the frame `frame`: its left edge, top edge,
/// width and height are `x`, `y`, `w` and `h` parts of the frame's width and height from its
/// top left corner (ECMA-376 Part 1, 21.2.2.95).
fn layout_edges(frame: Edges<Length>, layout: LayoutBox) -> Option<Edges<Length>> {
    let LayoutBox { x, y, w, h } = layout;
    let (left, top) = layout_corner(frame, LayoutCorner { x, y })?;
    Some(Edges {
        left,
        top,
        right: left + share(frame.right - frame.left, w, ONE)?,
        bottom: top + share(frame.bottom - frame.top, h, ONE)?,
    })
}

/// The corner of a manual layout in the edge mode in the frame `frame`: its left and its top
/// are `x` and `y` parts of the frame's width and height from its top left corner.
fn layout_corner(frame: Edges<Length>, corner: LayoutCorner) -> Option<(Length, Length)> {
    Some((
        frame.left + share(frame.right - frame.left, corner.x, ONE)?,
        frame.top + share(frame.bottom - frame.top, corner.y, ONE)?,
    ))
}

/// The run properties of the legend's names: the chart's text at the legend's size, bold or
/// italic as the legend's text properties say ([`crate::chart::LegendText`]).
fn legend_props(chart: &Columns) -> RunProps {
    RunProps {
        font_ascii: Some(chart.legend_font.clone()),
        font_hansi: Some(chart.legend_font.clone()),
        font_cs: chart.legend_complex_font.clone().map(Box::new),
        bold: chart.legend_text.bold.then_some(true),
        italic: chart.legend_text.italic.then_some(true),
        ..chart_props(chart, chart.legend_size)
    }
}

/// Run properties for a single legend entry, applying any per-entry `<c:legendEntry><c:txPr>`
/// overrides on top of [`legend_props`].
pub(super) fn legend_entry_props(
    chart: &Columns,
    style: Option<&crate::chart::LegendEntryStyle>,
) -> RunProps {
    let mut props = legend_props(chart);
    let Some(style) = style else {
        return props;
    };
    if let Some(size) = style.size {
        props.size = Some(size);
    }
    if let Some(bold) = style.bold {
        props.bold = bold.then_some(true);
    }
    if let Some(italic) = style.italic {
        props.italic = italic.then_some(true);
    }
    if let Some(font) = &style.font {
        props.font_ascii = Some(font.clone());
        props.font_hansi = Some(font.clone());
    }
    props
}

/// The run properties of the value axis' text at `size` half-points.
fn chart_props(chart: &Columns, size: i64) -> RunProps {
    styled_props(&chart.font, size, chart.axis_styles.value)
}

/// The run properties of the category axis' (or scatter x-axis') text at `size` half-points,
/// with the face of its complex script text.
fn category_props(chart: &Columns, size: i64) -> RunProps {
    RunProps {
        font_cs: chart.category_complex_font.clone().map(Box::new),
        ..styled_props(chart.category_font(), size, chart.axis_styles.category)
    }
}

/// The looks of the text of `chart` with the texts that the layout measures in each, for the
/// scan of the fonts that a document needs: `visit` takes each look with a line of text that
/// the layout measures in it, a line in the look of each of its pieces ([`labels::text_pieces`]
/// with `theme`), or with `None` for a look of which the layout takes the lines. The texts are
/// the chart's own, its titles, its category, series and legend names and the literal parts of
/// its labels, and its values in the number formats of its labels; the layout writes the
/// numbers of its axes in the same formats, so in the same characters.
pub(crate) fn chart_text_looks(
    chart: &Columns,
    theme: &Theme,
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let mut each = |props: &RunProps, text: Option<&str>| match text {
        Some(text) => piece_looks(theme, (props, text), visit),
        None => visit(props, None),
    };
    title_looks(chart, &mut each);
    let values: Vec<Decimal> = (chart.series.iter())
        .flat_map(|series| series.values.iter().flatten().copied())
        .collect();
    value_axis_looks(chart, &values, &mut each);
    category_looks(chart, &values, &mut each);
    legend_looks(chart, &mut each);
    if let Some(table) = chart.data_table.as_deref() {
        data_table::data_table_looks(chart, table, &mut each);
    }
    labels::data_label_looks(chart, &mut each);
    trendlines::trendline_looks(chart, &mut each);
}

/// Gives `visit` each line of `text` in the look of each of its pieces in `props`
/// ([`labels::text_pieces`]), for [`chart_text_looks`].
fn piece_looks(
    theme: &Theme,
    (props, text): (&RunProps, &str),
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    for line in text.split('\n').map(|line| line.trim_end_matches('\r')) {
        let pieces = labels::text_pieces(theme, props, line);
        for piece in pieces.iter().filter(|piece| !piece.text.is_empty()) {
            visit(&piece.props, Some(&piece.text));
        }
    }
}

/// The looks of the chart's title and of its axes' titles with their texts, for
/// [`chart_text_looks`]: the title's text ([`title::title_text_looks`]), and the lines by which
/// a title that is no overlay takes its room, of its own font in a pie or a doughnut and of the
/// chart's font in regular above another chart's legend and plot area.
fn title_looks(chart: &Columns, each: &mut dyn FnMut(&RunProps, Option<&str>)) {
    if let Some(title) = &chart.title {
        if !title.overlay {
            let line = if matches!(
                chart.group,
                ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. }
            ) {
                RunProps {
                    font_ascii: Some(title.font.clone()),
                    font_hansi: Some(title.font.clone()),
                    exact_size: Some(title.size_length()),
                    ..RunProps::default()
                }
            } else {
                styled_props(&chart.font, 0, crate::chart::AxisTextStyle::default())
            };
            each(&line, None);
        }
        if let Some(text) = &title.text {
            let size = (title.size, title.exact_size);
            title::title_text_looks(text, &title.font, size, each);
        }
    }
    if let AxisTitles::Drawn { value, category } = &chart.axis_titles {
        for axis_title in [value, category].into_iter().flatten() {
            title::axis_title_looks(axis_title, each);
        }
    }
}

/// The looks of the labels, titles and units of the value axes with their texts, for
/// [`chart_text_looks`]: the values `values` in the number format of each axis, and the line of
/// the chart's text's font, by which a deleted value axis takes its room.
fn value_axis_looks(
    chart: &Columns,
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    if let Some(sec) = chart.secondary_axis.as_deref() {
        let props = styled_props(&sec.font, sec.label_size, sec.style);
        written_looks((&props, &sec.format), values, each);
        let sec_title = sec.title.as_ref().map(|title| &title.title);
        for title in [sec_title, sec.unit_label.as_deref()].into_iter().flatten() {
            title::axis_title_looks(title, each);
        }
    }
    if let Some(unit) = chart.unit_label.as_deref() {
        title::axis_title_looks(unit, each);
    }
    let value_props = chart_props(chart, chart.value_label_size);
    match &chart.value_format {
        Some(format) => written_looks((&value_props, format), values, each),
        None => each(&value_props, None),
    }
    if chart.axis_forms.value_labels == ValueLabels::Deleted {
        let plain = crate::chart::AxisTextStyle::default();
        each(
            &styled_props(&chart.text_font, chart.text_size, plain),
            None,
        );
    }
}

/// The looks of the legend's names with their texts, for [`chart_text_looks`]: the legend's
/// line and each entry's name in its own look; a category without a name lists its key alone,
/// which the layout measures as a zero.
fn legend_looks(chart: &Columns, each: &mut dyn FnMut(&RunProps, Option<&str>)) {
    if chart.legend.is_none() {
        return;
    }
    each(&legend_props(chart), None);
    for entry in legend::legend_entries(chart) {
        let name = entry.name.filter(|name| !name.is_empty());
        each(
            &legend_entry_props(chart, entry.style),
            Some(name.unwrap_or("0")),
        );
    }
}

/// The look of the category axis' (or scatter x-axis') labels with their texts, for
/// [`chart_text_looks`]: the category names, or their numbers, the names of every level of a
/// multi-level axis, and the x values `values` in all their digits.
fn category_looks(
    chart: &Columns,
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let props = category_props(chart, chart.label_size);
    written_looks((&props, &LabelFormat::all_digits()), values, each);
    each(&props, Some("0"));
    match &chart.category_names {
        Some(names) => names
            .iter()
            .for_each(|name| each(&props, Some(name.as_str()))),
        None => (1..=chart.categories).for_each(|number| each(&props, Some(&number.to_string()))),
    }
    let levels = chart
        .category_levels
        .iter()
        .flat_map(|levels| &levels.levels);
    for name in levels.flatten().flatten() {
        each(&props, Some(name.as_str()));
    }
}

/// The look `props` with the values `values` written in the number format `format`, for
/// [`chart_text_looks`].
fn written_looks(
    (props, format): (&RunProps, &LabelFormat),
    values: &[Decimal],
    each: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    each(props, None);
    for &value in values {
        if let Some((text, _)) = labels::written_plain_text(format, value) {
            each(props, Some(&text));
        }
    }
}

/// Run properties with `font`, `size` half-points, and axis emphasis `style`.
fn styled_props(
    font: &crate::props::FontRef,
    size: i64,
    style: crate::chart::AxisTextStyle,
) -> RunProps {
    RunProps {
        font_ascii: Some(font.clone()),
        font_hansi: Some(font.clone()),
        size: Some(size),
        bold: style.bold.then_some(true),
        italic: style.italic.then_some(true),
        ..RunProps::default()
    }
}

mod areas;
mod bars;
mod best_fit;
mod categories;
mod columns_3d;
mod data_table;
mod error_bars;
mod labels;
mod leaders;
mod legend;
mod legend_wraps;
mod order;
mod pie;
mod regression;
mod scatter;
mod smooth;
#[cfg(test)]
mod tests;
mod title;
mod trendlines;
mod wrap;
