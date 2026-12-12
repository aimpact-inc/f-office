//! Chart data tables (`c:dTable`, ECMA-376 Part 1, 21.2.2.54) drawn directly beneath the plot
//! area of column, line, and combination charts on targets with `ChartPlotArea::FontLines`.
//!
//! A data table replaces the category axis labels with a header row (`LabelLines::band()` tall)
//! holding each category name centered in its band, followed by one row per series
//! (`lines.line + CHART_DATA_TABLE_ROW_PAD` tall) holding an optional legend key swatch, the
//! series name in the left stub, and each category's formatted value centered under its column.

use f_office_paint::{Item, Rgb};
use f_office_units::{Edges, Length};

use super::LabelLines;
use super::labels::written_plain_text;
use super::legend::{KeyFill, Keys};
use super::wrap::{WrapOutcome, WrapRules, wrap_text};
use crate::chart::{
    BarStacking, ChartGroup, Columns, DataTable, LabelFormat, LegendPlace, PlotPlace, Series,
};
use crate::layout::Layout;
use crate::params::{
    CHART_DATA_TABLE_KEY_OFFSET, CHART_DATA_TABLE_LEFT, CHART_DATA_TABLE_MID_SHIFT,
    CHART_DATA_TABLE_NO_KEY_LEFT, CHART_DATA_TABLE_ROW_PAD, CHART_DATA_TABLE_STUB_RIGHT,
    CHART_LEGEND_KEY, TEXT_BOX_INSETS,
};
use crate::props::RunProps;

/// Measured vertical and stub-width geometry of a chart's data table.
#[derive(Clone, Copy)]
pub(super) struct DataTableMetrics {
    /// Metrics of the data table's font face.
    pub(super) lines: LabelLines,
    /// Height of the category header row (`lines.band()`).
    pub(super) header_height: Length,
    /// Height of each series data row (`lines.line + CHART_DATA_TABLE_ROW_PAD`).
    pub(super) row_height: Length,
    /// Combined height of the header row and all series rows.
    pub(super) total_height: Length,
    /// Kind of legend key swatch (`Squares` or `Lines`).
    pub(super) key_kind: Keys,
    /// Square key side (`CHART_LEGEND_KEY` of the table's win line).
    pub(super) key_side: Length,
    /// Horizontal offset from the stub's left border to the start of each series name.
    pub(super) name_inset: Length,
    /// Width of the series-name stub from its left border to `plot.left`.
    pub(super) stub_width: Length,
}

/// Shared per-table paint settings passed to each series row painter.
struct RowPaintContext<'a> {
    props: RunProps,
    color: Rgb,
    down: Length,
    key_left: Length,
    name_x: Length,
    format: &'a LabelFormat,
    span: (Length, Length),
    categories: i64,
}

impl Layout<'_> {
    /// Measures the row heights, key area, and series-name stub width of `table`.
    ///
    /// When `span` (`(plot.left, plot.right)`) is given, category headers are wrapped to each
    /// category band less its horizontal inset and [`DataTableMetrics::header_height`] grows by
    /// one line height for each wrapped line beyond the first.
    pub(super) fn data_table_metrics(
        &mut self,
        chart: &Columns,
        table: &DataTable,
        span: Option<(Length, Length)>,
    ) -> Option<DataTableMetrics> {
        let props = data_table_props(table);
        let lines = self.lines_of(&props)?;
        let max_lines = match span {
            Some(span) => self.data_table_header_lines(chart, &props, span)?,
            None => 1,
        };
        let extra = i64::try_from(max_lines.saturating_sub(1)).ok()?;
        let header_height = lines.band() + lines.line.checked_mul(extra)?;
        let row_height = lines.line + CHART_DATA_TABLE_ROW_PAD;
        let series_count = i64::try_from(chart.series.len()).ok()?;
        let total_height = header_height + row_height.checked_mul(series_count)?;
        let key_kind = Keys::of(chart);
        let key_side = lines.of_line(CHART_LEGEND_KEY)?;
        let name_inset = if table.keys {
            CHART_DATA_TABLE_KEY_OFFSET + key_side.div_toward_zero(2) + key_kind.lead(key_side)
        } else {
            CHART_DATA_TABLE_NO_KEY_LEFT
        };
        let widest = chart
            .series
            .iter()
            .map(|one| {
                one.name
                    .as_deref()
                    .map_or(Length::ZERO, |name| self.text_width(&props, name))
            })
            .max()
            .unwrap_or(Length::ZERO);
        let stub_width = name_inset + widest + CHART_DATA_TABLE_STUB_RIGHT;
        Some(DataTableMetrics {
            lines,
            header_height,
            row_height,
            total_height,
            key_kind,
            key_side,
            name_inset,
            stub_width,
        })
    }

    /// Paints the chart's data table (grid borders, legend keys, category headers, series names,
    /// and formatted data values) directly beneath `plot` inside `frame`.
    pub(super) fn paint_data_table(
        &mut self,
        chart: &Columns,
        table: &DataTable,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let metrics = self.data_table_metrics(chart, table, Some((plot.left, plot.right)))?;
        let is_3d = matches!(chart.group, ChartGroup::Columns3D { .. });
        let stub_left = if !is_3d && chart.plot_place == PlotPlace::Automatic {
            let left_legend = if !chart.legend_overlay && chart.legend == Some(LegendPlace::Left) {
                let legend_lines = self.legend_lines(chart)?;
                self.side_legend(chart, legend_lines)?
            } else {
                Length::ZERO
            };
            (frame.left + CHART_DATA_TABLE_LEFT + left_legend).min(plot.left)
        } else {
            plot.left - metrics.stub_width
        };
        let first_row_top = plot.bottom + metrics.header_height;
        let table_bottom = plot.bottom + metrics.total_height;
        let mut items = Vec::new();
        self.push_data_table_borders(
            chart,
            table,
            &metrics,
            (plot, stub_left, first_row_top, table_bottom),
            !is_3d,
            &mut items,
        )?;
        self.push_data_table_header(chart, table, &metrics, plot, &mut items)?;
        self.push_data_table_rows(
            chart,
            table,
            &metrics,
            (plot, stub_left, first_row_top),
            &mut items,
        )?;
        Some(items)
    }

    /// Appends outline, interior horizontal, and interior vertical border segments of `table`.
    fn push_data_table_borders(
        &self,
        chart: &Columns,
        table: &DataTable,
        metrics: &DataTableMetrics,
        (plot, stub_left, first_row_top, table_bottom): (Edges<Length>, Length, Length, Length),
        draw_top: bool,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let border = &table.border;
        if table.borders.outline {
            self.push_data_table_outline(
                border,
                draw_top,
                (plot, stub_left, first_row_top, table_bottom),
                items,
            );
        }
        if table.borders.horz {
            for index in 1..chart.series.len() {
                let y =
                    first_row_top + metrics.row_height.checked_mul(i64::try_from(index).ok()?)?;
                items.extend(self.chart_rule(border, (stub_left, plot.right), y));
            }
        }
        if table.borders.vert {
            let count = i64::try_from(chart.categories).ok()?;
            let span = plot.right - plot.left;
            for edge in 1..count {
                let x = self
                    .device
                    .snap(plot.left + span.checked_mul(edge)?.div_toward_zero(count));
                items.extend(self.chart_upright(border, (plot.bottom, table_bottom), x));
            }
        }
        Some(())
    }

    /// Appends the outer boundary plus header/series and stub/data dividers of a data table.
    fn push_data_table_outline(
        &self,
        border: &f_office_drawingml::shape::ShapeLook,
        draw_top: bool,
        (plot, stub_left, first_row_top, table_bottom): (Edges<Length>, Length, Length, Length),
        items: &mut Vec<Item>,
    ) {
        if draw_top {
            items.extend(self.chart_rule(border, (plot.left, plot.right), plot.bottom));
        }
        items.extend(self.chart_rule(border, (stub_left, plot.right), first_row_top));
        items.extend(self.chart_rule(border, (stub_left, plot.right), table_bottom));
        items.extend(self.chart_upright(border, (first_row_top, table_bottom), stub_left));
        items.extend(self.chart_upright(border, (plot.bottom, table_bottom), plot.left));
        items.extend(self.chart_upright(border, (plot.bottom, table_bottom), plot.right));
    }

    /// Maximum wrapped line count (at least 1) across all category headers of `chart` in `span`.
    fn data_table_header_lines(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        span: (Length, Length),
    ) -> Option<usize> {
        let limit = data_table_header_limit(chart, span)?;
        let mut max_lines = 1;
        for cat in 0..chart.categories {
            let wrapped = self.wrap_data_table_header(chart, props, limit, cat)?;
            max_lines = max_lines.max(wrapped.len());
        }
        Some(max_lines)
    }

    /// Wraps category `cat`'s header text into lines fitting within `limit`.
    fn wrap_data_table_header(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        limit: Length,
        cat: usize,
    ) -> Option<Vec<String>> {
        let text = category_header_text(chart, cat);
        if text.is_empty() {
            return Some(Vec::new());
        }
        let WrapOutcome::Lines(wrapped) =
            wrap_text(&text, limit, WrapRules::DATA_TABLE_HEADER, |s| {
                self.chart_text(props, s).map(|shaped| shaped.width())
            })?
        else {
            return None;
        };
        Some(wrapped.lines)
    }

    /// Appends centered (and wrapped when needed) category names along the header row of `table`.
    fn push_data_table_header(
        &mut self,
        chart: &Columns,
        table: &DataTable,
        metrics: &DataTableMetrics,
        plot: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let count = i64::try_from(chart.categories).ok()?;
        if count <= 0 {
            return Some(());
        }
        let props = data_table_props(table);
        let color = self.label_color(table.text_fill.as_ref());
        let span = (plot.left, plot.right);
        let limit = data_table_header_limit(chart, span)?;
        let is_3d = matches!(chart.group, ChartGroup::Columns3D { .. });
        let value_baseline = metrics.lines.value_baseline()?;
        for cat in 0..chart.categories {
            let wrapped = self.wrap_data_table_header(chart, &props, limit, cat)?;
            if wrapped.is_empty() {
                continue;
            }
            let first_baseline =
                header_first_baseline(is_3d, plot.bottom, metrics, value_baseline, wrapped.len())?;
            let center = band_center(span, count, cat)?;
            self.push_header_lines(
                &props,
                color,
                &wrapped,
                (center, first_baseline, metrics.lines.line),
                items,
            )?;
        }
        Some(())
    }

    /// Appends each non-empty wrapped line of one data-table category header centered on `center`.
    fn push_header_lines(
        &mut self,
        props: &RunProps,
        color: Rgb,
        lines: &[String],
        (center, first_baseline, line_step): (Length, Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        for (idx, line) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let shaped = self.chart_text(props, line)?;
            let half_width = shaped.width().div_toward_zero(2);
            let step = line_step.checked_mul(i64::try_from(idx).ok()?)?;
            shaped.push_items(center - half_width, first_baseline + step, color, items)?;
        }
        Some(())
    }

    /// Appends each series row's optional legend key, series name, and formatted category values.
    fn push_data_table_rows(
        &mut self,
        chart: &Columns,
        table: &DataTable,
        metrics: &DataTableMetrics,
        (plot, stub_left, first_row_top): (Edges<Length>, Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let fallback_format = LabelFormat::all_digits();
        let ctx = RowPaintContext {
            props: data_table_props(table),
            color: self.label_color(table.text_fill.as_ref()),
            down: metrics.lines.value_baseline()?,
            key_left: stub_left + CHART_DATA_TABLE_KEY_OFFSET + metrics.key_side.div_toward_zero(2),
            name_x: stub_left + metrics.name_inset,
            format: chart.value_format.as_ref().unwrap_or(&fallback_format),
            span: (plot.left, plot.right),
            categories: i64::try_from(chart.categories).ok()?,
        };
        let reverse = matches!(
            chart.group,
            ChartGroup::Columns3D {
                stacking: BarStacking::Stacked | BarStacking::PercentStacked,
                ..
            }
        );
        let order: Vec<(usize, &Series)> = if reverse {
            chart.series.iter().enumerate().rev().collect()
        } else {
            chart.series.iter().enumerate().collect()
        };
        for (row, (index, one)) in order.into_iter().enumerate() {
            let top = first_row_top + metrics.row_height.checked_mul(i64::try_from(row).ok()?)?;
            self.push_data_table_row(chart, (table, metrics, &ctx), (index, one, top), items)?;
        }
        Some(())
    }

    /// Appends one series row (key swatch, series name, and centered category values).
    fn push_data_table_row(
        &mut self,
        chart: &Columns,
        (table, metrics, ctx): (&DataTable, &DataTableMetrics, &RowPaintContext<'_>),
        (index, one, top): (usize, &Series, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let row_mid = top + metrics.row_height.div_toward_zero(2);
        let key_mid = row_mid - CHART_DATA_TABLE_MID_SHIFT;
        if table.keys {
            let fill = KeyFill::of(&one.fill)?;
            self.push_legend_key(
                chart,
                (index, fill),
                (ctx.key_left, key_mid),
                (metrics.key_kind, metrics.key_side, metrics.lines.size),
                items,
            )?;
        }
        if let Some(name) = one.name.as_deref()
            && !name.is_empty()
        {
            let shaped = self.chart_text(&ctx.props, name)?;
            shaped.push_items(ctx.name_x, key_mid + ctx.down, ctx.color, items)?;
        }
        self.push_data_table_cells(one, ctx, row_mid + ctx.down, items)
    }

    /// Appends the centered formatted numeric cells of `one` along `baseline`.
    fn push_data_table_cells(
        &mut self,
        one: &Series,
        ctx: &RowPaintContext<'_>,
        baseline: Length,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        if ctx.categories <= 0 {
            return Some(());
        }
        for (cat, value) in one.values.iter().enumerate() {
            let Some(value) = *value else {
                continue;
            };
            let (shaped, own) = self.written_text(&ctx.props, (ctx.format, value))?;
            let half_width = shaped.width().div_toward_zero(2);
            let center = band_center(ctx.span, ctx.categories, cat)?;
            shaped.push_items(
                center - half_width,
                baseline,
                own.unwrap_or(ctx.color),
                items,
            )?;
        }
        Some(())
    }
}

/// Maximum line width available for wrapping one category header in `span`.
///
/// Automatic 2-D data tables inset each band by [`CHART_DATA_TABLE_STUB_RIGHT`]; manual-layout
/// 2-D and 3-D data tables use the DrawingML text-box horizontal inset [`TEXT_BOX_INSETS`].
fn data_table_header_limit(chart: &Columns, (left, right): (Length, Length)) -> Option<Length> {
    let count = i64::try_from(chart.categories).ok()?;
    if count <= 0 {
        return Some(Length::ZERO);
    }
    let band = (right - left).div_toward_zero(count);
    let is_3d = matches!(chart.group, ChartGroup::Columns3D { .. });
    let inset = if !is_3d && chart.plot_place == PlotPlace::Automatic {
        CHART_DATA_TABLE_STUB_RIGHT
    } else {
        TEXT_BOX_INSETS.0
    };
    Some((band - inset).max(Length::ZERO))
}

/// First-line baseline of a `line_count`-line category header inside the header row: top-aligned
/// on 3-D column charts and vertically centered within [`DataTableMetrics::header_height`] on 2-D
/// charts.
fn header_first_baseline(
    is_3d: bool,
    top: Length,
    metrics: &DataTableMetrics,
    value_baseline: Length,
    line_count: usize,
) -> Option<Length> {
    if is_3d {
        return Some(top + metrics.lines.top + metrics.lines.top_part());
    }
    let extra = metrics
        .lines
        .line
        .checked_mul(i64::try_from(line_count.saturating_sub(1)).ok()?)?;
    Some(top + (metrics.header_height - extra).div_toward_zero(2) + value_baseline)
}

/// Center x coordinate of category `cat` (`0..count`) across `(left, right)`.
fn band_center((left, right): (Length, Length), count: i64, cat: usize) -> Option<Length> {
    let idx = i64::try_from(cat).ok()?;
    let twice = count.checked_mul(2)?;
    let offset = (right - left)
        .checked_mul(idx.checked_mul(2)?.checked_add(1)?)?
        .div_toward_zero(twice);
    Some(left + offset)
}

/// Header text for category `cat`: its cached name, or 1-based index when unnamed.
fn category_header_text(chart: &Columns, cat: usize) -> String {
    if let Some(name) = chart
        .category_names
        .as_ref()
        .and_then(|names| names.get(cat))
    {
        name.clone()
    } else {
        (cat + 1).to_string()
    }
}

/// The look of the text of the data table `table` of `chart` with the texts that the layout
/// measures in it, for [`super::chart_text_looks`]: its category headers, its series' names and
/// its values in the chart's number format.
pub(super) fn data_table_looks(
    chart: &Columns,
    table: &DataTable,
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let props = data_table_props(table);
    visit(&props, None);
    for cat in 0..chart.categories {
        visit(&props, Some(&category_header_text(chart, cat)));
    }
    let digits = LabelFormat::all_digits();
    let format = chart.value_format.as_ref().unwrap_or(&digits);
    for series in &chart.series {
        if let Some(name) = &series.name {
            visit(&props, Some(name));
        }
        for &value in series.values.iter().flatten() {
            if let Some((text, _)) = written_plain_text(format, value) {
                visit(&props, Some(&text));
            }
        }
    }
}

/// Run properties of text inside `table`.
fn data_table_props(table: &DataTable) -> RunProps {
    RunProps {
        font_ascii: Some(table.text_font.clone()),
        font_hansi: Some(table.text_font.clone()),
        size: Some(table.text_size),
        bold: table.bold.then_some(true),
        italic: table.italic.then_some(true),
        ..RunProps::default()
    }
}
