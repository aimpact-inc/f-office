//! The lines that a line draws of its own: a note separator's rule, a horizontal rule, the bars
//! of fractions and radicals, a check box, and a tab's fill, underline and line through.

use f_office_paint::{FillRule, Item, PathCommand, PathItem, Point, Rect, Rgb};
use f_office_units::{Length, div_round_i128, saturated};

use crate::body::{HorizontalRule, InlineDrawing};
use crate::layout::floating::Size;

use super::waves;
use crate::grid::{Device, LineRounding, Rounding};
use crate::layout::measure::bar_edges;
use crate::layout::{Layout, decisions};
use crate::lines::{Piece, VinculumOf};
use crate::params;
use crate::props::{Strike, Underline};
use crate::text::{Face, FaceIndex};

impl Layout<'_> {
    /// Draws the horizontal rule `rule`, the shape of `drawing`, in its room from `x`: from its
    /// place in the room ([`InlineDrawing::left`]) at its width, with its bottom
    /// `HORIZONTAL_RULE_MARGIN` above `bottom`, the bottom of its line's room, each in whole
    /// dots, and its top its height above that, in whole dots. Each edge goes to the nearest
    /// twip. A standard rule then paints its engraved edge inside its box, its height in whole
    /// dots high. No cell clip cuts a rule in a table cell: it keeps its place among the items,
    /// as a floating drawing behind the text does.
    pub(super) fn horizontal_rule(
        &mut self,
        drawing: &InlineDrawing,
        rule: HorizontalRule,
        x: Length,
        bottom: Length,
    ) {
        let device = self.device;
        let bottom = device.snap(bottom) - device.snap(params::HORIZONTAL_RULE_MARGIN);
        let height = device.snap(rule.height);
        let twip = |length: Length| length.nearest_whole(Length::UNITS_PER_TWIP);
        let left = twip(x + drawing.left);
        let right = twip(x + drawing.left + drawing.shape.width);
        let (top, bottom) = (twip(bottom - height), twip(bottom));
        let size = Size::new(right - left, bottom - top);
        let mut items = self.draw_sized((&drawing.shape, size), left, top);
        if rule.engraved {
            items.extend(engraved_edge((left, right), (bottom - height, bottom)));
        }
        self.items.push_drawing(items, false);
    }

    /// Draws a piece that paints lines of its own: a note separator's rule, a fraction's bar, a
    /// radical's or a bar structure's bar, or a check box.
    pub(super) fn draw_lines_of(&mut self, piece: Piece, x: Length, baseline: Length) {
        match piece {
            Piece::Rule { face, width } => self.rule(face, (x, width), baseline),
            Piece::Bar { face, width } => self.fraction_bar(face, (x, width), baseline),
            Piece::Vinculum {
                face,
                width,
                top,
                thickness,
                of,
                ..
            } => self.vinculum((face, of), (x, width), (top, thickness), baseline),
            Piece::Diagonal {
                face,
                width,
                bottom,
                top,
                thickness,
                rising,
            } => self.diagonal(face, (x, width), (bottom, top, thickness, rising), baseline),
            Piece::CheckBox { face, .. } => self.check_box(face, x, baseline),
            _ => {}
        }
    }

    /// Draws the bar of a stacked fraction from `x` with its width. Its middle lies at the
    /// math axis above the fraction's own baseline and it has the math font's fraction rule
    /// thickness, both at the size of the fraction's face; its top and its bottom each lie on
    /// the nearest dot, and it is at least one dot thick, as every line of the text layout
    /// whose thickness comes from a font is. The fraction's baseline is the line's, raised or
    /// lowered as its face's glyphs are, so the bar of a fraction inside a part or a script
    /// stands on that part.
    fn fraction_bar(&mut self, face: FaceIndex, (x, width): (Length, Length), baseline: Length) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let (top, bottom) = bar_edges(&self.device, face.size);
        let own = baseline - self.device.shift_dots(face.rise);
        self.items.push(Item::Rect(Rect {
            x,
            y: own - top,
            width,
            // The edges lie on dots, so only the floor can change the thickness. Where it acts,
            // its dot lies below the top edge and ends one dot below the bottom edge, from
            // which the denominator keeps its gap minimum (`gap_minimums::keep`).
            height: self
                .device
                .line_thickness(top - bottom, LineRounding::Nearest),
            color: face.color,
        }));
    }

    /// Draws the bar of a radical or of a bar structure, or a line of a border box, from `x`
    /// with its width: its top lies `top` above the baseline of its face, and it is
    /// `thickness` thick in whole dots as the structure `of` and the target say
    /// (`decisions::vinculum_rounding`), and at least one dot.
    fn vinculum(
        &mut self,
        (face, of): (FaceIndex, VinculumOf),
        (x, width): (Length, Length),
        (top, thickness): (Length, Length),
        baseline: Length,
    ) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let own = baseline - self.device.shift_dots(face.rise);
        self.items.push(Item::Rect(Rect {
            x,
            y: own - top,
            width,
            height: self.device.line_thickness(
                thickness,
                decisions::vinculum_rounding(&self.context.quirks, of),
            ),
            color: face.color,
        }));
    }

    /// Draws a diagonal strike across a border box (`strikeBLTR` or `strikeTLBR`) as a filled
    /// stroke of `thickness` between opposite corners of the box.
    fn diagonal(
        &mut self,
        face: FaceIndex,
        (x, width): (Length, Length),
        (bottom, top, thickness, rising): (Length, Length, Length, bool),
        baseline: Length,
    ) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let own = baseline - self.device.shift_dots(face.rise);
        let thick = self.device.line_thickness(thickness, LineRounding::Nearest);
        let (y0, y1) = if rising {
            (own - bottom, own - top)
        } else {
            (own - top, own - bottom)
        };
        let (x0, x1) = (x, x + width);
        let dx = i128::from((x1 - x0).units());
        let dy = i128::from((y1 - y0).units());
        let len = i128::try_from((dx * dx + dy * dy).unsigned_abs().isqrt()).unwrap_or(0);
        if len <= 0 {
            return;
        }
        let half = i128::from(thick.div_toward_zero(2).units());
        let scale = |v: i128| {
            let num = v * half;
            let rounded = if num >= 0 {
                (num + len / 2) / len
            } else {
                (num - len / 2) / len
            };
            Length::from_units(i64::try_from(rounded).unwrap_or(0))
        };
        let (nx, ny) = (scale(-dy), scale(dx));
        let pt = |px, py| Point { x: px, y: py };
        self.items.push(Item::Path(PathItem {
            commands: vec![
                PathCommand::MoveTo(pt(x0 + nx, y0 + ny)),
                PathCommand::LineTo(pt(x1 + nx, y1 + ny)),
                PathCommand::LineTo(pt(x1 - nx, y1 - ny)),
                PathCommand::LineTo(pt(x0 - nx, y0 - ny)),
                PathCommand::Close,
            ],
            color: face.color,
            fill_rule: FillRule::NonZero,
        }));
    }

    /// Draws the rule of a note separator from `x` with its width, at the strikeout position
    /// and with the strikeout thickness of its face, at least one dot thick.
    fn rule(&mut self, face: FaceIndex, (x, width): (Length, Length), baseline: Length) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let top = baseline - face.scale(i64::from(face.metrics.strikeout_position));
        let thickness = face.scale(i64::from(face.metrics.strikeout_thickness));
        self.items.push(Item::Rect(Rect {
            x,
            y: self.device.snap(top),
            width,
            height: self.device.line_thickness(thickness, LineRounding::Nearest),
            color: face.color,
        }));
    }

    /// Draws the square of a check box form field. Its cell is as wide and as high as the
    /// single line of its face, from the top of that line above the baseline, with the cell's
    /// height in whole device units. Its strokes are `params::CHECK_BOX_STROKE` wide, to the
    /// nearest device dot. Its side between the middles of the strokes is the cell less three
    /// strokes, and one dot less on a target with `CheckBoxSide::ThreeStrokesAndDot`, and the
    /// square stands in the middle of the cell, with the middles of its strokes on whole device
    /// dots.
    fn check_box(&mut self, face: FaceIndex, x: Length, baseline: Length) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let stroke = self.device.snap(params::CHECK_BOX_STROKE);
        let cell = self.device.snap(face.line_height());
        // The side between the middles of the strokes: the outer edge lies one stroke inside
        // the cell on each side, and each middle half a stroke inside the outer edge.
        let three_strokes = cell - stroke * 2 - stroke;
        let side =
            decisions::check_box_side(&self.context.quirks, three_strokes, self.device.dots(1));
        // Half the room beside the side, in whole dots: the room is three strokes, so it is
        // never negative.
        let margin = self.device.floor((cell - side).div_toward_zero(2));
        let left = self.device.snap(x) + margin;
        let top = self.device.snap(baseline - face.ascent()) + margin;
        let half = stroke.div_toward_zero(2);
        let bars = [
            (left - half, top - half, side + stroke, stroke),
            (left - half, top + side - half, side + stroke, stroke),
            (left - half, top + half, stroke, side - stroke),
            (left + side - half, top + half, stroke, side - stroke),
        ];
        for (x, y, width, height) in bars {
            self.items.push(Item::Rect(Rect {
                x,
                y,
                width,
                height,
                color: face.color,
            }));
        }
    }

    /// Records the fill and underline and draws the line through of a tab's own run across the
    /// tab's width, also at the end of a line.
    pub(super) fn tab_marks(
        &mut self,
        index: FaceIndex,
        (x, width): (Length, Length),
        (baseline, band): (Length, Option<(Length, Length)>),
        marks: &mut LineMarks,
    ) {
        let Some(face) = self.shaper.faces().get(index).copied() else {
            marks.break_all();
            return;
        };
        if width <= Length::ZERO {
            return;
        }
        let span = (x, x + width);
        let fill_band = band.unwrap_or((baseline - face.ascent(), baseline + face.descent()));
        marks.push_background(face.background, span, fill_band);
        // A tab has no word under it, so an underline of words leaves it out and breaks spans.
        if matches!(face.lines.under, Underline::None | Underline::Words) {
            marks.break_underline();
        } else {
            let band = self.underline_band(index, &face);
            marks.push_underline(UnderlineSeg {
                kind: face.lines.under,
                color: face.underline_color(),
                span,
                baseline,
                band,
                rise: self.device.shift_dots(face.rise),
            });
        }
        let strikes = strike_lines(&self.device, &face, span, baseline);
        self.items.extend(strikes.into_iter().map(Item::Rect));
    }
}

/// What an underline is drawn from, in whole dots: its single line, or its waves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UnderlineBand {
    /// The top of the line or the crests of the upper wave above the baseline, below 0 under it.
    pub(super) above: Length,
    /// How thick the line is, or how far the crests of a wave are from its troughs.
    pub(super) thickness: Length,
    /// The room between the troughs of the upper of two waves and the crests of the lower one;
    /// 0 for one line.
    pub(super) apart: Length,
}

/// One segment of an underline span collected in visual order across a line's runs, tabs, and
/// inline objects.
#[derive(Clone, Copy)]
pub(super) struct UnderlineSeg {
    pub(super) kind: Underline,
    pub(super) color: Rgb,
    pub(super) span: (Length, Length),
    pub(super) baseline: Length,
    pub(super) band: UnderlineBand,
    /// Device-snapped upward baseline shift (`device.shift_dots(face.rise)`): positive for
    /// superscript/raised text, negative for subscript/lowered text, zero on the line baseline.
    pub(super) rise: Length,
}

#[derive(Clone, Copy)]
enum UnderlineItem {
    Seg(UnderlineSeg),
    Break,
}

#[derive(Clone, Copy)]
struct BgSpan {
    span: (Length, Length),
    band: (Length, Length),
    color: Rgb,
}

#[derive(Clone, Copy)]
enum BackgroundItem {
    Span(BgSpan),
    Break,
}

/// One segment of a contiguous inline character border span on a visual line.
#[derive(Clone, Copy)]
pub(super) struct RunBorderSeg {
    pub(super) id: crate::text::RunBorderIndex,
    pub(super) border: crate::props::Border,
    pub(super) span: (Length, Length),
    pub(super) top: Length,
    pub(super) bottom: Length,
    pub(super) clamp: Option<(Length, Length)>,
}

#[derive(Clone, Copy)]
enum RunBorderItem {
    Seg(RunBorderSeg),
    Break,
}

/// A merged closed outer box `(left, top, right, bottom)` for an inline character border span.
#[derive(Clone, Copy)]
pub(super) struct RunBorderBox {
    pub(super) border: crate::props::Border,
    pub(super) bounds: (Length, Length, Length, Length),
}

/// Deferred line-level run backgrounds, underlines, and inline character borders collected while
/// emitting a line.
///
/// Run highlights (`w:highlight`) and run shading (`w:rPr/w:shd`) paint across the line's unified
/// vertical band before all glyphs and inline objects on the line; contiguous same-color runs
/// merge into a single rectangle. Underlines unify across contiguous non-lowered (`rise >= 0`)
/// runs, tabs, and inline objects of the same underline style and baseline (and across contiguous
/// lowered segments sharing the same negative `rise`): within each group, only segments at the
/// group's lowest rise contribute to the width-weighted average `(above, thickness)`, placed at
/// `baseline - min_rise`, splitting lines only where the underline color changes. Contiguous
/// runs sharing the same resolved character border (`w:rPr/w:bdr`) merge into a single closed box
/// painted over backgrounds and text.
#[derive(Default)]
pub(super) struct LineMarks {
    bg_fills: Option<crate::layout::page_items::FillsEntry>,
    backgrounds: Vec<BackgroundItem>,
    underlines: Vec<UnderlineItem>,
    run_borders: Vec<RunBorderItem>,
}

impl LineMarks {
    pub(super) fn open(items: &mut crate::layout::page_items::PageItems, has_bg: bool) -> Self {
        Self {
            bg_fills: has_bg.then(|| items.open_fills()),
            backgrounds: Vec::new(),
            underlines: Vec::new(),
            run_borders: Vec::new(),
        }
    }

    /// Puts the line's backgrounds and underlines among the `items`, its waves cut to the places
    /// `seen` across, and gives the boxes of its run borders.
    pub(super) fn flush(
        &mut self,
        (device, seen): (&Device, (Length, Length)),
        items: &mut crate::layout::page_items::PageItems,
    ) -> Vec<RunBorderBox> {
        if let Some(entry) = self.bg_fills.take() {
            let bgs = self.take_backgrounds(device);
            items.put_fills(entry, bgs);
        }
        items.extend(self.take_underlines((device, seen)));
        self.take_run_borders(device)
    }
    pub(super) fn push_background(
        &mut self,
        color: Option<Rgb>,
        span: (Length, Length),
        band: (Length, Length),
    ) {
        if let Some(color) = color
            && span.1 > span.0
            && band.1 > band.0
        {
            self.backgrounds
                .push(BackgroundItem::Span(BgSpan { span, band, color }));
        } else {
            self.backgrounds.push(BackgroundItem::Break);
        }
    }

    pub(super) fn push_underline(&mut self, seg: UnderlineSeg) {
        if seg.span.1 > seg.span.0 {
            self.underlines.push(UnderlineItem::Seg(seg));
        }
    }

    pub(super) fn break_underline(&mut self) {
        self.underlines.push(UnderlineItem::Break);
    }

    pub(super) fn push_run_border(&mut self, seg: RunBorderSeg) {
        if seg.span.1 > seg.span.0 && !seg.border.is_none() {
            self.run_borders.push(RunBorderItem::Seg(seg));
        } else {
            self.run_borders.push(RunBorderItem::Break);
        }
    }

    pub(super) fn break_run_border(&mut self) {
        self.run_borders.push(RunBorderItem::Break);
    }

    pub(super) fn break_all(&mut self) {
        self.backgrounds.push(BackgroundItem::Break);
        self.underlines.push(UnderlineItem::Break);
        self.run_borders.push(RunBorderItem::Break);
    }

    /// Emits merged run-background rectangles snapped horizontally to the device grid.
    pub(super) fn take_backgrounds(&mut self, device: &Device) -> Vec<Item> {
        let mut rects = Vec::new();
        let mut current: Option<BgSpan> = None;
        for item in self.backgrounds.drain(..) {
            match item {
                BackgroundItem::Span(next) => match &mut current {
                    Some(cur) if cur.band == next.band && cur.color == next.color => {
                        cur.span.0 = cur.span.0.min(next.span.0);
                        cur.span.1 = cur.span.1.max(next.span.1);
                    }
                    _ => {
                        push_bg_rect(&mut rects, device, current.take());
                        current = Some(next);
                    }
                },
                BackgroundItem::Break => push_bg_rect(&mut rects, device, current.take()),
            }
        }
        push_bg_rect(&mut rects, device, current);
        rects
    }

    /// Emits the unified underlines for every contiguous same-style, same-baseline span.
    fn take_underlines(&mut self, on: (&Device, (Length, Length))) -> Vec<Item> {
        let mut drawn = Vec::new();
        let mut group: Vec<UnderlineSeg> = Vec::new();
        for item in self.underlines.drain(..) {
            match item {
                UnderlineItem::Seg(seg) => {
                    let joins = group.last().is_some_and(|prev| {
                        prev.kind == seg.kind
                            && prev.baseline == seg.baseline
                            && ((prev.rise >= Length::ZERO && seg.rise >= Length::ZERO)
                                || prev.rise == seg.rise)
                    });
                    if !joins && !group.is_empty() {
                        flush_underline_group(on, &group, &mut drawn);
                        group.clear();
                    }
                    group.push(seg);
                }
                UnderlineItem::Break => {
                    flush_underline_group(on, &group, &mut drawn);
                    group.clear();
                }
            }
        }
        flush_underline_group(on, &group, &mut drawn);
        drawn
    }

    /// Merges contiguous same-border segments into closed outer boxes.
    fn take_run_borders(&mut self, device: &Device) -> Vec<RunBorderBox> {
        let mut boxes = Vec::new();
        let mut current: Option<RunBorderSeg> = None;
        for item in self.run_borders.drain(..) {
            match item {
                RunBorderItem::Seg(next) => match &mut current {
                    Some(cur) if cur.id == next.id => {
                        cur.span.0 = cur.span.0.min(next.span.0);
                        cur.span.1 = cur.span.1.max(next.span.1);
                        cur.top = cur.top.min(next.top);
                        cur.bottom = cur.bottom.max(next.bottom);
                    }
                    _ => {
                        push_run_border_box(&mut boxes, device, current.take());
                        current = Some(next);
                    }
                },
                RunBorderItem::Break => push_run_border_box(&mut boxes, device, current.take()),
            }
        }
        push_run_border_box(&mut boxes, device, current);
        boxes
    }
}

fn push_run_border_box(
    out: &mut Vec<RunBorderBox>,
    device: &Device,
    pending: Option<RunBorderSeg>,
) {
    let Some(seg) = pending else {
        return;
    };
    let pad = crate::layout::paragraph::box_corners::run_border_pad(device, seg.border);
    let left = device.snap(seg.span.0) - pad;
    let right = device.snap(seg.span.1) + pad;
    let mut top = device.snap(seg.top) - pad;
    let mut bottom = device.snap(seg.bottom) + pad;
    if let Some((line_top, line_bottom)) = seg.clamp {
        top = top.max(line_top);
        bottom = bottom.min(line_bottom);
    }
    if right > left && bottom > top {
        out.push(RunBorderBox {
            border: seg.border,
            bounds: (left, top, right, bottom),
        });
    }
}

fn push_bg_rect(out: &mut Vec<Item>, device: &Device, pending: Option<BgSpan>) {
    let Some(BgSpan {
        span: (start, end),
        band: (top, bottom),
        color,
    }) = pending
    else {
        return;
    };
    let (left, right) = (device.snap(start), device.snap(end));
    if right > left && bottom > top {
        out.push(Item::Rect(Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            color,
        }));
    }
}

/// Computes the lowest rise and the width-weighted mean of each part of the bands of a
/// contiguous underline group, weighting only segments at the group's lowest rise (`min_rise`)
/// when any have positive width.
fn unified_band(
    device: &Device,
    (first, rest): (&UnderlineSeg, &[UnderlineSeg]),
) -> (Length, UnderlineBand) {
    if rest.is_empty() {
        return (first.rise, first.band);
    }
    let group = || std::iter::once(first).chain(rest);
    let min_rise = group()
        .filter(|s| s.span.1 > s.span.0)
        .map(|s| s.rise)
        .min()
        .unwrap_or(first.rise);
    let weighted = |part: fn(&UnderlineBand) -> Length| -> (i128, i128) {
        group()
            .filter(|seg| seg.rise == min_rise)
            .fold((0, 0), |(sum, widths), seg| {
                let width = i128::from((seg.span.1 - seg.span.0).units());
                let value = i128::from(part(&seg.band).units());
                (sum + width * value, widths + width)
            })
    };
    let mean = |part| {
        let (sum, widths) = weighted(part);
        Length::from_units(saturated(div_round_i128(sum, widths)))
    };
    if weighted(|band| band.above).1 <= 0 {
        return (min_rise, first.band);
    }
    let band = UnderlineBand {
        above: device.snap(mean(|band| band.above)),
        thickness: device.line_thickness(mean(|band| band.thickness), LineRounding::Nearest),
        apart: device.snap(mean(|band| band.apart)),
    };
    (min_rise, band)
}

/// Emits underlines for one contiguous same-style, same-baseline `group`, sharing one unified
/// band at `baseline - min_rise` across the whole group and merging contiguous
/// same-color sub-spans.
fn flush_underline_group(
    on: (&Device, (Length, Length)),
    group: &[UnderlineSeg],
    out: &mut Vec<Item>,
) {
    let Some((first, rest)) = group.split_first() else {
        return;
    };
    let (min_rise, band) = unified_band(on.0, (first, rest));
    let kind = first.kind;
    let baseline = first.baseline - min_rise;
    let mut color = first.color;
    let mut span = first.span;
    for seg in rest {
        if seg.color == color {
            span.0 = span.0.min(seg.span.0);
            span.1 = span.1.max(seg.span.1);
        } else {
            out.extend(underline_lines(on, (kind, color), band, span, baseline));
            color = seg.color;
            span = seg.span;
        }
    }
    out.extend(underline_lines(on, (kind, color), band, span, baseline));
}

impl Layout<'_> {
    /// What the underline of a run of `face`, the face `index`, is drawn from: its waves for a
    /// kind of wave ([`waves::wave_band`]), and the single underline for any other kind.
    pub(super) fn underline_band(&self, index: FaceIndex, face: &Face) -> UnderlineBand {
        let (above, thickness) = self.single_underline(index, face);
        let single = UnderlineBand {
            above,
            thickness,
            apart: Length::ZERO,
        };
        if !face.lines.under.is_wave() {
            return single;
        }
        waves::wave_band(
            &self.device,
            (face.lines.under, face.size, face.metrics.east_asian),
            single,
            || {
                let pels = u16::try_from(self.device.count(face.size, Rounding::HalfUp)).ok()?;
                let (_, descent) = self.shaper.whole_pixel_heights(index, pels)?;
                Some(descent)
            },
        )
    }

    /// The top above the baseline and the thickness, in whole dots, of the single underline of
    /// a run of `face`, the face `index`: from its `post` underline, or from its pixel depth
    /// below the baseline at the device's size where the target places an East Asian face's
    /// line so ([`decisions::single_underline`]).
    fn single_underline(&self, index: FaceIndex, face: &Face) -> (Length, Length) {
        let metrics = face.metrics;
        decisions::single_underline(
            &self.context.quirks,
            &self.device,
            (face.size, metrics.east_asian),
            || {
                font_line(
                    &self.device,
                    face,
                    (metrics.underline_position, metrics.underline_thickness),
                )
            },
            |pels| {
                self.shaper
                    .whole_pixel_heights(index, pels)
                    .map(|(_, descent)| descent)
            },
        )
    }
}

/// The items of an underline of `kind` and `color` over `span` on `baseline`, derived from its
/// `band` in whole dots ([`Layout::underline_band`]), its waves cut to the places `seen` across.
fn underline_lines(
    (device, seen): (&Device, (Length, Length)),
    (kind, color): (Underline, Rgb),
    band: UnderlineBand,
    span: (Length, Length),
    baseline: Length,
) -> Vec<Item> {
    if kind.is_wave() {
        let waves = waves::wave_line(device, (kind, color), band, (span, seen), baseline);
        return waves.into_iter().collect();
    }
    let line = (band.above, band.thickness);
    let single = span_rect(device, color, (span, baseline), line);
    let mut rects = Vec::new();
    // quirk: UnderlineForms (src/quirks.rs), which gives the kinds that reach here.
    match kind {
        Underline::None => {}
        Underline::Single | Underline::Words => rects.push(single),
        Underline::Double => {
            let (upper, lower) = double_lines(device, &single, baseline);
            rects.extend([upper, lower]);
        }
        Underline::Thick => rects.push(thick_line(device, &single, baseline)),
        kind => {
            let (pattern, heavy) = dashes(kind);
            let band = if heavy {
                thick_line(device, &single, baseline)
            } else {
                single
            };
            rects.extend(dashed(device, &band, span, pattern));
        }
    }
    rects.into_iter().map(Item::Rect).collect()
}

/// The strikethrough rectangles of a run of `face` over `span` on `baseline`.
pub(super) fn strike_lines(
    device: &Device,
    face: &Face,
    span: (Length, Length),
    baseline: Length,
) -> Vec<Rect> {
    if !face.lines.through.is_on() {
        return Vec::new();
    }
    let metrics = face.metrics;
    let place = font_line(
        device,
        face,
        (metrics.strikeout_position, metrics.strikeout_thickness),
    );
    let own = baseline - device.shift_dots(face.rise);
    let line = span_rect(device, face.color, (span, own), place);
    match face.lines.through {
        Strike::Double => vec![
            Rect {
                y: line.y - line.height,
                ..line
            },
            Rect {
                y: line.y + line.height,
                ..line
            },
        ],
        Strike::Single | Strike::None => vec![line],
    }
}

/// The two lines of a double underline, from the single underline `single` of the same run on
/// `baseline`, `p` below the baseline and `s` thick, in whole dots: each line `ceil(s / 2)`
/// thick, the upper one's top `ceil(p / 2)` below the baseline, and the lower one's bottom at
/// the single line's bottom, or lower where the lines would lie closer than the double's gap.
fn double_lines(device: &Device, single: &Rect, baseline: Length) -> (Rect, Rect) {
    let in_dots = |length: Length| device.count(length, Rounding::TowardZero);
    let below = in_dots(single.y - baseline);
    let thick = in_dots(single.height);
    let gap = in_dots(device.snap(params::UNDERLINE_DOUBLE_GAP));
    let (upper, each, bottom) = waves::double_box((below, thick), gap);
    let at = |dots: i64| baseline + device.dots(dots);
    (
        Rect {
            y: at(upper),
            height: device.dots(each),
            ..*single
        },
        Rect {
            y: at(bottom - each),
            height: device.dots(each),
            ..*single
        },
    )
}

/// The line of a thick underline: from the top of a double underline's upper line to the top
/// of its lower line.
fn thick_line(device: &Device, single: &Rect, baseline: Length) -> Rect {
    let (upper, lower) = double_lines(device, single, baseline);
    Rect {
        height: lower.y - upper.y,
        ..upper
    }
}

/// The row of dots and dashes of a dotted or dashed kind of underline, as lengths that are on
/// and off in turn from the run's start, and whether the kind is heavy, drawn in the band of a
/// thick underline.
const fn dashes(kind: Underline) -> (&'static [Length], bool) {
    match kind {
        Underline::DottedHeavy => (&params::UNDERLINE_DOTTED, true),
        Underline::Dash => (&params::UNDERLINE_DASH, false),
        Underline::DashedHeavy => (&params::UNDERLINE_DASH, true),
        Underline::DashLong => (&params::UNDERLINE_DASH_LONG, false),
        Underline::DashLongHeavy => (&params::UNDERLINE_DASH_LONG, true),
        Underline::DotDash => (&params::UNDERLINE_DOT_DASH, false),
        Underline::DashDotHeavy => (&params::UNDERLINE_DOT_DASH, true),
        Underline::DotDotDash => (&params::UNDERLINE_DOT_DOT_DASH, false),
        Underline::DashDotDotHeavy => (&params::UNDERLINE_DOT_DOT_DASH, true),
        // A dotted underline, and the kinds that draw no row.
        _ => (&params::UNDERLINE_DOTTED, false),
    }
}

/// The pieces of `band` that `pattern` draws over `span`: lengths on and off in turn from the
/// span's start, each end on the nearest dot, the last piece cut at the span's end.
fn dashed(device: &Device, band: &Rect, span: (Length, Length), pattern: &[Length]) -> Vec<Rect> {
    let mut rects = Vec::new();
    let end = device.snap(span.1);
    let mut at = device.snap(span.0);
    if pattern.iter().all(|&length| length <= Length::ZERO) {
        return rects;
    }
    for (index, &length) in pattern.iter().enumerate().cycle() {
        if at >= end {
            break;
        }
        let next = device.snap(at + length).min(end);
        if index % 2 == 0 && next > at {
            rects.push(Rect {
                x: at,
                width: next - at,
                ..*band
            });
        }
        at = next.max(at + device.dots(1));
    }
    rects
}

/// The top above the baseline and the thickness of a line whose top is `position` font units
/// of `face` above the baseline and which is `thickness` font units thick. Word puts its top
/// and its thickness on whole device dots, and a line is at least one device dot thick.
fn font_line(device: &Device, face: &Face, (position, thickness): (i16, i16)) -> (Length, Length) {
    (
        device.snap(face.scale(i64::from(position))),
        device.line_thickness(face.scale(i64::from(thickness)), LineRounding::Nearest),
    )
}

/// A line of `color` from `start` to `end` whose top lies `above` the baseline and which is
/// `thickness` thick, both in whole dots. Word puts the line's ends on the nearest device dots
/// of the page.
fn span_rect(
    device: &Device,
    color: Rgb,
    ((start, end), baseline): ((Length, Length), Length),
    (above, thickness): (Length, Length),
) -> Rect {
    let top = baseline - above;
    let (start, end) = (device.snap(start), device.snap(end));
    Rect {
        x: start,
        y: top,
        width: end - start,
        height: thickness,
        color,
    }
}

/// The engraved edge of a standard horizontal rule inside the box from `left` to `right` and
/// from `top` to `bottom`: sides `HORIZONTAL_RULE_EDGE` wide, dark along the top and the left,
/// light along the right and the bottom, the top over the corners at the top and the bottom
/// over the corners at the bottom, painted last.
fn engraved_edge(
    (left, right): (Length, Length),
    (top, bottom): (Length, Length),
) -> impl Iterator<Item = Item> {
    let edge = params::HORIZONTAL_RULE_EDGE;
    let [dark, light] = [
        params::HORIZONTAL_RULE_DARK_EDGE,
        params::HORIZONTAL_RULE_LIGHT_EDGE,
    ]
    .map(|[r, g, b]| Rgb { r, g, b });
    let across = right - left;
    let side = bottom - top - edge - edge;
    [
        (left, top, across, edge, dark),
        (left, top + edge, edge, side, dark),
        (right - edge, top + edge, edge, side, light),
        (left, bottom - edge, across, edge, light),
    ]
    .into_iter()
    .filter(|&(_, _, width, height, _)| width > Length::ZERO && height > Length::ZERO)
    .map(|(x, y, width, height, color)| {
        Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color,
        })
    })
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Rect, Rgb};
    use f_office_units::Length;

    use super::{dashed, double_lines, thick_line};
    use crate::grid::Device;
    use crate::params;
    use crate::props::{Strike, Underline};
    use crate::quirks::UnderlineForms;
    use crate::text::RunLines;

    /// A device of 600 dots per inch, whose dot is 0.12 pt.
    fn device() -> Device {
        Device::per_inch(600).unwrap()
    }

    /// A single underline from 0 to 72 pt, `below` dots below the baseline 0 and `thick` dots
    /// thick.
    fn single(below: i64, thick: i64) -> Rect {
        let dot = device().dots(1);
        Rect {
            x: Length::ZERO,
            y: dot * below,
            width: Length::from_points(72).unwrap(),
            height: dot * thick,
            color: Rgb::BLACK,
        }
    }

    /// The top and the thickness of a rectangle in dots.
    fn band(rect: &Rect) -> (i64, i64) {
        let dot = device().dots(1).units();
        (rect.y.units() / dot, rect.height.units() / dot)
    }

    #[test]
    fn puts_a_double_underline_in_a_box_from_half_the_single_lines_place() {
        // A single line 10 dots below the baseline and 6 thick: each line 3 thick, the upper
        // one at 5, and the lower one moved down to keep the gap of 8 dots.
        let (upper, lower) = double_lines(&device(), &single(10, 6), Length::ZERO);
        assert_eq!((band(&upper), band(&lower)), ((5, 3), (16, 3)));
        // 22 dots below and 10 thick: the lower line ends at the single line's bottom.
        let (upper, lower) = double_lines(&device(), &single(22, 10), Length::ZERO);
        assert_eq!((band(&upper), band(&lower)), ((11, 5), (27, 5)));
        // A thick line reaches from the upper line's top to the lower line's top.
        assert_eq!(
            band(&thick_line(&device(), &single(10, 6), Length::ZERO)),
            (5, 11)
        );
        assert_eq!(
            band(&thick_line(&device(), &single(22, 10), Length::ZERO)),
            (11, 16)
        );
        assert_eq!(
            device().snap(params::UNDERLINE_DOUBLE_GAP),
            device().dots(1) * 8
        );
    }

    #[test]
    fn draws_a_row_of_dots_from_the_runs_start_and_cuts_the_last_at_its_end() {
        let ten = Length::from_points(10).unwrap();
        let dots = dashed(
            &device(),
            &single(10, 6),
            (Length::ZERO, ten),
            &params::UNDERLINE_DOTTED,
        );
        let dot = device().dots(1).units();
        let pieces: Vec<(i64, i64)> = dots
            .iter()
            .map(|rect| (rect.x.units() / dot, (rect.x + rect.width).units() / dot))
            .collect();
        // 1.44 pt is 12 dots on and 12 off; 10 pt is 83 and a third dots, 83 on the device.
        assert_eq!(pieces, [(0, 12), (24, 36), (48, 60), (72, 83)]);
    }

    #[test]
    fn draws_every_kind_as_a_single_line_unless_the_target_draws_each_form() {
        let drawn = |lines, forms| {
            crate::text::ShaperSettings::base_with(|p| p.with_variant(forms))
                .run_lines(lines, false)
        };
        let lines = |kind, forms| drawn((Some(kind), Some(Strike::Double)), forms);
        let all_single = lines(Underline::DotDash, UnderlineForms::AllSingle);
        assert_eq!(
            (all_single.under, all_single.through),
            (Underline::Single, Strike::Single)
        );
        let by_kind = lines(Underline::DotDash, UnderlineForms::ByKind);
        assert_eq!(
            (by_kind.under, by_kind.through),
            (Underline::DotDash, Strike::Double)
        );
        // No line stays none.
        assert_eq!(
            drawn((None, Some(Strike::None)), UnderlineForms::ByKind),
            RunLines::default()
        );
    }
}
