//! Chart trendlines (`<c:trendline>`, ECMA-376 Part 1, 21.2.2.211): their reading, their looks
//! on a target that draws them, and the categories that they add to a category or a date axis.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_units::scale::{HALF_POINTS_PER_POINT, PERCENT, TENTHS};
use f_office_units::{Edges, Length};
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::error_bars::{ErrorBars, read_error_look};
use super::{
    BarStacking, CategoryLevels, ChartGroup, ChartSeries, ChartText, DataLabelBox, DataLabelTurn,
    Decimal, ElementLook, Emphasis, Flag, FormatCode, LabelFormat, LabelPlace, Look,
    PointLabelLayout, RichLabelPart, RichTextRead, Series, StyleLineMode, own_num_fmt,
    read_label_box, read_point_layout, read_point_rich_lines, read_value, text_fill, text_font,
    text_size, val_case,
};
use crate::floating::body_insets;
use crate::ns::{A, C};
use crate::params::{CHART_DATA_LABEL_INSETS, MAX_CHART_POINTS, MAX_TRENDLINE_CATEGORIES_BEFORE};
use crate::props::FontRef;
use crate::reader::PartReader;
use crate::reader::settings::PlotRules;
use crate::warnings::DrawingMlWarning;

/// The kind of a trendline (`ST_TrendlineType`, 21.2.3.50) that a target draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrendlineKind {
    /// The straight line of the least squares (`linear`).
    Linear,
    /// The polynomial of the least squares of this power, 2 to 6 (`poly` with `<c:order>`).
    Polynomial(usize),
    /// `a` times e to the power `b` x (`exp`), the least squares of the values' logarithms.
    Exponential,
    /// `a` times the logarithm of x and a constant (`log`), the least squares.
    Logarithmic,
    /// `a` times x to the power `b` (`power`), the least squares of both logarithms.
    Power,
    /// The mean of each point and the points before it, this many together (`movingAvg` with
    /// `<c:period>`).
    MovingAverage(usize),
}

impl TrendlineKind {
    /// Whether the line is a function of x, which `c:forward` and `c:backward` extend and whose
    /// equation a label shows, and not a moving average.
    #[must_use]
    pub const fn is_regression(self) -> bool {
        !matches!(self, Self::MovingAverage(_))
    }

    /// Whether the line has no value at or before x = 0.
    const fn needs_positive_x(self) -> bool {
        matches!(self, Self::Logarithmic | Self::Power)
    }

    /// The name of a trendline of this kind of the series `series` that writes no `<c:name>`,
    /// as Office in English writes it.
    fn automatic_name(self, series: &str) -> String {
        match self {
            Self::Linear => format!("Linear ({series})"),
            Self::Polynomial(_) => format!("Poly. ({series})"),
            Self::Exponential => format!("Expon. ({series})"),
            Self::Logarithmic => format!("Log. ({series})"),
            Self::Power => format!("Power ({series})"),
            Self::MovingAverage(period) => format!("{period} per. Mov. Avg. ({series})"),
        }
    }
}

/// A trendline of a drawn chart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trendline {
    /// The index of its series in [`super::Columns::series`].
    pub series: usize,
    /// Its kind.
    pub kind: TrendlineKind,
    /// Its name in the legend.
    pub name: String,
    /// How far it runs beyond the last x value (`c:forward`).
    pub forward: Decimal,
    /// How far it runs before the first x value (`c:backward`).
    pub backward: Decimal,
    /// The value that it takes where x is 0, or where x is 1 for the line of a logarithm or a
    /// power (`c:intercept`), in the units that the axis shows.
    pub intercept: Option<Decimal>,
    /// The display unit by which the values of its series are divided; its equation is that of
    /// the undivided values.
    pub unit: Option<Decimal>,
    /// The look of its line.
    pub look: ShapeLook,
    /// Its label (`c:trendlineLbl`), or `None` when it shows neither its equation nor R².
    pub label: Option<Box<TrendlineLabel>>,
}

impl Trendline {
    /// Divides the intercept by the axis' display unit `unit`.
    pub(super) fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        if let (Some(unit), Some(intercept)) = (unit, &mut self.intercept) {
            *intercept = intercept.divided_by(unit)?;
        }
        self.unit = unit;
        Some(())
    }
}

/// The label of a trendline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrendlineLabel {
    /// What it says.
    pub text: TrendlineText,
    /// The format of a number whose sign stands apart, as in a sum of terms.
    pub format: LabelFormat,
    /// The format of a number that holds its sign.
    pub signed_format: LabelFormat,
    /// The size of its text, in half-points.
    pub size: i64,
    /// The font of its text.
    pub font: FontRef,
    /// Whether its text is bold.
    pub bold: bool,
    /// Whether its text is italic.
    pub italic: bool,
    /// The fill of its text, or `None` for the automatic color.
    pub fill: Option<DrawColor>,
    /// The insets of its text box.
    pub insets: Edges<Length>,
    /// Its manual place.
    pub layout: PointLabelLayout,
    /// The fill and the outline of its box.
    pub box_look: Option<Box<DataLabelBox>>,
}

/// What the label of a trendline says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrendlineText {
    /// Its equation (`c:dispEq`), R² (`c:dispRSqr`) or both, each on a line of its own.
    Computed {
        /// Whether it shows the equation.
        equation: bool,
        /// Whether it shows R².
        r_squared: bool,
    },
    /// The lines of its own text (`c:tx`), in the place of both.
    Own(Vec<String>),
}

/// The x values of a drawn chart's categories: 1, 2, 3 and on for a category axis, and the
/// serial days of a date axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CategoryPlaces {
    /// The x value of the first category, which a trendline may have added.
    pub origin: i64,
    /// The first x value of the series' own categories.
    pub first: i64,
    /// The last x value of the series' own categories.
    pub last: i64,
}

/// The trendlines and error bars that a part writes and that its drawn chart leaves out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOutExtras {
    /// A trendline.
    pub trendlines: bool,
    /// The label of a drawn trendline.
    pub trendline_labels: bool,
    /// Error bars.
    pub error_bars: bool,
}

impl ChartGroup {
    /// How the bar series or the line series among which the series `index` stands stack, or
    /// `None` for a group whose series take no trendline and no error bars here.
    pub(super) const fn series_stacking(&self, index: usize) -> Option<BarStacking> {
        match *self {
            Self::Scatter { .. } => Some(BarStacking::Clustered),
            Self::Lines {
                secondary: Some((start, stacking)),
                ..
            } if index >= start => Some(stacking),
            Self::Columns { stacking, .. }
            | Self::Bars { stacking, .. }
            | Self::Lines { stacking, .. } => Some(stacking),
            Self::Combo {
                bar_count,
                stacking,
                line_stacking,
                ..
            } => Some(if index < bar_count {
                stacking
            } else {
                line_stacking
            }),
            Self::Areas { .. }
            | Self::Columns3D { .. }
            | Self::Pie { .. }
            | Self::Doughnut { .. } => None,
        }
    }

    /// Whether the target's rules for trendlines and error bars hold for the series `index`:
    /// a series that stands alone or on the sum of those before it, not on their shares.
    pub(super) const fn takes_extras(&self, index: usize) -> bool {
        matches!(
            self.series_stacking(index),
            Some(BarStacking::Clustered | BarStacking::Stacked)
        )
    }
}

/// `ST_TrendlineType`, with the kinds that take a count from another element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WrittenKind {
    Linear,
    Polynomial,
    Exponential,
    Logarithmic,
    Power,
    MovingAverage,
}

const TRENDLINE_TYPE: &Values<WrittenKind> = &Values::new(&[
    own("exp", WrittenKind::Exponential),
    own("linear", WrittenKind::Linear),
    own("log", WrittenKind::Logarithmic),
    own("movingAvg", WrittenKind::MovingAverage),
    own("poly", WrittenKind::Polynomial),
    own("power", WrittenKind::Power),
]);

/// A `<c:trendline>` of a series as the part writes it.
pub(super) struct TrendlineMarkup {
    /// Its kind, or `None` for one that F-Office does not draw.
    kind: Option<TrendlineKind>,
    name: Option<String>,
    forward: Decimal,
    backward: Decimal,
    intercept: Option<Decimal>,
    look: ElementLook,
    label: LabelRead,
}

/// What a trendline writes of its label.
enum LabelRead {
    /// It shows neither its equation nor R².
    Hidden,
    /// A label in a form that F-Office draws.
    Shown(Box<LabelMarkup>),
    /// Another label.
    Other,
}

/// A label that F-Office draws, before the chart text gives the size and the font that it
/// leaves open.
struct LabelMarkup {
    text: TrendlineText,
    format: FormatCode,
    size: Option<i64>,
    font: Option<FontRef>,
    emphasis: Emphasis,
    fill: Look<Option<DrawColor>>,
    insets: Edges<Length>,
    layout: PointLabelLayout,
    box_look: Option<DataLabelBox>,
}

impl TrendlineMarkup {
    /// Reads the trendlines of the series `ser`, in their order.
    pub(super) fn read_all(reader: &mut PartReader, ser: NodeId) -> Vec<Self> {
        let doc = reader.doc;
        doc.child_elements(ser)
            .filter(|&node| doc.is(node, C, "trendline"))
            .map(|node| Self::read_one(reader, node))
            .collect()
    }

    fn read_one(reader: &mut PartReader, node: NodeId) -> Self {
        let doc = reader.doc;
        let kind = val_case(reader, node, "trendlineType", TRENDLINE_TYPE)
            .and_then(|kind| kind.counted(reader, node));
        let mut number = |name| read_value(reader, node, name, Decimal::parse);
        let (forward, backward) = (number("forward"), number("backward"));
        let intercept = number("intercept");
        Self {
            kind,
            name: doc
                .child(node, C, "name")
                .map(|name| doc.text_content(name))
                .filter(|name| !name.is_empty()),
            forward: forward.unwrap_or(Decimal::ZERO),
            backward: backward.unwrap_or(Decimal::ZERO),
            intercept,
            look: read_error_look(doc, node),
            label: LabelRead::of(reader, node),
        }
    }

    /// The trendline of the series `series`, named `series_name`, of a drawn chart whose text is
    /// `text`, or `None` for one of a kind that F-Office does not draw, that runs back by less
    /// than nothing, or whose factor is given as no more than nothing. A label that F-Office does not draw sets `labels_left_out`.
    fn drawn(
        self,
        (series, series_name): (usize, &str),
        (rules, text): (PlotRules, &ChartText),
        (labels_left_out, warnings): (&mut bool, &mut Warnings<DrawingMlWarning>),
    ) -> Option<Trendline> {
        let kind = self.kind?;
        let factor = matches!(kind, TrendlineKind::Exponential | TrendlineKind::Power);
        let no_factor = factor && self.intercept.is_some_and(|value| value.digits <= 0);
        if self.forward.digits < 0 || self.backward.digits < 0 || no_factor {
            return None;
        }
        let look = self
            .look
            .drawn(StyleLineMode::LegacyDarkAxes, (Geometry::Line, None));
        warnings.extend(look.warnings, std::convert::identity);
        let label = match self.label {
            LabelRead::Shown(label) if kind.is_regression() => {
                let drawn = label.drawn(rules, text, warnings);
                *labels_left_out |= drawn.is_none();
                drawn.map(Box::new)
            }
            LabelRead::Other if kind.is_regression() => {
                *labels_left_out = true;
                None
            }
            LabelRead::Hidden | LabelRead::Shown(_) | LabelRead::Other => None,
        };
        Some(Trendline {
            series,
            kind,
            name: self
                .name
                .unwrap_or_else(|| kind.automatic_name(series_name)),
            forward: self.forward,
            backward: self.backward,
            intercept: self.intercept,
            unit: None,
            look: look.value,
            label,
        })
    }
}

impl WrittenKind {
    /// The kind with the count that the trendline `node` writes for it.
    fn counted(self, reader: &mut PartReader, node: NodeId) -> Option<TrendlineKind> {
        match self {
            Self::Linear => Some(TrendlineKind::Linear),
            Self::Exponential => Some(TrendlineKind::Exponential),
            Self::Logarithmic => Some(TrendlineKind::Logarithmic),
            Self::Power => Some(TrendlineKind::Power),
            Self::Polynomial => read_value(reader, node, "order", f_office_drawingml::integer)
                .map_or(Some(LEAST_ORDER), |order| usize::try_from(order).ok())
                .filter(|order| (LEAST_ORDER..=MOST_ORDER).contains(order))
                .map(TrendlineKind::Polynomial),
            Self::MovingAverage => {
                let period = read_value(reader, node, "period", f_office_drawingml::integer)
                    .unwrap_or(LEAST_PERIOD);
                usize::try_from(period)
                    .ok()
                    .filter(|_| period >= LEAST_PERIOD)
                    .map(TrendlineKind::MovingAverage)
            }
        }
    }
}

/// The least and the default `ST_Order` (ECMA-376 Part 1, 21.2.3.31), and the greatest.
const LEAST_ORDER: usize = 2;
const MOST_ORDER: usize = 6;

/// The least and the default `ST_Period` (ECMA-376 Part 1, 21.2.3.32).
const LEAST_PERIOD: i64 = 2;

impl LabelRead {
    /// Reads which of its equation and R² the trendline `node` shows, and its label.
    fn of(reader: &mut PartReader, node: NodeId) -> Self {
        let doc = reader.doc;
        let missing = reader.missing_chart_flags();
        let shows = |name| Flag::of(doc, node, name).reads_on(missing, false);
        let (equation, r_squared) = (shows("dispEq"), shows("dispRSqr"));
        if !equation && !r_squared {
            return Self::Hidden;
        }
        let text = TrendlineText::Computed {
            equation,
            r_squared,
        };
        LabelMarkup::read(reader, doc.child(node, C, "trendlineLbl"), text)
            .map_or(Self::Other, |label| Self::Shown(Box::new(label)))
    }
}

impl LabelMarkup {
    /// Reads the label `node` of a trendline that says `computed` unless it has a text of its
    /// own, or `None` for a turned label, a text with fields or in several looks, or a place that
    /// F-Office does not read.
    fn read(
        reader: &mut PartReader,
        node: Option<NodeId>,
        computed: TrendlineText,
    ) -> Option<Self> {
        let doc = reader.doc;
        let Some(node) = node else {
            return Some(Self {
                text: computed,
                format: FormatCode::general(),
                size: None,
                font: None,
                emphasis: Emphasis::default(),
                fill: Look::new(None, Warnings::new()),
                insets: body_insets(reader, None, CHART_DATA_LABEL_INSETS),
                layout: PointLabelLayout::Automatic,
                box_look: None,
            });
        };
        let body = doc
            .child(node, C, "txPr")
            .and_then(|text| doc.child(text, A, "bodyPr"));
        if DataLabelTurn::of_body(doc, body).unwrap_or_default() != DataLabelTurn::None {
            return None;
        }
        let text = label_text(doc, node, computed)?;
        let look = match text {
            TrendlineText::Own(_) => TextLook::of_own_text(doc, node)?,
            TrendlineText::Computed { .. } => TextLook {
                size: text_size(reader, node),
                font: text_font(doc, node),
                emphasis: Emphasis::read(doc, node),
                fill: text_fill(doc, node),
            },
        };
        Some(Self {
            text,
            format: own_num_fmt(doc, node).unwrap_or_else(FormatCode::general),
            size: look.size,
            font: look.font,
            emphasis: look.emphasis,
            fill: look.fill,
            insets: body_insets(reader, body, CHART_DATA_LABEL_INSETS),
            layout: read_point_layout(reader, node)?,
            box_look: doc
                .child(node, C, "spPr")
                .and_then(|props| read_label_box(doc, props)),
        })
    }

    /// The label in a chart whose text is `text`, or `None` when the target does not write its
    /// number format.
    fn drawn(
        self,
        rules: PlotRules,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<TrendlineLabel> {
        let (bold, italic) = self.emphasis.drawn(text.bold);
        warnings.extend(self.fill.warnings, std::convert::identity);
        Some(TrendlineLabel {
            text: self.text,
            signed_format: self.format.decided(rules, LabelPlace::SignedCoefficient)?,
            format: self.format.decided(rules, LabelPlace::Coefficient)?,
            size: text.size(self.size),
            font: text.font(self.font),
            bold,
            italic,
            fill: self.fill.value,
            insets: self.insets,
            layout: self.layout,
            box_look: self.box_look.map(Box::new),
        })
    }
}

/// The look of the text of a label, where it says so.
#[derive(PartialEq)]
struct TextLook {
    size: Option<i64>,
    font: Option<FontRef>,
    emphasis: Emphasis,
    fill: Look<Option<DrawColor>>,
}

impl TextLook {
    /// The one look of the runs of the own text (`c:tx`) of the label `node`: what each run
    /// (`a:rPr`) or else its paragraph (`a:defRPr`) sets. `None` when they have several looks,
    /// or when neither sets the size, for which the target takes one that is not the chart's.
    fn of_own_text(doc: &Document, node: NodeId) -> Option<Self> {
        let rich = doc.child(doc.child(node, C, "tx")?, C, "rich")?;
        let mut found: Option<Self> = None;
        for paragraph in doc.child_elements(rich).filter(|&p| doc.is(p, A, "p")) {
            let defaults = doc
                .child(paragraph, A, "pPr")
                .and_then(|props| doc.child(props, A, "defRPr"));
            for run in (doc.child_elements(paragraph)).filter(|&run| doc.is(run, A, "r")) {
                let look = Self::of_run(doc, [doc.child(run, A, "rPr"), defaults])?;
                if found.as_ref().is_some_and(|found| *found != look) {
                    return None;
                }
                found = Some(look);
            }
        }
        found
    }

    /// The look of a run with the properties `places`, the first that sets a part first.
    fn of_run(doc: &Document, places: [Option<NodeId>; 2]) -> Option<Self> {
        let set = |name: &str| {
            (places.iter().flatten()).find_map(|&props| doc.attribute(props, None, name))
        };
        let holder =
            |name: &str| (places.iter().flatten()).find_map(|&props| doc.child(props, A, name));
        let hundredths = set("sz").and_then(f_office_drawingml::integer)?;
        let mut warnings = Warnings::new();
        let fill = holder("solidFill").and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
        Some(Self {
            size: Some(hundredths * HALF_POINTS_PER_POINT / PERCENT),
            font: holder("latin")
                .and_then(|latin| doc.attribute(latin, None, "typeface"))
                .map(FontRef::of_typeface),
            emphasis: Emphasis {
                bold: set("b").map(f_office_drawingml::boolean),
                italic: set("i").map(f_office_drawingml::boolean),
            },
            fill: Look::new(fill, warnings),
        })
    }
}

/// The own text of the trendline label `node`, or `computed` without one; `None` for a text that
/// holds a field.
fn label_text(doc: &Document, node: NodeId, computed: TrendlineText) -> Option<TrendlineText> {
    let paragraphs = match read_point_rich_lines(doc, node) {
        RichTextRead::Absent => return Some(computed),
        RichTextRead::Unsupported => return None,
        RichTextRead::Lines(paragraphs) => paragraphs,
    };
    let mut lines = Vec::with_capacity(paragraphs.len());
    for paragraph in paragraphs {
        let mut text = String::new();
        for part in paragraph.parts {
            let RichLabelPart::Text(own) = part else {
                return None;
            };
            text.push_str(&own);
        }
        lines.extend(text.split('\n').map(str::to_owned));
    }
    Some(TrendlineText::Own(lines))
}

/// Resolves the trendlines of the series `series` of a chart of `group`, in the legend's order,
/// and sets in `left_out` what the target does not draw of them: every trendline without
/// [`PlotRules::draws_trendlines`], one of a chart with a data table (`has_table`) or of a series
/// that is not [`ChartGroup::takes_extras`], one of another form, and one of a scatter chart that
/// [`runs_back_to_zero`].
pub(super) fn resolve_trendlines(
    (group, has_table): (&ChartGroup, bool),
    series: &mut [ChartSeries],
    (rules, text): (PlotRules, &ChartText),
    (left_out, warnings): (&mut LeftOutExtras, &mut Warnings<DrawingMlWarning>),
) -> Vec<Trendline> {
    let mut drawn = Vec::new();
    for (index, one) in series.iter_mut().enumerate() {
        let markups = std::mem::take(&mut one.trendlines);
        let takes = rules.draws_trendlines() && !has_table && group.takes_extras(index);
        for markup in markups {
            let line = takes
                .then(|| {
                    markup.drawn(
                        (index, one.name.as_deref().unwrap_or_default()),
                        (rules, text),
                        (&mut left_out.trendline_labels, warnings),
                    )
                })
                .flatten()
                .filter(|line| {
                    let ChartGroup::Scatter { x_values, .. } = group else {
                        return true;
                    };
                    let first = x_values.get(index).and_then(|xs| xs.iter().min());
                    !first.is_some_and(|&first| runs_back_to_zero(line, first))
                });
            left_out.trendlines |= line.is_none();
            drawn.extend(line);
        }
    }
    drawn
}

/// Whether the trendline `line` of points from the x value `first` on, above 0, runs back to
/// where it has no value. The target draws a part of such a line, whose rule is not known.
fn runs_back_to_zero(line: &Trendline, first: Decimal) -> bool {
    line.kind.needs_positive_x() && first > Decimal::ZERO && line.backward >= first
}

/// Leaves out of `trendlines` those that run farther beyond a chart's `count` categories than it
/// draws them, more than `most_before` categories before the first one or up to more than `limit`
/// in all, and gives how many categories the others add before the first one and after the last.
/// A line that runs back by a part of a category adds none for it, and one that runs on by a part
/// of up to a half adds none.
pub(super) fn added_categories(
    trendlines: &mut Vec<Trendline>,
    count: usize,
    (most_before, limit): (usize, usize),
    left_out: &mut LeftOutExtras,
) -> (usize, usize) {
    let mut added = (0, 0);
    trendlines.retain(|line| {
        if !line.kind.is_regression() {
            return true;
        }
        let room = whole_part(line.backward)
            .zip(nearest_whole(line.forward))
            .filter(|&(before, after)| {
                before <= most_before
                    && count
                        .checked_add(before)
                        .and_then(|sum| sum.checked_add(after))
                        .is_some_and(|sum| sum <= limit)
            });
        if let Some((before, after)) = room {
            added = (added.0.max(before), added.1.max(after));
        } else {
            left_out.trendlines = true;
        }
        room.is_some()
    });
    added
}

/// The whole number at or below `value`, which is not below zero.
fn whole_part(value: Decimal) -> Option<usize> {
    usize::try_from(super::date_axis::decimal_floor_int(value)?).ok()
}

/// The whole number nearest to `value`, which is not below zero, the lower one of two as near.
fn nearest_whole(value: Decimal) -> Option<usize> {
    let floor = super::date_axis::decimal_floor_int(value)?;
    let middle = Decimal {
        digits: floor.checked_mul(TENTHS)?.checked_add(TENTHS / 2)?,
        exponent: -1,
    };
    usize::try_from(floor)
        .ok()?
        .checked_add(usize::from(middle < value))
}

/// Adds the categories that `trendlines` need to a chart of `categories` categories on a category
/// axis, as blank points of `series` and empty `names`, and gives the count and the x values of
/// the categories then.
pub(super) fn extend_categories(
    trendlines: &mut Vec<Trendline>,
    categories: usize,
    (series, error_bars, names): (
        &mut [Series],
        &mut [Option<ErrorBars>],
        &mut Option<Vec<String>>,
    ),
    (levels, left_out): (Option<&CategoryLevels>, &mut LeftOutExtras),
) -> (usize, CategoryPlaces) {
    // The labels of several levels have no rule for a category of no level.
    let limits = if levels.is_some() {
        (0, categories)
    } else {
        (MAX_TRENDLINE_CATEGORIES_BEFORE, MAX_CHART_POINTS)
    };
    let first = Decimal {
        digits: 1,
        exponent: 0,
    };
    trendlines.retain(|line| {
        let back = runs_back_to_zero(line, first);
        left_out.trendlines |= back;
        !back
    });
    let (before, after) = added_categories(trendlines, categories, limits, left_out);
    let count = categories + before + after;
    if before > 0 {
        for (index, one) in series.iter_mut().enumerate() {
            let mapping: Vec<_> = (0..one.values.len())
                .map(|point| Some(point + before))
                .collect();
            one.values.splice(0..0, std::iter::repeat_n(None, before));
            let bars = error_bars.get_mut(index).and_then(Option::as_mut);
            super::date_axis::remap_series_extras(one, bars, &mapping, count);
        }
    }
    if let Some(names) = names.as_mut().filter(|_| count > categories) {
        names.splice(0..0, std::iter::repeat_n(String::new(), before));
        names.resize(count, String::new());
    }
    let whole = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let places = CategoryPlaces {
        origin: 1 - whole(before),
        first: 1,
        last: whole(categories),
    };
    (count, places)
}
