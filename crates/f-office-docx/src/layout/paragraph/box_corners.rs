//! The lines of a paragraph's box where the target stacks the lines and gaps of each side out
//! from its inner edge in whole dots and joins the sides with the box's top and bottom lines at
//! its corners as the sides of a page border join (`BoxCorners::Nested`). The target draws each
//! corner with the top or the bottom line that turns it, piece by piece from the outer edge in,
//! and runs the side lines between the inner edges of the top and the bottom line.

use std::cmp::{Ordering, Reverse};

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::Length;

use crate::grid::{Device, LineRounding};
use crate::props::{Border, ParaProps};

use super::super::dashes::{Direction, drawn_line};
use super::super::decisions;
use super::super::page_items::FillsEntry;
use super::super::pages::{Join, Nest, corner_join, side_nest};
use super::{BoxLine, Layout};

/// One side of a paragraph's box as drawn, a side line or the top or the bottom line: its
/// border, the place of its left or top edge, its width, its lines as their offsets from that
/// edge, their thicknesses and their colors, and its nest.
struct Band {
    /// The side's border.
    border: Border,
    /// The place of the band's left or top edge.
    start: Length,
    /// The band's width across its lines.
    width: Length,
    /// The band's lines, from its left or top edge, as their offsets from it and their
    /// thicknesses.
    lines: Vec<(Length, Length)>,
    /// The color of each of [`Band::lines`].
    colors: Vec<Rgb>,
    /// The band's parts as the sides at its ends meet it.
    nest: Nest,
    /// Whether the band's outer edge is its left or top edge: the left side and the top line.
    outer_first: bool,
    /// For a top or bottom line whose corners the target draws as pieces, the line as the
    /// paragraph drew it.
    drawn: Option<Drawn>,
}

/// A top or bottom line of a paragraph's box as the paragraph drew it: the entry of the page
/// items that takes it again with its corner pieces, and the places of its rectangles there,
/// its lines from its outer edge in and the dashes of each line in the order of drawing.
struct Drawn {
    /// The entry that takes the line and its corner pieces.
    entry: FillsEntry,
    /// The places of the line's rectangles, from its outer edge in.
    places: Vec<usize>,
    /// Where the line runs between the sides' inner edges, its left and its right end.
    ends: (Length, Length),
}

impl Band {
    /// The place of the band's right or bottom edge.
    fn end(&self) -> Length {
        self.start + self.width
    }

    /// The edge of the band on the text's side.
    fn inner_edge(&self) -> Length {
        if self.outer_first {
            self.end()
        } else {
            self.start
        }
    }

    /// The line `depth` from the band's outer edge, if it has one.
    fn line_at(&self, depth: usize) -> Option<BandLine> {
        let index = if self.outer_first {
            depth
        } else {
            self.lines.len().checked_sub(depth + 1)?
        };
        self.line(index)
    }

    /// The line `index` of [`Band::lines`], if it has one.
    fn line(&self, index: usize) -> Option<BandLine> {
        let &(offset, thickness) = self.lines.get(index)?;
        let at = self.start + offset;
        let outer = if self.outer_first { at } else { at + thickness };
        Some(BandLine {
            index,
            at,
            thickness,
            outer,
        })
    }

    /// The color of the line `index` of [`Band::lines`].
    fn color(&self, index: usize) -> Rgb {
        self.colors.get(index).copied().unwrap_or(Rgb::BLACK)
    }
}

/// One line of a [`Band`].
#[derive(Clone, Copy, Debug)]
struct BandLine {
    /// Its index in [`Band::lines`].
    index: usize,
    /// Its place across the band, its top or its left edge.
    at: Length,
    /// Its thickness across the band.
    thickness: Length,
    /// Its edge on the band's outer side.
    outer: Length,
}

/// How the band `across`, the top or the bottom line, and the band `down`, a side, join at their
/// corner: as two sides of a page border join, crossed where one of them is not drawn, except
/// that two single lines that differ in width, style or dashes, and two 3-D lines of different
/// widths, meet with `across` over.
fn join(across: Option<&Band>, down: Option<&Band>) -> Join {
    let none = Nest::default();
    let joined = corner_join(
        (
            across.map(|band| band.border),
            across.map_or(&none, |band| &band.nest),
        ),
        (
            down.map(|band| band.border),
            down.map_or(&none, |band| &band.nest),
        ),
        true,
    );
    match (across, down) {
        (Some(across), Some(down))
            if joined == Join::Crossed
                && (!across.border.draws_like(&down.border)
                    || across.border.dash != down.border.dash
                    || across.border.shadow != down.border.shadow) =>
        {
            Join::AcrossOver
        }
        (Some(across), Some(down))
            if across.border.touches()
                && down.border.touches()
                && across.border.width != down.border.width =>
        {
            Join::AcrossOver
        }
        _ => joined,
    }
}

/// Whether the target draws the corners of `across`, the top or the bottom line, as pieces with
/// `across`, and runs the sides' lines from `across`'s inner edge: where `across` is drawn
/// again with its corners.
fn draws_corner(across: &Band) -> bool {
    across.drawn.is_some()
}

/// The pieces of the corner where the lines of `across`, the top or the bottom line, cross or
/// nest with those of the side `side`, in the order that the target draws them: for each line
/// from the outer edge in, first the side's line from the outer edge of `across`'s line of the
/// same depth to `across`'s inner edge, then `across`'s line from the outer edge of the side's
/// line of the same depth to the side's inner edge. Where they cross, these are the corner
/// square twice, in the side's color and then in `across`'s. A line without one of the same
/// depth on the other side covers the other side's whole band. The pieces take the colors of
/// [`piece_colors`], and each has the direction of its line.
fn depth_pieces(across: &Band, side: &Band) -> Vec<(Rect, Direction)> {
    let mut pieces = Vec::new();
    for depth in 0..across.lines.len().max(side.lines.len()) {
        let (across_line, side_line) = (across.line_at(depth), side.line_at(depth));
        let colors = piece_colors(across, side, (across_line, side_line));
        if let Some(line) = side_line {
            let from = across_line.map_or(across.start, |other| other.outer);
            let (top, bottom) = ordered(from, across.inner_edge(), across.end());
            let piece = Rect {
                x: line.at,
                y: top,
                width: line.thickness,
                height: bottom - top,
                color: colors.0,
            };
            pieces.push((piece, Direction::Down));
        }
        if let Some(line) = across_line {
            let from = side_line.map_or(side.start, |other| other.outer);
            let (left, right) = ordered(from, side.inner_edge(), side.end());
            let piece = Rect {
                x: left,
                y: line.at,
                width: right - left,
                height: line.thickness,
                color: colors.1,
            };
            pieces.push((piece, Direction::Across));
        }
    }
    pieces
}

/// The colors of the side's and `across`'s pieces of one depth of a corner where `across`, the
/// top or the bottom line, meets the side `side`, whose lines of that depth are `lines`, if
/// they have one. Where the two borders differ in color as
/// written, the automatic color differing from black, each piece takes its border's own color,
/// without the shades of a 3-D style. Where they have
/// one color and draw alike, each piece takes its line's color; where they have one color but
/// do not draw alike, such as two 3-D styles of opposite relief, the side's piece takes the color
/// of `across`'s line of the same depth.
fn piece_colors(
    across: &Band,
    side: &Band,
    (across_line, side_line): (Option<BandLine>, Option<BandLine>),
) -> (Rgb, Rgb) {
    let plain = (side.border.color.drawn(), across.border.color.drawn());
    if side.border.color != across.border.color {
        return plain;
    }
    let across_color = across_line.map_or(plain.1, |line| across.color(line.index));
    let side_color = match side_line {
        Some(line) if across_line.is_none() || across.border.draws_like(&side.border) => {
            side.color(line.index)
        }
        Some(_) => across_color,
        None => plain.0,
    };
    (side_color, across_color)
}

/// The ends of a piece that runs from `from` to `to`, the less first, or of the whole band that
/// ends at `end` where `from` is its start and so the piece would be empty.
fn ordered(from: Length, to: Length, end: Length) -> (Length, Length) {
    match from.cmp(&to) {
        Ordering::Less => (from, to),
        Ordering::Greater => (to, from),
        Ordering::Equal => (from, end),
    }
}

/// The join of `across`, the top or the bottom line, with the side `side` at their corner.
fn corner_of<'a>(across: &Band, side: Option<&'a Band>) -> Option<(Join, &'a Band)> {
    side.map(|side| (join(Some(across), Some(side)), side))
}

/// The pieces of `across`, the top or the bottom line, at its right corner, where it runs over
/// the side `side`: each of its lines across the side's band.
fn over_pieces(across: &Band, side: &Band) -> Vec<Rect> {
    (0..across.lines.len())
        .filter_map(|index| across.line(index))
        .map(|line| Rect {
            x: side.start,
            y: line.at,
            width: side.width,
            height: line.thickness,
            color: across.color(line.index),
        })
        .collect()
}

/// The black shadow rectangles below a shadowed bottom border `across` (and at its bottom-right
/// corner when it meets a right side `right`).
fn bottom_shadow_items(
    across: &Band,
    right: Option<&Band>,
    over_left: Option<Length>,
    ends: (Length, Length),
) -> Vec<Item> {
    if across.outer_first || !across.border.shadow {
        return Vec::new();
    }
    let start_x = over_left.unwrap_or(ends.0);
    let mut items = vec![Item::Rect(Rect {
        x: start_x,
        y: across.end(),
        width: ends.1 - start_x,
        height: across.width,
        color: Rgb::BLACK,
    })];
    if let Some(side) = right {
        if side.border.shadow {
            items.push(Item::Rect(Rect {
                x: side.end(),
                y: across.start,
                width: side.width,
                height: across.width + across.width,
                color: Rgb::BLACK,
            }));
            items.push(Item::Rect(Rect {
                x: side.start,
                y: across.end(),
                width: side.width + side.width,
                height: across.width,
                color: Rgb::BLACK,
            }));
        } else {
            items.push(Item::Rect(Rect {
                x: side.start,
                y: across.end(),
                width: side.width,
                height: across.width,
                color: Rgb::BLACK,
            }));
        }
    }
    items
}

impl Layout<'_> {
    /// Opens the entry of the page items before a top or bottom line of a paragraph's box,
    /// where the target joins the sides of a box as page borders join and draws the line again
    /// with the pieces of its corners at the paragraph's end ([`Layout::nested_side_lines`]).
    /// Gives the entry and the first place after it.
    pub(super) fn open_box_line(&mut self) -> Option<(FillsEntry, usize)> {
        let joins = decisions::nested_box_corners(&self.context.quirks);
        joins.then(|| {
            let entry = self.items.open_fills();
            (entry, self.items.len())
        })
    }

    /// The band of `border`, a side, the top or the bottom line of a paragraph's box, whose
    /// edge on the text's side is `inner`, before that edge (the left side and the top line)
    /// when `outer_first`: its lines and gaps, each rounded down to whole dots, at least one
    /// ([`Layout::drawn_parts`]), one after the other from that edge out.
    fn band(&self, border: Border, inner: Length, outer_first: bool) -> Band {
        let parts = self.drawn_parts(border);
        let width: Length = parts.iter().copied().sum();
        let lines: Vec<(Length, Length)> = parts
            .iter()
            .scan(Length::ZERO, |offset, size| {
                let at = *offset;
                *offset += *size;
                Some((at, *size))
            })
            .step_by(2)
            .collect();
        let nest = side_nest(Some(border), &lines, (width, outer_first));
        let start = if outer_first { inner - width } else { inner };
        Band {
            border,
            start,
            width,
            lines,
            colors: border.line_colors(),
            nest,
            outer_first,
            drawn: None,
        }
    }

    /// The band of `line`, the top line of a paragraph's box when `outer_first` and else its
    /// bottom line, which runs between `ends`: the line's rectangles as the paragraph drew them,
    /// a group of a line's dashes as the line's box ([`drawn_line`]), where the page items
    /// still hold them, each line once, and else the band of its border from its inner edge
    /// ([`Layout::band`]).
    fn line_band(&self, line: BoxLine, outer_first: bool, ends: (Length, Length)) -> Band {
        let drawn = line
            .drawn
            .filter(|drawn| self.items.holds_fills(drawn.entry));
        let rects: Vec<(usize, Rect)> = drawn.map_or_else(Vec::new, |drawn| {
            self.items
                .placed(drawn.places.0..drawn.places.1)
                .filter_map(|(at, item)| Some((at, drawn_line(item)?)))
                .collect()
        });
        let (Some(drawn), Some(start), Some(end)) = (
            drawn,
            rects.iter().map(|(_, rect)| rect.y).min(),
            rects.iter().map(|(_, rect)| rect.y + rect.height).max(),
        ) else {
            return self.band(line.border, line.inner, outer_first);
        };
        let mut sorted: Vec<&Rect> = rects.iter().map(|(_, rect)| rect).collect();
        sorted.sort_by_key(|rect| rect.y);
        sorted.dedup_by_key(|rect| (rect.y, rect.height));
        let lines: Vec<(Length, Length)> = sorted
            .iter()
            .map(|rect| (rect.y - start, rect.height))
            .collect();
        let width = end - start;
        let mut inward: Vec<&(usize, Rect)> = rects.iter().collect();
        if outer_first {
            inward.sort_by_key(|(_, rect)| rect.y);
        } else {
            inward.sort_by_key(|(_, rect)| Reverse(rect.y));
        }
        Band {
            border: line.border,
            start,
            width,
            nest: side_nest(Some(line.border), &lines, (width, outer_first)),
            lines,
            colors: sorted.iter().map(|rect| rect.color).collect(),
            outer_first,
            drawn: Some(Drawn {
                entry: drawn.entry,
                places: inward.iter().map(|(at, _)| *at).collect(),
                ends,
            }),
        }
    }

    /// Draws the side lines of a paragraph with `props` from `top` down to the paragraph's
    /// end, where the target stacks each side's lines and gaps out from its inner edge and
    /// joins the sides with `top_line`, the top line that the paragraph drew on the page, and
    /// `bottom_line`, its bottom line, as the sides of a page border join at their corners
    /// ([`super::super::pages::corner_join`]). As the target does, it first draws the top and
    /// the bottom line again with their corners ([`Layout::box_line`]), and then the side
    /// lines, each from the inner edge of the top line, or from `top` without one, to the inner
    /// edge of the bottom line, or to the paragraph's end without one; a side line runs through
    /// a corner that is not drawn as pieces ([`draws_corner`]), to the line's outer edge.
    pub(super) fn nested_side_lines(
        &mut self,
        (top, top_line): (Length, Option<BoxLine>),
        props: &ParaProps,
        bottom_line: Option<BoxLine>,
    ) {
        let Some(borders) = props.borders() else {
            return;
        };
        let (left, right) = self.border_edges(props);
        let sides = (
            borders.left.map(|border| self.band(border, left, true)),
            borders.right.map(|border| self.band(border, right, false)),
        );
        let lines = (
            top_line.map(|line| self.line_band(line, true, (left, right))),
            bottom_line.map(|line| self.line_band(line, false, (left, right))),
        );
        for across in [&lines.0, &lines.1].into_iter().flatten() {
            self.box_line(across, (sides.0.as_ref(), sides.1.as_ref()));
        }
        let span = (self.device.snap(top), self.device.snap(self.y));
        let inner = (
            top_line.map(|line| line.inner),
            bottom_line.map(|line| line.inner),
        );
        for side in [&sides.0, &sides.1].into_iter().flatten() {
            self.side_band(side, (lines.0.as_ref(), lines.1.as_ref()), span, inner);
        }
    }

    /// The pieces of the corner of `across` and `side` ([`depth_pieces`]), each whole, or as its
    /// waves where its line shows them: those of the side where the two lines are of one style.
    fn corner_pieces(&mut self, across: &Band, side: &Band) -> Vec<Item> {
        let waves = |band: &Band| band.border.dash.filter(|dash| !dash.breaks_line());
        let alike = waves(across) == waves(side);
        depth_pieces(across, side)
            .into_iter()
            .flat_map(|(piece, direction)| {
                let band = match direction {
                    Direction::Across => across,
                    Direction::Down => side,
                };
                let direction = if alike { Direction::Down } else { direction };
                self.border_piece(&piece, waves(band), direction)
            })
            .collect()
    }

    /// Draws `across`, the top or the bottom line of a paragraph's box as the paragraph drew
    /// it, again in its entry of the page items with the pieces of its corners where it meets
    /// the sides `left` and `right`, in the order that the target draws them: the left corner,
    /// the line's lines from its outer edge in, the right corner. Where the sides' lines cross
    /// or nest with its own, a corner
    /// is drawn piece by piece from the outer edge in ([`depth_pieces`]). Where the line runs
    /// over a side, it runs on over the left side as one rectangle with the line, and over the
    /// right side as a piece of its own ([`over_pieces`]); a dashed line is then dashed again
    /// from its new left end, and its piece over the right side from that piece's left end.
    fn box_line(&mut self, across: &Band, (left, right): (Option<&Band>, Option<&Band>)) {
        let Some(drawn) = &across.drawn else {
            return;
        };
        let right_band = right;
        let (left, right) = (corner_of(across, left), corner_of(across, right));
        let mut items: Vec<Item> = Vec::new();
        let over_left = match left {
            Some((Join::AcrossOver, side)) => Some(side.start),
            Some((_, side)) => {
                items.extend(self.corner_pieces(across, side));
                None
            }
            None => None,
        };
        let dash = across.border.dash;
        let taken: Vec<Item> = drawn
            .places
            .iter()
            .filter_map(|&at| self.items.take_out(at))
            .collect();
        match over_left {
            Some(x) if dash.is_some() => {
                for line in (0..across.lines.len()).filter_map(|index| across.line(index)) {
                    let rect = Rect {
                        x,
                        y: line.at,
                        width: drawn.ends.1 - x,
                        height: line.thickness,
                        color: across.color(line.index),
                    };
                    items.extend(self.border_piece(&rect, dash, Direction::Across));
                }
            }
            _ => items.extend(taken.into_iter().map(|item| match (item, over_left) {
                (Item::Rect(mut rect), Some(x)) => {
                    rect.width += rect.x - x;
                    rect.x = x;
                    Item::Rect(rect)
                }
                (item, _) => item,
            })),
        }
        match right {
            Some((Join::AcrossOver, side)) => {
                for piece in over_pieces(across, side) {
                    items.extend(self.border_piece(&piece, dash, Direction::Across));
                }
            }
            Some((_, side)) => items.extend(self.corner_pieces(across, side)),
            None => {}
        }
        items.extend(bottom_shadow_items(
            across, right_band, over_left, drawn.ends,
        ));
        self.items.put_fills(drawn.entry, items);
    }

    /// Draws the lines of the side `side` of a paragraph's box between the box's top and bottom
    /// lines `top` and `bottom`: from the inner edge of `top` where its corner is drawn as
    /// pieces ([`draws_corner`]), from its outer edge where the side runs through the corner,
    /// or from the first place of `span` without it, to the inner edge of `bottom`, its outer
    /// edge, or the last place of `span` alike, with its corner pieces at `inner`, the inner
    /// edges of the top and the bottom line ([`Layout::side_pieces`]).
    fn side_band(
        &mut self,
        side: &Band,
        (top, bottom): (Option<&Band>, Option<&Band>),
        (from, to): (Length, Length),
        inner: (Option<Length>, Option<Length>),
    ) {
        let from = top.map_or(from, |band| {
            if draws_corner(band) {
                band.end()
            } else {
                band.start
            }
        });
        let to = bottom.map_or(to, |band| {
            if draws_corner(band) {
                band.start
            } else {
                band.end()
            }
        });
        for line in (0..side.lines.len()).filter_map(|depth| side.line_at(depth)) {
            let rect = Rect {
                x: line.at,
                y: from,
                width: line.thickness,
                height: to - from,
                color: side.color(line.index),
            };
            self.side_pieces(&rect, side.border.dash, inner);
        }
        if !side.outer_first && side.border.shadow {
            self.items.push(Item::Rect(Rect {
                x: side.end(),
                y: from,
                width: side.width,
                height: to - from,
                color: Rgb::BLACK,
            }));
        }
    }

    /// Draws a closed 4-sided inline character border (`w:rPr/w:bdr`) inside the outer box
    /// `(outer_l, outer_t, outer_r, outer_b)`, reusing the nested corner-piece, dash, 3-D relief,
    /// and shadow geometry of paragraph box borders.
    pub(in crate::layout) fn draw_run_border_box(
        &mut self,
        border: Border,
        (outer_l, outer_t, outer_r, outer_b): (Length, Length, Length, Length),
    ) {
        if border.is_none() || outer_r <= outer_l || outer_b <= outer_t {
            return;
        }
        let parts = drawn_parts_of(&self.device, border);
        let band_w: Length = parts.into_iter().sum();
        if band_w <= Length::ZERO {
            return;
        }
        let (box_l, box_t, box_r, box_b) = if border.shadow {
            (
                outer_l + band_w,
                outer_t + band_w,
                outer_r - band_w,
                outer_b - band_w,
            )
        } else {
            (outer_l, outer_t, outer_r, outer_b)
        };
        if box_r <= box_l || box_b <= box_t {
            return;
        }
        let left = self.band(border, box_l + band_w, true);
        let far = decisions::far_border_side(&self.context.quirks, border);
        let right = self.band(far, box_r - band_w, false);
        let top = self.band(border, box_t + band_w, true);
        let bottom = self.band(far, box_b - band_w, false);

        self.draw_run_border_across(&top, (&left, &right));
        if bottom.start > top.end() {
            self.draw_run_border_side(&left, (top.end(), bottom.start));
            self.draw_run_border_side(&right, (top.end(), bottom.start));
        }
        self.draw_run_border_across(&bottom, (&left, &right));
        self.items.extend(bottom_shadow_items(
            &bottom,
            Some(&right),
            None,
            (left.end(), right.start),
        ));
    }

    /// Draws the top or bottom horizontal band of an inline character border with its nested corners.
    fn draw_run_border_across(&mut self, across: &Band, (left, right): (&Band, &Band)) {
        let corner = self.corner_pieces(across, left);
        self.items.extend(corner);
        if right.start > left.end() {
            for line in (0..across.lines.len()).filter_map(|i| across.line(i)) {
                let rect = Rect {
                    x: left.end(),
                    y: line.at,
                    width: right.start - left.end(),
                    height: line.thickness,
                    color: across.color(line.index),
                };
                let pieces = self.border_piece(&rect, across.border.dash, Direction::Across);
                self.items.extend(pieces);
            }
        }
        let corner = self.corner_pieces(across, right);
        self.items.extend(corner);
    }

    /// Draws the left or right vertical side of an inline character border (plus right shadow).
    fn draw_run_border_side(&mut self, side: &Band, (from, to): (Length, Length)) {
        if !side.outer_first && side.border.shadow {
            self.items.push(Item::Rect(Rect {
                x: side.end(),
                y: from,
                width: side.width,
                height: to - from,
                color: Rgb::BLACK,
            }));
        }
        for line in (0..side.lines.len()).filter_map(|d| side.line_at(d)) {
            let rect = Rect {
                x: line.at,
                y: from,
                width: line.thickness,
                height: to - from,
                color: side.color(line.index),
            };
            let pieces = self.border_piece(&rect, side.border.dash, Direction::Down);
            self.items.extend(pieces);
        }
    }
}

/// The lines and gaps of `border` as drawn when stacked: each rounded down to whole device dots,
/// at least one dot, except zero-width touching gaps of 3-D borders.
pub(in crate::layout) fn drawn_parts_of(device: &Device, border: Border) -> Vec<Length> {
    let touches = border.touches();
    border
        .parts
        .sizes()
        .iter()
        .enumerate()
        .map(|(index, size)| {
            if touches && index % 2 == 1 {
                Length::ZERO
            } else {
                device.line_thickness(*size, LineRounding::Down)
            }
        })
        .collect()
}

/// Dot-snapped per-side layout padding of an inline character border (`w:rPr/w:bdr`):
/// `sum(drawn_parts) * (if shadow { 2 } else { 1 }) + floor_dots(space)`, or `floor_dots(space)`
/// for `val="none"`, or zero for `sz="0"` with zero `space`.
pub(in crate::layout) fn run_border_pad(device: &Device, border: Border) -> Length {
    if border.is_none() {
        return device.floor(border.space);
    }
    if border.width == Length::ZERO && border.space == Length::ZERO {
        return Length::ZERO;
    }
    let band: Length = drawn_parts_of(device, border).into_iter().sum();
    let drawn = if border.shadow { band * 2 } else { band };
    drawn + device.floor(border.space)
}
