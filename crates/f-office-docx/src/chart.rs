//! Charts (`c:chart`). Word saves a chart in a chart part (`c:chartSpace`), with the values of
//! its series in caches (`c:numCache`). F-Office reads each chart part whose plot area holds
//! only bar, line, scatter and pie groups into its chart model ([`ChartModel`]), draws the
//! charts of the model's drawn cases ([`Part::of`]), and keeps every other chart as its empty
//! frame.

use f_office_drawingml::color::{DrawColor, SchemeSlot};
use f_office_drawingml::effect::OuterShadow;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::{CompoundLine, Geometry, ShapeLook};
use f_office_units::scale::{HALF_POINTS_PER_POINT, PERCENT, QUARTER_TURN, TENTHS, THOUSANDTHS};
use f_office_units::{Edges, Length};
use f_office_warnings::{Warned, Warnings};
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use crate::body::{Block, DrawingMut, visit_drawings};
use crate::floating::{Floating, body_insets};
use crate::lengths::KernedSize;
use crate::ns::{A, C, C15, R};
use crate::params::{
    CHART_DATA_LABEL_INSETS, CHART_EXPONENT_LIMIT, CHART_GAP_WIDTH, CHART_OVERLAP,
    CHART_QUOTIENT_DIGITS, CHART_STYLE_C14_OFFSET, CHART_STYLE_COLUMNS, CHART_STYLE_DARK_TINTS,
    CHART_STYLE_FLAT_ROWS, CHART_STYLE_LINE_TINT, CHART_STYLE_MAX, CHART_STYLE_MINOR_GRID_TINT,
    CHART_STYLE_SHADE_FLOOR, CHART_STYLED_TITLE_SIZE, CHART_TEXT_SIZE, CHART_TITLE_KERN,
    CHART_TITLE_TEXT_SCALE, MAX_CHART_POINTS,
};
use crate::props::FontRef;
use crate::reader::settings::PlotRules;
use crate::reader::{PartReader, picture_fill_warning};
use crate::smartart::Parts;
use crate::warnings::{ChartReason, DrawingMlFeature, DrawingMlWarning};

/// Multi-level category labels from `<c:multiLvlStrRef>` when a chart has 2 or more levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryLevels {
    /// Levels ordered innermost (`levels[0]`) to outermost (`levels[k - 1]`), each of length
    /// equal to the chart's category count, where `Some(text)` marks a label starting at that
    /// category index.
    pub levels: Vec<Vec<Option<String>>>,
    /// Whether `<c:noMultiLvlLbl val="1"/>` flattens the levels into stacked single-level labels
    /// with no divider lines.
    pub flattened: bool,
}

impl CategoryLevels {
    /// Spans `(start, end, text)` of non-empty labels at outer level `level` over `count`
    /// categories. Each non-empty entry at `start` extends until the next entry or `count`.
    #[must_use]
    pub fn spans(&self, level: usize, count: usize) -> Vec<(usize, usize, &str)> {
        let Some(entries) = self.levels.get(level) else {
            return Vec::new();
        };
        let starts: Vec<(usize, &str)> = entries
            .iter()
            .take(count)
            .enumerate()
            .filter_map(|(idx, text)| text.as_deref().map(|s| (idx, s)))
            .collect();
        let mut out = Vec::with_capacity(starts.len());
        for (pos, &(start, text)) in starts.iter().enumerate() {
            let end = starts.get(pos + 1).map_or(count, |&(next, _)| next);
            if !text.is_empty() && end > start {
                out.push((start, end, text));
            }
        }
        out
    }

    /// The highest outer level (`1..levels.len()`) that has a group boundary at category edge
    /// `edge` (`0..=count`), or `None` when no outer level starts at `edge`. Outer edges `0` and
    /// `count` always reach the outermost level `levels.len() - 1`.
    #[must_use]
    pub fn boundary_depth(&self, edge: usize, count: usize) -> Option<usize> {
        if self.levels.len() < 2 {
            return None;
        }
        if edge == 0 || edge == count {
            return Some(self.levels.len() - 1);
        }
        let mut max_level = None;
        for level in 1..self.levels.len() {
            if self
                .levels
                .get(level)
                .and_then(|entries| entries.get(edge))
                .is_some_and(Option::is_some)
            {
                max_level = Some(level);
            }
        }
        max_level
    }

    /// Flattened stacked lines per category for `<c:noMultiLvlLbl val="1"/>`: collects every
    /// non-empty level string at index `i` from innermost to outermost, keeping one trailing
    /// space on the last line for each empty outer level (matching Word's centering of flattened
    /// labels like `"Q2 "`).
    #[must_use]
    pub fn flattened_rows(&self, count: usize) -> Vec<Vec<String>> {
        (0..count)
            .map(|idx| {
                let mut rows: Vec<String> = Vec::new();
                let mut trailing_empty = 0_usize;
                for entries in &self.levels {
                    match entries.get(idx).and_then(Option::as_deref) {
                        Some(text) if !text.is_empty() => {
                            rows.push(text.to_owned());
                            trailing_empty = 0;
                        }
                        _ if !rows.is_empty() => trailing_empty += 1,
                        _ => {}
                    }
                }
                if let Some(last) = rows.last_mut() {
                    for _ in 0..trailing_empty {
                        last.push(' ');
                    }
                }
                rows
            })
            .collect()
    }
}

/// The chart of a drawing: the relationship ID of its part (`r:id` of `c:chart`) and, once the
/// part is read, the chart when F-Office draws its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chart {
    /// The relationship ID of the chart part.
    pub id: String,
    /// The clustered column chart of the part.
    pub columns: Option<Box<Columns>>,
    /// The shapes over the chart (`c:userShapes`), each with its offset from the top left
    /// corner of the chart's frame, in the order that they are drawn after the chart.
    pub shapes: Parts,
}

/// A clustered column chart (`c:barChart` with `c:barDir val="col"`) with both axes shown, or
/// with the forms of the axes that the target draws ([`AxisForms`]): the drawn case of the
/// chart model, which each target's quirk `ChartPlotArea` draws in its own
/// part (`chart::Part::of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Columns {
    /// The series in their order, each with its fill and its values.
    pub series: Vec<Series>,
    /// The number of categories.
    pub categories: usize,
    /// What the plot area draws of the series: clustered columns or lines.
    pub group: ChartGroup,
    /// The title, or `None` for a chart whose automatic title is deleted
    /// (`c:autoTitleDeleted`) and that has no title of its own.
    pub title: Option<Title>,
    /// Where the legend stands, or `None` for a chart without a legend.
    pub legend: Option<LegendPlace>,
    /// The box that the legend's entries stand in.
    pub legend_box: LegendBox,
    /// Whether the legend overlays the plot area (`c:overlay val="1"`), reserving no room from an
    /// automatic plot area.
    pub legend_overlay: bool,
    /// The size of the category axis' labels, in half-points: the size that their own text
    /// sets, else the chart text's ([`ChartText`]).
    pub label_size: i64,
    /// The size of the legend's entries, in half-points: the size that the legend's own text
    /// sets, else the chart text's.
    pub legend_size: i64,
    /// The size of the value axis' labels, in half-points: the size that their own text sets,
    /// else the chart text's; [`Self::label_size`] when the value axis is deleted.
    pub value_label_size: i64,
    /// The size of the chart text ([`ChartText`], `c:txPr` of `c:chartSpace`), in half-points:
    /// the size that it sets, else 10 pt.
    pub text_size: i64,
    /// The font of the chart text: the face that it names, else the theme's body font.
    pub text_font: FontRef,
    /// The font of the value axis' labels (`a:latin` of their `a:defRPr`), the theme's body font
    /// when they name none (or the category axis' font when the value axis is deleted).
    pub font: FontRef,
    /// The font of the category axis' (or scatter x-axis') labels when it differs from
    /// [`Self::font`], or `None` when both axes share [`Self::font`].
    pub category_font: Option<FontRef>,
    /// The face of the complex script text of the category axis' labels (`a:cs` of their
    /// `a:defRPr`, else of the chart text's), or `None` when neither names one.
    pub(crate) category_complex_font: Option<FontRef>,
    /// Bold and italic emphasis of the category axis' and value axis' labels.
    pub axis_styles: AxisStyles,
    /// The line of the value axis' major gridlines (`c:majorGridlines/c:spPr`), or `None`
    /// without them.
    pub gridlines: Option<ShapeLook>,
    /// The line of the value axis' minor gridlines (`c:minorGridlines/c:spPr`), or `None`
    /// without them.
    pub minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis' (or scatter x-axis') major gridlines
    /// (`c:majorGridlines/c:spPr`), or `None` without them.
    pub x_gridlines: Option<ShapeLook>,
    /// The line of a scatter chart's x-axis minor gridlines (`c:minorGridlines/c:spPr`), or
    /// `None` without them.
    pub x_minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis (`c:spPr` of `c:catAx`).
    pub axis: ShapeLook,
    /// The line of the value axis (`c:spPr` of `c:valAx`), which only a target that draws the
    /// style look draws (`PlotRules::draws_style_look`); without a line on the others.
    pub value_axis: ShapeLook,
    /// The axes that draw their major tick marks outside the plot area, on a target that
    /// draws the style look.
    pub ticks: OutsideTicks,
    /// Where the plot area stands: the automatic place or a manual layout.
    pub plot_place: PlotPlace,
    /// What the value axis sets of its scale.
    pub scale: SetScale,
    /// Where the category axis crosses the value axis (`None` when the target does not draw the
    /// chart's axis crossings, giving `ChartReason::SetCrossing` on `FontLines`).
    pub category_crossing: Option<CategoryCrossing>,
    /// The titles of the axes (`c:title` of `c:catAx` or `c:valAx`).
    pub axis_titles: AxisTitles,
    /// The label format of the value axis' labels: the axis' own, else that of the series'
    /// caches when every series' gives the same, or `None` for a format that the target does
    /// not write.
    pub value_format: Option<LabelFormat>,
    /// The text of each category's label, from the first series' categories as
    /// [`category_texts`] reads them, or `None` when they give no text for each category.
    pub category_names: Option<Vec<String>>,
    /// Multi-level category labels (`<c:multiLvlStrRef>`) when the chart has 2+ levels.
    pub category_levels: Option<CategoryLevels>,
    /// The fill of the value axis' labels (`a:solidFill` of their `a:defRPr`), or `None` for
    /// the automatic color.
    pub value_label_fill: Option<DrawColor>,
    /// The fill of the category axis' labels, as for [`Columns::value_label_fill`].
    pub category_label_fill: Option<DrawColor>,
    /// The font of the legend's names (`a:latin` of the legend's `a:defRPr`), the theme's
    /// body font when it names none.
    pub legend_font: FontRef,
    /// The face of the complex script text of the legend's names (`a:cs` of the legend's
    /// `a:defRPr`, else of the chart text's), or `None` when neither names one.
    pub(crate) legend_complex_font: Option<FontRef>,
    /// The fill of the legend's names, as for [`Columns::value_label_fill`].
    pub legend_fill: Option<DrawColor>,
    /// What else the legend's text sets.
    pub legend_text: LegendText,
    /// Whether a series shows data labels in a form that F-Office does not draw
    /// ([`SeriesLabels::Other`]), or data labels of a line chart.
    pub other_labels: bool,
    /// Whether the value axis is deleted and where the category labels stand.
    pub axis_forms: AxisForms,
    /// Secondary right value axis of a combination chart (`valAx` at `axPos="r"`), when its line
    /// group plots on an independent right scale.
    pub secondary_axis: Option<Box<SecondaryValueAxis>>,
    /// Data table (`c:dTable`) drawn beneath the plot area on a target that draws the style look.
    pub data_table: Option<Box<DataTable>>,
    /// The display units of the value axis (`c:dispUnits`), or `None` without them.
    pub display_units: Option<DisplayUnits>,
    /// The unit label of the value axis (`c:dispUnitsLbl`) in a form that F-Office draws, laid
    /// out as an automatic value axis title that stands at the top of the axis
    /// ([`TitleAlong::BelowTop`]), or `None`.
    pub unit_label: Option<Box<AxisTitle>>,
    /// Whether the target's `ChartUnitLabel` quirk enabled drawing the chart's display unit
    /// labels ([`Self::unit_label`] and [`SecondaryValueAxis::unit_label`]).
    pub draw_unit_labels: bool,
    /// Plot area fill and border (`c:spPr` of `c:plotArea`), drawn under `ChartStyleLook::StyleTwo`.
    pub plot_area_look: Option<Box<ShapeLook>>,
    /// Legend box fill and border (`c:spPr` of `c:legend`), drawn under `ChartStyleLook::StyleTwo`.
    pub legend_box_look: Option<Box<ShapeLook>>,
    /// Optional explicit `<c:ser><c:spPr><a:ln>` outline for each bar/column series, in series
    /// order, drawn under `ChartStyleLook::StyleTwo`.
    pub series_outlines: Vec<Option<ShapeLook>>,
    /// The outer shadows that each series and its points write ([`SeriesShadows`]), in series
    /// order; empty for a chart whose series write none.
    pub series_shadows: Vec<SeriesShadows>,
    /// Per-series resolved error bars (`<c:ser><c:errBars>`), in series order, drawn under
    /// `ChartStyleLook::StyleTwo`.
    pub series_error_bars: Vec<Option<ErrorBars>>,
    /// The error bars along the x axis of each series of a scatter chart, in series order; empty
    /// for a chart without them.
    pub x_error_bars: Vec<Option<ErrorBars>>,
    /// The trendlines of the series, in the legend's order.
    pub trendlines: Vec<Trendline>,
    /// The x values of the categories, from which the trendlines of a chart that is not a
    /// scatter chart count.
    pub category_places: CategoryPlaces,
    /// Which trendlines and error bars of the part the chart leaves out.
    pub left_out: LeftOutExtras,
    /// Per-series mask of unpopulated calendar slots expanded from a serial numeric `<c:dateAx>`,
    /// used so line series connect across calendar gaps while still breaking on explicit blank
    /// values. Empty for non-date axes.
    pub empty_date_slots: Vec<Vec<bool>>,
}

impl Columns {
    /// The font of the category axis' (or scatter x-axis') labels: [`Self::category_font`] when
    /// it differs from the value axis', else [`Self::font`].
    #[must_use]
    pub(crate) fn category_font(&self) -> &FontRef {
        self.category_font.as_ref().unwrap_or(&self.font)
    }

    /// Whether a value axis of the chart, the value axis or the secondary one, writes display
    /// units.
    #[must_use]
    pub(crate) fn writes_display_units(&self) -> bool {
        self.display_units.is_some()
            || self
                .secondary_axis
                .as_ref()
                .is_some_and(|axis| axis.display_units.is_some())
    }

    /// Whether a value axis of the chart shows its unit's label (`c:dispUnitsLbl`).
    #[must_use]
    pub(crate) fn shows_unit_label(&self) -> bool {
        let shows = |units: Option<DisplayUnits>| units.is_some_and(|units| units.label);
        shows(self.display_units)
            || shows(
                self.secondary_axis
                    .as_ref()
                    .and_then(|axis| axis.display_units),
            )
    }

    /// Enables drawing the parsed display unit labels ([`Columns::unit_label`] and
    /// [`SecondaryValueAxis::unit_label`]) on an automatic plot area when every value axis that
    /// shows a unit label has one in a supported form; returns whether every shown unit label
    /// will be drawn.
    pub(crate) fn label_units_at_top(&mut self) -> bool {
        if self.plot_place != PlotPlace::Automatic {
            return false;
        }
        let primary_shows = self.display_units.is_some_and(|units| units.label);
        let secondary_shows = self
            .secondary_axis
            .as_ref()
            .and_then(|axis| axis.display_units)
            .is_some_and(|units| units.label);
        let primary_ok = !primary_shows
            || (matches!(self.axis_titles, AxisTitles::Drawn { .. })
                && !self.group.is_horizontal_bars()
                && self.unit_label.is_some());
        let secondary_ok = !secondary_shows
            || self
                .secondary_axis
                .as_ref()
                .is_some_and(|axis| axis.unit_label.is_some());
        if !(primary_ok && secondary_ok) {
            return false;
        }
        self.draw_unit_labels = primary_shows || secondary_shows;
        true
    }

    /// The same chart in the display units of its value axes: the values of each series divided
    /// by the unit of the axis that it stands on (the secondary axis for the line series of a
    /// combination chart that has one), each axis' set scale divided by its unit, and a crossing
    /// of the category axis at a value divided by the value axis' unit; `None` when a quotient
    /// leaves the range of a [`Decimal`].
    #[must_use]
    pub(crate) fn in_display_units(&self) -> Option<Self> {
        let primary = self.display_units.map(|units| units.unit);
        let secondary = self
            .secondary_axis
            .as_ref()
            .and_then(|axis| axis.display_units)
            .map(|units| units.unit);
        let first_secondary = if self.secondary_axis.is_some() {
            self.group.secondary_start().unwrap_or(self.series.len())
        } else {
            self.series.len()
        };
        let mut chart = self.clone();
        for (index, series) in chart.series.iter_mut().enumerate() {
            let unit = if index < first_secondary {
                primary
            } else {
                secondary
            };
            series.divide_by(unit)?;
            if let Some(Some(eb)) = chart.series_error_bars.get_mut(index) {
                eb.divide_by(unit)?;
            }
            (chart.trendlines.iter_mut())
                .filter(|line| line.series == index)
                .try_for_each(|line| line.divide_by(unit))?;
        }
        chart.divide_axes_by(primary, secondary)?;
        Some(chart)
    }

    /// Divides the set scale of the value axis and a crossing of the category axis at a value by
    /// the value axis' display unit `primary`, and the set scale of the secondary axis by its
    /// unit `secondary`, each where the axis has one; `None` when a quotient leaves the range of
    /// a [`Decimal`].
    fn divide_axes_by(
        &mut self,
        primary: Option<Decimal>,
        secondary: Option<Decimal>,
    ) -> Option<()> {
        if let Some(unit) = primary {
            self.scale = self.scale.divided_by(unit)?;
            if let Some(CategoryCrossing::At(value)) = &mut self.category_crossing {
                *value = value.divided_by(unit)?;
            }
        }
        if let (Some(unit), Some(axis)) = (secondary, self.secondary_axis.as_mut()) {
            axis.scale = axis.scale.divided_by(unit)?;
        }
        Some(())
    }
}

/// Which border grid lines a chart data table (`c:dTable`) draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataTableBorders {
    /// Whether interior horizontal gridlines between series rows are drawn (`c:showHorzBorder`).
    pub horz: bool,
    /// Whether interior vertical gridlines between category columns are drawn (`c:showVertBorder`).
    pub vert: bool,
    /// Whether the outer frame and header/stub dividers are drawn (`c:showOutline`).
    pub outline: bool,
}

/// A chart's data table (`c:dTable`, ECMA-376 Part 1, 21.2.2.54) drawn directly beneath the plot
/// area of a column, line, or combination chart on a target that draws the style look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataTable {
    /// Which border grid lines (`c:showHorzBorder`, `c:showVertBorder`, `c:showOutline`) are drawn.
    pub borders: DataTableBorders,
    /// Whether each series row shows its legend key swatch before the series name (`c:showKeys`).
    pub keys: bool,
    /// Border line look (`c:spPr`, defaulting to the chart style's line look).
    pub border: ShapeLook,
    /// Text size in half-points (`c:txPr`, defaulting to the chart text size).
    pub text_size: i64,
    /// Text font (`c:txPr`, defaulting to the chart text font).
    pub text_font: FontRef,
    /// Text fill color (`c:txPr`), or `None` for automatic black.
    pub text_fill: Option<DrawColor>,
    /// Whether table text is bold (`b` of `c:txPr`'s `a:defRPr`).
    pub bold: bool,
    /// Whether table text is italic (`i` of `c:txPr`'s `a:defRPr`).
    pub italic: bool,
}

/// Secondary right value axis of a combination chart (`c:valAx` at `axPos="r"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondaryValueAxis {
    /// Explicit scale (`c:min`, `c:max`, `c:majorUnit`).
    pub scale: SetScale,
    /// Label format of the secondary right value axis.
    pub format: LabelFormat,
    /// Label size in half-points.
    pub label_size: i64,
    /// Label font of the secondary right value axis.
    pub font: FontRef,
    /// Bold and italic emphasis of the secondary right value axis' labels.
    pub style: AxisTextStyle,
    /// Label fill color, or `None` for automatic black.
    pub label_fill: Option<DrawColor>,
    /// Axis line look (`c:spPr`).
    pub line: ShapeLook,
    /// Whether outside major tick marks are drawn on the secondary right value axis.
    pub ticks: bool,
    /// Whether secondary axis labels are hidden (`c:delete val="1"` or `c:tickLblPos val="none"`).
    pub labels_hidden: bool,
    /// The display units of the secondary axis (`c:dispUnits`), or `None` without them.
    pub display_units: Option<DisplayUnits>,
    /// The title of the secondary right value axis (`c:title`), when drawn.
    pub title: Option<SecondaryAxisTitle>,
    /// The display unit label of the secondary right value axis (`c:dispUnitsLbl`), when parsed
    /// in a supported form.
    pub unit_label: Option<Box<AxisTitle>>,
}

/// The title of a secondary right value axis (`c:valAx` at `axPos="r"`), with its reading
/// direction (`upward = true` for `rot="-5400000"` or omitted `rot`, `false` for `rot="5400000"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondaryAxisTitle {
    /// The resolved title text, size, and optional manual corner.
    pub title: AxisTitle,
    /// Whether the title reads upward (`-90°`); `false` reads downward (`+90°`).
    pub upward: bool,
}

/// Explicit category-axis label orientation from `<c:catAx><c:txPr><a:bodyPr rot="..."/>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryRotation {
    /// Automatic orientation (attribute omitted or Word's sentinel `-60000000`).
    #[default]
    Auto,
    /// Horizontal upright labels (`rot="0"`).
    Upright,
    /// 45 degrees counterclockwise (`rot="-2700000"`).
    Diagonal,
    /// 90 degrees counterclockwise (`rot="-5400000"`).
    Vertical,
}

/// Order of categories along the category axis (`<c:catAx><c:scaling><c:orientation>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryOrder {
    /// Normal order (`minMax`).
    #[default]
    Normal,
    /// Reversed order (`maxMin`) on a 2-D Cartesian chart under `ChartStyleLook::StyleTwo`,
    /// also moving the perpendicular value axis to the opposite side.
    Reversed,
}

/// The forms of a drawn chart's axes besides both axes shown with their labels next to them,
/// each on a target that draws it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisForms {
    /// What the value axis shows of its labels ([`ValueLabels`]).
    pub value_labels: ValueLabels,
    /// Whether the category (or scatter x) axis draws no labels (`c:delete val="1"` or
    /// `c:tickLblPos val="none"`), on a target that draws it (`PlotRules::draws_deleted_axis`):
    /// the plot area takes the room of its labels. When `c:delete val="1"` is set, its line and
    /// tick marks are omitted too.
    pub category_hidden: bool,
    /// Whether the category labels stand at the value axis' lowest value
    /// (`c:tickLblPos val="low"` of `c:catAx`), on a target that draws them
    /// (`PlotRules::draws_low_labels`): below/left of the plot area wherever the category axis
    /// crosses.
    pub low_labels: bool,
    /// Explicit category label interval (`c:tickLblSkip` on `c:catAx`, `>= 1`), or `None` for
    /// automatic spacing.
    pub category_label_skip: Option<u32>,
    /// Explicit category label orientation from `<c:catAx><c:txPr><a:bodyPr rot="..."/>`.
    pub category_rotation: CategoryRotation,
    /// Category axis ordering (`Normal` for `minMax`, `Reversed` for `maxMin`).
    pub category_order: CategoryOrder,
}

/// What a drawn chart's value axis shows of its labels, on a target that draws a value axis
/// without them (`PlotRules::draws_deleted_axis`): where it draws none, the plot area takes the
/// room of the labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueLabels {
    /// The labels stand next to the axis.
    #[default]
    Shown,
    /// The labels are none (`c:tickLblPos val="none"` on `c:valAx`), and the axis keeps its
    /// line and tick marks.
    Hidden,
    /// The axis is deleted (`c:delete val="1"` on `c:valAx`): no labels, no line and no tick
    /// marks.
    Deleted,
}

impl ValueLabels {
    /// Whether the value axis draws no labels, hidden or deleted.
    #[must_use]
    pub const fn absent(self) -> bool {
        !matches!(self, Self::Shown)
    }
}

impl AxisForms {
    /// Whether categories run in reversed (`maxMin`) order.
    #[must_use]
    pub const fn is_reversed(self) -> bool {
        matches!(self.category_order, CategoryOrder::Reversed)
    }
}

/// Where the category axis crosses the value axis on a target that draws explicit crossings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CategoryCrossing {
    /// At zero, clamped to `[low, high]` (`c:crosses val="autoZero"`).
    AutoZero,
    /// At the value axis' lowest value (`c:crosses val="min"`).
    Min,
    /// At an explicit value (`c:crossesAt`), clamped to `[low, high]`.
    At(Decimal),
}

/// The titles of a drawn chart's axes (`c:title` of `c:catAx` or `c:valAx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AxisTitles {
    /// The titles that the target draws ([`PlotRules::draws_axis_titles`]), each `None` for an
    /// axis without a title: the value axis' title reads upward at the plot area's left, and
    /// the category axis' title stands upright below it.
    Drawn {
        /// The value axis' title.
        value: Option<Box<AxisTitle>>,
        /// The category axis' title.
        category: Option<Box<AxisTitle>>,
    },
    /// An axis shows a title that F-Office does not draw on this target.
    Other,
}

impl AxisTitles {
    /// No axis shows a title.
    pub const NONE: Self = Self::Drawn {
        value: None,
        category: None,
    };

    /// The `(left, bottom)` axis titles for `group`, or `None` when the target leaves out the
    /// chart's axis titles. On horizontal bars, the category axis stands at the left and the
    /// value axis across the bottom; on every other group, the value axis stands at the left and
    /// the category (or x) axis across the bottom.
    pub fn sides(&self, group: &ChartGroup) -> Option<(Option<&AxisTitle>, Option<&AxisTitle>)> {
        let Self::Drawn { value, category } = self else {
            return None;
        };
        if group.is_horizontal_bars() {
            Some((category.as_deref(), value.as_deref()))
        } else {
            Some((value.as_deref(), category.as_deref()))
        }
    }
}

/// An axis title that the target draws: one line of text at its size, at the automatic place or
/// at the corner of a manual layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisTitle {
    /// The size, in half-points.
    pub size: i64,
    /// The text: its one line ([`TitleText::lines`]), font, bold, italic and fill.
    pub text: TitleText,
    /// The top-left corner of a manual layout in the edge mode (`c:manualLayout`), or `None` for
    /// the automatic place.
    pub corner: Option<LayoutCorner>,
    /// Where an automatic title stands along its side of the plot area.
    pub along: TitleAlong,
    /// Whether `<c:overlay val="1"/>` (or omitted `<c:overlay>` under `MissingFlags::On`) lays
    /// the axis title over the plot area without reserving plot room.
    pub overlay: bool,
}

/// Where an automatic title beside the plot area stands along its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleAlong {
    /// Centered on the plot area's side: an axis title.
    Middle,
    /// Its text ending [`CHART_UNIT_LABEL_END`](crate::params::CHART_UNIT_LABEL_END) below the
    /// plot area's top: the unit label of a value axis at the plot area's left, which reads
    /// upward.
    BelowTop,
}

/// How the bars of a drawn bar or column chart share a category (`c:grouping`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarStacking {
    /// Side by side (`clustered`).
    Clustered,
    /// Stacked cumulatively (`stacked`).
    Stacked,
    /// Stacked as shares of each category's sum of magnitudes (`percentStacked`).
    PercentStacked,
}

/// How a bar or column group assigns style colors to bare series ([`PlotRules::bar_color_mode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarColorMode {
    /// Do not assign style colors when `c:varyColors` is not explicitly off.
    None,
    /// Assign each bare series the style color of its series index (`0..series_count`).
    BySeries,
    /// Single-series bar chart with varied colors: color each bar by its point fill or category
    /// style color (`0..category_count`) and list categories in the legend.
    ByCategory,
}

/// How far a pie's slices are pulled out (`c:explosion`), in percent of slice radius.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PieExplosion {
    /// Series-level `c:ser/c:explosion` (`0` when absent), which shrinks a 2-D pie's radius.
    pub series: u32,
    /// Per-slice resolved explosion in the order of the points (point override or series value).
    pub slices: Vec<u32>,
}

/// The leader lines of a chart's data labels, which join each label that a manual layout moves to
/// its point: a pie's (`c:showLeaderLines` on, ECMA-376 Part 1, 21.2.2.189), and those of a bar,
/// column or line chart that the labels' extension shows (`c15:showLeaderLines` on).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaderLines {
    /// The look of the lines (`c:leaderLines/c:spPr`, read as a line's), or `None` when the part
    /// writes no line (`a:ln`) for them, so that they take the target's own look.
    pub look: Option<ShapeLook>,
    /// The preset dash of the lines (`a:prstDash`), or `None` for a solid line, a dash of their
    /// own (`a:custDash`) or a preset that does not read.
    pub dash: Option<LineDash>,
}

/// The outline of a pie's slice: the line (`a:ln`) of the shape properties (`c:spPr`) of its
/// point (`c:dPt`), or of its series' when the point writes none, which a target may stroke
/// along the slice's edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceOutline {
    /// The shape properties whose line it is, read as a line's.
    pub look: ShapeLook,
    /// How the line turns at the slice's corners.
    pub join: LineJoin,
    /// Whether the line writes a dash other than a solid line (`a:prstDash`, `a:custDash`).
    pub dashed: bool,
    /// Whether the line writes its fill as one color (`a:solidFill`), rather than a gradient,
    /// a pattern or no fill element.
    pub solid_fill: bool,
}

/// How a line turns at a corner (`a:round`, `a:miter`, `a:bevel` of `a:ln`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    /// No join is written.
    Unwritten,
    /// `a:round`.
    Round,
    /// `a:miter`.
    Miter,
    /// `a:bevel`.
    Bevel,
}

/// What a drawn chart draws of its series in the plot area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChartGroup {
    /// Columns (`c:barChart` with `c:barDir val="col"`): each series' bars in its fill, side by
    /// side or stacked as `stacking` says.
    Columns {
        /// The gap between the clusters, as a percentage of a bar's width (`c:gapWidth`).
        gap: i64,
        /// How far the bars of a cluster overlap, as a percentage of a bar's width
        /// (`c:overlap`); below zero, they keep apart.
        overlap: i64,
        /// Whether the series' bars stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
    },
    /// Horizontal bars (`c:barChart` with `c:barDir val="bar"`), on a target that draws
    /// them (`PlotRules::draws_horizontal_bars`): the bars of [`ChartGroup::Columns`] turned,
    /// with the categories up the plot area's left side and the values across its bottom.
    Bars {
        /// The gap between the clusters, as a percentage of a bar's thickness (`c:gapWidth`).
        gap: i64,
        /// How far the bars of a cluster overlap, as a percentage of a bar's thickness
        /// (`c:overlap`); below zero, they keep apart.
        overlap: i64,
        /// Whether the series' bars stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
    },
    /// Lines (`c:lineChart` with `standard`, `stacked`, or `percentStacked` grouping): each series
    /// one line through its values in its line's color ([`Series::fill`]), with round caps and
    /// round joins, in the form of its look ([`LineForm`]), and markers at its points when its
    /// look has them.
    Lines {
        /// The look of each series, in the order of the series.
        looks: Vec<LineLook>,
        /// How the line series stack (`Clustered` for standard unstacked, `Stacked`, or
        /// `PercentStacked`).
        stacking: BarStacking,
        /// Drop lines and high-low lines, when present (`c:dropLines`, `c:hiLowLines`).
        extras: Option<Box<LineExtras>>,
        /// Secondary line group `(first_secondary_index, secondary_stacking)` when `<c:plotArea>`
        /// holds two `<c:lineChart>` groups.
        secondary: Option<(usize, BarStacking)>,
    },
    /// 2-D areas (`c:areaChart` with `standard`, `stacked`, or `percentStacked` grouping): each
    /// series a filled polygon closed against the category-axis crossing (or stacked onto the
    /// previous series), with optional per-series outlines and drop lines.
    Areas {
        /// How the area series stack (`Clustered` for standard unstacked, `Stacked`, or
        /// `PercentStacked`).
        stacking: BarStacking,
        /// Whether categories sit at tick edges (`midCat`, Word's default for area charts) or at
        /// band centers (`between`).
        mid_cat: bool,
        /// Optional explicit outline stroke (`c:spPr/a:ln`) for each series, in series order.
        outlines: Vec<Option<ShapeLook>>,
        /// Drop lines, when present (`c:dropLines`).
        drop_lines: Option<Box<ShapeLook>>,
    },
    /// Scatter points of lines and markers (`c:scatterChart` with
    /// `c:scatterStyle val="lineMarker"`, or `smoothMarker` on a target that draws smooth lines):
    /// each series' points at their x values across and
    /// their values up ([`Series::values`]), joined in their order by a line as
    /// [`ChartGroup::Lines`] draws it, and with markers at them when its look has them.
    Scatter {
        /// The look of each series, in the order of the series.
        looks: Vec<LineLook>,
        /// The x values of each series (`c:xVal`), one for each of its values, in the order of
        /// the series.
        x_values: Vec<Vec<Decimal>>,
        /// The x values of each series as the labels of its points write them, nothing for a
        /// label that does not show its x value; no text for a series without labels.
        x_texts: Vec<Vec<String>>,
        /// What the x value axis sets of its scale (`c:min`, `c:max` and `c:majorUnit`).
        x_scale: SetScale,
    },
    /// A pie (`c:pieChart`), on a target that draws it (`PlotRules::draws_pies`), or a 3-D pie
    /// (`c:pie3DChart`, `PlotRules::draws_pies_3d`): the first series' points as slices of one
    /// circle, clockwise in their order.
    Pie {
        /// Where the first slice starts, in degrees clockwise from the top
        /// (`c:firstSliceAng`, or the turn of a 3-D pie's view).
        first_angle: i64,
        /// The view of a 3-D pie, `None` for a 2-D pie.
        view: Option<pie::PieView>,
        /// The fill of each point's slice, in the order of the points.
        fills: Vec<SliceFill>,
        /// The outline of each point's slice, in the order of the points, or `None` for a slice
        /// without one.
        outlines: Vec<Option<SliceOutline>>,
        /// Where the first series' data labels stand.
        labels: PieLabelPlace,
        /// How far the series and each point's slice are pulled out (`c:explosion`).
        explosion: PieExplosion,
        /// The leader lines of the first series' data labels, or `None` when they show none.
        leaders: Option<Box<LeaderLines>>,
    },
    /// Clustered, stacked, or 100%-stacked columns or horizontal bars of box shape, or clustered
    /// columns of another shape, in 3-D (`c:bar3DChart` with `c:barDir` `col` or `bar`), seen
    /// with right-angle axes, on a target that draws them (`PlotRules::draws_columns_3d`): each
    /// series' columns or bars side by side or stacked as [`ChartGroup::Columns`] /
    /// [`ChartGroup::Bars`] place their fronts, with their depth, on a floor between walls, all
    /// in one picture.
    Columns3D {
        /// Whether the bars run horizontally (`c:barDir val="bar"`) instead of vertically (`col`).
        horizontal: bool,
        /// The gap between the clusters, as a percentage of a column's width (`c:gapWidth`).
        gap: i64,
        /// The gap in depth in front of and behind the columns, as a percentage of a
        /// column's depth (`c:gapDepth`).
        gap_depth: i64,
        /// Whether the series' columns stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
        /// The view.
        view: ColumnView,
        /// The floor, side wall, and back wall fills and outlines (`[floor, sideWall, backWall]`).
        walls: Box<[WallLook; 3]>,
        /// The shape of each series' columns, in the order of the series.
        shapes: Vec<BarShape>,
    },
    /// A doughnut (`c:doughnutChart`), on a target that draws it (`PlotRules::doughnut_group`):
    /// one concentric annular ring per series from inside (`hole_size` percent of the outer
    /// radius) out to the outer circle, each ring's slices colored by its `SeriesFill::Points`.
    Doughnut {
        /// Where the first slice starts, in degrees clockwise from the top (`c:firstSliceAng`).
        first_angle: i64,
        /// The inner hole diameter as a percentage (`0..=99`) of the outer diameter (`c:holeSize`),
        /// `0` when the part omits `c:holeSize`.
        hole_size: u32,
    },
    /// A shared-axis combination chart (`c:barChart` vertical columns + `c:lineChart` standard
    /// lines sharing one category axis and one value axis), on a target that draws it
    /// (`PlotRules::combo_group`): the first `bar_count` entries of `Columns::series` are columns
    /// and the remaining entries are lines with `looks`.
    Combo {
        /// The column group's gap width (`c:gapWidth`), in percent of one bar's width.
        gap: i64,
        /// The column group's overlap (`c:overlap`), in percent of one bar's width.
        overlap: i64,
        /// How the column group stacks its series (`Clustered` or `Stacked`).
        stacking: BarStacking,
        /// How many leading entries of `Columns::series` belong to the column group.
        bar_count: usize,
        /// The line look of each trailing line series (`Columns::series[bar_count..]`).
        looks: Vec<LineLook>,
        /// How the line group stacks its trailing line series (`Clustered` for standard or
        /// `Stacked`).
        line_stacking: BarStacking,
    },
}

impl ChartGroup {
    /// Whether a chart of this group draws a blank point of a series, as its `c:dispBlanksAs`
    /// says, where the target draws blank points: a chart of columns, horizontal bars, lines,
    /// a pie (flat or 3-D), a doughnut, or a combination chart, and not a scatter chart.
    const fn has_blank_points(&self) -> bool {
        match self {
            Self::Columns { .. }
            | Self::Bars { .. }
            | Self::Columns3D { .. }
            | Self::Lines { .. }
            | Self::Areas { .. }
            | Self::Pie { .. }
            | Self::Doughnut { .. }
            | Self::Combo { .. } => true,
            Self::Scatter { .. } => false,
        }
    }

    /// How a bar, column, or combination group stacks its bar series, or `None` for another chart
    /// group.
    pub(crate) const fn stacking(&self) -> Option<BarStacking> {
        match *self {
            Self::Columns { stacking, .. }
            | Self::Bars { stacking, .. }
            | Self::Columns3D { stacking, .. }
            | Self::Combo { stacking, .. } => Some(stacking),
            Self::Lines { .. }
            | Self::Areas { .. }
            | Self::Scatter { .. }
            | Self::Pie { .. }
            | Self::Doughnut { .. } => None,
        }
    }

    /// How a line, area, or combination group stacks its line/area series (`Clustered` for
    /// standard unstacked, `Stacked`, or `PercentStacked`), or `None` for another chart group.
    pub(crate) const fn line_stacking(&self) -> Option<BarStacking> {
        match *self {
            Self::Lines { stacking, .. } | Self::Areas { stacking, .. } => Some(stacking),
            Self::Combo { line_stacking, .. } => Some(line_stacking),
            Self::Columns { .. }
            | Self::Bars { .. }
            | Self::Columns3D { .. }
            | Self::Scatter { .. }
            | Self::Pie { .. }
            | Self::Doughnut { .. } => None,
        }
    }

    /// Whether category points lie at tick edges (`midCat`) rather than band centers (`between`).
    pub(crate) const fn is_mid_cat(&self) -> bool {
        matches!(*self, Self::Areas { mid_cat: true, .. })
    }

    /// Whether this group draws horizontal bars (`ChartGroup::Bars` or horizontal `Columns3D`)
    /// with category labels on the left and value labels along the bottom.
    pub(crate) const fn is_horizontal_bars(&self) -> bool {
        matches!(
            *self,
            Self::Bars { .. }
                | Self::Columns3D {
                    horizontal: true,
                    ..
                }
        )
    }

    /// Index of the first secondary-group series in `Columns::series` for a two-group chart
    /// (`Combo` or dual `Lines`), or `None` for a single-group chart.
    pub(crate) const fn secondary_start(&self) -> Option<usize> {
        match *self {
            Self::Combo { bar_count, .. } => Some(bar_count),
            Self::Lines {
                secondary: Some((start, _)),
                ..
            } => Some(start),
            _ => None,
        }
    }

    /// Stacking of the secondary line group in a `Combo` or dual `Lines` chart.
    pub(crate) const fn secondary_line_stacking(&self) -> Option<BarStacking> {
        match *self {
            Self::Combo { line_stacking, .. } => Some(line_stacking),
            Self::Lines {
                secondary: Some((_, stacking)),
                ..
            } => Some(stacking),
            _ => None,
        }
    }
}

/// What a point label (a data point's own `c:dLbl`) takes where it writes no separator or no
/// number format of its own, as a target's plot rules give it
/// ([`PlotRules::point_label_defaults`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PointLabelDefaults {
    /// The separator that joins its parts where neither it nor its labels write one, or `None`
    /// for the labels' default ([`DataLabelParts::effective_separator`]).
    pub(crate) separator: Option<&'static str>,
    /// Whether its percent takes its labels' own number format.
    pub(crate) labels_format: bool,
}

/// Where a drawn pie's data labels stand, which also decides the room of its circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieLabelPlace {
    /// No labels, or labels at the center of their slices: the largest circle.
    Center,
    /// Labels at the inner end of their slices: the largest circle.
    InnerEnd,
    /// Labels at the outer end of their slices: a smaller circle.
    OuterEnd,
    /// Labels at the best fit, which is also a pie's default position: a smaller circle.
    BestFit,
}

impl PieLabelPlace {
    /// Whether the labels may stand outside the circle, which makes it smaller.
    #[must_use]
    pub const fn outside(self) -> bool {
        matches!(self, Self::OuterEnd | Self::BestFit)
    }
}

/// How a series of a drawn line or scatter chart draws its line and its markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineLook {
    /// The width of its line, or `None` for a series of a scatter group whose line has no fill
    /// (`a:noFill`), which draws its markers alone.
    pub width: Option<StyleWidth>,
    /// The marker at each of its points, or `None` for none.
    pub marker: Option<Marker>,
    /// The form of its line between its points.
    pub form: LineForm,
    /// The preset dash of its line, or `None` for a solid line.
    pub dash: Option<LineDash>,
    /// The compound type with which its line is drawn ([`PlotRules::compound_line`]).
    pub compound: CompoundLine,
}

/// A preset dash of a series line (`a:prstDash`) other than `solid`, which a target draws
/// when [`PlotRules::fills_line_strokes`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineDash {
    /// `dot`.
    Dot,
    /// `dash`.
    Dash,
    /// `lgDash`.
    LongDash,
    /// `dashDot`.
    DashDot,
    /// `lgDashDot`.
    LongDashDot,
    /// `lgDashDotDot`.
    LongDashDotDot,
    /// `sysDash`.
    SystemDash,
    /// `sysDot`.
    SystemDot,
    /// `sysDashDot`.
    SystemDashDot,
    /// `sysDashDotDot`.
    SystemDashDotDot,
}

impl LineDash {
    /// The dashes and the gaps of the preset in turn, from its first dash, in widths of the
    /// line (ECMA-376 Part 1, 20.1.10.48).
    #[must_use]
    pub const fn pattern(self) -> &'static [i64] {
        use crate::params::{
            PRESET_DASH_WIDTHS as DASH, PRESET_DOT_WIDTHS as DOT, PRESET_GAP_WIDTHS as GAP,
            PRESET_LONG_DASH_WIDTHS as LONG, PRESET_SYSTEM_DASH_WIDTHS as SYSTEM,
            PRESET_SYSTEM_GAP_WIDTHS as SYSTEM_GAP,
        };
        match self {
            Self::Dot => &[DOT, GAP],
            Self::Dash => &[DASH, GAP],
            Self::LongDash => &[LONG, GAP],
            Self::DashDot => &[DASH, GAP, DOT, GAP],
            Self::LongDashDot => &[LONG, GAP, DOT, GAP],
            Self::LongDashDotDot => &[LONG, GAP, DOT, GAP, DOT, GAP],
            Self::SystemDash => &[SYSTEM, SYSTEM_GAP],
            Self::SystemDot => &[DOT, SYSTEM_GAP],
            Self::SystemDashDot => &[SYSTEM, SYSTEM_GAP, DOT, SYSTEM_GAP],
            Self::SystemDashDotDot => &[SYSTEM, SYSTEM_GAP, DOT, SYSTEM_GAP, DOT, SYSTEM_GAP],
        }
    }
}

/// The form of a series' line between its points (`c:smooth`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineForm {
    /// Straight pieces from each point to the next.
    Straight,
    /// A smooth curve through the points (`c:smooth` true), on a target that draws one
    /// ([`PlotRules::draws_smooth_lines`]).
    Smooth,
}

/// A width that a series sets (`w` of an `a:ln`), or that the chart's style gives it from the
/// theme's first line style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleWidth {
    /// Set in the chart part.
    Set(Length),
    /// The chart style's: a series line [`CHART_STYLE_LINE_STYLES`] times the theme's first
    /// line style, and a marker's outline that line style itself.
    ///
    /// [`CHART_STYLE_LINE_STYLES`]: crate::params::CHART_STYLE_LINE_STYLES
    Automatic,
}

/// The fill of one slice of a pie chart (`c:pieChart` or `c:pie3DChart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SliceFill {
    /// A solid color fill (`a:solidFill` or chart-style color).
    Color(DrawColor),
    /// A linear gradient fill (`a:gradFill` with `a:lin`), evaluated over the slice's tight box.
    Gradient(LinearGradient),
}

/// A marker at each point of a line chart's series (`c:marker`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    /// Its shape.
    pub symbol: MarkerSymbol,
    /// Its size across (`c:size`, in points), or `None` for the chart style's size:
    /// [`CHART_STYLE_MARKER_BASE`] and [`CHART_STYLE_MARKER_LINES`] times the theme's first
    /// line style, cut to a whole point.
    ///
    /// [`CHART_STYLE_MARKER_BASE`]: crate::params::CHART_STYLE_MARKER_BASE
    /// [`CHART_STYLE_MARKER_LINES`]: crate::params::CHART_STYLE_MARKER_LINES
    pub size: Option<Length>,
    /// Its solid fill (`a:solidFill` of its `c:spPr`), or `None` for the series' color (or
    /// `gradient` when set).
    pub fill: Option<DrawColor>,
    /// Its linear gradient fill (`a:gradFill` with `a:lin` of its `c:spPr`), taking precedence
    /// over `fill` when present.
    pub gradient: Option<LinearGradient>,
    /// Its outline, or `None` for a marker without one (an `a:ln` of `a:noFill`).
    pub outline: Option<MarkerOutline>,
}

/// The outline of a [`Marker`], with flat ends and round joins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerOutline {
    /// Its color (`a:solidFill` of the `a:ln` of the marker's `c:spPr`), or `None` for the
    /// series' color.
    pub color: Option<DrawColor>,
    /// Its width.
    pub width: StyleWidth,
}

impl MarkerOutline {
    /// The chart style's outline: the series' color, as wide as the theme's first line style.
    pub const STYLE: Self = Self {
        color: None,
        width: StyleWidth::Automatic,
    };
}

/// `ST_MarkerStyle`, the shapes of a marker that F-Office draws, each in the box of the
/// marker's size around its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerSymbol {
    /// A circle (`circle`).
    Circle,
    /// A square standing on a corner, its corners on the box's middle lines (`diamond`).
    Diamond,
    /// A square (`square`).
    Square,
    /// A triangle with its apex at the middle of the box's top and its base on the box's
    /// bottom (`triangle`).
    Triangle,
    /// The box's two diagonals, without a fill (`x`).
    X,
    /// The box's two diagonals and its vertical middle line, without a fill (`star`).
    Star,
}

/// The symbols of the chart style's automatic markers, for the series in turn.
const AUTOMATIC_SYMBOLS: [MarkerSymbol; 6] = [
    MarkerSymbol::Diamond,
    MarkerSymbol::Square,
    MarkerSymbol::Triangle,
    MarkerSymbol::X,
    MarkerSymbol::Star,
    MarkerSymbol::Circle,
];

/// A marker's symbol (`c:symbol`) as F-Office reads it.
#[derive(Clone, Copy)]
enum SymbolCase {
    /// A symbol that F-Office draws.
    Drawn(MarkerSymbol),
    /// No marker (`none`).
    Hidden,
    /// A symbol that F-Office does not draw.
    Other,
}

/// `ST_MarkerStyle` (ECMA-376 Part 1, 21.2.3.27).
const MARKER_SYMBOLS: &Values<SymbolCase> = &Values::new(&[
    own("circle", SymbolCase::Drawn(MarkerSymbol::Circle)),
    own("diamond", SymbolCase::Drawn(MarkerSymbol::Diamond)),
    own("square", SymbolCase::Drawn(MarkerSymbol::Square)),
    own("triangle", SymbolCase::Drawn(MarkerSymbol::Triangle)),
    own("x", SymbolCase::Drawn(MarkerSymbol::X)),
    own("star", SymbolCase::Drawn(MarkerSymbol::Star)),
    own("none", SymbolCase::Hidden),
    own("auto", SymbolCase::Other),
    own("dash", SymbolCase::Other),
    own("dot", SymbolCase::Other),
    own("picture", SymbolCase::Other),
    own("plus", SymbolCase::Other),
]);

/// Per-entry `<c:txPr>` overrides for a single `<c:legendEntry>` (ECMA-376 Part 1, 21.2.2.92).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegendEntryStyle {
    /// Font size in half-points (`a:defRPr/@sz`), if explicitly set.
    pub size: Option<i64>,
    /// Bold flag (`a:defRPr/@b`), if explicitly set.
    pub bold: Option<bool>,
    /// Italic flag (`a:defRPr/@i`), if explicitly set.
    pub italic: Option<bool>,
    /// Solid text fill (`a:defRPr/a:solidFill`), if explicitly set.
    pub fill: Option<DrawColor>,
    /// Font reference (`a:defRPr/a:latin`), if explicitly set.
    pub font: Option<FontRef>,
}

/// One `<c:legendEntry>` override inside `<c:legend>` (ECMA-376 Part 1, 21.2.2.92).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegendEntry {
    /// 0-based index into the legend's displayed entries (`<c:idx val="..."/>`).
    pub index: usize,
    /// Whether `<c:delete val="1"/>` removes this entry from the legend.
    pub deleted: bool,
    /// Optional per-entry text override (`<c:txPr>`).
    pub style: Option<LegendEntryStyle>,
}

/// What a chart's legend sets of its names beyond their font, size and fill.
/// Bold and italic emphasis of one chart axis' labels (`b` and `i` of its `a:defRPr`, with
/// `b` inheriting from `<c:chartSpace><c:txPr>` when omitted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisTextStyle {
    /// Whether the axis' labels are bold.
    pub bold: bool,
    /// Whether the axis' labels are italic.
    pub italic: bool,
}

/// Emphasis of a chart's category (or scatter x) axis and primary value axis labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisStyles {
    /// Emphasis of the category axis' (or scatter x-axis') labels.
    pub category: AxisTextStyle,
    /// Emphasis of the primary value axis' labels.
    pub value: AxisTextStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegendText {
    /// Whether its names are bold (`b` of the legend's `a:defRPr`).
    pub bold: bool,
    /// Whether its names are italic (`i` of the legend's `a:defRPr`).
    pub italic: bool,
    /// Parsed `<c:legendEntry>` overrides (deletion and/or per-entry `c:txPr`).
    pub entries: Vec<LegendEntry>,
    /// Whether any `<c:legendEntry>` carries a form F-Office does not draw (missing/invalid
    /// `c:idx` or an unrecognized child element).
    pub unsupported_entries: bool,
}

impl LegendText {
    /// What the `c:legend` element `legend` sets of its names and entries.
    fn read(reader: &mut PartReader, legend: NodeId) -> Self {
        let doc = reader.doc;
        let run = default_run(doc, legend);
        let on = |name| {
            run.and_then(|run| doc.attribute(run, None, name))
                .is_some_and(f_office_drawingml::boolean)
        };
        let mut entries = Vec::new();
        let mut unsupported_entries = false;
        for child in doc
            .child_elements(legend)
            .filter(|&n| doc.is(n, C, "legendEntry"))
        {
            match read_legend_entry(reader, child) {
                Some(entry) => entries.push(entry),
                None => unsupported_entries = true,
            }
        }
        Self {
            bold: on("b"),
            italic: on("i"),
            entries,
            unsupported_entries,
        }
    }

    /// Returns the last `<c:legendEntry>` matching display index `index`, if any.
    pub(crate) fn entry(&self, index: usize) -> Option<&LegendEntry> {
        self.entries.iter().rev().find(|e| e.index == index)
    }
}

/// Parses one `<c:legendEntry>` element, returning `None` if `c:idx` is missing/invalid or an
/// unsupported child element is present.
fn read_legend_entry(reader: &mut PartReader, node: NodeId) -> Option<LegendEntry> {
    let doc = reader.doc;
    let allowed = |child: NodeId| {
        ["idx", "delete", "txPr", "extLst"]
            .iter()
            .any(|name| doc.is(child, C, name))
    };
    if !doc.child_elements(node).all(allowed) {
        return None;
    }
    let idx_val = read_value(reader, node, "idx", |v| v.parse::<usize>().ok())?;
    let deleted = Flag::of(doc, node, "delete").is_on();
    let style = (!deleted && doc.child(node, C, "txPr").is_some()).then(|| {
        let run = default_run(doc, node);
        LegendEntryStyle {
            size: text_size(reader, node),
            bold: run_flag(doc, run, "b"),
            italic: run_flag(doc, run, "i"),
            fill: text_fill(doc, node).value,
            font: text_font(doc, node),
        }
    });
    Some(LegendEntry {
        index: idx_val,
        deleted,
        style,
    })
}

/// The rule that places the plot area of a drawn chart ([`Columns::default_chart_rule`],
/// [`Columns::font_lines_rule`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotRule {
    /// The plot area of Word's default chart in Calibri, from that chart's numbers.
    DefaultChart,
    /// The plot area from the lines and the ascent of the labels' font, with the axis labels,
    /// the title and the legend.
    FontLines,
}

impl Columns {
    /// The bar/column series of this chart: all series for `Columns`/`Bars`, the leading
    /// `bar_count` series for `Combo`, and empty otherwise.
    #[must_use]
    pub(crate) fn bar_series(&self) -> &[Series] {
        match self.group {
            ChartGroup::Columns { .. } | ChartGroup::Bars { .. } | ChartGroup::Columns3D { .. } => {
                &self.series
            }
            ChartGroup::Combo { bar_count, .. } => self.series.get(..bar_count).unwrap_or_default(),
            ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => &[],
        }
    }

    /// The line or area series of this chart: all series for `Lines`/`Areas`/`Scatter`, the
    /// trailing series after `bar_count` for `Combo`, and empty otherwise.
    #[must_use]
    pub(crate) fn line_series(&self) -> &[Series] {
        match self.group {
            ChartGroup::Lines { .. } | ChartGroup::Areas { .. } | ChartGroup::Scatter { .. } => {
                &self.series
            }
            ChartGroup::Combo { bar_count, .. } => self.series.get(bar_count..).unwrap_or_default(),
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => &[],
        }
    }

    /// The rule of Word's default chart for the chart's plot area, or why it does not draw the
    /// chart: the first condition that the chart does not meet. It draws only Word's default
    /// chart with a title, the legend at the bottom, the automatic scale and no value below
    /// zero, at the automatic place whatever manual layout the part gives.
    pub fn default_chart_rule(&self) -> Result<PlotRule, ChartReason> {
        let other_group = match self.group {
            ChartGroup::Scatter { .. } => ChartReason::Scatter,
            ChartGroup::Bars { .. } => ChartReason::HorizontalBars,
            ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Areas { .. } => ChartReason::OtherGroup,
            ChartGroup::Combo { .. } => ChartReason::NotOneGroup,
            ChartGroup::Columns {
                stacking: BarStacking::Stacked | BarStacking::PercentStacked,
                ..
            } => ChartReason::NotClustered,
            ChartGroup::Columns { .. } | ChartGroup::Lines { .. } => ChartReason::Lines,
        };
        meets([
            (
                matches!(
                    self.group,
                    ChartGroup::Columns {
                        stacking: BarStacking::Clustered,
                        ..
                    }
                ),
                other_group,
            ),
            (self.title.is_some(), ChartReason::Untitled),
            (
                self.legend != Some(LegendPlace::TopRight),
                ChartReason::LegendTopRight,
            ),
            (
                self.legend == Some(LegendPlace::Bottom),
                ChartReason::LegendNotAtBottom,
            ),
            (self.scale == SetScale::default(), ChartReason::SetScale),
            (
                self.series
                    .iter()
                    .flat_map(|s| s.values.iter().flatten())
                    .all(|v| !v.digits.is_negative()),
                ChartReason::NegativeValue,
            ),
            (self.data_table.is_none(), ChartReason::DataTable),
        ])
        .map(|()| PlotRule::DefaultChart)
    }

    /// Whether the rule of the labels' font lines draws the chart's axis titles: a chart without
    /// one, or one whose titles the target draws ([`AxisTitles::Drawn`]) without an unknown plot
    /// area layout.
    fn draws_axis_titles(&self) -> bool {
        match self.axis_titles {
            AxisTitles::Drawn { .. } if self.axis_titles == AxisTitles::NONE => true,
            AxisTitles::Drawn { .. } => self.plot_place != PlotPlace::Other,
            AxisTitles::Other => false,
        }
    }

    /// The rule of the labels' font lines for the chart's plot area, or why it does not draw
    /// the chart. It places each chart whose axes cross at the automatic zero, with the
    /// automatic place or a manual layout in the edge mode, with a name for each series when
    /// the legend stands at the left or the right, without an axis title that the target does
    /// not draw ([`AxisTitles::Other`]) and with value labels in a label format that the target
    /// writes, the scope of the rule; any other chart that the default chart's rule draws
    /// keeps that rule ([`Columns::default_chart_rule`]), so that the narrower scope leaves no
    /// chart out.
    pub fn font_lines_rule(&self) -> Result<PlotRule, ChartReason> {
        let side = matches!(
            self.legend,
            Some(LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight)
        );
        // A pie's or doughnut's legend names its points, and neither has value labels.
        if matches!(
            self.group,
            ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. }
        ) {
            return meets([
                (
                    self.plot_place != PlotPlace::Other,
                    ChartReason::OtherPlotPlace,
                ),
                (
                    !(side && self.category_names.is_none()),
                    ChartReason::UnnamedSeriesBesideLegend,
                ),
            ])
            .map(|()| PlotRule::FontLines);
        }
        let missing_legend_name = match self.series.as_slice() {
            [one]
                if matches!(
                    one.fill,
                    SeriesFill::Points(_)
                        | SeriesFill::BarPoints {
                            vary_legend: true,
                            ..
                        }
                ) =>
            {
                self.category_names.is_none()
            }
            _ => self.series.iter().any(|s| s.name.is_none()),
        };
        meets([
            (self.category_crossing.is_some(), ChartReason::SetCrossing),
            (
                self.plot_place != PlotPlace::Other,
                ChartReason::OtherPlotPlace,
            ),
            (
                !(side && missing_legend_name),
                ChartReason::UnnamedSeriesBesideLegend,
            ),
            (self.draws_axis_titles(), ChartReason::AxisTitle),
            (self.value_format.is_some(), ChartReason::OtherNumberFormat),
        ])
        .map(|()| PlotRule::FontLines)
        .or_else(|reason| self.default_chart_rule().map_err(|_| reason))
    }
}

/// The data label properties that show a label's text (ECMA-376 Part 1, 21.2.2.49): a value,
/// a percentage, a category name, a series name or a bubble size.
const SHOWN_LABEL_PARTS: [&str; 5] = [
    "showVal",
    "showPercent",
    "showCatName",
    "showSerName",
    "showBubbleSize",
];

/// A boolean element of a chart part (the schema's `CT_Boolean`, ECMA-376 Part 1, 21.2.2), such
/// as `c:delete`, `c:showVal`, `c:smooth` or `c:varyColors`, as the part writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flag {
    /// Written without a `val`, or with `1` or `true`.
    On,
    /// Written with another `val`, such as `0` or `false`.
    Off,
    /// Not written.
    Missing,
}

impl Flag {
    /// The boolean child `name` of `node`.
    fn of(doc: &Document, node: NodeId, name: &str) -> Self {
        match doc.child(node, C, name) {
            None => Self::Missing,
            Some(flag) => {
                if doc
                    .attribute(flag, None, "val")
                    .is_none_or(f_office_drawingml::boolean)
                {
                    Self::On
                } else {
                    Self::Off
                }
            }
        }
    }

    /// Whether the element is on: written on; a missing element reads as off.
    const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }

    /// Whether the element is on, a missing element read as `missing` says, and as `unknown`
    /// where that reading is not known: F-Office's earlier reading of the element.
    const fn reads_on(self, missing: MissingFlags, unknown: bool) -> bool {
        match (self, missing) {
            (Self::On, _) | (Self::Missing, MissingFlags::On) => true,
            (Self::Off, _) | (Self::Missing, MissingFlags::Off) => false,
            (Self::Missing, MissingFlags::Unknown) => unknown,
        }
    }
}

/// How a chart part reads a **chart flag** that it does not write ([`Flag::Missing`]), as the
/// target decides it for the document's saving application.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MissingFlags {
    /// Not known: each flag keeps F-Office's earlier reading of it.
    #[default]
    Unknown,
    /// A missing flag reads as on.
    On,
    /// A missing flag reads as off.
    Off,
}

/// Whether the data labels `labels` (`c:dLbls`, or `c:dLbl` of one point) show a part of a
/// label's text and are not deleted (`c:delete`), with a part whose flag they do not write read
/// as `missing` says.
fn shows_labels(doc: &Document, labels: NodeId, missing: MissingFlags) -> bool {
    !Flag::of(doc, labels, "delete").is_on()
        && SHOWN_LABEL_PARTS
            .iter()
            .any(|name| Flag::of(doc, labels, name).reads_on(missing, false))
}

/// Where a series' data labels stand (`c:dLblPos`, ECMA-376 Part 1, 21.2.2.48), as the part
/// writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataLabelPosition {
    /// Not written: where the chart's type puts them.
    Default,
    /// `bestFit`.
    BestFit,
    /// `ctr`.
    Center,
    /// `inBase`.
    InsideBase,
    /// `inEnd`.
    InsideEnd,
    /// `outEnd`.
    OutsideEnd,
    /// `t` (above a line point).
    Top,
    /// `b` (below a line point).
    Bottom,
    /// `l` (left of a line point).
    Left,
    /// `r` (right of a line point).
    Right,
    /// A value that does not read, or a label of one point (`c:dLbl`) at a position of its own.
    Other,
}

/// The positions of `c:dLblPos` that F-Office reads by their values.
const DATA_LABEL_POSITIONS: [(&str, DataLabelPosition); 9] = [
    ("bestFit", DataLabelPosition::BestFit),
    ("ctr", DataLabelPosition::Center),
    ("inBase", DataLabelPosition::InsideBase),
    ("inEnd", DataLabelPosition::InsideEnd),
    ("outEnd", DataLabelPosition::OutsideEnd),
    ("t", DataLabelPosition::Top),
    ("b", DataLabelPosition::Bottom),
    ("l", DataLabelPosition::Left),
    ("r", DataLabelPosition::Right),
];

/// The positions at which a clustered bar or column chart draws its data labels.
const COLUMN_LABEL_POSITIONS: [DataLabelPosition; 5] = [
    DataLabelPosition::Default,
    DataLabelPosition::OutsideEnd,
    DataLabelPosition::Center,
    DataLabelPosition::InsideEnd,
    DataLabelPosition::InsideBase,
];

/// The positions at which a stacked or 100%-stacked bar or column chart draws its data labels.
const STACKED_LABEL_POSITIONS: [DataLabelPosition; 4] = [
    DataLabelPosition::Default,
    DataLabelPosition::Center,
    DataLabelPosition::InsideEnd,
    DataLabelPosition::InsideBase,
];

/// The positions at which a line chart (or the line series of a combo chart) draws its data
/// labels.
const LINE_LABEL_POSITIONS: [DataLabelPosition; 6] = [
    DataLabelPosition::Default,
    DataLabelPosition::Center,
    DataLabelPosition::Top,
    DataLabelPosition::Bottom,
    DataLabelPosition::Left,
    DataLabelPosition::Right,
];

impl DataLabelPosition {
    /// The position written on `node` itself (`c:dLbls` or `c:dLbl`), or `Default` when omitted.
    fn own(doc: &Document, node: NodeId) -> Self {
        value(doc, node, "dLblPos").map_or(Self::Default, |written| {
            DATA_LABEL_POSITIONS
                .iter()
                .find(|(name, _)| *name == written)
                .map_or(Self::Other, |&(_, position)| position)
        })
    }

    /// The position of the data labels `labels` (`c:dLbls`): their own, or
    /// [`DataLabelPosition::Other`] when a label of one point writes another.
    fn of(doc: &Document, labels: NodeId) -> Self {
        let position = Self::own(doc, labels);
        let agreed = doc
            .child_elements(labels)
            .filter(|&node| doc.is(node, C, "dLbl") && doc.child(node, C, "dLblPos").is_some())
            .all(|point| Self::own(doc, point) == position);
        if agreed { position } else { Self::Other }
    }

    /// The pie-room position of a pie's data labels (`c:dLbls` and every non-deleted `c:dLbl`
    /// override): preserves the shared position when all agree or when any `c:dLbl` is deleted
    /// (`delete="1"`, in which case Word decides the circle shrink from `c:dLbls/c:dLblPos`
    /// alone); otherwise, when known pie positions are mixed, returns `BestFit` (shrunk) if every
    /// position is outside-capable (`Default`, `BestFit`, or `OutsideEnd`) and `Center` (full
    /// radius) if any position is inside (`Center` or `InsideEnd`). Returns `Other` if any
    /// position is outside the pie positions.
    fn for_pie(doc: &Document, labels: NodeId) -> Self {
        let series = Self::own(doc, labels);
        let has_deleted = doc
            .child_elements(labels)
            .any(|node| doc.is(node, C, "dLbl") && Flag::of(doc, node, "delete") == Flag::On);
        let points = doc.child_elements(labels).filter(|&node| {
            doc.is(node, C, "dLbl")
                && Flag::of(doc, node, "delete") != Flag::On
                && doc.child(node, C, "dLblPos").is_some()
        });
        let positions: Vec<Self> = std::iter::once(series)
            .chain(points.map(|point| Self::own(doc, point)))
            .collect();
        if positions.iter().any(|pos| {
            !matches!(
                pos,
                Self::Default | Self::BestFit | Self::Center | Self::InsideEnd | Self::OutsideEnd
            )
        }) {
            Self::Other
        } else if has_deleted || positions.iter().all(|&pos| pos == series) {
            series
        } else if positions
            .iter()
            .any(|pos| matches!(pos, Self::Center | Self::InsideEnd))
        {
            Self::Center
        } else {
            Self::BestFit
        }
    }
}

/// Whether `<c:showPercent>` is requested before format resolution.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkupPercent {
    Hidden,
    Shown,
}

/// Which text parts and separator a series' `<c:dLbls>` asks for before format resolution.
struct MarkupLabelParts {
    /// Whether the labels show the legend key (`c:showLegendKey`).
    legend_key: LabelKeyMode,
    show_ser_name: bool,
    show_cat_name: bool,
    show_val: bool,
    percent: MarkupPercent,
    separator: Option<String>,
    own_format: Option<FormatCode>,
}

/// Per-point `<c:dLbl>` markup before format/font resolution.
enum MarkupPointLabel {
    Deleted,
    Custom(Box<MarkupPointSpec>),
}

/// Unresolved per-point `<c:dLbl>` properties.
struct MarkupPointSpec {
    position: DataLabelPosition,
    turn: DataLabelTurn,
    size: Option<i64>,
    font: Option<FontRef>,
    fill: Box<Look<Option<DrawColor>>>,
    insets: Edges<Length>,
    format: FormatCode,
    source_format: FormatCode,
    parts: MarkupLabelParts,
    /// Whether the label shows the bubble size (`c:showBubbleSize`), which a drawn chart does
    /// not have.
    bubble_size: bool,
    /// Whether the label writes that its number format is its source's (`c:numFmt` with
    /// `sourceLinked`).
    source_linked: bool,
    /// The labels' own number format (`c:numFmt` of the series' `c:dLbls`), which the point's
    /// percent takes where the target's rules say so ([`PlotRules::point_label_defaults`]).
    labels_format: Option<FormatCode>,
    emphasis: Emphasis,
    rich_lines: Option<Vec<RichLabelParagraph>>,
    layout: PointLabelLayout,
    box_look: Option<DataLabelBox>,
}

impl MarkupPointSpec {
    /// Whether the label of a scatter chart's point shows the x value, and the number format in
    /// which it writes it: its own, else the labels', or `None` for the format of the x cache.
    fn x_format(&self) -> (bool, Option<&FormatCode>) {
        let shown = self
            .rich_lines
            .as_ref()
            .map_or(self.parts.show_cat_name, |lines| {
                (lines.iter()).any(|line| line.parts.contains(&RichLabelPart::CategoryName))
            });
        let labels = self.labels_format.as_ref().filter(|_| !self.source_linked);
        (shown, self.parts.own_format.as_ref().or(labels))
    }
}

/// Whether a chart element's text is bold and italic (`b` and `i` of its `a:defRPr`), each
/// where it says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Emphasis {
    bold: Option<bool>,
    italic: Option<bool>,
}

impl Emphasis {
    /// What the text properties of the chart element `node` write.
    fn read(doc: &Document, node: NodeId) -> Self {
        let flag = |name| {
            default_run(doc, node)
                .and_then(|run| doc.attribute(run, None, name))
                .map(f_office_drawingml::boolean)
        };
        Self {
            bold: flag("b"),
            italic: flag("i"),
        }
    }

    /// This emphasis, with `other`'s where this one says nothing.
    const fn or(self, other: Self) -> Self {
        Self {
            bold: match self.bold {
                Some(bold) => Some(bold),
                None => other.bold,
            },
            italic: match self.italic {
                Some(italic) => Some(italic),
                None => other.italic,
            },
        }
    }

    /// Whether the text is bold and italic, with the chart text's bold `chart_bold` where it
    /// says nothing of its own.
    fn drawn(self, chart_bold: Option<bool>) -> (bool, bool) {
        (
            self.bold.or(chart_bold).unwrap_or(false),
            self.italic.unwrap_or(false),
        )
    }
}

/// What a series' data labels are, as the part writes them: before the chart text gives the
/// size and the font that they leave open.
enum LabelMarkup {
    /// No data labels.
    Hidden,
    /// One or more supported label parts at a position that F-Office reads ([`SeriesLabels::Values`]
    /// where the chart draws them there), optionally with per-point `<c:dLbl>` overrides.
    Values {
        /// Whether points without a `<c:dLbl>` override show the series-level label.
        show_default: bool,
        /// Whether that label shows the bubble size (`c:showBubbleSize`), which a drawn chart
        /// does not have.
        bubble_size: bool,
        /// Where they stand.
        position: DataLabelPosition,
        /// Quarter-turn orientation from `<c:txPr><a:bodyPr rot="..." vert="..."/>`.
        turn: DataLabelTurn,
        /// The size that their text sets, in half-points.
        size: Option<i64>,
        /// The font that their text sets.
        font: Option<FontRef>,
        /// The fill of their text, kept apart as the largest part.
        fill: Box<Look<Option<DrawColor>>>,
        /// Whether their text is bold and italic.
        emphasis: Emphasis,
        /// The insets of their text box.
        insets: Box<Edges<Length>>,
        /// Their number format code (own `c:numFmt`, else cached source format).
        format: FormatCode,
        /// The cached source format of the series' values (`c:numCache/c:formatCode`).
        source_format: FormatCode,
        /// Which text parts and separator to show, plus own non-source-linked format code.
        parts: Box<MarkupLabelParts>,
        /// Sparse per-point `<c:pt formatCode="...">` overrides when series labels are source-linked.
        point_formats: Vec<(usize, FormatCode)>,
        /// Sparse per-point overrides (`(point_index, override)`).
        point_overrides: Vec<(usize, MarkupPointLabel)>,
        /// The leader lines that the labels' extension shows ([`extension_leader_lines`]).
        leader_lines: Option<Box<Look<LeaderLines>>>,
        /// Optional shape box (`c:spPr`: fill, border, outer shadow) painted behind each label.
        box_look: Option<Box<DataLabelBox>>,
    },
    /// Another form ([`SeriesLabels::Other`]).
    Other,
}

impl LabelMarkup {
    /// The x value of each point of a scatter series, `x_values`, as the point's label writes
    /// it: in the number format of the label, else in that of the point in the x cache
    /// (`source`), and nothing for a label that does not show it. `None` when a format is not
    /// one that `rules` write.
    fn x_texts(
        &self,
        x_values: &[Decimal],
        (source, point_sources): (&FormatCode, &[(usize, FormatCode)]),
        rules: PlotRules,
    ) -> Option<Vec<String>> {
        let Self::Values {
            show_default,
            parts,
            point_overrides,
            ..
        } = self
        else {
            return Some(Vec::new());
        };
        let text = |(index, x): (usize, &Decimal)| {
            let own = point_overrides.iter().find(|(point, _)| *point == index);
            let (shown, format) = match own {
                Some((_, MarkupPointLabel::Deleted)) => (false, None),
                Some((_, MarkupPointLabel::Custom(spec))) => spec.x_format(),
                None => (
                    *show_default && parts.show_cat_name,
                    parts.own_format.as_ref(),
                ),
            };
            if !shown {
                return Some(String::new());
            }
            let of_point = || point_sources.iter().find(|(point, _)| *point == index);
            let format = format
                .or_else(|| of_point().map(|(_, format)| format))
                .unwrap_or(source);
            plain_written(&format.decided(rules, LabelPlace::Data)?.write(*x)?)
        };
        x_values.iter().enumerate().map(text).collect()
    }

    /// The series' labels in a drawn chart, with the size and the font that `text` gives
    /// where their own text leaves them open, the label format that `rules` give their format
    /// code, and the warnings of their fill in `warnings`. F-Office draws the labels only at
    /// the positions `drawn_at` that its chart's rules place, percentages only where
    /// `allow_percent` holds (pies and doughnuts), and no labels in a format that the target
    /// does not write. Labels that show the legend key are drawn only where `rules` draw the
    /// keys of their series' kind, which draws square keys where `square_keys` holds
    /// ([`PlotRules::draws_label_keys`]). Labels that show a bubble size, or a percent where
    /// `allow_percent` does not hold, are drawn without it where `rules` draw labels without the
    /// parts that their chart does not have ([`PlotRules::draws_without_absent_parts`]), and are
    /// left out elsewhere.
    fn drawn(
        self,
        (drawn_at, allow_percent, square_keys, rules): (
            &[DataLabelPosition],
            bool,
            bool,
            PlotRules,
        ),
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> SeriesLabels {
        match self {
            Self::Hidden => SeriesLabels::Hidden,
            Self::Other => SeriesLabels::Other,
            Self::Values {
                show_default,
                bubble_size,
                position,
                turn,
                size,
                font,
                fill,
                emphasis,
                insets,
                format,
                source_format,
                parts,
                point_formats,
                point_overrides,
                leader_lines,
                box_look,
            } => {
                if show_default && !drawn_at.contains(&position) {
                    return SeriesLabels::Other;
                }
                if show_default && bubble_size && !rules.draws_without_absent_parts() {
                    return SeriesLabels::Other;
                }
                let legend_key = LabelKeyMode::of(show_default && parts.legend_key.is_shown());
                if !legend_key.drawn(square_keys, rules) {
                    return SeriesLabels::Other;
                }
                let Some((val_format, percent, parts_sep, show_ser, show_cat, show_val)) =
                    resolve_series_parts(
                        show_default,
                        *parts,
                        (&format, &source_format),
                        (allow_percent, rules),
                    )
                else {
                    return SeriesLabels::Other;
                };
                let Some(resolved_points) = resolve_point_overrides(
                    point_overrides,
                    position,
                    (drawn_at, allow_percent, square_keys, rules),
                    text,
                    warnings,
                ) else {
                    return SeriesLabels::Other;
                };
                let Some(resolved_formats) = resolve_point_formats(
                    point_formats,
                    &resolved_points,
                    show_default && show_val,
                    rules,
                ) else {
                    return SeriesLabels::Other;
                };
                let fill = *fill;
                warnings.extend(fill.warnings, std::convert::identity);
                let leader_lines = leader_lines.map(|look| {
                    warnings.extend(look.warnings, std::convert::identity);
                    look.value
                });
                let (bold, italic) = emphasis.drawn(text.bold);
                SeriesLabels::Values(Box::new(DataLabelText {
                    position,
                    turn,
                    size: text.size(size),
                    font: text.font(font),
                    bold,
                    italic,
                    fill: fill.value,
                    insets: *insets,
                    format: val_format,
                    point_formats: resolved_formats,
                    parts: DataLabelParts {
                        legend_key,
                        show_ser_name: show_ser,
                        show_cat_name: show_cat,
                        show_val,
                        percent,
                        separator: parts_sep,
                    },
                    show_default,
                    point_overrides: resolved_points,
                    leader_lines,
                    box_look: box_look.filter(|_| rules.draws_style_look()),
                }))
            }
        }
    }
}

/// Resolves value and percentage formats for series-level `parts` (when `active` is false, returns
/// benign placeholders because only per-point overrides are displayed). A percent where
/// `allow_percent` does not hold is not shown where `rules` draw labels without the parts that
/// their chart does not have, and leaves the labels out elsewhere or when no other part is shown.
/// When a pie/doughnut label shows a percentage and carries an explicit percentage `c:numFmt`,
/// that percentage format applies to the percentage while the raw value keeps `source_format`.
fn resolve_series_parts(
    active: bool,
    mut parts: MarkupLabelParts,
    (format, source_format): (&FormatCode, &FormatCode),
    (allow_percent, rules): (bool, PlotRules),
) -> Option<(LabelFormat, PercentMode, Option<String>, bool, bool, bool)> {
    if !active {
        return Some((
            LabelFormat::all_digits(),
            PercentMode::Hidden,
            parts.separator,
            false,
            false,
            false,
        ));
    }
    if parts.percent == MarkupPercent::Shown && !allow_percent {
        let other_part = parts.show_val || parts.show_cat_name || parts.show_ser_name;
        if !rules.draws_without_absent_parts() || !other_part {
            return None;
        }
        parts.percent = MarkupPercent::Hidden;
    }
    let val_code = if parts.percent == MarkupPercent::Shown
        && parts.own_format.as_ref().is_some_and(|f| f.0.contains('%'))
    {
        source_format
    } else {
        format
    };
    let val_format = if parts.show_val {
        val_code.decided(rules, LabelPlace::Data)?
    } else {
        LabelFormat::all_digits()
    };
    let percent = resolved_percent_mode(parts.percent, parts.own_format.as_ref(), rules)?;
    Some((
        val_format,
        percent,
        parts.separator,
        parts.show_ser_name,
        parts.show_cat_name,
        parts.show_val,
    ))
}

/// Resolves value and percentage formats required by dynamic `<a:fld>` fields inside custom
/// `rich` paragraphs (`VALUE` and `PERCENTAGE`).
fn resolve_rich_field_formats(
    rich: &[RichLabelParagraph],
    parts: &MarkupLabelParts,
    (format, source_format): (&FormatCode, &FormatCode),
    (allow_percent, rules): (bool, PlotRules),
) -> Option<(LabelFormat, PercentMode)> {
    let has_value = rich.iter().any(|p| p.parts.contains(&RichLabelPart::Value));
    let has_percent = rich
        .iter()
        .any(|p| p.parts.contains(&RichLabelPart::Percentage));
    if has_percent && !allow_percent {
        return None;
    }
    let val_code = if allow_percent
        && (has_percent || parts.percent == MarkupPercent::Shown)
        && parts.own_format.as_ref().is_some_and(|f| f.0.contains('%'))
    {
        source_format
    } else {
        format
    };
    let val_format = if has_value {
        val_code.decided(rules, LabelPlace::Data)?
    } else {
        LabelFormat::all_digits()
    };
    let percent = if has_percent {
        resolved_percent_mode(MarkupPercent::Shown, parts.own_format.as_ref(), rules)?
    } else {
        PercentMode::Hidden
    };
    Some((val_format, percent))
}

/// Resolves every parsed `<c:dLbl>` override into [`PointLabelOverride`], returning `None` if any
/// point uses an unsupported position, format, or percentage mode, or shows a legend key that
/// `rules` do not draw ([`PlotRules::draws_label_keys`]). Where `rules` draw a point's label
/// without the parts that its chart does not have ([`PlotRules::draws_without_absent_parts`]),
/// its bubble size and, outside a pie or a doughnut (`allow_percent`), its percent are not
/// shown; else a point that shows them leaves the series' labels out.
fn resolve_point_overrides(
    overrides: Vec<(usize, MarkupPointLabel)>,
    series_position: DataLabelPosition,
    (drawn_at, allow_percent, square_keys, rules): (&[DataLabelPosition], bool, bool, PlotRules),
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Option<Vec<(usize, PointLabelOverride)>> {
    let mut out = Vec::with_capacity(overrides.len());
    for (idx, item) in overrides {
        match item {
            MarkupPointLabel::Deleted => out.push((idx, PointLabelOverride::Deleted)),
            MarkupPointLabel::Custom(spec) => {
                let spec = *spec;
                let effective_pos = if spec.position == DataLabelPosition::Default
                    && !drawn_at.contains(&DataLabelPosition::Default)
                {
                    series_position
                } else {
                    spec.position
                };
                if !drawn_at.contains(&effective_pos) {
                    return None;
                }
                let parts = drawn_point_parts(
                    spec.parts,
                    (spec.bubble_size, spec.labels_format),
                    (allow_percent, square_keys, rules),
                )?;
                let legend_key = parts.legend_key;
                let (val_format, percent, sep, show_ser, show_cat, show_val) =
                    if let Some(rich) = spec.rich_lines.as_deref() {
                        let (val_format, percent) = resolve_rich_field_formats(
                            rich,
                            &parts,
                            (&spec.format, &spec.source_format),
                            (allow_percent, rules),
                        )?;
                        (val_format, percent, parts.separator, false, false, false)
                    } else {
                        resolve_series_parts(
                            true,
                            parts,
                            (&spec.format, &spec.source_format),
                            (allow_percent, rules),
                        )?
                    };
                let fill = *spec.fill;
                warnings.extend(fill.warnings, std::convert::identity);
                let (bold, italic) = spec.emphasis.drawn(text.bold);
                out.push((
                    idx,
                    PointLabelOverride::Custom(Box::new(PointLabelSpec {
                        label: DataLabelText {
                            position: effective_pos,
                            turn: spec.turn,
                            size: text.size(spec.size),
                            font: text.font(spec.font),
                            bold,
                            italic,
                            fill: fill.value,
                            insets: spec.insets,
                            format: val_format,
                            point_formats: Vec::new(),
                            parts: DataLabelParts {
                                legend_key,
                                show_ser_name: show_ser,
                                show_cat_name: show_cat,
                                show_val,
                                percent,
                                separator: sep,
                            },
                            show_default: true,
                            point_overrides: Vec::new(),
                            leader_lines: None,
                            box_look: spec
                                .box_look
                                .filter(|_| rules.draws_style_look())
                                .map(Box::new),
                        },
                        rich_lines: spec.rich_lines,
                        layout: spec.layout,
                    })),
                ));
            }
        }
    }
    Some(out)
}

/// The parts of a point's own label, `parts`, as `rules` draw them: `None` when the label shows
/// a legend key that `rules` do not draw for the series' kind (`square_keys`), or a bubble size
/// (`bubble_size`) that they do not leave out. Where `rules` draw a point's label without the
/// parts that its chart does not have ([`PlotRules::draws_without_absent_parts`]), its bubble
/// size and, outside a pie or a doughnut (`allow_percent`), its percent are not shown. A label
/// without its own separator takes the default of `rules`, and one without its own number format
/// takes the labels' format (`labels_format`) where `rules` say so.
fn drawn_point_parts(
    mut parts: MarkupLabelParts,
    (bubble_size, labels_format): (bool, Option<FormatCode>),
    (allow_percent, square_keys, rules): (bool, bool, PlotRules),
) -> Option<MarkupLabelParts> {
    let absent_parts = rules.draws_without_absent_parts();
    if !parts.legend_key.drawn(square_keys, rules) || (bubble_size && !absent_parts) {
        return None;
    }
    if absent_parts && !allow_percent {
        parts.percent = MarkupPercent::Hidden;
    }
    let defaults = rules.point_label_defaults();
    if parts.separator.is_none() {
        parts.separator = defaults.separator.map(str::to_owned);
    }
    if defaults.labels_format && parts.own_format.is_none() {
        parts.own_format = labels_format;
    }
    Some(parts)
}

/// Resolves how `c:showPercent` formats slice shares: `PercentMode::Hidden` when off,
/// `PercentMode::Integer` when Word shows whole percents that it moves toward a sum of 100
/// (omitted, source-linked, `"0%"`, or a non-percentage format), `PercentMode::Format(fmt)` for an explicit
/// decimal percentage format such as `"0.0%"`, or `None` when an explicit percentage format is
/// unsupported by `rules`.
fn resolved_percent_mode(
    percent: MarkupPercent,
    own_format: Option<&FormatCode>,
    rules: PlotRules,
) -> Option<PercentMode> {
    if percent == MarkupPercent::Hidden {
        return Some(PercentMode::Hidden);
    }
    let Some(own) = own_format else {
        return Some(PercentMode::Integer);
    };
    let trimmed = own.0.trim();
    if !trimmed.contains('%') || trimmed == "0%" {
        return Some(PercentMode::Integer);
    }
    own.decided(rules, LabelPlace::Data)
        .map(PercentMode::Format)
}

/// Reads non-source-linked `<c:numFmt formatCode="..."/>` on `node`, if present.
fn own_num_fmt(doc: &Document, node: NodeId) -> Option<FormatCode> {
    doc.child(node, C, "numFmt")
        .filter(|&own| {
            !doc.attribute(own, None, "sourceLinked")
                .is_some_and(f_office_drawingml::boolean)
        })
        .map(|own| {
            FormatCode(
                doc.attribute(own, None, "formatCode")
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
}

/// Reads `<c:layout>` on a per-point `<c:dLbl>` into [`PointLabelLayout`], or `None` if an
/// unsupported manual-layout mode is written.
fn read_point_layout(reader: &mut PartReader, point: NodeId) -> Option<PointLabelLayout> {
    let doc = reader.doc;
    let Some(layout) = doc.child(point, C, "layout") else {
        return Some(PointLabelLayout::Automatic);
    };
    let Some(manual) = doc.child(layout, C, "manualLayout") else {
        return Some(PointLabelLayout::Automatic);
    };
    let parsed = ManualLayout::read(reader, manual);
    let [x, y, _, _] = parsed.edges;
    match parsed.modes {
        [LayoutMode::Edge, LayoutMode::Edge] => Some(PointLabelLayout::Edge { x: x?, y: y? }),
        [LayoutMode::Factor, LayoutMode::Factor] => Some(PointLabelLayout::Offset {
            dx: x.unwrap_or(Decimal::ZERO),
            dy: y.unwrap_or(Decimal::ZERO),
        }),
        _ => None,
    }
}

/// Outcome of reading `<c:tx>` on a per-point `<c:dLbl>`.
enum RichTextRead {
    Absent,
    Lines(Vec<RichLabelParagraph>),
    Unsupported,
}

/// Reads `<c:tx>` on a per-point `<c:dLbl>`: `Absent` when missing, `Lines` for `<c:tx><c:rich>`
/// with one [`RichLabelParagraph`] per `<a:p>` (supporting `<a:r>`, `<a:br/>`, and dynamic
/// `<a:fld>` of types `VALUE`, `CATEGORYNAME`, `PERCENTAGE`, `SERIESNAME`, and a scatter
/// chart's `YVALUE` and `XVALUE`), and `Unsupported` for any other `<c:tx>` or unknown field type.
fn read_point_rich_lines(doc: &Document, point: NodeId) -> RichTextRead {
    let Some(tx) = doc.child(point, C, "tx") else {
        return RichTextRead::Absent;
    };
    let Some(rich) = doc.child(tx, C, "rich") else {
        return RichTextRead::Unsupported;
    };
    let mut lines = Vec::new();
    for para in doc.child_elements(rich).filter(|&n| doc.is(n, A, "p")) {
        let mut parts = Vec::new();
        for child in doc.child_elements(para) {
            if doc.is(child, A, "fld") {
                let part = match doc.attribute(child, None, "type") {
                    Some("VALUE" | "YVALUE") => RichLabelPart::Value,
                    Some("CATEGORYNAME" | "XVALUE") => RichLabelPart::CategoryName,
                    Some("PERCENTAGE") => RichLabelPart::Percentage,
                    Some("SERIESNAME") => RichLabelPart::SeriesName,
                    _ => return RichTextRead::Unsupported,
                };
                parts.push(part);
            } else if doc.is(child, A, "br") {
                push_rich_text(&mut parts, "\n");
            } else if doc.is(child, A, "r")
                && let Some(t) = doc.child(child, A, "t")
            {
                let text = doc.text_content(t);
                if !text.is_empty() {
                    push_rich_text(&mut parts, &text);
                }
            }
        }
        lines.push(RichLabelParagraph { parts });
    }
    if lines.iter().all(|p| p.parts.is_empty()) {
        RichTextRead::Unsupported
    } else {
        RichTextRead::Lines(lines)
    }
}

/// Appends literal text `text` to `parts`, coalescing adjacent `RichLabelPart::Text` runs.
fn push_rich_text(parts: &mut Vec<RichLabelPart>, text: &str) {
    if let Some(RichLabelPart::Text(prev)) = parts.last_mut() {
        prev.push_str(text);
    } else {
        parts.push(RichLabelPart::Text(text.to_owned()));
    }
}

/// Resolves per-point `<c:pt formatCode="...">` overrides for points drawn by series-level
/// value labels (skipping points already overridden or deleted in `overrides`).
fn resolve_point_formats(
    point_formats: Vec<(usize, FormatCode)>,
    overrides: &[(usize, PointLabelOverride)],
    active: bool,
    rules: PlotRules,
) -> Option<Vec<(usize, LabelFormat)>> {
    if !active || point_formats.is_empty() {
        return Some(Vec::new());
    }
    let mut resolved = Vec::with_capacity(point_formats.len());
    for (idx, code) in point_formats {
        if overrides.iter().any(|(i, _)| *i == idx) {
            continue;
        }
        resolved.push((idx, code.decided(rules, LabelPlace::Data)?));
    }
    Some(resolved)
}

/// Series-level `<c:dLbls>` defaults inherited by `<c:dLbl>` overrides when omitted.
struct SeriesLabelDefaults<'a> {
    format: &'a FormatCode,
    source_format: &'a FormatCode,
    point_formats: &'a [(usize, FormatCode)],
    own_format: Option<&'a FormatCode>,
    separator: Option<&'a str>,
    emphasis: Emphasis,
    turn: DataLabelTurn,
    size: Option<i64>,
    font: Option<&'a FontRef>,
    insets: Edges<Length>,
    box_look: Option<&'a DataLabelBox>,
    node: NodeId,
}

/// Reads one `<c:dLbl>` child of `<c:dLbls>`, inheriting text properties and format from the
/// series-level `dLbls` where omitted. Returns `None` if the `<c:dLbl>` uses an unsupported
/// feature (a legend key flag that it does not write, a legend key beside rich text or without a
/// part, unknown position, unsupported layout, or non-rich `c:tx`).
/// The legend key of the point's own label `point`, with a missing flag read as `missing` says,
/// or `None` when the label does not write its key flag where that reading is not known, which
/// leaves its series' labels out.
fn point_label_key(doc: &Document, point: NodeId, missing: MissingFlags) -> Option<LabelKeyMode> {
    match Flag::of(doc, point, "showLegendKey") {
        Flag::Missing if missing == MissingFlags::Unknown => None,
        flag => Some(LabelKeyMode::of(flag.reads_on(missing, false))),
    }
}

/// Resolves a per-point `<c:dLbl>` box look: replaces `<c:dLbls><c:spPr>` wholesale when
/// `<c:dLbl>` writes its own `<c:spPr>`, and inherits `fallback` when `<c:dLbl>` omits `<c:spPr>`.
fn point_box_look(
    doc: &Document,
    point: NodeId,
    fallback: Option<&DataLabelBox>,
) -> Option<DataLabelBox> {
    match doc.child(point, C, "spPr") {
        Some(sp_pr) => read_label_box(doc, sp_pr),
        None => fallback.cloned(),
    }
}

fn read_point_label(
    reader: &mut PartReader,
    point: NodeId,
    series: &SeriesLabelDefaults<'_>,
) -> Option<(usize, MarkupPointLabel)> {
    let doc = reader.doc;
    let idx = read_value(reader, point, "idx", |v| v.parse::<usize>().ok())?;
    if Flag::of(doc, point, "delete").is_on() {
        return Some((idx, MarkupPointLabel::Deleted));
    }
    // A point's own label shows a part whose flag it does not write, where the reading of
    // missing flags is not known.
    let missing = reader.missing_chart_flags();
    let shown = |name| Flag::of(doc, point, name).reads_on(missing, true);
    let bubble_size = shown("showBubbleSize");
    let legend_key = point_label_key(doc, point, missing)?;
    let position = DataLabelPosition::own(doc, point);
    if position == DataLabelPosition::Other {
        return None;
    }
    let layout = read_point_layout(reader, point)?;
    let rich_lines = match read_point_rich_lines(doc, point) {
        RichTextRead::Absent => None,
        RichTextRead::Lines(lines) => Some(lines),
        RichTextRead::Unsupported => return None,
    };
    let show_val = shown("showVal");
    let show_cat_name = shown("showCatName");
    let show_ser_name = shown("showSerName");
    let show_percent = shown("showPercent");
    let any_part = show_val || show_cat_name || show_ser_name || show_percent;
    if legend_key.is_shown() && (rich_lines.is_some() || !any_part) {
        return None;
    }
    if rich_lines.is_none() && !any_part {
        return Some((idx, MarkupPointLabel::Deleted));
    }
    let own_format = own_num_fmt(doc, point);
    let explicitly_linked = doc.child(point, C, "numFmt").is_some_and(|n| {
        doc.attribute(n, None, "sourceLinked")
            .is_some_and(f_office_drawingml::boolean)
    });
    let pt_source = series
        .point_formats
        .iter()
        .find(|(i, _)| *i == idx)
        .map_or(series.source_format, |(_, code)| code);
    let format = own_format.clone().unwrap_or_else(|| {
        if explicitly_linked || series.own_format.is_none() {
            pt_source.clone()
        } else {
            series.format.clone()
        }
    });
    let separator = doc
        .child(point, C, "separator")
        .map(|sep| doc.text_content(sep))
        .or_else(|| series.separator.map(str::to_owned));
    let body = doc
        .child(point, C, "txPr")
        .and_then(|text| doc.child(text, A, "bodyPr"));
    let turn = DataLabelTurn::of_point(doc, point, body, series.turn);
    let insets = if body.is_some() {
        body_insets(reader, body, CHART_DATA_LABEL_INSETS)
    } else {
        series.insets
    };
    let own_fill = text_fill(doc, point);
    let fill = if own_fill.value.is_some() {
        own_fill
    } else {
        text_fill(doc, series.node)
    };
    let box_look = point_box_look(doc, point, series.box_look);
    Some((
        idx,
        MarkupPointLabel::Custom(Box::new(MarkupPointSpec {
            position,
            turn,
            size: text_size(reader, point).or(series.size),
            font: text_font(doc, point).or_else(|| series.font.cloned()),
            fill: Box::new(fill),
            insets,
            format,
            source_format: pt_source.clone(),
            parts: MarkupLabelParts {
                legend_key,
                show_ser_name,
                show_cat_name,
                show_val,
                percent: if show_percent {
                    MarkupPercent::Shown
                } else {
                    MarkupPercent::Hidden
                },
                separator,
                own_format,
            },
            bubble_size,
            source_linked: explicitly_linked,
            labels_format: series.own_format.cloned(),
            emphasis: Emphasis::read(doc, point).or(series.emphasis),
            rich_lines,
            layout,
            box_look,
        })),
    ))
}

/// The data labels `labels` of a series (its own `c:dLbls`, else its group's) whose cached
/// values have the format code `source`. Supports any non-empty combination of `c:showSerName`,
/// `c:showCatName`, `c:showVal`, and `c:showPercent`, with the legend key (`c:showLegendKey`),
/// optional `<c:separator>` and per-point `<c:dLbl>` overrides when F-Office reads the position
/// ([`DataLabelPosition`]), and with the bubble size that they show; their number format code is their `c:numFmt`'s, else
/// `source` when it is linked to the source or missing. Labels that are deleted and show no
/// point are hidden.
/// Reads the display flags and separator of a series `<c:dLbls>` element, returning
/// `(parts, show_bubble, any_part)`.
fn read_series_label_parts(
    doc: &Document,
    labels: NodeId,
    missing: MissingFlags,
    own_format: Option<FormatCode>,
) -> (MarkupLabelParts, bool, bool) {
    let shown = |name| Flag::of(doc, labels, name).reads_on(missing, false);
    let show_val = shown("showVal");
    let show_cat_name = shown("showCatName");
    let show_ser_name = shown("showSerName");
    let show_percent = shown("showPercent");
    let show_bubble = shown("showBubbleSize");
    let any_part = show_val || show_cat_name || show_ser_name || show_percent;
    let parts = MarkupLabelParts {
        legend_key: LabelKeyMode::of(shown("showLegendKey")),
        show_ser_name,
        show_cat_name,
        show_val,
        percent: if show_percent {
            MarkupPercent::Shown
        } else {
            MarkupPercent::Hidden
        },
        separator: doc
            .child(labels, C, "separator")
            .map(|sep| doc.text_content(sep)),
        own_format,
    };
    (parts, show_bubble, any_part)
}

fn label_markup(
    reader: &mut PartReader,
    labels: Option<NodeId>,
    source: &FormatCode,
    point_formats: &[(usize, FormatCode)],
) -> LabelMarkup {
    let doc = reader.doc;
    let Some(labels) = labels else {
        return LabelMarkup::Hidden;
    };
    let points: Vec<NodeId> = doc
        .child_elements(labels)
        .filter(|&node| doc.is(node, C, "dLbl"))
        .collect();
    let missing = reader.missing_chart_flags();
    let show_default = shows_labels(doc, labels, missing);
    if !show_default
        && !points
            .iter()
            .any(|&point| shows_labels(doc, point, missing))
    {
        return LabelMarkup::Hidden;
    }
    let own_format = own_num_fmt(doc, labels);
    let format = own_format.clone().unwrap_or_else(|| source.clone());
    let (parts, show_bubble, any_part) = read_series_label_parts(doc, labels, missing, own_format);
    let position = DataLabelPosition::own(doc, labels);
    if show_default && (!any_part || position == DataLabelPosition::Other) {
        return LabelMarkup::Other;
    }
    let body = doc
        .child(labels, C, "txPr")
        .and_then(|text| doc.child(text, A, "bodyPr"));
    let turn = DataLabelTurn::of_body(doc, body).unwrap_or_default();
    let size = text_size(reader, labels);
    let font = text_font(doc, labels);
    let insets = body_insets(reader, body, CHART_DATA_LABEL_INSETS);
    let emphasis = Emphasis::read(doc, labels);
    let box_look = doc
        .child(labels, C, "spPr")
        .and_then(|s| read_label_box(doc, s));
    let defaults = SeriesLabelDefaults {
        format: &format,
        source_format: source,
        point_formats,
        own_format: parts.own_format.as_ref(),
        separator: parts.separator.as_deref(),
        emphasis,
        turn,
        size,
        font: font.as_ref(),
        insets,
        box_look: box_look.as_ref(),
        node: labels,
    };
    let Some(point_overrides) = points
        .into_iter()
        .map(|point| read_point_label(reader, point, &defaults))
        .collect::<Option<Vec<_>>>()
    else {
        return LabelMarkup::Other;
    };
    let linked_point_formats = if parts.own_format.is_none() {
        point_formats.to_vec()
    } else {
        Vec::new()
    };
    LabelMarkup::Values {
        show_default,
        bubble_size: show_bubble,
        position,
        turn,
        size,
        font,
        fill: Box::new(text_fill(doc, labels)),
        emphasis,
        insets: Box::new(insets),
        format,
        source_format: source.clone(),
        parts: Box::new(parts),
        point_formats: linked_point_formats,
        point_overrides,
        leader_lines: extension_leader_lines(reader, labels).map(Box::new),
        box_look: box_look.map(Box::new),
    }
}

/// Reads the visible shape box (`c:spPr`) of a `<c:dLbls>` or `<c:dLbl>` element: solid or pattern
/// fill, linear gradient fill, perimeter outline, and optional outer shadow. Returns `None` when
/// `<c:spPr>` paints neither a fill nor a border (such as `<a:noFill/><a:ln><a:noFill/></a:ln>`).
fn read_label_box(doc: &Document, sp_pr: NodeId) -> Option<DataLabelBox> {
    let (found, visible) = read_text_box(doc, sp_pr, &mut Warnings::new());
    visible.then_some(found)
}

/// Reads the visible shape box (`c:spPr`) of a title as [`read_label_box`] reads a label's. A
/// gradient that F-Office does not draw in a chart's box, such as one along a path, gives the
/// color of its first stop, with a warning.
fn read_title_box(
    doc: &Document,
    sp_pr: NodeId,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Option<DataLabelBox> {
    let (found, visible) = read_text_box(doc, sp_pr, warnings);
    let first_stop = doc.child(sp_pr, A, "gradFill").is_some() && found.gradient.is_none();
    if first_stop {
        warnings.push(DrawingMlWarning::FeatureNotSupported {
            feature: f_office_drawingml::Feature::GradientFill,
        });
    }
    (visible || first_stop).then_some(found)
}

/// Reads the shape box (`c:spPr`) of a chart's text, and whether it paints a fill or a border.
fn read_text_box(
    doc: &Document,
    sp_pr: NodeId,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> (DataLabelBox, bool) {
    let look = columns_area(ShapeLook::read(doc, (Some(sp_pr), None), warnings));
    let has_solid = doc.child(sp_pr, A, "solidFill").is_some();
    let gradient = (!has_solid)
        .then(|| {
            doc.child(sp_pr, A, "gradFill")
                .and_then(|grad| LinearGradient::read(doc, grad, warnings))
        })
        .flatten();
    let has_fill = has_solid || look.pattern().is_some() || gradient.is_some();
    let has_line = doc.child(sp_pr, A, "ln").is_some_and(|ln| {
        doc.child(ln, A, "solidFill").is_some() || doc.child(ln, A, "pattFill").is_some()
    });
    let shadow = f_office_drawingml::effect::effects(doc, sp_pr, &mut Warnings::new());
    let found = DataLabelBox {
        look,
        gradient,
        shadow,
    };
    (found, has_fill || has_line)
}

/// The leader lines that the extension of the data labels `labels` (`c:dLbls/c:extLst/c:ext`)
/// shows, which Word draws in bar, column and line charts: `None` unless its flag
/// (`c15:showLeaderLines`) is on, else the look of its `c15:leaderLines`.
fn extension_leader_lines(reader: &PartReader, labels: NodeId) -> Option<Look<LeaderLines>> {
    let doc = reader.doc;
    let extensions = doc.child(labels, C, "extLst")?;
    doc.child_elements(extensions)
        .filter(|&extension| doc.is(extension, C, "ext"))
        .find_map(|extension| {
            let flag = doc.child(extension, C15, "showLeaderLines")?;
            doc.attribute(flag, None, "val")
                .is_none_or(f_office_drawingml::boolean)
                .then(|| pie::leader_look(reader, doc.child(extension, C15, "leaderLines")))
        })
}

/// `Ok` when each condition holds, else the reason of the first that does not.
fn meets<const N: usize>(conditions: [(bool, ChartReason); N]) -> Result<(), ChartReason> {
    conditions
        .into_iter()
        .find(|&(holds, _)| !holds)
        .map_or(Ok(()), |(_, reason)| Err(reason))
}

/// Where the plot area of a drawn chart stands (`c:layout` of `c:plotArea`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotPlace {
    /// Where the application puts it: the part gives no manual layout.
    Automatic,
    /// The box of a manual layout in the edge mode.
    Manual(PlotLayout),
    /// A manual layout in another mode, or one without its whole box.
    Other,
}

/// A number format code as a chart part writes it: the `formatCode` of a `c:numFmt`, or the
/// `c:formatCode` of a series' cache (`c:numCache`), which a format linked to the source takes.
/// The reader's plot rules decide the label format that it gives ([`PlotRules::label_format`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct FormatCode(String);

impl FormatCode {
    /// The code `General`, of a cache that writes none.
    fn general() -> Self {
        Self("General".to_owned())
    }

    /// Whether the code is `General`, whose case does not count.
    fn is_general(&self) -> bool {
        self.0.trim().eq_ignore_ascii_case("General")
    }

    /// The label format that the code gives under `rules` to a label at `place`, or `None`
    /// for a format that the target does not write.
    fn decided(&self, rules: PlotRules, place: LabelPlace) -> Option<LabelFormat> {
        rules.label_format(&self.0, place)
    }
}

/// Where the legend of a drawn chart stands (`c:legendPos`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendPlace {
    /// Below the plot area (`b`).
    Bottom,
    /// Above the plot area (`t`).
    Top,
    /// At the left (`l`).
    Left,
    /// At the right (`r`).
    Right,
    /// At the top right corner (`tr`).
    TopRight,
}

/// The manual layout of a plot area in the edge mode (ECMA-376 Part 1, 21.2.2.95).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotLayout {
    /// Whether the box is the plot area itself (`inner`), or the plot area with its tick
    /// labels (`outer`, the default).
    pub inner: bool,
    /// The box.
    pub edges: LayoutBox,
}

/// The box of a manual layout in the edge mode (ECMA-376 Part 1, 21.2.2.95), as parts of the
/// chart's width and height from the chart's top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutBox {
    /// The box's left edge, as a part of the chart's width (`c:x`).
    pub x: Decimal,
    /// The box's top edge, as a part of the chart's height (`c:y`).
    pub y: Decimal,
    /// The box's width, as a part of the chart's width (`c:w`).
    pub w: Decimal,
    /// The box's height, as a part of the chart's height (`c:h`).
    pub h: Decimal,
}

/// The box that a drawn chart's legend stands in (`c:layout` of `c:legend`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendBox {
    /// The application's box at the legend's place: the part gives no manual layout.
    Automatic,
    /// The box of a manual layout in the edge mode.
    Manual(LayoutBox),
    /// A manual layout in another mode, or one without its whole box.
    Other,
}

/// What a value axis sets of its scale (`c:scaling`, `c:majorUnit`, and `c:minorUnit`), each
/// `None` when the application chooses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetScale {
    /// The lowest value (`c:min`).
    pub min: Option<Decimal>,
    /// The highest value (`c:max`).
    pub max: Option<Decimal>,
    /// The step between two major gridlines (`c:majorUnit`), above zero.
    pub major_unit: Option<Decimal>,
    /// The step between two minor gridlines (`c:minorUnit`), above zero.
    pub minor_unit: Option<Decimal>,
}

impl SetScale {
    /// The same scale in the display units `unit`: each set value divided by it, or `None` when
    /// a quotient leaves the range of a [`Decimal`].
    fn divided_by(self, unit: Decimal) -> Option<Self> {
        let divided = |value: Option<Decimal>| match value {
            Some(value) => value.divided_by(unit).map(Some),
            None => Some(None),
        };
        Some(Self {
            min: divided(self.min)?,
            max: divided(self.max)?,
            major_unit: divided(self.major_unit)?,
            minor_unit: divided(self.minor_unit)?,
        })
    }
}

/// The display units of a value axis (`c:dispUnits`): the unit that the values of the series on
/// the axis are divided by, for its scale, its labels and the data labels, and whether the axis
/// shows the unit's label (`c:dispUnitsLbl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DisplayUnits {
    /// The unit, above zero: the power of ten of a built-in unit (`c:builtInUnit`), or a unit of
    /// the axis' own (`c:custUnit`).
    pub unit: Decimal,
    /// Whether the axis shows the unit's label (`c:dispUnitsLbl`).
    pub label: bool,
}

impl DisplayUnits {
    /// Reads the display units of the value axis `axis` (`c:dispUnits`), with the title of their
    /// label (`c:dispUnitsLbl`) when the axis shows one, whose text without its own (`c:tx`) is
    /// the unit's automatic name: `None` without them, and when its unit does not read or is not
    /// above zero, which counts as missing with a warning. A built-in unit without a value is
    /// thousands, the schema's default.
    fn read(reader: &mut PartReader, axis: NodeId) -> Option<(Self, Option<OwnTitle>)> {
        let doc = reader.doc;
        let units = doc.child(axis, C, "dispUnits")?;
        let (unit, name) = if doc.child(units, C, "custUnit").is_some() {
            let unit = read_value(reader, units, "custUnit", |text| {
                Decimal::parse(text).filter(|unit| unit.is_positive())
            })?;
            (unit, custom_unit_name(unit))
        } else {
            let built_in = doc.child(units, C, "builtInUnit")?;
            let (text, name) = if doc.attribute(built_in, None, "val").is_some() {
                val_case(reader, units, "builtInUnit", BUILT_IN_UNITS)?
            } else {
                THOUSANDS
            };
            (Decimal::parse(text)?, Some(name.to_owned()))
        };
        let label = doc.child(units, C, "dispUnitsLbl");
        let title = label.map(|label| {
            let placeholder = name.map_or(OwnText::Undrawn, |name| OwnText::Lines(vec![name]));
            OwnTitle {
                turn: TitleTurn::of_unit_label(doc, label),
                ..shown_title(reader, label, placeholder)
            }
        });
        let units = Self {
            unit,
            label: label.is_some(),
        };
        Some((units, title))
    }
}

/// The automatic name of the custom unit `unit` in a unit label: `x` and the unit as a whole
/// number, or `None` for a unit that is not whole or whose digits do not fit in 64 bits.
fn custom_unit_name(unit: Decimal) -> Option<String> {
    let unit = unit.normalized();
    let exponent = u32::try_from(unit.exponent).ok()?;
    let whole = unit.digits.checked_mul(TENTHS.checked_pow(exponent)?)?;
    Some(format!("x {whole}"))
}

/// The unit `thousands` of `ST_BuiltInUnit`, the default of `c:builtInUnit`, with its automatic
/// name, as in [`BUILT_IN_UNITS`].
const THOUSANDS: (&str, &str) = ("1E3", "Thousands");

/// `ST_BuiltInUnit` (ECMA-376 Part 1, 21.2.3.6): the number that each built-in unit divides the
/// values by, as decimal text, and the automatic name of the unit that its label shows.
const BUILT_IN_UNITS: &Values<(&str, &str)> = &Values::new(&[
    own("hundreds", ("1E2", "Hundreds")),
    own("thousands", THOUSANDS),
    own("tenThousands", ("1E4", "x 10000")),
    own("hundredThousands", ("1E5", "x 100000")),
    own("millions", ("1E6", "Millions")),
    own("tenMillions", ("1E7", "x 10000000")),
    own("hundredMillions", ("1E8", "x 100000000")),
    own("billions", ("1E9", "Billions")),
    own("trillions", ("1E12", "Trillions")),
]);

/// The title of a chart (`c:title`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title {
    /// The number of its lines: of its paragraphs, or one for an automatic title.
    pub lines: usize,
    /// Its size, in half-points.
    pub size: i64,
    /// Exact font size when finer than half-points (e.g. `1.2 * S` from `c:chartSpace/c:txPr`).
    pub exact_size: Option<Length>,
    /// The font of its face: the first that its places name, or else the chart text's.
    pub font: FontRef,
    /// Its text, where the target draws it ([`PlotRules::draws_title_text`]).
    pub text: Option<TitleText>,
    /// The top left corner of its manual layout, or `None` at the automatic place.
    pub corner: Option<LayoutCorner>,
    /// Whether `<c:overlay val="1"/>` (or omitted `<c:overlay>` under `MissingFlags::On`) lays
    /// the title over the plot area without reserving top plot or legend room.
    pub overlay: bool,
}

/// Resolves a title or run font size from an optional exact [`Length`] override or half-points.
#[must_use]
pub(crate) fn title_size_length(size: i64, exact_size: Option<Length>) -> Length {
    exact_size.unwrap_or_else(|| Length::from_half_points(size).unwrap_or(Length::ZERO))
}

impl Title {
    /// The title's drawn font size as a [`Length`].
    #[must_use]
    pub fn size_length(&self) -> Length {
        title_size_length(self.size, self.exact_size)
    }
}

/// The top left corner that a manual layout in the edge mode gives without a size (ECMA-376
/// Part 1, 21.2.2.95), as parts of the chart's width and height from the chart's top left
/// corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutCorner {
    /// The left, as a part of the chart's width (`c:x`).
    pub x: Decimal,
    /// The top, as a part of the chart's height (`c:y`).
    pub y: Decimal,
}

/// The text of a chart's own title or axis title that F-Office draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleText {
    /// The plain text of each line: of each paragraph, or the cached text of a reference.
    pub lines: Vec<String>,
    /// The font of its face (first run / title default).
    pub font: FontRef,
    /// Whether its default face is bold.
    pub bold: bool,
    /// Whether its default face is italic.
    pub italic: bool,
    /// Its default fill, or `None` when it sets none.
    pub fill: Option<DrawColor>,
    /// The smallest size at which its characters are kerned, in half-points: the `kern` of the
    /// first of its places that writes one, else of the chart's text, else 12 pt; 0 kerns no
    /// size.
    pub kern: i64,
    /// Per-line styled runs when runs differ in size, bold, italic, font, or fill (`None` when
    /// all runs share the uniform properties above and the title's `size`).
    pub(crate) styled_lines: Option<Vec<TitleParagraph>>,
    /// What its first place that says so writes of its complex script text.
    pub(crate) complex: ComplexText,
    /// The fill and the outline of the box around its lines (`c:spPr` of the title).
    pub(crate) box_look: Option<Box<DataLabelBox>>,
}

/// What the text properties of a chart element's text write of its complex script text: the
/// face that they name for it (`a:cs`) and the language of the run (`lang` of `a:rPr`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComplexText {
    /// The face that the properties name for complex script text, or `None`.
    pub(crate) font: Option<FontRef>,
    /// The language of the run, or `None` for text without a run, such as a cached text.
    pub(crate) lang: Option<String>,
}

/// One paragraph (or newline-split line) of a mixed-format chart or axis title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitleParagraph {
    /// The styled runs of the line (empty for a blank paragraph).
    pub(crate) runs: Vec<TitleRun>,
    /// The paragraph's resolved default size in half-points, used for blank lines.
    pub(crate) default_size: i64,
    /// Exact default size when finer than half-points (`1.2 * S`).
    pub(crate) default_exact_size: Option<Length>,
}

/// One styled run inside a [`TitleParagraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitleRun {
    /// The text of the run (containing no `\n`).
    pub(crate) text: String,
    /// The run's resolved size in half-points.
    pub(crate) size: i64,
    /// Exact font size when finer than half-points (`1.2 * S`).
    pub(crate) exact_size: Option<Length>,
    /// The run's resolved font.
    pub(crate) font: FontRef,
    /// What the run writes of its complex script text, its own or else its paragraph's.
    pub(crate) complex: ComplexText,
    /// Whether the run is bold.
    pub(crate) bold: bool,
    /// Whether the run is italic.
    pub(crate) italic: bool,
    /// The run's fill, or `None` when it sets none.
    pub(crate) fill: Option<DrawColor>,
    /// The smallest size at which the run's characters are kerned, in half-points; 0 kerns no
    /// size.
    pub(crate) kern: i64,
}

/// The outer shadows that a series' shapes cast (`a:outerShdw` of the effect list of its
/// `c:spPr`, and of its points' `c:dPt/c:spPr`), when they are not skewed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesShadows {
    /// The series' own shadow.
    pub series: Option<OuterShadow>,
    /// The shadow of each point whose properties write an effect list, by the point's index:
    /// its own, or `None` for a list without one.
    pub points: Vec<(usize, Option<OuterShadow>)>,
}

impl SeriesShadows {
    /// The shadows of a series whose own shadow is `series` and whose points set `points`, or
    /// `None` when they cast none.
    fn of(series: Option<OuterShadow>, points: &[pie::PointFill]) -> Option<Self> {
        let points: Vec<(usize, Option<OuterShadow>)> = points
            .iter()
            .filter_map(pie::PointFill::own_shadow)
            .collect();
        (series.is_some() || points.iter().any(|(_, own)| own.is_some()))
            .then_some(Self { series, points })
    }

    /// The shadow of the point `index`: its own where its properties write an effect list, else
    /// the series'.
    #[must_use]
    pub fn of_point(&self, index: usize) -> Option<&OuterShadow> {
        match self.points.iter().find(|(at, _)| *at == index) {
            Some((_, own)) => own.as_ref(),
            None => self.series.as_ref(),
        }
    }
}

/// The shadows `shadows` of each series of a chart, those of a series that casts none empty, or
/// an empty list when none casts one.
fn series_shadows(shadows: Vec<Option<SeriesShadows>>) -> Vec<SeriesShadows> {
    if shadows.iter().all(Option::is_none) {
        return Vec::new();
    }
    shadows.into_iter().map(Option::unwrap_or_default).collect()
}

/// A series of a column or line chart (`c:ser`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    /// The fill of its bars and of its legend key, or the color of its line.
    pub fill: SeriesFill,
    /// Its values, one for each category, `None` at a blank point that draws nothing.
    pub values: Vec<Option<Decimal>>,
    /// Its name (`c:tx`), which the legend shows, when the part caches one.
    pub name: Option<String>,
    /// What its data labels show.
    pub labels: SeriesLabels,
}

impl Series {
    /// Divides each value of the series by the display unit `unit` of its axis, where the axis
    /// has one, or gives `None` when a quotient leaves the range of a [`Decimal`].
    fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        let Some(unit) = unit else {
            return Some(());
        };
        for value in self.values.iter_mut().flatten() {
            *value = value.divided_by(unit)?;
        }
        Some(())
    }
}

/// One bar point's resolved fill inside [`SeriesFill::BarPoints`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarPointFill {
    /// A solid color fill.
    Color(DrawColor),
    /// A preset pattern fill.
    Pattern(PatternFill),
    /// Transparent / no fill (`a:noFill`).
    None,
}

/// The paint of a drawn series ([`Series`]): the fill of its bars and of its legend key, or the
/// color of its line.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SeriesFill {
    /// A color: the solid fill of its bars (`a:solidFill` of its `c:spPr`) or of its line
    /// (`a:solidFill` of the `a:ln` of its `c:spPr`), or its chart style's color.
    Color(DrawColor),
    /// A gradient fill of its bars (`a:gradFill` of its `c:spPr`) that F-Office paints.
    Gradient(LinearGradient),
    /// A preset pattern fill of its bars (`a:pattFill` of its `c:spPr`).
    Pattern(PatternFill),
    /// No fill (`a:noFill`): bars/lines draw no filled shape while keeping stack/cluster slots
    /// and legend text without a swatch.
    None,
    /// Per-category solid fills of a single-series bar/column or doughnut ring whose colors vary
    /// by point (listing category names in a single-series bar chart's legend).
    Points(Vec<DrawColor>),
    /// Per-point solid/pattern/noFill overrides on a bar/column series, keeping the series `base`
    /// fill for its legend swatch (or listing categories when `vary_legend` is set).
    BarPoints {
        /// The series' base fill for its legend swatch.
        base: Box<BarPointFill>,
        /// The resolved fill of each category's bar.
        points: Vec<BarPointFill>,
        /// Whether a single-series bar chart lists categories in its legend using `points`.
        vary_legend: bool,
    },
}

impl SeriesFill {
    /// Its color, or `None` for a gradient, pattern, no fill, or per-point fills.
    #[must_use]
    pub fn color(&self) -> Option<&DrawColor> {
        match self {
            Self::Color(color) => Some(color),
            Self::Gradient(_)
            | Self::Pattern(_)
            | Self::None
            | Self::Points(_)
            | Self::BarPoints { .. } => None,
        }
    }
}

/// The data labels of a series of a drawn chart: its own `c:dLbls`, else its chart group's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeriesLabels {
    /// No data labels.
    Hidden,
    /// Its values alone, at the default position or the outer end of its bars
    /// (`c:dLblPos val="outEnd"`), in General: the form that F-Office draws where the target's
    /// quirk `ChartDataLabels` says so.
    Values(Box<DataLabelText>),
    /// Data labels in another form, which F-Office does not draw: other parts of a label's text,
    /// a label of one point (`c:dLbl`), another position or number format, or a legend key.
    Other,
}

/// Whether a drawn data label shows its point's legend key left of its text
/// (`c:showLegendKey`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelKeyMode {
    /// No key.
    #[default]
    Hidden,
    /// The key, in the point's fill.
    Shown,
}

impl LabelKeyMode {
    /// The mode of a key that is shown where `shown` says so.
    #[must_use]
    pub const fn of(shown: bool) -> Self {
        if shown { Self::Shown } else { Self::Hidden }
    }

    /// Whether the label shows the key.
    #[must_use]
    pub const fn is_shown(self) -> bool {
        matches!(self, Self::Shown)
    }

    /// Whether `rules` draw a label with this key for a series whose kind draws square keys
    /// where `square_keys` says so ([`PlotRules::draws_label_keys`]); a label without a key is
    /// drawn.
    const fn drawn(self, square_keys: bool, rules: PlotRules) -> bool {
        match self {
            Self::Hidden => true,
            Self::Shown => rules.draws_label_keys(square_keys),
        }
    }
}

/// How a pie or doughnut data label formats its share percentage (`c:showPercent`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PercentMode {
    /// Percentage is not displayed.
    #[default]
    Hidden,
    /// Integer `0%`: whole percents that Word moves toward a sum of 100 in double precision.
    Integer,
    /// Explicit decimal percentage format (such as `0.0%`), rounded independently per slice.
    Format(LabelFormat),
}

impl PercentMode {
    /// Whether the label includes a percentage part.
    #[must_use]
    pub const fn is_shown(&self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

/// Which text parts and separator a series' drawn data labels display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelParts {
    /// Whether to show the legend key left of the text (`c:showLegendKey`).
    pub legend_key: LabelKeyMode,
    /// Whether to include the series name (`c:showSerName`).
    pub show_ser_name: bool,
    /// Whether to include the category name (`c:showCatName`).
    pub show_cat_name: bool,
    /// Whether to include the formatted point value (`c:showVal`).
    pub show_val: bool,
    /// Whether and how to include the point's share percentage (`c:showPercent`, pies/doughnuts).
    pub percent: PercentMode,
    /// Explicit `<c:separator>` text, or `None` when omitted (Word defaults to `"\n"` when
    /// `percent` is shown, else `", "`).
    pub separator: Option<String>,
}

impl Default for DataLabelParts {
    fn default() -> Self {
        Self {
            legend_key: LabelKeyMode::Hidden,
            show_ser_name: false,
            show_cat_name: false,
            show_val: true,
            percent: PercentMode::Hidden,
            separator: None,
        }
    }
}

impl DataLabelParts {
    /// Whether the label shows only the formatted value (`c:showVal` alone).
    #[must_use]
    pub const fn is_value_only(&self) -> bool {
        self.show_val && !self.show_ser_name && !self.show_cat_name && !self.percent.is_shown()
    }

    /// The separator placed between consecutive displayed parts.
    #[must_use]
    pub fn effective_separator(&self) -> &str {
        self.separator
            .as_deref()
            .unwrap_or(if self.percent.is_shown() { "\n" } else { ", " })
    }
}

/// Manual placement of one point's data label (`c:dLbl/c:layout/c:manualLayout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointLabelLayout {
    /// Automatic placement from the label's position.
    #[default]
    Automatic,
    /// Relative shift `(dx, dy)` in fractions of the chart frame's width and height
    /// (`xMode`/`yMode` omitted or `factor`).
    Offset {
        /// Horizontal shift fraction of the chart frame's width (`c:x`).
        dx: Decimal,
        /// Vertical shift fraction of the chart frame's height (`c:y`).
        dy: Decimal,
    },
    /// Absolute top-left `(x, y)` in fractions of the chart frame's width and height
    /// (`xMode="edge"` and `yMode="edge"`).
    Edge {
        /// Left edge fraction of the chart frame's width (`c:x`).
        x: Decimal,
        /// Top edge fraction of the chart frame's height (`c:y`).
        y: Decimal,
    },
}

/// Per-point override of a series' data labels (`c:dLbl` inside `c:dLbls`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointLabelOverride {
    /// `<c:delete val="1"/>` — hides this point's label.
    Deleted,
    /// Custom settings for this point.
    Custom(Box<PointLabelSpec>),
}

/// One piece of a per-point custom rich-text data label (`c:dLbl/c:tx/c:rich`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RichLabelPart {
    /// Literal run text (`a:r/a:t` or `a:br`).
    Text(String),
    /// Dynamic `<a:fld type="VALUE"/>` or `"YVALUE"` — point value in its effective number format.
    Value,
    /// Dynamic `<a:fld type="CATEGORYNAME"/>` or `"XVALUE"` — point category name (or 1-based
    /// index), or its x value in a scatter chart.
    CategoryName,
    /// Dynamic `<a:fld type="PERCENTAGE"/>` — pie/doughnut slice percentage.
    Percentage,
    /// Dynamic `<a:fld type="SERIESNAME"/>` — series name.
    SeriesName,
}

/// One `<a:p>` paragraph of a per-point rich-text data label; an empty `parts` vector still
/// occupies one line height in Word's vertical centering without emitting glyphs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichLabelParagraph {
    /// Text runs and dynamic field references in paragraph order.
    pub parts: Vec<RichLabelPart>,
}

impl RichLabelParagraph {
    /// A single literal-text paragraph, for tests.
    #[cfg(test)]
    pub(crate) fn literal(text: impl Into<String>) -> Self {
        Self {
            parts: vec![RichLabelPart::Text(text.into())],
        }
    }
}

/// Resolved settings for one point's `<c:dLbl>` override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointLabelSpec {
    /// Text look, position, format, and parts for this point.
    pub label: DataLabelText,
    /// Optional custom rich-text paragraphs (`c:tx/c:rich`), one entry per `<a:p>`.
    pub rich_lines: Option<Vec<RichLabelParagraph>>,
    /// Manual offset or edge placement from `c:layout/c:manualLayout`.
    pub layout: PointLabelLayout,
}

/// Quarter-turn orientation of a data label's text (`rot` or `vert` of `<c:txPr><a:bodyPr>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataLabelTurn {
    /// Upright horizontal text (default, `rot="0"`, or `vert="horz"`).
    #[default]
    None,
    /// Turned 90 degrees counterclockwise (`rot="-5400000"` or `vert="vert270"`), reading upward.
    Upward,
    /// Turned 90 degrees clockwise (`rot="5400000"` or `vert="vert"`), reading downward.
    Downward,
}

impl DataLabelTurn {
    /// Reads the quarter-turn orientation of a data label text body `body` (`<a:bodyPr>`),
    /// returning `None` when `body` is absent or sets neither `vert` nor a recognized `rot`.
    fn of_body(doc: &Document, body: Option<NodeId>) -> Option<Self> {
        let body = body?;
        match doc.attribute(body, None, "vert") {
            Some("vert270") => return Some(Self::Upward),
            Some("vert") => return Some(Self::Downward),
            Some("horz") | None => {}
            Some(_) => return Some(Self::None),
        }
        match doc
            .attribute(body, None, "rot")
            .and_then(f_office_drawingml::integer)
        {
            Some(TITLE_UPWARD_TURN) => Some(Self::Upward),
            Some(TITLE_DOWNWARD_TURN) => Some(Self::Downward),
            Some(0) => Some(Self::None),
            Some(_) | None => None,
        }
    }

    /// Reads a per-point `<c:dLbl>` turn from its `<c:txPr><a:bodyPr>` or `<c:tx><c:rich><a:bodyPr>`,
    /// falling back to `fallback` when neither sets a turn.
    fn of_point(doc: &Document, point: NodeId, body: Option<NodeId>, fallback: Self) -> Self {
        let rich_body = doc
            .child(point, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"))
            .and_then(|rich| doc.child(rich, A, "bodyPr"));
        Self::of_body(doc, body)
            .or_else(|| Self::of_body(doc, rich_body))
            .unwrap_or(fallback)
    }
}

/// The shape box (`c:spPr`) painted behind a chart data label (`c:dLbls` or per-point `c:dLbl`):
/// solid or preset pattern fill and perimeter outline (`look`), optional linear gradient fill
/// (`gradient`), and optional outer shadow (`shadow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelBox {
    /// Solid or preset pattern fill and perimeter border from `<c:spPr>`.
    pub look: ShapeLook,
    /// Optional linear gradient fill (`<a:gradFill>`) when `<c:spPr>` has no solid fill.
    pub gradient: Option<LinearGradient>,
    /// Optional outer shadow (`<a:effectLst><a:outerShdw>`) cast by the label's box.
    pub shadow: Option<OuterShadow>,
}

/// What the data labels that show a series' values set of their text: their own `a:defRPr`, else
/// the chart text's ([`ChartText`]), the insets of their text box, their leader lines, and their
/// shape box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelText {
    /// Where the labels stand (`c:dLblPos`).
    pub position: DataLabelPosition,
    /// Quarter-turn orientation (`rot` or `vert` of `<c:txPr><a:bodyPr>`).
    pub turn: DataLabelTurn,
    /// The size, in half-points.
    pub size: i64,
    /// The font.
    pub font: FontRef,
    /// Whether their text is bold: `b` of their own `a:defRPr`, else of the chart text's.
    pub bold: bool,
    /// Whether their text is italic: `i` of their own `a:defRPr`.
    pub italic: bool,
    /// The fill of their text, or `None` for the automatic color.
    pub fill: Option<DrawColor>,
    /// The insets of each label's text box (`a:bodyPr` of their `c:txPr`), each missing one
    /// Word's own (`params::CHART_DATA_LABEL_INSETS`).
    pub insets: Edges<Length>,
    /// The label format in which they write their values: their own `c:numFmt`, else that of
    /// the series' cache.
    pub format: LabelFormat,
    /// Sparse per-point `<c:pt formatCode="...">` overrides for source-linked series value labels.
    pub point_formats: Vec<(usize, LabelFormat)>,
    /// Which text parts and separator to display.
    pub parts: DataLabelParts,
    /// Whether points without an entry in `point_overrides` draw the series-level label.
    pub show_default: bool,
    /// Sparse per-point `<c:dLbl>` overrides indexed by point index (`c:idx`).
    pub point_overrides: Vec<(usize, PointLabelOverride)>,
    /// The leader lines that their extension shows (`c15:showLeaderLines`), which join each label
    /// that a manual layout moves to its point in a bar, column or line chart; `None` in a
    /// point's own label, which takes its series'.
    pub leader_lines: Option<LeaderLines>,
    /// Optional visible shape box (`c:spPr`: fill, border, outer shadow) painted behind each label.
    pub box_look: Option<Box<DataLabelBox>>,
}

impl DataLabelText {
    /// Returns the effective value format for point `index` (per-point `<c:pt formatCode>` when
    /// source-linked and present, else the series-level `self.format`).
    #[must_use]
    pub(crate) fn format_for(&self, index: usize) -> &LabelFormat {
        self.point_formats
            .iter()
            .find(|(idx, _)| *idx == index)
            .map_or(&self.format, |(_, format)| format)
    }
}

/// A number as Word writes it in a cache (`c:v`): `digits` × 10^`exponent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal {
    /// The digits, with the sign.
    pub digits: i64,
    /// The power of ten that they are multiplied by.
    pub exponent: i32,
}

impl Decimal {
    /// The number zero.
    pub(crate) const ZERO: Self = Self {
        digits: 0,
        exponent: 0,
    };

    /// Reads a number such as `4.3`, `-12` or `1.5E-3`. Digits that do not fit in 64 bits
    /// are left out, so very long numbers lose their last digits. A number whose digits carry
    /// a power of ten beyond [`CHART_EXPONENT_LIMIT`] gives `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (mantissa, exponent) = match text.split_once(['E', 'e']) {
            Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().ok()?),
            None => (text, 0),
        };
        let negative = mantissa.starts_with('-');
        let mantissa = mantissa.trim_start_matches(['-', '+']);
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        let exponent = exponent.checked_sub(i32::try_from(fraction.len()).ok()?)?;
        let (digits, exponent) = digits_of(whole.chars().chain(fraction.chars()), exponent)?;
        if !(-CHART_EXPONENT_LIMIT..=CHART_EXPONENT_LIMIT).contains(&i64::from(exponent)) {
            return None;
        }
        let digits = if negative { -digits } else { digits };
        Some(Self { digits, exponent }.normalized())
    }

    /// The same number without trailing zeros in its digits.
    #[must_use]
    pub fn normalized(self) -> Self {
        let mut out = self;
        while out.digits != 0 && out.digits % TENTHS == 0 {
            out.digits /= TENTHS;
            out.exponent += 1;
        }
        if out.digits == 0 {
            out.exponent = 0;
        }
        out
    }

    /// Whether the number is above zero.
    #[must_use]
    pub const fn is_positive(self) -> bool {
        self.digits > 0
    }

    /// The number divided by `unit`, which is above zero: exact when `unit` is a power of ten,
    /// else to [`CHART_QUOTIENT_DIGITS`] significant digits, rounded half away from zero; `None`
    /// for a `unit` that is not above zero, and when the quotient's power of ten leaves
    /// [`CHART_EXPONENT_LIMIT`].
    #[must_use]
    pub(crate) fn divided_by(self, unit: Self) -> Option<Self> {
        let unit = unit.normalized();
        if !unit.is_positive() {
            return None;
        }
        let (digits, shift) = if unit.digits == 1 {
            (self.digits, 0)
        } else {
            let numerator = i128::from(self.digits);
            let denominator = i128::from(unit.digits);
            let count = |value: i128| {
                value
                    .unsigned_abs()
                    .checked_ilog10()
                    .map_or(1, |log| log + 1)
            };
            let shift =
                (CHART_QUOTIENT_DIGITS + count(denominator)).saturating_sub(count(numerator));
            let scaled = numerator.checked_mul(i128::from(TENTHS).checked_pow(shift)?)?;
            let half = denominator * scaled.signum();
            let quotient = (2 * scaled + half) / (2 * denominator);
            (i64::try_from(quotient).ok()?, i64::from(shift))
        };
        let exponent = i64::from(self.exponent) - i64::from(unit.exponent) - shift;
        if !(-CHART_EXPONENT_LIMIT..=CHART_EXPONENT_LIMIT).contains(&exponent) {
            return None;
        }
        Some(
            Self {
                digits,
                exponent: i32::try_from(exponent).ok()?,
            }
            .normalized(),
        )
    }
}

/// The decimal digits `chars` as a number, with `exponent` raised by one for each digit that
/// does not fit in 64 bits, or `None` for a character that is not a digit.
fn digits_of(chars: impl Iterator<Item = char>, mut exponent: i32) -> Option<(i64, i32)> {
    let radix = u32::try_from(TENTHS).ok()?;
    let mut digits: i64 = 0;
    for ch in chars {
        let digit = i64::from(ch.to_digit(radix)?);
        match digits
            .checked_mul(TENTHS)
            .and_then(|d| d.checked_add(digit))
        {
            Some(next) => digits = next,
            None => exponent = exponent.checked_add(1)?,
        }
    }
    Some((digits, exponent))
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let low = self.exponent.min(other.exponent);
        let wide = |d: Self| {
            let shift = u32::try_from(d.exponent - low).unwrap_or(u32::MAX);
            i128::from(d.digits).saturating_mul(i128::from(TENTHS).saturating_pow(shift))
        };
        wide(*self).cmp(&wide(*other))
    }
}

/// The chart that a drawing's `a:graphicData` holds (`c:chart`), before its part is read.
#[must_use]
pub fn reference(doc: &Document, graphic_data: NodeId) -> Option<Chart> {
    let chart = doc.child(graphic_data, C, "chart")?;
    Some(Chart {
        id: doc.attribute(chart, Some(R), "id")?.to_owned(),
        columns: None,
        shapes: Vec::new(),
    })
}

/// Gives each chart of the blocks, also inside tables, text boxes and groups, its part and the
/// shapes over it, from `find`, which reads the chart part that a relationship ID names for a
/// frame of a width and a height. A chart that F-Office does not draw keeps no columns, and
/// keeps the shapes over it.
pub fn attach_charts(blocks: &mut [Block], find: &mut dyn FnMut(&str, (Length, Length)) -> Found) {
    visit_drawings(blocks, &mut |drawing| {
        if let DrawingMut::Floating(floating) = drawing {
            attach(floating, find);
        }
    });
}

fn attach(floating: &mut Floating, find: &mut dyn FnMut(&str, (Length, Length)) -> Found) {
    let frame = (floating.width, floating.height);
    let Some(chart) = floating.chart.as_mut() else {
        return;
    };
    let found = find(&chart.id, frame);
    chart.shapes = found.shapes;
    let Some(columns) = found.part else {
        return;
    };
    // The chart area's fill and line frame the chart.
    floating.look = Some(columns_area(columns.area.clone()));
    chart.columns = Some(Box::new(columns.columns));
}

/// What a chart part gives the chart of a drawing: the chart when F-Office draws its kind, and
/// the shapes over the chart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The chart, or `None` when F-Office does not draw its kind or the part does not read.
    pub part: Option<Part>,
    /// The shapes over the chart, each with its offset from the top left corner of the frame.
    pub shapes: Parts,
}

/// A chart part's clustered column chart with the fill and line of its chart area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The chart area's fill and line (`c:spPr` of `c:chartSpace`).
    pub area: ShapeLook,
    /// The chart.
    pub columns: Columns,
}

/// The chart area as a rectangle.
fn columns_area(mut look: ShapeLook) -> ShapeLook {
    look.geometry = Geometry::Rect;
    look
}

/// Reads a chart part (`c:chartSpace`) into its [`ChartModel`], and gives the part that
/// F-Office draws of it ([`Part::of`], or [`pie::part`] for a pie) when the target's plot rules `rules` draw its columns
/// ([`PlotRules::rule`]), or why F-Office does not draw the chart. The looks of a chart that
/// F-Office draws warn, and a value that does not read warns in every chart that has a model.
pub(crate) fn read(
    reader: &mut PartReader,
    space: NodeId,
    rules: PlotRules,
) -> Result<Part, ChartReason> {
    let mut model = ChartModel::read(reader, space)?;
    model.title = model.title.decided(rules);
    let drawn = match model.groups.as_slice() {
        [Group::Pie(_)] => pie::part(model, rules)?,
        [Group::Doughnut(_)] => pie::doughnut_part(model, rules)?,
        _ => Part::of(model, rules)?,
    };
    rules.rule(&drawn.value.columns)?;
    reader
        .drawing_warnings()
        .extend(drawn.warnings, std::convert::identity);
    Ok(drawn.value)
}

/// A look of a chart, such as a fill or a line, with the warnings of its reading, which count
/// only when F-Office draws the look.
type Look<T> = Warned<T, DrawingMlWarning>;

/// The model of a chart part (`c:chartSpace`, ECMA-376 Part 1, 21.2) whose plot area holds
/// only bar and line groups, as the part writes it, before F-Office decides what it draws:
/// its groups, axes, legend, title and chart area.
struct ChartModel {
    /// The chart groups of the plot area, in their order.
    groups: Vec<Group>,
    /// The axes of the plot area, in their order.
    axes: Vec<Axis>,
    /// The legend (`c:legend`).
    legend: Option<Legend>,
    /// The title, as [`title`] reads it.
    title: TitleState,
    /// The manual layout of the plot area (`c:manualLayout` of its `c:layout`).
    plot_layout: Option<ManualLayout>,
    /// Data table (`c:dTable`), when present in the plot area.
    data_table: Option<DataTableMarkup>,
    /// How the chart shows the blank points of its series.
    blanks: BlankPoints,
    /// The chart area's fill and line (`c:spPr` of `c:chartSpace`).
    area: ElementLook,
    /// Optional plot area fill and border (`c:spPr` of `c:plotArea`).
    plot_area_look: Option<ShapeLook>,
    /// Normalized Office chart style (`1..=48`, with omitted style defaulting to `2` and
    /// Office 2010 `c14:style` `101..=148` mapped by subtracting 100) plus whether the part
    /// writes only a non-2 Office 2007 `c:style` without `c14:style` (`legacy_lines`), in which
    /// case Word draws bare axes and gridlines in untinted `dk1` (`#000000`) rather than tinted
    /// `CHART_STYLE_LINE_TINT` (`#868686`). `None` if malformed or conflicting.
    style: Option<ChartStyleInfo>,
    /// The chart text: the size and font that the chart space's text sets for every element.
    text: ChartText,
    /// Whether `<c:date1904>` is turned on in `<c:chartSpace>`.
    date_1904: bool,
}

/// The text properties that a chart part sets for all of its elements (`c:txPr` of
/// `c:chartSpace`, ECMA-376 Part 1, 21.2.2.216): an element whose own text sets no size or font
/// takes these, and without them the size [`CHART_TEXT_SIZE`] and the theme's body font
/// (ECMA-376 Part 1, 21.2.3.46).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ChartText {
    /// The size, in half-points, as [`text_size`] reads it.
    size: Option<i64>,
    /// The raw positive size in hundredths of a point (`a:defRPr/@sz`), for `1.2 * S` title scaling.
    size_hundredths: Option<i64>,
    /// The font, as [`text_font`] reads it.
    font: Option<FontRef>,
    /// The face of its complex script text, as [`text_complex_font`] reads it.
    complex_font: Option<FontRef>,
    /// Whether it is bold (`b` of its `a:defRPr`), when it says so.
    bold: Option<bool>,
    /// The smallest kerned size of its `a:defRPr`, as [`PartReader::kerned_size`] reads it.
    kern: Option<KernedSize>,
    /// Whether the part names its chart style in Word's form: `c14:style` in its
    /// `mc:AlternateContent`, whatever the number.
    styled: bool,
}

impl ChartText {
    /// The size of an element whose own text sets `own`, in half-points.
    fn size(&self, own: Option<i64>) -> i64 {
        own.or(self.size).unwrap_or(CHART_TEXT_SIZE)
    }

    /// The size of a title that writes none in a chart whose text writes none either, in
    /// half-points, where the target draws a title's text: [`CHART_STYLED_TITLE_SIZE`] when the
    /// part names its chart style in Word's form, else the size of an element that writes none.
    fn title_size(&self) -> i64 {
        if self.styled {
            CHART_STYLED_TITLE_SIZE
        } else {
            self.size(None)
        }
    }

    /// The `(half_points, exact_length)` size of a chart's own title that writes none, where the
    /// target draws a title's text: `1.2 * S` ([`CHART_TITLE_TEXT_SCALE`]) when the chart space's
    /// text writes a positive size `S`, else [`Self::title_size`] with no sub-half-point override.
    fn scaled_title_size(&self) -> (i64, Option<Length>) {
        if let Some(hundredths) = self.size_hundredths {
            let (num, den) = CHART_TITLE_TEXT_SCALE;
            let units_per_hundredth = Length::UNITS_PER_POINT / PERCENT;
            let units = (hundredths * units_per_hundredth * num + den / 2) / den;
            let half_pts =
                (hundredths * HALF_POINTS_PER_POINT * num + PERCENT * den / 2) / (PERCENT * den);
            return (half_pts, Some(Length::from_units(units)));
        }
        (self.title_size(), None)
    }

    /// The smallest kerned size of a title whose places write `own`, in half-points: its own,
    /// else the chart text's, else [`CHART_TITLE_KERN`] when neither writes one. 0 kerns no
    /// size.
    fn title_kern(&self, own: Option<KernedSize>) -> i64 {
        own.or(self.kern)
            .map_or(CHART_TITLE_KERN, KernedSize::half_points)
    }

    /// The font of an element whose own text names `own`.
    fn font(&self, own: Option<FontRef>) -> FontRef {
        own.or_else(|| self.font.clone())
            .unwrap_or(FontRef::MinorLatin)
    }

    /// The face of the complex script text of an element whose own text names `own`, or `None`
    /// when neither names one.
    fn complex_font(&self, own: Option<FontRef>) -> Option<FontRef> {
        own.or_else(|| self.complex_font.clone())
    }

    /// What a title whose places are `places` writes of its complex script text: the face and
    /// the language of the first of its places that names one, the face else the chart text's.
    fn complex_text(&self, places: &[TitleProps]) -> ComplexText {
        ComplexText {
            font: self.complex_font(places.iter().find_map(|place| place.complex_font.clone())),
            lang: places.iter().find_map(|place| place.lang.clone()),
        }
    }
}

impl TitleState {
    /// The state on a target whose plot rules are `rules`: an automatic title that the target
    /// is known to hide is none ([`PlotRules::hides_automatic_title`]), and another automatic
    /// title is unknown.
    fn decided(self, rules: PlotRules) -> Self {
        match self {
            Self::Automatic(title) if rules.hides_automatic_title(title) => Self::Deleted,
            Self::Automatic(_) => Self::Unknown,
            other => other,
        }
    }

    /// The state, or `None` for an unknown title, which F-Office does not draw.
    fn known(self) -> Option<Self> {
        match self {
            Self::Unknown | Self::Automatic(_) => None,
            known => Some(known),
        }
    }

    /// The own title that the chart shows, if any.
    fn shown(self) -> Option<OwnTitle> {
        match self {
            Self::Shown(title) => Some(*title),
            Self::Deleted | Self::Automatic(_) | Self::Unknown => None,
        }
    }
}

/// Whether a chart shows a title, as `c:title` and `c:autoTitleDeleted` give it.
enum TitleState {
    /// The chart's own title (`c:title`), shown.
    Shown(Box<OwnTitle>),
    /// No title: the automatic title is deleted and the chart has no title of its own, or the
    /// target hides the automatic title ([`TitleState::decided`]).
    Deleted,
    /// The automatic title: the chart has no title of its own and does not delete its automatic
    /// title (`c:autoTitleDeleted` missing or `0`); the target decides whether it shows.
    Automatic(AutomaticTitle),
    /// A title that F-Office does not know: an automatic title that the target does not hide.
    Unknown,
}

/// A chart's own title (`c:title`), as its part writes it.
struct OwnTitle {
    /// The number of its lines: of the paragraphs of its rich text, or one.
    lines: usize,
    /// What its first run with run properties, the default run properties of its rich text's
    /// first paragraph and its own text properties (`c:txPr`) write, in this order.
    places: [TitleProps; 3],
    /// Its text, as [`shown_title`] reads it.
    text: OwnText,
    /// The top left corner of its manual layout ([`ManualLayout::corner`]).
    corner: Option<LayoutCorner>,
    /// How its rich text turns ([`TitleTurn::of`]).
    turn: TitleTurn,
    /// Whether `<c:overlay>` lays the title over the plot area without reserving room.
    overlay: bool,
    /// The fill and the outline of its box (`c:spPr`).
    box_look: Option<Box<DataLabelBox>>,
    /// The warnings of the fills of its places and of its box.
    warnings: Warnings<DrawingMlWarning>,
}

/// How a title's rich text turns its text (`rot` and `vert` of the `a:bodyPr` of its
/// `c:rich`), as its part writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TitleTurn {
    /// No turn: neither `rot` nor `vert`, or `vert="horz"` alone, whose element's default turn
    /// applies.
    Default,
    /// A quarter turn to read upward (`rot="-5400000"`), with `vert="horz"` or none.
    Upward,
    /// A quarter turn to read downward (`rot="5400000"`), with `vert="horz"` or none.
    Downward,
    /// No turn (`rot="0"`), with `vert="horz"` or none.
    Upright,
    /// Any other turn, vertical text, or a title without rich text.
    Other,
}

impl TitleTurn {
    /// How the rich text of the title `node` turns its text.
    fn of(doc: &Document, node: NodeId) -> Self {
        let Some(rich) = doc
            .child(node, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"))
        else {
            return Self::Other;
        };
        Self::of_body(doc, doc.child(rich, A, "bodyPr"))
    }

    /// How a unit label `node` turns its text: by the text body of its rich text, else of its
    /// text properties (`c:txPr`), else by its element's default turn.
    fn of_unit_label(doc: &Document, node: NodeId) -> Self {
        let rich = doc
            .child(node, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"));
        let body = rich
            .or_else(|| doc.child(node, C, "txPr"))
            .and_then(|text| doc.child(text, A, "bodyPr"));
        Self::of_body(doc, body)
    }

    /// How the text body `body` (`a:bodyPr`) turns its text, `Default` without one.
    fn of_body(doc: &Document, body: Option<NodeId>) -> Self {
        let attribute = |name| body.and_then(|body| doc.attribute(body, None, name));
        if attribute("vert").is_some_and(|vert| vert != "horz") {
            return Self::Other;
        }
        match attribute("rot").map(f_office_drawingml::integer) {
            None => Self::Default,
            Some(Some(TITLE_UPWARD_TURN)) => Self::Upward,
            Some(Some(TITLE_DOWNWARD_TURN)) => Self::Downward,
            Some(Some(0)) => Self::Upright,
            Some(_) => Self::Other,
        }
    }
}

/// The turn of a title's rich text that reads upward, in 60,000ths of a degree (`rot` of
/// `a:bodyPr`, ECMA-376 Part 1, 21.1.2.1.1): a quarter turn counterclockwise.
const TITLE_UPWARD_TURN: i64 = -QUARTER_TURN;

/// The turn of a title's rich text that reads downward, in 60,000ths of a degree (`rot` of
/// `a:bodyPr`, ECMA-376 Part 1, 21.1.2.1.1): a quarter turn clockwise.
const TITLE_DOWNWARD_TURN: i64 = QUARTER_TURN;

/// One run of a rich-text title line before the chart's text defaults are applied.
struct RawTitleRun {
    text: String,
    props: TitleProps,
}

/// One paragraph or newline-split line of a mixed-format title before the chart's text defaults.
struct RawTitleLine {
    runs: Vec<RawTitleRun>,
    default_size: Option<i64>,
}

/// The text of a chart's own title, as its part writes it.
enum OwnText {
    /// Uniform lines whose runs share identical resolved properties ([`title_lines`]).
    Lines(Vec<String>),
    /// Mixed-format lines whose runs differ in size, bold, italic, font, or fill.
    Styled(Vec<RawTitleLine>),
    /// No text of its own (`c:tx`): the target's placeholder for the chart's series
    /// ([`PlotRules::title_placeholder`]).
    Placeholder(TitleSeries),
    /// Text that F-Office does not draw.
    Undrawn,
}

/// Plain lines and optional per-run styled paragraphs resolved from [`OwnText`].
type ResolvedTitleLines = (Vec<String>, Option<Vec<TitleParagraph>>);

impl OwnText {
    /// Resolves `self` into plain lines and optional styled paragraphs for a chart's own title
    /// under `rules` and `text`, using `ChartText::scaled_title_size` (`1.2 * S` when `text`
    /// sets a size) for runs that omit their own size.
    fn resolve_chart(self, rules: PlotRules, text: &ChartText) -> Option<ResolvedTitleLines> {
        match self {
            Self::Lines(lines) => Some((lines, None)),
            Self::Styled(raw) => {
                let fallback = text.scaled_title_size();
                Some(resolve_styled_lines(raw, text, |s| {
                    s.map_or(fallback, |hp| (hp, None))
                }))
            }
            Self::Placeholder(series) => rules
                .title_placeholder(series.automatic, series.first_name.as_deref())
                .map(|line| (vec![line], None)),
            Self::Undrawn => None,
        }
    }
}

/// Resolves mixed-format [`RawTitleLine`]s against chart text defaults `text` and a size
/// resolver `resolve_size`, returning both the plain concatenated lines and the styled paragraphs.
fn resolve_styled_lines(
    raw: Vec<RawTitleLine>,
    text: &ChartText,
    resolve_size: impl Fn(Option<i64>) -> (i64, Option<Length>),
) -> ResolvedTitleLines {
    let default_bold = text.bold.unwrap_or(true);
    let mut plain = Vec::with_capacity(raw.len());
    let mut styled = Vec::with_capacity(raw.len());
    for line in raw {
        let mut joined = String::new();
        let mut runs = Vec::with_capacity(line.runs.len());
        for run in line.runs {
            joined.push_str(&run.text);
            let (size, exact_size) = resolve_size(run.props.size);
            runs.push(TitleRun {
                text: run.text,
                size,
                exact_size,
                font: text.font(run.props.font),
                complex: ComplexText {
                    font: text.complex_font(run.props.complex_font),
                    lang: run.props.lang,
                },
                bold: run.props.bold.unwrap_or(default_bold),
                italic: run.props.italic.unwrap_or(false),
                fill: run.props.fill,
                kern: text.title_kern(run.props.kern),
            });
        }
        plain.push(joined);
        let (default_size, default_exact_size) = resolve_size(line.default_size);
        styled.push(TitleParagraph {
            runs,
            default_size,
            default_exact_size,
        });
    }
    (plain, Some(styled))
}

/// The series of a chart that a placeholder title depends on.
struct TitleSeries {
    /// The number of series in all of its groups and whether the first has a name.
    automatic: AutomaticTitle,
    /// The cached name of the first series ([`series_name`]).
    first_name: Option<String>,
}

/// What one place of a title's text properties (`a:rPr` or `a:defRPr`) writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TitleProps {
    /// The size (`sz`), in half-points.
    size: Option<i64>,
    /// Whether it is bold (`b`).
    bold: Option<bool>,
    /// Whether it is italic (`i`).
    italic: Option<bool>,
    /// The font (`a:latin`).
    font: Option<FontRef>,
    /// The face of complex script text (`a:cs`).
    complex_font: Option<FontRef>,
    /// The language of the run (`lang`).
    lang: Option<String>,
    /// The fill (`a:solidFill`).
    fill: Option<DrawColor>,
    /// The smallest kerned size (`kern`), as [`PartReader::kerned_size`] reads it.
    kern: Option<KernedSize>,
}

impl TitleProps {
    /// What the run properties `props` write, with the warnings of their fill in `warnings`.
    fn read(
        reader: &mut PartReader,
        props: NodeId,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Self {
        let doc = reader.doc;
        let flag = |name| {
            doc.attribute(props, None, name)
                .map(f_office_drawingml::boolean)
        };
        Self {
            size: reader
                .or_missing_in(props, (None, "sz"), f_office_drawingml::integer)
                .map(|hundredths| hundredths * HALF_POINTS_PER_POINT / PERCENT),
            bold: flag("b"),
            italic: flag("i"),
            font: doc
                .child(props, A, "latin")
                .and_then(|latin| doc.attribute(latin, None, "typeface"))
                .map(FontRef::of_typeface),
            complex_font: doc
                .child(props, A, "cs")
                .and_then(|complex| doc.attribute(complex, None, "typeface"))
                .map(FontRef::of_typeface),
            lang: doc.attribute(props, None, "lang").map(str::to_owned),
            fill: doc
                .child(props, A, "solidFill")
                .and_then(|solid| DrawColor::read(doc, solid, warnings)),
            kern: reader.kerned_size(props),
        }
    }

    /// Fills any unspecified field of `self` from `fallback`.
    fn or(self, fallback: &Self) -> Self {
        Self {
            size: self.size.or(fallback.size),
            bold: self.bold.or(fallback.bold),
            italic: self.italic.or(fallback.italic),
            font: self.font.or_else(|| fallback.font.clone()),
            complex_font: self.complex_font.or_else(|| fallback.complex_font.clone()),
            lang: self.lang.or_else(|| fallback.lang.clone()),
            fill: self.fill.or_else(|| fallback.fill.clone()),
            kern: self.kern.or(fallback.kern),
        }
    }
}

impl OwnTitle {
    /// The title on a target whose plot rules are `rules`, in a chart whose text is `text`, or
    /// [`ChartReason::UnknownTitle`] when its size is not known.
    ///
    /// Where the target does not draw a title's text, its size is that of its first run, else
    /// of its own text properties. Where it does ([`PlotRules::draws_title_text`]), its size,
    /// bold, italic, font and fill are those of the first of its places that writes them, and
    /// a title that writes no size has [`ChartText::title_size`] when the chart's text writes
    /// none either; when it does, the size is not known. A title that writes no bold takes the
    /// chart text's `b` when set, else bold. Its font is the chart text's font when no place
    /// names one.
    fn decided(self, rules: PlotRules, text: &ChartText) -> Result<Look<Title>, ChartReason> {
        let Self {
            lines,
            places,
            text: shown,
            corner,
            turn: _,
            overlay,
            box_look,
            warnings,
        } = self;
        let [run, _, own] = &places;
        let font = text.font(places.iter().find_map(|place| place.font.clone()));
        if !rules.draws_title_text() {
            let size = run.size.or(own.size).ok_or(ChartReason::UnknownTitle)?;
            let title = Title {
                lines,
                size,
                exact_size: None,
                font,
                text: None,
                corner,
                overlay,
            };
            return Ok(Warned::new(title, Warnings::new()));
        }
        // quirk: ChartTitleText::Drawn (src/quirks.rs)
        let (size, exact_size) = places
            .iter()
            .find_map(|place| place.size)
            .map_or_else(|| text.scaled_title_size(), |hp| (hp, None));
        let bold = places
            .iter()
            .find_map(|place| place.bold)
            .unwrap_or_else(|| text.bold.unwrap_or(true));
        let italic = places.iter().find_map(|place| place.italic);
        let fill = places.iter().find_map(|place| place.fill.clone());
        let resolved = shown.resolve_chart(rules, text);
        let title = Title {
            lines,
            size,
            exact_size,
            font: font.clone(),
            text: resolved.map(|(lines, styled_lines)| TitleText {
                lines,
                font,
                bold,
                italic: italic.unwrap_or(false),
                fill,
                kern: text.title_kern(places.iter().find_map(|place| place.kern)),
                styled_lines,
                complex: text.complex_text(&places),
                box_look,
            }),
            corner,
            overlay,
        };
        Ok(Warned::new(title, warnings))
    }

    /// The title as an axis title that F-Office draws in a chart whose text is `text`, whose
    /// rich text turns as `turn` or not at all, with the warnings of its fills added to
    /// `warnings`; `None` for a title that it does not draw: one with an unsupported manual
    /// layout or that overlaps the plot area, one without text of its own or whose text it does
    /// not draw ([`OwnText::Undrawn`]), one with no non-empty line, or one turned otherwise. Its
    /// size, bold, italic, font and fill are those of the first of its places that writes them;
    /// a title that writes no size has the chart text's ([`ChartText::size`]), and one that
    /// writes no bold takes the chart text's `b` when set, else bold, as the chart's title does
    /// ([`Self::decided`]).
    fn axis_title(
        self,
        turn: TitleTurn,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<AxisTitle> {
        let Self {
            lines: _,
            places,
            text: shown,
            corner,
            turn: written,
            overlay,
            box_look,
            warnings: own,
        } = self;
        if !(written == TitleTurn::Default || written == turn) {
            return None;
        }
        let (lines, styled_lines) = match shown {
            OwnText::Lines(lines) => (lines, None),
            OwnText::Styled(raw) => resolve_styled_lines(raw, text, |s| (text.size(s), None)),
            OwnText::Placeholder(_) | OwnText::Undrawn => return None,
        };
        if lines.is_empty() || !lines.iter().any(|line| !line.is_empty()) {
            return None;
        }
        let bold = places
            .iter()
            .find_map(|place| place.bold)
            .unwrap_or_else(|| text.bold.unwrap_or(true));
        warnings.extend(own, std::convert::identity);
        Some(AxisTitle {
            size: text.size(places.iter().find_map(|place| place.size)),
            text: TitleText {
                lines,
                font: text.font(places.iter().find_map(|place| place.font.clone())),
                bold,
                italic: places
                    .iter()
                    .find_map(|place| place.italic)
                    .unwrap_or(false),
                fill: places.iter().find_map(|place| place.fill.clone()),
                kern: text.title_kern(places.iter().find_map(|place| place.kern)),
                styled_lines,
                complex: text.complex_text(&places),
                box_look,
            },
            corner,
            along: TitleAlong::Middle,
            overlay,
        })
    }

    /// The title as the unit label of a value axis at the plot area's left that F-Office draws,
    /// in a chart whose text is `text`, with the warnings of its fills added to `warnings`: an
    /// axis title ([`Self::axis_title`]) that reads upward, at the corner of its manual layout or
    /// with an automatic layout, whose text then ends at the top of the axis; `None` for a label
    /// in another form.
    fn unit_label(
        self,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<AxisTitle> {
        let title = self.axis_title(TitleTurn::Upward, text, warnings)?;
        if title.text.lines.len() != 1 {
            return None;
        }
        Some(AxisTitle {
            along: TitleAlong::BelowTop,
            ..title
        })
    }

    /// The title as a secondary right value-axis title that F-Office draws: reading upward
    /// (`rot="-5400000"` or omitted) or downward (`rot="5400000"`), else `None`.
    fn secondary_axis_title(
        self,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<SecondaryAxisTitle> {
        let (turn, upward) = match self.turn {
            TitleTurn::Default | TitleTurn::Upward => (TitleTurn::Upward, true),
            TitleTurn::Downward => (TitleTurn::Downward, false),
            TitleTurn::Upright | TitleTurn::Other => return None,
        };
        let title = self.axis_title(turn, text, warnings)?;
        Some(SecondaryAxisTitle { title, upward })
    }
}

/// What a target's automatic title depends on: the chart's series in all of its groups, and
/// whether the chart writes that its automatic title is not deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AutomaticTitle {
    /// The number of series (`c:ser`).
    pub(crate) series: usize,
    /// Whether the first series has a name (`c:tx`).
    pub(crate) named: bool,
    /// Whether the chart writes `c:autoTitleDeleted`, which is off where this is read.
    pub(crate) marked: bool,
}

/// A manual layout of a chart element (`c:manualLayout`, ECMA-376 Part 1, 21.2.2.95), as the
/// part writes it.
struct ManualLayout {
    /// Which box the layout gives (`c:layoutTarget`).
    target: LayoutTarget,
    /// How `x` and `y` count (`c:xMode`, `c:yMode`).
    modes: [LayoutMode; 2],
    /// How `w` and `h` count (`c:wMode`, `c:hMode`).
    size_modes: [LayoutMode; 2],
    /// The box: `c:x`, `c:y`, `c:w` and `c:h`, when the layout sets them.
    edges: [Option<Decimal>; 4],
}

/// `ST_LayoutTarget`, which box of a plot area a manual layout gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutTarget {
    /// The plot area without its tick labels (`inner`).
    Inner,
    /// The plot area with its tick labels (`outer`), the default.
    Outer,
}

/// `ST_LayoutTarget` of ECMA-376 Part 1.
const LAYOUT_TARGET: &Values<LayoutTarget> = &Values::new(&[
    own("inner", LayoutTarget::Inner),
    own("outer", LayoutTarget::Outer),
]);

/// `ST_LayoutMode`, how a value of a manual layout counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutMode {
    /// As the place of an edge, a part of the chart's size from its top left corner (`edge`).
    Edge,
    /// As a part of the chart's size from the element's automatic place or size (`factor`),
    /// the default.
    Factor,
}

/// `ST_LayoutMode` of ECMA-376 Part 1.
const LAYOUT_MODE: &Values<LayoutMode> = &Values::new(&[
    own("edge", LayoutMode::Edge),
    own("factor", LayoutMode::Factor),
]);

/// A chart group of a plot area.
enum Group {
    /// A bar chart (`c:barChart`).
    Bars(Bars),
    /// A line chart (`c:lineChart`).
    Lines(Lines),
    /// A 2-D area chart (`c:areaChart`).
    Areas(Areas),
    /// A scatter chart (`c:scatterChart`).
    Scatter(Scatter),
    /// A pie chart (`c:pieChart`).
    Pie(pie::PieGroup),
    /// A doughnut chart (`c:doughnutChart`).
    Doughnut(pie::DoughnutGroup),
}

/// A 2-D area chart (`c:areaChart`, ECMA-376 Part 1, 21.2.2.4).
struct Areas {
    /// How the series stack (`standard` -> `Clustered`, `stacked`, `percentStacked`), `None` for
    /// another grouping value.
    grouping: Option<BarStacking>,
    /// Optional `<c:dropLines>` look.
    drop_lines: Option<ElementLook>,
    /// The series in document order.
    series: Vec<ChartSeries>,
    /// Per-series explicit `<c:spPr><a:ln>` outline look, in series order.
    outlines: Vec<ElementLook>,
}

/// A scatter chart (`c:scatterChart`, ECMA-376 Part 1, 21.2.2.161).
struct Scatter {
    /// Its style (`c:scatterStyle`), `None` when it does not read.
    style: Option<ScatterStyle>,
    /// Whether the group writes that the colors of its points do not vary
    /// (`c:varyColors` of `0` or `false`).
    uniform_colors: bool,
    /// The series' lines and markers, read as those of a standard line chart that shows the
    /// chart style's markers, with each series' y values (`c:yVal`) as its values.
    lines: Lines,
    /// The cached x values of each series (`c:xVal`), as [`cached_values`] reads them, in the
    /// order of the series.
    x_values: Vec<Option<Vec<Decimal>>>,
    /// The format code of each series' cached x values, General without one.
    x_formats: Vec<(FormatCode, Vec<(usize, FormatCode)>)>,
}

/// `ST_ScatterStyle`, what a scatter chart draws of its series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScatterStyle {
    /// No line and no marker (`none`).
    Nothing,
    /// Straight lines (`line`).
    Line,
    /// Straight lines and markers (`lineMarker`).
    LineMarker,
    /// Markers (`marker`).
    Marker,
    /// Smooth lines (`smooth`).
    Smooth,
    /// Smooth lines and markers (`smoothMarker`).
    SmoothMarker,
}

/// `ST_ScatterStyle` (ECMA-376 Part 1, 21.2.3.40).
const SCATTER_STYLE: &Values<ScatterStyle> = &Values::new(&[
    own("none", ScatterStyle::Nothing),
    own("line", ScatterStyle::Line),
    own("lineMarker", ScatterStyle::LineMarker),
    own("marker", ScatterStyle::Marker),
    own("smooth", ScatterStyle::Smooth),
    own("smoothMarker", ScatterStyle::SmoothMarker),
]);

/// What a series of a line or scatter group draws whose line has no fill (`a:noFill`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum HiddenLine {
    /// No chart, as in a line group: the series has no color ([`ChartReason::SeriesFill`]).
    NoColor,
    /// Its markers alone, in their own look, as in a scatter group.
    MarkersAlone,
}

/// Drop lines (`c:dropLines`) and high-low lines (`c:hiLowLines`) of a line chart, each in its
/// resolved line look (`ShapeLook`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineExtras {
    /// Drop lines from each category's plotted values to the category axis crossing (`c:dropLines`).
    pub drop_lines: Option<ShapeLook>,
    /// High-low lines spanning the lowest and highest plotted values at each category
    /// (`c:hiLowLines`).
    pub hi_low_lines: Option<ShapeLook>,
}

/// A line chart extra (`c:dropLines` or `c:hiLowLines`) as read from the chart part.
struct LineExtraMarkup {
    /// Line look from `c:spPr`, and whether `c:spPr` was written.
    look: ElementLook,
    /// Whether `c:spPr/a:ln` writes a dash, compound line, or non-solid fill that is not drawn.
    unsupported: bool,
}

impl LineExtraMarkup {
    /// Reads `<c:dropLines>` or `<c:hiLowLines>` properties and checks for unsupported stroke
    /// features.
    fn read(doc: &Document, node: NodeId) -> Self {
        let look = line_look(doc, node);
        let unsupported = doc
            .child(node, C, "spPr")
            .and_then(|sp| doc.child(sp, A, "ln"))
            .is_some_and(|ln| {
                if doc.child(ln, A, "noFill").is_some() {
                    return false;
                }
                let has_dash = doc
                    .child(ln, A, "prstDash")
                    .and_then(|d| doc.attribute(d, None, "val"))
                    .is_some_and(|v| v != "solid")
                    || doc.child(ln, A, "custDash").is_some();
                let has_compound = doc.attribute(ln, None, "cmpd").is_some_and(|v| v != "sng");
                let non_solid_fill = ["gradFill", "blipFill", "pattFill", "grpFill"]
                    .iter()
                    .any(|name| doc.child(ln, A, name).is_some());
                has_dash || has_compound || non_solid_fill
            });
        Self { look, unsupported }
    }

    /// Resolves `self` to a drawable [`ShapeLook`], failing closed on unsupported stroke features.
    fn resolve(self, warnings: &mut Warnings<DrawingMlWarning>) -> Result<ShapeLook, ChartReason> {
        if self.unsupported {
            return Err(ChartReason::LineExtras);
        }
        if self.look.written {
            warnings.extend(self.look.look.warnings, std::convert::identity);
            Ok(self.look.look.value)
        } else {
            Ok(ShapeLook::in_line_style(
                Geometry::Line,
                None,
                (DrawColor::scheme(SchemeSlot::Dark1), 1),
            ))
        }
    }
}

/// Drop lines (`c:dropLines`), high-low lines (`c:hiLowLines`), and up-down bars (`c:upDownBars`)
/// as read from a line chart group.
#[derive(Default)]
struct LineExtrasMarkup {
    drops: Option<LineExtraMarkup>,
    hi_lows: Option<LineExtraMarkup>,
    up_down_bars: bool,
}

impl LineExtrasMarkup {
    /// Reads `<c:dropLines>`, `<c:hiLowLines>`, and `<c:upDownBars>` children of `node`.
    fn read(doc: &Document, node: NodeId) -> Self {
        Self {
            drops: doc
                .child(node, C, "dropLines")
                .map(|child| LineExtraMarkup::read(doc, child)),
            hi_lows: doc
                .child(node, C, "hiLowLines")
                .map(|child| LineExtraMarkup::read(doc, child)),
            up_down_bars: doc.child(node, C, "upDownBars").is_some(),
        }
    }

    /// Resolves drop and high-low lines when allowed by `rules` and not inside a combo chart.
    fn resolve(
        self,
        allowed: bool,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<Option<Box<LineExtras>>, ChartReason> {
        let has_lines = self.drops.is_some() || self.hi_lows.is_some();
        if self.up_down_bars || (has_lines && !allowed) {
            return Err(ChartReason::LineExtras);
        }
        let drop_lines = self.drops.map(|e| e.resolve(warnings)).transpose()?;
        let hi_low_lines = self.hi_lows.map(|e| e.resolve(warnings)).transpose()?;
        Ok((drop_lines.is_some() || hi_low_lines.is_some()).then(|| {
            Box::new(LineExtras {
                drop_lines,
                hi_low_lines,
            })
        }))
    }
}

/// A line chart (`c:lineChart`, ECMA-376 Part 1, 21.2.2.97).
struct Lines {
    /// How the series stack (`c:grouping`: `"standard"` or omitted -> `Clustered`, `"stacked"` ->
    /// `Stacked`, `"percentStacked"` -> `PercentStacked`, unknown -> `None`).
    grouping: Option<BarStacking>,
    /// Drop lines, high-low lines, and up-down bars of this line group.
    extras: LineExtrasMarkup,
    /// Whether the group shows the chart style's markers on the series that set none
    /// (`c:marker val="1"` of the `c:lineChart`).
    shows_markers: bool,
    /// The series (`c:ser`), in their order, each with its line's color as its fill.
    series: Vec<ChartSeries>,
    /// What each series sets of its line and its points, in the same order.
    settings: Vec<SeriesLine>,
    /// Axis IDs (`c:axId`) referenced by this line group.
    ax_ids: Vec<String>,
}

/// What a series of a line chart sets of its line and its points.
struct SeriesLine {
    /// Whether it has no properties (`c:spPr`), so that the chart's style gives its line and
    /// its color.
    styled: bool,
    /// The width of its line (`w` of the `a:ln` of its `c:spPr`), when it reads.
    width: Option<Length>,
    /// The caps and the joins that its line writes.
    ends: LineEnds,
    /// The dash that its line writes.
    dash: SeriesDash,
    /// Whether its line has no fill (`a:noFill` of its `a:ln`).
    hidden: bool,
    /// Its markers as its `c:marker` sets them.
    marker: SeriesMarker,
    /// Whether its line is smoothed (`c:smooth` true).
    smooth: bool,
}

/// The caps and the joins that a series line writes (`cap` and the join of its `a:ln`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineEnds {
    /// Round caps and round joins (`cap="rnd"` and `a:round`).
    Round,
    /// Each of the cap and the join round or not written, and one of them not written.
    Unwritten,
    /// Another cap or join (`flat`, `sq`, `a:miter` or `a:bevel`).
    Other,
}

/// The dash that a series line writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeriesDash {
    /// None, or `a:prstDash` `solid`.
    Solid,
    /// Another preset dash.
    Preset(LineDash),
    /// A dash of its own (`a:custDash`) or a preset that does not read.
    Other,
}

/// The preset dashes of a series line by their value of `a:prstDash`.
const PRESET_DASHES: &Values<SeriesDash> = &Values::new(&[
    own("solid", SeriesDash::Solid),
    own("dot", SeriesDash::Preset(LineDash::Dot)),
    own("dash", SeriesDash::Preset(LineDash::Dash)),
    own("lgDash", SeriesDash::Preset(LineDash::LongDash)),
    own("dashDot", SeriesDash::Preset(LineDash::DashDot)),
    own("lgDashDot", SeriesDash::Preset(LineDash::LongDashDot)),
    own("lgDashDotDot", SeriesDash::Preset(LineDash::LongDashDotDot)),
    own("sysDash", SeriesDash::Preset(LineDash::SystemDash)),
    own("sysDot", SeriesDash::Preset(LineDash::SystemDot)),
    own("sysDashDot", SeriesDash::Preset(LineDash::SystemDashDot)),
    own(
        "sysDashDotDot",
        SeriesDash::Preset(LineDash::SystemDashDotDot),
    ),
]);

/// The markers of a line chart's series as its `c:marker` sets them.
enum SeriesMarker {
    /// No `c:marker`: the chart's style gives the markers when the group shows them.
    Styled,
    /// No marker (`c:symbol val="none"`).
    None,
    /// A marker that F-Office can draw, as [`Lines::drawn`] decides under the target's rules: a
    /// symbol that it draws or none, a size or none, and a look that it reads or none.
    Drawn {
        /// Its shape, or `None` for no `c:symbol`.
        symbol: Option<MarkerSymbol>,
        /// Its size (`c:size`), or `None` for the chart style's.
        size: Option<Length>,
        /// Its look (`c:spPr`), or `None` for no `c:spPr`.
        look: Option<MarkerLook>,
    },
    /// A marker that F-Office does not draw: a symbol that it does not draw, or a look with
    /// another fill, an outline of another fill, effects or a 3-D look.
    Other,
}

/// The look of a series' marker as its `c:spPr` writes it.
struct MarkerLook {
    /// Its solid fill (`a:solidFill`), or `None` for no solid fill element.
    fill: Option<DrawColor>,
    /// Its linear gradient fill (`a:gradFill` with `a:lin`), when it has no solid fill.
    gradient: Option<LinearGradient>,
    /// Its outline (`a:ln`).
    outline: WrittenOutline,
}

/// A marker's outline as the `a:ln` of its `c:spPr` writes it.
enum WrittenOutline {
    /// No `a:ln`.
    Unwritten,
    /// An `a:ln` of `a:noFill`.
    Hidden,
    /// An `a:ln` of a solid fill, with its width (`w`) or none.
    Solid(DrawColor, Option<Length>),
}

/// Resolved marker paint and outline returned by [`MarkerLook::parts`].
type MarkerParts = (
    Option<DrawColor>,
    Option<LinearGradient>,
    Option<MarkerOutline>,
);

impl MarkerLook {
    /// The marker's fill, gradient, and outline, each `None` as [`Marker`] reads it: the look's
    /// own when it writes them whole (a solid fill, and an outline of a solid fill with its
    /// width), else, when `fills` holds ([`PlotRules::fills_marker_looks`]), the chart style's for
    /// each part that it leaves out, a linear gradient fill when written, and no outline for an
    /// outline of `a:noFill`. `None` when `fills` does not hold and the look is not whole.
    fn parts(&self, fills: bool) -> Option<MarkerParts> {
        if self.gradient.is_some() && !fills {
            return None;
        }
        let outline = match &self.outline {
            WrittenOutline::Solid(color, Some(width)) => Some(MarkerOutline {
                color: Some(color.clone()),
                width: StyleWidth::Set(*width),
            }),
            _ if !fills => return None,
            WrittenOutline::Solid(color, None) => Some(MarkerOutline {
                color: Some(color.clone()),
                width: StyleWidth::Automatic,
            }),
            WrittenOutline::Unwritten => Some(MarkerOutline::STYLE),
            WrittenOutline::Hidden => None,
        };
        (self.fill.is_some() || fills).then(|| (self.fill.clone(), self.gradient.clone(), outline))
    }
}

/// A bar chart (`c:barChart`, ECMA-376 Part 1, 21.2.2.16).
struct Bars {
    /// Which way the bars stand (`c:barDir`).
    direction: BarDirection,
    /// How the series' bars share a category (`c:grouping`).
    grouping: BarGrouping,
    /// The gap between the clusters, as a percentage of a bar's width (`c:gapWidth`).
    gap: i64,
    /// How far the bars of a cluster overlap, as a percentage of a bar's width (`c:overlap`).
    overlap: i64,
    /// Whether the group writes that the colors of its points do not vary
    /// (`c:varyColors` of `0` or `false`), so that each series has one color.
    uniform_colors: bool,
    /// The series (`c:ser`), in their order.
    series: Vec<ChartSeries>,
    /// What a 3-D bar group (`c:bar3DChart`) adds, `None` for a 2-D bar group.
    solid: Option<columns_3d::Solid>,
}

/// A series of a bar or line chart (`c:ser`).
struct ChartSeries {
    /// The series index written in `c:idx`, used for style-2 color indexing across combo groups.
    index: Option<usize>,
    /// The solid fill of its bars (`a:solidFill` of its `c:spPr`), or of a line chart's line
    /// (`a:solidFill` of the `a:ln` of its `c:spPr`), with the warnings of its gradient too.
    fill: Look<Option<DrawColor>>,
    /// The gradient fill of the element whose solid fill is its color (`a:gradFill`), when it
    /// has no solid fill and F-Office paints the gradient ([`LinearGradient::read`]): a bar
    /// series' fill.
    gradient: Option<LinearGradient>,
    /// The preset pattern fill (`a:pattFill`) of a bar series when it has no solid or gradient
    /// fill.
    pattern: Option<PatternFill>,
    /// Whether its properties name a fill of any kind for its bars, such as `a:solidFill`,
    /// `a:gradFill` or `a:noFill`; a bar series without one takes its chart style's color.
    fill_written: bool,
    /// Whether its fill is explicitly `a:noFill` (transparent spacer bar or unmarked hidden line).
    no_fill: bool,
    /// Per-point `<c:dPt>` fills read from bar/column series.
    point_fills: Vec<pie::PointFill>,
    /// Optional explicit `<c:spPr><a:ln>` outline for bar/column series.
    outline: Option<ShapeLook>,
    /// The outer shadow of its properties (`a:outerShdw` of the effect list of its `c:spPr`),
    /// when it is not skewed.
    shadow: Option<OuterShadow>,
    /// Unresolved `<c:errBars>` children on this series.
    error_bars: Vec<Option<error_bars::ErrorBarsMarkup>>,
    /// Unresolved `<c:trendline>` children on this series.
    trendlines: Vec<trendlines::TrendlineMarkup>,
    /// Its name, as [`series_name`] reads it.
    name: Option<String>,
    /// Its cached values (`c:numCache` of `c:val`), as [`cached_values`] reads them.
    values: CachedValues,
    /// The format code of its cached values (`c:formatCode` of the cache), General without
    /// one.
    format: FormatCode,
    /// Sparse per-point `<c:pt formatCode="...">` overrides differing from `format`.
    point_formats: Vec<(usize, FormatCode)>,
    /// The categories of its points, as [`category_texts`] reads them.
    categories: CategoryCache,
    /// Its data labels, as [`label_markup`] reads them.
    labels: LabelMarkup,
}

impl ChartSeries {
    /// Effective source format for a source-linked value axis: the first non-blank point's
    /// `<c:pt formatCode="...">` override when present, else the cache header `self.format`.
    fn axis_format(&self) -> &FormatCode {
        let first_idx = match &self.values {
            CachedValues::Points(points) => points.iter().position(Option::is_some).unwrap_or(0),
            CachedValues::Uncached | CachedValues::Unread => 0,
        };
        self.point_formats
            .iter()
            .find(|(idx, _)| *idx == first_idx)
            .map_or(&self.format, |(_, code)| code)
    }
}

/// The categories read from a series' `<c:cat>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CategoryCache {
    /// String categories (`c:strRef/c:strCache` or `c:strLit`), each `None` for a blank point.
    Strings(Vec<Option<String>>),
    /// Numeric categories (`c:numRef/c:numCache` or `c:numLit`), with cache `formatCode` and
    /// each point's parsed [`Decimal`] (`None` for a blank point).
    Numbers {
        /// The cache's `c:formatCode` (General when omitted).
        format: FormatCode,
        /// The cached numeric points in index order.
        points: Vec<Option<Decimal>>,
    },
    /// No `<c:cat>` element on the series (Word falls back to 1-based category numbers on
    /// non-scatter charts).
    Omitted,
    /// Multi-level string categories (`c:multiLvlStrRef/c:multiLvlStrCache`), ordered innermost
    /// (`levels[0]`) to outermost (`levels[k - 1]`).
    MultiLevel(Vec<Vec<Option<String>>>),
    /// Uncached reference or unreadable category points.
    Other,
}

/// `ST_BarDir`, which way the bars of a bar chart stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarDirection {
    /// Across the plot area, from the value axis at its side (`bar`).
    Horizontal,
    /// Up the plot area, as columns (`col`).
    Vertical,
}

/// `ST_BarDir` (ECMA-376 Part 1, 21.2.3.3).
const BAR_DIRECTION: &Values<BarDirection> = &Values::new(&[
    own("bar", BarDirection::Horizontal),
    own("col", BarDirection::Vertical),
]);

/// `ST_BarGrouping`, how the bars of a bar chart's series share a category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarGrouping {
    /// Side by side (`clustered`), the default.
    Clustered,
    /// One on another (`stacked`).
    Stacked,
    /// One on another, as shares of the category's sum (`percentStacked`).
    PercentStacked,
    /// One behind another, in 3-D (`standard`).
    Standard,
}

/// `ST_BarGrouping` (ECMA-376 Part 1, 21.2.3.4).
const BAR_GROUPING: &Values<BarGrouping> = &Values::new(&[
    own("clustered", BarGrouping::Clustered),
    own("stacked", BarGrouping::Stacked),
    own("percentStacked", BarGrouping::PercentStacked),
    own("standard", BarGrouping::Standard),
]);

/// An axis of a plot area (`c:catAx`, `c:valAx`, `c:dateAx` or `c:serAx`).
struct Axis {
    /// Which axis it is.
    kind: AxisKind,
    /// The axis' identifier (`c:axId`), if written.
    id: Option<String>,
    /// The side of the plot area that it stands at (`c:axPos`), `None` when it does not read.
    place: Option<AxisPlace>,
    /// The line of its minor gridlines (`c:minorGridlines`), `None` without them.
    minor_gridlines: Option<ElementLook>,
    /// Whether the axis is deleted (`c:delete`), as [`Flag::is_on`] reads it.
    deleted: bool,
    /// Its scale's bounds and direction (`c:scaling`).
    scaling: Scaling,
    /// The distance between two major tick marks (`c:majorUnit`), when the axis sets it.
    major_unit: Option<Decimal>,
    /// The distance between two minor tick marks (`c:minorUnit`), when the axis sets it.
    minor_unit: Option<Decimal>,
    /// Where its labels stand (`c:tickLblPos`).
    labels: LabelPosition,
    /// Explicit label skip interval (`c:tickLblSkip`, `>= 1`), or `None` when automatic.
    label_skip: Option<u32>,
    /// Explicit label rotation (`c:txPr/a:bodyPr/@rot`).
    label_rotation: CategoryRotation,
    /// The size of its labels, in half-points, as [`text_size`] reads it.
    label_size: Option<i64>,
    /// The font of its labels, as [`text_font`] reads it.
    label_font: Option<FontRef>,
    /// The face of the complex script text of its labels, as [`text_complex_font`] reads it.
    label_complex_font: Option<FontRef>,
    /// Bold and italic attributes of its labels (`c:txPr/a:p/a:pPr/a:defRPr`).
    label_emphasis: Emphasis,
    /// The fill of its labels, as [`text_fill`] reads it.
    label_fill: Look<Option<DrawColor>>,
    /// The line of its major gridlines (`c:majorGridlines/c:spPr`), or `None` without them.
    gridlines: Option<ElementLook>,
    /// The line of the axis itself (`c:spPr`).
    line: ElementLook,
    /// Where it draws its major tick marks (`c:majorTickMark`), `None` when it does not say.
    tick_marks: Option<TickMark>,
    /// Where the axis crosses the other axis (`c:crosses` or `c:crossesAt`).
    crosses: Crossing,
    /// The title that the axis shows (`c:title`), as its part writes it.
    title: Option<OwnTitle>,
    /// The number format code of its labels when the axis sets one of its own (`c:numFmt`
    /// whose `sourceLinked` is off), or `None` when it sets none or takes the source's, the
    /// format code of the series' caches.
    own_format: Option<FormatCode>,
    /// The raw `formatCode` attribute of `<c:numFmt>`, even when `sourceLinked` is on (fallback
    /// for `<c:dateAx>` when the category cache writes `"General"`).
    raw_format: Option<FormatCode>,
    /// `<c:baseTimeUnit>` of a `<c:dateAx>`, if written.
    base_time_unit: Option<date_axis::TimeUnit>,
    /// `<c:majorTimeUnit>` of a `<c:dateAx>`, if written.
    major_time_unit: Option<date_axis::TimeUnit>,
    /// Its display units (`c:dispUnits`), as [`DisplayUnits::read`] reads them.
    display_units: Option<DisplayUnits>,
    /// The label of its display units (`c:dispUnitsLbl`) as a title, as [`DisplayUnits::read`]
    /// reads it.
    unit_label: Option<OwnTitle>,
    /// Whether `<c:noMultiLvlLbl val="1"/>` flattens multi-level category labels on a category axis.
    no_multi_lvl_lbl: bool,
    /// `<c:crossBetween>` on a value axis: `Some(true)` for `"midCat"`, `Some(false)` for
    /// `"between"`, `None` when omitted.
    cross_between: Option<bool>,
}

impl Axis {
    /// Explicit bounds and major unit carried by this axis.
    const fn set_scale(&self) -> SetScale {
        SetScale {
            min: self.scaling.min,
            max: self.scaling.max,
            major_unit: self.major_unit,
            minor_unit: self.minor_unit,
        }
    }
}

/// Where an axis crosses the axis that it stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Crossing {
    /// At zero, or at the end of the other axis nearer to zero when zero is not on it
    /// (`autoZero`), the default.
    AutoZero,
    /// At the other axis' highest value (`max`).
    Max,
    /// At the other axis' lowest value (`min`).
    Min,
    /// At a value that `c:crossesAt` sets (`None` when the attribute cannot be parsed).
    At(Option<Decimal>),
}

/// `ST_Crosses` of ECMA-376 Part 1.
const CROSSES: &Values<Crossing> = &Values::new(&[
    own("autoZero", Crossing::AutoZero),
    own("max", Crossing::Max),
    own("min", Crossing::Min),
]);

/// Which axis of a plot area an axis is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisKind {
    /// A category axis (`c:catAx`).
    Category,
    /// A value axis (`c:valAx`).
    Value,
    /// A date axis (`c:dateAx`).
    Date,
    /// A series axis of a 3-D chart (`c:serAx`).
    Series,
}

/// `ST_AxPos`, the side of the plot area that an axis stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisPlace {
    /// Below it (`b`).
    Bottom,
    /// At its left (`l`).
    Left,
    /// At its right (`r`).
    Right,
    /// Above it (`t`).
    Top,
}

/// `ST_AxPos` (ECMA-376 Part 1, 21.2.3.2).
const AXIS_PLACE: &Values<AxisPlace> = &Values::new(&[
    own("b", AxisPlace::Bottom),
    own("l", AxisPlace::Left),
    own("r", AxisPlace::Right),
    own("t", AxisPlace::Top),
]);

/// The elements of a plot area's axes, each with its kind.
const AXES: [(&str, AxisKind); 4] = [
    ("catAx", AxisKind::Category),
    ("valAx", AxisKind::Value),
    ("dateAx", AxisKind::Date),
    ("serAx", AxisKind::Series),
];

/// The scale of an axis (`c:scaling`, ECMA-376 Part 1, 21.2.2.195).
struct Scaling {
    /// The lowest value of the axis (`c:min`), when the axis sets it.
    min: Option<Decimal>,
    /// The highest value of the axis (`c:max`), when the axis sets it.
    max: Option<Decimal>,
    /// The base of a logarithmic scale (`c:logBase`), for a logarithmic axis.
    log_base: Option<Decimal>,
    /// Which way the values run (`c:orientation`).
    orientation: Orientation,
}

/// `ST_Orientation`, which way the values of an axis run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    /// From the lowest value (`minMax`), the default.
    MinMax,
    /// From the highest value (`maxMin`).
    MaxMin,
}

/// `ST_Orientation` (ECMA-376 Part 1, 21.2.3.30).
const ORIENTATION: &Values<Orientation> = &Values::new(&[
    own("minMax", Orientation::MinMax),
    own("maxMin", Orientation::MaxMin),
]);

/// `ST_TickLblPos`, where the labels of an axis stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelPosition {
    /// At the side of the plot area where the other axis has its highest value (`high`).
    High,
    /// At the side where the other axis has its lowest value (`low`).
    Low,
    /// Next to the axis (`nextTo`), the default.
    NextTo,
    /// Not shown (`none`).
    None,
}

/// `ST_TickLblPos` (ECMA-376 Part 1, 21.2.3.48).
const LABEL_POSITION: &Values<LabelPosition> = &Values::new(&[
    own("high", LabelPosition::High),
    own("low", LabelPosition::Low),
    own("nextTo", LabelPosition::NextTo),
    own("none", LabelPosition::None),
]);

/// `ST_TickMark`, where an axis draws its tick marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TickMark {
    /// Across the axis line (`cross`).
    Cross,
    /// Inside the plot area (`in`).
    Inside,
    /// None (`none`).
    None,
    /// Outside the plot area (`out`).
    Outside,
}

/// `ST_TickMark` (ECMA-376 Part 1, 21.2.3.48 to 21.2.3.50, the simple types of the axes).
const TICK_MARK: &Values<TickMark> = &Values::new(&[
    own("cross", TickMark::Cross),
    own("in", TickMark::Inside),
    own("none", TickMark::None),
    own("out", TickMark::Outside),
]);

/// The axes of a chart that draw their major tick marks outside the plot area
/// (`c:majorTickMark val="out"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutsideTicks {
    /// The category axis, which draws them below itself at each edge of a category's band.
    pub category: bool,
    /// The value axis, which draws them left of itself at each label.
    pub value: bool,
}

/// The lines that a drawn chart takes from its elements, each in the look that
/// [`ElementLook::drawn`] gives it.
struct DrawnLines {
    /// The chart area: its outline and its fill.
    area: ShapeLook,
    /// The major gridlines of the value axis, or `None` without them.
    gridlines: Option<ShapeLook>,
    /// The minor gridlines of the value axis, or `None` without them.
    minor_gridlines: Option<ShapeLook>,
    /// The major gridlines of the category axis (or scatter chart's x axis), or `None` without
    /// them.
    x_gridlines: Option<ShapeLook>,
    /// The minor gridlines of a scatter chart's x axis, or `None` without them.
    x_minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis.
    axis: ShapeLook,
    /// The line of the value axis, without a line when the target does not draw it.
    value_axis: ShapeLook,
    /// The axes that draw their tick marks outside.
    ticks: OutsideTicks,
}

/// Parsed chart style metadata from `<c:style>` / `<c14:style>` elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChartStyleInfo {
    /// Normalized style number (`1..=48`; omitted defaults to `2`).
    pub(super) number: u32,
    /// `true` when the part writes a non-2 Office 2007 `<c:style>` without a `<c14:style>`
    /// override, which draws bare axes and gridlines in untinted `Dark1` (`#000000`).
    pub(super) legacy_lines: bool,
}

/// How bare chart lines (axes and gridlines) are colored under the chart style look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StyleLineMode {
    /// No style look applied to bare elements.
    None,
    /// Office 2010+ / default style look: `Dark1` tinted to `CHART_STYLE_LINE_TINT` (`#868686`).
    Tinted,
    /// Office 2007 non-2 `<c:style>` without `<c14:style>`: bare axes and gridlines use untinted
    /// `Dark1` (`#000000`), while the chart area border stays tinted.
    LegacyDarkAxes,
}

impl DrawnLines {
    /// The lines of a chart's `area`, of its `category` axis (its major gridlines when drawn,
    /// line, and tick marks) and of its `value` axis (its gridlines, line and tick marks): each
    /// element without properties in the style look when `style` is active, and the value axis'
    /// line and the tick marks only when the target draws them (`axis_lines`). Their warnings go
    /// to `warnings`.
    fn of(
        area: ElementLook,
        category: (
            Option<ElementLook>,
            Option<ElementLook>,
            ElementLook,
            Option<TickMark>,
        ),
        value: (
            Option<ElementLook>,
            Option<ElementLook>,
            ElementLook,
            Option<TickMark>,
        ),
        (axis_lines, style): (bool, StyleLineMode),
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Self {
        let mut drawn_with = |look: ElementLook, fill: Option<DrawColor>, tint: i64| {
            let geometry = if fill.is_some() {
                Geometry::Rect
            } else {
                Geometry::Line
            };
            let look = look.drawn_tinted(style, (geometry, fill), tint);
            warnings.extend(look.warnings, std::convert::identity);
            look.value
        };
        let area = drawn_with(
            area,
            Some(DrawColor::scheme(SchemeSlot::Light1)),
            CHART_STYLE_LINE_TINT,
        );
        let gridlines = value
            .0
            .map(|look| drawn_with(look, None, CHART_STYLE_LINE_TINT));
        let minor_gridlines = value
            .1
            .map(|look| drawn_with(look, None, CHART_STYLE_MINOR_GRID_TINT));
        let x_gridlines = category
            .0
            .map(|look| drawn_with(look, None, CHART_STYLE_LINE_TINT));
        let x_minor_gridlines = category
            .1
            .map(|look| drawn_with(look, None, CHART_STYLE_MINOR_GRID_TINT));
        let axis = drawn_with(category.2, None, CHART_STYLE_LINE_TINT);
        let value_axis = if axis_lines {
            drawn_with(value.2, None, CHART_STYLE_LINE_TINT)
        } else {
            ShapeLook::plain(Geometry::Line, None, None)
        };
        let outside = |marks: Option<TickMark>| axis_lines && marks == Some(TickMark::Outside);
        Self {
            area,
            gridlines,
            minor_gridlines,
            x_gridlines,
            x_minor_gridlines,
            axis,
            value_axis,
            ticks: OutsideTicks {
                category: outside(category.3),
                value: outside(value.3),
            },
        }
    }
}

/// The fills of the properties of a shape (`EG_FillProperties`, ECMA-376 Part 1, 20.1.8).
const FILLS: [&str; 6] = [
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

/// The look of a chart element as its properties (`c:spPr`) give it, and whether it has
/// properties: an element without them takes its chart style's look on a target that draws
/// the style look ([`ElementLook::drawn`]).
struct ElementLook {
    /// The look that its properties give, or the look without properties.
    look: Look<ShapeLook>,
    /// Whether the element has properties (`c:spPr`).
    written: bool,
}

impl ElementLook {
    /// The look of an element that draws no line, such as a deleted axis.
    fn none() -> Self {
        Self {
            look: Warned::new(
                ShapeLook::plain(Geometry::Line, None, None),
                Warnings::new(),
            ),
            written: true,
        }
    }

    /// The look that the element draws: its own, or, in the style look (`style`) for an
    /// element without properties, the theme's first line style in the text color tinted to
    /// [`CHART_STYLE_LINE_TINT`] (or untinted `Dark1` for axes/gridlines under
    /// [`StyleLineMode::LegacyDarkAxes`]), filled with `fill` or not filled, as a shape of
    /// `geometry`.
    fn drawn(
        self,
        style: StyleLineMode,
        (geometry, fill): (Geometry, Option<DrawColor>),
    ) -> Look<ShapeLook> {
        self.drawn_tinted(style, (geometry, fill), CHART_STYLE_LINE_TINT)
    }

    /// Like [`Self::drawn`], using linear-light tint `tint` for bare tinted lines (e.g.
    /// [`CHART_STYLE_LINE_TINT`] for axes/major gridlines, [`CHART_STYLE_MINOR_GRID_TINT`] for
    /// minor gridlines).
    fn drawn_tinted(
        self,
        style: StyleLineMode,
        (geometry, fill): (Geometry, Option<DrawColor>),
        tint: i64,
    ) -> Look<ShapeLook> {
        if self.written || style == StyleLineMode::None {
            return self.look;
        }
        let color = if fill.is_none() && style == StyleLineMode::LegacyDarkAxes {
            DrawColor::scheme(SchemeSlot::Dark1)
        } else {
            DrawColor::scheme(SchemeSlot::Dark1).tinted(tint)
        };
        // The first line style of the theme's format scheme.
        let look = ShapeLook::in_line_style(geometry, fill, (color, 1));
        Warned::new(look, Warnings::new())
    }
}

/// A data table (`c:dTable`) as read from the chart part before resolving against chart text and
/// chart style defaults.
struct DataTableMarkup {
    borders: DataTableBorders,
    keys: bool,
    border: ElementLook,
    size: Option<i64>,
    font: Option<FontRef>,
    fill: Look<Option<DrawColor>>,
    bold: Option<bool>,
    italic: Option<bool>,
}

impl DataTableMarkup {
    /// Reads `<c:dTable>` flags, border look (`c:spPr`), and text properties (`c:txPr`).
    fn read(reader: &mut PartReader, node: NodeId) -> Self {
        let doc = reader.doc;
        let run = default_run(doc, node);
        let missing = reader.missing_chart_flags();
        let shown = |name| Flag::of(doc, node, name).reads_on(missing, false);
        Self {
            borders: DataTableBorders {
                horz: shown("showHorzBorder"),
                vert: shown("showVertBorder"),
                outline: shown("showOutline"),
            },
            keys: shown("showKeys"),
            border: line_look(doc, node),
            size: text_size(reader, node),
            font: text_font(doc, node),
            fill: text_fill(doc, node),
            bold: run_flag(doc, run, "b"),
            italic: run_flag(doc, run, "i"),
        }
    }

    /// Resolves `self` against chart text defaults and `style`, appending any look/fill warnings.
    fn resolve(
        self,
        text: &ChartText,
        style: StyleLineMode,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> DataTable {
        let border = self.border.drawn(style, (Geometry::Line, None));
        extend_warnings(warnings, [border.warnings, self.fill.warnings]);
        DataTable {
            borders: self.borders,
            keys: self.keys,
            border: border.value,
            text_size: text.size(self.size),
            text_font: text.font(self.font),
            text_fill: self.fill.value,
            bold: self.bold.unwrap_or_else(|| text.bold.unwrap_or(false)),
            italic: self.italic.unwrap_or(false),
        }
    }
}

/// The legend of a chart (`c:legend`).
struct Legend {
    /// Where it stands (`c:legendPos`).
    position: LegendPosition,
    /// The size of its entries, in half-points, as [`text_size`] reads it.
    label_size: Option<i64>,
    /// The font of its entries, as [`text_font`] reads it.
    font: Option<FontRef>,
    /// The face of the complex script text of its entries, as [`text_complex_font`] reads it.
    complex_font: Option<FontRef>,
    /// The fill of its entries, as [`text_fill`] reads it.
    fill: Look<Option<DrawColor>>,
    /// What else its text sets.
    text: LegendText,
    /// Its manual layout (`c:layout`), when it has one.
    layout: Option<ManualLayout>,
    /// Whether `<c:overlay>` lays the legend over the plot area without reserving plot room.
    overlay: bool,
    /// Optional legend box fill and border (`c:spPr` of `c:legend`).
    box_look: Option<ShapeLook>,
}

impl Legend {
    /// Where the legend of the drawn case stands.
    const fn drawn_place(&self) -> LegendPlace {
        match self.position {
            LegendPosition::Bottom => LegendPlace::Bottom,
            LegendPosition::Top => LegendPlace::Top,
            LegendPosition::Left => LegendPlace::Left,
            LegendPosition::Right => LegendPlace::Right,
            LegendPosition::TopRight => LegendPlace::TopRight,
        }
    }
}

/// `ST_LegendPos`, where a chart's legend stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LegendPosition {
    /// Below the plot area (`b`).
    Bottom,
    /// At the top right corner (`tr`).
    TopRight,
    /// At the left (`l`).
    Left,
    /// At the right (`r`), the default.
    Right,
    /// Above the plot area (`t`).
    Top,
}

/// `ST_LegendPos` (ECMA-376 Part 1, 21.2.3.24).
const LEGEND_POSITION: &Values<LegendPosition> = &Values::new(&[
    own("b", LegendPosition::Bottom),
    own("tr", LegendPosition::TopRight),
    own("l", LegendPosition::Left),
    own("r", LegendPosition::Right),
    own("t", LegendPosition::Top),
]);

impl ChartModel {
    /// Reads a chart part whose plot area holds only bar and line groups, or gives why it has
    /// no model: a part without a plot area, a chart group of another kind, or a bar group
    /// without a direction that reads (`c:barDir`, which the schema requires).
    fn read(reader: &mut PartReader, space: NodeId) -> Result<Self, ChartReason> {
        let doc = reader.doc;
        let plot = doc
            .child(space, C, "chart")
            .and_then(|chart| doc.child(chart, C, "plotArea").map(|plot| (chart, plot)));
        let (chart, plot) = plot.ok_or(ChartReason::NoPlotArea)?;
        let groups: Vec<NodeId> = doc
            .child_elements(plot)
            .filter(|&node| {
                doc.element(node)
                    .is_some_and(|e| e.name.local.ends_with("Chart"))
            })
            .collect();
        let series: Vec<NodeId> = groups
            .iter()
            .flat_map(|&group| doc.child_elements(group).filter(|&n| doc.is(n, C, "ser")))
            .collect();
        let first_name = series.first().and_then(|&first| series_name(doc, first));
        let automatic = AutomaticTitle {
            series: series.len(),
            named: series
                .first()
                .is_some_and(|&first| doc.child(first, C, "tx").is_some()),
            marked: doc.child(chart, C, "autoTitleDeleted").is_some(),
        };
        let scene = (
            doc.child(chart, C, "view3D"),
            columns_3d::read_walls(doc, chart),
        );
        let groups = groups
            .into_iter()
            .map(|node| Group::read(reader, node, (&scene.0, &scene.1)))
            .collect::<Result<Vec<_>, _>>()?;
        let axes: Vec<(NodeId, AxisKind)> = doc
            .child_elements(plot)
            .filter_map(|node| {
                AXES.into_iter()
                    .find(|(name, _)| doc.is(node, C, name))
                    .map(|(_, kind)| (node, kind))
            })
            .collect();
        let axes = axes
            .into_iter()
            .map(|(node, kind)| Axis::read(reader, node, kind))
            .collect();
        let legend = doc
            .child(chart, C, "legend")
            .map(|node| read_legend_markup(reader, node));
        let plot_area_look = read_box_sppr(doc, plot);
        let area_props = doc.child(space, C, "spPr");
        let mut warnings = Warnings::new();
        let area = ShapeLook::read(doc, (area_props, None), &mut warnings);
        // F-Office does not draw a picture fill of a chart area, nor its shadow.
        if area.shadow().is_some() {
            warnings.push(DrawingMlWarning::FeatureNotSupported {
                feature: DrawingMlFeature::Shadow,
            });
        }
        warnings.extend(
            picture_fill_warning(doc, area_props),
            std::convert::identity,
        );
        let area = ElementLook {
            look: Warned::new(area, warnings),
            written: area_props.is_some(),
        };
        let space_size_hundredths = text_size_hundredths(reader, space);
        Ok(Self {
            style: read_style_info(doc, space),
            text: ChartText {
                size: space_size_hundredths.map(|h| h * HALF_POINTS_PER_POINT / PERCENT),
                size_hundredths: space_size_hundredths.filter(|&h| h > 0),
                font: text_font(doc, space),
                complex_font: text_complex_font(doc, space),
                bold: default_run(doc, space)
                    .and_then(|run| doc.attribute(run, None, "b"))
                    .map(f_office_drawingml::boolean),
                kern: default_run(doc, space).and_then(|run| reader.kerned_size(run)),
                styled: style_nodes(doc, space).any(|node| !doc.is(node, C, "style")),
            },
            groups,
            axes,
            legend,
            title: title(reader, chart, (automatic, first_name)),
            plot_layout: doc
                .child(plot, C, "layout")
                .and_then(|layout| doc.child(layout, C, "manualLayout"))
                .map(|manual| ManualLayout::read(reader, manual)),
            data_table: doc
                .child(plot, C, "dTable")
                .map(|table| DataTableMarkup::read(reader, table)),
            blanks: BlankPoints::read(doc, chart),
            area,
            plot_area_look,
            date_1904: Flag::of(doc, space, "date1904").is_on(),
        })
    }
}

/// Reads an element's optional `<c:spPr>` fill and line without emitting chart warnings.
fn read_box_sppr(doc: &Document, parent: NodeId) -> Option<ShapeLook> {
    doc.child(parent, C, "spPr")
        .map(|p| columns_area(ShapeLook::read(doc, (Some(p), None), &mut Warnings::new())))
}

/// Reads a `<c:legend>` element's placement, text style, manual layout, and box `<c:spPr>`.
fn read_legend_markup(reader: &mut PartReader, legend: NodeId) -> Legend {
    let doc = reader.doc;
    Legend {
        position: val_case(reader, legend, "legendPos", LEGEND_POSITION)
            .unwrap_or(LegendPosition::Right),
        label_size: text_size(reader, legend),
        font: text_font(doc, legend),
        complex_font: text_complex_font(doc, legend),
        fill: text_fill(doc, legend),
        text: LegendText::read(reader, legend),
        layout: doc
            .child(legend, C, "layout")
            .and_then(|layout| doc.child(layout, C, "manualLayout"))
            .map(|manual| ManualLayout::read(reader, manual)),
        overlay: Flag::of(doc, legend, "overlay").reads_on(reader.missing_chart_flags(), false),
        box_look: read_box_sppr(doc, legend),
    }
}

impl Group {
    /// Reads a chart group with the chart's view `view` and its floor and walls `walls`, or gives
    /// why it has no model: a group other than a bar (2-D or 3-D), line, scatter, pie or doughnut
    /// chart, or a bar chart without a direction that reads.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (&view, walls): (&Option<NodeId>, &Option<[WallLook; 3]>),
    ) -> Result<Self, ChartReason> {
        let doc = reader.doc;
        let series: Vec<NodeId> = doc
            .child_elements(node)
            .filter(|&n| doc.is(n, C, "ser"))
            .collect();
        let group_labels = doc.child(node, C, "dLbls");
        if doc.is(node, C, "lineChart") {
            let grouping = line_or_area_grouping(doc, node);
            let extras = LineExtrasMarkup::read(doc, node);
            let shows_markers =
                Flag::of(doc, node, "marker").reads_on(reader.missing_chart_flags(), false);
            let settings = series
                .iter()
                .map(|&ser| SeriesLine::read(reader, ser))
                .collect();
            let series = series
                .into_iter()
                .map(|ser| ChartSeries::read(reader, (ser, group_labels), line_of, "val"))
                .collect();
            return Ok(Self::Lines(Lines {
                grouping,
                extras,
                shows_markers,
                series,
                settings,
                ax_ids: axis_ids_of(doc, node),
            }));
        }
        if doc.is(node, C, "areaChart") {
            return Ok(Self::Areas(Areas::read(
                reader,
                node,
                (series, group_labels),
            )));
        }
        if doc.is(node, C, "scatterChart") {
            return Ok(Self::Scatter(Scatter::read(
                reader,
                node,
                (series, group_labels),
            )));
        }
        if doc.is(node, C, "pieChart") || doc.is(node, C, "pie3DChart") {
            return Ok(Self::Pie(pie::PieGroup::read(
                reader,
                node,
                (series, group_labels),
                view,
            )));
        }
        if doc.is(node, C, "doughnutChart") {
            return Ok(Self::Doughnut(pie::DoughnutGroup::read(
                reader,
                node,
                (series, group_labels),
            )));
        }
        let solid = doc
            .is(node, C, "bar3DChart")
            .then(|| columns_3d::Solid::read(reader, node, (view, walls.clone())));
        if !doc.is(node, C, "barChart") && solid.is_none() {
            return Err(ChartReason::OtherGroup);
        }
        let direction =
            val_case(reader, node, "barDir", BAR_DIRECTION).ok_or(ChartReason::NoBarDirection)?;
        let grouping =
            val_case(reader, node, "grouping", BAR_GROUPING).unwrap_or(BarGrouping::Clustered);
        let mut percent = |name: &str, default: i64| {
            read_value(reader, node, name, f_office_drawingml::chart_percent).unwrap_or(default)
        };
        let (gap, overlap) = (
            percent("gapWidth", CHART_GAP_WIDTH),
            percent("overlap", CHART_OVERLAP),
        );
        let uniform_colors =
            !Flag::of(doc, node, "varyColors").reads_on(reader.missing_chart_flags(), true);
        let series = series
            .into_iter()
            .map(|ser| {
                let mut s =
                    ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val");
                s.point_fills = pie::point_fills_of(reader, ser);
                s
            })
            .collect();
        Ok(Self::Bars(Bars {
            direction,
            grouping,
            gap,
            overlap,
            uniform_colors,
            series,
            solid,
        }))
    }
}

impl Scatter {
    /// Reads the scatter group `node`, whose series are `series` and whose data labels are
    /// `group_labels`.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let x_formats = series
            .iter()
            .map(|&ser| {
                let format = cache_format(doc, ser, "xVal");
                let points = cache_point_formats(doc, ser, "xVal", &format);
                (format, points)
            })
            .collect();
        let x_values = series
            .iter()
            .map(|&ser| cached_values(reader, ser, "xVal").full())
            .collect();
        let settings = series
            .iter()
            .map(|&ser| SeriesLine::read(reader, ser))
            .collect();
        let series = series
            .into_iter()
            .map(|ser| ChartSeries::read(reader, (ser, group_labels), line_of, "yVal"))
            .collect();
        Self {
            style: val_case(reader, node, "scatterStyle", SCATTER_STYLE),
            uniform_colors: !Flag::of(reader.doc, node, "varyColors")
                .reads_on(reader.missing_chart_flags(), true),
            lines: Lines {
                grouping: Some(BarStacking::Clustered),
                extras: LineExtrasMarkup::default(),
                shows_markers: true,
                series,
                settings,
                ax_ids: Vec::new(),
            },
            x_values,
            x_formats,
        }
    }

    /// The group and the series of a drawn case, with the format of the series' cached x
    /// values, General only when every series' is, or why the group is not a drawn case's: a
    /// style other than straight lines and markers, or than smooth lines and markers on a target
    /// that draws smooth lines (`rules`), colors that vary, a trendline or error bars on a
    /// target that draws none, a series without an x value for each of its values or with one below zero, or
    /// lines that are not a drawn case's ([`Lines::drawn`]), where a series whose line has no
    /// fill draws its markers alone.
    fn drawn(
        mut self,
        palette: Option<StylePalette>,
        rules: PlotRules,
    ) -> Result<(ChartGroup, Vec<ChartSeries>, FormatCode), ChartReason> {
        meets([
            (
                match self.style {
                    Some(ScatterStyle::LineMarker) => true,
                    Some(ScatterStyle::SmoothMarker) => rules.draws_smooth_lines(),
                    _ => false,
                },
                ChartReason::ScatterStyle,
            ),
            (self.uniform_colors, ChartReason::VariedColors),
            (
                self.lines.series.iter().all(|series| {
                    (series.trendlines.is_empty() || rules.draws_trendlines())
                        && (series.error_bars.is_empty() || rules.draws_style_look())
                }),
                ChartReason::SeriesExtras,
            ),
        ])?;
        let x_values: Vec<Vec<Decimal>> = self
            .x_values
            .into_iter()
            .collect::<Option<_>>()
            .ok_or(ChartReason::SeriesValues)?;
        meets([
            (
                x_values
                    .iter()
                    .zip(&self.lines.series)
                    .all(|(xs, series)| match &series.values {
                        CachedValues::Points(ys) => ys.len() == xs.len(),
                        CachedValues::Uncached | CachedValues::Unread => true,
                    }),
                ChartReason::SeriesLengths,
            ),
            (
                !x_values.iter().flatten().any(|x| x.digits.is_negative()),
                ChartReason::NegativeValue,
            ),
        ])?;
        let sources = self.x_formats.iter();
        let x_texts = (self.lines.series.iter_mut().zip(&x_values).zip(sources))
            .filter(|_| rules.draws_scatter_labels())
            .map(|((series, xs), (format, points))| {
                let texts = series.labels.x_texts(xs, (format, points), rules);
                if texts.is_none() {
                    series.labels = LabelMarkup::Other;
                }
                texts.unwrap_or_default()
            })
            .collect();
        let x_format = self
            .x_formats
            .into_iter()
            .map(|(format, _)| format)
            .find(|format| !format.is_general())
            .unwrap_or_else(FormatCode::general);
        let mut unused = Warnings::new();
        let ResolvedLines { looks, series, .. } =
            self.lines
                .drawn(palette, HiddenLine::MarkersAlone, rules, &mut unused)?;
        Ok((
            ChartGroup::Scatter {
                looks,
                x_values,
                x_texts,
                x_scale: SetScale::default(),
            },
            series,
            x_format,
        ))
    }
}

/// The line (`a:ln`) of a line or scatter series' properties `props`, whose solid fill is the
/// series' color.
fn line_of(doc: &Document, props: NodeId) -> Option<NodeId> {
    doc.child(props, A, "ln")
}

impl ChartSeries {
    /// Reads a series `ser` of a group whose data labels are `group_labels`, whose color is
    /// the solid fill of the element that `colored` finds in its properties (`c:spPr`): the
    /// properties themselves for bars, their line for lines, and whose values are in its child
    /// `values`: `c:val`, or `c:yVal` in a scatter group.
    fn read(
        reader: &mut PartReader,
        (ser, group_labels): (NodeId, Option<NodeId>),
        colored: fn(&Document, NodeId) -> Option<NodeId>,
        values: &str,
    ) -> Self {
        let doc = reader.doc;
        let mut warnings = Warnings::new();
        let colored_element = doc
            .child(ser, C, "spPr")
            .and_then(|props| colored(doc, props));
        let fill_written = colored_element.is_some_and(|element| {
            FILLS
                .iter()
                .any(|name| doc.child(element, A, name).is_some())
        });
        let no_fill =
            colored_element.is_some_and(|element| doc.child(element, A, "noFill").is_some());
        let fill = colored_element
            .and_then(|element| doc.child(element, A, "solidFill"))
            .and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
        let gradient = colored_element
            .filter(|_| fill.is_none())
            .and_then(|element| doc.child(element, A, "gradFill"))
            .and_then(|gradient| LinearGradient::read(doc, gradient, &mut warnings));
        let pattern = colored_element
            .filter(|_| fill.is_none() && gradient.is_none())
            .and_then(|element| doc.child(element, A, "pattFill"))
            .and_then(|patt| PatternFill::read(doc, patt, &mut warnings));
        let index = read_value(reader, ser, "idx", point_number);
        let format = cache_format(doc, ser, values);
        let point_formats = cache_point_formats(doc, ser, values, &format);
        let labels = label_markup(
            reader,
            doc.child(ser, C, "dLbls").or(group_labels),
            &format,
            &point_formats,
        );
        let outline = doc
            .child(ser, C, "spPr")
            .filter(|&props| {
                doc.child(props, A, "ln")
                    .is_some_and(|ln| doc.child(ln, A, "noFill").is_none())
            })
            .map(|props| ShapeLook::read_line(doc, Some(props), &mut Warnings::new()));
        let shadow = doc.child(ser, C, "spPr").and_then(|props| {
            f_office_drawingml::effect::effects(doc, props, &mut Warnings::new())
        });
        Self {
            index,
            fill: Warned::new(fill, warnings),
            gradient,
            pattern,
            fill_written,
            no_fill,
            point_fills: Vec::new(),
            outline,
            shadow,
            error_bars: error_bars::ErrorBarsMarkup::read_all(reader, ser),
            trendlines: trendlines::TrendlineMarkup::read_all(reader, ser),
            name: series_name(doc, ser),
            values: cached_values(reader, ser, values),
            format,
            point_formats,
            categories: category_texts(reader, ser),
            labels,
        }
    }
}

impl SeriesLine {
    /// Reads what the series `ser` of a line chart sets of its line and its points.
    fn read(reader: &mut PartReader, ser: NodeId) -> Self {
        let marker = SeriesMarker::read(reader, ser);
        let doc = reader.doc;
        let styled = doc.child(ser, C, "spPr").is_none();
        let ln = doc
            .child(ser, C, "spPr")
            .and_then(|props| doc.child(props, A, "ln"));
        let width = ln
            .and_then(|ln| doc.attribute(ln, None, "w"))
            .and_then(|w| w.parse::<i64>().ok())
            .and_then(Length::from_emus);
        let ends = ln.map_or(LineEnds::Other, |ln| LineEnds::read(doc, ln));
        let dash = ln.map_or(SeriesDash::Solid, |ln| SeriesDash::read(doc, ln));
        let smooth = Flag::of(doc, ser, "smooth").reads_on(reader.missing_chart_flags(), false);
        Self {
            styled,
            width,
            ends,
            dash,
            hidden: ln.is_some_and(|ln| doc.child(ln, A, "noFill").is_some()),
            marker,
            smooth,
        }
    }
}

impl SeriesLine {
    /// The width and the dash with which the target draws this series' line under `rules`, or
    /// why it leaves the group out: under [`PlotRules::fills_line_strokes`], a width, a cap or a
    /// join that the line leaves out is the chart style's, and a preset dash is drawn; else the
    /// line needs its width, round caps, round joins and no dash.
    fn stroke(&self, rules: PlotRules) -> Result<(StyleWidth, Option<LineDash>), ChartReason> {
        let fills = rules.fills_line_strokes();
        let width = match (self.width, fills) {
            (Some(width), _) => StyleWidth::Set(width),
            (None, true) => StyleWidth::Automatic,
            (None, false) => return Err(ChartReason::LineLook),
        };
        let ends = match self.ends {
            LineEnds::Round => true,
            LineEnds::Unwritten => fills,
            LineEnds::Other => false,
        };
        let dash = match self.dash {
            SeriesDash::Solid => None,
            SeriesDash::Preset(dash) if fills => Some(dash),
            SeriesDash::Preset(_) | SeriesDash::Other => return Err(ChartReason::LineLook),
        };
        if ends {
            Ok((width, dash))
        } else {
            Err(ChartReason::LineLook)
        }
    }
}

impl LineEnds {
    /// Reads the cap and the join of the series line `ln`.
    fn read(doc: &Document, ln: NodeId) -> Self {
        let cap = doc.attribute(ln, None, "cap");
        let joins = ["round", "miter", "bevel"].map(|join| doc.child(ln, A, join).is_some());
        match (cap, joins) {
            (Some("rnd"), [true, false, false]) => Self::Round,
            (None | Some("rnd"), [_, false, false]) => Self::Unwritten,
            _ => Self::Other,
        }
    }
}

impl SeriesDash {
    /// Reads the dash of the series line `ln`.
    fn read(doc: &Document, ln: NodeId) -> Self {
        if doc.child(ln, A, "custDash").is_some() {
            return Self::Other;
        }
        doc.child(ln, A, "prstDash")
            .and_then(|dash| doc.attribute(dash, None, "val"))
            .map_or(Self::Solid, |val| {
                PRESET_DASHES
                    .find(val)
                    .map_or(Self::Other, |(dash, _, _)| *dash)
            })
    }
}

impl SeriesMarker {
    /// The marker that the series at `index` in its group draws, whose line is the chart
    /// style's and whose group shows markers as `(styled, shown)` say, with the chart style's
    /// parts for the parts that it leaves out when `fills` holds
    /// ([`PlotRules::fills_marker_looks`]), or why its group is left out: markers that F-Office
    /// does not draw, or the style's symbols of more series than [`AUTOMATIC_SYMBOLS`] holds.
    fn marker(
        &self,
        index: usize,
        (styled, shown): (bool, bool),
        fills: bool,
    ) -> Result<Option<Marker>, ChartReason> {
        let style_symbol = || {
            AUTOMATIC_SYMBOLS
                .get(index)
                .copied()
                .ok_or(ChartReason::StyleColors)
        };
        match self {
            Self::None => Ok(None),
            Self::Styled if styled && shown => Ok(Some(Marker {
                symbol: style_symbol()?,
                size: None,
                fill: None,
                gradient: None,
                outline: Some(MarkerOutline::STYLE),
            })),
            Self::Drawn { symbol, size, look } => {
                let symbol = match symbol {
                    Some(symbol) => *symbol,
                    None if fills => style_symbol()?,
                    None => return Err(ChartReason::LineMarkers),
                };
                let (fill, gradient, outline) = match look {
                    Some(look) => look.parts(fills).ok_or(ChartReason::LineMarkers)?,
                    None if styled || fills => (None, None, Some(MarkerOutline::STYLE)),
                    None => return Err(ChartReason::LineMarkers),
                };
                Ok(Some(Marker {
                    symbol,
                    size: *size,
                    fill,
                    gradient,
                    outline,
                }))
            }
            Self::Styled | Self::Other => Err(ChartReason::LineMarkers),
        }
    }

    /// Reads the `c:marker` of the series `ser`.
    fn read(reader: &mut PartReader, ser: NodeId) -> Self {
        let Some(marker) = reader.doc.child(ser, C, "marker") else {
            return Self::Styled;
        };
        let symbol = match val_case(reader, marker, "symbol", MARKER_SYMBOLS) {
            Some(SymbolCase::Drawn(symbol)) => Some(symbol),
            Some(SymbolCase::Hidden) => return Self::None,
            Some(SymbolCase::Other) => return Self::Other,
            None => None,
        };
        let size = read_value(reader, marker, "size", |v| v.parse::<i64>().ok())
            .and_then(Length::from_points);
        let doc = reader.doc;
        let Some(props) = doc.child(marker, C, "spPr") else {
            return Self::Drawn {
                symbol,
                size,
                look: None,
            };
        };
        let mut warnings = Warnings::new();
        let solid = |doc: &Document, node: NodeId, warnings: &mut Warnings<_>| {
            doc.child(node, A, "solidFill")
                .and_then(|solid| DrawColor::read(doc, solid, warnings))
        };
        let fill = solid(doc, props, &mut warnings);
        let grad_node = doc.child(props, A, "gradFill");
        let gradient = fill
            .is_none()
            .then(|| grad_node.and_then(|g| LinearGradient::read(doc, g, &mut warnings)))
            .flatten();
        if grad_node.is_some() && gradient.is_none() {
            return Self::Other;
        }
        let outline = match doc.child(props, A, "ln") {
            None => WrittenOutline::Unwritten,
            Some(ln) if doc.child(ln, A, "noFill").is_some() => WrittenOutline::Hidden,
            Some(ln) => {
                let Some(color) = solid(doc, ln, &mut warnings) else {
                    return Self::Other;
                };
                let width = doc
                    .attribute(ln, None, "w")
                    .and_then(|w| w.parse::<i64>().ok())
                    .and_then(Length::from_emus);
                WrittenOutline::Solid(color, width)
            }
        };
        // Only a solid or linear gradient fill and an outline: no effect, 3-D look or other fill.
        let plain = doc.child_elements(props).all(|child| {
            doc.is(child, A, "solidFill")
                || (doc.is(child, A, "gradFill") && gradient.is_some())
                || doc.is(child, A, "ln")
                || doc.is(child, A, "effectLst") && doc.child_elements(child).next().is_none()
        });
        if !plain || !warnings.is_empty() {
            return Self::Other;
        }
        Self::Drawn {
            symbol,
            size,
            look: Some(MarkerLook {
                fill,
                gradient,
                outline,
            }),
        }
    }
}

/// Resolved line group output returned by [`Lines::drawn`] and [`Lines::drawn_with`].
struct ResolvedLines {
    looks: Vec<LineLook>,
    stacking: BarStacking,
    extras: Option<Box<LineExtras>>,
    series: Vec<ChartSeries>,
}

impl Lines {
    /// The look of each series of a drawn case, with the chart style's colors given to the
    /// series that set none, or why the group is not a drawn case's: no series, stacked lines,
    /// up-down bars (or drop / high-low lines on a target without style look or with unsupported
    /// stroke features), a smoothed line on a target that does not draw smooth lines (`rules`,
    /// [`PlotRules::draws_smooth_lines`]), a line whose stroke the target does not draw
    /// ([`SeriesLine::stroke`]), markers that F-Office does not draw or that leave out a part
    /// that the target does not fill ([`PlotRules::fills_marker_looks`]), the style's colors in a
    /// group of more than the six [`ACCENTS`], or a series without properties in a chart that
    /// names a chart style other than style 2 (`default_style` false). A series whose line has
    /// no fill draws what `hidden` says; drawing its markers alone, it takes their fill as its
    /// color.
    fn drawn(
        self,
        palette: Option<StylePalette>,
        hidden: HiddenLine,
        rules: PlotRules,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ResolvedLines, ChartReason> {
        self.drawn_with(palette, hidden, rules, None, warnings)
    }

    /// Resolves a line group, optionally using `(offset, total)` from a combination chart so
    /// bare styled series index into `style_color_for` by `c:idx` across the combined series
    /// count.
    fn drawn_with(
        mut self,
        palette: Option<StylePalette>,
        hidden: HiddenLine,
        rules: PlotRules,
        combo_colors: Option<(usize, usize)>,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ResolvedLines, ChartReason> {
        if self.series.is_empty() {
            return Err(ChartReason::NoSeries);
        }
        let stacking = rules
            .bar_stacking(self.grouping)
            .map_err(|_| ChartReason::StackedLines)?;
        let extras = self
            .extras
            .resolve(rules.draws_style_look() && combo_colors.is_none(), warnings)?;
        if !rules.draws_smooth_lines() && self.settings.iter().any(|line| line.smooth) {
            return Err(ChartReason::SmoothLines);
        }
        let count = self.series.len();
        let mut looks = Vec::with_capacity(count);
        for (index, (line, series)) in self.settings.iter().zip(&mut self.series).enumerate() {
            let (style_index, style_count) = match combo_colors {
                Some((offset, total)) => (series.index.unwrap_or(offset + index), total),
                None => (index, count),
            };
            let (width, dash) = if line.styled {
                let palette = palette.ok_or(ChartReason::ChartStyle)?;
                let color = style_color_for(palette, style_index, style_count)
                    .ok_or(ChartReason::StyleColors)?;
                series.fill = Warned::new(Some(color), Warnings::new());
                (Some(StyleWidth::Automatic), None)
            } else if line.hidden && hidden == HiddenLine::MarkersAlone {
                (None, None)
            } else {
                let (width, dash) = line.stroke(rules)?;
                (Some(width), dash)
            };
            let bare_hidden = line.hidden && hidden == HiddenLine::MarkersAlone;
            let marker = line.marker.marker(
                style_index,
                (
                    line.styled || (bare_hidden && rules.fills_marker_looks()),
                    self.shows_markers,
                ),
                rules.fills_marker_looks(),
            )?;
            if width.is_none() {
                let mut fill = marker.as_ref().and_then(|marker| {
                    marker
                        .fill
                        .clone()
                        .or_else(|| marker.outline.as_ref().and_then(|o| o.color.clone()))
                });
                if fill.is_none() && marker.is_some() && rules.fills_marker_looks() {
                    let palette = palette.ok_or(ChartReason::ChartStyle)?;
                    fill = Some(
                        style_color_for(palette, style_index, style_count)
                            .ok_or(ChartReason::StyleColors)?,
                    );
                }
                series.fill = Warned::new(fill, Warnings::new());
                series.no_fill = series.fill.value.is_none() && marker.is_none();
            }
            let form = if line.smooth {
                LineForm::Smooth
            } else {
                LineForm::Straight
            };
            let compound = rules.compound_line(
                series
                    .outline
                    .as_ref()
                    .map_or(CompoundLine::Single, |outline| outline.compound),
            );
            looks.push(LineLook {
                width,
                marker,
                form,
                dash,
                compound,
            });
        }
        Ok(ResolvedLines {
            looks,
            stacking,
            extras,
            series: self.series,
        })
    }
}

/// The series/slice color palette of a supported Office chart style (`1..=8`, `17..=24`,
/// `25..=32` and their Office 2010 `c14:style` counterparts `101..=108`, `117..=124`, `125..=132`,
/// plus omitted style = style 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StylePalette {
    /// Column 0 (`1, 17, 25`): monochrome `dk1` cycling [`CHART_STYLE_DARK_TINTS`] across cycles
    /// of six with the lightness ramp.
    DarkMono,
    /// Column 1 (`2, 18, 26`, or omitted): colorful six-accent cycle (`ACCENTS`) across cycles of
    /// six with the lightness ramp.
    Colorful,
    /// Columns 2–7 (`3..=8, 19..=24, 27..=32`): single theme accent stepped linearly across all
    /// items with the lightness ramp.
    AccentMono(SchemeSlot),
}

impl StylePalette {
    /// Resolves a normalized Office chart style number (`1..=48`) into its color palette when the
    /// target supports that style. Without `draws_style_look`, only style 2 resolves (`Colorful`).
    /// Under `draws_style_look`, flat white-background rows 0, 2, and 3 (`1..=8`, `17..=24`,
    /// `25..=32`) resolve by column `(n - 1) % 8`.
    pub(super) fn of(style_number: Option<u32>, draws_style_look: bool) -> Option<Self> {
        let number = style_number?;
        if !draws_style_look {
            return (number == 2).then_some(Self::Colorful);
        }
        let zero_based = number.checked_sub(1)?;
        if !CHART_STYLE_FLAT_ROWS.contains(&(zero_based / CHART_STYLE_COLUMNS)) {
            return None;
        }
        match zero_based % CHART_STYLE_COLUMNS {
            0 => Some(Self::DarkMono),
            1 => Some(Self::Colorful),
            col => ACCENTS
                .get(usize::try_from(col - 2).ok()?)
                .copied()
                .map(Self::AccentMono),
        }
    }
}

/// Applies the linear-light shade/tint step `step` (whole percent around 100%) to `color`.
fn apply_style_step(color: DrawColor, step: i64) -> DrawColor {
    match step.cmp(&PERCENT) {
        std::cmp::Ordering::Less => color.shaded(step * THOUSANDTHS),
        std::cmp::Ordering::Equal => color,
        std::cmp::Ordering::Greater => color.tinted((2 * PERCENT - step) * THOUSANDTHS),
    }
}

/// Whole-percent step `floor + 2 * (100 - floor) * (index + 1) / (count + 1)` across `count`
/// ramp slots (`floor = CHART_STYLE_SHADE_FLOOR = 30`).
fn style_ramp_step(index: usize, count: usize) -> Option<i64> {
    let idx = i64::try_from(index).ok()?;
    let total = i64::try_from(count).ok()?;
    let span = 2 * (PERCENT - CHART_STYLE_SHADE_FLOOR);
    Some(CHART_STYLE_SHADE_FLOOR + span.checked_mul(idx + 1)? / (total + 1))
}

/// The color that `palette` gives item `index` of a group of `count` items (series or slices).
pub(super) fn style_color_for(
    palette: StylePalette,
    index: usize,
    count: usize,
) -> Option<DrawColor> {
    if count == 0 {
        return None;
    }
    let accents = ACCENTS.len();
    match palette {
        StylePalette::Colorful => {
            let slot = *ACCENTS.get(index % accents)?;
            let step = style_ramp_step(index / accents, count / accents + 1)?;
            Some(apply_style_step(DrawColor::scheme(slot), step))
        }
        StylePalette::DarkMono => {
            let tint = *CHART_STYLE_DARK_TINTS.get(index % accents)?;
            let base = DrawColor::scheme(SchemeSlot::Dark1).tinted(tint * THOUSANDTHS);
            let step = style_ramp_step(index / accents, count / accents + 1)?;
            Some(apply_style_step(base, step))
        }
        StylePalette::AccentMono(slot) => {
            let step = style_ramp_step(index, count)?;
            Some(apply_style_step(DrawColor::scheme(slot), step))
        }
    }
}

/// The color that chart style 2 gives item `index` of a group of `count` items.
#[cfg(test)]
fn style_color(index: usize, count: usize) -> Option<DrawColor> {
    style_color_for(StylePalette::Colorful, index, count)
}

/// Reads the normalized Office chart style (`1..=48`) and legacy-line flag from `space`:
/// `c:style` takes `1..=48`, Office 2010 `c14:style` takes `101..=148` (mapped to `1..=48`), and
/// an omitted style defaults to `2`. Returns `None` if any style node is out of range or two
/// nodes disagree.
fn read_style_info(doc: &Document, space: NodeId) -> Option<ChartStyleInfo> {
    let mut found: Option<u32> = None;
    let mut has_c14 = false;
    let mut has_plain = false;
    for node in style_nodes(doc, space) {
        let raw = doc.attribute(node, None, "val")?.parse::<u32>().ok()?;
        let normalized = if doc.is(node, C, "style") {
            has_plain = true;
            (1..=CHART_STYLE_MAX).contains(&raw).then_some(raw)?
        } else {
            has_c14 = true;
            raw.checked_sub(CHART_STYLE_C14_OFFSET)
                .filter(|n| (1..=CHART_STYLE_MAX).contains(n))?
        };
        if let Some(prev) = found
            && prev != normalized
        {
            return None;
        }
        found = Some(normalized);
    }
    let number = found.unwrap_or(2);
    Some(ChartStyleInfo {
        number,
        legacy_lines: has_plain && !has_c14 && number != 2,
    })
}

/// The elements that name the chart style of the chart space `space`: its `style` children and
/// those of the branches of its `mc:AlternateContent`, in any namespace.
fn style_nodes(doc: &Document, space: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let alternates = doc
        .child_elements(space)
        .filter(|&node| {
            doc.element(node)
                .is_some_and(|e| e.name.local == "AlternateContent")
        })
        .flat_map(|alternate| doc.child_elements(alternate))
        .flat_map(|branch| doc.child_elements(branch));
    doc.child_elements(space)
        .chain(alternates)
        .filter(|&node| doc.element(node).is_some_and(|e| e.name.local == "style"))
}

/// The theme's accents, which the chart's style gives its series in turn.
const ACCENTS: [SchemeSlot; 6] = [
    SchemeSlot::Accent1,
    SchemeSlot::Accent2,
    SchemeSlot::Accent3,
    SchemeSlot::Accent4,
    SchemeSlot::Accent5,
    SchemeSlot::Accent6,
];

impl Axis {
    /// Reads an axis of the kind `kind`.
    fn read(reader: &mut PartReader, node: NodeId, kind: AxisKind) -> Self {
        let doc = reader.doc;
        let scaling = doc.child(node, C, "scaling");
        let mut bound =
            |name: &str| scaling.and_then(|s| read_value(reader, s, name, Decimal::parse));
        let (min, max, log_base) = (bound("min"), bound("max"), bound("logBase"));
        let orientation = scaling
            .and_then(|s| val_case(reader, s, "orientation", ORIENTATION))
            .unwrap_or(Orientation::MinMax);
        let (display_units, unit_label) = DisplayUnits::read(reader, node).unzip();
        Self {
            kind,
            id: value(doc, node, "axId").map(str::to_owned),
            place: val_case(reader, node, "axPos", AXIS_PLACE),
            minor_gridlines: doc
                .child(node, C, "minorGridlines")
                .map(|lines| line_look(doc, lines)),
            deleted: Flag::of(doc, node, "delete").reads_on(reader.missing_chart_flags(), false),
            scaling: Scaling {
                min,
                max,
                log_base,
                orientation,
            },
            major_unit: read_value(reader, node, "majorUnit", Decimal::parse),
            minor_unit: read_value(reader, node, "minorUnit", Decimal::parse),
            labels: val_case(reader, node, "tickLblPos", LABEL_POSITION)
                .unwrap_or(LabelPosition::NextTo),
            label_skip: read_value(reader, node, "tickLblSkip", f_office_drawingml::integer)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&n| n >= 1),
            label_rotation: text_rotation(doc, node),
            label_size: text_size(reader, node),
            label_font: text_font(doc, node),
            label_complex_font: text_complex_font(doc, node),
            label_emphasis: Emphasis::read(doc, node),
            label_fill: text_fill(doc, node),
            gridlines: doc
                .child(node, C, "majorGridlines")
                .map(|lines| line_look(doc, lines)),
            line: line_look(doc, node),
            tick_marks: val_case(reader, node, "majorTickMark", TICK_MARK),
            crosses: if doc.child(node, C, "crossesAt").is_some() {
                Crossing::At(read_value(reader, node, "crossesAt", Decimal::parse))
            } else {
                val_case(reader, node, "crosses", CROSSES).unwrap_or(Crossing::AutoZero)
            },
            title: doc
                .child(node, C, "title")
                .map(|title| shown_title(reader, title, OwnText::Undrawn)),
            own_format: own_format(doc, node),
            raw_format: date_axis::axis_num_fmt(doc, node),
            base_time_unit: date_axis::read_time_unit(reader, node, "baseTimeUnit"),
            major_time_unit: date_axis::read_time_unit(reader, node, "majorTimeUnit"),
            display_units,
            unit_label: unit_label.flatten(),
            no_multi_lvl_lbl: Flag::of(doc, node, "noMultiLvlLbl")
                .reads_on(reader.missing_chart_flags(), false),
            cross_between: doc
                .child(node, C, "crossBetween")
                .and_then(|child| doc.attribute(child, None, "val"))
                .and_then(|v| match v {
                    "midCat" => Some(true),
                    "between" => Some(false),
                    _ => None,
                }),
        }
    }
}

impl ManualLayout {
    /// Reads a manual layout.
    fn read(reader: &mut PartReader, node: NodeId) -> Self {
        let target =
            val_case(reader, node, "layoutTarget", LAYOUT_TARGET).unwrap_or(LayoutTarget::Outer);
        let mut mode =
            |name: &str| val_case(reader, node, name, LAYOUT_MODE).unwrap_or(LayoutMode::Factor);
        let (modes, size_modes) = (
            [mode("xMode"), mode("yMode")],
            [mode("wMode"), mode("hMode")],
        );
        let edges = ["x", "y", "w", "h"].map(|name| read_value(reader, node, name, Decimal::parse));
        Self {
            target,
            modes,
            size_modes,
            edges,
        }
    }

    /// The box `x`, `y`, `w` and `h` in the edge mode, whose width and height count as parts of
    /// the chart's size and are above zero, or `None` for any other layout.
    fn edge_box(&self) -> Option<LayoutBox> {
        if self.modes != [LayoutMode::Edge; 2] || self.size_modes != [LayoutMode::Factor; 2] {
            return None;
        }
        let [x, y, w, h] = self.edges;
        Some(LayoutBox {
            x: x?,
            y: y?,
            w: w.filter(|w| w.is_positive())?,
            h: h.filter(|h| h.is_positive())?,
        })
    }

    /// The box of a plot area in the edge mode ([`Self::edge_box`]), or `None` for any other
    /// layout.
    fn plot_layout(&self) -> Option<PlotLayout> {
        Some(PlotLayout {
            inner: self.target == LayoutTarget::Inner,
            edges: self.edge_box()?,
        })
    }

    /// The top left corner `x` and `y` in the edge mode of a layout that sets no width and no
    /// height, the layout of a title, or `None` for any other layout.
    fn corner(&self) -> Option<LayoutCorner> {
        let [x, y, w, h] = self.edges;
        if self.modes != [LayoutMode::Edge; 2] || w.is_some() || h.is_some() {
            return None;
        }
        Some(LayoutCorner { x: x?, y: y? })
    }

    /// The box of a legend: [`LegendBox::Manual`] in the edge mode ([`Self::edge_box`]), else
    /// [`LegendBox::Other`].
    fn legend_box(&self) -> LegendBox {
        self.edge_box().map_or(LegendBox::Other, LegendBox::Manual)
    }
}

/// Where a plot area of the manual layout `layout` stands: automatic without one, the layout's
/// box in the edge mode ([`ManualLayout::plot_layout`]), and another place for any other layout.
fn plot_place(layout: Option<&ManualLayout>) -> PlotPlace {
    layout.map_or(PlotPlace::Automatic, |manual| {
        manual
            .plot_layout()
            .map_or(PlotPlace::Other, PlotPlace::Manual)
    })
}

impl Part {
    /// The part that F-Office can draw of a chart, with the warnings of its looks: one
    /// clustered column chart (a bar group with `c:barDir val="col"` and `c:grouping
    /// val="clustered"`) with one category axis and one value axis that are both shown with
    /// their labels next to them, the value axis running from its lowest value without a
    /// logarithm, with a major unit above zero and a set minimum below a set maximum, series
    /// with a solid fill and cached values for every category, not all zero, and labels of one
    /// size on both axes and in the legend. The legend stands at the bottom, the top, the left
    /// or the right, or the chart has none; and the chart's own title is shown, or the
    /// automatic one is deleted. Any other chart gives the reason of the first of these
    /// conditions that it does not meet. Which of these charts a target draws, and which rule
    /// places its plot area, its quirk `ChartPlotArea` says ([`PlotRules::rule`]). On a target
    /// that draws the style look (`rules`, [`PlotRules::draws_style_look`]), a chart that names
    /// no chart style or style 2 draws its elements without properties in that look, and
    /// every chart draws its value axis' line and its tick marks outside the axes. A chart that
    /// shows a data table, which F-Office does not draw, gives [`ChartReason::DataTable`] when
    /// it meets every other condition.
    fn of(chart: ChartModel, rules: PlotRules) -> Result<Look<Self>, ChartReason> {
        let (axis_lines, line_palette, style_palette, style) =
            chart_style_modes(chart.style, rules);
        let mut warnings = Warnings::new();
        let mut resolved = drawn_group(
            chart.groups,
            &chart.axes,
            (line_palette, style_palette),
            rules,
            &mut warnings,
        )?;
        omit_uncached_series(&mut resolved.group, &mut resolved.series, rules)?;
        let (category_axis, value_axis, secondary_val_axis, axis_text) = drawn_axes(
            chart.axes,
            (&mut resolved.group, &resolved.line_ax_ids, &resolved.series),
            (&chart.text, rules),
        )?;
        let legend = drawn_legend(chart.legend, &chart.text);
        group_limits(resolved.x_format.as_ref(), &category_axis)?;
        let secondary_axis = build_secondary_axis(
            secondary_val_axis,
            (&resolved.group, &resolved.series),
            (&chart.text, rules, axis_lines, style),
            &mut warnings,
        )?;
        let title = drawn_title(chart.title, rules, &chart.text, &mut warnings)?;
        let plot_place = plot_place(chart.plot_layout.as_ref());
        let category_crossing = category_crossing(
            &resolved.group,
            (category_axis.crosses, value_axis.crosses),
            rules,
        );
        let value_format = value_format(&resolved.group, &value_axis, &resolved.series, rules);
        let group = resolved.group;
        let date_ctx = (
            &group,
            &category_axis,
            chart.blanks,
            chart.data_table,
            chart.date_1904,
        );
        let resolved = resolve_series_table(
            (resolved.series, resolved.vary_by_category),
            date_ctx,
            (rules, plot_place, &chart.text, style_palette, style),
            &mut warnings,
        )?;
        let (scale, display_units) = (value_axis.set_scale(), value_axis.display_units);
        let (lines, category_label_fill, value_label_fill) = drawn_lines(
            chart.area,
            (category_axis, value_axis),
            (axis_lines, style, &group),
            &mut warnings,
        );
        Ok(Self::assemble(
            (lines, category_label_fill, value_label_fill),
            (group, resolved, legend, axis_text),
            (title, plot_place, scale, category_crossing, value_format),
            (
                secondary_axis,
                display_units,
                chart.plot_area_look,
                axis_lines,
            ),
            warnings,
        ))
    }

    fn assemble(
        (lines, category_label_fill, value_label_fill): (
            DrawnLines,
            Option<DrawColor>,
            Option<DrawColor>,
        ),
        (group, resolved, legend, axis_text): (ChartGroup, ResolvedSeries, DrawnLegend, AxisText),
        (title, plot_place, scale, category_crossing, value_format): (
            Option<Title>,
            PlotPlace,
            SetScale,
            Option<CategoryCrossing>,
            Option<LabelFormat>,
        ),
        (secondary_axis, display_units, plot_area_look, axis_lines): (
            Option<Box<SecondaryValueAxis>>,
            Option<DisplayUnits>,
            Option<ShapeLook>,
            bool,
        ),
        mut warnings: Warnings<DrawingMlWarning>,
    ) -> Look<Self> {
        let mut axis_forms = axis_text.forms;
        if let Some(skip) = resolved.date_label_skip {
            axis_forms.category_label_skip = Some(skip);
        }
        extend_warnings(
            &mut warnings,
            [legend.fill.warnings, axis_text.titles.warnings],
        );
        let part = Self {
            area: lines.area,
            columns: Columns {
                other_labels: resolved.other_labels,
                series: resolved.series,
                categories: resolved.categories,
                group,
                title,
                legend: legend.place,
                legend_box: legend.layout,
                legend_overlay: legend.overlay,
                label_size: axis_text.size,
                legend_size: legend.size,
                value_label_size: axis_text.value_size,
                text_size: axis_text.text_size,
                text_font: axis_text.text_font,
                font: axis_text.font,
                category_font: axis_text.category_font,
                category_complex_font: axis_text.category_complex_font,
                axis_styles: axis_text.styles,
                gridlines: lines.gridlines,
                minor_gridlines: lines.minor_gridlines,
                x_gridlines: lines.x_gridlines,
                x_minor_gridlines: lines.x_minor_gridlines,
                axis: lines.axis,
                value_axis: lines.value_axis,
                ticks: lines.ticks,
                plot_place,
                scale,
                category_crossing,
                axis_titles: axis_text.titles.value,
                value_format,
                category_names: resolved.category_names,
                category_levels: resolved.category_levels,
                value_label_fill,
                category_label_fill,
                legend_font: legend.font,
                legend_complex_font: legend.complex_font,
                legend_fill: legend.fill.value,
                legend_text: legend.text,
                axis_forms,
                secondary_axis,
                data_table: resolved.data_table,
                display_units,
                unit_label: axis_text.unit_label,
                draw_unit_labels: false,
                plot_area_look: box_look_when(axis_lines, plot_area_look),
                legend_box_look: box_look_when(axis_lines, legend.box_look),
                series_outlines: resolved.series_outlines,
                series_shadows: resolved.series_shadows,
                series_error_bars: resolved.error_bars.values,
                x_error_bars: resolved.error_bars.across,
                trendlines: resolved.trendlines,
                category_places: resolved.category_places,
                left_out: resolved.left_out,
                empty_date_slots: resolved.empty_date_slots,
            },
        };
        Warned::new(part, warnings)
    }
}

/// Drawn series, outlines, category names/levels, and optional data table for [`Part::of`].
struct ResolvedSeries {
    series: Vec<Series>,
    other_labels: bool,
    series_outlines: Vec<Option<ShapeLook>>,
    series_shadows: Vec<SeriesShadows>,
    error_bars: error_bars::SeriesErrorBars,
    trendlines: Vec<Trendline>,
    category_places: CategoryPlaces,
    left_out: LeftOutExtras,
    categories: usize,
    data_table: Option<Box<DataTable>>,
    category_names: Option<Vec<String>>,
    category_levels: Option<CategoryLevels>,
    date_label_skip: Option<u32>,
    empty_date_slots: Vec<Vec<bool>>,
}

/// Resolves drawn series, bar outlines, category labels, and optional data table for a chart part.
fn resolve_series_table(
    (mut drawn_series, vary_by_category): (Vec<ChartSeries>, bool),
    (group, category_axis, blanks, data_table_markup, date_1904): (
        &ChartGroup,
        &Axis,
        BlankPoints,
        Option<DataTableMarkup>,
        bool,
    ),
    (rules, plot_place, text, style_palette, style): (
        PlotRules,
        PlotPlace,
        &ChartText,
        Option<StylePalette>,
        StyleLineMode,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<ResolvedSeries, ChartReason> {
    let numeric_date = date_axis::is_numeric_date_axis(
        category_axis,
        date_axis::has_numeric_categories(&drawn_series),
        rules,
    );
    let raw_categories: Vec<CategoryCache> = if numeric_date {
        drawn_series.iter().map(|s| s.categories.clone()).collect()
    } else {
        Vec::new()
    };
    let first_categories = first_categories(group, &drawn_series);
    let series_outlines = bar_series_outlines(group, &mut drawn_series, rules);
    let series_shadows = series_shadows(
        drawn_series
            .iter()
            .map(|s| SeriesShadows::of(s.shadow.clone(), &s.point_fills))
            .collect(),
    );
    let mut left_out = LeftOutExtras::default();
    let mut error_bars = error_bars::resolve_series_error_bars(
        group,
        &mut drawn_series,
        rules,
        (&mut left_out, warnings),
    );
    let mut trendlines = trendlines::resolve_trendlines(
        (group, data_table_markup.is_some()),
        &mut drawn_series,
        (rules, text),
        (&mut left_out, warnings),
    );
    let mut series = drawn_series_of(
        drawn_series,
        vary_by_category,
        ((group, blanks), rules, text, style_palette),
        warnings,
    )?;
    let date_expanded = if numeric_date {
        Some(date_axis::expand_date_axis(
            category_axis,
            &raw_categories,
            &mut series,
            &mut error_bars.values,
            (&mut trendlines, &mut left_out),
            (date_1904, rules),
        )?)
    } else {
        None
    };
    let (categories, data_table) = resolve_categories_and_data_table(
        &series,
        data_table_markup,
        (rules, plot_place, group, text, style),
        warnings,
    )?;
    let (labels, (categories, category_places)) = if let Some(expanded) = date_expanded {
        (
            (
                Some(expanded.category_names),
                None,
                expanded.label_skip,
                expanded.empty_date_slots,
            ),
            (categories, expanded.places),
        )
    } else {
        let (mut names, levels) =
            category_names_and_levels(first_categories, category_axis, categories, rules);
        let extended = if matches!(group, ChartGroup::Scatter { .. }) {
            (categories, CategoryPlaces::default())
        } else {
            trendlines::extend_categories(
                &mut trendlines,
                categories,
                (&mut series, &mut error_bars.values, &mut names),
                (levels.as_ref(), &mut left_out),
            )
        };
        ((names, levels, None, Vec::new()), extended)
    };
    let (category_names, category_levels, date_label_skip, empty_date_slots) = labels;
    let other_labels = series.iter().any(|s| s.labels == SeriesLabels::Other);
    Ok(ResolvedSeries {
        series,
        other_labels,
        series_outlines,
        series_shadows,
        error_bars,
        trendlines,
        category_places,
        left_out,
        categories,
        data_table,
        category_names,
        category_levels,
        date_label_skip,
        empty_date_slots,
    })
}

/// Boxes an optional chart element `<c:spPr>` look when style looks are enabled.
fn box_look_when(enabled: bool, look: Option<ShapeLook>) -> Option<Box<ShapeLook>> {
    enabled.then_some(look).flatten().map(Box::new)
}

/// Extracts per-series bar/column `<c:ser><c:spPr><a:ln>` outlines under `ChartStyleLook::StyleTwo`.
fn bar_series_outlines(
    group: &ChartGroup,
    series: &mut [ChartSeries],
    rules: PlotRules,
) -> Vec<Option<ShapeLook>> {
    if !rules.draws_style_look() {
        return Vec::new();
    }
    let count = match group {
        ChartGroup::Columns { .. } | ChartGroup::Bars { .. } => series.len(),
        ChartGroup::Combo { bar_count, .. } => (*bar_count).min(series.len()),
        _ => return Vec::new(),
    };
    series
        .iter_mut()
        .take(count)
        .map(|one| one.outline.take())
        .collect()
}

/// Resolves style-look flags, palettes, and line mode for `style` under `rules`.
fn chart_style_modes(
    style: Option<ChartStyleInfo>,
    rules: PlotRules,
) -> (
    bool,
    Option<StylePalette>,
    Option<StylePalette>,
    StyleLineMode,
) {
    let axis_lines = rules.draws_style_look();
    let line_palette = StylePalette::of(style.map(|s| s.number), axis_lines);
    let style_palette = axis_lines.then_some(line_palette).flatten();
    let mode = match (style_palette, style) {
        (Some(_), Some(info)) if info.legacy_lines => StyleLineMode::LegacyDarkAxes,
        (Some(_), _) => StyleLineMode::Tinted,
        (None, _) => StyleLineMode::None,
    };
    (axis_lines, line_palette, style_palette, mode)
}

/// Validates category count and resolves `data_table` when supported on the target and chart group.
fn resolve_categories_and_data_table(
    series: &[Series],
    data_table: Option<DataTableMarkup>,
    (rules, plot_place, group, text, style): (
        PlotRules,
        PlotPlace,
        &ChartGroup,
        &ChartText,
        StyleLineMode,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<(usize, Option<Box<DataTable>>), ChartReason> {
    let supported = rules.draws_style_look()
        && matches!(
            plot_place,
            PlotPlace::Automatic | PlotPlace::Manual(PlotLayout { inner: true, .. })
        )
        && matches!(
            group,
            ChartGroup::Columns { .. }
                | ChartGroup::Columns3D {
                    horizontal: false,
                    ..
                }
                | ChartGroup::Lines { .. }
                | ChartGroup::Areas { .. }
                | ChartGroup::Combo { .. }
        );
    let unequal = rules.draws_blank_points()
        && !matches!(
            group,
            ChartGroup::Scatter { .. } | ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. }
        );
    let categories = categories_of(series, unequal, data_table.is_some() && !supported)?;
    let resolved = data_table.map(|table| Box::new(table.resolve(text, style, warnings)));
    Ok((categories, resolved))
}

/// Appends each warning list in `extras` onto `warnings`.
fn extend_warnings<const N: usize>(
    warnings: &mut Warnings<DrawingMlWarning>,
    extras: [Warnings<DrawingMlWarning>; N],
) {
    for extra in extras {
        warnings.extend(extra, std::convert::identity);
    }
}

/// Resolves the chart area, axis, gridline, tick strokes, and axis label fills for the primary axes.
fn drawn_lines(
    area: ElementLook,
    (category_axis, value_axis): (Axis, Axis),
    (axis_lines, style, group): (bool, StyleLineMode, &ChartGroup),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> (DrawnLines, Option<DrawColor>, Option<DrawColor>) {
    extend_warnings(
        warnings,
        [
            value_axis.label_fill.warnings,
            category_axis.label_fill.warnings,
        ],
    );
    let (value_line, value_ticks) =
        shown_axis_line(value_axis.deleted, value_axis.line, value_axis.tick_marks);
    let (cat_line, cat_ticks) = shown_axis_line(
        category_axis.deleted,
        category_axis.line,
        category_axis.tick_marks,
    );
    let is_2d = !matches!(group, ChartGroup::Columns3D { .. });
    let x_gridlines = (matches!(group, ChartGroup::Scatter { .. }) || (axis_lines && is_2d))
        .then_some(category_axis.gridlines)
        .flatten();
    let x_minor_gridlines = (matches!(group, ChartGroup::Scatter { .. }) && axis_lines)
        .then_some(category_axis.minor_gridlines)
        .flatten();
    let minor_gridlines = (axis_lines && is_2d)
        .then_some(value_axis.minor_gridlines)
        .flatten();
    let lines = DrawnLines::of(
        area,
        (x_gridlines, x_minor_gridlines, cat_line, cat_ticks),
        (
            value_axis.gridlines,
            minor_gridlines,
            value_line,
            value_ticks,
        ),
        (axis_lines, style),
        warnings,
    );
    (
        lines,
        category_axis.label_fill.value,
        value_axis.label_fill.value,
    )
}

/// Copies the scatter x-axis explicit bounds and major unit from `axis` into `group`.
const fn set_scatter_x_scale(group: &mut ChartGroup, axis: &Axis) {
    if let ChartGroup::Scatter { x_scale, .. } = group {
        *x_scale = axis.set_scale();
    }
}

/// Resolves `category_crossing` for `group` from the written `(category, value)` axis crossings.
/// Scatter charts use a numeric x-axis and keep only automatic crossings.
fn category_crossing(
    group: &ChartGroup,
    (category, value): (Crossing, Crossing),
    rules: PlotRules,
) -> Option<CategoryCrossing> {
    if matches!(group, ChartGroup::Scatter { .. }) {
        return matches!((category, value), (Crossing::AutoZero, Crossing::AutoZero))
            .then_some(CategoryCrossing::AutoZero);
    }
    rules.category_crossing(category, value)
}

/// The chart's own title as a drawn case holds it, with its fill warnings added to `warnings`,
/// or [`ChartReason::UnknownTitle`] when the part holds a title that F-Office does not draw.
fn drawn_title(
    title: TitleState,
    rules: PlotRules,
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Option<Title>, ChartReason> {
    let decided = title
        .known()
        .ok_or(ChartReason::UnknownTitle)?
        .shown()
        .map(|own| own.decided(rules, text))
        .transpose()?;
    Ok(decided.map(|title| {
        warnings.extend(title.warnings, std::convert::identity);
        title.value
    }))
}

/// The titles of a drawn case's axes from the titles `category` and `value` that they show,
/// in a chart whose text is `text`, with the warnings of the drawn titles' fills added to
/// `warnings`. Where the chart takes axis titles (`titled_group`: a chart of columns or lines
/// on a target that draws them, [`PlotRules::draws_axis_titles`]), each title in a form that
/// F-Office draws ([`OwnTitle::axis_title`]) is drawn: the value axis' turned upward and the
/// category axis' upright. Any other title gives [`AxisTitles::Other`], and so does a title of
/// a value axis that draws no labels (`no_value_labels`).
fn axis_titles(
    (category, value): (Option<OwnTitle>, Option<OwnTitle>),
    (titled_group, swapped, no_value_labels): (bool, bool, bool),
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> AxisTitles {
    if category.is_none() && value.is_none() {
        return AxisTitles::NONE;
    }
    if !titled_group || (no_value_labels && value.is_some()) {
        return AxisTitles::Other;
    }
    let mut drawn = |title: Option<OwnTitle>, turn| match title {
        None => Some(None),
        Some(title) => title
            .axis_title(turn, text, warnings)
            .map(|title| Some(Box::new(title))),
    };
    let (value_turn, category_turn) = if swapped {
        (TitleTurn::Upright, TitleTurn::Upward)
    } else {
        (TitleTurn::Upward, TitleTurn::Upright)
    };
    match (drawn(value, value_turn), drawn(category, category_turn)) {
        (Some(value), Some(category)) => AxisTitles::Drawn { value, category },
        _ => AxisTitles::Other,
    }
}

/// The number of categories of the drawn chart's `series`, or why it is not drawn: no series,
/// series of other lengths (when `allow_unequal` is `false`), values that are all zero, or a data
/// table (`data_table`), which F-Office does not draw. When `allow_unequal` is `true`, the
/// category count is the longest series' length and shorter series keep their own lengths (leaving
/// trailing categories absent).
fn categories_of(
    series: &[Series],
    allow_unequal: bool,
    data_table: bool,
) -> Result<usize, ChartReason> {
    let first = series.first().ok_or(ChartReason::NoSeries)?.values.len();
    let (categories, lengths_ok) = if allow_unequal {
        (
            series.iter().map(|s| s.values.len()).max().unwrap_or(0),
            true,
        )
    } else {
        (first, series.iter().all(|s| s.values.len() == first))
    };
    meets([
        (lengths_ok, ChartReason::SeriesLengths),
        (
            series
                .iter()
                .flat_map(|s| s.values.iter().flatten())
                .any(|v| v.digits != 0),
            ChartReason::AllZero,
        ),
        // The last reason, so that a chart's other reasons show first.
        (!data_table, ChartReason::DataTable),
    ])?;
    Ok(categories)
}

/// Why a drawn scatter chart is not drawn: its x labels, with the format of its series' cached x
/// values `x_format` and the x axis `x_axis`, are not in General, the axis' own format or else
/// the caches'.
fn group_limits(x_format: Option<&FormatCode>, x_axis: &Axis) -> Result<(), ChartReason> {
    let general =
        x_format.is_none_or(|format| x_axis.own_format.as_ref().unwrap_or(format).is_general());
    meets([(general, ChartReason::OtherNumberFormat)])
}

/// The legend of a drawn case as [`Columns`] holds it.
struct DrawnLegend {
    /// Where it stands, or `None` without a legend.
    place: Option<LegendPlace>,
    /// The size of its names, in half-points.
    size: i64,
    /// The font of its names.
    font: FontRef,
    /// The face of the complex script text of its names.
    complex_font: Option<FontRef>,
    /// The fill of its names.
    fill: Look<Option<DrawColor>>,
    /// What else its text sets.
    text: LegendText,
    /// The box that its entries stand in.
    layout: LegendBox,
    /// Whether the legend overlays the plot area without reserving room.
    overlay: bool,
    /// Optional legend box fill and border (`c:spPr` of `c:legend`).
    box_look: Option<ShapeLook>,
}

/// The group of a drawn case with its series ([`drawn_group`]).
struct DrawnGroup {
    /// What the plot area draws of the series.
    group: ChartGroup,
    /// The series, in their order.
    series: Vec<ChartSeries>,
    /// Per-point own fills for a single-series bar/column chart whose colors vary by category.
    /// Whether a single-series bar/column chart varies its bar colors by category from the style
    /// palette (`BarColorMode::ByCategory`).
    vary_by_category: bool,
    /// The format code of the series' cached x values of a scatter group, General only when
    /// every series' is; `None` for another group.
    x_format: Option<FormatCode>,
    /// Axis IDs referenced by the line group of a combination chart.
    line_ax_ids: Vec<String>,
}

/// Returns the `<c:axId>` of the secondary right value axis in `axes`, if present.
fn secondary_val_axis_id(axes: &[Axis]) -> Option<String> {
    axes.iter()
        .find(|a| a.kind == AxisKind::Value && a.place == Some(AxisPlace::Right))
        .and_then(|a| a.id.clone())
}

/// Resolves a single `<c:lineChart>` group into [`DrawnGroup`].
fn drawn_single_lines(
    lines: Lines,
    line_palette: Option<StylePalette>,
    hidden_line: HiddenLine,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let ResolvedLines {
        looks,
        stacking,
        extras,
        series,
    } = lines.drawn(line_palette, hidden_line, rules, warnings)?;
    Ok(DrawnGroup {
        group: ChartGroup::Lines {
            looks,
            stacking,
            extras,
            secondary: None,
        },
        series,
        vary_by_category: false,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

/// The group of a drawn case with its series, or why `groups` are not a drawn case's: not one
/// group, horizontal bars, bars that are not clustered, lines that are not a drawn case's
/// ([`Lines::drawn`]), scatter points on a target that does not draw them (`rules`,
/// [`PlotRules::draws_scatter`]) or that are not a drawn case's ([`Scatter::drawn`]).
fn drawn_group(
    groups: Vec<Group>,
    axes: &[Axis],
    (line_palette, style_palette): (Option<StylePalette>, Option<StylePalette>),
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let hidden_line = if rules.draws_style_look() {
        HiddenLine::MarkersAlone
    } else {
        HiddenLine::NoColor
    };
    let bars = match <[Group; 1]>::try_from(groups) {
        Ok([Group::Bars(bars)]) => bars,
        Ok([Group::Lines(lines)]) => {
            return drawn_single_lines(lines, line_palette, hidden_line, rules, warnings);
        }
        Ok([Group::Areas(areas)]) => {
            return drawn_areas(areas, style_palette, rules, warnings);
        }
        Ok([Group::Scatter(scatter)]) => {
            if !rules.draws_scatter() {
                return Err(ChartReason::Scatter);
            }
            let (group, series, x_format) = scatter.drawn(line_palette, rules)?;
            return Ok(DrawnGroup {
                group,
                series,
                vary_by_category: false,
                x_format: Some(x_format),
                line_ax_ids: Vec::new(),
            });
        }
        // Pies and doughnuts have their own drawn cases ([`pie::part`], [`pie::doughnut_part`]).
        Ok([Group::Pie(_) | Group::Doughnut(_)]) => return Err(ChartReason::OtherGroup),
        Err(groups) => {
            let sec_val_id = secondary_val_axis_id(axes);
            return drawn_combo(
                groups,
                (line_palette, style_palette),
                sec_val_id.as_deref(),
                rules,
                warnings,
            );
        }
    };
    let (gap, overlap) = (bars.gap, bars.overlap);
    let group = if let Some(solid) = &bars.solid {
        solid.drawn((bars.direction, bars.grouping), (gap, overlap), rules)?
    } else {
        if bars.direction != BarDirection::Vertical && !rules.draws_horizontal_bars() {
            return Err(ChartReason::HorizontalBars);
        }
        let stacking = rules.bar_stacking(match bars.grouping {
            BarGrouping::Clustered => Some(BarStacking::Clustered),
            BarGrouping::Stacked => Some(BarStacking::Stacked),
            BarGrouping::PercentStacked => Some(BarStacking::PercentStacked),
            BarGrouping::Standard => None,
        })?;
        match bars.direction {
            BarDirection::Vertical => ChartGroup::Columns {
                gap,
                overlap,
                stacking,
            },
            // quirk: ChartHorizontalBars::Turned (src/quirks.rs)
            BarDirection::Horizontal => ChartGroup::Bars {
                gap,
                overlap,
                stacking,
            },
        }
    };
    let mut series = bars.series;
    // In the style look, a series without a fill of its own takes the chart style's color of
    // its place (or per-category colors for a single-series bar chart whose colors vary).
    let vary_by_category = if let Some(palette) = style_palette {
        // The colors of the points do not vary beside a trendline.
        let trendline = rules.draws_trendlines() && series.iter().any(|s| !s.trendlines.is_empty());
        match rules.bar_color_mode(bars.uniform_colors || trendline, series.len()) {
            BarColorMode::BySeries => {
                let count = series.len();
                for (index, one) in series.iter_mut().enumerate() {
                    if !one.fill_written {
                        let color = style_color_for(palette, index, count)
                            .ok_or(ChartReason::StyleColors)?;
                        one.fill = Warned::new(Some(color), Warnings::new());
                    }
                }
                false
            }
            BarColorMode::ByCategory => true,
            BarColorMode::None => false,
        }
    } else {
        false
    };
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

/// Reads `<c:grouping val="..."/>` of a line or area chart group (`standard` default).
fn line_or_area_grouping(doc: &Document, node: NodeId) -> Option<BarStacking> {
    match doc
        .child(node, C, "grouping")
        .and_then(|grouping| doc.attribute(grouping, None, "val"))
    {
        None | Some("standard") => Some(BarStacking::Clustered),
        Some("stacked") => Some(BarStacking::Stacked),
        Some("percentStacked") => Some(BarStacking::PercentStacked),
        Some(_) => None,
    }
}

impl Areas {
    /// Reads a 2-D `<c:areaChart>` group from `node`.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let grouping = line_or_area_grouping(doc, node);
        let drop_lines = doc
            .child(node, C, "dropLines")
            .map(|drop| line_look(doc, drop));
        let outlines = series.iter().map(|&ser| line_look(doc, ser)).collect();
        let series = series
            .into_iter()
            .map(|ser| {
                ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
            })
            .collect();
        Self {
            grouping,
            drop_lines,
            series,
            outlines,
        }
    }
}

/// Applies resolved axis properties onto `group` (`Scatter` x-scale and `Areas` `crossBetween`).
fn apply_group_axis_settings(group: &mut ChartGroup, category_axis: &Axis, value_axis: &Axis) {
    set_scatter_x_scale(group, category_axis);
    if let ChartGroup::Areas { mid_cat, .. } = group {
        *mid_cat = value_axis.cross_between.unwrap_or(true);
    }
}

/// Resolves a 2-D `<c:areaChart>` group under `rules` and `style_palette`, failing closed on
/// targets without the style look or with unknown grouping.
fn drawn_areas(
    areas: Areas,
    style_palette: Option<StylePalette>,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_style_look() {
        return Err(ChartReason::OtherGroup);
    }
    let stacking = rules.bar_stacking(areas.grouping)?;
    let mut series = areas.series;
    if let Some(palette) = style_palette {
        let count = series.len();
        for (index, one) in series.iter_mut().enumerate() {
            if !one.fill_written {
                let color =
                    style_color_for(palette, index, count).ok_or(ChartReason::StyleColors)?;
                one.fill = Warned::new(Some(color), Warnings::new());
            }
        }
    }
    let mut outlines = Vec::with_capacity(areas.outlines.len());
    for outline in areas.outlines {
        let written = outline.written;
        let resolved = outline.drawn(StyleLineMode::None, (Geometry::Line, None));
        extend_warnings(warnings, [resolved.warnings]);
        outlines.push(written.then_some(resolved.value));
    }
    let drop_lines = areas.drop_lines.map(|drop| {
        let resolved = drop.drawn(StyleLineMode::Tinted, (Geometry::Line, None));
        extend_warnings(warnings, [resolved.warnings]);
        Box::new(resolved.value)
    });
    Ok(DrawnGroup {
        group: ChartGroup::Areas {
            stacking,
            mid_cat: true,
            outlines,
            drop_lines,
        },
        series,
        vary_by_category: false,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

/// Resolves a two-group shared-axis combination chart (`c:barChart` vertical columns +
/// `c:lineChart` standard lines) under `rules`, returning `ChartReason::NotOneGroup` for any
/// other multi-group plot area or when the target does not draw combination charts.
fn drawn_combo(
    groups: Vec<Group>,
    (line_palette, style_palette): (Option<StylePalette>, Option<StylePalette>),
    secondary_val_id: Option<&str>,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let (bars, lines) = match <[Group; 2]>::try_from(groups) {
        Ok([Group::Bars(bars), Group::Lines(lines)] | [Group::Lines(lines), Group::Bars(bars)]) => {
            (bars, lines)
        }
        Ok([Group::Lines(first), Group::Lines(second)]) => {
            return drawn_dual_lines(
                (first, second),
                line_palette,
                secondary_val_id,
                rules,
                warnings,
            );
        }
        _ => return Err(ChartReason::NotOneGroup),
    };
    if bars.direction != BarDirection::Vertical {
        return Err(ChartReason::NotOneGroup);
    }
    let stacking = rules.bar_stacking(match bars.grouping {
        BarGrouping::Clustered => Some(BarStacking::Clustered),
        BarGrouping::Stacked => Some(BarStacking::Stacked),
        BarGrouping::PercentStacked | BarGrouping::Standard => {
            return Err(ChartReason::NotOneGroup);
        }
    })?;
    let bar_count = bars.series.len();
    let total = bar_count + lines.series.len();
    if bar_count == 0 {
        return Err(ChartReason::NoSeries);
    }
    let mut series = bars.series;
    if let Some(palette) = style_palette {
        for (index, one) in series.iter_mut().enumerate() {
            if !one.fill_written {
                let slot = one.index.unwrap_or(index);
                let color =
                    style_color_for(palette, slot, total).ok_or(ChartReason::StyleColors)?;
                one.fill = Warned::new(Some(color), Warnings::new());
            }
        }
    }
    let line_ax_ids = lines.ax_ids.clone();
    let hidden_line = if rules.draws_style_look() {
        HiddenLine::MarkersAlone
    } else {
        HiddenLine::NoColor
    };
    let ResolvedLines {
        looks,
        stacking: line_stacking,
        series: line_series,
        ..
    } = lines.drawn_with(
        line_palette,
        hidden_line,
        rules,
        Some((bar_count, total)),
        warnings,
    )?;
    if line_stacking == BarStacking::PercentStacked {
        return Err(ChartReason::StackedLines);
    }
    let group = rules.combo_group(
        (bars.gap, bars.overlap, stacking),
        bar_count,
        (looks, line_stacking),
    )?;
    series.extend(line_series);
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category: false,
        x_format: None,
        line_ax_ids,
    })
}

/// Resolves a two-group `<c:lineChart>` + `<c:lineChart>` chart (typically primary left `valAx` +
/// secondary right `valAx`) under `ChartStyleLook::StyleTwo`, ordering primary lines before
/// secondary lines regardless of XML element order.
fn drawn_dual_lines(
    (first, second): (Lines, Lines),
    line_palette: Option<StylePalette>,
    secondary_val_id: Option<&str>,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_style_look() {
        return Err(ChartReason::NotOneGroup);
    }
    let uses_sec =
        |g: &Lines| secondary_val_id.is_some_and(|id| g.ax_ids.iter().any(|ref_id| ref_id == id));
    let (primary, secondary) = if uses_sec(&first) && !uses_sec(&second) {
        (second, first)
    } else {
        (first, second)
    };
    let pri_count = primary.series.len();
    let total = pri_count + secondary.series.len();
    let line_ax_ids = secondary.ax_ids.clone();
    let pri = primary.drawn_with(
        line_palette,
        HiddenLine::MarkersAlone,
        rules,
        Some((0, total)),
        warnings,
    )?;
    let sec = secondary.drawn_with(
        line_palette,
        HiddenLine::MarkersAlone,
        rules,
        Some((pri_count, total)),
        warnings,
    )?;
    let mut looks = pri.looks;
    looks.extend(sec.looks);
    let mut series = pri.series;
    series.extend(sec.series);
    Ok(DrawnGroup {
        group: ChartGroup::Lines {
            looks,
            stacking: pri.stacking,
            extras: None,
            secondary: Some((pri_count, sec.stacking)),
        },
        series,
        vary_by_category: false,
        x_format: None,
        line_ax_ids,
    })
}

/// Omits series whose `<c:val>` is a `<c:numRef>` without `<c:numCache>` (`CachedValues::Uncached`)
/// on targets that draw blank points (`rules.draws_blank_points()`) for groups that support blank
/// points (`group.has_blank_points()`). Runs after [`drawn_group`] so style-palette colors stay
/// indexed by original series order. Fails closed if every series (or either side of a combo
/// chart) becomes empty.
fn omit_uncached_series(
    group: &mut ChartGroup,
    series: &mut Vec<ChartSeries>,
    rules: PlotRules,
) -> Result<(), ChartReason> {
    if !rules.draws_blank_points()
        || !group.has_blank_points()
        || !series
            .iter()
            .any(|s| matches!(s.values, CachedValues::Uncached))
    {
        return Ok(());
    }
    let keep: Vec<bool> = series
        .iter()
        .map(|s| !matches!(s.values, CachedValues::Uncached))
        .collect();
    if !keep.iter().any(|&k| k) {
        return Err(ChartReason::SeriesValues);
    }
    retain_group_looks(group, &keep)?;
    let mut it = keep.into_iter();
    series.retain(|_| it.next().unwrap_or(false));
    Ok(())
}

/// Drops line looks and updates `bar_count` for `group` matching the surviving series mask `keep`.
fn retain_group_looks(group: &mut ChartGroup, keep: &[bool]) -> Result<(), ChartReason> {
    match group {
        ChartGroup::Lines {
            looks, secondary, ..
        } => {
            let mut it = keep.iter().copied();
            looks.retain(|_| it.next().unwrap_or(false));
            if let Some((start, _)) = secondary {
                let kept_pri = keep.iter().take(*start).filter(|&&k| k).count();
                let kept_sec = keep.iter().skip(*start).filter(|&&k| k).count();
                if kept_pri == 0 || kept_sec == 0 {
                    return Err(ChartReason::SeriesValues);
                }
                *start = kept_pri;
            }
        }
        ChartGroup::Areas { outlines, .. } => {
            let mut it = keep.iter().copied();
            outlines.retain(|_| it.next().unwrap_or(false));
        }
        ChartGroup::Combo {
            bar_count, looks, ..
        } => {
            let old_bars = *bar_count;
            let kept_bars = keep.iter().take(old_bars).filter(|&&k| k).count();
            let mut line_it = keep.iter().skip(old_bars).copied();
            looks.retain(|_| line_it.next().unwrap_or(false));
            if kept_bars == 0 || looks.is_empty() {
                return Err(ChartReason::SeriesValues);
            }
            *bar_count = kept_bars;
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Scatter { .. } => {}
    }
    Ok(())
}

/// Parsed raw fill inputs of a single `ChartSeries` passed into [`resolve_series_fill`].
struct RawSeriesFill {
    fill: Look<Option<DrawColor>>,
    gradient: Option<LinearGradient>,
    pattern: Option<PatternFill>,
    fill_written: bool,
    no_fill: bool,
    point_fills: Vec<pie::PointFill>,
}

/// Resolves the painted fill of one series (`ChartSeries`) in `group`.
fn resolve_series_fill(
    raw: RawSeriesFill,
    (is_bar, vary_by_category, single_series, count): (bool, bool, bool, usize),
    (rules, palette): (PlotRules, Option<StylePalette>),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<SeriesFill, ChartReason> {
    let RawSeriesFill {
        fill,
        gradient,
        pattern,
        fill_written,
        no_fill,
        point_fills,
    } = raw;
    if vary_by_category
        && !fill_written
        && let Some(palette) = palette
    {
        return Ok(SeriesFill::Points(pie::slice_fills(
            fill,
            point_fills,
            (count, pie::SliceStyle::ByPoint(palette)),
            warnings,
        )?));
    }
    let styled = rules.draws_style_look();
    let allow_patterns = rules.draws_blank_points();
    let pattern = allow_patterns.then_some(pattern).flatten();
    if styled
        && is_bar
        && pie::has_bar_point_override(&point_fills, count, gradient.is_some(), allow_patterns)
    {
        return pie::resolve_bar_point_fills(
            fill,
            pattern,
            no_fill,
            point_fills,
            (count, single_series, allow_patterns),
            warnings,
        );
    }
    warnings.extend(fill.warnings, std::convert::identity);
    match (fill.value, gradient, pattern) {
        (Some(color), _, _) => Ok(SeriesFill::Color(color)),
        (None, Some(gradient), _) if is_bar => Ok(SeriesFill::Gradient(gradient)),
        (None, None, Some(pattern)) if is_bar => Ok(SeriesFill::Pattern(pattern)),
        (None, None, None) if styled && no_fill => Ok(SeriesFill::None),
        _ => Err(ChartReason::SeriesFill),
    }
}

/// The drawn series of a chart's `series` in the chart group `group`, which shows its blank
/// points as `blanks`: each with its fill, its values ([`CachedValues::drawn`]), its name and its
/// value labels as a column group or a line group draws them in the chart's `text`, or the
/// reason of the first series without a fill or without its values. Series whose `<c:val>` is a
/// `<c:numRef>` without `<c:numCache>` (`CachedValues::Uncached`) have already been omitted by
/// [`omit_uncached_series`] on targets that draw blank points. A series of a column group without
/// a solid fill takes its gradient; a line takes no gradient. The warnings of their fills and
/// labels go to `warnings`.
fn drawn_series_of(
    series: Vec<ChartSeries>,
    vary_by_category: bool,
    ((group, blanks), rules, text, palette): (
        (&ChartGroup, BlankPoints),
        PlotRules,
        &ChartText,
        Option<StylePalette>,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Vec<Series>, ChartReason> {
    let single_series = series.len() == 1;
    let mut drawn = Vec::with_capacity(series.len());
    for (
        series_index,
        ChartSeries {
            fill,
            gradient,
            pattern,
            fill_written,
            no_fill,
            point_fills,
            name,
            values,
            labels,
            ..
        },
    ) in series.into_iter().enumerate()
    {
        let is_bar = match group {
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Areas { .. } => true,
            ChartGroup::Combo { bar_count, .. } => series_index < *bar_count,
            ChartGroup::Lines { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => false,
        };
        let drawn_at = drawn_label_positions(group, is_bar, rules);
        let labels = labels.drawn((drawn_at, false, is_bar, rules), text, warnings);
        let values = values.drawn((group.has_blank_points(), blanks), rules)?;
        let fill = resolve_series_fill(
            RawSeriesFill {
                fill,
                gradient,
                pattern,
                fill_written,
                no_fill,
                point_fills,
            },
            (
                is_bar,
                vary_by_category && series_index == 0,
                single_series,
                values.len(),
            ),
            (rules, palette),
            warnings,
        )?;
        drawn.push(Series {
            fill,
            values,
            name,
            labels,
        });
    }
    Ok(drawn)
}

/// Data label positions supported for a series in `group` (`is_bar` distinguishes bar series
/// from line series in a combo chart).
const fn drawn_label_positions(
    group: &ChartGroup,
    is_bar: bool,
    rules: PlotRules,
) -> &'static [DataLabelPosition] {
    if matches!(
        group,
        ChartGroup::Columns3D { .. } | ChartGroup::Areas { .. }
    ) {
        &[DataLabelPosition::Default]
    } else if is_bar {
        match group.stacking() {
            Some(BarStacking::Clustered) => &COLUMN_LABEL_POSITIONS,
            Some(BarStacking::Stacked | BarStacking::PercentStacked) => &STACKED_LABEL_POSITIONS,
            None => &[],
        }
    } else if matches!(group, ChartGroup::Lines { .. } | ChartGroup::Combo { .. })
        || (matches!(group, ChartGroup::Scatter { .. }) && rules.draws_scatter_labels())
    {
        &LINE_LABEL_POSITIONS
    } else {
        &[]
    }
}

/// The legend of a drawn case whose chart text is `text`, or why it is not a drawn case's
/// ([`Legend::drawn_place`]): no place without a legend, and the chart text's size and font when
/// the legend names none.
fn drawn_legend(legend: Option<Legend>, text: &ChartText) -> DrawnLegend {
    let Some(legend) = legend else {
        return DrawnLegend {
            place: None,
            size: text.size(None),
            font: text.font(None),
            complex_font: text.complex_font(None),
            fill: Warned::new(None, Warnings::new()),
            text: LegendText::default(),
            layout: LegendBox::Automatic,
            overlay: false,
            box_look: None,
        };
    };
    DrawnLegend {
        place: Some(legend.drawn_place()),
        size: text.size(legend.label_size),
        font: text.font(legend.font),
        complex_font: text.complex_font(legend.complex_font),
        fill: legend.fill,
        text: legend.text,
        layout: legend
            .layout
            .as_ref()
            .map_or(LegendBox::Automatic, ManualLayout::legend_box),
        overlay: legend.overlay,
        box_look: legend.box_look,
    }
}

/// The text of a drawn case's axis labels and the forms of its axes, as [`drawn_axes`] gives
/// them.
struct AxisText {
    /// The size of the category axis' labels, in half-points.
    size: i64,
    /// The size of the value axis' labels, in half-points.
    value_size: i64,
    /// The font of the value axis' labels (or category axis' when the value axis is deleted).
    font: FontRef,
    /// The font of the category axis' labels when it differs from [`Self::font`].
    category_font: Option<FontRef>,
    /// The face of the complex script text of the category axis' labels.
    category_complex_font: Option<FontRef>,
    /// The size of the chart text, in half-points ([`ChartText::size`]).
    text_size: i64,
    /// The font of the chart text ([`ChartText::font`]).
    text_font: FontRef,
    /// Bold and italic emphasis of the category and value axes' labels.
    styles: AxisStyles,
    /// The forms of the axes.
    forms: AxisForms,
    /// The titles of the axes ([`axis_titles`]).
    titles: Look<AxisTitles>,
    /// The unit label of the value axis in a form that F-Office draws ([`drawn_unit_label`]).
    unit_label: Option<Box<AxisTitle>>,
}

/// The axis across and the value axis of a drawn case whose group is `group`, with the size
/// of each axis' labels and their font, their own or else the chart text's `text`
/// ([`ChartText::size`], [`ChartText::font`]): the font is the value axis', and when the value
/// axis is deleted both size and font are the category axis'. With the forms of the axes that
/// the target draws under the plot rules `rules` ([`axis_forms`]). Or why `axes` are not those
/// of a drawn case: not one category axis and one value axis, or for a scatter group not its x
/// axis and its value axis ([`x_and_y`]), an axis that the target does not draw in its form, or
/// a scale of the value axis that F-Office does not draw.
/// Whether the first drawn series carries string or multi-level string categories (for text-mode
/// `<c:dateAx>` resolution).
fn has_text_categories(series: &[ChartSeries]) -> bool {
    series.first().is_some_and(|s| {
        matches!(
            s.categories,
            CategoryCache::Strings(_) | CategoryCache::MultiLevel(_)
        )
    })
}

fn drawn_axes(
    axes: Vec<Axis>,
    (group, line_ax_ids, series): (&mut ChartGroup, &[String], &[ChartSeries]),
    (text, rules): (&ChartText, PlotRules),
) -> Result<(Axis, Axis, Option<Axis>, AxisText), ChartReason> {
    let text_categories = has_text_categories(series);
    let numeric_categories = date_axis::has_numeric_categories(series);
    let cat_ctx = (text_categories, numeric_categories, rules);
    let (mut category_axis, mut value_axis, secondary_axis) = match group {
        ChartGroup::Scatter { .. } => {
            let (x, y) = x_and_y(axes, rules)?;
            (x, y, None)
        }
        ChartGroup::Combo { .. }
        | ChartGroup::Lines {
            secondary: Some(_), ..
        } if axes.len() > 2 => combo_secondary_axes(axes, line_ax_ids, cat_ctx)?,
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Lines { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Combo { .. } => {
            let (cat, val) = category_and_value(axes, cat_ctx).ok_or(ChartReason::Axes)?;
            (cat, val, None)
        }
        // Pies and doughnuts have no axes and their own drawn cases.
        ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. } => return Err(ChartReason::Axes),
    };
    let forms = axis_forms((&category_axis, &value_axis), group, rules)?;
    check_value_scale(&value_axis)?;
    if let Some(sec) = &secondary_axis {
        check_value_scale(sec)?;
    }
    let size = text.size(category_axis.label_size);
    let cat_font = text.font(category_axis.label_font.clone());
    let (cat_bold, cat_italic) = category_axis.label_emphasis.drawn(text.bold);
    let category_style = AxisTextStyle {
        bold: cat_bold,
        italic: cat_italic,
    };
    // A deleted value axis draws no labels, so that its text sets nothing. Labels set to none
    // keep their text, whose line counts the axis' units.
    let (value_size, font, value_style) = if forms.value_labels == ValueLabels::Deleted {
        (size, cat_font.clone(), category_style)
    } else {
        let (val_bold, val_italic) = value_axis.label_emphasis.drawn(text.bold);
        (
            text.size(value_axis.label_size),
            text.font(value_axis.label_font.clone()),
            AxisTextStyle {
                bold: val_bold,
                italic: val_italic,
            },
        )
    };
    let category_font = (cat_font != font).then_some(cat_font);
    let category_complex_font = text.complex_font(category_axis.label_complex_font.clone());
    let titled_group = rules.draws_axis_titles()
        && matches!(
            group,
            ChartGroup::Columns { .. }
                | ChartGroup::Bars { .. }
                | ChartGroup::Lines { .. }
                | ChartGroup::Areas { .. }
                | ChartGroup::Scatter { .. }
                | ChartGroup::Combo { .. }
        );
    let swapped = group.is_horizontal_bars();
    let mut warnings = Warnings::new();
    let titles = axis_titles(
        (category_axis.title.take(), value_axis.title.take()),
        (titled_group, swapped, forms.value_labels.absent()),
        text,
        &mut warnings,
    );
    let unit_label = drawn_unit_label(
        &mut value_axis,
        titled_group && !forms.value_labels.absent(),
        text,
        &mut warnings,
    );
    let axis_text = AxisText {
        size,
        value_size,
        font,
        category_font,
        category_complex_font,
        text_size: text.size(None),
        text_font: text.font(None),
        styles: AxisStyles {
            category: category_style,
            value: value_style,
        },
        forms,
        titles: Warned::new(titles, warnings),
        unit_label,
    };
    apply_group_axis_settings(group, &category_axis, &value_axis);
    Ok((category_axis, value_axis, secondary_axis, axis_text))
}

/// The unit label of the value axis `axis` in a form that F-Office draws, in a chart whose text
/// is `text`, with the warnings of its fills added to `warnings`: a label that reads upward
/// with an automatic layout ([`OwnTitle::unit_label`]) of a value axis that stands at the plot
/// area's left and shows its labels in a group whose axis titles the target draws (`titled`);
/// `None` without a label or for one in another form.
fn drawn_unit_label(
    axis: &mut Axis,
    titled: bool,
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Option<Box<AxisTitle>> {
    let label = axis.unit_label.take()?;
    if !titled || axis.place != Some(AxisPlace::Left) {
        return None;
    }
    label.unit_label(text, warnings).map(Box::new)
}

/// Validates a value axis' scale bounds, orientation, and major unit.
fn check_value_scale(axis: &Axis) -> Result<(), ChartReason> {
    let scaling = &axis.scaling;
    meets([(
        scaling.log_base.is_none()
            && scaling.orientation == Orientation::MinMax
            && axis.major_unit.is_none_or(Decimal::is_positive)
            && axis.minor_unit.is_none_or(Decimal::is_positive)
            && scaling
                .min
                .zip(scaling.max)
                .is_none_or(|(min, max)| min < max),
        ChartReason::ValueScale,
    )])
}

/// Resolves the 4 axes of a combination chart with a secondary right value axis: primary
/// `(catAx/dateAx b, valAx l)` for the column group, plus secondary `(deleted catAx/dateAx b/t,
/// valAx r)` referenced by `line_ax_ids`.
fn combo_secondary_axes(
    axes: Vec<Axis>,
    line_ax_ids: &[String],
    cat_ctx: (bool, bool, PlotRules),
) -> Result<(Axis, Axis, Option<Axis>), ChartReason> {
    let (mut pri_cat, mut pri_val, mut sec_cat, mut sec_val) = (None, None, None, None);
    for axis in axes {
        if is_category_axis(&axis, cat_ctx) {
            match (axis.place, axis.deleted) {
                (Some(AxisPlace::Bottom), false) if pri_cat.is_none() => pri_cat = Some(axis),
                (Some(AxisPlace::Bottom | AxisPlace::Top), true) if sec_cat.is_none() => {
                    sec_cat = Some(axis);
                }
                _ => return Err(ChartReason::Axes),
            }
            continue;
        }
        match (axis.kind, axis.place) {
            (AxisKind::Value, Some(AxisPlace::Left)) if pri_val.is_none() => pri_val = Some(axis),
            (AxisKind::Value, Some(AxisPlace::Right)) if sec_val.is_none() => sec_val = Some(axis),
            _ => return Err(ChartReason::Axes),
        }
    }
    let (Some(pri_cat), Some(pri_val), Some(_sec_cat), Some(sec_val)) =
        (pri_cat, pri_val, sec_cat, sec_val)
    else {
        return Err(ChartReason::Axes);
    };
    let line_uses_sec = sec_val
        .id
        .as_ref()
        .is_some_and(|id| line_ax_ids.iter().any(|ref_id| ref_id == id));
    if !line_uses_sec || sec_val.minor_gridlines.is_some() || sec_val.gridlines.is_some() {
        return Err(ChartReason::Axes);
    }
    Ok((pri_cat, pri_val, Some(sec_val)))
}

/// Reads all `<c:axId val="..."/>` identifiers referenced by a chart group node.
fn axis_ids_of(doc: &Document, node: NodeId) -> Vec<String> {
    doc.child_elements(node)
        .filter(|&n| doc.is(n, C, "axId"))
        .filter_map(|n| doc.attribute(n, None, "val").map(str::to_owned))
        .collect()
}

/// Builds a [`SecondaryValueAxis`] from the optional parsed secondary right `valAx`.
fn build_secondary_axis(
    sec: Option<Axis>,
    (group, series): (&ChartGroup, &[ChartSeries]),
    (text, rules, axis_lines, style): (&ChartText, PlotRules, bool, StyleLineMode),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Option<Box<SecondaryValueAxis>>, ChartReason> {
    let Some(sec) = sec else {
        return Ok(None);
    };
    let labels_hidden = sec.deleted || sec.labels == LabelPosition::None;
    if !labels_hidden && sec.labels != LabelPosition::NextTo {
        return Err(ChartReason::AxisNotShown);
    }
    let bar_count = group.secondary_start().unwrap_or(0);
    let line_series = series.get(bar_count..).unwrap_or_default();
    let format =
        value_format(group, &sec, line_series, rules).ok_or(ChartReason::OtherNumberFormat)?;
    let scale = sec.set_scale();
    let (sec_line, sec_ticks) = shown_axis_line(sec.deleted, sec.line, sec.tick_marks);
    let line = if axis_lines {
        let drawn = sec_line.drawn(style, (Geometry::Line, None));
        warnings.extend(drawn.warnings, std::convert::identity);
        drawn.value
    } else {
        ShapeLook::plain(Geometry::Line, None, None)
    };
    let title = match sec.title {
        None => None,
        Some(_) if !rules.draws_axis_titles() || sec.deleted => {
            return Err(ChartReason::AxisTitle);
        }
        Some(own) => Some(
            own.secondary_axis_title(text, warnings)
                .ok_or(ChartReason::AxisTitle)?,
        ),
    };
    let unit_label = if rules.draws_axis_titles() && !sec.deleted {
        sec.unit_label
            .and_then(|label| label.unit_label(text, warnings))
            .map(Box::new)
    } else {
        None
    };
    let (bold, italic) = sec.label_emphasis.drawn(text.bold);
    warnings.extend(sec.label_fill.warnings, std::convert::identity);
    Ok(Some(Box::new(SecondaryValueAxis {
        scale,
        format,
        label_size: text.size(sec.label_size),
        font: text.font(sec.label_font),
        style: AxisTextStyle { bold, italic },
        label_fill: sec.label_fill.value,
        line,
        ticks: axis_lines && sec_ticks == Some(TickMark::Outside),
        labels_hidden,
        display_units: sec.display_units,
        title,
        unit_label,
    })))
}

/// The line and tick marks of an axis, omitted when the axis is deleted (`c:delete val="1"`).
fn shown_axis_line(
    deleted: bool,
    line: ElementLook,
    ticks: Option<TickMark>,
) -> (ElementLook, Option<TickMark>) {
    if deleted {
        (ElementLook::none(), None)
    } else {
        (line, ticks)
    }
}

/// The forms of a drawn case's axes `category` and `value` in its group `group` under the plot
/// rules `rules`, or [`ChartReason::AxisNotShown`] for an axis that is deleted or whose labels
/// stand elsewhere than next to it, besides deleted or `none`-labeled axes under
/// [`PlotRules::draws_deleted_axis`] and `low` category labels under
/// [`PlotRules::draws_low_labels`].
fn axis_forms(
    (category, value): (&Axis, &Axis),
    group: &ChartGroup,
    rules: PlotRules,
) -> Result<AxisForms, ChartReason> {
    let allow_hidden = rules.draws_deleted_axis();
    let forms = AxisForms {
        value_labels: match (value.deleted, value.labels) {
            _ if matches!(group, ChartGroup::Scatter { .. }) || !allow_hidden => ValueLabels::Shown,
            (true, _) => ValueLabels::Deleted,
            (false, LabelPosition::None) => ValueLabels::Hidden,
            (false, _) => ValueLabels::Shown,
        },
        category_hidden: (category.deleted || category.labels == LabelPosition::None)
            && allow_hidden,
        low_labels: !category.deleted
            && category.labels == LabelPosition::Low
            && matches!(
                group,
                ChartGroup::Columns { .. }
                    | ChartGroup::Bars { .. }
                    | ChartGroup::Columns3D { .. }
                    | ChartGroup::Lines { .. }
                    | ChartGroup::Areas { .. }
                    | ChartGroup::Combo { .. }
            )
            && rules.draws_low_labels(),
        category_label_skip: category.label_skip,
        category_rotation: category.label_rotation,
        category_order: if category.scaling.orientation == Orientation::MaxMin
            && rules.draws_style_look()
            && !matches!(
                group,
                ChartGroup::Scatter { .. } | ChartGroup::Columns3D { .. }
            ) {
            CategoryOrder::Reversed
        } else {
            CategoryOrder::Normal
        },
    };
    let category_shown = forms.category_hidden
        || (!category.deleted && (category.labels == LabelPosition::NextTo || forms.low_labels));
    let value_shown =
        forms.value_labels.absent() || (!value.deleted && value.labels == LabelPosition::NextTo);
    meets([(category_shown && value_shown, ChartReason::AxisNotShown)])?;
    Ok(forms)
}

/// The x axis and the value axis of a scatter group's `axes`: its two value axes, the one below
/// the plot area (`c:axPos val="b"`) and the one at its left (`l`), or why not: another set of
/// axes, an x axis that draws minor gridlines, or one with an unsupported scale (negative
/// minimum, logarithm, inverted orientation, or non-positive unit).
fn x_and_y(axes: Vec<Axis>, rules: PlotRules) -> Result<(Axis, Axis), ChartReason> {
    let [first, second] = <[Axis; 2]>::try_from(axes).map_err(|_| ChartReason::ScatterAxes)?;
    let (x, y) = match (first.place, second.place) {
        (Some(AxisPlace::Bottom), Some(AxisPlace::Left)) => (first, second),
        (Some(AxisPlace::Left), Some(AxisPlace::Bottom)) => (second, first),
        _ => return Err(ChartReason::ScatterAxes),
    };
    let scaling = &x.scaling;
    meets([
        (
            x.kind == AxisKind::Value && y.kind == AxisKind::Value,
            ChartReason::ScatterAxes,
        ),
        (
            x.minor_gridlines.is_none() || rules.draws_style_look(),
            ChartReason::XGridlines,
        ),
        (
            scaling.log_base.is_none()
                && scaling.orientation == Orientation::MinMax
                && x.major_unit.is_none_or(Decimal::is_positive)
                && x.minor_unit.is_none_or(Decimal::is_positive)
                && scaling.min.is_none_or(|min| !min.digits.is_negative())
                && scaling.max.is_none_or(Decimal::is_positive)
                && scaling
                    .min
                    .zip(scaling.max)
                    .is_none_or(|(min, max)| min < max),
            ChartReason::ValueScale,
        ),
    ])?;
    Ok((x, y))
}

/// Whether `axis` acts as a category axis: `<c:catAx>` always, an unscaled `minMax` `<c:dateAx>`
/// when the series carry string/multi-level categories (`text_categories`), or a serial numeric
/// `<c:dateAx>` when `numeric_categories` holds under `rules`.
fn is_category_axis(
    axis: &Axis,
    (text_categories, numeric_categories, rules): (bool, bool, PlotRules),
) -> bool {
    match axis.kind {
        AxisKind::Category => true,
        AxisKind::Date => {
            (text_categories
                && axis.scaling.min.is_none()
                && axis.scaling.max.is_none()
                && axis.scaling.log_base.is_none()
                && axis.scaling.orientation == Orientation::MinMax)
                || date_axis::is_numeric_date_axis(axis, numeric_categories, rules)
        }
        AxisKind::Value | AxisKind::Series => false,
    }
}

/// The one category axis (`catAx` or supported `dateAx`) and the one value axis of `axes`, or
/// `None` when it has another number of either.
fn category_and_value(axes: Vec<Axis>, cat_ctx: (bool, bool, PlotRules)) -> Option<(Axis, Axis)> {
    let (mut category, mut value) = (None, None);
    for axis in axes {
        let slot = if is_category_axis(&axis, cat_ctx) {
            &mut category
        } else if axis.kind == AxisKind::Value {
            &mut value
        } else {
            continue;
        };
        if slot.replace(axis).is_some() {
            return None;
        }
    }
    Some((category?, value?))
}

/// The line of a chart element (`a:ln` of its `c:spPr`), as a shape whose geometry is a line,
/// with the warnings of its reading, and whether the element has properties.
fn line_look(doc: &Document, node: NodeId) -> ElementLook {
    let mut warnings = Warnings::new();
    let props = doc.child(node, C, "spPr");
    let look = ShapeLook::read_line(doc, props, &mut warnings);
    ElementLook {
        look: Warned::new(look, warnings),
        written: props.is_some(),
    }
}

/// The `val` attribute of a child of `node`, such as `c:barDir`.
fn value<'a>(doc: &'a Document, node: NodeId, name: &str) -> Option<&'a str> {
    doc.child(node, C, name)
        .and_then(|child| doc.attribute(child, None, "val"))
}

/// The case of the `val` attribute of the child `name` of `node`, such as `c:legendPos`, as
/// the simple type's table `table` reads it: `None` when the child or its value is missing,
/// and when the value is no name of the type, with a warning that it counts as missing.
fn val_case<T: Clone>(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
    table: &'static Values<T>,
) -> Option<T> {
    let child = reader.doc.child(node, C, name)?;
    reader.enumeration_in(child, (None, "val"), table)
}

/// The `val` attribute of the child `name` of `node`, such as `c:gapWidth`, read by `parse`: a
/// value that does not read counts as missing, with a warning.
fn read_value<T>(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    let child = reader.doc.child(node, C, name)?;
    reader.or_missing_in(child, (None, "val"), parse)
}

/// The name of a series (`c:tx`): the first cached point of its cell reference
/// (`c:strRef/c:strCache`), or its own text (`c:v`).
fn series_name(doc: &Document, ser: NodeId) -> Option<String> {
    let tx = doc.child(ser, C, "tx")?;
    let value = match doc.child(tx, C, "strRef") {
        Some(reference) => {
            let cache = doc.child(reference, C, "strCache")?;
            let point = doc
                .child_elements(cache)
                .find(|&n| doc.is(n, C, "pt") && doc.attribute(n, None, "idx") == Some("0"))?;
            doc.child(point, C, "v")?
        }
        None => doc.child(tx, C, "v")?,
    };
    Some(doc.text_content(value))
}

/// A count or an index of a chart's points (`xsd:unsignedInt`), as [`f_office_drawingml::integer`]
/// reads it.
fn point_number(value: &str) -> Option<usize> {
    usize::try_from(f_office_drawingml::integer(value)?).ok()
}

/// The label format of the value labels of a chart whose value axis is `axis` and whose series
/// are `series` under `rules`: the axis' own, else the first series' cache format (or General
/// without series), or `None` when the target does not write the format.
fn value_format(
    group: &ChartGroup,
    axis: &Axis,
    series: &[ChartSeries],
    rules: PlotRules,
) -> Option<LabelFormat> {
    let place = LabelPlace::ValueAxis;
    if let Some(own) = &axis.own_format {
        return own.decided(rules, place);
    }
    let percent_default = matches!(group.line_stacking(), Some(BarStacking::PercentStacked))
        || matches!(group.stacking(), Some(BarStacking::PercentStacked));
    let percent_format = percent_default
        .then(|| FormatCode("0%".to_owned()).decided(rules, place))
        .flatten();
    match series.first().map(ChartSeries::axis_format) {
        None => percent_format.or_else(|| FormatCode::general().decided(rules, place)),
        Some(first) if first.is_general() => percent_format.or_else(|| first.decided(rules, place)),
        Some(first) => first.decided(rules, place),
    }
}

/// The number format code that an axis sets for its labels (`c:numFmt`), or `None` when it sets
/// none or takes the source's (`sourceLinked` on). A format without its format code gives an
/// empty code, which no target writes.
fn own_format(doc: &Document, axis: NodeId) -> Option<FormatCode> {
    let format = doc.child(axis, C, "numFmt")?;
    let linked = doc
        .attribute(format, None, "sourceLinked")
        .and_then(crate::on_off::read)
        .unwrap_or(false);
    if linked {
        return None;
    }
    Some(FormatCode(
        doc.attribute(format, None, "formatCode")
            .unwrap_or_default()
            .to_owned(),
    ))
}

/// The numeric data container (`c:numRef/c:numCache` or `c:numLit`) of child `values` of `ser`.
fn numeric_data_node(doc: &Document, ser: NodeId, values: &str) -> Option<NodeId> {
    let val = doc.child(ser, C, values)?;
    doc.child(val, C, "numRef")
        .and_then(|num| doc.child(num, C, "numCache"))
        .or_else(|| doc.child(val, C, "numLit"))
}

/// The format code of a series' numeric values (`c:formatCode` of the `c:numCache` or `c:numLit`
/// of its child `values`, such as `c:val`): General without one. Only line breaks are trimmed so
/// trailing literal spaces (such as `0.0\ \ `) stay intact.
fn cache_format(doc: &Document, ser: NodeId, values: &str) -> FormatCode {
    numeric_data_node(doc, ser, values)
        .and_then(|cache| doc.child(cache, C, "formatCode"))
        .map_or_else(FormatCode::general, |code| {
            FormatCode(doc.text_content(code).trim_matches(['\r', '\n']).to_owned())
        })
}

/// Sparse per-point `<c:pt idx="..." formatCode="...">` overrides inside a series' `<c:numCache>`
/// or `<c:numLit>` whose format code is non-empty and differs from the header `base`.
fn cache_point_formats(
    doc: &Document,
    ser: NodeId,
    values: &str,
    base: &FormatCode,
) -> Vec<(usize, FormatCode)> {
    let Some(cache) = numeric_data_node(doc, ser, values) else {
        return Vec::new();
    };
    doc.child_elements(cache)
        .filter(|&n| doc.is(n, C, "pt"))
        .filter_map(|pt| {
            let idx = doc.attribute(pt, None, "idx").and_then(point_number)?;
            let code = doc
                .attribute(pt, None, "formatCode")?
                .trim_matches(['\r', '\n']);
            (!code.is_empty() && code != base.0).then(|| (idx, FormatCode(code.to_owned())))
        })
        .collect()
}

/// The numeric values of a series (`c:numRef/c:numCache` or `c:numLit` of its child `values`, such
/// as `c:val`, `c:xVal`, or `c:yVal`), as [`CachedValues`] tells them apart.
fn cached_values(reader: &mut PartReader, ser: NodeId, values: &str) -> CachedValues {
    let doc = reader.doc;
    let Some(val) = doc.child(ser, C, values) else {
        return CachedValues::Unread;
    };
    let cache = if let Some(reference) = doc.child(val, C, "numRef") {
        let Some(cache) = doc.child(reference, C, "numCache") else {
            return CachedValues::Uncached;
        };
        cache
    } else if let Some(literal) = doc.child(val, C, "numLit") {
        literal
    } else {
        return CachedValues::Unread;
    };
    cached_points(reader, cache, Decimal::parse).map_or(CachedValues::Unread, CachedValues::Points)
}

/// The categories of a series (`c:cat`): string points (`c:strRef/c:strCache` or `c:strLit`),
/// numeric points (`c:numRef/c:numCache` or `c:numLit` with their `c:formatCode`),
/// [`CategoryCache::Omitted`] without `c:cat`, or [`CategoryCache::Other`] for multi-level,
/// uncached, or unreadable categories.
fn category_texts(reader: &mut PartReader, ser: NodeId) -> CategoryCache {
    let doc = reader.doc;
    let Some(categories) = doc.child(ser, C, "cat") else {
        return CategoryCache::Omitted;
    };
    if let Some(cache) = doc
        .child(categories, C, "strRef")
        .and_then(|reference| doc.child(reference, C, "strCache"))
        .or_else(|| doc.child(categories, C, "strLit"))
    {
        return cached_points(reader, cache, |text| Some(text.to_owned()))
            .map_or(CategoryCache::Other, CategoryCache::Strings);
    }
    if let Some(cache) = doc
        .child(categories, C, "numRef")
        .and_then(|reference| doc.child(reference, C, "numCache"))
        .or_else(|| doc.child(categories, C, "numLit"))
    {
        let format = doc
            .child(cache, C, "formatCode")
            .map_or_else(FormatCode::general, |code| {
                FormatCode(doc.text_content(code).trim_matches(['\r', '\n']).to_owned())
            });
        return cached_points(reader, cache, Decimal::parse).map_or(
            CategoryCache::Other,
            |points| CategoryCache::Numbers { format, points },
        );
    }
    if let Some(cache) = doc
        .child(categories, C, "multiLvlStrRef")
        .and_then(|reference| doc.child(reference, C, "multiLvlStrCache"))
    {
        return read_multi_lvl_cache(reader, cache).map_or(CategoryCache::Other, |mut levels| {
            if levels.len() == 1 {
                CategoryCache::Strings(levels.pop().unwrap_or_default())
            } else {
                CategoryCache::MultiLevel(levels)
            }
        });
    }
    CategoryCache::Other
}

/// Reads `<c:pt idx="..."><c:v>...</c:v></c:pt>` children of `parent` into a vector of `count`
/// points parsed by `parse`.
fn read_pt_elements<T: Clone>(
    reader: &mut PartReader,
    parent: NodeId,
    count: usize,
    parse: &impl Fn(&str) -> Option<T>,
) -> Option<Vec<Option<T>>> {
    let doc = reader.doc;
    let mut values = vec![None; count];
    for point in doc.child_elements(parent).filter(|&n| doc.is(n, C, "pt")) {
        let index = reader.or_missing_in(point, (None, "idx"), point_number)?;
        let text = doc.child(point, C, "v").map(|v| doc.text_content(v))?;
        *values.get_mut(index)? = Some(parse(&text)?);
    }
    Some(values)
}

/// Reads `<c:multiLvlStrCache>` into a list of levels ordered innermost (`lvl[0]`) to outermost.
fn read_multi_lvl_cache(
    reader: &mut PartReader,
    cache: NodeId,
) -> Option<Vec<Vec<Option<String>>>> {
    let doc = reader.doc;
    let points = read_value(reader, cache, "ptCount", point_number)?;
    if points > MAX_CHART_POINTS {
        return None;
    }
    let parse_str = |text: &str| Some(text.to_owned());
    let mut levels = Vec::new();
    for lvl in doc.child_elements(cache).filter(|&n| doc.is(n, C, "lvl")) {
        levels.push(read_pt_elements(reader, lvl, points, &parse_str)?);
    }
    (!levels.is_empty()).then_some(levels)
}

/// The points of a cache of a chart's data (`c:numCache`, `c:strCache` or their literal forms),
/// each read with `parse`, one for each index below the cache's count, `None` at an index
/// without a point (a blank point); `None` for a cache without a count, a count above
/// [`MAX_CHART_POINTS`], or a point whose index or value does not read.
fn cached_points<T: Clone>(
    reader: &mut PartReader,
    cache: NodeId,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<Vec<Option<T>>> {
    let points = read_value(reader, cache, "ptCount", point_number)?;
    // The count sets the size of the vector, so a count above the limit gives no points.
    if points > MAX_CHART_POINTS {
        return None;
    }
    read_pt_elements(reader, cache, points, &parse)
}

/// The values of a series as its part caches them (`c:numCache` of its `c:val`, or of another
/// values element such as `c:yVal`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum CachedValues {
    /// A value for each index below the cache's count, `None` at an index whose point the cache
    /// leaves out (a blank point), as [`cached_points`] reads them.
    Points(Vec<Option<Decimal>>),
    /// A reference without a cache (`c:numRef` without `c:numCache`).
    Uncached,
    /// Values that F-Office does not read: no reference (such as values of the series' own,
    /// `c:numLit`), or a cache that [`cached_points`] does not read.
    Unread,
}

impl CachedValues {
    /// The values when the cache holds one for each index below its count.
    fn full(&self) -> Option<Vec<Decimal>> {
        match self {
            Self::Points(points) => points.iter().copied().collect(),
            Self::Uncached | Self::Unread => None,
        }
    }

    /// The values of a drawn series in a chart that shows its blank points as `blanks`, one
    /// for each category, `None` at a blank point that draws nothing. On a target that draws
    /// blank points (`rules`, [`PlotRules::draws_blank_points`]), a blank point of a chart
    /// group that has them (`blank_group`, [`ChartGroup::has_blank_points`]) is a gap or the
    /// value zero; any other blank point, a series without a cache, a blank point that a line
    /// spans, and values that F-Office does not read give [`ChartReason::SeriesValues`].
    fn drawn(
        self,
        (blank_group, blanks): (bool, BlankPoints),
        rules: PlotRules,
    ) -> Result<Vec<Option<Decimal>>, ChartReason> {
        let points = match self {
            Self::Points(points) if points.iter().all(Option::is_some) => return Ok(points),
            Self::Points(points) => points,
            Self::Uncached | Self::Unread => return Err(ChartReason::SeriesValues),
        };
        if !rules.draws_blank_points() || !blank_group {
            return Err(ChartReason::SeriesValues);
        }
        match blanks {
            BlankPoints::Gap => Ok(points),
            BlankPoints::Zero => Ok(points
                .into_iter()
                .map(|point| Some(point.unwrap_or(Decimal::ZERO)))
                .collect()),
            BlankPoints::Span => Err(ChartReason::SeriesValues),
        }
    }
}

/// How a chart shows the blank points of its series (`c:dispBlanksAs` of `c:chart`, ECMA-376
/// Part 1, 21.2.2.42).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlankPoints {
    /// `gap`: a blank point draws nothing.
    Gap,
    /// `zero`: a blank point draws as the value zero.
    Zero,
    /// `span`: a line joins the points beside a blank point.
    Span,
}

impl BlankPoints {
    /// How the chart `chart` (`c:chart`) shows its blank points: as its `c:dispBlanksAs` says,
    /// and as zero, the attribute's default, without the element or its value, or for a value
    /// that the schema does not name.
    fn read(doc: &Document, chart: NodeId) -> Self {
        match doc
            .child(chart, C, "dispBlanksAs")
            .and_then(|node| doc.attribute(node, None, "val"))
        {
            Some("gap") => Self::Gap,
            Some("span") => Self::Span,
            _ => Self::Zero,
        }
    }
}

/// The names of a drawn chart's categories from the texts of its first series' categories
/// `texts`, each `None` for a category whose text the cache leaves out: on a target that draws
/// blank points (`rules`, [`PlotRules::draws_blank_points`]), such a category takes an empty
/// name; elsewhere a chart with one has no names.
/// The first series' category cache for non-scatter chart groups (`None` for scatter charts).
fn first_categories(group: &ChartGroup, series: &[ChartSeries]) -> Option<CategoryCache> {
    if matches!(group, ChartGroup::Scatter { .. }) {
        return None;
    }
    series.first().map(|first| first.categories.clone())
}

/// Resolves `(category_names, category_levels)` for `cache` over `count` categories under `rules`.
fn category_names_and_levels(
    cache: Option<CategoryCache>,
    category_axis: &Axis,
    count: usize,
    rules: PlotRules,
) -> (Option<Vec<String>>, Option<CategoryLevels>) {
    if let Some(CategoryCache::MultiLevel(mut levels)) = cache {
        if !rules.draws_blank_points() || levels.len() < 2 {
            return (None, None);
        }
        for level in &mut levels {
            level.resize(count, None);
        }
        let Some(first) = levels.first() else {
            return (None, None);
        };
        let inner = first
            .iter()
            .map(|entry| entry.clone().unwrap_or_default())
            .collect();
        return (
            Some(inner),
            Some(CategoryLevels {
                levels,
                flattened: category_axis.no_multi_lvl_lbl,
            }),
        );
    }
    (
        category_names(cache, category_axis.own_format.as_ref(), count, rules),
        None,
    )
}

/// The category names drawn for `cache` over `count` categories under `rules`, using
/// `axis_own` (`c:catAx/c:numFmt` with `sourceLinked="0"`) over a numeric cache's own
/// `c:formatCode` when present. On a target that draws blank points, the chart has as many
/// categories as its values, whatever the names' count: a cache that counts fewer names gives
/// the categories beyond its count empty names, and the names beyond the categories are not
/// drawn.
fn category_names(
    cache: Option<CategoryCache>,
    axis_own: Option<&FormatCode>,
    count: usize,
    rules: PlotRules,
) -> Option<Vec<String>> {
    let mut names = match cache? {
        CategoryCache::Strings(texts) => string_category_names(texts, rules)?,
        CategoryCache::Numbers { format, points } => {
            let code = axis_own.unwrap_or(&format);
            let label_format = code.decided(rules, LabelPlace::CategoryAxis)?;
            numeric_category_names(points, &label_format, rules)?
        }
        CategoryCache::Omitted => {
            FormatCode::general().decided(rules, LabelPlace::CategoryAxis)?;
            (1..=count).map(|index| index.to_string()).collect()
        }
        CategoryCache::MultiLevel(_) | CategoryCache::Other => return None,
    };
    if rules.draws_blank_points() {
        names.resize(count, String::new());
    }
    (names.len() == count).then_some(names)
}

/// Resolves string category points into strings, turning blank points into empty strings when
/// `rules` draws blank points.
fn string_category_names(texts: Vec<Option<String>>, rules: PlotRules) -> Option<Vec<String>> {
    if rules.draws_blank_points() {
        Some(texts.into_iter().map(Option::unwrap_or_default).collect())
    } else {
        texts.into_iter().collect()
    }
}

/// Formats numeric category points with `format`, turning blank points into empty strings when
/// `rules` draws blank points and leaving out labels whose format sets a section color.
fn numeric_category_names(
    points: Vec<Option<Decimal>>,
    format: &LabelFormat,
    rules: PlotRules,
) -> Option<Vec<String>> {
    let blanks = rules.draws_blank_points();
    points
        .into_iter()
        .map(|point| match point {
            Some(value) => plain_written(&format.write(value)?),
            None if blanks => Some(String::new()),
            None => None,
        })
        .collect()
}

/// Flattens a `WrittenLabel` without a section color into plain text (mapping space-wide blanks
/// to ASCII spaces).
fn plain_written(written: &WrittenLabel) -> Option<String> {
    if written.color.is_some() {
        return None;
    }
    let mut out = String::new();
    for piece in &written.pieces {
        match piece {
            LabelPiece::Text(text) => out.push_str(text),
            LabelPiece::Blank(_) => out.push(' '),
        }
    }
    Some(out)
}

/// Explicit category label orientation from `<c:txPr><a:bodyPr rot="..."/>`.
fn text_rotation(doc: &Document, node: NodeId) -> CategoryRotation {
    const DIAGONAL: i64 = -QUARTER_TURN / 2;
    const VERTICAL: i64 = -QUARTER_TURN;
    let Some(rot) = doc
        .child(node, C, "txPr")
        .and_then(|tx| doc.child(tx, A, "bodyPr"))
        .and_then(|body| doc.attribute(body, None, "rot"))
        .and_then(f_office_drawingml::integer)
    else {
        return CategoryRotation::Auto;
    };
    match rot {
        0 => CategoryRotation::Upright,
        DIAGONAL => CategoryRotation::Diagonal,
        VERTICAL => CategoryRotation::Vertical,
        _ => CategoryRotation::Auto,
    }
}

/// The raw size of the text of a chart element (`a:defRPr sz` of its `c:txPr`), in hundredths of
/// a point.
fn text_size_hundredths(reader: &mut PartReader, node: NodeId) -> Option<i64> {
    default_run(reader.doc, node)
        .and_then(|run| reader.or_missing_in(run, (None, "sz"), f_office_drawingml::integer))
}

/// The size of the text of a chart element (`a:defRPr sz` of its `c:txPr`), in half-points.
fn text_size(reader: &mut PartReader, node: NodeId) -> Option<i64> {
    text_size_hundredths(reader, node)
        .map(|hundredths| hundredths * HALF_POINTS_PER_POINT / PERCENT)
}

/// The fill of the text of a chart element (`a:solidFill` of its `a:defRPr`), or `None` when it
/// sets none.
fn text_fill(doc: &Document, node: NodeId) -> Look<Option<DrawColor>> {
    let mut warnings = Warnings::new();
    let fill = default_run(doc, node)
        .and_then(|run| doc.child(run, A, "solidFill"))
        .and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
    Warned::new(fill, warnings)
}

/// The font of the text of a chart element (`a:latin` of its `a:defRPr`).
fn text_font(doc: &Document, node: NodeId) -> Option<FontRef> {
    let latin = default_run(doc, node).and_then(|run| doc.child(run, A, "latin"))?;
    doc.attribute(latin, None, "typeface")
        .map(FontRef::of_typeface)
}

/// The face of the complex script text of a chart element (`a:cs` of its `a:defRPr`).
fn text_complex_font(doc: &Document, node: NodeId) -> Option<FontRef> {
    let complex = default_run(doc, node).and_then(|run| doc.child(run, A, "cs"))?;
    doc.attribute(complex, None, "typeface")
        .map(FontRef::of_typeface)
}

/// Reads an optional boolean attribute `name` on a default run properties element `run`.
fn run_flag(doc: &Document, run: Option<NodeId>, name: &str) -> Option<bool> {
    run.and_then(|r| doc.attribute(r, None, name))
        .map(f_office_drawingml::boolean)
}

/// The default run properties of a chart element's text (`c:txPr/a:p/a:pPr/a:defRPr`).
fn default_run(doc: &Document, node: NodeId) -> Option<NodeId> {
    let text = doc.child(node, C, "txPr")?;
    let paragraph = doc.child(text, A, "p")?;
    let props = doc.child(paragraph, A, "pPr")?;
    doc.child(props, A, "defRPr")
}

/// The chart's title: shown when the chart has a `c:title` and does not delete its automatic
/// title (`c:autoTitleDeleted`, read as [`Flag::is_on`] reads it), deleted when it deletes its
/// automatic title and has no `c:title`, the automatic title of a chart whose series are as
/// `automatic` says when it has neither, and else unknown. A shown title's lines are the
/// paragraphs of its own text (`c:rich`), or one line for an automatic title. `series` gives
/// the automatic title and the cached name of the chart's first series.
fn title(
    reader: &mut PartReader,
    chart: NodeId,
    series: (AutomaticTitle, Option<String>),
) -> TitleState {
    let doc = reader.doc;
    let deleted =
        Flag::of(doc, chart, "autoTitleDeleted").reads_on(reader.missing_chart_flags(), false);
    let (automatic, first_name) = series;
    let series = TitleSeries {
        automatic,
        first_name,
    };
    match doc.child(chart, C, "title") {
        None if deleted => TitleState::Deleted,
        None => TitleState::Automatic(automatic),
        Some(node) => TitleState::Shown(Box::new(shown_title(
            reader,
            node,
            OwnText::Placeholder(series),
        ))),
    }
}

/// A title (`c:title`) of a chart or an axis, or an axis' display unit label
/// (`c:dispUnitsLbl`): its lines, what its places write, its text, the
/// corner of its manual layout and its turn. F-Office does not draw the text of a title that
/// overlaps the plot area or whose manual layout gives no corner ([`ManualLayout::corner`]); a
/// title without text of its own (`c:tx`) has the text `placeholder`: the target's placeholder
/// for a chart's series, or none.
fn shown_title(reader: &mut PartReader, node: NodeId, placeholder: OwnText) -> OwnTitle {
    let doc = reader.doc;
    let rich = doc
        .child(node, C, "tx")
        .and_then(|tx| doc.child(tx, C, "rich"));
    let paragraphs: Vec<NodeId> = rich.map_or_default(|rich| {
        doc.child_elements(rich)
            .filter(|&n| doc.is(n, A, "p"))
            .collect()
    });
    let mut warnings = Warnings::new();
    let mut place = |props: Option<NodeId>| {
        props.map_or_default(|props| TitleProps::read(reader, props, &mut warnings))
    };
    let first_run = paragraphs
        .iter()
        .flat_map(|&p| doc.child_elements(p).filter(|&n| doc.is(n, A, "r")))
        .find_map(|r| doc.child(r, A, "rPr"));
    let paragraph_default = paragraphs
        .first()
        .and_then(|&p| doc.child(p, A, "pPr"))
        .and_then(|props| doc.child(props, A, "defRPr"));
    let places = [
        place(first_run),
        place(paragraph_default),
        place(default_run(doc, node)),
    ];
    let layout = doc
        .child(node, C, "layout")
        .and_then(|layout| doc.child(layout, C, "manualLayout"))
        .map(|manual| ManualLayout::read(reader, manual));
    let corner = layout.as_ref().and_then(ManualLayout::corner);
    // A display unit label (`c:dispUnitsLbl`) has no overlay in its schema, so it has no
    // missing overlay to read either.
    let overlay = doc.is(node, C, "title")
        && Flag::of(doc, node, "overlay").reads_on(reader.missing_chart_flags(), false);
    let text = if layout.is_some() && corner.is_none() {
        OwnText::Undrawn
    } else if doc.child(node, C, "tx").is_none() {
        placeholder
    } else {
        title_lines(reader, node, &paragraphs, &places[2]).unwrap_or(OwnText::Undrawn)
    };
    let line_count = match &text {
        OwnText::Lines(lines) => lines.len().max(1),
        OwnText::Styled(lines) => lines.len().max(1),
        OwnText::Placeholder(_) | OwnText::Undrawn => paragraphs.len().max(1),
    };
    let box_look = doc
        .child(node, C, "spPr")
        .and_then(|props| read_title_box(doc, props, &mut warnings));
    OwnTitle {
        lines: line_count,
        places,
        text,
        corner,
        turn: TitleTurn::of(doc, node),
        overlay,
        box_look: box_look.map(Box::new),
        warnings,
    }
}

/// The text of each line of the chart's own title `node` whose rich text has `paragraphs` and
/// whose own text properties write `own_default`: each paragraph's runs (splitting embedded
/// newlines and `<a:br/>` line-break elements into separate lines), or the cached text of its
/// reference (`c:strRef`). Returns [`OwnText::Lines`] when all runs share uniform resolved
/// properties, [`OwnText::Styled`] when runs differ in size, bold, italic, font, or fill, and
/// `None` for a title that F-Office does not draw (one without text of its own, or one whose
/// rich text holds an unsupported element such as a field).
fn title_lines(
    reader: &mut PartReader,
    node: NodeId,
    paragraphs: &[NodeId],
    own_default: &TitleProps,
) -> Option<OwnText> {
    let doc = reader.doc;
    let tx = doc.child(node, C, "tx")?;
    if let Some(reference) = doc.child(tx, C, "strRef") {
        let cache = doc.child(reference, C, "strCache")?;
        let point = doc
            .child_elements(cache)
            .find(|&n| doc.is(n, C, "pt") && doc.attribute(n, None, "idx") == Some("0"))?;
        return Some(OwnText::Lines(vec![
            doc.text_content(doc.child(point, C, "v")?),
        ]));
    }
    doc.child(tx, C, "rich")?;
    let mut raw_lines = Vec::with_capacity(paragraphs.len());
    for &paragraph in paragraphs {
        read_paragraph_runs(reader, paragraph, own_default, &mut raw_lines)?;
    }
    if lines_are_uniform(&raw_lines) {
        let plain = raw_lines
            .into_iter()
            .map(|line| {
                line.runs
                    .into_iter()
                    .map(|run| run.text)
                    .collect::<String>()
            })
            .collect();
        Some(OwnText::Lines(plain))
    } else {
        Some(OwnText::Styled(raw_lines))
    }
}

/// Returns `true` when every run in `lines` shares the first run's resolved [`TitleProps`] and
/// every empty line's `default_size` agrees with that size (or is omitted).
fn lines_are_uniform(lines: &[RawTitleLine]) -> bool {
    let Some(first) = lines
        .iter()
        .find_map(|line| line.runs.first().map(|r| &r.props))
    else {
        return true;
    };
    lines.iter().all(|line| {
        line.runs.iter().all(|run| run.props == *first)
            && (!line.runs.is_empty()
                || line.default_size.is_none()
                || line.default_size == first.size)
    })
}

/// Reads the runs of title paragraph `paragraph` (inheriting `paragraph`'s `defRPr` and
/// `own_default`), splitting embedded `\n` and `<a:br/>` elements into separate
/// [`RawTitleLine`]s, or returns `None` when `paragraph` holds something other than runs, line
/// breaks, and paragraph properties.
fn read_paragraph_runs(
    reader: &mut PartReader,
    paragraph: NodeId,
    own_default: &TitleProps,
    out: &mut Vec<RawTitleLine>,
) -> Option<()> {
    let doc = reader.doc;
    let mut warnings = Warnings::new();
    let para_default = doc
        .child(paragraph, A, "pPr")
        .and_then(|props| doc.child(props, A, "defRPr"))
        .map_or_default(|props| TitleProps::read(reader, props, &mut warnings))
        .or(own_default);
    let default_size = para_default.size;
    let mut current = RawTitleLine {
        runs: Vec::new(),
        default_size,
    };
    for child in doc.child_elements(paragraph) {
        if doc.is(child, A, "r") {
            let props = doc
                .child(child, A, "rPr")
                .map_or_default(|props| TitleProps::read(reader, props, &mut warnings))
                .or(&para_default);
            let text = doc
                .child(child, A, "t")
                .map_or_default(|t| doc.text_content(t));
            push_split_run(&text, &props, default_size, &mut current, out);
        } else if doc.is(child, A, "br") {
            let br_size = doc
                .child(child, A, "rPr")
                .and_then(|props| TitleProps::read(reader, props, &mut warnings).size)
                .or(default_size);
            if current.runs.is_empty() && current.default_size.is_none() {
                current.default_size = br_size;
            }
            out.push(std::mem::replace(
                &mut current,
                RawTitleLine {
                    runs: Vec::new(),
                    default_size: br_size,
                },
            ));
        } else if !(doc.is(child, A, "pPr") || doc.is(child, A, "endParaRPr")) {
            return None;
        }
    }
    out.push(current);
    Some(())
}

/// Splits `text` on `\n` (stripping trailing `\r`), pushing completed lines into `out` and
/// leaving the trailing segment on `current`.
fn push_split_run(
    text: &str,
    props: &TitleProps,
    default_size: Option<i64>,
    current: &mut RawTitleLine,
    out: &mut Vec<RawTitleLine>,
) {
    let mut parts = text.split('\n');
    if let Some(first) = parts.next() {
        let piece = first.trim_end_matches('\r');
        if !piece.is_empty() {
            current.runs.push(RawTitleRun {
                text: piece.to_owned(),
                props: props.clone(),
            });
        }
    }
    for part in parts {
        out.push(std::mem::replace(
            current,
            RawTitleLine {
                runs: Vec::new(),
                default_size,
            },
        ));
        let piece = part.trim_end_matches('\r');
        if !piece.is_empty() {
            current.runs.push(RawTitleRun {
                text: piece.to_owned(),
                props: props.clone(),
            });
        }
    }
}

#[cfg(test)]
impl Columns {
    /// A chart of `series` over `categories` in the plain look, for the tests of layout: no
    /// gridlines, axis lines without a line, no tick marks, the minor font at 9 pt, a legend at
    /// the bottom and the automatic plot area, scale and crossings.
    pub(crate) fn plain(
        series: Vec<Series>,
        categories: usize,
        group: ChartGroup,
        title: Option<Title>,
    ) -> Self {
        Self {
            series,
            categories,
            group,
            title,
            legend: Some(LegendPlace::Bottom),
            legend_box: LegendBox::Automatic,
            legend_overlay: false,
            label_size: 18,
            legend_size: 18,
            value_label_size: 18,
            text_size: CHART_TEXT_SIZE,
            text_font: FontRef::MinorLatin,
            font: FontRef::MinorLatin,
            category_font: None,
            category_complex_font: None,
            axis_styles: AxisStyles::default(),
            gridlines: None,
            minor_gridlines: None,
            x_gridlines: None,
            x_minor_gridlines: None,
            axis: ShapeLook::plain(Geometry::Line, None, None),
            value_axis: ShapeLook::plain(Geometry::Line, None, None),
            ticks: OutsideTicks::default(),
            plot_place: PlotPlace::Automatic,
            scale: SetScale::default(),
            category_crossing: Some(CategoryCrossing::AutoZero),
            axis_titles: AxisTitles::NONE,
            value_format: Some(LabelFormat::all_digits()),
            category_names: None,
            category_levels: None,
            value_label_fill: None,
            category_label_fill: None,
            legend_font: FontRef::MinorLatin,
            legend_complex_font: None,
            legend_fill: None,
            legend_text: LegendText::default(),
            other_labels: false,
            axis_forms: AxisForms::default(),
            secondary_axis: None,
            data_table: None,
            display_units: None,
            unit_label: None,
            draw_unit_labels: false,
            plot_area_look: None,
            legend_box_look: None,
            series_outlines: Vec::new(),
            series_shadows: Vec::new(),
            series_error_bars: Vec::new(),
            x_error_bars: Vec::new(),
            trendlines: Vec::new(),
            category_places: CategoryPlaces::default(),
            left_out: LeftOutExtras::default(),
            empty_date_slots: Vec::new(),
        }
    }
}

mod columns_3d;
mod date_axis;
mod error_bars;
mod label_format;
mod pie;
mod trendlines;
pub(crate) mod user_shapes;

pub(crate) use columns_3d::{BarShape, ColumnView, WallLook};
pub use error_bars::{ErrorBarType, ErrorBarValue, ErrorBars};
pub(crate) use pie::PieView;
pub use trendlines::{
    CategoryPlaces, LeftOutExtras, Trendline, TrendlineKind, TrendlineLabel, TrendlineText,
};

pub(crate) use label_format::all_digits;
pub use label_format::{LabelFormat, LabelPiece, LabelPlace, WrittenLabel};

#[cfg(test)]
mod tests;
