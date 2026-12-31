//! Chart error bars (`<c:errBars>`, ECMA-376 Part 1, 21.2.2.55): parsing and style resolution for
//! vertical (`Columns`, `Lines`, `Combo`) and horizontal (`Bars`) 2-D series, and for both
//! directions of `Scatter` series.

use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_paint::Rgb;
use f_office_units::Length;
use f_office_warnings::{Warned, Warnings};
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    CachedValues, ChartGroup, ChartSeries, Decimal, ElementLook, FILLS, Flag, LeftOutExtras,
    StyleLineMode, cached_values, line_look, val_case, value,
};
use crate::ns::{A, C};
use crate::reader::PartReader;
use crate::reader::settings::PlotRules;
use crate::warnings::DrawingMlWarning;

/// Which direction(s) from the anchor value an error bar extends (`ST_ErrBarType`, 21.2.3.14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorBarType {
    /// Positive and negative directions (`both`, default).
    Both,
    /// Positive direction only (`plus`).
    Plus,
    /// Negative direction only (`minus`).
    Minus,
}

/// How an error bar determines its error magnitude (`ST_ErrValType`, 21.2.3.16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorBarValue {
    /// Constant offset in value-axis units (`fixedVal`, `<c:val>`).
    Fixed(Decimal),
    /// Percentage of each point's value (`percentage`, `<c:val>` in percent).
    Percentage(Decimal),
    /// Sample standard error `s / sqrt(n)` of the series' numeric points (`stdErr`).
    StdErr,
    /// Multiple `val * s` of the series' sample standard deviation, centered at the series mean
    /// (`stdDev`, `<c:val>`).
    StdDev(Decimal),
    /// Per-point positive and negative extents (`cust`, `<c:plus>` and `<c:minus>`).
    Custom {
        /// Positive error magnitude per category point (`<c:plus>`).
        plus: Vec<Option<Decimal>>,
        /// Negative error magnitude per category point (`<c:minus>`).
        minus: Vec<Option<Decimal>>,
    },
}

/// Resolved error-bar specification attached to a 2-D Cartesian chart series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorBars {
    /// Positive, negative, or both sides (`<c:errBarType>`).
    pub bar_type: ErrorBarType,
    /// Value computation rule (`<c:errValType>`).
    pub value: ErrorBarValue,
    /// Whether perpendicular end caps are drawn (`!<c:noEndCap>`).
    pub end_cap: bool,
    /// Resolved line look for the stems and end caps.
    pub look: ShapeLook,
}

impl ErrorBars {
    /// Divides fixed or custom error magnitudes by the axis display unit `unit`.
    pub(super) fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        let Some(unit) = unit else {
            return Some(());
        };
        match &mut self.value {
            ErrorBarValue::Fixed(val) => *val = val.divided_by(unit)?,
            ErrorBarValue::Custom { plus, minus } => {
                for entry in plus.iter_mut().chain(minus.iter_mut()).flatten() {
                    *entry = entry.divided_by(unit)?;
                }
            }
            ErrorBarValue::Percentage(_) | ErrorBarValue::StdErr | ErrorBarValue::StdDev(_) => {}
        }
        Some(())
    }
}

/// Axis direction of `<c:errBars>` (`ST_ErrDir`, 21.2.3.15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorDir {
    X,
    Y,
}

/// Value-type discriminator of `<c:errBars>` (`ST_ErrValType`, 21.2.3.16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawValType {
    Cust,
    FixedVal,
    Percentage,
    StdDev,
    StdErr,
}

const ERR_DIR: &Values<ErrorDir> = &Values::new(&[own("x", ErrorDir::X), own("y", ErrorDir::Y)]);

const ERR_BAR_TYPE: &Values<ErrorBarType> = &Values::new(&[
    own("both", ErrorBarType::Both),
    own("plus", ErrorBarType::Plus),
    own("minus", ErrorBarType::Minus),
]);

const ERR_VAL_TYPE: &Values<RawValType> = &Values::new(&[
    own("cust", RawValType::Cust),
    own("fixedVal", RawValType::FixedVal),
    own("percentage", RawValType::Percentage),
    own("stdDev", RawValType::StdDev),
    own("stdErr", RawValType::StdErr),
]);

/// Unresolved `<c:errBars>` markup read from `<c:ser>` before target style resolution.
pub(super) struct ErrorBarsMarkup {
    dir: Option<ErrorDir>,
    bar_type: ErrorBarType,
    value: ErrorBarValue,
    end_cap: bool,
    look: ElementLook,
}

impl ErrorBarsMarkup {
    /// Reads the `<c:errBars>` children of `ser`, each `None` when it gives no error amount that
    /// F-Office reads.
    pub(super) fn read_all(reader: &mut PartReader, ser: NodeId) -> Vec<Option<Self>> {
        let nodes: Vec<NodeId> = reader
            .doc
            .child_elements(ser)
            .filter(|&n| reader.doc.is(n, C, "errBars"))
            .collect();
        nodes
            .into_iter()
            .map(|node| Self::read_one(reader, node))
            .collect()
    }

    fn read_one(reader: &mut PartReader, node: NodeId) -> Option<Self> {
        let dir = val_case(reader, node, "errDir", ERR_DIR);
        let bar_type =
            val_case(reader, node, "errBarType", ERR_BAR_TYPE).unwrap_or(ErrorBarType::Both);
        let val_type = val_case(reader, node, "errValType", ERR_VAL_TYPE)?;
        let missing = reader.missing_chart_flags();
        let no_end_cap = Flag::of(reader.doc, node, "noEndCap").reads_on(missing, false);
        let value = read_error_value(reader, node, val_type)?;
        let look = read_error_look(reader.doc, node);
        Some(Self {
            dir,
            bar_type,
            value,
            end_cap: !no_end_cap,
            look,
        })
    }

    /// Resolves `self` under `StyleLineMode::LegacyDarkAxes` (bare `<c:errBars>` paints in
    /// untinted `Dark1` using the theme's first line style).
    fn resolve(self, warnings: &mut Warnings<DrawingMlWarning>) -> ErrorBars {
        let look = self
            .look
            .drawn(StyleLineMode::LegacyDarkAxes, (Geometry::Line, None));
        warnings.extend(look.warnings, |w| w);
        ErrorBars {
            bar_type: self.bar_type,
            value: self.value,
            end_cap: self.end_cap,
            look: look.value,
        }
    }
}

/// The error bars of the series of a chart, one slot for each series, and no slot in a chart
/// without them.
#[derive(Default)]
pub(super) struct SeriesErrorBars {
    /// Those along the value axis.
    pub(super) values: Vec<Option<ErrorBars>>,
    /// Those along the x axis of a scatter chart.
    pub(super) across: Vec<Option<ErrorBars>>,
}

/// Resolves the `<c:errBars>` of the series of a chart of `group` under
/// `ChartStyleLook::StyleTwo`, and sets in `left_out` whether the chart draws not all of them. A
/// scatter series takes one along each axis, the value axis for one that names none; a series of
/// another kind takes one along its value axis, whatever axis it names.
pub(super) fn resolve_series_error_bars(
    group: &ChartGroup,
    series: &mut [ChartSeries],
    rules: PlotRules,
    (left_out, warnings): (&mut LeftOutExtras, &mut Warnings<DrawingMlWarning>),
) -> SeriesErrorBars {
    let mut resolved = SeriesErrorBars::default();
    let scatter = matches!(group, ChartGroup::Scatter { .. });
    for (index, one) in series.iter_mut().enumerate() {
        let (mut value, mut across) = (None, None);
        for markup in std::mem::take(&mut one.error_bars) {
            let Some(markup) =
                markup.filter(|_| rules.draws_style_look() && group.takes_extras(index))
            else {
                left_out.error_bars = true;
                continue;
            };
            let slot = if scatter && markup.dir == Some(ErrorDir::X) {
                &mut across
            } else {
                &mut value
            };
            if slot.is_none() {
                *slot = Some(markup.resolve(warnings));
            }
        }
        resolved.values.push(value);
        resolved.across.push(across);
    }
    for slots in [&mut resolved.values, &mut resolved.across] {
        if slots.iter().all(Option::is_none) {
            slots.clear();
        }
    }
    resolved
}

fn read_error_value(
    reader: &mut PartReader,
    node: NodeId,
    val_type: RawValType,
) -> Option<ErrorBarValue> {
    let parse_val = |default_digits: i64| {
        value(reader.doc, node, "val")
            .and_then(Decimal::parse)
            .unwrap_or(Decimal {
                digits: default_digits,
                exponent: 0,
            })
    };
    Some(match val_type {
        RawValType::FixedVal => ErrorBarValue::Fixed(parse_val(0)),
        RawValType::Percentage => ErrorBarValue::Percentage(parse_val(0)),
        RawValType::StdErr => ErrorBarValue::StdErr,
        RawValType::StdDev => ErrorBarValue::StdDev(parse_val(1)),
        RawValType::Cust => {
            let plus = read_custom_side(reader, node, "plus");
            let minus = read_custom_side(reader, node, "minus");
            if plus.is_empty() && minus.is_empty() {
                return None;
            }
            ErrorBarValue::Custom { plus, minus }
        }
    })
}

fn read_custom_side(reader: &mut PartReader, node: NodeId, name: &str) -> Vec<Option<Decimal>> {
    match cached_values(reader, node, name) {
        CachedValues::Points(points) => points,
        CachedValues::Uncached | CachedValues::Unread => Vec::new(),
    }
}

/// The line of the error bars or of the trendline `node`: its own, black in its own width when it
/// writes no fill, and the chart style's when it writes no line.
pub(super) fn read_error_look(doc: &Document, node: NodeId) -> ElementLook {
    let Some(props) = doc.child(node, C, "spPr") else {
        return style_look();
    };
    let Some(ln) = doc.child(props, A, "ln") else {
        return style_look();
    };
    let has_fill = FILLS.iter().any(|name| doc.child(ln, A, name).is_some());
    if !has_fill {
        let width = doc
            .attribute(ln, None, "w")
            .and_then(|w| w.parse::<i64>().ok())
            .and_then(Length::from_emus);
        if let Some(width) = width {
            return ElementLook {
                look: Warned::new(
                    ShapeLook::plain(Geometry::Line, None, Some((Rgb::BLACK, width))),
                    end_warnings(doc, ln),
                ),
                written: true,
            };
        }
        return style_look();
    }
    let mut found = line_look(doc, node);
    found
        .look
        .warnings
        .extend(end_warnings(doc, ln), std::convert::identity);
    found
}

/// The warning of the arrowheads of the line `ln` (`a:headEnd`, `a:tailEnd`), which F-Office does
/// not draw on a trendline or an error bar.
fn end_warnings(doc: &Document, ln: NodeId) -> Warnings<DrawingMlWarning> {
    let mut warnings = Warnings::new();
    let drawn = |name: &str| {
        doc.child(ln, A, name)
            .and_then(|end| doc.attribute(end, None, "type"))
            .is_some_and(|kind| kind != "none")
    };
    if drawn("headEnd") || drawn("tailEnd") {
        warnings.push(DrawingMlWarning::FeatureNotSupported {
            feature: f_office_drawingml::Feature::LineEnd,
        });
    }
    warnings
}

fn style_look() -> ElementLook {
    ElementLook {
        look: Warned::new(
            ShapeLook::plain(Geometry::Line, None, None),
            Warnings::new(),
        ),
        written: false,
    }
}
