//! A drawn 3-D column chart, on a target whose quirk `ChartColumns3D` is `Picture`: one picture
//! of the floor, the walls' gridlines and the columns, in an oblique projection, over the plot
//! area of its 2-D twin, and the twin's labels, title and legend placed from the picture's
//! front.
//!
//! The figure's plot area is the plot area of a 2-D column chart of the same text, whose value
//! axis ends at the values without headroom ([`ValueAxis::flush_for_chart`]), with its edges
//! moved by [`CHART_COLUMN_3D_PLOT_MOVES`]. A column's front is a 2-D clustered column's
//! ([`Clusters`]); its depth is its width times the view's depth percentage, and it stands in
//! the middle of the floor, which is the column's depth and the gap depth deep. The figure is
//! scaled to fit the plot area with [`CHART_COLUMN_3D_MARGIN`] at each side and
//! [`CHART_COLUMN_3D_ROOM`] beyond the floor's depth ([`f_office_effects::ColumnChart`]); its
//! box stands in the middle of the plot area, and its picture has the box's pixels at
//! [`CHART_COLUMN_3D_PIXELS_PER_INCH`], rounded up, and one more. The value labels stand at
//! the side wall's front edge as a 2-D chart's stand at its plot area, but their baselines take
//! [`CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS`] win descents off the em and the win top where a
//! 2-D chart's take three; the category labels stand below the floor's front edge,
//! [`CHART_COLUMN_3D_CATEGORY_DROP`] lower than a 2-D chart's below its plot area. Data labels
//! stand centered over each column's projected front-face top `(mid_x, up, front_depth)` using
//! the 2-D outside-end column label gap (`data_label_place`), with per-point `manualLayout`
//! offsets and legend keys when present.

use f_office_drawingml::color::on_white;
use f_office_drawingml::theme::ShapeTheme;
use f_office_effects::{
    Angle, Column, ColumnChart, ColumnShape, Picture, PixelLength, Scene, Share, WallLine,
    WallSurface,
};
use f_office_paint::{
    Image, ImageColor, ImageFormat, ImageItem, InkConversion, Item, Opacity, Point, Rgb,
};
use f_office_units::fixed;
use f_office_units::scale::{DEGREE, PERCENT};
use f_office_units::{Edges, Length};

use super::bars::BarSpans;
use super::labels::{
    LabelPoint, category_name_at, centered_data_label_place, data_label_place, resolve_point_label,
};
use super::leaders::LabelLeader;
use super::legend::KeyFill;
use super::scatter::{x_units, x_units_in_span};
use super::wrap::WrappedLines;
use super::{
    BarDirection, Clusters, DrawnParts, UnitParts, ValueAxis, ZERO, bar_paint, chart_props,
    holds_all_data_labels, layout_edges, room_units, share,
};
use crate::chart::{
    BarShape, BarStacking, ColumnView, Columns, LeftOutExtras, LegendPlace, PlotPlace, Series,
    SeriesLabels, WallLook,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_AXIS_STEPS, CHART_COLUMN_3D_CATEGORY_DROP, CHART_COLUMN_3D_LINE_TONE,
    CHART_COLUMN_3D_LINE_WIDTH, CHART_COLUMN_3D_MARGIN, CHART_COLUMN_3D_PIXELS_PER_INCH,
    CHART_COLUMN_3D_PLOT_MOVES, CHART_COLUMN_3D_ROOM, CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS,
    CHART_PLOT_RIGHT,
};

/// The form of a 3-D column or horizontal bar chart passed through layout helpers: whether its
/// bars run horizontally, its gap width, its gap depth, its stacking, its view, its walls and the
/// shape of each series' columns.
type ColumnForm<'a> = (
    bool,
    i64,
    i64,
    BarStacking,
    ColumnView,
    &'a [WallLook; 3],
    &'a [BarShape],
);

/// Resolved 2-D twin geometry for a 3-D column or horizontal 3-D bar chart.
struct Twin3d {
    axis: ValueAxis,
    twin: Edges<Length>,
    legend_twin: Edges<Length>,
    category_rows: Vec<WrappedLines>,
    category_cap: Option<Length>,
}

impl Layout<'_> {
    /// The items of the 3-D column or horizontal bar chart `chart` with `shape` in its frame
    /// `frame`, and the text that they hold, or `None` when these rules do not place it: an
    /// unsupported manual layout mode, a crossing of its axes other than at its lowest value, a
    /// value below zero, a series in a gradient, or no room.
    pub(super) fn columns_3d(
        &mut self,
        chart: &Columns,
        shape: ColumnForm<'_>,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        if chart.plot_place == PlotPlace::Other {
            return None;
        }
        let (horizontal, _, _, _, view, _, _) = shape;
        let resolved = if horizontal {
            self.flush_horizontal_axis_and_plot(chart, frame)?
        } else {
            self.flush_axis_and_plot(chart, shape, frame)?
        };
        if resolved.axis.crossing != resolved.axis.low || resolved.axis.low != ZERO {
            return None;
        }
        let plot = moved(resolved.twin);
        let front_h = front_height(view, plot)?;
        let picture = self.column_picture(chart, shape, (&resolved.axis, plot))?;
        let front = picture.front(plot, front_h)?;
        let mut items = vec![picture.item()];
        let context = self.context;
        let data_labels = decisions::chart_data_labels(&context.quirks, || {
            self.column_3d_data_labels(chart, shape, (&resolved.axis, plot, frame), &picture)
        });
        let all_data_labels = holds_all_data_labels(chart, data_labels.is_some());
        items.extend(data_labels.into_iter().flatten());
        let axes_and_legend = if horizontal {
            self.horizontal_3d_texts(chart, (&resolved, front), frame, &mut items)
        } else {
            self.column_texts(
                chart,
                (&resolved.axis, front),
                (resolved.legend_twin, frame),
                &mut items,
            )
        };
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels: all_data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
                extras: LeftOutExtras::default(),
            },
        ))
    }

    /// The labels of a horizontal 3-D bar chart: category labels left of `front.left`, value
    /// labels below `front.bottom`, title, and legend.
    fn horizontal_3d_texts(
        &mut self,
        chart: &Columns,
        (resolved, front): (&Twin3d, Edges<Length>),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let values = if chart.axis_forms.value_labels.absent() {
            Some(Vec::new())
        } else {
            chart.value_format.as_ref().and_then(|format| {
                let props = chart_props(chart, chart.value_label_size);
                let color = self.label_color(chart.value_label_fill.as_ref());
                let anchor = front.bottom + CHART_COLUMN_3D_CATEGORY_DROP;
                self.x_labels(
                    (&resolved.axis, format, &props, color),
                    (front, anchor, false),
                    value_lines,
                )
            })
        };
        let categories = if chart.axis_forms.category_hidden {
            Some(Vec::new())
        } else {
            lines
                .value_baseline()
                .zip(lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS))
                .and_then(|(flat, solid)| {
                    let drop = solid - flat;
                    let lowered = Edges {
                        top: front.top + drop,
                        bottom: front.bottom + drop,
                        ..front
                    };
                    self.left_category_labels(
                        chart,
                        (lowered, front.left),
                        (&resolved.category_rows, resolved.category_cap),
                        lines,
                    )
                })
        };
        let all = values.is_some() && categories.is_some();
        items.extend(values.into_iter().flatten());
        items.extend(categories.into_iter().flatten());
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, resolved.legend_twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// The labels of `chart`'s axes at the front `front` of its picture with the value axis
    /// `axis`, its title and its legend beside the plot area `twin` of its 2-D twin in `frame`,
    /// added to `items`, and whether they are all its text of these kinds. A value label's
    /// baseline lies [`CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS`] win descents lower below its
    /// value's place on the side wall's front edge than a 2-D chart's, and a category label's
    /// [`CHART_COLUMN_3D_CATEGORY_DROP`] lower below the floor's front edge than a 2-D chart's
    /// below its plot area.
    fn column_texts(
        &mut self,
        chart: &Columns,
        (axis, front): (&ValueAxis, Edges<Length>),
        (twin, frame): (Edges<Length>, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let (Some(flat), Some(solid)) = (
            value_lines.value_baseline(),
            value_lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS),
        ) else {
            return false;
        };
        let drop = solid - flat;
        let lowered = Edges {
            top: front.top + drop,
            bottom: front.bottom + drop,
            ..front
        };
        let (labels, mut all) = self.shown_value_labels(chart, axis, lowered, value_lines);
        items.extend(labels);
        if let Some(table) = chart.data_table.as_deref() {
            let painted = self.paint_data_table(chart, table, front, frame);
            all &= painted.is_some();
            items.extend(painted.into_iter().flatten());
        } else if !chart.axis_forms.category_hidden {
            let anchor = front.bottom + CHART_COLUMN_3D_CATEGORY_DROP;
            let categories = self.category_labels(chart, (front, anchor, frame), lines);
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// Data labels for a 3-D column chart: clustered labels stand over each column's projected
    /// front-face top `(mid_x, up, front_depth)` using the 2-D column outside-end rule; stacked
    /// and 100%-stacked labels stand centered on each segment's projected front face
    /// `(mid_x, (bottom + top) / 2, front_depth)`.
    fn column_3d_data_labels(
        &mut self,
        chart: &Columns,
        (horizontal, gap, gap_depth, stacking, view, _, _): ColumnForm<'_>,
        (axis, plot, frame): (&ValueAxis, Edges<Length>, Edges<Length>),
        picture: &ColumnPicture,
    ) -> Option<Vec<Item>> {
        let width = plot.right - plot.left;
        let height = front_height(view, plot)?;
        let span = if horizontal { height } else { width };
        let clusters = Clusters::of(chart, (gap, cluster_overlap(stacking)), span)?;
        let spans = column_spans(chart, stacking)?;
        let depth = clusters
            .thickness
            .checked_mul(view.depth)?
            .div_toward_zero(PERCENT);
        let front_depth = depth.checked_mul(gap_depth)?.div_toward_zero(2 * PERCENT);
        let depth_shift = (
            sin_length(front_depth, view.turn)?,
            sin_length(front_depth, view.tilt)?,
        );
        let value_span = if horizontal { width } else { height };
        let mut items = Vec::new();
        for (index, series) in (0_i64..).zip(chart.bar_series()) {
            self.push_column_3d_series_labels(
                &mut items,
                (chart, series, index, horizontal),
                (&clusters, &spans, axis, value_span, depth_shift),
                (frame, picture),
            )?;
        }
        Some(items)
    }

    /// Appends one series' data labels for a 3-D column or horizontal 3-D bar chart.
    fn push_column_3d_series_labels(
        &mut self,
        items: &mut Vec<Item>,
        (chart, series, index, horizontal): (&Columns, &Series, i64, bool),
        (clusters, spans, axis, value_span, (depth_x, depth_y)): (
            &Clusters,
            &BarSpans,
            &ValueAxis,
            Length,
            (Length, Length),
        ),
        (frame, picture): (Edges<Length>, &ColumnPicture),
    ) -> Option<()> {
        let SeriesLabels::Values(series_labels) = &series.labels else {
            return Some(());
        };
        let stacked = matches!(spans, BarSpans::Stacked(_));
        let bar_dir = if horizontal {
            BarDirection::Right
        } else {
            BarDirection::Up
        };
        for (category, value) in (0_i64..).zip(&series.values) {
            let Some(value) = *value else {
                continue;
            };
            let cat_idx = usize::try_from(category).ok()?;
            let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, cat_idx)
            else {
                continue;
            };
            let (band_anchor, val_anchor_pt) = column_3d_label_anchor(
                (horizontal, stacked, category, index, value),
                (clusters, spans, axis, value_span, (depth_x, depth_y)),
                picture,
            )?;
            let leader = series_labels
                .leader_lines
                .as_ref()
                .filter(|_| !stacked)
                .and_then(|lines| {
                    let bar = column_3d_front_box(
                        (horizontal, category, index, value),
                        (clusters, spans, axis, value_span, (depth_x, depth_y)),
                        picture,
                    )?;
                    let (x, y) = orient_pair(horizontal, (band_anchor, val_anchor_pt));
                    Some(LabelLeader {
                        lines,
                        start: Point { x, y },
                        bar: Some(bar),
                    })
                });
            let key_fill = KeyFill::of_point(&series.fill, cat_idx);
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: category_name_at(chart, cat_idx),
                category_index: cat_idx,
                value,
                percent: None,
                rich_lines,
            };
            self.push_resolved_label(
                items,
                (labels, &point, key_fill),
                (layout, frame, leader),
                |max_width, line_count, lines| {
                    place_3d_data_label(
                        (bar_dir, stacked),
                        (band_anchor, val_anchor_pt, frame),
                        (max_width, line_count, labels.turn),
                        (labels.insets, lines),
                    )
                },
            )?;
        }
        Some(())
    }

    /// Resolves the flush horizontal value axis and 2-D twin plot box for a horizontal 3-D bar
    /// chart (`barDir="bar"`).
    fn flush_horizontal_axis_and_plot(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Twin3d> {
        let manual_inner = match chart.plot_place {
            PlotPlace::Automatic => None,
            PlotPlace::Manual(layout) if layout.inner => Some(layout_edges(frame, layout.edges)?),
            PlotPlace::Manual(_) | PlotPlace::Other => return None,
        };
        let props = chart_props(chart, chart.value_label_size);
        let zero = self.chart_text(&props, "0")?.width();
        let most = match manual_inner {
            Some(plot) => x_units_in_span(plot.right - plot.left, zero),
            None => x_units(frame.right - frame.left, zero),
        };
        let axis = ValueAxis::flush_for_chart(chart, most)?;
        let labels_at_left = !chart.axis_forms.category_hidden;
        let (widest, category_rows, category_cap) =
            self.horizontal_categories(chart, manual_inner, labels_at_left, frame)?;
        let (twin, legend_twin) = match manual_inner {
            Some(plot) => self.manual_horizontal_plot(chart, plot, frame)?,
            None => self.horizontal_plot(chart, &axis, &props, (widest, labels_at_left), frame)?,
        };
        Some(Twin3d {
            axis,
            twin,
            legend_twin,
            category_rows,
            category_cap,
        })
    }

    /// The value axis without headroom of `chart` and the plot area of its 2-D twin with that
    /// axis' labels, with at most as many units as the height of the picture's front holds
    /// where the target counts them ([`decisions::chart_axis_room`]): the front of the figure
    /// of the shape `shape` on the page, which is lower than the plot area by the room that the
    /// depth takes.
    fn flush_axis_and_plot(
        &mut self,
        chart: &Columns,
        shape: ColumnForm<'_>,
        frame: Edges<Length>,
    ) -> Option<Twin3d> {
        let (_, _, _, _, view, _, _) = shape;
        let axis = ValueAxis::flush_for_chart(chart, CHART_AXIS_STEPS)?;
        let plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
        let plot = self.fit_3d_data_table_twin(chart, shape, &axis, plot)?;
        let context = self.context;
        let (axis, twin) =
            decisions::chart_axis_room(&context.quirks, (axis, plot), |(axis, plot)| {
                let line = self.chart_line(chart, chart.value_label_size)?;
                let moved = moved(plot);
                let front_h = front_height(view, moved)?;
                let front = self
                    .column_picture(chart, shape, (&axis, moved))?
                    .front(moved, front_h)?;
                let most = room_units(front.bottom - front.top, line);
                if axis.steps <= most {
                    return Some((axis, plot));
                }
                let axis = ValueAxis::flush_for_chart(chart, most)?;
                let plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
                let plot = self.fit_3d_data_table_twin(chart, shape, &axis, plot)?;
                Some((axis, plot))
            })?;
        let mut legend_twin = twin;
        if chart.plot_place != PlotPlace::Automatic
            && !chart.legend_overlay
            && matches!(
                chart.legend,
                Some(LegendPlace::Right | LegendPlace::TopRight)
            )
        {
            let legend = self.legend_lines(chart)?;
            legend_twin.right = frame.right - CHART_PLOT_RIGHT - self.side_legend(chart, legend)?;
        }
        Some(Twin3d {
            axis,
            twin,
            legend_twin,
            category_rows: Vec::new(),
            category_cap: None,
        })
    }

    /// Shrinks the automatic 2-D twin plot bottom upward by any extra wrapped data-table header
    /// lines measured against the projected floor front width.
    fn fit_3d_data_table_twin(
        &mut self,
        chart: &Columns,
        shape: ColumnForm<'_>,
        axis: &ValueAxis,
        mut twin: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let Some(table) = chart.data_table.as_deref() else {
            return Some(twin);
        };
        if chart.plot_place != PlotPlace::Automatic {
            return Some(twin);
        }
        let (_, _, _, _, view, _, _) = shape;
        let base_bottom = twin.bottom;
        for _ in 0..2 {
            let moved = moved(twin);
            let front_h = front_height(view, moved)?;
            let front = self
                .column_picture(chart, shape, (axis, moved))?
                .front(moved, front_h)?;
            let metrics = self.data_table_metrics(chart, table, Some((front.left, front.right)))?;
            let extra = metrics.header_height - metrics.lines.band();
            let next_bottom = base_bottom - extra;
            if next_bottom == twin.bottom {
                break;
            }
            if next_bottom <= twin.top {
                return None;
            }
            twin.bottom = next_bottom;
        }
        Some(twin)
    }

    /// The picture of `chart`'s 3-D columns or horizontal bars over the plot area `plot` of its
    /// 2-D twin, with the value axis `axis`.
    fn column_picture(
        &self,
        chart: &Columns,
        (horizontal, gap, gap_depth, stacking, view, walls, shapes): ColumnForm<'_>,
        (axis, plot): (&ValueAxis, Edges<Length>),
    ) -> Option<ColumnPicture> {
        let width = plot.right - plot.left;
        let height = front_height(view, plot)?;
        let cluster_span = if horizontal { height } else { width };
        let clusters = Clusters::of(chart, (gap, cluster_overlap(stacking)), cluster_span)?;
        let (depth, floor_depth, front_depth) = column_depths(clusters.thickness, gap_depth, view)?;
        let mut scene = new_column_scene(view, (width, height), floor_depth)?;
        scene.walls = self.wall_surfaces(walls)?;
        let value_span = if horizontal { width } else { height };
        let gridlines = self.wall_lines(chart, (axis, value_span))?;
        if horizontal {
            scene.vertical_gridlines = gridlines;
        } else {
            scene.gridlines = gridlines;
        }
        let fronts = ColumnFronts {
            horizontal,
            clusters: &clusters,
            axis,
            value_span,
            depths: (front_depth, depth),
            shapes,
            largest: largest_height(chart, axis, value_span)?,
        };
        scene.columns = self.solid_columns(chart, stacking, &fronts)?;
        ColumnPicture::placed(plot, scene)
    }

    /// The floor, left side wall, and back wall surfaces of a 3-D column chart: each fill over
    /// white, which the figure lights, and each outline in its tone.
    fn wall_surfaces(&self, walls: &[WallLook; 3]) -> Option<[WallSurface; 3]> {
        let theme = &self.shaper.theme().shapes;
        let surface = |wall: &WallLook| -> Option<WallSurface> {
            let fill = match &wall.fill {
                Some(color) => {
                    let (rgb, alpha) = color.resolve(&theme.colors)?;
                    Some(channels(on_white(rgb, alpha)))
                }
                None => None,
            };
            let border = match &wall.line {
                Some(look) => {
                    let (rgb, alpha, width) = look.line(theme)?;
                    let color = tone(on_white(rgb, alpha), CHART_COLUMN_3D_LINE_TONE);
                    let width = pixels(
                        width
                            .checked_mul(CHART_COLUMN_3D_LINE_WIDTH.0)?
                            .div_round(CHART_COLUMN_3D_LINE_WIDTH.1),
                    )?;
                    Some((width, color))
                }
                None => None,
            };
            Some(WallSurface::new(fill, border))
        };
        Some([
            surface(&walls[0])?,
            surface(&walls[1])?,
            surface(&walls[2])?,
        ])
    }

    /// The gridlines of `chart`'s value axis `axis` on the walls of a front `height` high, in
    /// their tone and width in 3-D.
    fn wall_lines(
        &self,
        chart: &Columns,
        (axis, height): (&ValueAxis, Length),
    ) -> Option<Vec<WallLine>> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, line_width)) =
            chart.gridlines.as_ref().and_then(|look| look.line(theme))
        else {
            return Some(Vec::new());
        };
        let color = tone(on_white(rgb, alpha), CHART_COLUMN_3D_LINE_TONE);
        let line_width = pixels(
            line_width
                .checked_mul(CHART_COLUMN_3D_LINE_WIDTH.0)?
                .div_round(CHART_COLUMN_3D_LINE_WIDTH.1),
        )?;
        axis.labels()
            .map(|value| {
                let up = share(height, value, axis.high)?;
                Some(WallLine::new(pixels(up)?, line_width, color))
            })
            .collect()
    }

    /// The columns of `chart`, each series' in its place in each category's cluster or stack, or
    /// `None` when a value lies below zero or a series' fill is not one color.
    fn solid_columns(
        &self,
        chart: &Columns,
        stacking: BarStacking,
        fronts: &ColumnFronts<'_>,
    ) -> Option<Vec<Column>> {
        let theme = &self.shaper.theme().shapes;
        let spans = column_spans(chart, stacking)?;
        let mut columns = Vec::new();
        for category in 0..i64::try_from(chart.categories).ok()? {
            for (index, series) in (0_i64..).zip(chart.bar_series()) {
                fronts.push_column(
                    &mut columns,
                    series,
                    (category, index),
                    &spans,
                    (theme, &self.context.quirks),
                )?;
            }
        }
        Some(columns)
    }
}

/// The cluster overlap for a 3-D column chart: `0` for clustered columns, `100` (`PERCENT`) for
/// stacked and 100%-stacked columns (one column per category).
const fn cluster_overlap(stacking: BarStacking) -> i64 {
    match stacking {
        BarStacking::Clustered => 0,
        BarStacking::Stacked | BarStacking::PercentStacked => PERCENT,
    }
}

/// The bar spans of a 3-D column chart for `stacking`.
fn column_spans(chart: &Columns, stacking: BarStacking) -> Option<BarSpans> {
    match stacking {
        BarStacking::Clustered => Some(BarSpans::Clustered),
        BarStacking::Stacked | BarStacking::PercentStacked => {
            Some(BarSpans::Stacked(super::bars::stacked_segments(chart)?))
        }
    }
}

/// The column depth, total floor depth, and front depth behind the floor's front edge.
fn column_depths(
    thickness: Length,
    gap_depth: i64,
    view: ColumnView,
) -> Option<(Length, Length, Length)> {
    let depth = thickness.checked_mul(view.depth)?.div_toward_zero(PERCENT);
    let floor_depth = depth
        .checked_mul(PERCENT + gap_depth)?
        .div_toward_zero(PERCENT);
    let front_depth = depth.checked_mul(gap_depth)?.div_toward_zero(2 * PERCENT);
    Some((depth, floor_depth, front_depth))
}

/// The unscaled front height of the 3-D figure over `plot`: `plot_width * hPercent / 100` when
/// `view.height_percent` is set, else `plot_height`.
fn front_height(view: ColumnView, plot: Edges<Length>) -> Option<Length> {
    let height = match view.height_percent {
        Some(hp) => (plot.right - plot.left)
            .checked_mul(hp)?
            .div_toward_zero(PERCENT),
        None => plot.bottom - plot.top,
    };
    (height > Length::ZERO).then_some(height)
}

/// What places the columns of a 3-D column chart: the clusters of their fronts, the value axis
/// over the front's height, and how deep the columns' fronts lie behind the floor's front edge
/// and how deep the columns are.
struct ColumnFronts<'a> {
    /// Whether the bars run horizontally (`barDir="bar"`) instead of vertically (`col`).
    horizontal: bool,
    /// The clusters of the columns' or bars' fronts across the category span.
    clusters: &'a Clusters,
    /// The value axis.
    axis: &'a ValueAxis,
    /// The front's value-axis span (`height` for columns, `width` for horizontal bars).
    value_span: Length,
    /// The depth of the columns' fronts behind the floor's front edge, and of the columns.
    depths: (Length, Length),
    /// The shape of each series' columns, in the order of the series.
    shapes: &'a [BarShape],
    /// The height of the chart's largest value, where the apex of a shape cut at the largest
    /// value stands.
    largest: Length,
}

impl ColumnFronts<'_> {
    /// Adds to `columns` the column or horizontal bar of `series` in the category `category`, at
    /// the place `index` of its cluster or stack, when it has a value and a fill; `None` when the
    /// value lies below zero or the fill is not one color.
    fn push_column(
        &self,
        columns: &mut Vec<Column>,
        series: &Series,
        (category, index): (i64, i64),
        spans: &BarSpans,
        looks: (&ShapeTheme, &crate::quirks::Quirks),
    ) -> Option<()> {
        let at = usize::try_from(category).ok()?;
        let Some(value) = series.values.get(at).copied().flatten() else {
            return Some(());
        };
        if value.digits < 0 {
            return None;
        }
        let Some(paint) = bar_paint(&series.fill, category, looks) else {
            return Some(());
        };
        let super::BarPaint::Color(fill) = paint else {
            return None;
        };
        // The picture of a 3-D chart mixes a translucent paint with white itself.
        let fill = fill.over_white();
        let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
        if from >= self.axis.high && value.digits > 0 {
            return Some(());
        }
        let stacked = matches!(spans, BarSpans::Stacked(_));
        let (left, right, bottom, bar_height) =
            self.column_rect((category, index, stacked), (from, to))?;
        let (front, depth) = self.depths;
        let shape = self.shape(index, bar_height)?;
        columns.push(
            Column::new(
                (pixels(left)?, pixels(right)?),
                pixels(bar_height)?,
                (pixels(front)?, pixels(front + depth)?),
                channels(fill),
            )
            .with_bottom(pixels(bottom)?)
            .with_shape(shape),
        );
        Some(())
    }

    /// The shape of the columns at the place `index` of their cluster, whose front is
    /// `bar_height` high: a cone or a pyramid has its apex at the column's height, or, cut at
    /// the largest value, at the height of the chart's largest value.
    fn shape(&self, index: i64, bar_height: Length) -> Option<ColumnShape> {
        let shape = self
            .shapes
            .get(usize::try_from(index).ok()?)
            .copied()
            .unwrap_or_default();
        Some(match shape {
            BarShape::Box => ColumnShape::Box,
            BarShape::Cylinder => ColumnShape::Cylinder,
            BarShape::Cone => ColumnShape::Cone {
                apex: pixels(bar_height)?,
            },
            BarShape::ConeToMax => ColumnShape::Cone {
                apex: pixels(self.largest)?,
            },
            BarShape::Pyramid => ColumnShape::Pyramid {
                apex: pixels(bar_height)?,
            },
            BarShape::PyramidToMax => ColumnShape::Pyramid {
                apex: pixels(self.largest)?,
            },
        })
    }

    /// Front-face `(left, right, bottom, height)` rectangle of one 3-D column or horizontal bar.
    fn column_rect(
        &self,
        (category, index, stacked): (i64, i64, bool),
        (from, to): (crate::chart::Decimal, crate::chart::Decimal),
    ) -> Option<(Length, Length, Length, Length)> {
        let band_start = self
            .clusters
            .start((category, if stacked { 0 } else { index }))?;
        let val_from = share(self.value_span, from.min(self.axis.high), self.axis.high)?;
        let val_to = share(self.value_span, to.min(self.axis.high), self.axis.high)?;
        Some(if self.horizontal {
            (val_from, val_to, band_start, self.clusters.thickness)
        } else {
            (
                band_start,
                band_start + self.clusters.thickness,
                val_from,
                val_to - val_from,
            )
        })
    }
}

/// The height of `chart`'s largest value on the value axis `axis` over `span`, or zero when no
/// value lies above zero: a shape cut at the largest value has its apex there.
fn largest_height(chart: &Columns, axis: &ValueAxis, span: Length) -> Option<Length> {
    let largest = chart
        .bar_series()
        .iter()
        .flat_map(|series| series.values.iter().flatten().copied())
        .max();
    match largest {
        Some(value) if value.digits > 0 => share(span, value, axis.high),
        _ => Some(Length::ZERO),
    }
}

/// Constructs an empty [`ColumnChart`] scene for `view`, front `(width, height)`, and `floor_depth`.
fn new_column_scene(
    view: ColumnView,
    (width, height): (Length, Length),
    floor_depth: Length,
) -> Option<ColumnChart> {
    Some(ColumnChart::new(
        (
            Angle::from_sixty_thousandths(view.tilt.checked_mul(DEGREE)?),
            Angle::from_sixty_thousandths(view.turn.checked_mul(DEGREE)?),
        ),
        (pixels(width)?, pixels(height)?),
        pixels(floor_depth)?,
        (
            PixelLength::ratio(CHART_COLUMN_3D_MARGIN.0, CHART_COLUMN_3D_MARGIN.1)?,
            PixelLength::ratio(CHART_COLUMN_3D_ROOM.0, CHART_COLUMN_3D_ROOM.1)?,
        ),
    ))
}

/// Swaps `(a, b)` to `(b, a)` when `swap` is true.
const fn orient_pair(swap: bool, (a, b): (Length, Length)) -> (Length, Length) {
    if swap { (b, a) } else { (a, b) }
}

/// Projects one 3-D column or horizontal bar data-label anchor into `(band_anchor, value_anchor)`.
fn column_3d_label_anchor(
    (horizontal, stacked, category, index, value): (bool, bool, i64, i64, crate::chart::Decimal),
    (clusters, spans, axis, value_span, (depth_x, depth_y)): (
        &Clusters,
        &BarSpans,
        &ValueAxis,
        Length,
        (Length, Length),
    ),
    picture: &ColumnPicture,
) -> Option<(Length, Length)> {
    let half = clusters.thickness.div_toward_zero(2);
    let band_mid = clusters.start((category, if stacked { 0 } else { index }))? + half;
    let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
    let outer = share(value_span, to.min(axis.high), axis.high)?;
    let val_anchor = if stacked {
        let inner = share(value_span, from.min(axis.high), axis.high)?;
        inner + (outer - inner).div_toward_zero(2)
    } else {
        outer
    };
    let (across, up) = orient_pair(horizontal, (band_mid, val_anchor));
    let pt = picture.page_point(pixels(across + depth_x)?, pixels(up + depth_y)?)?;
    Some(orient_pair(horizontal, pt))
}

/// The box on the page of the front of the clustered 3-D column or horizontal 3-D bar of the
/// series `index` at the category `category` with the value `value`: the box of the corners of
/// its front at the depth of its label's anchor ([`column_3d_label_anchor`]), across its band and
/// from the value axis' crossing to its value.
fn column_3d_front_box(
    (horizontal, category, index, value): (bool, i64, i64, crate::chart::Decimal),
    (clusters, spans, axis, value_span, (depth_x, depth_y)): (
        &Clusters,
        &BarSpans,
        &ValueAxis,
        Length,
        (Length, Length),
    ),
    picture: &ColumnPicture,
) -> Option<Edges<Length>> {
    let band = clusters.start((category, index))?;
    let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
    let inner = share(value_span, from.min(axis.high), axis.high)?;
    let outer = share(value_span, to.min(axis.high), axis.high)?;
    let corners: Vec<_> = [
        (band, inner),
        (band, outer),
        (band + clusters.thickness, inner),
        (band + clusters.thickness, outer),
    ]
    .into_iter()
    .map(|pair| {
        let (across, up) = orient_pair(horizontal, pair);
        picture.page_point(pixels(across + depth_x)?, pixels(up + depth_y)?)
    })
    .collect::<Option<_>>()?;
    let &(x0, y0) = corners.first()?;
    let (left, top, right, bottom) = corners
        .iter()
        .fold((x0, y0, x0, y0), |(l, t, r, b), &(x, y)| {
            (l.min(x), t.min(y), r.max(x), b.max(y))
        });
    Some(Edges {
        left,
        top,
        right,
        bottom,
    })
}

/// Places one 3-D bar or column data label using the centered stacked or outside-end clustered rule.
fn place_3d_data_label(
    (bar_dir, stacked): (BarDirection, bool),
    (band_anchor, val_anchor, frame): (Length, Length, Edges<Length>),
    box_dims: (Length, i64, crate::chart::DataLabelTurn),
    box_look: (Edges<Length>, super::LabelLines),
) -> Option<(Length, Length)> {
    if stacked {
        centered_data_label_place(
            bar_dir,
            (band_anchor, Length::ZERO),
            val_anchor,
            box_dims,
            box_look,
        )
    } else {
        data_label_place(
            bar_dir,
            (band_anchor, Length::ZERO),
            (val_anchor, true, frame),
            box_dims,
            box_look,
        )
    }
}

/// The picture of a 3-D column chart and the box on the page that it covers.
struct ColumnPicture {
    /// The box that the picture covers.
    place: Edges<Length>,
    /// The picture.
    picture: Picture,
}

impl ColumnPicture {
    /// The picture of the figure `scene` in the middle of the plot area `plot`, which its box
    /// fills in one direction.
    fn placed(plot: Edges<Length>, scene: ColumnChart) -> Option<Self> {
        let (width, height) = (plot.right - plot.left, plot.bottom - plot.top);
        let (across, down) = scene.box_shares_in((pixels(width)?, pixels(height)?))?;
        let box_width = part(width, across)?;
        let box_height = part(height, down)?;
        let left = plot.left + (width - box_width).div_toward_zero(2);
        let top = plot.top + (height - box_height).div_toward_zero(2);
        Some(Self {
            place: Edges {
                left,
                top,
                right: left + box_width,
                bottom: top + box_height,
            },
            picture: Picture {
                width: picture_pixels(box_width)?,
                height: picture_pixels(box_height)?,
                scene: Scene::Columns(scene),
            },
        })
    }

    /// The picture's item, an image over its box.
    fn item(&self) -> Item {
        Item::Image(ImageItem {
            x: self.place.left,
            y: self.place.top,
            width: self.place.right - self.place.left,
            height: self.place.bottom - self.place.top,
            clip: None,
            turn: None,
            image: Image {
                format: ImageFormat::EffectPicture,
                data: self.picture.encode().into(),
                opacity: Opacity::FULL,
                color: ImageColor::Original,
                inks: InkConversion::EmbeddedProfile,
            },
        })
    }

    /// The front of the floor and the walls on the page: from the floor's front left corner to
    /// the top of the side wall's front edge and the right end of the floor's front edge, for
    /// the plot area `plot` and the unscaled front height `height`.
    fn front(&self, plot: Edges<Length>, height: Length) -> Option<Edges<Length>> {
        let width = plot.right - plot.left;
        let corner = self.page_point(PixelLength::ZERO, PixelLength::ZERO)?;
        let right = self.page_point(pixels(width)?, PixelLength::ZERO)?;
        let top = self.page_point(PixelLength::ZERO, pixels(height)?)?;
        Some(Edges {
            left: corner.0,
            top: top.1,
            right: right.0,
            bottom: corner.1,
        })
    }

    /// Where the point of the front `across` the floor's front edge and `up` the side wall's
    /// front edge lands on the page.
    fn page_point(&self, across: PixelLength, up: PixelLength) -> Option<(Length, Length)> {
        let point = self.picture.front_point(across, up)?;
        let place = self.place;
        Some((
            place.left + part(place.right - place.left, point.across)?,
            place.top + part(place.bottom - place.top, point.down)?,
        ))
    }
}

/// The figure's plot area: the plot area `twin` of the 2-D twin with its edges moved by
/// [`CHART_COLUMN_3D_PLOT_MOVES`].
fn moved(twin: Edges<Length>) -> Edges<Length> {
    let [left, top, right, bottom] = CHART_COLUMN_3D_PLOT_MOVES;
    Edges {
        left: twin.left + left,
        top: twin.top + top,
        right: twin.right + right,
        bottom: twin.bottom + bottom,
    }
}

/// `length` in pixels at [`CHART_COLUMN_3D_PIXELS_PER_INCH`].
fn pixels(length: Length) -> Option<PixelLength> {
    PixelLength::ratio(
        length
            .units()
            .checked_mul(CHART_COLUMN_3D_PIXELS_PER_INCH)?,
        Length::UNITS_PER_INCH,
    )
}

/// The pixels of a picture over a box `side` long: the side at
/// [`CHART_COLUMN_3D_PIXELS_PER_INCH`], rounded up, and one more.
pub(super) fn picture_pixels(side: Length) -> Option<u32> {
    let units = side.units().checked_mul(CHART_COLUMN_3D_PIXELS_PER_INCH)?;
    let whole = units.div_euclid(Length::UNITS_PER_INCH)
        + i64::from(units.rem_euclid(Length::UNITS_PER_INCH) != 0);
    u32::try_from(whole).ok().filter(|&n| n > 0)?.checked_add(1)
}

/// The part `share` of `length`, rounded to the nearest unit.
fn part(length: Length, share: Share) -> Option<Length> {
    let whole = i64::from(Share::ratio(1, 1)?.hundred_thousandths());
    Some(
        length
            .checked_mul(i64::from(share.hundred_thousandths()))?
            .div_round(whole),
    )
}

/// `length` scaled by `sin(degrees)` in exact fixed-point arithmetic (`f_office_units::fixed`).
fn sin_length(length: Length, degrees: i64) -> Option<Length> {
    let angle = i128::from(degrees) * i128::from(DEGREE) * fixed::ONE;
    let [sin, _] = fixed::sin_cos(angle);
    let units = i64::try_from(fixed::product(i128::from(length.units()), sin)).ok()?;
    Some(Length::from_units(units))
}

/// The red, green and blue of `color`.
const fn channels(color: Rgb) -> [u8; 3] {
    [color.r, color.g, color.b]
}

/// `color` at the share `tone` of each channel, rounded to the nearest, at most 255.
pub(super) fn tone(color: Rgb, (numerator, denominator): (i64, i64)) -> [u8; 3] {
    channels(color).map(|channel| {
        let toned = (i64::from(channel) * numerator * 2 + denominator) / (denominator * 2);
        u8::try_from(toned).unwrap_or(u8::MAX)
    })
}
