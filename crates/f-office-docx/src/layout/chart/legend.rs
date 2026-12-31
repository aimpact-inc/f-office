//! The legend of a drawn chart where the target's quirk `ChartPlotArea` is `FontLines`. The
//! legend stands in its area, the frame below the title's lines. Each entry is a key and the
//! series' name after it, in the legend's face: the chart's font, bold or italic as the legend's
//! names are. The key stands in the middle of its area: a square in its series' fill in an area
//! of two of its sides, or for a line chart a stroke in its series' line look, with its marker,
//! in an area of [`CHART_LINE_KEY_AREA`], or [`CHART_LINE_KEY_DASHED_AREA`] for dashed lines
//! ([`Keys`]). A legend at the right has one entry in each
//! row; a legend at the bottom or the top has its entries in one row, spaced by the room that
//! their names and key areas count for, up to a cap of the frame's width. A legend with a manual
//! layout stands in its box, in one row, in a grid, or in one column with its names broken into
//! lines when the box is narrower than its widest entry, and leaves the plot area where it is
//! without the layout.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::ShapeLook;
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::stroke::StrokeCap;
use f_office_paint::{Item, Point, Rect, Rgb};
use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Edges, Length};

use super::bars::{legend_order, reverses_line_legend};
use super::labels::ChartText;
use super::legend_wraps::{shown_rows, wraps};
use super::{
    Across, LabelLines, ValueAxis, layout_edges, legend_entry_props, line_commands, line_width,
    marker_items, marker_size, path, pattern_item, push_box_border, push_box_fill, rect_commands,
};
use crate::chart::{
    BarPointFill, BarStacking, ChartGroup, Columns, LegendBox, LegendEntryStyle, LegendPlace,
    LineLook, Marker, SeriesFill, SliceFill,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_LEGEND_AREA_TITLE, CHART_LEGEND_BOX_COLUMN_KEY, CHART_LEGEND_BOX_ENTRY,
    CHART_LEGEND_BOX_GRID_MARGIN, CHART_LEGEND_BOX_GRID_ROOM, CHART_LEGEND_BOX_ROW_KEY,
    CHART_LEGEND_BOX_ROW_LOW, CHART_LEGEND_BOX_WRAP_COUNT, CHART_LEGEND_ENTRY_FACTOR,
    CHART_LEGEND_ENTRY_SIDES, CHART_LEGEND_KEY, CHART_LEGEND_LEFT_START,
    CHART_LEGEND_MULTI_ROW_TRIM, CHART_LEGEND_NAME_INSET, CHART_LEGEND_ROW_CAP,
    CHART_LEGEND_ROW_INSET, CHART_LEGEND_ROW_LEAD, CHART_LEGEND_ROW_LINES, CHART_LEGEND_ROW_PAD,
    CHART_LEGEND_SIDE_START, CHART_LINE_KEY_AREA, CHART_LINE_KEY_DASHED_AREA,
    CHART_LINE_KEY_MARKER_SHARE, CHART_LINE_KEY_STROKE, CHART_LINES_LEGEND_ROOM,
    CHART_LINES_SIDE_LEGEND, CHART_STYLE_LINE_STYLES, CHART_TRENDLINE_KEY_WIDTH,
};
use crate::quirks::Quirks;

/// The kind of the keys of a chart's legend, which decides the area of each entry's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    /// A square in each entry's fill, in the middle of an area of two of its sides.
    Squares,
    /// A stroke in each series' line look, with the series' marker, in the middle of an area
    /// of this width: the keys of a line chart.
    Lines(Length),
}

impl Keys {
    /// The keys of the legend of `chart`: for a line, combination, or lined scatter chart, areas
    /// of [`CHART_LINE_KEY_AREA`], or of [`CHART_LINE_KEY_DASHED_AREA`] when a series' line has
    /// a dash; for a markers-alone scatter chart (all series without lines), square-sized areas
    /// holding each series' marker. A legend that lists a trendline has line-key areas in a chart
    /// of any kind, dashed ones when a listed trendline has a dash.
    pub(super) fn of(chart: &Columns) -> Self {
        if !chart.trendlines.is_empty() {
            let mut listed = legend_entries(chart)
                .into_iter()
                .filter_map(|entry| match entry.fill {
                    KeyFill::Stroke(look) => Some(look.has_dash()),
                    _ => None,
                })
                .peekable();
            if listed.peek().is_some() {
                let looks = match &chart.group {
                    ChartGroup::Lines { looks, .. }
                    | ChartGroup::Combo { looks, .. }
                    | ChartGroup::Scatter { looks, .. } => looks.as_slice(),
                    _ => &[],
                };
                return if listed.any(|dashed| dashed) {
                    Self::Lines(CHART_LINE_KEY_DASHED_AREA)
                } else {
                    Self::line_keys(looks)
                };
            }
        }
        match &chart.group {
            ChartGroup::Lines { looks, .. }
            | ChartGroup::Combo { looks, .. }
            | ChartGroup::Scatter { looks, .. } => {
                if looks.iter().all(|look| look.width.is_none()) {
                    Self::Squares
                } else {
                    Self::line_keys(looks)
                }
            }
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. } => Self::Squares,
        }
    }

    /// Line-key area width for `looks`: [`CHART_LINE_KEY_DASHED_AREA`] when any series is dashed,
    /// else [`CHART_LINE_KEY_AREA`].
    fn line_keys(looks: &[LineLook]) -> Self {
        Self::Lines(if looks.iter().any(|look| look.dash.is_some()) {
            CHART_LINE_KEY_DASHED_AREA
        } else {
            CHART_LINE_KEY_AREA
        })
    }

    /// How far an entry's name starts after the left edge that a square key of side `side`
    /// has in the entry: the square and the gap after it ([`name_gap`]), or, for a line key,
    /// its area less half the side and [`CHART_LEGEND_NAME_INSET`].
    pub(super) fn lead(self, side: Length) -> Length {
        match self {
            Self::Squares => side + name_gap(side),
            Self::Lines(area) => area - side.div_toward_zero(2) - CHART_LEGEND_NAME_INSET,
        }
    }

    /// What an entry's key counts beside its name in a legend row whose square keys have the
    /// side `side`: [`CHART_LEGEND_ENTRY_SIDES`] sides, or a line key's area.
    fn row_room(self, side: Length) -> Option<Length> {
        match self {
            Self::Squares => side.checked_mul(CHART_LEGEND_ENTRY_SIDES),
            Self::Lines(area) => Some(area),
        }
    }

    /// What the keys add to the widest name in the room of a legend at the left or the right
    /// whose line is `lines`: [`CHART_LINES_SIDE_LEGEND`] of the line, two square sides with
    /// the gap and margins, or a line key's area.
    pub(super) fn side_room(self, lines: LabelLines) -> Option<Length> {
        match self {
            Self::Squares => lines.of_line(CHART_LINES_SIDE_LEGEND),
            Self::Lines(area) => Some(area),
        }
    }
}

impl Layout<'_> {
    /// Adds the chart's axis labels, its title, its axis titles and its legend to `items`, and
    /// says whether they are all of its text: a title or a legend that these rules do not draw
    /// is left out.
    pub(super) fn chart_texts(
        &mut self,
        chart: &Columns,
        (axis, secondary, across, plot, crossing): (
            &ValueAxis,
            Option<&ValueAxis>,
            Across<'_>,
            Edges<Length>,
            Length,
        ),
        (legend_plot, frame): (Edges<Length>, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> bool {
        let (labels, all) =
            self.axis_labels(chart, (axis, secondary, across), (plot, crossing, frame));
        items.extend(labels);
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let axis_titles = self
            .axis_title_items(chart, (axis, plot), frame)
            .map(|titles| items.extend(titles));
        let secondary_title = self
            .secondary_axis_title_items(chart, secondary, plot, frame)
            .map(|titles| items.extend(titles));
        let data_table = chart.data_table.as_deref().map_or(Some(()), |table| {
            self.paint_data_table(chart, table, plot, frame)
                .map(|drawn| items.extend(drawn))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, legend_plot, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some()
            && axis_titles.is_some()
            && secondary_title.is_some()
            && data_table.is_some()
            && legend.is_some()
    }

    /// The keys and names of the chart's legend, or `None` when these rules do not draw it: a
    /// legend at the left without a manual layout, one in another font than the labels', one
    /// with unsupported `<c:legendEntry>` forms (`unsupported_entries`) or with every entry
    /// deleted, a series without a name, a row that goes on more than one line ([`row_keys`]),
    /// rows taller than the legend's area, or a manual layout in another mode than the edge mode.
    /// A box shows the first rows of its entries that its height holds ([`boxed_keys`]). A box
    /// narrower than the widest entry ([`wraps`]) takes one column with the names broken into
    /// lines ([`Self::wrapped_legend`]). The legend's lines are those of its face
    /// ([`Self::legend_lines`]). A square key has a side of [`CHART_LEGEND_KEY`] of the legend's
    /// line, and the places of the entries are the left edges and middles of such squares; a line
    /// key stands in its area there ([`Keys`]). Each name starts [`CHART_LEGEND_NAME_INSET`]
    /// before the end of its key's area, at its entry's size, with its baseline as far below the
    /// key's middle as a value label's lies below its value ([`LabelLines::value_baseline`]).
    pub(super) fn chart_legend(
        &mut self,
        chart: &Columns,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        if chart.legend_text.unsupported_entries {
            return None;
        }
        let place = chart.legend?;
        let lines = self.legend_lines(chart)?;
        let names = self.legend_names(chart)?;
        if names.is_empty() {
            return matches!(
                (place, chart.legend_box),
                (LegendPlace::Bottom | LegendPlace::Top, _) | (_, LegendBox::Manual(_))
            )
            .then_some(Vec::new());
        }
        let side = lines.of_line(CHART_LEGEND_KEY)?;
        let kind = Keys::of(chart);
        let (keys, box_rect) = match chart.legend_box {
            LegendBox::Automatic => {
                let keys = self.automatic_keys(
                    chart,
                    (place, &names),
                    (kind, side, lines),
                    (plot, frame),
                )?;
                let rect = chart.legend_box_look.as_ref().and_then(|_| {
                    self.automatic_legend_box(chart, (place, &names), (kind, side, lines), frame)
                });
                (keys, rect)
            }
            LegendBox::Manual(layout) => {
                let edges = layout_edges(frame, layout)?;
                if wraps(&names, (kind, side), edges) {
                    return self.wrapped_legend(chart, place, (kind, side, lines), edges);
                }
                (
                    boxed_keys(&names, place, (kind, side, lines), edges)?,
                    Some(edges),
                )
            }
            LegendBox::Other => return None,
        };
        let mut items = box_rect.map_or_default(|rect| self.legend_box_items(chart, rect));
        items.extend(self.legend_items(chart, names, &keys, (kind, side, lines))?);
        Some(items)
    }

    /// The `<c:legend><c:spPr>` fill and border across `rect`, painted behind legend entries.
    pub(super) fn legend_box_items(&self, chart: &Columns, rect: Edges<Length>) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(look) = &chart.legend_box_look {
            let looks = (&self.shaper.theme().shapes, &self.context.quirks);
            push_box_fill(look, rect, looks, &mut items);
            push_box_border(look, rect, looks, &mut items);
        }
        items
    }

    /// Bounding box of an automatic legend at `place`, used to paint `<c:legend><c:spPr>`.
    fn automatic_legend_box(
        &mut self,
        chart: &Columns,
        (place, names): (LegendPlace, &[ChartText]),
        (kind, side, lines): (Keys, Length, LabelLines),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let area_top = self.legend_area_top(chart, frame)?;
        let step = row_step(lines)?;
        match place {
            LegendPlace::Bottom | LegendPlace::Top => {
                horizontal_legend_box(names, (kind, side, step), (frame, area_top), place)
            }
            LegendPlace::Right | LegendPlace::Left | LegendPlace::TopRight => {
                let rows = i64::try_from(names.len()).ok()?;
                let height = step.checked_mul(rows)?;
                let width = self.side_legend(chart, lines)? - CHART_LEGEND_ROW_PAD;
                let (left, right) = if place == LegendPlace::Left {
                    (
                        frame.left + CHART_LEGEND_ROW_PAD,
                        frame.left + CHART_LEGEND_ROW_PAD + width,
                    )
                } else {
                    (
                        frame.right - CHART_LEGEND_ROW_PAD - width,
                        frame.right - CHART_LEGEND_ROW_PAD,
                    )
                };
                let top = if place == LegendPlace::TopRight {
                    area_top + CHART_LEGEND_ROW_PAD
                } else {
                    area_top + (frame.bottom - area_top - height).div_toward_zero(2)
                };
                Some(Edges {
                    left,
                    top,
                    right,
                    bottom: top + height,
                })
            }
        }
    }

    /// Number of rows that an automatic bottom or top legend occupies in `frame` (`1` when all
    /// entries fit within `CHART_LEGEND_ROW_CAP`, or `>= 2` when wrapped into a uniform grid).
    pub(super) fn horizontal_legend_row_count(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<usize> {
        let names = self.legend_names(chart)?;
        if names.is_empty() {
            return Some(0);
        }
        let side = lines.of_line(CHART_LEGEND_KEY)?;
        let kind = Keys::of(chart);
        Some(match horizontal_grid(&names, (kind, side), frame)? {
            HorizontalLayout::SingleRow => 1,
            HorizontalLayout::Grid(grid) => grid.rows,
        })
    }

    /// Returns `(top_inset, bottom_inset)` reserved by a non-overlaid top-right (`tr`) legend:
    /// `rows * row_step` from the plot top and `CHART_LEGEND_ROW_PAD` from the plot bottom.
    pub(super) fn top_right_legend_room(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
    ) -> Option<(Length, Length)> {
        let rows = i64::try_from(self.legend_names(chart)?.len()).ok()?;
        let top_room = row_step(lines)?.checked_mul(rows)?;
        Some((top_room, CHART_LEGEND_ROW_PAD))
    }

    /// The left edge and the middle of each key of a legend at `place` without a manual layout,
    /// whose names are `names`: at the right beside the plot area, at the top-right corner, or at
    /// the left beside the frame ([`side_keys`], [`top_right_keys`]), and at the bottom or the top
    /// in one or more rows ([`horizontal_keys`]) at the frame's bottom or the top of the legend's
    /// area ([`Self::legend_area_top`]).
    fn automatic_keys(
        &mut self,
        chart: &Columns,
        (place, names): (LegendPlace, &[ChartText]),
        (kind, side, lines): (Keys, Length, LabelLines),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<(Length, Length)>> {
        let area_top = self.legend_area_top(chart, frame)?;
        let keys = (kind, side, lines);
        let right_anchor = |this: &mut Self| -> Option<Length> {
            let edge = if chart.legend_overlay {
                plot.right - this.side_legend(chart, lines)?
            } else {
                plot.right
            };
            Some(edge + CHART_LEGEND_SIDE_START + side.div_toward_zero(2))
        };
        match place {
            LegendPlace::Right => side_keys(
                names.len(),
                (side, lines),
                (area_top, frame.bottom),
                right_anchor(self)?,
            ),
            LegendPlace::TopRight => {
                top_right_keys(names.len(), lines, area_top, right_anchor(self)?)
            }
            LegendPlace::Left => side_keys(
                names.len(),
                (side, lines),
                (area_top, frame.bottom),
                frame.left + CHART_LEGEND_LEFT_START + side.div_toward_zero(2),
            ),
            LegendPlace::Bottom => horizontal_keys(names, keys, (frame, area_top), true),
            LegendPlace::Top => horizontal_keys(names, keys, (frame, area_top), false),
        }
    }

    /// The name of each surviving entry ([`legend_entries`]), shaped in its face (applying any
    /// per-entry `<c:legendEntry><c:txPr>` override), or `None` when one has no name. A
    /// category's empty name (a blank point of the names, or a category beyond their count) gives
    /// a name without glyphs, whose entry shows its key alone.
    fn legend_names(&mut self, chart: &Columns) -> Option<Vec<ChartText>> {
        let categories = category_legend_fills(chart).is_some();
        legend_entries(chart)
            .into_iter()
            .map(|entry| {
                let props = legend_entry_props(chart, entry.style);
                match entry.name? {
                    // A category without a name lists its key alone.
                    "" if categories => self.chart_text(&props, "0").map(ChartText::without_glyphs),
                    name => self.chart_text(&props, name),
                }
            })
            .collect()
    }

    /// The top of the legend's area: the frame's top, below a title its lines
    /// ([`Self::title_line_count`]) and [`CHART_LEGEND_AREA_TITLE`].
    fn legend_area_top(&mut self, chart: &Columns, frame: Edges<Length>) -> Option<Length> {
        let Some(title) = chart.title.as_ref().filter(|title| !title.overlay) else {
            return Some(frame.top);
        };
        let title_lines =
            self.title_block_height(title, frame, |layout, sz| layout.chart_line_at(chart, sz))?;
        Some(frame.top + title_lines + CHART_LEGEND_AREA_TITLE)
    }

    /// Each surviving entry's key at its place ([`legend_entries`]), with its name after it
    /// ([`Keys::lead`]): a square, a line chart's line key ([`Self::line_key`]), or a combination
    /// chart's wide bar key. Uses each entry's original display index (`raw_index`) for line/marker
    /// key lookup and each entry's overridden color and baseline when `<c:legendEntry>` specifies
    /// `<c:txPr>`.
    fn legend_items(
        &mut self,
        chart: &Columns,
        names: Vec<ChartText>,
        keys: &[(Length, Length)],
        (kind, side, lines): (Keys, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let lead = kind.lead(side);
        let has_entry_styles = !chart.legend_text.entries.is_empty();
        let mut items = Vec::with_capacity(keys.len() * 2);
        for ((entry, name), &(left, middle)) in
            legend_entries(chart).into_iter().zip(names).zip(keys)
        {
            self.push_legend_key(
                chart,
                (entry.raw_index, entry.fill),
                (left, middle),
                (kind, side, lines.size),
                &mut items,
            )?;
            if !name.is_empty() {
                let entry_lines = if has_entry_styles {
                    self.lines_of(&legend_entry_props(chart, entry.style))?
                } else {
                    lines
                };
                // A name of Arabic or Hebrew letters stands its own top below the top of its
                // row: lower than a name in the legend's face by the amount by which the top of
                // the faces that draw it passes the face's top.
                let lower = name
                    .heights
                    .map_or(Length::ZERO, |heights| heights.top - entry_lines.top);
                let down = entry_lines.value_baseline()? + lower;
                let color = self.label_color(
                    entry
                        .style
                        .and_then(|s| s.fill.as_ref())
                        .or(chart.legend_fill.as_ref()),
                );
                name.push_items(left + lead, middle + down, color, &mut items)?;
            }
        }
        Some(items)
    }

    /// Appends the swatch or line key for legend entry `index` at `(left, middle)`.
    pub(super) fn push_legend_key(
        &self,
        chart: &Columns,
        (index, fill): (usize, KeyFill<'_>),
        (left, middle): (Length, Length),
        (kind, side, font_size): (Keys, Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        if let (Keys::Lines(area), KeyFill::Stroke(look)) = (kind, fill) {
            items.extend(self.trendline_key(look, (left, middle), (area, side))?);
            return Some(());
        }
        match kind {
            Keys::Squares => self.push_square_key(
                chart,
                (index, fill),
                (left, middle),
                (side, font_size),
                items,
            ),
            Keys::Lines(area) => self.push_line_area_key(
                chart,
                (index, fill),
                (left, middle),
                (area, side, font_size),
                items,
            ),
        }
    }

    /// The key of a trendline whose line has the look `look`, in an area `area` wide of the entry
    /// whose square key would have its left edge at `left`, its middle at `middle` and the side
    /// `side`: a stroke as long as a line key's ([`Self::line_key`]) in the line's look, at most
    /// [`CHART_TRENDLINE_KEY_WIDTH`] thick.
    fn trendline_key(
        &self,
        look: &ShapeLook,
        (left, middle): (Length, Length),
        (area, side): (Length, Length),
    ) -> Option<Vec<Item>> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, opacity, width)) = look.line(theme) else {
            return Some(Vec::new());
        };
        let half = key_stroke(area)?.div_toward_zero(2);
        let center = left - side.div_toward_zero(2) + area.div_toward_zero(2);
        let ends = [center - half, center + half].map(|x| Point { x, y: middle });
        let width = width.min(CHART_TRENDLINE_KEY_WIDTH);
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, opacity));
        let commands = look.polyline(&ends, width, (StrokeCap::Round, theme));
        Some(vec![paint.layered_item(path(commands, paint.color))])
    }

    /// Appends a square-area swatch or marker-only key for legend entry `index`.
    fn push_square_key(
        &self,
        chart: &Columns,
        (index, fill): (usize, KeyFill<'_>),
        (left, middle): (Length, Length),
        (side, font_size): (Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let theme = &self.shaper.theme().shapes;
        let top = middle - side.div_toward_zero(2);
        if let Some(KeyEntry::Line(look)) = line_key_entry(chart, index) {
            return self.push_line_key_items(
                look,
                fill,
                (side, font_size),
                Point {
                    x: left + side.div_toward_zero(2),
                    y: middle,
                },
                items,
            );
        }
        if !matches!(fill, KeyFill::None) {
            items.push(filled_key_item(
                fill,
                (left, top),
                (side, side),
                (theme, &self.context.quirks),
            )?);
        }
        if let Some(outline) = legend_series_outline(chart, index) {
            let rect = Edges {
                left,
                top,
                right: left + side,
                bottom: top + side,
            };
            push_box_border(outline, rect, (theme, &self.context.quirks), items);
        }
        Some(())
    }

    /// Appends a line-area key (line+marker or wide bar swatch) for legend entry `index`.
    fn push_line_area_key(
        &self,
        chart: &Columns,
        (index, fill): (usize, KeyFill<'_>),
        (left, middle): (Length, Length),
        (area, side, font_size): (Length, Length, Length),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let theme = &self.shaper.theme().shapes;
        let top = middle - side.div_toward_zero(2);
        let center = left - side.div_toward_zero(2) + area.div_toward_zero(2);
        match line_key_entry(chart, index)? {
            KeyEntry::Line(look) => self.push_line_key_items(
                look,
                fill,
                (area, font_size),
                Point {
                    x: center,
                    y: middle,
                },
                items,
            ),
            KeyEntry::WideBar => {
                let width = key_stroke(area)?;
                let x = center - width.div_toward_zero(2);
                if !matches!(fill, KeyFill::None) {
                    items.push(filled_key_item(
                        fill,
                        (x, top),
                        (width, side),
                        (theme, &self.context.quirks),
                    )?);
                }
                if let Some(outline) = legend_series_outline(chart, index) {
                    let rect = Edges {
                        left: x,
                        top,
                        right: x + width,
                        bottom: top + side,
                    };
                    push_box_border(outline, rect, (theme, &self.context.quirks), items);
                }
                Some(())
            }
        }
    }

    /// Appends a line+marker key's items, or nothing when `fill` is [`KeyFill::None`].
    fn push_line_key_items(
        &self,
        look: &LineLook,
        fill: KeyFill<'_>,
        (area, font_size): (Length, Length),
        center: Point,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let KeyFill::Color(fill) = fill else {
            return matches!(fill, KeyFill::None).then_some(());
        };
        items.extend(self.line_key(look, fill, (area, font_size), center)?);
        Some(())
    }

    /// The items of a line key whose middle is `center`, in an area `area` wide of a legend
    /// whose text is `size`: a horizontal stroke in the line look `look` of the series whose
    /// fill is `fill` (its width, round caps, compound type and dash), as long as [`CHART_LINE_KEY_STROKE`] is
    /// of [`CHART_LINE_KEY_AREA`], none for a series without a line, then the series' marker at
    /// the middle, at its size up to [`CHART_LINE_KEY_MARKER_SHARE`] of `size`'s whole points,
    /// cut to a whole point ([`key_marker_cap`]). No items when
    /// the theme gives the line no width, as the series has no line then; `None` when the dashes
    /// are too many ([`line_commands`]).
    fn line_key(
        &self,
        look: &LineLook,
        fill: &DrawColor,
        (area, size): (Length, Length),
        center: Point,
    ) -> Option<Vec<Item>> {
        let theme = &self.shaper.theme().shapes;
        let Some(color) = fill.resolve(&theme.colors) else {
            return Some(Vec::new());
        };
        let paint = decisions::translucent_paint(&self.context.quirks, color);
        let width = match look
            .width
            .map(|width| line_width(width, theme, CHART_STYLE_LINE_STYLES))
        {
            Some(None) => return Some(Vec::new()),
            width => width.flatten(),
        };
        let mut items = Vec::new();
        if let Some(width) = width {
            let half = key_stroke(area)?.div_toward_zero(2);
            let ends = [
                Point {
                    x: center.x - half,
                    y: center.y,
                },
                Point {
                    x: center.x + half,
                    y: center.y,
                },
            ];
            items.push(paint.layered_item(path(line_commands(&ends, width, look)?, paint.color)));
        }
        let size_cap = key_marker_cap(size)?;
        if let Some(marker) = &look.marker
            && let Some(own) = marker_size(marker, theme)
        {
            let key_marker = Marker {
                size: Some(own.min(size_cap)),
                ..marker.clone()
            };
            items.extend(marker_items(
                &key_marker,
                center,
                (fill, paint),
                (theme, &self.context.quirks),
                &self.device,
            ));
        }
        Some(items)
    }
}

/// The length of a line key's stroke in an area `area` wide: as much of it as
/// [`CHART_LINE_KEY_STROKE`] is of [`CHART_LINE_KEY_AREA`].
fn key_stroke(area: Length) -> Option<Length> {
    let stroke = area
        .units()
        .checked_mul(CHART_LINE_KEY_STROKE.units())?
        .checked_div(CHART_LINE_KEY_AREA.units())?;
    Some(Length::from_units(stroke))
}

/// Explicit series outline (`<c:ser><c:spPr><a:ln>`) for legend entry `index`, matching the
/// series ordering of [`legend_order`].
fn legend_series_outline(chart: &Columns, index: usize) -> Option<&ShapeLook> {
    let reversed = reverses_line_legend(chart)
        || matches!(
            chart.group,
            ChartGroup::Bars {
                stacking: BarStacking::Clustered,
                ..
            } | ChartGroup::Columns3D {
                horizontal: true,
                stacking: BarStacking::Clustered,
                ..
            }
        );
    let outlines = match &chart.group {
        ChartGroup::Areas { outlines, .. } => outlines.as_slice(),
        _ => chart.series_outlines.as_slice(),
    };
    if category_legend_fills(chart).is_some() {
        return outlines.first()?.as_ref();
    }
    let slot = if reversed {
        outlines.len().checked_sub(1 + index)?
    } else {
        index
    };
    outlines.get(slot)?.as_ref()
}

/// Bounding box of an automatic top or bottom legend in `frame` with `step` row pitch.
fn horizontal_legend_box(
    names: &[ChartText],
    (kind, side, step): (Keys, Length, Length),
    (frame, area_top): (Edges<Length>, Length),
    place: LegendPlace,
) -> Option<Edges<Length>> {
    let room = frame.right - frame.left;
    let cap = room
        .checked_mul(CHART_LEGEND_ROW_CAP)?
        .div_toward_zero(THOUSANDTHS);
    let (width, rows) = match horizontal_grid(names, (kind, side), frame)? {
        HorizontalLayout::SingleRow => {
            let mut entries = Length::ZERO;
            for name in names {
                let entry = name.width() + kind.row_room(side)?;
                entries += entry
                    .checked_mul(CHART_LEGEND_ENTRY_FACTOR)?
                    .div_toward_zero(THOUSANDTHS);
            }
            (entries.min(cap), 1_i64)
        }
        HorizontalLayout::Grid(grid) => {
            let cols = i64::try_from(grid.cols).ok()?;
            let rows = i64::try_from(grid.rows).ok()?;
            (grid.col_width.checked_mul(cols)?.min(room), rows)
        }
    };
    let height = step.checked_mul(rows)?;
    let left = frame.left + (room - width).div_toward_zero(2);
    let (top, bottom) = if place == LegendPlace::Bottom {
        let bottom = frame.bottom - CHART_LEGEND_ROW_PAD;
        (bottom - height, bottom)
    } else {
        let top = area_top + CHART_LEGEND_ROW_PAD;
        (top, top + height)
    };
    Some(Edges {
        left,
        top,
        right: left + width,
        bottom,
    })
}

/// What a line-area legend entry draws: a line stroke (with optional marker), or a wide bar
/// rectangle in a combination chart.
enum KeyEntry<'a> {
    /// A line series key.
    Line(&'a LineLook),
    /// A bar series key in a combination chart, or beside a trendline's.
    WideBar,
}

/// Resolves the key entry at legend position `index` for a line, scatter, combination, column or
/// bar chart.
fn line_key_entry(chart: &Columns, index: usize) -> Option<KeyEntry<'_>> {
    match &chart.group {
        ChartGroup::Lines { looks, .. } => {
            let slot = if reverses_line_legend(chart) {
                looks.len().checked_sub(1 + index)?
            } else {
                index
            };
            looks.get(slot).map(KeyEntry::Line)
        }
        ChartGroup::Scatter { looks, .. } => looks.get(index).map(KeyEntry::Line),
        ChartGroup::Combo {
            bar_count, looks, ..
        } => {
            if index < *bar_count {
                Some(KeyEntry::WideBar)
            } else {
                looks.get(index - *bar_count).map(KeyEntry::Line)
            }
        }
        ChartGroup::Columns { .. } | ChartGroup::Bars { .. } => Some(KeyEntry::WideBar),
        _ => None,
    }
}

/// A filled rectangle, gradient, or pattern legend key of `(width, height)` at `(x, y)`.
pub(super) fn filled_key_item(
    fill: KeyFill<'_>,
    (x, y): (Length, Length),
    (width, height): (Length, Length),
    (theme, quirks): (&ShapeTheme, &Quirks),
) -> Option<Item> {
    match fill {
        KeyFill::Color(fill) => {
            let paint = decisions::translucent_paint(quirks, fill.resolve(&theme.colors)?);
            Some(paint.layered_item(Item::Rect(Rect {
                x,
                y,
                width,
                height,
                color: paint.color,
            })))
        }
        KeyFill::Gradient(gradient) => {
            let corners = (
                Point { x, y },
                Point {
                    x: x + width,
                    y: y + height,
                },
            );
            Some(Item::Gradient(gradient.item(corners, &theme.colors)?))
        }
        KeyFill::Pattern(pattern) => pattern_item(
            rect_commands(&Rect {
                x,
                y,
                width,
                height,
                color: Rgb::WHITE,
            })?,
            pattern,
            theme,
        ),
        KeyFill::Stroke(_) | KeyFill::None => None,
    }
}

/// The largest marker at a line key's middle in a legend whose text is `size`:
/// [`CHART_LINE_KEY_MARKER_SHARE`] of the size cut to a whole point, cut to a whole point.
fn key_marker_cap(size: Length) -> Option<Length> {
    let point = Length::from_points(1)?.units();
    let share = size
        .units()
        .checked_div(point)?
        .checked_mul(point)?
        .checked_mul(CHART_LINE_KEY_MARKER_SHARE)?
        .checked_div(THOUSANDTHS)?;
    Some(Length::from_units(
        share.checked_div(point)?.checked_mul(point)?,
    ))
}

/// What paints the key of a legend entry: a color, gradient, pattern, or no swatch.
#[derive(Clone, Copy)]
pub(super) enum KeyFill<'a> {
    /// A pie slice's fill, or a series' color.
    Color(&'a DrawColor),
    /// A bar series' gradient, over the key's own box.
    Gradient(&'a LinearGradient),
    /// A bar series' or point's preset pattern fill (`<a:pattFill>`).
    Pattern(&'a PatternFill),
    /// The line of a trendline, whose key is a stroke in its look.
    Stroke(&'a ShapeLook),
    /// Transparent / no fill (`a:noFill`), keeping the legend entry's text without a swatch.
    None,
}

impl<'a> KeyFill<'a> {
    /// Converts a [`SliceFill`] into a [`KeyFill`].
    pub(super) const fn of_slice(fill: &'a SliceFill) -> Self {
        match fill {
            SliceFill::Color(color) => Self::Color(color),
            SliceFill::Gradient(gradient) => Self::Gradient(gradient),
        }
    }

    /// Converts a [`BarPointFill`] into a [`KeyFill`].
    const fn of_bar_point(fill: &'a BarPointFill) -> Self {
        match fill {
            BarPointFill::Color(color) => Self::Color(color),
            BarPointFill::Pattern(pattern) => Self::Pattern(pattern),
            BarPointFill::None => Self::None,
        }
    }

    /// The legend key paint for a series fill, or `None` when per-point fills have none.
    pub(super) fn of(fill: &'a SeriesFill) -> Option<Self> {
        match fill {
            SeriesFill::Color(color) => Some(Self::Color(color)),
            SeriesFill::Gradient(gradient) => Some(Self::Gradient(gradient)),
            SeriesFill::Pattern(pattern) => Some(Self::Pattern(pattern)),
            SeriesFill::None => Some(Self::None),
            SeriesFill::Points(colors) => colors.first().map(Self::Color),
            SeriesFill::BarPoints { base, .. } => Some(Self::of_bar_point(base)),
        }
    }

    /// The key paint of the point of category `category` of a series of the fill `fill`, as its
    /// bar paints it: its own color or pattern, or the series' color, gradient, or pattern, or no
    /// swatch where the bar has no fill. `None` when the series holds no fill for the point.
    pub(super) fn of_point(fill: &'a SeriesFill, category: usize) -> Option<Self> {
        match fill {
            SeriesFill::Color(color) => Some(Self::Color(color)),
            SeriesFill::Gradient(gradient) => Some(Self::Gradient(gradient)),
            SeriesFill::Pattern(pattern) => Some(Self::Pattern(pattern)),
            SeriesFill::None => Some(Self::None),
            SeriesFill::Points(colors) => colors.get(category).map(Self::Color),
            SeriesFill::BarPoints { points, .. } => Some(Self::of_bar_point(points.get(category)?)),
        }
    }
}

/// The per-category legend fills when the legend names categories rather than series: a pie's
/// slice fills, a doughnut's first-ring slice fills, or a single-series bar/column chart whose
/// bars vary color/pattern by category.
fn category_legend_fills(chart: &Columns) -> Option<Vec<KeyFill<'_>>> {
    match &chart.group {
        ChartGroup::Pie { fills, .. } => {
            return Some(fills.iter().map(KeyFill::of_slice).collect());
        }
        ChartGroup::Doughnut { .. } => {
            return chart.series.first().and_then(|series| match &series.fill {
                SeriesFill::Points(fills) => Some(fills.iter().map(KeyFill::Color).collect()),
                SeriesFill::Color(_)
                | SeriesFill::Gradient(_)
                | SeriesFill::Pattern(_)
                | SeriesFill::None
                | SeriesFill::BarPoints { .. } => None,
            });
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Lines { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Combo { .. } => {}
    }
    match chart.series.as_slice() {
        [one] => match &one.fill {
            SeriesFill::Points(fills) => Some(fills.iter().map(KeyFill::Color).collect()),
            SeriesFill::BarPoints {
                points,
                vary_legend: true,
                ..
            } => Some(points.iter().map(KeyFill::of_bar_point).collect()),
            SeriesFill::Color(_)
            | SeriesFill::Gradient(_)
            | SeriesFill::Pattern(_)
            | SeriesFill::None
            | SeriesFill::BarPoints {
                vary_legend: false, ..
            } => None,
        },
        _ => None,
    }
}

/// One surviving entry of a chart's legend after applying `<c:legendEntry>` deletions and
/// `<c:txPr>` style overrides.
#[derive(Clone, Copy)]
pub(super) struct ShownLegendEntry<'a> {
    /// 0-based index in the unfiltered legend display order (used for `line_key_entry`).
    pub(super) raw_index: usize,
    /// Display name of the series or category.
    pub(super) name: Option<&'a str>,
    /// Key swatch/marker fill.
    pub(super) fill: KeyFill<'a>,
    /// Per-entry `<c:txPr>` override, if any.
    pub(super) style: Option<&'a LegendEntryStyle>,
}

/// The surviving entries of the chart's legend, in its display order: a pie's points or a varied
/// single-series bar chart's categories named by their categories in their fills, and every other
/// chart's series in the legend's order ([`legend_order`]) and after them its trendlines, with
/// `<c:legendEntry>` deletions removed and per-entry `<c:txPr>` style overrides attached.
pub(super) fn legend_entries(chart: &Columns) -> Vec<ShownLegendEntry<'_>> {
    let raw: Vec<(Option<&str>, KeyFill<'_>)> = if let Some(fills) = category_legend_fills(chart) {
        let names = chart.category_names.as_deref().unwrap_or_default();
        (0..fills.len())
            .zip(fills)
            .map(|(index, fill)| (names.get(index).map(String::as_str), fill))
            .collect()
    } else {
        legend_order(chart)
            .into_iter()
            .filter_map(|series| Some((series.name.as_deref(), KeyFill::of(&series.fill)?)))
            .collect()
    };
    let trendlines = (chart.trendlines.iter())
        .map(|line| (Some(line.name.as_str()), KeyFill::Stroke(&line.look)));
    raw.into_iter()
        .chain(trendlines)
        .enumerate()
        .filter_map(|(raw_index, (name, fill))| {
            let override_entry = chart.legend_text.entry(raw_index);
            if override_entry.is_some_and(|e| e.deleted) {
                return None;
            }
            Some(ShownLegendEntry {
                raw_index,
                name,
                fill,
                style: override_entry.and_then(|e| e.style.as_ref()),
            })
        })
        .collect()
}

/// The left edge and the middle of each key of a vertical side legend (left or right) with `rows`
/// entries anchored horizontally at `left` in the area from `top` to `bottom`: rows step by
/// [`CHART_LEGEND_ROW_PAD`] and [`CHART_LINES_LEGEND_ROOM`] of the line, and their middle is the
/// area's middle. `None` when the rows are taller than the area.
fn side_keys(
    rows: usize,
    (side, lines): (Length, LabelLines),
    (top, bottom): (Length, Length),
    left: Length,
) -> Option<Vec<(Length, Length)>> {
    let step = row_step(lines)?;
    let rows = i64::try_from(rows).ok()?;
    let span = step.checked_mul(rows - 1)?;
    let height = bottom - top;
    if span + side > height {
        return None;
    }
    let first = top + (height - span).div_toward_zero(2);
    (0..rows)
        .map(|row| Some((left, first + step.checked_mul(row)?)))
        .collect()
}

/// The left edge and middle of each key of an automatic top-right (`tr`) legend: `rows` entries
/// stacked downward from `area_top + CHART_LEGEND_ROW_PAD + step / 2` at `left`.
fn top_right_keys(
    rows: usize,
    lines: LabelLines,
    area_top: Length,
    left: Length,
) -> Option<Vec<(Length, Length)>> {
    let step = row_step(lines)?;
    let rows = i64::try_from(rows).ok()?;
    let first = area_top + CHART_LEGEND_ROW_PAD + step.div_toward_zero(2);
    (0..rows)
        .map(|row| Some((left, first + step.checked_mul(row)?)))
        .collect()
}

/// The step from one row of a legend at a side (or in a wrapped bottom/top grid) to the next:
/// [`CHART_LEGEND_ROW_PAD`] and [`CHART_LINES_LEGEND_ROOM`] of the line.
pub(super) fn row_step(lines: LabelLines) -> Option<Length> {
    Some(CHART_LEGEND_ROW_PAD + lines.of_line(CHART_LINES_LEGEND_ROOM)?)
}

/// The left edge and the middle of each key of a legend at `place` whose names are `names`, in
/// the box `edges` of its manual layout. Each entry counts its drawn width (from its key to its
/// name's end, [`Keys::lead`]) and [`CHART_LEGEND_BOX_ENTRY`]. When the counted widths fit in
/// the box, the entries take one row ([`boxed_row`]); else they take a legend grid of one or
/// more columns, of which the legend shows the most first rows that the box's height holds
/// ([`boxed_grid`]).
fn boxed_keys(
    names: &[ChartText],
    place: LegendPlace,
    (kind, side, lines): (Keys, Length, LabelLines),
    edges: Edges<Length>,
) -> Option<Vec<(Length, Length)>> {
    let drawn: Vec<Length> = names
        .iter()
        .map(|name| kind.lead(side) + name.width())
        .collect();
    if counted_width(&drawn) <= edges.right - edges.left {
        return boxed_row((&drawn, side, lines), edges);
    }
    boxed_grid((&drawn, side, lines), place, edges)
}

/// What the entries whose drawn widths are `drawn` count in one row of a box: each its drawn
/// width and [`CHART_LEGEND_BOX_ENTRY`].
fn counted_width(drawn: &[Length]) -> Length {
    drawn.iter().fold(Length::ZERO, |sum, &width| {
        sum + width + CHART_LEGEND_BOX_ENTRY
    })
}

/// A quarter of a key's side `side`.
fn quarter(side: Length) -> Length {
    side.div_toward_zero(2).div_toward_zero(2)
}

/// The keys of entries whose drawn widths are `drawn` and whose legend's lines are `lines`, in
/// one row in the box `edges`: the space that their counted widths ([`counted_width`]) leave in
/// the box stands in equal parts before, between and after them, and each key stands a quarter
/// of its side and [`CHART_LEGEND_BOX_ROW_KEY`] into its counted width. The keys' middle is the
/// box's middle, or in a box lower than one row counts ([`CHART_LEGEND_BOX_WRAP_COUNT`] of the
/// legend's win line), as in a box [`CHART_LEGEND_BOX_ROW_LOW`] of that line high from the box's
/// top.
fn boxed_row(
    (drawn, side, lines): (&[Length], Length, LabelLines),
    edges: Edges<Length>,
) -> Option<Vec<(Length, Length)>> {
    let (share, whole) = CHART_LEGEND_BOX_WRAP_COUNT;
    let mut height = edges.bottom - edges.top;
    if height < lines.line.checked_mul(share)?.div_toward_zero(whole) {
        height = lines.of_line(CHART_LEGEND_BOX_ROW_LOW)?;
    }
    let count = i64::try_from(drawn.len()).ok()?;
    let space = (edges.right - edges.left - counted_width(drawn)).div_toward_zero(count + 1);
    let middle = edges.top + height.div_toward_zero(2);
    let mut left = edges.left + space;
    let mut keys = Vec::with_capacity(drawn.len());
    for &width in drawn {
        keys.push((left + quarter(side) + CHART_LEGEND_BOX_ROW_KEY, middle));
        left = left + width + CHART_LEGEND_BOX_ENTRY + space;
    }
    Some(keys)
}

/// The keys of entries whose drawn widths are `drawn`, whose keys' side is `side` and whose
/// lines are `lines` in the legend grid of the box `edges` of a legend at `place`. The grid's
/// rows are the entries over the most columns that fit ([`grid_columns`]), rounded up, and its
/// columns the entries over the rows, rounded up; the entries fill it row by row. The legend
/// shows the most first rows that the box's height holds, and at least one ([`shown_rows`]),
/// and leaves out the entries of the other rows. The shown entries take one row when they fit
/// in the box ([`boxed_row`]). Else each column is an equal part of the box's width
/// ([`column_left`]) and each shown row an equal part of its height, with its key's middle at
/// the row's middle. `None` when the widest entry is wider than the box.
fn boxed_grid(
    (drawn, side, lines): (&[Length], Length, LabelLines),
    place: LegendPlace,
    edges: Edges<Length>,
) -> Option<Vec<(Length, Length)>> {
    let width = edges.right - edges.left;
    let widest = drawn.iter().copied().max()?;
    if widest > width {
        return None;
    }
    let most = grid_columns(width, widest, side)?.min(drawn.len());
    let rows = drawn.len().div_ceil(most);
    let columns = drawn.len().div_ceil(rows);
    let height = edges.bottom - edges.top;
    let shown = shown_rows(rows, 1, lines, height)?;
    let entries = drawn.get(..drawn.len().min(shown.saturating_mul(columns)))?;
    if counted_width(entries) <= width {
        return boxed_row((entries, side, lines), edges);
    }
    let row = height.div_toward_zero(i64::try_from(shown).ok()?);
    let (left, column) = column_left(place, edges, (columns, widest, side))?;
    let middle = edges.top + row.div_toward_zero(2);
    (0..entries.len())
        .map(|index| {
            let across = i64::try_from(index % columns).ok()?;
            let down = i64::try_from(index / columns).ok()?;
            Some((
                left + column.checked_mul(across)?,
                middle + row.checked_mul(down)?,
            ))
        })
        .collect()
}

/// The left edge of the keys of the first column of a legend grid of `columns` columns in the box
/// `edges` of a legend at `place`, whose widest entry's drawn width is `widest` and whose keys'
/// side is `side`, and the width of each column. Each column is an equal part of the box's
/// width, but never less than the widest drawn width, [`CHART_LEGEND_BOX_GRID_ROOM`] and half a
/// key's side; the keys stand in it as [`centered_key`] says.
pub(super) fn column_left(
    place: LegendPlace,
    edges: Edges<Length>,
    (columns, widest, side): (usize, Length, Length),
) -> Option<(Length, Length)> {
    let column = (edges.right - edges.left)
        .div_toward_zero(i64::try_from(columns).ok()?)
        .max(widest + CHART_LEGEND_BOX_GRID_ROOM + side.div_toward_zero(2));
    Some((
        edges.left + centered_key(place, column, (widest, side)),
        column,
    ))
}

/// How far right of a column's left edge, in a column `column` wide of a legend at `place`, the
/// keys stand, when the widest entry's drawn width is `widest` and the keys' side is `side`. At
/// the top or the bottom, the widest counted width ([`CHART_LEGEND_BOX_ENTRY`]) less half a key's
/// side is centered in the column and the keys stand [`CHART_LEGEND_BOX_ROW_KEY`] into it, as in
/// one row; at the left or the right, the widest drawn width less half a key's side is centered
/// and the keys stand [`CHART_LEGEND_BOX_COLUMN_KEY`] from its left edge.
pub(super) fn centered_key(
    place: LegendPlace,
    column: Length,
    (widest, side): (Length, Length),
) -> Length {
    let (centered, key) = match place {
        LegendPlace::Top | LegendPlace::Bottom => {
            (widest + CHART_LEGEND_BOX_ENTRY, CHART_LEGEND_BOX_ROW_KEY)
        }
        LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight => {
            (widest, CHART_LEGEND_BOX_COLUMN_KEY)
        }
    };
    (column - centered + side.div_toward_zero(2)).div_toward_zero(2) + key
}

/// The most columns, at least one, that a legend grid in a box of `width` can take when its
/// widest entry's drawn width is `widest` and its keys' side is `side`: each column counts the
/// widest drawn width, [`CHART_LEGEND_BOX_GRID_ROOM`] and half a key's side, and the box keeps
/// [`CHART_LEGEND_BOX_GRID_MARGIN`] beyond the columns.
pub(super) fn grid_columns(width: Length, widest: Length, side: Length) -> Option<usize> {
    let each = widest + CHART_LEGEND_BOX_GRID_ROOM + side.div_toward_zero(2);
    let room = width - CHART_LEGEND_BOX_GRID_MARGIN;
    let fit = room.units().checked_div(each.units())?;
    Some(usize::try_from(fit).unwrap_or(0).max(1))
}

/// The gap from a key of `side` to its name: half the side less [`CHART_LEGEND_NAME_INSET`].
fn name_gap(side: Length) -> Length {
    side.div_toward_zero(2) - CHART_LEGEND_NAME_INSET
}

/// Uniform multi-row grid dimensions for a wrapped bottom or top horizontal legend.
#[derive(Clone, Copy)]
struct MultiRowGrid {
    /// Total rows (`>= 2`).
    rows: usize,
    /// Columns per row (`>= 1`).
    cols: usize,
    /// Uniform column pitch (`widest + kind.row_room(side)`).
    col_width: Length,
    /// Widest entry name width.
    widest: Length,
}

/// Whether an automatic bottom or top legend stays on one row or wraps into a uniform grid.
#[derive(Clone, Copy)]
enum HorizontalLayout {
    /// All entries fit within `CHART_LEGEND_ROW_CAP` on one row.
    SingleRow,
    /// Entries exceed `CHART_LEGEND_ROW_CAP` and wrap into a uniform grid.
    Grid(MultiRowGrid),
}

/// Decides whether the horizontal entries fit on one row or wrap into a [`MultiRowGrid`].
fn horizontal_grid(
    names: &[ChartText],
    (kind, side): (Keys, Length),
    frame: Edges<Length>,
) -> Option<HorizontalLayout> {
    if names.is_empty() {
        return None;
    }
    let room = frame.right - frame.left;
    let cap = room
        .checked_mul(CHART_LEGEND_ROW_CAP)?
        .div_toward_zero(THOUSANDTHS);
    let key_room = kind.row_room(side)?;
    let mut names_and_sides = Length::ZERO;
    let mut widest = Length::ZERO;
    for name in names {
        let width = name.width();
        widest = widest.max(width);
        names_and_sides += width + key_room;
    }
    if names_and_sides <= cap {
        return Some(HorizontalLayout::SingleRow);
    }
    let col_width = widest + key_room;
    if col_width <= Length::ZERO {
        return None;
    }
    let cols = usize::try_from(cap.units().checked_div(col_width.units())?)
        .ok()?
        .max(1);
    Some(HorizontalLayout::Grid(MultiRowGrid {
        rows: names.len().div_ceil(cols),
        cols,
        col_width,
        widest,
    }))
}

/// Places a bottom (`bottom = true`) or top (`bottom = false`) horizontal legend on one row
/// ([`row_keys`]) or, when its entries exceed `CHART_LEGEND_ROW_CAP`, in a centered uniform grid
/// ([`multi_row_keys`]).
fn horizontal_keys(
    names: &[ChartText],
    keys: (Keys, Length, LabelLines),
    (frame, area_top): (Edges<Length>, Length),
    bottom: bool,
) -> Option<Vec<(Length, Length)>> {
    let (kind, side, lines) = keys;
    match horizontal_grid(names, (kind, side), frame)? {
        HorizontalLayout::Grid(grid) => {
            multi_row_keys(names.len(), grid, keys, (frame, area_top), bottom)
        }
        HorizontalLayout::SingleRow => {
            let row_middle = CHART_LEGEND_ROW_INSET + lines.line.div_toward_zero(2);
            let middle = if bottom {
                frame.bottom - row_middle
            } else {
                area_top + row_middle
            };
            row_keys(names, keys, frame, middle)
        }
    }
}

/// Uniform-column multi-row grid for a wrapped bottom or top legend: `grid.cols` columns of width
/// `grid.col_width` centered using the same lead and extent formula as [`row_keys`], stepping
/// vertically by [`row_step`].
fn multi_row_keys(
    count: usize,
    grid: MultiRowGrid,
    (kind, side, lines): (Keys, Length, LabelLines),
    (frame, area_top): (Edges<Length>, Length),
    bottom: bool,
) -> Option<Vec<(Length, Length)>> {
    let room = frame.right - frame.left;
    let extent = grid
        .col_width
        .checked_mul(i64::try_from(grid.cols).ok()? - 1)?
        + kind.lead(side)
        + grid.widest;
    let lead = side.div_toward_zero(2) + CHART_LEGEND_ROW_LEAD;
    let step = row_step(lines)?;
    let half_line = lines.line.div_toward_zero(2);
    let span = step.checked_mul(i64::try_from(grid.rows).ok()? - 1)?;
    let first_mid = if bottom {
        frame.bottom - (CHART_LEGEND_ROW_INSET - CHART_LEGEND_MULTI_ROW_TRIM + half_line) - span
    } else {
        area_top + CHART_LEGEND_ROW_INSET + half_line
    };
    if extent + lead > room || first_mid < area_top || first_mid + span > frame.bottom {
        return None;
    }
    let left0 = frame.left + (room - extent - lead).div_toward_zero(2) + lead;
    (0..count)
        .map(|idx| {
            let row = i64::try_from(idx / grid.cols).ok()?;
            let col = i64::try_from(idx % grid.cols).ok()?;
            Some((
                left0 + grid.col_width.checked_mul(col)?,
                first_mid + step.checked_mul(row)?,
            ))
        })
        .collect()
}

/// The left edge and the middle of each key of a legend row whose names are `names` and whose
/// keys' middle is `middle`. Each entry counts [`CHART_LEGEND_ENTRY_FACTOR`] of its name's
/// advances and of what its key counts ([`Keys::row_room`]: [`CHART_LEGEND_ENTRY_SIDES`] square
/// sides, or a line key's area), the entries count at most [`CHART_LEGEND_ROW_CAP`] of the
/// frame's width, and the row adds [`CHART_LEGEND_ROW_LINES`] of the line; what this leaves
/// beyond the drawn entries (from the key to the name's end, [`Keys::lead`]) is shared by equal
/// spaces before, between and after the entries. The row's extent, from
/// [`CHART_LEGEND_ROW_LEAD`] and half a square key's side before the first key's place to the
/// last name's end, is centered on the frame. `None` when the names' advances and what each
/// key counts pass the cap, where Word puts the entries on more than one line, or when the row
/// is wider than the frame.
fn row_keys(
    names: &[ChartText],
    (kind, side, lines): (Keys, Length, LabelLines),
    frame: Edges<Length>,
    middle: Length,
) -> Option<Vec<(Length, Length)>> {
    let count = i64::try_from(names.len()).ok()?;
    let drawn: Vec<Length> = names
        .iter()
        .map(|name| kind.lead(side) + name.width())
        .collect();
    let room = frame.right - frame.left;
    let cap = room
        .checked_mul(CHART_LEGEND_ROW_CAP)?
        .div_toward_zero(THOUSANDTHS);
    let (mut entries, mut names_and_sides) = (Length::ZERO, Length::ZERO);
    for name in names {
        let entry = name.width() + kind.row_room(side)?;
        names_and_sides += entry;
        entries += entry
            .checked_mul(CHART_LEGEND_ENTRY_FACTOR)?
            .div_toward_zero(THOUSANDTHS);
    }
    if names_and_sides > cap {
        return None;
    }
    let counted = entries.min(cap) + lines.of_line(CHART_LEGEND_ROW_LINES)?;
    let drawn_sum = drawn.iter().fold(Length::ZERO, |sum, &width| sum + width);
    let space = (counted - drawn_sum).div_toward_zero(count + 1);
    let extent = drawn_sum + space.checked_mul(count - 1)?;
    let lead = side.div_toward_zero(2) + CHART_LEGEND_ROW_LEAD;
    if extent + lead > room {
        return None;
    }
    let mut left = frame.left + (room - extent - lead).div_toward_zero(2) + lead;
    let mut keys = Vec::with_capacity(drawn.len());
    for width in drawn {
        keys.push((left, middle));
        left = left + width + space;
    }
    Some(keys)
}
