//! The data labels of a drawn chart's bars where the target's quirk `ChartDataLabels` is
//! `OuterEnd`, and the labels of its axes where the target's quirk `ChartPlotArea` is
//! `FontLines`:
//! the value labels, whose width at the label size ends at one place before the plot area and
//! which stand at their values, and the category labels, each centered by that width in its
//! category width below the plot area. The glyphs of a label step by their advances at the
//! label size in the markup and are drawn at the size on the device.

use std::borrow::Cow;

use f_office_drawingml::color::{DrawColor, on_white};
use f_office_drawingml::theme::ShapeTheme;
use f_office_fonts::FontId;
use f_office_paint::{Glyph, GlyphRun, Item, Point, Rgb};
use f_office_units::{Edges, Length};

use super::bars::{BarSpans, stacked_line_values};
use super::categories;
use super::leaders::{LabelLeader, label_text_box};
use super::legend::{KeyFill, filled_key_item};
use super::order::{self, LetterScript};
use super::pie::SlicePercents;
use super::wrap::{WrapOutcome, WrapRules, wrap_text};
use super::{
    Across, BarDirection, Clusters, LabelLines, ONE, ValueAxis, category_props, chart_props,
    marker_size, share, styled_props,
};
use crate::chart::{
    ChartGroup, Columns, DataLabelPosition, DataLabelText, DataLabelTurn, Decimal, LabelFormat,
    LabelPiece, LineLook, PointLabelLayout, PointLabelOverride, RichLabelParagraph, RichLabelPart,
    SecondaryValueAxis, SeriesLabels,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_BAR_LEADER_WIDTH, CHART_DATA_LABEL_GAP, CHART_LABEL_KEY_GAP, CHART_LABEL_KEY_LEAD,
    CHART_LEGEND_KEY, CHART_LINE_DATA_LABEL_MARKER_MIN,
};
use crate::props::{FontRef, RunProps, ThemeBidiScript};
use crate::quirks::Quirks;
use crate::styles::Theme;

impl Layout<'_> {
    /// The labels of the chart's value axis unless it is deleted and of the axis across
    /// (`across`): the category labels below `plot.bottom` (when the category axis crosses at the
    /// value axis' lowest value or the labels stand low) or below `crossing` inside the plot area
    /// (when the category axis crosses inside and its labels stand next to it), or a scatter
    /// chart's x labels ([`Self::x_labels`]); and whether they are all the labels of the two axes.
    pub(super) fn axis_labels(
        &mut self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, crossing, frame): (Edges<Length>, Length, Edges<Length>),
    ) -> (Vec<Item>, bool) {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return (Vec::new(), false);
        };
        let (mut items, mut all) = self.shown_value_labels(chart, axis, plot, value_lines);
        if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
            let (sec_items, sec_all) = self.shown_secondary_value_labels(sec, sec_axis, plot);
            items.extend(sec_items);
            all &= sec_all;
        }
        if chart.axis_forms.category_hidden || chart.data_table.is_some() {
            return (items, all);
        }
        let anchor = if axis.crossing == axis.low || chart.axis_forms.low_labels {
            plot.bottom
        } else {
            crossing
        };
        if let Across::Values(x_axis, _) = across {
            let general = LabelFormat::all_digits();
            let props = category_props(chart, chart.label_size);
            let color = self.label_color(chart.category_label_fill.as_ref());
            let x_labels = self.x_labels(
                (&x_axis, &general, &props, color),
                (plot, anchor, false),
                lines,
            );
            all &= x_labels.is_some();
            items.extend(x_labels.into_iter().flatten());
        } else {
            // A chart without cached category names shows numbers, which these rules do not
            // draw.
            let categories = self.category_labels(chart, (plot, anchor, frame), lines);
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        (items, all)
    }

    /// The value labels ([`Self::value_labels`]) and whether each label of the axis has one,
    /// or none for a deleted value axis, which draws no labels.
    pub(super) fn shown_value_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        lines: LabelLines,
    ) -> (Vec<Item>, bool) {
        if chart.axis_forms.value_labels.absent() {
            return (Vec::new(), true);
        }
        self.value_labels(chart, axis, plot, lines)
    }

    /// Left-aligned labels of a combination chart's secondary right value axis, starting one label
    /// gap right of `plot.right`.
    fn shown_secondary_value_labels(
        &mut self,
        sec: &SecondaryValueAxis,
        axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> (Vec<Item>, bool) {
        if sec.labels_hidden {
            return (Vec::new(), true);
        }
        let props = styled_props(&sec.font, sec.label_size, sec.style);
        let Some(lines) = self.lines_of(&props) else {
            return (Vec::new(), false);
        };
        let (Some(gap), Some(down)) = (lines.label_gap(), lines.value_baseline()) else {
            return (Vec::new(), false);
        };
        let color = self.label_color(sec.label_fill.as_ref());
        let x = plot.right + gap;
        let mut items = Vec::new();
        let mut drawn = 0_usize;
        let mut total = 0_usize;
        for value in axis.labels() {
            total += 1;
            if let Some((shaped, own)) = self.written_text(&props, (&sec.format, value))
                && let Some(y) = axis.along((plot.bottom, plot.top), value)
                && shaped
                    .push_items(x, y + down, own.unwrap_or(color), &mut items)
                    .is_some()
            {
                drawn += 1;
            }
        }
        (items, drawn == total)
    }

    /// One label for each value of the axis' labels, in the chart's label format
    /// ([`Columns::value_format`]), none when the target does not write it: it starts its width
    /// at the label size before the labels' gap before the plot area, and its baseline lies
    /// [`LabelLines::value_baseline`] below the exact place of its value, not the place on the
    /// device of its gridline.
    fn value_labels(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        plot: Edges<Length>,
        lines: LabelLines,
    ) -> (Vec<Item>, bool) {
        let (Some(gap), Some(down), Some(format)) = (
            lines.label_gap(),
            lines.value_baseline(),
            chart.value_format.as_ref(),
        ) else {
            return (Vec::new(), false);
        };
        let at_right = super::primary_value_at_right(chart);
        let edge = if at_right {
            plot.right + gap
        } else {
            plot.left - gap
        };
        let color = self.label_color(chart.value_label_fill.as_ref());
        let props = chart_props(chart, chart.value_label_size);
        let mut items = Vec::new();
        let mut drawn = 0_usize;
        let mut total = 0_usize;
        for value in axis.labels() {
            total += 1;
            if let Some(at) = axis.along((plot.bottom, plot.top), value)
                && let Some(label_items) =
                    self.value_label(&props, (format, value), color, |room| {
                        let x = if at_right { edge } else { edge - room };
                        Some((x, at + down))
                    })
            {
                items.extend(label_items);
                drawn += 1;
            }
        }
        (items, drawn == total)
    }

    /// Shapes one resolved data label, computes its automatic place through `auto_place`,
    /// applies any per-point manual layout, and pushes its painted items into `items`: the
    /// leader line of `leader` when the manual layout moves an upright label and the target
    /// draws one ([`Self::label_leader_items`]), the legend key in `key_fill` where the label
    /// shows it ([`LabelKey`]), and its text. An upright label that the manual layout moves
    /// keeps its text box ([`label_text_box`]) inside the chart frame `frame`
    /// ([`kept_in_frame`]). `None` when the label shows a key and `key_fill` is `None`.
    pub(super) fn push_resolved_label(
        &mut self,
        items: &mut Vec<Item>,
        (labels, point, key_fill): (&DataLabelText, &LabelPoint<'_>, Option<KeyFill<'_>>),
        (layout, frame, leader): (PointLabelLayout, Edges<Length>, Option<LabelLeader<'_>>),
        auto_place: impl FnOnce(Length, i64, LabelLines) -> Option<(Length, Length)>,
    ) -> Option<()> {
        let label = self.shaped_label((labels, point), (frame.right - frame.left, key_fill))?;
        let placed = auto_place(label.width(), label.line_count, label.lines)?;
        let place = apply_point_layout(
            placed,
            layout,
            frame,
            (label.width(), label.line_count, label.turn),
            (labels.insets, label.lines),
        )?;
        let moved = layout != PointLabelLayout::Automatic && label.turn == DataLabelTurn::None;
        let mut place = place;
        if moved {
            let text_box = label_text_box(
                place,
                (label.width(), label.line_count),
                (labels.insets, label.lines),
            )?;
            let (text_box, (across, down)) = kept_in_frame(text_box, frame);
            place = (place.0 + across, place.1 + down);
            if let Some(leader) = leader {
                items.extend(self.label_leader_items(leader, text_box, CHART_BAR_LEADER_WIDTH));
            }
        }
        if let Some(box_look) = labels.box_look.as_deref()
            && let Some(rect) = label.label_box_rect(place, labels.insets)
        {
            self.push_label_box(box_look, rect, frame, items);
        }
        label.push(items, place, self.label_looks())
    }

    /// The theme's shapes and the target's quirks, with which a data label paints its box and
    /// its legend key.
    pub(super) fn label_looks(&self) -> (&ShapeTheme, &Quirks) {
        (&self.shaper.theme().shapes, &self.context.quirks)
    }

    /// The data label `labels` of the point `point`, shaped into its lines in a chart frame
    /// `frame_width` wide ([`Self::data_label_lines`]), with its legend key painted by
    /// `key_fill` ([`LabelKey::shown`]). `None` when a line cannot be shaped, or the label shows
    /// a key without a paint.
    pub(super) fn shaped_label<'a>(
        &mut self,
        (labels, point): (&DataLabelText, &LabelPoint<'_>),
        (frame_width, key_fill): (Length, Option<KeyFill<'a>>),
    ) -> Option<ShapedLabel<'a>> {
        let props = data_label_props(labels);
        let lines = self.lines_of(&props)?;
        let color = self.label_color(labels.fill.as_ref());
        let shaped = self.data_label_lines(&props, labels, point, frame_width)?;
        let max_width = shaped.iter().flatten().map(|(t, _)| t.width()).max()?;
        Some(ShapedLabel {
            line_count: i64::try_from(shaped.len()).ok()?,
            key: LabelKey::shown(labels, key_fill, lines)?,
            turn: labels.turn,
            shaped,
            lines,
            color,
            max_width,
        })
    }

    /// The data labels of the series of a bar or column chart whose data labels show their
    /// values ([`SeriesLabels::Values`]): at the outer end of each bar for a clustered chart
    /// ([`data_label_place`]), and centered inside each bar segment for a stacked or
    /// 100%-stacked chart ([`centered_data_label_place`]), the bar's place in the plot area
    /// `plot` as [`Self::bars`] gives it before the device for bars that run in the direction
    /// `direction`. `None` when a label needs more than one face or a bar has no place.
    pub(super) fn data_labels(
        &mut self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        (axis, direction): (&ValueAxis, BarDirection),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let clusters = Clusters::of(chart, (gap, overlap), direction.run(plot))?;
        let spans = BarSpans::of(chart)?;
        let half = clusters.thickness.div_toward_zero(2);
        let mut items = Vec::new();
        for (index, one) in (0_i64..).zip(chart.bar_series()) {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            for (category, value) in (0_i64..).zip(&one.values) {
                let Some(value) = *value else {
                    continue;
                };
                let cat_idx = usize::try_from(category).ok()?;
                let Some((labels, rich_lines, layout)) =
                    resolve_point_label(series_labels, cat_idx)
                else {
                    continue;
                };
                let (first, last) = direction.part_in(
                    plot,
                    clusters.start((category, index))?,
                    clusters.thickness,
                    chart.axis_forms.is_reversed(),
                );
                let start = match direction {
                    BarDirection::Up => first,
                    BarDirection::Right => last,
                };
                let leader = series_labels.leader_lines.as_ref().and_then(|lines| {
                    bar_leader_start(
                        (axis, direction, plot),
                        (&spans, value),
                        ((first, last), (start, half)),
                    )
                    .map(|(start, bar)| LabelLeader {
                        lines,
                        start,
                        bar: Some(bar),
                    })
                });
                let key_fill = KeyFill::of_point(&one.fill, cat_idx);
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: category_name_at(chart, cat_idx),
                    category_index: cat_idx,
                    value,
                    percent: None,
                    rich_lines,
                };
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, key_fill),
                    (layout, frame, leader),
                    |max_width, line_count, lines| {
                        bar_data_label_place(
                            (axis, direction, plot, frame),
                            (start, half),
                            (&spans, index, category, value),
                            (labels.position, labels.turn, max_width, line_count),
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }

    /// The data labels of the line series of a line or combo chart whose data labels show their
    /// values ([`SeriesLabels::Values`]): placed relative to each point `(x, y)` at `ctr`, `t`,
    /// `b`, `l`, or `r` (`Default` = `r`), offset by half of `max(marker_size,
    /// CHART_LINE_DATA_LABEL_MARKER_MIN)` plus [`CHART_DATA_LABEL_GAP`]. The points of a scatter
    /// chart, whose x values stand on the axis `across`, have labels beyond the plot area too,
    /// and the text box of each keeps inside the chart frame `frame`.
    pub(super) fn line_data_labels(
        &mut self,
        chart: &Columns,
        looks: &[LineLook],
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let scatter = matches!(across, Across::Values(..));
        let stacked = stacked_line_values(chart)?;
        let offset = chart.bar_series().len();
        let mut items = Vec::new();
        for (index, (one, look)) in chart.line_series().iter().zip(looks).enumerate() {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            let series_axis = super::line_axis_for(chart, index, axis, secondary);
            let clearance = line_label_clearance(look, &self.shaper.theme().shapes);
            let plotted = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            for (category, (value, place_value)) in
                (0_i64..).zip(one.values.iter().zip(plotted.iter()))
            {
                let (Some(value), Some(place_value)) = (*value, *place_value) else {
                    continue;
                };
                let cat_idx = usize::try_from(category).ok()?;
                let Some((labels, rich_lines, layout)) =
                    resolve_point_label(series_labels, cat_idx)
                else {
                    continue;
                };
                let (_, x) = self.point_across(chart, across, plot, (offset + index, category))?;
                let span = (plot.bottom, plot.top);
                let y = if scatter {
                    series_axis.along_unclamped(span, place_value)?
                } else {
                    series_axis.along(span, place_value)?
                };
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: point_category(chart, index, cat_idx),
                    category_index: cat_idx,
                    value,
                    percent: None,
                    rich_lines,
                };
                let leader = series_labels
                    .leader_lines
                    .as_ref()
                    .map(|lines| LabelLeader {
                        lines,
                        start: Point { x, y },
                        bar: None,
                    });
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, None),
                    (layout, frame, leader),
                    |max_width, line_count, lines| {
                        let size = (max_width, line_count);
                        let place = line_data_label_place(
                            (x, y),
                            (labels.position, labels.turn, clearance),
                            size,
                            (labels.insets, lines),
                        )?;
                        if !scatter || labels.turn != DataLabelTurn::None {
                            return Some(place);
                        }
                        let text_box = label_text_box(place, size, (labels.insets, lines))?;
                        let (_, (right, down)) = kept_in_frame(text_box, frame);
                        Some((place.0 + right, place.1 + down))
                    },
                )?;
            }
        }
        Some(items)
    }

    /// Shapes one point's data label into one or more lines according to `point.rich_lines` or
    /// `labels.parts`. Both custom rich-text labels (expanding `<a:fld>` fields) and part-built
    /// labels break at `\n` and wrap each non-empty line as the target's quirk `ChartLabelWrap`
    /// says in a chart frame `frame_width` wide ([`Self::label_rows`]). Empty rich-text
    /// paragraphs produce `None` slots so they occupy one line height in vertical centering
    /// without emitting glyphs.
    pub(super) fn data_label_lines(
        &mut self,
        props: &RunProps,
        labels: &DataLabelText,
        point: &LabelPoint<'_>,
        frame_width: Length,
    ) -> Option<Vec<LabelLine>> {
        let sides = labels.insets.left + labels.insets.right;
        let wrap = decisions::chart_label_wrap(&self.context.quirks, frame_width, sides);
        if let Some(rich) = point.rich_lines {
            return self.shape_rich_label_lines(props, (labels, point, rich), wrap);
        }
        if labels.parts.is_value_only() {
            return Some(vec![Some(self.written_text(
                props,
                (labels.format_for(point.category_index), point.value),
            )?)]);
        }
        let (joined, own_color) = format_label_parts(labels, point)?;
        let mut shaped = Vec::new();
        for raw_line in joined.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            for row in self.label_rows(props, line, wrap)? {
                shaped.push(Some((self.chart_text(props, &row)?, own_color)));
            }
        }
        (!shaped.is_empty()).then_some(shaped)
    }

    /// Expands, splits, wraps, and shapes the paragraphs of a custom rich-text data label.
    fn shape_rich_label_lines(
        &mut self,
        props: &RunProps,
        (labels, point, rich): (&DataLabelText, &LabelPoint<'_>, &[RichLabelParagraph]),
        wrap: Option<Length>,
    ) -> Option<Vec<LabelLine>> {
        let mut shaped = Vec::with_capacity(rich.len());
        for para in rich {
            let (expanded, own_color) = expand_rich_paragraph(para, labels, point)?;
            for raw_line in expanded.split('\n') {
                let line = raw_line.trim_end_matches(['\r', ' ']);
                if line.is_empty() {
                    shaped.push(None);
                } else {
                    for row in self.label_rows(props, line, wrap)? {
                        shaped.push(Some((self.chart_text(props, &row)?, own_color)));
                    }
                }
            }
        }
        shaped.iter().any(Option::is_some).then_some(shaped)
    }

    /// The rows of one line of a data label's text: the line wrapped at its spaces into rows
    /// whose width at the label's size is at most `wrap` ([`wrap_text`]), or the line itself
    /// without a width, without a space, or when one of its words alone is wider.
    fn label_rows(
        &mut self,
        props: &RunProps,
        line: &str,
        wrap: Option<Length>,
    ) -> Option<Vec<String>> {
        let Some(width) = wrap.filter(|_| line.contains(' ')) else {
            return Some(vec![line.to_owned()]);
        };
        let wrap = wrap_text(line, width, WrapRules::CATEGORY_OR_DATA, |text| {
            if text.is_empty() {
                return Some(Length::ZERO);
            }
            Some(self.chart_text(props, text)?.width())
        })?;
        Some(match wrap {
            WrapOutcome::Lines(wrapped) => wrapped.lines,
            WrapOutcome::Wider => vec![line.to_owned()],
        })
    }

    /// The color of a label's text: its fill, or black for the automatic color.
    pub(super) fn label_color(&self, fill: Option<&DrawColor>) -> Rgb {
        let theme = &self.shaper.theme().shapes;
        fill.and_then(|fill| fill.resolve(&theme.colors))
            .map_or(Rgb::BLACK, |(rgb, alpha)| on_white(rgb, alpha))
    }

    /// The glyph run(s) of a label's `text` in the chart's font at the label size, drawn at the
    /// size on the device ([`Self::chart_text`]); `place` gives, from its width, where the first
    /// glyph starts and the baseline, or `None` when the label is not drawn.
    pub(super) fn chart_label(
        &mut self,
        chart: &Columns,
        text: &str,
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let shaped = self.chart_text(&category_props(chart, chart.label_size), text)?;
        let (x, baseline) = place(shaped.width())?;
        shaped.into_items(x, baseline, color)
    }

    /// [`Self::chart_label`] for an upright category label below the plot area, which stands its
    /// own top below the top of its row: a label of Arabic or Hebrew letters, whose top comes
    /// from the faces that draw it ([`ChartText::heights`]), stands lower than `place` gives by
    /// the amount by which that top passes `top`, the top of the category axis' face, or higher
    /// where it falls short.
    pub(super) fn category_label(
        &mut self,
        chart: &Columns,
        (text, top): (&str, Length),
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let shaped = self.chart_text(&category_props(chart, chart.label_size), text)?;
        let (x, baseline) = place(shaped.width())?;
        let lower = shaped
            .heights
            .map_or(Length::ZERO, |heights| heights.top - top);
        shaped.into_items(x, baseline + lower, color)
    }

    /// The label of `value` in the label format `format` in the look `props`, placed by
    /// `place` from its width and drawn in `color`, or in the color that the format's section
    /// names ([`Self::written_text`]).
    pub(super) fn value_label(
        &mut self,
        props: &RunProps,
        (format, value): (&LabelFormat, Decimal),
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let (shaped, own) = self.written_text(props, (format, value))?;
        let (x, baseline) = place(shaped.room())?;
        shaped.into_items(x, baseline, own.unwrap_or(color))
    }

    /// The text of `value` in the label format `format` in the look `props`, as
    /// [`LabelFormat::write`] writes it: its text pieces in one chart text, each blank as wide
    /// as a space, whatever its character, before the text, between its pieces or after it
    /// (its trail), with the color that the format's section names, if any. `None` when the
    /// format does not write the value, or when the text has no glyphs.
    pub(super) fn written_text(
        &mut self,
        props: &RunProps,
        (format, value): (&LabelFormat, Decimal),
    ) -> Option<(ChartText, Option<Rgb>)> {
        let written = format.write(value)?;
        let mut text: Option<ChartText> = None;
        let mut blank = Length::ZERO;
        for piece in &written.pieces {
            match piece {
                // The target leaves the room of a space for the blank of any character.
                LabelPiece::Blank(_) => blank += self.chart_text(props, " ")?.width(),
                LabelPiece::Text(own) => {
                    let mut next = self.chart_text(props, own)?;
                    next.lead = blank;
                    blank = Length::ZERO;
                    text = Some(match text {
                        Some(before) => before.joined(next),
                        None => next,
                    });
                }
            }
        }
        let mut text = text?;
        text.trail = blank;
        Some((text, written.color))
    }

    /// A chart text in the look `props`, as [`Self::measured_text`] measures it. A text that
    /// holds an Arabic or Hebrew letter is measured in its pieces ([`text_pieces`]), each alone,
    /// a piece from right to left with its glyphs in the reverse of its text's order. `None`
    /// when the text has no glyphs.
    pub(super) fn chart_text(&mut self, props: &RunProps, text: &str) -> Option<ChartText> {
        if !order::holds_right_to_left(text) {
            return self.measured_text(props, text).map(|shaped| ChartText {
                heights: None,
                ..shaped
            });
        }
        let mut out: Option<ChartText> = None;
        for piece in text_pieces(self.shaper.theme(), props, text) {
            let Some(mut shaped) = self.measured_text(&piece.props, &piece.text) else {
                continue;
            };
            if piece.reversed {
                shaped.reverse();
            }
            out = Some(match out {
                Some(before) => before.joined(shaped),
                None => shaped,
            });
        }
        out
    }

    /// A chart text in the look `props` in the order of `text`: its glyphs step by their
    /// advances in their font face at the size in the markup, not at the drawn size, with the
    /// pair kerning of a kerned run at that size, grouped into contiguous runs by
    /// `(font, size)`. A part of a ligature draws nothing and takes no room: its character
    /// follows the character of the glyph before it in that glyph's text. `None` when the text
    /// has no glyphs.
    fn measured_text(&mut self, props: &RunProps, text: &str) -> Option<ChartText> {
        let mut measured = Vec::new();
        self.shaper.measure(props, text, &mut measured);
        if measured.is_empty() {
            return None;
        }
        let mut runs: Vec<ChartTextRun> = Vec::with_capacity(1);
        let mut heights: Option<TextHeights> = None;
        for glyph in &measured {
            let face = *self.shaper.faces().get(glyph.face)?;
            heights = Some(TextHeights::of(&face).joined(heights));
            let size = self.device.snap(face.size);
            if glyph.part
                && let Some(run) = runs
                    .last_mut()
                    .filter(|r| (r.font, r.size) == (face.font, size))
                && let Some((_, chars)) = run.glyphs.last_mut()
            {
                chars.push(glyph.ch);
                continue;
            }
            let per_em = i64::from(face.metrics.units_per_em.max(1));
            let units = self.shaper.font_advance(face.font, glyph.id)?;
            let advance = face
                .size
                .checked_mul(i64::from(units))?
                .div_toward_zero(per_em)
                + glyph.kerning;
            if runs
                .last()
                .is_none_or(|r| (r.font, r.size) != (face.font, size))
            {
                runs.push(ChartTextRun {
                    font: face.font,
                    size,
                    glyphs: Vec::new(),
                    advances: Vec::new(),
                });
            }
            let run = runs.last_mut()?;
            run.glyphs.push((glyph.id, glyph.ch.to_string()));
            run.advances.push(advance);
        }
        Some(ChartText {
            runs,
            lead: Length::ZERO,
            trail: Length::ZERO,
            heights,
        })
    }
}

/// Clearance from a line point's center to its data label's text box: half of the marker size
/// (floored at [`CHART_LINE_DATA_LABEL_MARKER_MIN`]) plus [`CHART_DATA_LABEL_GAP`].
fn line_label_clearance(look: &LineLook, theme: &f_office_drawingml::theme::ShapeTheme) -> Length {
    let diameter = look
        .marker
        .as_ref()
        .and_then(|marker| marker_size(marker, theme))
        .unwrap_or(Length::ZERO)
        .max(CHART_LINE_DATA_LABEL_MARKER_MIN);
    diameter.div_toward_zero(2) + CHART_DATA_LABEL_GAP
}

/// A piece of a chart text in the look in which the layout measures it ([`text_pieces`]).
pub(super) struct TextPiece<'p> {
    /// The look of the piece.
    pub(super) props: Cow<'p, RunProps>,
    /// The text of the piece, with its brackets mirrored when it reads from right to left.
    pub(super) text: String,
    /// Whether the piece reads from right to left, so that its glyphs stand in the reverse of
    /// its text's order.
    reversed: bool,
}

/// The pieces in which the layout measures the chart text `text` in the look `props`, with
/// `theme`: the whole text when it holds no Arabic or Hebrew letter, else the pieces of the
/// chart text order ([`order::pieces`]), a piece from right to left with its brackets mirrored,
/// and a piece of complex script text in the complex script face of its script
/// ([`complex_props`]).
pub(super) fn text_pieces<'p>(
    theme: &Theme,
    props: &'p RunProps,
    text: &str,
) -> Vec<TextPiece<'p>> {
    if !order::holds_right_to_left(text) {
        return vec![TextPiece {
            props: Cow::Borrowed(props),
            text: text.to_owned(),
            reversed: false,
        }];
    }
    order::pieces(text, props.lang.as_deref())
        .into_iter()
        .filter_map(|piece| {
            let part = text.get(piece.range.clone())?;
            Some(TextPiece {
                props: match piece.complex {
                    Some(script) => Cow::Owned(complex_props(theme, props, script)),
                    None => Cow::Borrowed(props),
                },
                text: if piece.reversed {
                    part.chars().map(crate::text::mirror).collect()
                } else {
                    part.to_owned()
                },
                reversed: piece.reversed,
            })
        })
        .collect()
}

/// The look `props` of chart text for its complex script text of `script`: every character in
/// the complex script face of `theme` ([`complex_face`]), at the run's size, bold and italic.
fn complex_props(theme: &Theme, props: &RunProps, script: LetterScript) -> RunProps {
    let face = complex_face(
        theme,
        props.font_cs.as_deref(),
        props.lang.as_deref(),
        script,
    );
    RunProps {
        font_cs: Some(Box::new(FontRef::Name(face))),
        complex: Some(true),
        size_cs: props.size,
        bold_cs: props.bold,
        italic_cs: props.italic,
        ..props.clone()
    }
}

/// The looks of the data labels of the series of `chart` with the texts that the layout
/// measures in them, for [`super::chart_text_looks`]: the label that each point of a series
/// shows ([`resolve_point_label`]) in its look ([`data_label_props`]) with its texts
/// ([`point_label_texts`]), its percent as a pie's labels write it ([`SlicePercents`]).
pub(super) fn data_label_looks(chart: &Columns, visit: &mut dyn FnMut(&RunProps, Option<&str>)) {
    for (series_index, series) in chart.series.iter().enumerate() {
        let SeriesLabels::Values(series_labels) = &series.labels else {
            continue;
        };
        let percents = SlicePercents::of(series, series_labels);
        for (idx, value) in series.values.iter().enumerate() {
            let Some(value) = *value else {
                continue;
            };
            let Some((labels, rich_lines, _)) = resolve_point_label(series_labels, idx) else {
                continue;
            };
            let modes = (&labels.parts.percent, &series_labels.parts.percent);
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: point_category(chart, series_index, idx),
                category_index: idx,
                value,
                percent: percents.at(modes, (&series.values, idx)).ok().flatten(),
                rich_lines,
            };
            let props = data_label_props(labels);
            visit(&props, None);
            for text in point_label_texts(labels, &point) {
                visit(&props, Some(&text));
            }
        }
    }
}

/// The texts of the data label of `point` in the labels `labels` before the layout breaks
/// them into lines: each paragraph of its custom rich text ([`expand_rich_paragraph`]), else
/// its value alone in its number format, or its parts joined ([`format_label_parts`]).
pub(super) fn point_label_texts(labels: &DataLabelText, point: &LabelPoint<'_>) -> Vec<String> {
    if let Some(rich) = point.rich_lines {
        return rich
            .iter()
            .filter_map(|para| expand_rich_paragraph(para, labels, point))
            .map(|(text, _)| text)
            .collect();
    }
    let written = if labels.parts.is_value_only() {
        written_plain_text(labels.format_for(point.category_index), point.value)
    } else {
        format_label_parts(labels, point)
    };
    written.map(|(text, _)| text).into_iter().collect()
}

/// Context of one data point used to build multi-part or custom rich-text data label lines.
pub(super) struct LabelPoint<'a> {
    pub(super) series_name: Option<&'a str>,
    pub(super) category_name: Option<&'a str>,
    pub(super) category_index: usize,
    pub(super) value: Decimal,
    pub(super) percent: Option<String>,
    pub(super) rich_lines: Option<&'a [RichLabelParagraph]>,
}

/// Resolves the effective label specification, optional rich-text paragraphs, and manual layout
/// for point `index`, returning `None` if this point's label is deleted or hidden.
pub(super) fn resolve_point_label(
    labels: &DataLabelText,
    index: usize,
) -> Option<(
    &DataLabelText,
    Option<&[RichLabelParagraph]>,
    PointLabelLayout,
)> {
    if let Some((_, over)) = labels.point_overrides.iter().find(|(i, _)| *i == index) {
        return match over {
            PointLabelOverride::Deleted => None,
            PointLabelOverride::Custom(spec) => {
                Some((&spec.label, spec.rich_lines.as_deref(), spec.layout))
            }
        };
    }
    labels
        .show_default
        .then_some((labels, None, PointLabelLayout::Automatic))
}

/// Applies a per-point manual layout (`Offset` or `Edge`) in chart-frame fractions to the
/// automatic text anchor `placed`.
pub(super) fn apply_point_layout(
    placed: (Length, Length),
    layout: PointLabelLayout,
    frame: Edges<Length>,
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let frame_w = frame.right - frame.left;
    let frame_h = frame.bottom - frame.top;
    match layout {
        PointLabelLayout::Automatic => Some(placed),
        PointLabelLayout::Offset { dx, dy } => Some((
            placed.0 + share(frame_w, dx, ONE)?,
            placed.1 + share(frame_h, dy, ONE)?,
        )),
        PointLabelLayout::Edge { x, y } => {
            let box_size = label_box_size((width, line_count), (insets, lines), turn)?;
            let top_left = (
                frame.left + share(frame_w, x, ONE)?,
                frame.top + share(frame_h, y, ONE)?,
            );
            Some(turned_box_origin(
                top_left,
                box_size,
                (width, insets, lines),
                turn,
            ))
        }
    }
}

/// The box `text_box` of a moved data label moved the least way that keeps it inside the chart
/// frame `frame`, its left and top sides first when it is wider or taller than the frame, and
/// the `(across, down)` shift that takes a place of the label along.
pub(super) fn kept_in_frame(
    text_box: Edges<Length>,
    frame: Edges<Length>,
) -> (Edges<Length>, (Length, Length)) {
    let (width, height) = (
        text_box.right - text_box.left,
        text_box.bottom - text_box.top,
    );
    let left = text_box.left.min(frame.right - width).max(frame.left);
    let top = text_box.top.min(frame.bottom - height).max(frame.top);
    let shift = (left - text_box.left, top - text_box.top);
    (
        Edges {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        shift,
    )
}

/// What a data label of the point `index` of the series `series` writes as its category name:
/// the x value of a scatter chart's point, else the cached name ([`category_name_at`]).
fn point_category(chart: &Columns, series: usize, index: usize) -> Option<&str> {
    if let ChartGroup::Scatter { x_texts, .. } = &chart.group {
        return x_texts.get(series)?.get(index).map(String::as_str);
    }
    category_name_at(chart, index)
}

/// Returns the cached category name at `index`, if present.
pub(super) fn category_name_at(chart: &Columns, index: usize) -> Option<&str> {
    chart
        .category_names
        .as_deref()
        .and_then(|names| names.get(index))
        .map(String::as_str)
}

/// Formats `value` through `format` into a plain string (each blank as one space) and its
/// optional section color.
pub(super) fn written_plain_text(
    format: &LabelFormat,
    value: Decimal,
) -> Option<(String, Option<Rgb>)> {
    let written = format.write(value)?;
    let mut text = String::new();
    for piece in &written.pieces {
        match piece {
            LabelPiece::Blank(_) => text.push(' '),
            LabelPiece::Text(part) => text.push_str(part),
        }
    }
    Some((text, written.color))
}

/// Joins the enabled label parts for `point` in OOXML order (`serName`, `catName`, `val`,
/// `percent`) using `labels.parts.effective_separator()`.
fn format_label_parts(
    labels: &DataLabelText,
    point: &LabelPoint<'_>,
) -> Option<(String, Option<Rgb>)> {
    let parts_cfg = &labels.parts;
    let mut pieces = Vec::new();
    let mut own_color = None;
    if parts_cfg.show_ser_name {
        pieces.push(point.series_name?.to_owned());
    }
    if parts_cfg.show_cat_name {
        let cat = point
            .category_name
            .map_or_else(|| (point.category_index + 1).to_string(), str::to_owned);
        pieces.push(cat);
    }
    if parts_cfg.show_val {
        let (val_text, color) =
            written_plain_text(labels.format_for(point.category_index), point.value)?;
        own_color = color;
        pieces.push(val_text);
    }
    if parts_cfg.percent.is_shown() {
        pieces.push(point.percent.clone()?);
    }
    (!pieces.is_empty()).then(|| (pieces.join(parts_cfg.effective_separator()), own_color))
}

/// Expands one custom rich-text paragraph `para` for `point`, substituting dynamic `<a:fld>`
/// parts (`VALUE`, `CATEGORYNAME`, `PERCENTAGE`, `SERIESNAME`) alongside literal text runs.
fn expand_rich_paragraph(
    para: &RichLabelParagraph,
    labels: &DataLabelText,
    point: &LabelPoint<'_>,
) -> Option<(String, Option<Rgb>)> {
    let mut text = String::new();
    let mut own_color = None;
    for part in &para.parts {
        match part {
            RichLabelPart::Text(literal) => text.push_str(literal),
            RichLabelPart::Value => {
                let (val_text, color) =
                    written_plain_text(labels.format_for(point.category_index), point.value)?;
                own_color = color;
                text.push_str(&val_text);
            }
            RichLabelPart::CategoryName => {
                if let Some(cat) = point.category_name {
                    text.push_str(cat);
                } else {
                    text.push_str(&(point.category_index + 1).to_string());
                }
            }
            RichLabelPart::Percentage => text.push_str(point.percent.as_deref()?),
            RichLabelPart::SeriesName => text.push_str(point.series_name?),
        }
    }
    Some((text, own_color))
}

/// One shaped line of a data label (or `None` for an empty paragraph line that occupies vertical
/// height without emitting glyphs), paired with its optional format-section color.
pub(super) type LabelLine = Option<(ChartText, Option<Rgb>)>;

/// Where a line of an upright data label reaches across, from the left side of the label's line:
/// from its left side to its right side, or `None` for an empty line
/// ([`ShapedLabel::line_spans`]).
pub(super) type LineSpan = Option<(Length, Length)>;

/// A data label's text shaped into its lines, with the lines of its face, its color, its widest
/// line, its legend key, and its quarter-turn orientation ([`Layout::shaped_label`]).
pub(super) struct ShapedLabel<'a> {
    /// Each line's text (or `None` for an empty paragraph line), with its own color where it has one.
    shaped: Vec<LabelLine>,
    /// The lines of the label's face.
    pub(super) lines: LabelLines,
    /// The color of a line without its own.
    color: Rgb,
    /// The width of the widest line.
    max_width: Length,
    /// The number of lines.
    pub(super) line_count: i64,
    /// The legend key left of the text.
    key: LabelKey<'a>,
    /// Quarter-turn orientation of the label's text box.
    pub(super) turn: DataLabelTurn,
}

impl ShapedLabel<'_> {
    /// The width of the label's line: its key's and its widest line's.
    pub(super) fn width(&self) -> Length {
        self.key.width() + self.max_width
    }

    /// Where each line of the upright label reaches across, from the left side of the label's
    /// line ([`Self::width`]): from its text's left side to its right side, as
    /// [`Self::push`] centers it, the first line from the key's left side when the label has a
    /// key; `None` for an empty line.
    pub(super) fn line_spans(&self) -> Vec<LineSpan> {
        let key = self.key.width();
        (0..)
            .zip(&self.shaped)
            .map(|(idx, slot)| {
                let (text, _) = slot.as_ref()?;
                let left = key + (self.max_width - text.width()).div_toward_zero(2);
                let start = if idx == 0 && key > Length::ZERO {
                    Length::ZERO
                } else {
                    left
                };
                Some((start, left + text.width()))
            })
            .collect()
    }

    /// The screen-space rectangle of the label's painted shape box around its text (excluding any
    /// legend key, which stands to the left of the box), using the win line height `lines.line`
    /// and `insets` for upright and quarter-turned orientations.
    pub(super) fn label_box_rect(
        &self,
        place: (Length, Length),
        insets: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let win_lines = LabelLines {
            single_line: self.lines.line,
            single_top: self.lines.top,
            ..self.lines
        };
        let (box_w, box_h) = label_box_size(
            (self.max_width, self.line_count),
            (insets, win_lines),
            self.turn,
        )?;
        let origin = match self.turn {
            DataLabelTurn::None => (place.0 + self.key.width(), place.1),
            DataLabelTurn::Upward | DataLabelTurn::Downward => place,
        };
        let (left, top) = turned_box_top_left(
            origin,
            (box_w, box_h),
            (self.max_width, insets, win_lines),
            self.turn,
        );
        Some(Edges {
            left,
            top,
            right: left + box_w,
            bottom: top + box_h,
        })
    }

    /// Appends the key and the lines of the label, painted against `theme` as the target paints
    /// a color (`quirks`), placed at `place`.
    pub(super) fn push(
        self,
        items: &mut Vec<Item>,
        place: (Length, Length),
        looks: (&ShapeTheme, &Quirks),
    ) -> Option<()> {
        push_label_lines(
            items,
            self.shaped,
            place,
            (self.max_width, self.lines, self.turn),
            (self.color, self.key, looks),
        )
    }
}

/// Emits the label's legend key `key` and one glyph run per non-empty line in `shaped`: for
/// upright labels (`DataLabelTurn::None`), horizontally centered inside `max_width` from the
/// key's width right of `place.0` and stepping downward by `lines.single_line` from `place.1`;
/// for quarter-turned labels (`Upward` / `Downward`), rotated 90 degrees counterclockwise or
/// clockwise by [`push_turned_label_lines`].
fn push_label_lines(
    items: &mut Vec<Item>,
    shaped: Vec<LabelLine>,
    place: (Length, Length),
    (max_width, lines, turn): (Length, LabelLines, DataLabelTurn),
    (color, key, looks): (Rgb, LabelKey<'_>, (&ShapeTheme, &Quirks)),
) -> Option<()> {
    if turn != DataLabelTurn::None {
        return push_turned_label_lines(
            items,
            shaped,
            place,
            (max_width, lines, turn),
            (color, key),
        );
    }
    key.push(items, place, (lines, looks))?;
    let text_x = place.0 + key.width();
    for (line_idx, slot) in (0_i64..).zip(shaped) {
        let Some((text, own)) = slot else {
            continue;
        };
        let x = text_x + (max_width - text.width()).div_toward_zero(2);
        let baseline = place.1 + lines.single_line.checked_mul(line_idx)?;
        text.push_items(x, baseline, own.unwrap_or(color), items)?;
    }
    Some(())
}

/// Emits one rotated glyph run per non-empty line of a `-90°` (`Upward`) or `+90°` (`Downward`)
/// data label anchored at `place = (first_baseline_x, start_y)`. Returns `None` if a rotated label
/// also requests a legend key.
fn push_turned_label_lines(
    items: &mut Vec<Item>,
    shaped: Vec<LabelLine>,
    (first_x, start_y): (Length, Length),
    (max_width, lines, turn): (Length, LabelLines, DataLabelTurn),
    (color, key): (Rgb, LabelKey<'_>),
) -> Option<()> {
    if !matches!(key.fill, KeyFill::None) {
        return None;
    }
    let (glyph_turn, along_sign, across_sign) = match turn {
        DataLabelTurn::Upward => (categories::UPWARD, -1_i64, 1_i64),
        DataLabelTurn::Downward => (categories::DOWNWARD, 1_i64, -1_i64),
        DataLabelTurn::None => return None,
    };
    for (line_idx, slot) in (0_i64..).zip(shaped) {
        let Some((text, own)) = slot else {
            continue;
        };
        let x = first_x
            + lines
                .single_line
                .checked_mul(line_idx.checked_mul(across_sign)?)?;
        let center_shift = (max_width - text.width())
            .div_toward_zero(2)
            .checked_mul(along_sign)?;
        let y = start_y + center_shift;
        text.push_turned_items(
            (x, y),
            (glyph_turn, own.unwrap_or(color)),
            |reached| Some((Length::ZERO, reached.checked_mul(along_sign)?)),
            items,
        )?;
    }
    Some(())
}

/// Screen-space `(box_w, box_h)` of a data label's text box around text of width `width` and
/// `line_count` lines with insets `insets`: unrotated `(along, across)` for upright text, swapped
/// `(across, along)` for quarter-turned (`Upward` / `Downward`) text.
pub(super) fn label_box_size(
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> Option<(Length, Length)> {
    let along = insets.left + width + insets.right;
    let across = insets.top + lines.single_line.checked_mul(line_count)? + insets.bottom;
    Some(match turn {
        DataLabelTurn::None => (along, across),
        DataLabelTurn::Upward | DataLabelTurn::Downward => (across, along),
    })
}

/// First-line text origin inside a screen-space text box whose top-left corner is `(box_left,
/// box_top)` and whose size is `(box_w, box_h)`:
/// - `None`: `(box_left + insets.left, box_top + insets.top + lines.single_top)`
/// - `Upward` (`-90°`): local `+y` points right and text starts at the bottom inset (`insets.left`),
///   giving `(box_left + insets.top + lines.single_top, box_top + insets.right + width)`.
/// - `Downward` (`+90°`): local `+y` points left and text starts at the top inset (`insets.left`),
///   giving `(box_left + box_w - insets.top - lines.single_top, box_top + insets.left)`.
pub(super) fn turned_box_origin(
    (box_left, box_top): (Length, Length),
    (box_w, _box_h): (Length, Length),
    (width, insets, lines): (Length, Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> (Length, Length) {
    match turn {
        DataLabelTurn::None => (
            box_left + insets.left,
            box_top + insets.top + lines.single_top,
        ),
        DataLabelTurn::Upward => (
            box_left + insets.top + lines.single_top,
            box_top + insets.right + width,
        ),
        DataLabelTurn::Downward => (
            box_left + box_w - insets.top - lines.single_top,
            box_top + insets.left,
        ),
    }
}

/// Recovers the screen-space top-left `(box_left, box_top)` of a text box of `(box_w, box_h)` from
/// its first-line text origin `origin` (inverse of [`turned_box_origin`]).
pub(super) fn turned_box_top_left(
    (origin_x, origin_y): (Length, Length),
    (box_w, _box_h): (Length, Length),
    (width, insets, lines): (Length, Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> (Length, Length) {
    match turn {
        DataLabelTurn::None => (
            origin_x - insets.left,
            origin_y - insets.top - lines.single_top,
        ),
        DataLabelTurn::Upward => (
            origin_x - insets.top - lines.single_top,
            origin_y - insets.right - width,
        ),
        DataLabelTurn::Downward => (
            origin_x - box_w + insets.top + lines.single_top,
            origin_y - insets.left,
        ),
    }
}

/// Places a data label centered on `(x, y)` inside its `insets` text box.
pub(super) fn centered_label_place(
    (x, y): (Length, Length),
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let top_left = (x - box_w.div_toward_zero(2), y - box_h.div_toward_zero(2));
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (width, insets, lines),
        turn,
    ))
}

/// Places one line point's data label relative to `(x, y)` at `position` (`Default` = `Right`).
fn line_data_label_place(
    (x, y): (Length, Length),
    (position, turn, clearance): (DataLabelPosition, DataLabelTurn, Length),
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    if turn != DataLabelTurn::None {
        return turned_line_data_label_place(
            (x, y),
            (position, turn, clearance),
            (width, line_count),
            (insets, lines),
        );
    }
    let (center_x, center_y) =
        centered_label_place((x, y), (width, line_count, turn), (insets, lines))?;
    let extra_height = lines.single_line.checked_mul(line_count - 1)?;
    let place = match position {
        DataLabelPosition::Center => (center_x, center_y),
        DataLabelPosition::Right | DataLabelPosition::Default => {
            (x + clearance + insets.left, center_y)
        }
        DataLabelPosition::Left => (x - clearance - insets.right - width, center_y),
        DataLabelPosition::Top => (
            center_x,
            y - clearance - insets.top - (lines.line - lines.top) - extra_height,
        ),
        DataLabelPosition::Bottom => (center_x, y + clearance + insets.top + lines.single_top),
        _ => return None,
    };
    Some(place)
}

/// Places a quarter-turned line data label relative to `(x, y)` using its swapped screen-space box.
fn turned_line_data_label_place(
    (x, y): (Length, Length),
    (position, turn, clearance): (DataLabelPosition, DataLabelTurn, Length),
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let top_left = match position {
        DataLabelPosition::Center => (x - box_w.div_toward_zero(2), y - box_h.div_toward_zero(2)),
        DataLabelPosition::Right | DataLabelPosition::Default => {
            (x + clearance, y - box_h.div_toward_zero(2))
        }
        DataLabelPosition::Left => (x - clearance - box_w, y - box_h.div_toward_zero(2)),
        DataLabelPosition::Top => (x - box_w.div_toward_zero(2), y - clearance - box_h),
        DataLabelPosition::Bottom => (x - box_w.div_toward_zero(2), y + clearance),
        _ => return None,
    };
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (width, insets, lines),
        turn,
    ))
}

/// Where the leader line of a moved data label of a clustered bar starts, and the bar's box: the
/// middle of the outer end of the bar that runs in the direction `direction` from the value
/// axis' crossing to `value` on the axis `axis` in the plot area `plot`, across the edges
/// `(first, last)` of its run, which start at `start` and are twice `half` thick as
/// [`data_label_place`] takes them. `None` for a stacked bar, whose line these rules do not
/// start, or when a value has no place.
fn bar_leader_start(
    (axis, direction, plot): (&ValueAxis, BarDirection, Edges<Length>),
    (spans, value): (&BarSpans, Decimal),
    ((first, last), (start, half)): ((Length, Length), (Length, Length)),
) -> Option<(Point, Edges<Length>)> {
    let BarSpans::Clustered = spans else {
        return None;
    };
    let span = direction.values(plot);
    let from = axis.along(span, axis.crossing)?;
    let to = axis.along(span, value)?;
    let (low, high) = (from.min(to), from.max(to));
    Some(match direction {
        BarDirection::Up => (
            Point {
                x: start + half,
                y: to,
            },
            Edges {
                left: first,
                top: low,
                right: last,
                bottom: high,
            },
        ),
        BarDirection::Right => (
            Point {
                x: to,
                y: start - half,
            },
            Edges {
                left: low,
                top: first,
                right: high,
                bottom: last,
            },
        ),
    })
}

/// Places one bar's data label at `position` (`Default` resolves to `OutsideEnd` for clustered
/// bars and `Center` for stacked/100%-stacked bars).
fn bar_data_label_place(
    (axis, direction, plot, frame): (&ValueAxis, BarDirection, Edges<Length>, Edges<Length>),
    bar_run: (Length, Length),
    (spans, series, category, value): (&BarSpans, i64, i64, Decimal),
    (position, turn, width, line_count): (DataLabelPosition, DataLabelTurn, Length, i64),
    box_look: (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (from, to, resolved) = match spans {
        BarSpans::Clustered => (
            axis.crossing,
            value,
            if position == DataLabelPosition::Default {
                DataLabelPosition::OutsideEnd
            } else {
                position
            },
        ),
        BarSpans::Stacked(segments) => {
            let (from, to) = segments.get(series, category)?;
            (
                from,
                to,
                if position == DataLabelPosition::Default {
                    DataLabelPosition::Center
                } else {
                    position
                },
            )
        }
    };
    let span = direction.values(plot);
    let from_px = axis.along(span, from)?;
    let to_px = axis.along(span, to)?;
    let beyond = to >= from;
    let place = match resolved {
        DataLabelPosition::OutsideEnd => data_label_place(
            direction,
            bar_run,
            (to_px, beyond, frame),
            (width, line_count, turn),
            box_look,
        )?,
        DataLabelPosition::InsideEnd => data_label_place(
            direction,
            bar_run,
            (to_px, !beyond, frame),
            (width, line_count, turn),
            box_look,
        )?,
        DataLabelPosition::InsideBase => data_label_place(
            direction,
            bar_run,
            (from_px, beyond, frame),
            (width, line_count, turn),
            box_look,
        )?,
        DataLabelPosition::Center => {
            let value_mid = from_px + (to_px - from_px).div_toward_zero(2);
            centered_data_label_place(
                direction,
                bar_run,
                value_mid,
                (width, line_count, turn),
                box_look,
            )?
        }
        _ => return None,
    };
    Some(place)
}

/// Where the text of a stacked bar segment's centered data label (`ctr` or default) starts and
/// where its baseline lies: the text box of `insets` around `width` and `lines.single_line` is
/// centered horizontally and vertically on the segment's midpoint.
pub(super) fn centered_data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    value_mid: Length,
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    box_look: (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let mid = match direction {
        BarDirection::Up => (start + half, value_mid),
        BarDirection::Right => (value_mid, start - half),
    };
    centered_label_place(mid, (width, line_count, turn), box_look)
}

/// Where the text of a bar's data label starts and where its baseline lies, for a bar that
/// runs in the direction `direction`, starts at `start` along the run and is twice `half`
/// thick, and that ends at `end` on the value axis, at or beyond the axis' crossing when
/// `beyond`: for a text `width` wide in a text box with the insets `insets` and of a face with
/// the lines `lines`.
///
/// For upright bars that run up, the box is centered on the bar. Above a bar at or above the
/// axis' crossing, the baseline lies [`CHART_DATA_LABEL_GAP`], the box's top inset and the face's
/// win descent above the bar's end; below a bar under it, the gap, the box's top inset and the
/// ascent of the face's single line below the bar's end. The bottom inset does not move an upright
/// label.
///
/// For quarter-turned (`Upward` / `Downward`) bars, the box swaps its screen width and height so
/// the text box stands [`CHART_DATA_LABEL_GAP`] outside the bar end, centered across the bar and
/// clamped inside `frame`.
pub(super) fn data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    (end, beyond, frame): (Length, bool, Edges<Length>),
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    if turn != DataLabelTurn::None {
        return turned_bar_data_label_place(
            direction,
            (start, half),
            (end, beyond, frame),
            (width, line_count, turn),
            (insets, lines),
        );
    }
    let place = match direction {
        BarDirection::Up => {
            let room = insets.left + width + insets.right;
            let x = start + half - room.div_toward_zero(2) + insets.left;
            let extra = lines.single_line.checked_mul(line_count - 1)?;
            let baseline = if beyond {
                end - CHART_DATA_LABEL_GAP - insets.top - (lines.line - lines.top) - extra
            } else {
                end + CHART_DATA_LABEL_GAP + insets.top + lines.single_top
            };
            (x, baseline)
        }
        BarDirection::Right => {
            let x = if beyond {
                end + CHART_DATA_LABEL_GAP + insets.left
            } else {
                end - CHART_DATA_LABEL_GAP - insets.right - width
            };
            let room = insets.top + lines.single_line.checked_mul(line_count)? + insets.bottom;
            let middle = start - half;
            (
                x,
                middle - room.div_toward_zero(2) + insets.top + lines.single_top,
            )
        }
    };
    Some(place)
}

/// Places a quarter-turned (`Upward` / `Downward`) bar data label at [`CHART_DATA_LABEL_GAP`]
/// beyond `end`, centered across the bar and clamped within `frame`.
fn turned_bar_data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    (end, beyond, frame): (Length, bool, Edges<Length>),
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let (raw_left, raw_top) = match direction {
        BarDirection::Up => {
            let box_left = start + half - box_w.div_toward_zero(2);
            let box_top = if beyond {
                end - CHART_DATA_LABEL_GAP - box_h
            } else {
                end + CHART_DATA_LABEL_GAP
            };
            (box_left, box_top)
        }
        BarDirection::Right => {
            let box_left = if beyond {
                end + CHART_DATA_LABEL_GAP
            } else {
                end - CHART_DATA_LABEL_GAP - box_w
            };
            let box_top = (start - half) - box_h.div_toward_zero(2);
            (box_left, box_top)
        }
    };
    let top_left = (
        raw_left.clamp(frame.left, (frame.right - box_w).max(frame.left)),
        raw_top.clamp(frame.top, (frame.bottom - box_h).max(frame.top)),
    );
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (width, insets, lines),
        turn,
    ))
}

/// The legend key that a data label shows left of its text (`c:showLegendKey`): a square of the
/// legend key's side, [`CHART_LEGEND_KEY`] of the label's win line, with a lead of half the side
/// and [`CHART_LABEL_KEY_LEAD`] left of it and a gap of half the side and
/// [`CHART_LABEL_KEY_GAP`] between it and the text. The label's line of lead, key, gap and text
/// stands where the label of the text alone stands, and the key's middle lies half the win line
/// below the top of the label's first line. A label without a key has an empty key, of no width
/// and no paint.
#[derive(Clone, Copy)]
pub(super) struct LabelKey<'a> {
    /// The key's side.
    side: Length,
    /// The room left of the key.
    lead: Length,
    /// The room between the key and the text.
    gap: Length,
    /// What paints the key.
    fill: KeyFill<'a>,
}

impl<'a> LabelKey<'a> {
    /// The key of a label that shows none.
    const EMPTY: Self = Self {
        side: Length::ZERO,
        lead: Length::ZERO,
        gap: Length::ZERO,
        fill: KeyFill::None,
    };

    /// The key that the data label `labels` of the lines `lines` shows, painted by `fill`: the
    /// empty key when the label shows no legend key, and `None` when it shows one without a
    /// paint.
    pub(super) fn shown(
        labels: &DataLabelText,
        fill: Option<KeyFill<'a>>,
        lines: LabelLines,
    ) -> Option<Self> {
        if !labels.parts.legend_key.is_shown() {
            return Some(Self::EMPTY);
        }
        let side = lines.of_line(CHART_LEGEND_KEY)?;
        let half = side.div_toward_zero(2);
        Some(Self {
            side,
            lead: half + CHART_LABEL_KEY_LEAD,
            gap: half + CHART_LABEL_KEY_GAP,
            fill: fill?,
        })
    }

    /// The width that the key adds to its label's line: the lead, the side and the gap.
    pub(super) fn width(self) -> Length {
        self.lead + self.side + self.gap
    }

    /// Appends the key, painted against the theme of `looks` as the target paints a color, of a
    /// label whose line starts at `left` and whose first baseline lies at `baseline`, in a face of
    /// the lines `lines`; a key without a paint appends nothing.
    fn push(
        self,
        items: &mut Vec<Item>,
        (left, baseline): (Length, Length),
        (lines, looks): (LabelLines, (&ShapeTheme, &Quirks)),
    ) -> Option<()> {
        if matches!(self.fill, KeyFill::None) {
            return Some(());
        }
        let middle = baseline - lines.single_top + lines.line.div_toward_zero(2);
        let top = middle - self.side.div_toward_zero(2);
        items.push(filled_key_item(
            self.fill,
            (left + self.lead, top),
            (self.side, self.side),
            looks,
        )?);
        Some(())
    }
}

/// One contiguous glyph run inside a [`ChartText`] shaped in a single font face.
pub(super) struct ChartTextRun {
    /// The face's font.
    pub(super) font: FontId,
    /// The size that the run is drawn at, on the device.
    pub(super) size: Length,
    /// Each glyph and the characters it draws: its own, and those of the parts of a ligature
    /// after it.
    pub(super) glyphs: Vec<(u32, String)>,
    /// Each glyph's advance at the size in the markup, with the blanks of a label format after
    /// it.
    pub(super) advances: Vec<Length>,
}

/// The top and the descent of a line of chart text that takes them from the faces that draw
/// its glyphs: the largest line top ([`crate::text::Face::line_top`]) and the largest win
/// descent of those faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextHeights {
    /// The part of the line above the baseline.
    pub(super) top: Length,
    /// The part of the line below the baseline.
    pub(super) descent: Length,
}

impl TextHeights {
    /// The heights of one face at its size.
    fn of(face: &crate::text::Face) -> Self {
        Self {
            top: face.line_top(),
            descent: face.win_descent(),
        }
    }

    /// The larger top and the larger descent of these heights and `other`.
    fn joined(self, other: Option<Self>) -> Self {
        other.map_or(self, |other| Self {
            top: self.top.max(other.top),
            descent: self.descent.max(other.descent),
        })
    }

    /// The line of these heights with the line `lines` of the run's face: the larger of the two
    /// tops and the larger of the two descents, as a top and a line.
    pub(super) fn with_lines(self, (top, line): (Length, Length)) -> (Length, Length) {
        let joined = self.joined(Some(Self {
            top,
            descent: line - top,
        }));
        (joined.top, joined.top + joined.descent)
    }
}

/// A chart text shaped in one or more font faces ([`Layout::chart_text`]).
pub(super) struct ChartText {
    /// Contiguous face runs in visual order (one run for single-face text).
    pub(super) runs: Vec<ChartTextRun>,
    /// The blank before the first glyph: the blanks of a label format before its text.
    pub(super) lead: Length,
    /// The blank after the last glyph: the blanks of a label format after its text, which a
    /// value label's room counts and a data label's width does not.
    pub(super) trail: Length,
    /// The heights of a text that holds Arabic or Hebrew letters, from the faces that draw it,
    /// or `None` for a text on the lines of its run's face.
    pub(super) heights: Option<TextHeights>,
}

impl ChartText {
    /// The blank before the first glyph and the sum of the advances: the width by which a
    /// data label is placed, without its trail.
    pub(super) fn width(&self) -> Length {
        self.lead
            + self
                .runs
                .iter()
                .flat_map(|run| run.advances.iter().copied())
                .sum()
    }

    /// The width and the blank after the last glyph: the room by which a value label of an axis
    /// is placed.
    pub(super) fn room(&self) -> Length {
        self.width() + self.trail
    }

    /// The text without its glyphs and blanks: no width and nothing to draw.
    pub(super) fn without_glyphs(mut self) -> Self {
        self.runs.clear();
        self.lead = Length::ZERO;
        self.trail = Length::ZERO;
        self
    }

    /// Whether the text has no glyphs.
    pub(super) fn is_empty(&self) -> bool {
        self.runs.iter().all(|run| run.glyphs.is_empty())
    }

    /// Concatenated plain characters across all runs (used by unit tests).
    #[cfg(test)]
    pub(super) fn plain_text(&self) -> String {
        self.runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|(_, s)| s.as_str()))
            .collect()
    }

    /// The text with its runs, and the glyphs of each run, in the reverse order: a piece of text
    /// from right to left, measured in the order of its text, as it is drawn.
    fn reverse(&mut self) {
        self.runs.reverse();
        for run in &mut self.runs {
            run.glyphs.reverse();
            run.advances.reverse();
        }
    }

    /// The text with a blank `width` wide after its last glyph.
    fn with_blank_after(mut self, width: Length) -> Self {
        match self.runs.last_mut().and_then(|run| run.advances.last_mut()) {
            Some(last) => *last += width,
            None => self.lead += width,
        }
        self
    }

    /// The text followed by `next`, with `next`'s blank before it, merging adjacent runs that
    /// share the same font and size.
    fn joined(self, next: Self) -> Self {
        let heights = match (self.heights, next.heights) {
            (Some(one), other) => Some(one.joined(other)),
            (None, other) => other,
        };
        let mut joined = self.with_blank_after(next.lead);
        joined.heights = heights;
        for run in next.runs {
            if let Some(last) = joined
                .runs
                .last_mut()
                .filter(|r| (r.font, r.size) == (run.font, run.size))
            {
                last.glyphs.extend(run.glyphs);
                last.advances.extend(run.advances);
            } else {
                joined.runs.push(run);
            }
        }
        joined
    }

    /// Appends one [`Item::Glyphs`] per contiguous face run of the text starting at `x` (plus
    /// `self.lead`) on `baseline` in `color`.
    pub(super) fn push_items(
        self,
        mut x: Length,
        baseline: Length,
        color: Rgb,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        x += self.lead;
        for run in self.runs {
            let mut shown = String::new();
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for ((id, text), advance) in run.glyphs.into_iter().zip(run.advances) {
                let text_start = u32::try_from(shown.len()).ok()?;
                shown.push_str(&text);
                glyphs.push(Glyph {
                    id,
                    x,
                    y: baseline,
                    text_start,
                    text_end: u32::try_from(shown.len()).ok()?,
                });
                x += advance;
            }
            items.push(Item::Glyphs(GlyphRun {
                font: run.font,
                size: run.size,
                color,
                text: shown,
                glyphs,
                outline: None,
                filled: true,
                effect: false,
                turn: None,
            }));
        }
        Some(())
    }

    /// Returns the glyph run item(s) of the text at `x`, on `baseline`, in `color`.
    pub(super) fn into_items(self, x: Length, baseline: Length, color: Rgb) -> Option<Vec<Item>> {
        let mut items = Vec::with_capacity(self.runs.len());
        self.push_items(x, baseline, color, &mut items)?;
        Some(items)
    }
}

/// The face that Word draws the complex script text of a chart in when no face is found for it:
/// the face of the titles whose run names a language written from left to right.
const CHART_MISSING_COMPLEX: &str = "Arial";

/// The complex script face of a piece of chart text of `script` whose properties name `named`
/// for complex script text (`a:cs`) and whose run names the language `lang`, if any. A named
/// family is that family. The theme's complex script face (`+mn-cs` or `+mj-cs`), or no name,
/// stands for the theme's face for the script of the run's language, or of the letters when
/// the run names no language, by the theme's rules for complex script faces; a language
/// written from left to right, or a script for which the theme has no face, gives
/// [`CHART_MISSING_COMPLEX`].
pub(super) fn complex_face(
    theme: &Theme,
    named: Option<&FontRef>,
    lang: Option<&str>,
    script: LetterScript,
) -> String {
    let slot = match named {
        Some(FontRef::Name(name)) => return name.clone(),
        Some(slot @ (FontRef::MinorBidi | FontRef::MajorBidi)) => slot,
        Some(other) => {
            return theme
                .family(other)
                .unwrap_or(CHART_MISSING_COMPLEX)
                .to_owned();
        }
        None => &FontRef::MinorBidi,
    };
    let script = lang
        .and_then(ThemeBidiScript::of)
        .or_else(|| script.theme_script());
    match script {
        Some(complex @ ThemeBidiScript::Complex(..)) => theme.bidi_family(slot, Some(complex)),
        _ => None,
    }
    .unwrap_or(CHART_MISSING_COMPLEX)
    .to_owned()
}

/// The run properties of the data labels `labels`: their font at their size, bold and italic as
/// their text says.
pub(super) fn data_label_props(labels: &DataLabelText) -> RunProps {
    RunProps {
        font_ascii: Some(labels.font.clone()),
        font_hansi: Some(labels.font.clone()),
        size: Some(labels.size),
        bold: labels.bold.then_some(true),
        italic: labels.italic.then_some(true),
        ..RunProps::default()
    }
}
