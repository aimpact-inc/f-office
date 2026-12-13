//! Layout and painting for 2-D area charts (`ChartGroup::Areas`): standard, stacked, and
//! 100%-stacked filled polygons, optional series outlines, `<c:dropLines/>`, and band-centered
//! data labels.

use f_office_drawingml::shape::ShapeLook;
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::{FillRule, Group, Item, PathCommand, PathItem, Point, stroke};
use f_office_units::{Edges, Length};

use super::bars::stacked_line_values;
use super::labels::{LabelPoint, category_name_at, centered_label_place, resolve_point_label};
use super::legend::KeyFill;
use super::{BarDirection, BarPaint, ValueAxis, bar_paint, pattern_item};
use crate::chart::{BarStacking, Columns, Decimal, SeriesFill, SeriesLabels};
use crate::layout::Layout;
use crate::layout::decisions;
use crate::quirks::Quirks;

/// The theme that a chart's colors resolve against and the quirks that say how the target
/// paints a translucent one ([`decisions::translucent_paint`]).
type Looks<'a> = (&'a ShapeTheme, &'a Quirks);

/// Horizontal position of category `index` of `count` across `plot`: at tick edges
/// (`index * span / (count - 1)`) when `mid_cat` is true, or at category band centers
/// (`(2 * index + 1) * span / (2 * count)`) when false, mirrored from `plot.right` when
/// `reversed` is true.
pub(super) fn category_x(
    plot: Edges<Length>,
    count: i64,
    index: i64,
    mid_cat: bool,
    reversed: bool,
) -> Option<Length> {
    if count <= 0 {
        return None;
    }
    let idx = if reversed { count - 1 - index } else { index };
    let span = plot.right - plot.left;
    let offset = if mid_cat {
        if count == 1 {
            Length::ZERO
        } else {
            span.checked_mul(idx)?.div_toward_zero(count - 1)
        }
    } else {
        let bands = count.checked_mul(2)?;
        span.checked_mul(idx.checked_mul(2)?.checked_add(1)?)?
            .div_toward_zero(bands)
    };
    Some(plot.left + offset)
}

/// Builds closed-polygon [`PathCommand`]s from `vertices` (returns empty if fewer than three).
fn polygon_commands(vertices: &[Point]) -> Vec<PathCommand> {
    let [first, rest @ ..] = vertices else {
        return Vec::new();
    };
    if rest.len() < 2 {
        return Vec::new();
    }
    let mut commands = Vec::with_capacity(vertices.len() + 1);
    commands.push(PathCommand::MoveTo(*first));
    for &pt in rest {
        commands.push(PathCommand::LineTo(pt));
    }
    commands.push(PathCommand::Close);
    commands
}

/// Bounding box of `vertices`, or `None` when empty.
fn vertices_bounds(vertices: &[Point]) -> Option<Edges<Length>> {
    let &first = vertices.first()?;
    let (mut left, mut right) = (first.x, first.x);
    let (mut top, mut bottom) = (first.y, first.y);
    for &pt in vertices {
        left = left.min(pt.x);
        right = right.max(pt.x);
        top = top.min(pt.y);
        bottom = bottom.max(pt.y);
    }
    Some(Edges {
        left,
        top,
        right,
        bottom,
    })
}

/// Paints the filled interior of one closed area polygon `vertices` / `commands`.
fn paint_area_fill(
    vertices: &[Point],
    commands: &[PathCommand],
    fill: &SeriesFill,
    looks: Looks<'_>,
    items: &mut Vec<Item>,
) {
    let (theme, _) = looks;
    let Some(paint) = bar_paint(fill, 0, looks) else {
        return;
    };
    match paint {
        BarPaint::Color(paint) => items.push(paint.layered_item(Item::Path(PathItem {
            commands: commands.to_vec(),
            color: paint.color,
            fill_rule: FillRule::NonZero,
        }))),
        BarPaint::Gradient(gradient) => {
            if let Some(bounds) = vertices_bounds(vertices)
                && let Some(mut grad) = gradient.item(
                    (
                        Point {
                            x: bounds.left,
                            y: bounds.top,
                        },
                        Point {
                            x: bounds.right,
                            y: bounds.bottom,
                        },
                    ),
                    &theme.colors,
                )
            {
                grad.commands.clear();
                grad.commands.extend_from_slice(commands);
                items.push(Item::Gradient(grad));
            }
        }
        BarPaint::Pattern(pattern) => {
            items.extend(pattern_item(commands.to_vec(), pattern, theme));
        }
    }
}

/// Paints an optional explicit outline stroke around `vertices`.
fn paint_area_outline(
    vertices: &[Point],
    outline: Option<&ShapeLook>,
    looks: Looks<'_>,
    items: &mut Vec<Item>,
) {
    let (theme, quirks) = looks;
    let Some((rgb, opacity, width)) = outline.and_then(|look| look.line(theme)) else {
        return;
    };
    let paint = decisions::translucent_paint(quirks, (rgb, opacity));
    let half = width.div_toward_zero(2);
    if half <= Length::ZERO {
        return;
    }
    let stroke_cmds = stroke::round_outline(vertices, half);
    if !stroke_cmds.is_empty() {
        items.push(paint.layered_item(Item::Path(PathItem {
            commands: stroke_cmds,
            color: paint.color,
            fill_rule: FillRule::NonZero,
        })));
    }
}

/// Paints a single closed area polygon `vertices` with `fill` and optional `outline`.
fn paint_area_polygon(
    vertices: &[Point],
    fill: &SeriesFill,
    outline: Option<&ShapeLook>,
    looks: Looks<'_>,
    items: &mut Vec<Item>,
) {
    let commands = polygon_commands(vertices);
    if commands.is_empty() {
        return;
    }
    paint_area_fill(vertices, &commands, fill, looks, items);
    paint_area_outline(vertices, outline, looks, items);
}

impl Layout<'_> {
    /// Paints all filled polygons, optional series outlines, and `<c:dropLines/>` of a 2-D area
    /// chart (`ChartGroup::Areas`) inside `plot`.
    pub(super) fn areas(
        &self,
        chart: &Columns,
        (axis, plot, crossing): (&ValueAxis, Edges<Length>, Length),
        (stacking, mid_cat, outlines, drop_lines): (
            BarStacking,
            bool,
            &[Option<ShapeLook>],
            Option<&ShapeLook>,
        ),
    ) -> Option<Vec<Item>> {
        let count = i64::try_from(chart.categories).ok()?;
        let reversed = chart.axis_forms.is_reversed();
        let xs: Vec<Length> = (0..count)
            .map(|i| category_x(plot, count, i, mid_cat, reversed))
            .collect::<Option<_>>()?;
        let mut items = Vec::new();
        let theme = &self.shaper.theme().shapes;
        let stacked = stacked_line_values(chart)?;
        if matches!(stacking, BarStacking::Clustered) {
            self.paint_standard_areas(
                chart,
                (axis, plot, crossing),
                (&xs, outlines, theme),
                &mut items,
            )?;
        } else {
            self.paint_stacked_areas(
                chart,
                (&stacked, axis, plot, crossing),
                (&xs, outlines, theme),
                &mut items,
            )?;
        }
        if let Some(drop) = drop_lines {
            self.paint_area_drop_lines(
                chart,
                (&stacked, axis, plot, crossing),
                (&xs, drop),
                &mut items,
            )?;
        }
        let clip = self.lines_clip(plot);
        Some(vec![Item::Group(Group {
            items,
            clip: Some(clip),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })])
    }

    /// Paints unstacked (`standard`) area polygons closed against `crossing`.
    fn paint_standard_areas(
        &self,
        chart: &Columns,
        (axis, plot, crossing): (&ValueAxis, Edges<Length>, Length),
        (xs, outlines, theme): (&[Length], &[Option<ShapeLook>], &ShapeTheme),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let y_span = BarDirection::Up.values(plot);
        for (series_idx, series) in chart.series.iter().enumerate() {
            let outline = outlines.get(series_idx).and_then(Option::as_ref);
            let mut run: Vec<Point> = Vec::new();
            for (cat, &x) in xs.iter().enumerate() {
                if let Some(val) = series.values.get(cat).copied().flatten() {
                    let y = self.place(axis, y_span, val)?;
                    run.push(Point { x, y });
                } else {
                    flush_standard_run(
                        &mut run,
                        crossing,
                        &series.fill,
                        outline,
                        (theme, &self.context.quirks),
                        items,
                    );
                }
            }
            flush_standard_run(
                &mut run,
                crossing,
                &series.fill,
                outline,
                (theme, &self.context.quirks),
                items,
            );
        }
        Some(())
    }

    /// Paints `stacked` or `percentStacked` area bands between cumulative polylines.
    fn paint_stacked_areas(
        &self,
        chart: &Columns,
        (stacked, axis, plot, crossing): (
            &[Vec<Option<Decimal>>],
            &ValueAxis,
            Edges<Length>,
            Length,
        ),
        (xs, outlines, theme): (&[Length], &[Option<ShapeLook>], &ShapeTheme),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let y_span = BarDirection::Up.values(plot);
        let mut prev_ys: Vec<Option<Length>> = vec![Some(crossing); xs.len()];
        for (series_idx, series) in chart.series.iter().enumerate() {
            let outline = outlines.get(series_idx).and_then(Option::as_ref);
            let row = stacked.get(series_idx)?;
            let mut top_ys: Vec<Option<Length>> = Vec::with_capacity(xs.len());
            for (cat, &val) in row.iter().enumerate() {
                let y = match val {
                    Some(v) => Some(self.place(axis, y_span, v)?),
                    None => prev_ys.get(cat).copied().flatten(),
                };
                top_ys.push(y);
            }
            let mut run: Vec<(Length, Length, Length)> = Vec::new();
            for (cat, &x) in xs.iter().enumerate() {
                if let (Some(y_top), Some(y_bot)) = (
                    top_ys.get(cat).copied().flatten(),
                    prev_ys.get(cat).copied().flatten(),
                ) {
                    run.push((x, y_top, y_bot));
                } else {
                    flush_stacked_run(
                        &mut run,
                        &series.fill,
                        outline,
                        (theme, &self.context.quirks),
                        items,
                    );
                }
            }
            flush_stacked_run(
                &mut run,
                &series.fill,
                outline,
                (theme, &self.context.quirks),
                items,
            );
            prev_ys = top_ys;
        }
        Some(())
    }

    /// Paints `<c:dropLines/>` vertical strokes from each category's highest plotted value to
    /// `crossing`.
    fn paint_area_drop_lines(
        &self,
        chart: &Columns,
        (stacked, axis, plot, crossing): (
            &[Vec<Option<Decimal>>],
            &ValueAxis,
            Edges<Length>,
            Length,
        ),
        (xs, look): (&[Length], &ShapeLook),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let y_span = BarDirection::Up.values(plot);
        for (cat, &x) in xs.iter().enumerate() {
            let mut bounds: Option<(Length, Length)> = None;
            for (series_idx, series) in chart.series.iter().enumerate() {
                let val = stacked
                    .get(series_idx)
                    .and_then(|row| row.get(cat).copied().flatten())
                    .or_else(|| series.values.get(cat).copied().flatten());
                let Some(v) = val else {
                    continue;
                };
                let y = self.place(axis, y_span, v)?;
                bounds = Some(match bounds {
                    Some((lo, hi)) => (lo.min(y), hi.max(y)),
                    None => (y, y),
                });
            }
            if let Some((min_y, max_y)) = bounds {
                let y0 = crossing.min(min_y).max(plot.top);
                let y1 = crossing.max(max_y).min(plot.bottom);
                if y1 > y0 {
                    items.extend(self.chart_upright(look, (y0, y1), x));
                }
            }
        }
        Some(())
    }

    /// Vertical band midpoint `(y_bottom + y_top) / 2` for a data label at `(series_idx, cat)`.
    fn area_label_mid_y(
        axis: &ValueAxis,
        (y_span, crossing): ((Length, Length), Length),
        stacked: &[Vec<Option<Decimal>>],
        (is_stacked, series_idx, cat, value): (bool, usize, usize, Decimal),
    ) -> Option<Length> {
        let (top_val, bot_y) = if is_stacked {
            let top = stacked.get(series_idx)?.get(cat).copied().flatten()?;
            let prev_val = series_idx
                .checked_sub(1)
                .and_then(|prev| stacked.get(prev)?.get(cat).copied().flatten());
            let bot = match prev_val {
                Some(prev) => axis.along(y_span, prev)?,
                None => crossing,
            };
            (top, bot)
        } else {
            (value, crossing)
        };
        let top_y = axis.along(y_span, top_val)?;
        Some(Length::from_units(bot_y.units().midpoint(top_y.units())))
    }

    /// Data labels for a 2-D area chart: centered horizontally at each category's `x` and
    /// vertically at the midpoint `(y_bottom + y_top) / 2` of the series' band.
    pub(super) fn area_data_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        (plot, frame): (Edges<Length>, Edges<Length>),
        (stacking, mid_cat): (BarStacking, bool),
    ) -> Option<Vec<Item>> {
        let count = i64::try_from(chart.categories).ok()?;
        let y_span = BarDirection::Up.values(plot);
        let crossing = self.place(axis, y_span, axis.crossing)?;
        let stacked = stacked_line_values(chart)?;
        let is_stacked = !matches!(stacking, BarStacking::Clustered);
        let mut items = Vec::new();
        for (series_idx, series) in chart.series.iter().enumerate() {
            let SeriesLabels::Values(series_labels) = &series.labels else {
                continue;
            };
            let key_fill = KeyFill::of(&series.fill);
            for cat in 0..chart.categories {
                let Some(value) = series.values.get(cat).copied().flatten() else {
                    continue;
                };
                let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, cat)
                else {
                    continue;
                };
                let mid_y = Self::area_label_mid_y(
                    axis,
                    (y_span, crossing),
                    &stacked,
                    (is_stacked, series_idx, cat, value),
                )?;
                let x = category_x(
                    plot,
                    count,
                    i64::try_from(cat).ok()?,
                    mid_cat,
                    chart.axis_forms.is_reversed(),
                )?;
                let point = LabelPoint {
                    series_name: series.name.as_deref(),
                    category_name: category_name_at(chart, cat),
                    category_index: cat,
                    value,
                    percent: None,
                    rich_lines,
                };
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, key_fill),
                    (layout, frame, None),
                    |width, line_count, lines| {
                        centered_label_place(
                            (x, mid_y),
                            (width, line_count, labels.turn),
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }
}

/// Closes and paints a contiguous standard area run `[start..end]` against `crossing`.
fn flush_standard_run(
    run: &mut Vec<Point>,
    crossing: Length,
    fill: &SeriesFill,
    outline: Option<&ShapeLook>,
    looks: Looks<'_>,
    items: &mut Vec<Item>,
) {
    if let (Some(first), Some(last)) = (run.first(), run.last())
        && run.len() >= 2
    {
        let mut vertices = Vec::with_capacity(run.len() + 2);
        vertices.push(Point {
            x: first.x,
            y: crossing,
        });
        vertices.extend(run.iter().copied());
        vertices.push(Point {
            x: last.x,
            y: crossing,
        });
        paint_area_polygon(&vertices, fill, outline, looks, items);
    }
    run.clear();
}

/// Closes and paints a contiguous stacked area band run `[(x, y_top, y_bot)]`.
fn flush_stacked_run(
    run: &mut Vec<(Length, Length, Length)>,
    fill: &SeriesFill,
    outline: Option<&ShapeLook>,
    looks: Looks<'_>,
    items: &mut Vec<Item>,
) {
    if run.len() >= 2 {
        let mut vertices = Vec::with_capacity(run.len() * 2);
        for &(x, y_top, _) in run.iter() {
            vertices.push(Point { x, y: y_top });
        }
        for &(x, _, y_bot) in run.iter().rev() {
            vertices.push(Point { x, y: y_bot });
        }
        paint_area_polygon(&vertices, fill, outline, looks, items);
    }
    run.clear();
}
