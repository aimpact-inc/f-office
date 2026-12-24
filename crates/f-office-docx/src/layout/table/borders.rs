//! The borders of the cells.

use std::collections::{HashMap, HashSet};

use f_office_paint::{Item, Point, Rect, Rgb};
use f_office_units::{Edges, Length};

use super::{ClosingStart, Gaps, Shape, Sides, Slot, TopPart, width};
use crate::grid::{Device, Rounding};
use crate::layout::dashes::{Direction, along, drawn_piece, span};
use crate::layout::line::height::{BoxTop, SpaceBefore, row_line_dot};
use crate::layout::page_items::{LineMark, PageItems, painted};
use crate::layout::{Layout, decisions};
use crate::props::{Border, DashStyle};

mod crossings;
mod nested;

use crossings::Ink;
pub(super) use crossings::{LineAbove, RowLines};

/// Where the table's own outline ends below a row of a table with cell spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutlineEnd {
    /// The table goes on below the row on the same page.
    Row,
    /// The row is the table's last: the table's bottom line lies one more spacing below it.
    Table,
    /// A page's foot ends the table's part below the row, and the line that closes the part
    /// there, if any, lies right below it.
    Page(Option<Border>),
}

/// Which box of a table with cell spacing a line draws, which decides the shades of its lines
/// of the style `inset` and `outset` ([`Layout::shaded_box`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShadedBox {
    /// The table's own outline, which looks set in or out as its lines' style says.
    Outline,
    /// The own box of a cell, which looks the reverse of its lines' style.
    Cell,
}

/// When the table's outline of a table with cell spacing paints its lines across, beside its
/// side lines ([`Layout::outline_across`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AcrossOrder {
    /// Before the side lines, which then cover the corners; in the outline's head, before its
    /// right line only.
    BeforeSides,
    /// After the side lines, so that the lines across cover the corners.
    AfterSides,
}

/// The lines across of the table's outline beside a row of a table with cell spacing, where
/// [`Layout::outline_across`] draws them.
#[derive(Clone, Copy, Debug)]
struct OutlineAcross {
    /// The line above the row, where the outline's part draws it.
    top: Option<Border>,
    /// The line that closes the table or its part on the page below the row, if any.
    closing: Option<Border>,
    /// The left and the right end of the lines.
    ends: (Length, Length),
    /// The top of the line above and the top of the closing line.
    tops: (Length, Length),
    /// Whether the closing line, a single one, is drawn up from the nearest dot of its foot.
    on_dots: bool,
    /// When the lines are painted beside the side lines.
    order: AcrossOrder,
}

/// Which of the table's own lines beside a row, or beside a row's part on a page, of a table
/// with cell spacing [`Layout::table_outline`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutlinePart {
    /// All of them, after the lines of the row's cells.
    Whole,
    /// Those that come before the lines of the row's cells: the line above the row and the left
    /// and right lines from the row's top down to the text top of the cell beside each.
    Head,
    /// Those that come after the lines of the row's cells: the left and right lines from those
    /// text tops down, the fills of the spacing and the line below.
    Rest,
}

impl OutlinePart {
    /// The part that a row draws before the lines of its cells, if any, and the part that it
    /// draws after them, as the target paints them
    /// ([`decisions::spaced_outline_top_first`]).
    pub(super) fn around_cells(quirks: &crate::quirks::Quirks) -> (Option<Self>, Self) {
        if decisions::spaced_outline_top_first(quirks) {
            (Some(Self::Head), Self::Rest)
        } else {
            (None, Self::Whole)
        }
    }
}

impl OutlineEnd {
    /// The end of the outline below the whole row `index`: the table's end below its last row.
    pub(super) fn of_row(shape: &Shape, index: usize) -> Self {
        if index + 1 == shape.grid.table.rows.len() && !shape.grid.continues_after() {
            Self::Table
        } else {
            Self::Row
        }
    }
}

/// The top of a table row, `at`, with the cursor's twips rest there, `rest`, where the rows
/// carry one down the page from the table's top; a part of a row that a page break or a cell
/// starts has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowTop {
    pub(super) at: Length,
    pub(super) rest: Option<i64>,
}

impl RowTop {
    /// The top `at` of a row part without a twips rest.
    pub(super) fn without_rest(at: Length) -> Self {
        Self { at, rest: None }
    }
}

/// A join of two parts of the line over a cell, where the vertical line between two cells
/// above meets them.
#[derive(Clone, Copy, Debug)]
enum Join {
    /// The part before ends at the vertical line's near edge, and the part after starts there
    /// and covers it.
    Covered,
    /// The vertical line runs on through the band of the part `as_wide`, which is exactly as
    /// wide as it, and both parts end at its edges.
    Cut { vertical: Border, as_wide: Border },
}

/// The join after each part of the line over a cell, where a vertical line between two cells
/// above meets the next part inside the cell between `low` and `high`.
fn joins(parts: &[TopPart], (low, high): (Length, Length)) -> Vec<Option<Join>> {
    parts
        .iter()
        .zip(parts.iter().skip(1).map(Some).chain([None]))
        .map(|(part, next)| {
            let next = next?;
            let vertical = part
                .sides
                .1
                .filter(|_| low < part.right && part.right < high)?;
            let as_wide = [part.border, next.border]
                .into_iter()
                .find(|border| border.width == vertical.width);
            Some(as_wide.map_or(Join::Covered, |as_wide| Join::Cut { vertical, as_wide }))
        })
        .collect()
}

/// A part of the line over a cell as a cell of its own, with the vertical lines of the cells
/// above at its ends. At the cell's own edges, it takes the cell's own vertical line where no
/// cell above gives one.
fn part_slot<'t>(device: &Device, slot: &Slot<'t>, part: &TopPart) -> Slot<'t> {
    let side = |line: Option<Border>, edge: Length, own: Option<Border>| {
        line.or(own.filter(|_| edge == slot.left || edge == slot.right))
    };
    let mut cell = Slot {
        left: part.left,
        right: part.right,
        borders: Sides {
            left: side(part.sides.0, part.left, slot.borders.left),
            right: side(part.sides.1, part.right, slot.borders.right),
            ..slot.borders
        },
        top_parts: Vec::new(),
        ..slot.clone()
    };
    cell.sides = SideLines::of(device, &cell);
    cell
}

/// The ends of a part, from its `cell`, in increasing order. Before a join, the part ends at
/// the near edge of the vertical line after it, cut or not. After a cut, it starts at the far
/// edge of the vertical line before it; after a join that does not cut, at its near edge, so
/// that it covers it.
fn part_ends(cell: &Slot, join_after: bool, after_cut: bool, forward: bool) -> (Length, Length) {
    let (a, b) = Layout::line_ends(cell);
    let (mut from, mut to) = (a.min(b), a.max(b));
    let near = |side| cell.sides.parts(side).iter().map(|line| line.start).min();
    let far = |side| {
        cell.sides
            .parts(side)
            .iter()
            .copied()
            .map(LinePart::end)
            .max()
    };
    if join_after {
        if forward {
            to = near(CellSide::Right).unwrap_or(to);
        } else {
            from = far(CellSide::Right).unwrap_or(from);
        }
    }
    if after_cut {
        if forward {
            from = far(CellSide::Left).unwrap_or(from);
        } else {
            to = near(CellSide::Left).unwrap_or(to);
        }
    }
    (from.min(to), from.max(to))
}

impl Layout<'_> {
    /// Draws the line over a cell below several cells above in its parts, between `low` and
    /// `high`. Each end lies on the dot of its own place.
    fn top_parts_lines(&mut self, slot: &Slot, top: RowTop, (low, high): (Length, Length)) {
        let device = self.device;
        let joins = joins(&slot.top_parts, (low, high));
        let forward = slot.left <= slot.right;
        for (i, part) in slot.top_parts.iter().enumerate() {
            let cell = part_slot(&device, slot, part);
            let after = joins.get(i).copied().flatten();
            let after_cut = i
                .checked_sub(1)
                .and_then(|j| joins.get(j).copied().flatten())
                .is_some_and(|join| matches!(join, Join::Cut { .. }));
            if let Some(Join::Cut { vertical, as_wide }) = after {
                self.cut_vertical(&cell, (vertical, as_wide), top);
            }
            let (from, to) = part_ends(&cell, after.is_some(), after_cut, forward);
            let (from, to) = (from.max(low), to.min(high));
            if from < to {
                self.row_top_border(part.border, (device.snap(from), device.snap(to)), top);
            }
        }
    }

    /// Draws the vertical line on the right of a part's `cell` on through the band of the part
    /// `as_wide`, where the lines of the row meet it at a cut.
    fn cut_vertical(&mut self, cell: &Slot, (vertical, as_wide): (Border, Border), top: RowTop) {
        let line_top = self.top_line_dot(top, Length::ZERO);
        let height = self.top_line_end(as_wide, top) - line_top;
        let number = self.items.len();
        for (index, line) in cell.sides.parts(CellSide::Right).iter().enumerate() {
            let at = Point {
                x: line.start,
                y: line_top,
            };
            self.push_line(
                (vertical, number),
                part_rect((vertical, index), at, line.thick, height),
            );
        }
    }

    /// Draws the borders of a cell. Each row draws its top border inside its own height, and
    /// the last row also draws its bottom border below it. The vertical lines are centered on
    /// the grid lines. The top border's lines and the vertical lines start at the dots of
    /// [`Self::top_line_dot`]; a vertical line ends at the nearest dot of the row's bottom, and
    /// a top line of the next row that starts a dot higher is drawn over its last dot.
    pub(super) fn cell_borders(
        &mut self,
        slot: &Slot,
        (top, bottom): (RowTop, Length),
        last: bool,
    ) {
        if let Some(gaps) = slot.gaps {
            self.cell_box(slot, gaps, (top.at, bottom));
            return;
        }
        let b = &slot.borders;
        let (x0, x1) = Self::line_ends(slot);
        if slot.top_parts.is_empty() {
            if let Some(border) = b.top {
                self.row_top_border(border, (x0, x1), top);
            }
        } else {
            self.top_parts_lines(slot, top, (x0.min(x1), x0.max(x1)));
        }
        if last {
            self.bottom_line(slot, bottom);
        }
        let device = self.device;
        // A vertical line ends where the next row's top line starts, and in the last row where
        // the row's bottom line ends.
        let end = match b.bottom.filter(|_| last) {
            Some(border) => self.bottom_end(border, bottom),
            None => device.snap(bottom),
        };
        let line_top = self.top_line_dot(top, Length::ZERO);
        let (y, height) = (line_top, end - line_top);
        for (border, side) in [(b.left, CellSide::Left), (b.right, CellSide::Right)] {
            let Some(border) = border else { continue };
            let number = self.items.len();
            for (index, part) in slot.sides.parts(side).iter().enumerate() {
                let at = Point { x: part.start, y };
                self.push_line(
                    (border, number),
                    part_rect((border, index), at, part.thick, height),
                );
            }
        }
    }

    /// The start and the width of each line of a cell's bottom border, which lies below `y`, on
    /// the device grid, as the target's quirk `TableLines` says: under `RoundsStarts` each line
    /// starts at its place rounded, and under `RoundsCenters` it ends at the nearest dot of its
    /// place plus its exact width, and starts its width in whole dots above that end. An end
    /// that lies exactly half a dot past a whole dot takes the dot on the side of the twips
    /// rest of the row that ends at `y`, as a row's line does ([`row_line_dot`]), and without
    /// one the dot below. A border that the device places as one line
    /// ([`Device::whole_table_border`]) ends so as one line of all its parts, and its lines lie
    /// in it one after the other.
    pub(super) fn bottom_parts(&self, border: Border, y: Length) -> Vec<LinePart> {
        let device = self.device;
        let rest = self
            .table_twips
            .row_end
            .filter(|end| end.at == y)
            .map(|end| end.twips);
        if let Some(parts) = device.whole_table_border(&border) {
            let whole: Length = parts.iter().copied().sum();
            let start = device
                .centered_table_line(|| {
                    row_line_dot(&device, y + border.width, rest, BoxTop::Lower) - whole
                })
                .unwrap_or_else(|| device.snap(y));
            return whole_parts(start, &parts);
        }
        border
            .lines()
            .into_iter()
            .map(|(offset, thickness)| {
                let thick = device.table_line_thickness(thickness);
                let start = device
                    .centered_table_line(|| {
                        let end = y + offset + thickness;
                        row_line_dot(&device, end, rest, BoxTop::Lower) - thick
                    })
                    .unwrap_or_else(|| device.snap(y + offset));
                LinePart { start, thick }
            })
            .collect()
    }

    /// The dot of a line of the row from `top` that starts `offset` below it: the dot that a
    /// line's top takes at that place with the twips rest of the row's top
    /// ([`row_line_dot`]), as a line of text takes it, at the body's top on its page or
    /// below it.
    pub(super) fn top_line_dot(&self, top: RowTop, offset: Length) -> Length {
        let box_top = self.box_top((top.at, SpaceBefore::Absent));
        row_line_dot(&self.device, top.at + offset, top.rest, box_top)
    }

    /// The lines of a row's top border `border` below `top` on the device: each starts at the
    /// dot of its own top ([`Self::top_line_dot`]), or, for a border that the device places as
    /// one line ([`Device::whole_table_border`]), they lie one after the other from the dot of
    /// the border's top.
    fn top_parts(&self, border: Border, top: RowTop) -> Vec<LinePart> {
        let device = self.device;
        if let Some(parts) = device.whole_table_border(&border) {
            return whole_parts(self.top_line_dot(top, Length::ZERO), &parts);
        }
        border
            .lines()
            .into_iter()
            .map(|(offset, thickness)| LinePart {
                start: self.top_line_dot(top, offset),
                thick: device.table_line_thickness(thickness),
            })
            .collect()
    }

    /// Draws a row's top border `border` from `x0` to `x1` below `top`, in its lines on the
    /// device ([`Self::top_parts`]).
    fn row_top_border(&mut self, border: Border, (x0, x1): (Length, Length), top: RowTop) {
        let device = self.device;
        let number = self.items.len();
        for (index, part) in self.top_parts(border, top).into_iter().enumerate() {
            let at = Point {
                x: device.snap(x0),
                y: part.start,
            };
            self.push_line(
                (border, number),
                part_rect((border, index), at, device.snap(x1 - x0), part.thick),
            );
        }
    }

    /// Where a row's top border `border` from `top` ends on the device, as
    /// [`Self::row_top_border`] draws its lines.
    pub(super) fn top_line_end(&self, border: Border, top: RowTop) -> Length {
        self.top_parts(border, top)
            .into_iter()
            .map(LinePart::end)
            .max()
            .unwrap_or_else(|| self.top_line_dot(top, Length::ZERO))
    }

    /// Where the vertical lines of the last row end on the device: where its bottom border
    /// `border` below `bottom` ends.
    fn bottom_end(&self, border: Border, bottom: Length) -> Length {
        let device = self.device;
        device
            .centered_table_line(|| {
                self.bottom_parts(border, bottom)
                    .into_iter()
                    .map(LinePart::end)
                    .max()
                    .unwrap_or_else(|| device.snap(bottom))
            })
            .unwrap_or_else(|| device.snap(bottom + border.width))
    }

    /// Paints the bands of the top margins of a row's filled cells, whose lines start at `top`
    /// and whose content starts at `inner`, after the row's borders, which start at
    /// `lines_from` in the items. Word paints each cell's right border over the band's height
    /// after the band, so the band lightens the edge of the cell's top and left borders but not
    /// of its right one.
    pub(super) fn top_bands(
        &mut self,
        slots: &[Slot],
        (top, inner): (RowTop, Length),
        lines_from: usize,
    ) {
        for slot in slots {
            let Some(band) = self.top_band(slot, (top, inner)) else {
                continue;
            };
            let rows = (band.y, band.y + band.height);
            self.items.push(Item::Rect(band));
            let right = slot.sides.parts(CellSide::Right);
            let lifted = lift(&mut self.items, lines_from, right, rows);
            self.items.extend_lines(lifted);
        }
    }

    /// The band of a filled cell's top margin, below its top border and between the inner
    /// edges of its side borders, in the cell's fill color, which Word paints again after the
    /// borders of the row: down from the content's top `inner` by the margin, or from the drawn
    /// lower edge of the cell's top line below `top`, also for a cell that continues a merged
    /// region at the top of a page ([`decisions::top_band_rows`]). A cell with cell spacing has
    /// none.
    fn top_band(&self, slot: &Slot, (top, inner): (RowTop, Length)) -> Option<Rect> {
        let color = super::rows::cell_fill_color(slot)?;
        if slot.gaps.is_some() {
            return None;
        }
        let margin = slot.margins.top;
        let device = self.device;
        let below_margin =
            || (margin > Length::ZERO).then(|| (device.snap(inner), device.snap(inner + margin)));
        let from_line = || {
            let borders: Vec<Border> = if slot.top_parts.is_empty() {
                slot.borders.top.into_iter().collect()
            } else {
                slot.top_parts.iter().map(|part| part.border).collect()
            };
            let end = borders
                .iter()
                .map(|&border| self.top_line_end(border, top))
                .max()?;
            let width = borders.iter().map(|border| border.width).max()?;
            let line_top = self.top_line_dot(top, Length::ZERO);
            Some((end, device.snap(line_top + width + margin)))
        };
        let (y0, y1) = decisions::top_band_rows(
            &self.context.quirks,
            (slot.merged_above(), slot.joined_above()),
            below_margin,
            from_line,
        )?;
        let sides = &slot.sides;
        let (x0, x1) = (
            sides
                .edge(CellSide::Left, LineEdge::Inner)
                .unwrap_or(slot.left),
            sides
                .edge(CellSide::Right, LineEdge::Inner)
                .unwrap_or(slot.right),
        );
        Some(Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
            color,
        })
    }

    /// The left and right ends of the horizontal lines of a cell: the outer edges of the
    /// vertical borders on its left and right.
    fn line_ends(slot: &Slot) -> (Length, Length) {
        let sides = &slot.sides;
        (
            sides
                .edge(CellSide::Left, LineEdge::Outer)
                .unwrap_or(slot.left),
            sides
                .edge(CellSide::Right, LineEdge::Outer)
                .unwrap_or(slot.right),
        )
    }

    /// Computes the outer and right/bottom-inner box coordinates for a cell in a table with cell
    /// spacing (`slot.gaps = Some(gaps)`).
    fn cell_box_place(&self, slot: &Slot, gaps: Gaps, (top, bottom): (Length, Length)) -> BoxPlace {
        let b = &slot.borders;
        let device = self.device;
        let inward = |v: Length, up: bool| {
            let down = device.floor(v);
            if up && down < v { device.ceil(v) } else { down }
        };
        let mut place = BoxPlace::new(
            (
                b,
                (
                    inward(slot.left + gaps.left, true),
                    inward(slot.right - gaps.right, false),
                ),
            ),
            (
                inward(top + gaps.top, true),
                inward(bottom + width(b.bottom), false),
            ),
        );
        if gaps.spacing == Length::ZERO && decisions::cell_box_inner_edges(&self.context.quirks) {
            place.take_inner_edges(&inner_edges(
                &device,
                (b, &slot.margins),
                (slot.left + gaps.left, slot.right - gaps.right),
                (top, bottom + width(b.bottom)),
                (gaps.top, gaps.closing),
            ));
        }
        place
    }

    /// The inner rectangle of a spaced cell's own box (inside its borders, or at its top text
    /// area when it has a top margin), used to clip pictures in tables with `w:tblCellSpacing`.
    pub(super) fn cell_box_inner(
        &self,
        slot: &Slot,
        gaps: Gaps,
        (top, inner, bottom): (Length, Length, Length),
    ) -> f_office_units::Edges<Length> {
        let b = &slot.borders;
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (top, bottom));
        let inner_after = |border: Option<Border>, start: Length| {
            border
                .and_then(|border| {
                    border
                        .lines()
                        .into_iter()
                        .map(|(offset, thick)| {
                            device.snap(start + offset) + device.table_line_thickness(thick)
                        })
                        .max()
                })
                .unwrap_or(start)
        };
        let top_edge = if slot.margins.top > Length::ZERO {
            inner + slot.margins.top
        } else {
            inner_after(b.top, place.top)
        };
        f_office_units::Edges {
            left: inner_after(b.left, place.left),
            top: top_edge,
            right: place.right_line,
            bottom: place.bottom_line,
        }
    }

    /// Draws the own box of a cell in a table with cell spacing, for a row from `top` with its
    /// cells' content down to `bottom`. The lines lie inside the box, the bottom line below
    /// `bottom`, and each edge of the box goes to the device grid toward the inside of the box.
    /// Where the spacing is zero and the target places such lines by their inner edges
    /// ([`decisions::cell_box_inner_edges`]), each single line goes where [`inner_edges`] puts
    /// it, and the box runs from the outer edge of one line to that of the other.
    /// Where the target paints such a box in pieces with a square at each corner
    /// ([`decisions::spaced_box_corner_squares`]) and each of its lines is a single solid line,
    /// it paints them as [`Self::box_pieces`] says. The box takes its place from the room of
    /// the cell's lines, and draws its own lines, which can differ, where [`Self::drawn_box`]
    /// puts them.
    fn cell_box(&mut self, slot: &Slot, gaps: Gaps, (top, bottom): (Length, Length)) {
        let room = self.cell_box_place(slot, gaps, (top, bottom));
        let place = if slot.box_lines == slot.borders {
            room
        } else {
            self.drawn_box(slot, gaps, top, &room)
        };
        let b = &self.shaded_box(&slot.box_lines, ShadedBox::Cell);
        if decisions::spaced_box_corner_squares(&self.context.quirks)
            && let Some(lines) = self.single_solid(b)
        {
            self.box_pieces(&place, lines);
            return;
        }
        let BoxPlace {
            left,
            right,
            top,
            bottom,
            right_line,
            bottom_line,
        } = place;
        for (border, y) in [(b.top, top), (b.bottom, bottom_line)] {
            if let Some(border) = border {
                self.border_rect(
                    border,
                    Point { x: left, y },
                    right - left,
                    Direction::Across,
                );
            }
        }
        for (border, x) in [(b.left, left), (b.right, right_line)] {
            if let Some(border) = border {
                self.border_rect(border, Point { x, y: top }, bottom - top, Direction::Down);
            }
        }
    }

    /// The place on the device's dots of the own box of the cell `slot`, in a row from `top`,
    /// whose lines (`slot.box_lines`) differ from the lines whose room the box keeps
    /// (`slot.borders`), at `room`. A side whose line differs has its edge toward the cell at
    /// the inner edge of the room's line there and reaches out from it by its own drawn
    /// thickness, or by nothing where it has no line. The inner edge of the top line is the
    /// nearest dot of the row's top on its dot, the gap above the box and the room's top line,
    /// but where the cell spacing is zero the inner edge of the room's line on the box's top
    /// dot; the other sides keep the inner edges of the room's lines on the box's dots. A left
    /// or right line reaches out no farther than the slot's edge on its side, the middle of the
    /// table's line there, and lies inside that edge, from the edge in, where it would reach
    /// past it.
    fn drawn_box(&self, slot: &Slot, gaps: Gaps, top: Length, room: &BoxPlace) -> BoxPlace {
        let device = self.device;
        let (kept, lines) = (&slot.borders, &slot.box_lines);
        let reach = |border: Option<Border>| {
            border.map_or(Length::ZERO, |border| {
                border_drawn_end(&device, border, Length::ZERO)
            })
        };
        let place = room.snapped(&device);
        let mut drawn = place;
        if lines.top != kept.top {
            let inner = if gaps.spacing == Length::ZERO {
                place.top + reach(kept.top)
            } else {
                device.snap(device.snap(top) + gaps.top + width(kept.top))
            };
            drawn.top = inner - reach(lines.top);
        }
        if lines.left != kept.left {
            drawn.left =
                (place.left + reach(kept.left) - reach(lines.left)).max(device.snap(slot.left));
        }
        if lines.right != kept.right {
            drawn.right = (place.right_line + reach(lines.right)).min(device.snap(slot.right));
            drawn.right_line = drawn.right - reach(lines.right);
        }
        if lines.bottom != kept.bottom {
            drawn.bottom = place.bottom_line + reach(lines.bottom);
        }
        drawn
    }

    /// The lines `lines` of a box of the kind `kind` in a table with cell spacing, as the target
    /// draws them: where it shades the lines of the style `inset` and `outset`
    /// ([`decisions::depth_shades`]), each such line in one shade of its color, the top and left
    /// lines in the shade that the box's look gives them (`Depth::top_and_left`) and the bottom
    /// and right lines in the other; every other line as it is.
    fn shaded_box(&self, lines: &Sides<Option<Border>>, kind: ShadedBox) -> Sides<Option<Border>> {
        if !self.shades(lines) {
            return *lines;
        }
        let shaded = |line: Option<Border>, top_or_left: bool| {
            line.map(|border| {
                let Some(depth) = border.depth else {
                    return border;
                };
                let near = match kind {
                    ShadedBox::Outline => depth,
                    ShadedBox::Cell => depth.reversed(),
                }
                .top_and_left();
                border.in_shade(if top_or_left { near } else { near.other() })
            })
        };
        Sides {
            top: shaded(lines.top, true),
            left: shaded(lines.left, true),
            bottom: shaded(lines.bottom, false),
            right: shaded(lines.right, false),
        }
    }

    /// Whether the target draws some of the lines `lines` of a box in a table with cell spacing
    /// in two shades: where it shades the lines of the style `inset` and `outset`
    /// ([`decisions::depth_shades`]) and one of `lines` is of such a style.
    fn shades(&self, lines: &Sides<Option<Border>>) -> bool {
        decisions::depth_shades(&self.context.quirks)
            && [lines.top, lines.left, lines.bottom, lines.right]
                .iter()
                .flatten()
                .any(|border| border.depth.is_some())
    }

    /// The top, left, bottom and right line of a cell's own box `borders`, each with its
    /// thickness on the device, when each line that the box has is a single line drawn solid;
    /// `None` when one is of another kind.
    fn single_solid(&self, borders: &Sides<Option<Border>>) -> Option<[Option<BoxLine>; 4]> {
        let mut out = [None; 4];
        let sides = [borders.top, borders.left, borders.bottom, borders.right];
        for (line, border) in out.iter_mut().zip(sides) {
            let Some(border) = border else { continue };
            let [(_, thickness)] = border.lines()[..] else {
                return None;
            };
            if decisions::table_dash(&self.context.quirks, border.dash)
                .is_some_and(DashStyle::breaks_line)
            {
                return None;
            }
            *line = Some(BoxLine {
                border,
                thick: self.device.table_line_thickness(thickness),
            });
        }
        Some(out)
    }

    /// Paints the own box of a cell in a table with cell spacing at `place`, whose lines are
    /// `[top, left, bottom, right]`, in pieces that leave the top and bottom lines' color at its
    /// corners. For the top line and then the bottom line: at each corner where a side line
    /// meets it, a square as wide as the side line and as high as the line across, painted in
    /// the side line's color and then in the line's own where the two lines are equally thick;
    /// where they are not, the left square is part of the line across and the right one is
    /// painted once, in the line's own color; the line between the corners. Then the left and
    /// the right line between the top and the bottom line. Each piece lies on the device's dots
    /// where the whole lines would ([`BoxPlace::snapped`]).
    fn box_pieces(&mut self, place: &BoxPlace, [top, left, bottom, right]: [Option<BoxLine>; 4]) {
        let place = &place.snapped(&self.device);
        for (line, y) in [(top, place.top), (bottom, place.bottom_line)] {
            if let Some(across) = line {
                self.box_line_across(across, (place, y), (left, right));
            }
        }
        let from = top.map_or(place.top, |line| place.top + line.thick);
        let to = if bottom.is_some() {
            place.bottom_line
        } else {
            place.bottom
        };
        for (line, x) in [(left, place.left), (right, place.right_line)] {
            if let Some(down) = line {
                let number = self.items.len();
                let piece = line_rect(down.border, Point { x, y: from }, down.thick, to - from);
                self.push_line((down.border, number), piece);
            }
        }
    }

    /// Paints the line `across` of a cell's own box at `place`, from `y` down, with its corner
    /// squares where the side lines `left` and `right` meet it, as [`Self::box_pieces`] says.
    fn box_line_across(
        &mut self,
        across: BoxLine,
        (place, y): (&BoxPlace, Length),
        (left, right): (Option<BoxLine>, Option<BoxLine>),
    ) {
        let number = self.items.len();
        let end = self.across_to_corner((across, number), (place, y), (left, right.is_some()));
        self.right_corner((across, number), Point { x: end, y }, right);
    }

    /// Paints the line `across`, the line `number`, of a box at `place` from `y` down, up to the
    /// left edge of its right line where it has one (`has_right`) and else to its right edge:
    /// where the side line `left` is as thick as it, a square of the corner first in the side
    /// line's color and then in its own, and the rest of the line from the square on. Gives where
    /// it ends.
    fn across_to_corner(
        &mut self,
        (across, number): (BoxLine, usize),
        (place, y): (&BoxPlace, Length),
        (left, has_right): (Option<BoxLine>, bool),
    ) -> Length {
        let mut start = place.left;
        if let Some(side) = left
            && side.thick == across.thick
        {
            let square = (Point { x: start, y }, side.thick, across.thick);
            self.push_square(side, square, number);
            self.push_square(across, square, number);
            start += side.thick;
        }
        let end = if has_right {
            place.right_line
        } else {
            place.right
        };
        let middle = line_rect(
            across.border,
            Point { x: start, y },
            end - start,
            across.thick,
        );
        self.push_line((across.border, number), middle);
        end
    }

    /// Paints the square of the corner at `at` where the side line `right`, if any, meets the
    /// line `across`, the line `number`: in the side line's color first where the two are as
    /// thick, then in the color of the line across.
    fn right_corner(
        &mut self,
        (across, number): (BoxLine, usize),
        at: Point,
        right: Option<BoxLine>,
    ) {
        if let Some(side) = right {
            let square = (at, side.thick, across.thick);
            if side.thick == across.thick {
                self.push_square(side, square, number);
            }
            self.push_square(across, square, number);
        }
    }

    /// Adds a square of the line `line` at a corner of a cell's own box, `width` across and
    /// `height` down from `at`, also where the same square stands already: the corner is painted
    /// once for each of the two lines that meet there.
    fn push_square(
        &mut self,
        line: BoxLine,
        (at, width, height): (Point, Length, Length),
        number: usize,
    ) {
        let square = Item::Rect(line_rect(line.border, at, width, height));
        // A square of a line that shows waves shows them too; one of any other line is whole.
        let mark = LineMark {
            dash: decisions::table_dash(&self.context.quirks, line.border.dash)
                .filter(|dash| !dash.breaks_line()),
            side: Some((number, line.border)),
            closing: false,
        };
        self.items.push_line(square, mark);
    }

    /// Draws the table's own lines beside row `index` of a table with cell spacing, whose slots
    /// on its page are `slots`, from `top` down to `bottom`, the spacing below the cells' boxes:
    /// the left and the right line, the line `opening` above the row, and the line below it
    /// where `end` closes the table or its part on the page; of those, the ones that `part`
    /// names, each side line cut at the text top of the cell beside it ([`Self::box_text_top`]).
    /// Each line takes its shade ([`Self::shaded_box`]), and where the outline takes two shades
    /// its lines across come after its side lines, so that they cover the corners. Where it
    /// takes one, the target may paint it in pieces that leave the line above's or below's color
    /// at its corners ([`Self::outline_pieces`]).
    pub(super) fn table_outline(
        &mut self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, bottom): (Length, Length),
        (opening, end): (Option<Border>, OutlineEnd),
        part: OutlinePart,
    ) {
        let Some(spacing) = shape.grid.spacing() else {
            return;
        };
        let Some(frame) = self.outline_frame(
            shape,
            (index, slots),
            (top, bottom),
            (opening, end),
            spacing,
        ) else {
            return;
        };
        let from = self.items.len();
        match self.outline_pieces(&frame, part) {
            Some(pieces) => self.outline_in_pieces(shape, slots, &frame, (part, &pieces)),
            None => self.whole_outline(shape, slots, &frame, part),
        }
        self.draw_waves(from, &shape.grid.table.part);
    }

    /// Where the table's own lines beside row `index` of a table with cell spacing `spacing`,
    /// whose slots on its page are `slots`, lie from `top` down to `bottom`, with the line
    /// `opening` above the row and the line below it where `end` closes the table or its part on
    /// the page, each line in its shade; `None` without slots.
    fn outline_frame(
        &self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, bottom): (Length, Length),
        (opening, end): (Option<Border>, OutlineEnd),
        spacing: Length,
    ) -> Option<OutlineFrame> {
        let (first, last) = (slots.first()?, slots.last()?);
        let (lines, order) = self.outline_lines(shape, index, (opening, end));
        // Each side line is cut at the text top of the cell beside it, within the row.
        let device = self.device;
        let row_end = device.snap(top) + device.snap(bottom - top);
        let at = |slot: &Slot| {
            self.box_text_top(slot, top)
                .clamp(device.snap(top), row_end)
        };
        let cuts = [at(first), at(last)];
        let mut x0 = first.left - width(lines.left).div_toward_zero(2);
        let mut x1 = last.right + width(lines.right).div_toward_zero(2);
        // Where the cells' boxes touch and the target places their lines by their inner edges,
        // the table's top, the row's bottom and the outer edge of the line below the table lie
        // on their nearest dots, the line below is drawn up from that edge, and the lines across
        // end at the outer edge of the drawn right line.
        let on_dots =
            spacing == Length::ZERO && decisions::cell_box_inner_edges(&self.context.quirks);
        let top = if on_dots {
            x0 = device.snap(x0);
            if let Some(right) = lines.right.filter(|border| border.lines().len() == 1) {
                x1 = device.snap(last.right - right.width.div_toward_zero(2))
                    + device.table_line_thickness(right.width);
            }
            device.snap(top)
        } else {
            top
        };
        let closing_top = match end {
            OutlineEnd::Row | OutlineEnd::Page(_) => bottom,
            OutlineEnd::Table => bottom + spacing,
        };
        Some(OutlineFrame {
            lines,
            order,
            across: (x0, x1),
            centers: (first.left, last.right),
            top,
            bottom,
            closing_top,
            cuts,
            on_dots,
            gutters: (index, spacing, opening, end),
        })
    }

    /// The table's own lines beside row `index` of a table with cell spacing, with the line
    /// `opening` above the row and the line below it where `end` closes the table or its part on
    /// the page, each in its shade, and when their lines across are painted beside the side
    /// lines.
    fn outline_lines(
        &self,
        shape: &Shape,
        index: usize,
        (opening, end): (Option<Border>, OutlineEnd),
    ) -> (Sides<Option<Border>>, AcrossOrder) {
        let lines = shape.grid.outline(index);
        let closing = match end {
            OutlineEnd::Row => None,
            OutlineEnd::Table => lines.bottom,
            OutlineEnd::Page(line) => line,
        };
        let outline = Sides {
            top: opening,
            bottom: closing,
            ..lines
        };
        (
            self.shaded_box(&outline, ShadedBox::Outline),
            self.across_order(&outline),
        )
    }

    /// The lines of the outline of `frame` that meet at the corners that `part` paints, each
    /// with its thickness on the device, where the target paints the outline in pieces that
    /// leave the line above's or below's color at its corners
    /// ([`decisions::spaced_outline_corner_squares`]): where the outline takes one shade and
    /// each of those lines is a single solid line. `None` otherwise.
    fn outline_pieces(
        &self,
        frame: &OutlineFrame,
        part: OutlinePart,
    ) -> Option<[Option<BoxLine>; 4]> {
        if frame.order != AcrossOrder::BeforeSides
            || !decisions::spaced_outline_corner_squares(&self.context.quirks)
        {
            return None;
        }
        let (top, bottom) = match part {
            OutlinePart::Head => (frame.lines.top, None),
            OutlinePart::Whole | OutlinePart::Rest => (None, frame.lines.bottom),
        };
        self.single_solid(&Sides {
            top,
            left: frame.lines.left,
            bottom,
            right: frame.lines.right,
        })
    }

    /// Draws the table's own lines of `frame` that `part` names in whole lines: in the head, the
    /// left line's head, then the right line's, with the line above before the right line's
    /// head or after both; else the lines across before or after the fills of the spacing
    /// between the cells `slots` of `shape` and the side lines, as the outline's order says.
    fn whole_outline(
        &mut self,
        shape: &Shape,
        slots: &[Slot],
        frame: &OutlineFrame,
        part: OutlinePart,
    ) {
        let head = part == OutlinePart::Head;
        let across = OutlineAcross {
            top: frame.lines.top.filter(|_| part != OutlinePart::Rest),
            closing: frame.lines.bottom.filter(|_| !head),
            ends: frame.across,
            tops: (frame.top, frame.closing_top),
            on_dots: frame.on_dots,
            order: frame.order,
        };
        if head {
            let [left_cut, right_cut] = frame.cuts.map(|at| Some(SideCut::Above(at)));
            let (top, bottom, (left, right)) = (frame.top, frame.bottom, frame.centers);
            self.side_line((frame.lines.left, left), (top, bottom - top), left_cut);
            self.outline_across(&across, AcrossOrder::BeforeSides);
            self.side_line((frame.lines.right, right), (top, bottom - top), right_cut);
            self.outline_across(&across, AcrossOrder::AfterSides);
            return;
        }
        self.outline_across(&across, AcrossOrder::BeforeSides);
        self.outline_gutters(shape, slots, frame);
        self.outline_bottom_sides(frame, part);
        self.outline_across(&across, AcrossOrder::AfterSides);
    }

    /// Draws the table's own lines of `frame` that `part` names in the pieces `pieces`: in the
    /// head, those of [`Self::outline_head`]; else the line above whole where `part` is
    /// [`OutlinePart::Whole`], the fills of the spacing between the cells `slots` of `shape`,
    /// as each cell's come before the table's left line, and the pieces of
    /// [`Self::outline_rest`].
    fn outline_in_pieces(
        &mut self,
        shape: &Shape,
        slots: &[Slot],
        frame: &OutlineFrame,
        (part, pieces): (OutlinePart, &[Option<BoxLine>; 4]),
    ) {
        if part == OutlinePart::Head {
            let place = frame.place(&self.device, frame.bottom - frame.top, frame.bottom);
            self.outline_head(&place, *pieces, frame.cuts);
            return;
        }
        if part == OutlinePart::Whole
            && let Some(border) = frame.lines.top
        {
            let (x0, x1) = frame.across;
            let at = Point {
                x: x0,
                y: frame.top,
            };
            self.border_rect(border, at, x1 - x0, Direction::Across);
        }
        self.outline_gutters(shape, slots, frame);
        let device = self.device;
        let foot = frame.closing_top + width(frame.lines.bottom);
        let end_y = if frame.on_dots {
            device.snap(foot)
        } else {
            foot
        };
        let bottom_line = frame.lines.bottom.map_or(Length::ZERO, |border| {
            device.snap(Self::closing_start(
                &device,
                frame.closing_top,
                border,
                frame.on_dots,
            ))
        });
        let place = frame.place(&device, end_y - frame.top, bottom_line);
        let from = match part {
            OutlinePart::Rest => frame.cuts,
            OutlinePart::Head | OutlinePart::Whole => [place.top; 2],
        };
        self.outline_rest(&place, *pieces, from);
    }

    /// Fills the spacing between the cells `slots` of `shape` beside the row of `frame`
    /// ([`Self::table_gutters`]).
    fn outline_gutters(&mut self, shape: &Shape, slots: &[Slot], frame: &OutlineFrame) {
        let (index, spacing, opening, end) = frame.gutters;
        self.table_gutters(
            shape,
            (index, slots, spacing),
            (frame.top, frame.bottom, frame.closing_top),
            (opening, frame.lines.left, frame.lines.right, end),
        );
    }

    /// Draws the side lines of `frame` whole, below the cuts where `part` is
    /// [`OutlinePart::Rest`], down to the foot of the line below them, or to the row's bottom
    /// without one.
    fn outline_bottom_sides(&mut self, frame: &OutlineFrame, part: OutlinePart) {
        let foot = frame.closing_top + width(frame.lines.bottom);
        let end_y = if frame.on_dots {
            self.device.snap(foot)
        } else {
            foot
        };
        let [left_cut, right_cut] = frame.cuts.map(|at| match part {
            OutlinePart::Rest => Some(SideCut::Below(at)),
            OutlinePart::Head | OutlinePart::Whole => None,
        });
        let (top, (left, right)) = (frame.top, frame.centers);
        self.side_line((frame.lines.left, left), (top, end_y - top), left_cut);
        self.side_line((frame.lines.right, right), (top, end_y - top), right_cut);
    }

    /// When the table's outline of a table with cell spacing, of the lines `outline`, paints its
    /// lines across: after its side lines where it takes two shades ([`Self::shades`]), so that
    /// they cover the corners, else before them.
    fn across_order(&self, outline: &Sides<Option<Border>>) -> AcrossOrder {
        if self.shades(outline) {
            AcrossOrder::AfterSides
        } else {
            AcrossOrder::BeforeSides
        }
    }

    /// Draws the lines across of the table's outline `across`, the line above and the closing
    /// line, where they are painted at the point `at` of the outline's order.
    fn outline_across(&mut self, across: &OutlineAcross, at: AcrossOrder) {
        if across.order != at {
            return;
        }
        let (x0, x1) = across.ends;
        let (top, closing_top) = across.tops;
        if let Some(border) = across.top {
            self.border_rect(border, Point { x: x0, y: top }, x1 - x0, Direction::Across);
        }
        if let Some(border) = across.closing {
            self.closing_line((x0, x1), closing_top, border, across.on_dots);
        }
    }

    /// Paints the table's own lines beside the top of a row of a table with cell spacing at
    /// `place`, whose lines are `[above, left, _, right]`, in pieces that leave the line above's
    /// color at the outline's top corners: the left line's head, the line above, the right
    /// line's head and the square of the top right corner. Each side line's head runs down to
    /// its cut in `cuts`, from the row's top where it is as thick as the line above and from
    /// that line's bottom where it is not. The line above starts with a square of the top left
    /// corner, as wide as the left line, and runs on to the left edge of the right line, where
    /// a square of its color follows the right line's head.
    fn outline_head(
        &mut self,
        place: &BoxPlace,
        [above, left, _, right]: [Option<BoxLine>; 4],
        [left_cut, right_cut]: [Length; 2],
    ) {
        let head_top = |side: BoxLine| match above {
            Some(line) if line.thick != side.thick => place.top + line.thick,
            _ => place.top,
        };
        if let Some(side) = left {
            self.outline_side(side, place.left, (head_top(side), place.down_to(left_cut)));
        }
        let number = self.items.len();
        if let Some(line) = above {
            let mut start = place.left;
            if let Some(side) = left {
                let square = (
                    Point {
                        x: start,
                        y: place.top,
                    },
                    side.thick,
                    line.thick,
                );
                self.push_square(line, square, number);
                start += side.thick;
            }
            let end = if right.is_some() {
                place.right_line
            } else {
                place.right
            };
            let at = Point {
                x: start,
                y: place.top,
            };
            let rest = line_rect(line.border, at, end - start, line.thick);
            self.push_line((line.border, number), rest);
        }
        if let Some(side) = right {
            self.outline_side(
                side,
                place.right_line,
                (head_top(side), place.down_to(right_cut)),
            );
            if let Some(line) = above {
                let at = Point {
                    x: place.right_line,
                    y: place.top,
                };
                self.push_square(line, (at, side.thick, line.thick), number);
            }
        }
    }

    /// Paints the table's own lines beside the rest of a row of a table with cell spacing at
    /// `place`, whose lines are `[_, left, below, right]`, in pieces that leave the line below's
    /// color at the outline's bottom corners: the left line from its start in `from` down to
    /// the top of the line below, the line below with its left corner as a cell's box paints
    /// it, the right line in the same way, and the square of the bottom right corner
    /// ([`Self::box_line_across`]). Without a line below, the side lines run down to the
    /// bottom of `place`.
    fn outline_rest(
        &mut self,
        place: &BoxPlace,
        [_, left, below, right]: [Option<BoxLine>; 4],
        [left_from, right_from]: [Length; 2],
    ) {
        let end = if below.is_some() {
            place.bottom_line
        } else {
            place.bottom
        };
        if let Some(side) = left {
            self.outline_side(side, place.left, (place.down_to(left_from), end));
        }
        let number = self.items.len();
        let corner = below.map(|line| {
            let y = place.bottom_line;
            let x = self.across_to_corner((line, number), (place, y), (left, right.is_some()));
            (line, Point { x, y })
        });
        if let Some(side) = right {
            self.outline_side(side, place.right_line, (place.down_to(right_from), end));
        }
        if let Some((line, at)) = corner {
            self.right_corner((line, number), at, right);
        }
    }

    /// Paints a piece of the table's side line `side` at `x` from `from` down to `to`, if any.
    fn outline_side(&mut self, side: BoxLine, x: Length, (from, to): (Length, Length)) {
        if to > from {
            let number = self.items.len();
            let piece = line_rect(side.border, Point { x, y: from }, side.thick, to - from);
            self.push_line((side.border, number), piece);
        }
    }

    /// The text top on the dots of the cell `slot` of a table with cell spacing, in a row whose
    /// top is `top`: the inner edge of the top line of the cell's own box, where
    /// [`Self::cell_box`] draws it, and below it the cell's top margin in whole dots; the box's
    /// top on its dot where the cell has no top line. The row's top where the cell has no box.
    fn box_text_top(&self, slot: &Slot, top: Length) -> Length {
        let Some(gaps) = slot.gaps else {
            return top;
        };
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (top, top));
        let line_end = slot.borders.top.map_or_else(
            || device.snap(place.top),
            |border| border_drawn_end(&device, border, place.top),
        );
        line_end + device.snap(slot.margins.top)
    }

    /// Draws a side line of the table, if any, centered on `center`, from `top` down `length`,
    /// each of its lines where [`Self::border_rect`] puts it, or with `cut` only the part of each
    /// line above the cut or from the cut down.
    fn side_line(
        &mut self,
        (border, center): (Option<Border>, Length),
        (top, length): (Length, Length),
        cut: Option<SideCut>,
    ) {
        let Some(border) = border else {
            return;
        };
        let start = Point {
            x: center - border.width.div_toward_zero(2),
            y: top,
        };
        let Some(cut) = cut else {
            self.border_rect(border, start, length, Direction::Down);
            return;
        };
        let device = self.device;
        let number = self.items.len();
        for (offset, thickness) in border.lines() {
            let x = device.snap(start.x + offset);
            let y0 = device.snap(start.y);
            let y1 = y0 + device.snap(length);
            let (from, to) = match cut {
                SideCut::Above(at) => (y0, at.clamp(y0, y1)),
                SideCut::Below(at) => (at.clamp(y0, y1), y1),
            };
            if to > from {
                let at = Point { x, y: from };
                let thick = device.table_line_thickness(thickness);
                self.push_line((border, number), line_rect(border, at, thick, to - from));
            }
        }
    }

    /// Paints the cell-spacing gutters around each real cell of row `index` when `spacing` is
    /// positive and the row has a table-level shading fill, strictly inside the table's outer
    /// borders and outside each cell's own border box.
    fn table_gutters(
        &mut self,
        shape: &Shape,
        (index, slots, spacing): (usize, &[Slot], Length),
        (top, bottom, closing_top): (Length, Length, Length),
        (opening, table_left, table_right, end): (
            Option<Border>,
            Option<Border>,
            Option<Border>,
            OutlineEnd,
        ),
    ) {
        let Some(color) = (spacing > Length::ZERO && bottom > top)
            .then(|| shape.grid.table_shading(index))
            .flatten()
        else {
            return;
        };
        let device = self.device;
        let sy0 = opening.map_or_else(|| device.snap(top), |b| border_drawn_end(&device, b, top));
        let sy1 = device.snap(closing_top);
        if sy1 <= sy0 {
            return;
        }
        let content_bottom = bottom - Shape::bottoms(slots);
        let min_left = slots.iter().map(|s| s.left).min().unwrap_or(Length::ZERO);
        let max_right = slots.iter().map(|s| s.right).max().unwrap_or(Length::ZERO);
        let outer_left = table_left.map_or_else(
            || device.snap(min_left),
            |b| border_drawn_end(&device, b, min_left - b.width.div_toward_zero(2)),
        );
        let outer_right = table_right.map_or_else(
            || device.snap(max_right),
            |b| device.snap(max_right - b.width.div_toward_zero(2)),
        );
        let band = GutterBand {
            top,
            content_bottom,
            sy0,
            sy1,
            min_left,
            max_right,
            outer_left,
            outer_right,
            row_continues: matches!(end, OutlineEnd::Row),
            color,
        };
        for slot in slots {
            self.cell_gutters(slot, band);
        }
    }

    /// Paints the up to four non-overlapping cell-spacing gutter rectangles around one `slot`.
    fn cell_gutters(&mut self, slot: &Slot, band: GutterBand) {
        let Some(gaps) = slot.gaps else {
            return;
        };
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (band.top, band.content_bottom));
        let sx0 = if slot.left == band.min_left {
            band.outer_left
        } else {
            device.snap(slot.left)
        };
        let sx1 = if slot.right == band.max_right {
            band.outer_right
        } else {
            device.snap(slot.right)
        };
        let bx0 = device.snap(place.left);
        let bx1 = slot.borders.right.map_or_else(
            || device.snap(place.right),
            |b| border_drawn_end(&device, b, place.right_line),
        );
        let by0 = device.snap(place.top);
        let by1 = slot.borders.bottom.map_or_else(
            || device.snap(place.bottom),
            |b| border_drawn_end(&device, b, place.bottom_line),
        );
        let open_above = slot.joined_above();
        let open_below = slot.merged_below && band.row_continues;
        let vy0 = if open_above {
            band.sy0
        } else {
            by0.clamp(band.sy0, band.sy1)
        };
        let vy1 = if open_below {
            band.sy1
        } else {
            by1.clamp(vy0, band.sy1)
        };
        let rects = [
            (!open_above).then_some((sx0, band.sy0, sx1, vy0)),
            (!open_below).then_some((sx0, vy1, sx1, band.sy1)),
            Some((sx0, vy0, bx0.min(sx1), vy1)),
            Some((bx1.max(sx0), vy0, sx1, vy1)),
        ];
        for (x0, y0, x1, y1) in rects.into_iter().flatten() {
            if x1 > x0 && y1 > y0 {
                self.items.push(Item::Rect(Rect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                    color: band.color,
                }));
            }
        }
    }

    /// Draws `border`, the table's own line that closes it or its part on the page, from `x0` to
    /// `x1` across and down from `top`, where [`Self::closing_start`] puts it.
    fn closing_line(
        &mut self,
        (x0, x1): (Length, Length),
        top: Length,
        border: Border,
        on_dots: bool,
    ) {
        let at = Self::closing_start(&self.device, top, border, on_dots);
        self.border_rect(border, Point { x: x0, y: at }, x1 - x0, Direction::Across);
    }

    /// Where the table's own line `border` that closes it or its part on the page below `top`
    /// starts: at `top`, or where `on_dots` holds and it is a single line, its thickness on
    /// `device` above the nearest dot of its foot.
    fn closing_start(device: &Device, top: Length, border: Border, on_dots: bool) -> Length {
        if on_dots && border.lines().len() == 1 {
            device.snap(top + border.width) - device.table_line_thickness(border.width)
        } else {
            top
        }
    }

    /// Draws the bottom border of a cell below `y`, from the left edge of the line on the left
    /// of the cell to the right edge of the line on its right, as a line that closes the table
    /// or its part on a page, whose dashes start early where the target does unless the cell's
    /// row runs from right to left or a merged region comes down into it or goes on below it
    /// (`Slot::closing_start`).
    pub(super) fn bottom_line(&mut self, slot: &Slot, y: Length) {
        self.cell_bottom_line(slot, y, slot.closing_start == ClosingStart::Lead);
    }

    /// Draws the bottom border of a cell below `y` as [`Self::bottom_line`] does, as a line
    /// inside the table, below a cell that no cell of the next row lies under.
    pub(super) fn inner_bottom_line(&mut self, slot: &Slot, y: Length) {
        self.cell_bottom_line(slot, y, false);
    }

    /// Draws the uncovered sub-interval `[x0, x1]` of a previous joined table cell's bottom
    /// border below `y` when the next row only partially overlaps the cell.
    pub(super) fn inner_bottom_span(&mut self, slot: &Slot, x0: Length, x1: Length, y: Length) {
        let Some(border) = slot.borders.bottom else {
            return;
        };
        let (left, length) = (self.device.snap(x0), self.device.snap(x1 - x0));
        if length <= Length::ZERO {
            return;
        }
        let number = self.items.len();
        for (index, part) in self.bottom_parts(border, y).into_iter().enumerate() {
            let line = part_rect(
                (border, index),
                Point {
                    x: left,
                    y: part.start,
                },
                length,
                part.thick,
            );
            self.push_marked_line((border, number), line, false);
        }
    }

    /// Draws the bottom border of a cell below `y`, marked as a line that closes the table or
    /// its part on a page where `closing` says so.
    fn cell_bottom_line(&mut self, slot: &Slot, y: Length, closing: bool) {
        if let Some(border) = slot.borders.bottom {
            let number = self.items.len();
            for line in self.bottom_rects(slot, border, y) {
                self.push_marked_line((border, number), line, closing);
            }
        }
    }

    /// Draws the line below the cells `slots` of a page's last row at `y`, where the table goes
    /// on to the next page: each cell's bottom border ([`Self::bottom_line`]). On a target that
    /// cuts the lines of a page's part of a table at their junctions (`PagePartJunctions::Cut`),
    /// the row's vertical lines run on through that line, as those of the table's last row run
    /// through its bottom line ([`Self::cell_borders`]), and the line and those ends are cut at
    /// their junctions ([`Self::split_at_junctions`]).
    pub(super) fn foot_line(&mut self, slots: &[Slot], y: Length, part: &f_office_warnings::Name) {
        let from = self.items.len();
        for slot in slots {
            self.bottom_line(slot, y);
        }
        if decisions::page_part_junctions(&self.context.quirks) {
            let ends = self.items.len();
            let mut above = Vec::new();
            for slot in slots {
                self.foot_line_ends(slot, y, &mut above);
            }
            let row = RowLines {
                above: &above,
                band: None,
                foot: true,
                first: false,
            };
            self.split_lines_at_junctions((from, ends), row, part);
        }
    }

    /// Draws each vertical line of `slot`'s cell on from `y`, the bottom of a page's last row
    /// where the line ends, to the end of the cell's bottom border below `y`
    /// ([`Self::bottom_end`]), where the cell draws one. Where that border starts below `y`,
    /// the line that the row drew runs on to the border's top in one piece
    /// ([`Self::run_on_to`]), and its end starts there. Adds to `above` the left edge and top
    /// of each end that a line of the row runs on into.
    fn foot_line_ends(&mut self, slot: &Slot, y: Length, above: &mut Vec<LineAbove>) {
        let Some(bottom) = slot.borders.bottom else {
            return;
        };
        let start = self.device.snap(y);
        let top = (self.bottom_parts(bottom, y).first())
            .map_or(start, |part| part.start)
            .max(start);
        let end = self.bottom_end(bottom, y);
        for (border, side) in [
            (slot.borders.left, CellSide::Left),
            (slot.borders.right, CellSide::Right),
        ] {
            let Some(border) = border else { continue };
            let number = self.items.len();
            let run_on = above.len();
            for (index, &line) in slot.sides.parts(side).iter().enumerate() {
                let found = self.run_on_to((border, index), line, (start, top));
                let at = Point {
                    x: line.start,
                    y: found.unwrap_or(start),
                };
                if found.is_some() {
                    let look = (line.thick, part_color(border, index));
                    above.push(LineAbove::run_on(at, look, (run_on, border)));
                }
                self.push_line(
                    (border, number),
                    part_rect((border, index), at, line.thick, end - at.y),
                );
            }
        }
    }

    /// Lengthens the vertical line of `border` at `line` that ends at `start`, the last one
    /// drawn, down to `top`, so that it runs on in one piece to the top of the line at a
    /// page's foot. Gives where the line now ends, `top`, also when another cell that shares
    /// it lengthened it, or `None` where the line is drawn with dashes or where no such line
    /// is drawn.
    fn run_on_to(
        &mut self,
        (border, index): (Border, usize),
        line: LinePart,
        (start, top): (Length, Length),
    ) -> Option<Length> {
        if decisions::table_dash(&self.context.quirks, border.dash).is_some() {
            return None;
        }
        let color = part_color(border, index);
        let found = (self.items.placed(0..self.items.len()))
            .filter_map(|(at, item)| match item {
                Item::Rect(r)
                    if (r.x, r.width, r.color) == (line.start, line.thick, color)
                        && [start, top].contains(&(r.y + r.height)) =>
                {
                    Some((at, r.y + r.height))
                }
                _ => None,
            })
            .last();
        let (at, bottom) = found?;
        if bottom != top
            && let Some(Item::Rect(r)) = self.items.item_mut(at)
        {
            r.height = top - r.y;
        }
        Some(top)
    }

    /// Cuts the lines that a row, or a part of a row, drew from item `from` on at their
    /// junctions ([`Self::split_at_junctions`]) at their place `row` in the table, unless cell
    /// spacing gives each of its cells `slots` a box of its own. Gives the row's vertical lines for the row below, or none.
    pub(super) fn cut_at_junctions(
        &mut self,
        from: usize,
        row: RowLines<'_>,
        slots: &[Slot],
        part: &f_office_warnings::Name,
    ) -> Vec<LineAbove> {
        if slots.iter().all(|slot| slot.gaps.is_none()) {
            self.split_at_junctions(from, row, part)
        } else {
            self.draw_waves(from, part);
            Vec::new()
        }
    }

    /// Draws the lines of the cells `slots` of a part of a row that splits between pages, over
    /// `span` and as the part that ends the table or its page when `last` says so
    /// ([`Self::cell_borders`]). On a target that does (`PagePartJunctions::Cut`), cuts them at
    /// their junctions with the vertical lines `above` of the row above, which run on into the
    /// part, as a whole row's lines are ([`Self::cut_at_junctions`]), and gives the left edge
    /// and bottom of the part's vertical lines for the row below. Elsewhere leaves the lines
    /// whole and gives `None`.
    pub(super) fn part_borders(
        &mut self,
        slots: &[Slot],
        (span, last): ((RowTop, Length), bool),
        above: &[LineAbove],
        part: &f_office_warnings::Name,
    ) -> Option<Vec<LineAbove>> {
        let from = self.items.len();
        for slot in slots {
            self.cell_borders(slot, span, last);
        }
        decisions::page_part_junctions(&self.context.quirks).then(|| {
            let row = RowLines {
                above,
                band: None,
                foot: false,
                first: above.is_empty(),
            };
            self.cut_at_junctions(from, row, slots, part)
        })
    }

    /// Takes back the bottom border line that [`Self::bottom_line`] drew below `slot`'s cell
    /// at `y`, each of its rectangles that still stands among the border lines, so that the
    /// line of another border can stand there alone.
    pub(super) fn take_back_bottom_line(&mut self, slot: &Slot, y: Length) {
        if let Some(border) = slot.borders.bottom {
            for line in self.bottom_rects(slot, border, y) {
                if let Some(at) = self.items.place_of_line(&Item::Rect(line)) {
                    self.items.take_out(at);
                }
            }
        }
    }

    /// Each rectangle of the bottom border `border` of `slot`'s cell below `y`, on the
    /// device grid.
    fn bottom_rects(&self, slot: &Slot, border: Border, y: Length) -> Vec<Rect> {
        let (x0, x1) = Self::line_ends(slot);
        let (left, length) = (self.device.snap(x0), self.device.snap(x1 - x0));
        self.bottom_parts(border, y)
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                part_rect(
                    (border, index),
                    Point {
                        x: left,
                        y: part.start,
                    },
                    length,
                    part.thick,
                )
            })
            .collect()
    }

    /// Adds a border line from `start` that runs in `direction` for a length on the device
    /// grid, as wide as the target's quirk `TableLines` says.
    fn border_rect(&mut self, border: Border, start: Point, length: Length, direction: Direction) {
        let device = self.device;
        let number = self.items.len();
        for (index, (offset, thickness)) in border.lines().into_iter().enumerate() {
            let thick = device.table_line_thickness(thickness);
            let line = match direction {
                Direction::Down => {
                    let at = Point {
                        x: device.snap(start.x + offset),
                        y: device.snap(start.y),
                    };
                    part_rect((border, index), at, thick, device.snap(length))
                }
                Direction::Across => {
                    let at = Point {
                        x: device.snap(start.x),
                        y: device.snap(start.y + offset),
                    };
                    part_rect((border, index), at, device.snap(length), thick)
                }
            };
            self.push_line((border, number), line);
        }
    }

    /// Splits the lines that a row drew from item `from` on at their junctions, as Word draws
    /// them: each horizontal line runs between the junctions, each vertical line between them,
    /// and each junction is a square of its own, drawn once for every line that ends there and
    /// at least once. Two vertical lines that lie on each other are one line
    /// ([`drawn_once`]). A piece of a line that is to be drawn with dashes is drawn as its
    /// dashes from its left or top end ([`drawn_piece`]); a square is drawn whole. `above` holds
    /// the left edge and bottom of the vertical lines of the row above, which run on into this
    /// row. Gives the same for this row. A piece whose dashes would take the page beyond
    /// [`MAX_DASHED_PAGE_ITEMS`](crate::params::MAX_DASHED_PAGE_ITEMS) items is drawn whole,
    /// with the warning `limit-reached` for the table's part `part`, and so are all lines of a
    /// row whose edges a length does not reach ([`drawn_lines`]).
    pub(super) fn split_at_junctions(
        &mut self,
        from: usize,
        row: RowLines<'_>,
        part: &f_office_warnings::Name,
    ) -> Vec<LineAbove> {
        let all = self.items.len();
        self.split_lines_at_junctions((from, all), row, part)
    }

    /// The squares where the lines `horizontal` across and `vertical` down of a row meet at the
    /// place `row`, and, on a target whose lines nest, what the crossings draw that show more
    /// than one rectangle ([`crossings::cover_crossings`]).
    fn crossings(
        &self,
        (horizontal, vertical): (&[DrawnLine], &[DrawnLine]),
        row: RowLines<'_>,
    ) -> (Vec<Junction>, Vec<crossings::Drawn>) {
        let points: Vec<Point> = row.above.iter().map(|line| line.at).collect();
        let mut squares = junctions(horizontal, vertical, &points);
        let drawn = if decisions::nested_table_joints(&self.context.quirks) {
            crossings::cover_crossings((horizontal, vertical), row, &mut squares)
        } else {
            Vec::new()
        };
        (squares, drawn)
    }

    /// Splits the lines from item `from` on at their junctions, as
    /// [`Self::split_at_junctions`] does, where the items from `down` on are ends of vertical
    /// lines through a line across, which run down whatever their shape ([`by_direction`]).
    fn split_lines_at_junctions(
        &mut self,
        (from, down): (usize, usize),
        row: RowLines<'_>,
        part: &f_office_warnings::Name,
    ) -> Vec<LineAbove> {
        let items = self.items.placed(from..self.items.len());
        let Some(lines) = drawn_lines(items, |at| self.items.line_mark(at)) else {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: part.clone(),
                limit: crate::warnings::Limit::LineRange,
            });
            return Vec::new();
        };
        let (horizontal, vertical) = by_direction(lines, (from, down));
        let lead = decisions::closing_dash_lead(&self.context.quirks);
        let cell_cuts = decisions::cell_dash_cuts(&self.context.quirks, ())
            .map_or_else(Vec::new, |()| cell_cuts(&horizontal, &vertical, lead));
        let horizontal = joined(horizontal);
        let drawn = drawn_once(&vertical);
        let (squares, crossings) = self.crossings((&horizontal, &drawn), row);
        let mut boxes: Vec<_> = squares.iter().map(|square| square.edges).collect();
        boxes.extend(crossings.iter().map(|crossing| crossing.edges));
        let order = SquareOrder::of(boxes.clone());
        boxes.extend(cell_cuts.iter().map(|cell_cut| cell_cut.room.edges));
        boxes.extend(
            crossings
                .iter()
                .flat_map(|crossing| crossing.cuts.iter().copied()),
        );
        let dashed_order = SquareOrder::of(boxes);
        // The items of the page before the row's lines, for the limit of the dashes.
        let held = self.items.count_before(from);
        let mut pieces: Vec<Item> = Vec::new();
        // The items that the pieces so far paint, for the limit of the dashes.
        let mut painted_so_far = 0;
        let mut whole = false;
        // The lines that run on past a crossing show under the other lines, and the pieces of a
        // crossing's box in their order after all of them.
        let under = crossings.iter().flat_map(|crossing| &crossing.past);
        whole |= ink(under, (held, &mut painted_so_far), &mut pieces);
        for (lines, direction) in [(&horizontal, Direction::Across), (&drawn, Direction::Down)] {
            for line in lines {
                let order = if line.breaks() && direction == Direction::Across {
                    &dashed_order
                } else {
                    &order
                };
                for piece in cut(line.edges, order, direction) {
                    let piece = started(piece, (line, direction), (&cell_cuts, lead));
                    let (item, limited) = drawn_piece(
                        piece,
                        (line.dash, line.color),
                        direction,
                        held + painted_so_far,
                    );
                    whole |= limited;
                    painted_so_far += painted(&item);
                    pieces.push(item);
                }
            }
        }
        let inked = crossings.iter().flat_map(|crossing| &crossing.inked);
        whole |= ink(inked, (held, &mut painted_so_far), &mut pieces);
        if whole {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: part.clone(),
                limit: crate::warnings::Limit::DashedItems,
            });
        }
        // The junction squares, and the square of each cut at a cell, which has no sides and
        // keeps its line's color.
        for square in squares
            .iter()
            .chain(cell_cuts.iter().map(|cell_cut| &cell_cut.square))
        {
            let (waves, direction) = square.waves.unzip();
            let (item, _) = drawn_piece(
                square.edges,
                (waves, square.color),
                direction.unwrap_or(Direction::Across),
                held + painted_so_far,
            );
            pieces.extend(std::iter::repeat_n(item, square.count));
        }
        self.items.cut(from);
        self.items.extend_lines(pieces);
        LineAbove::all(&vertical)
    }

    /// Draws the lines from item `from` on that show waves as their waves, each in its place, in
    /// a table with cell spacing, whose lines are not split. A line whose waves would take the
    /// page beyond [`MAX_DASHED_PAGE_ITEMS`](crate::params::MAX_DASHED_PAGE_ITEMS) items stays
    /// whole, with the warning `limit-reached` for the table's part `part`.
    fn draw_waves(&mut self, from: usize, part: &f_office_warnings::Name) {
        let mut held = self.items.count_before(from);
        let mut whole = false;
        for at in from..self.items.len() {
            let dash = self.items.line_mark(at).dash;
            let Some(Item::Rect(rect)) = self.items.item(at) else {
                continue;
            };
            let edges = Edges::placed(rect.x, rect.y, rect.width, rect.height);
            let (Some(edges), Some(dash)) = (edges, dash.filter(|dash| !dash.breaks_line())) else {
                continue;
            };
            let (item, limited) =
                drawn_piece(edges, (Some(dash), rect.color), Direction::of(edges), held);
            whole |= limited;
            held += painted(&item);
            if let Some(line) = self.items.item_mut(at) {
                *line = item;
            }
        }
        if whole {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: part.clone(),
                limit: crate::warnings::Limit::DashedItems,
            });
        }
    }

    /// Adds one filled rectangle of a border, once: two cells side by side give the same line
    /// between them, and Word draws it once. Only the border lines on the items being filled
    /// count ([`PageItems`]). The line keeps the dashes of the border's style where the
    /// target draws a table's lines of a dash style as their dashes, and the side `number` of
    /// the lines that one side of a cell's border draws together, which the crossings of the
    /// lines read ([`crossings`]).
    fn push_line(&mut self, (border, number): (Border, usize), line: Rect) {
        self.push_marked_line((border, number), line, false);
    }

    /// Adds one filled rectangle of a border once, as [`Self::push_line`] does, marked as a
    /// line that closes a table or its part on a page where `closing` says so.
    fn push_marked_line(&mut self, (border, number): (Border, usize), line: Rect, closing: bool) {
        let line = Item::Rect(line);
        if !self.items.holds_line(&line) {
            let dash = decisions::table_dash(&self.context.quirks, border.dash);
            let side = Some((number, border));
            self.items.push_line(
                line,
                LineMark {
                    dash,
                    side,
                    closing,
                },
            );
        }
    }
}

/// Adds the items of the pieces `inks` of the crossings of a row to `pieces`, on a page with
/// `held` items before the row's lines, whose pieces so far paint `painted_so_far` items, which
/// it counts on. Says whether the limit of the page's dashes made a piece whole.
fn ink<'i>(
    inks: impl Iterator<Item = &'i Ink>,
    (held, painted_so_far): (usize, &mut usize),
    pieces: &mut Vec<Item>,
) -> bool {
    let mut whole = false;
    for ink in inks {
        let (dash, direction) = ink.dash.unzip();
        let (item, limited) = drawn_piece(
            ink.edges,
            (dash, ink.color),
            direction.unwrap_or(Direction::Across),
            held + *painted_so_far,
        );
        whole |= limited;
        *painted_so_far += painted(&item);
        pieces.push(item);
    }
    whole
}

/// The filled rectangle of a border line from `at`, `width` across and `height` down, in the
/// border's color as drawn.
fn line_rect(border: Border, at: Point, width: Length, height: Length) -> Rect {
    Rect {
        x: at.x,
        y: at.y,
        width,
        height,
        color: border.color.drawn(),
    }
}

/// The filled rectangle of the line `index` of a border, as [`line_rect`] gives that of a
/// border of one line, in the line's own color: a shade of the border's color in a 3-D style.
fn part_rect((border, index): (Border, usize), at: Point, width: Length, height: Length) -> Rect {
    Rect {
        color: part_color(border, index),
        ..line_rect(border, at, width, height)
    }
}

/// The color that the line `index` of a border is drawn in ([`Border::line_colors`]).
fn part_color(border: Border, index: usize) -> Rgb {
    (border.line_colors().get(index).copied()).unwrap_or_else(|| border.color.drawn())
}

/// The start on the device of a line `thick` wide that is centered on `center`: the center
/// rounded to the nearest dot, less half the line, with the extra dot of an odd width before
/// the center.
fn centered(device: &Device, center: Length, thick: Length) -> Length {
    around(device, device.snap(center), thick)
}

/// The start of a line `thick` wide around the dot `dot`, the extra dot of an odd width on the
/// left.
fn around(device: &Device, dot: Length, thick: Length) -> Length {
    let dots = device.count(thick, Rounding::TowardZero);
    dot - device.dots((dots + 1) / 2)
}

/// One line of a border across its width, on the device grid: where it starts and how thick it
/// is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LinePart {
    pub(super) start: Length,
    pub(super) thick: Length,
}

impl LinePart {
    /// Where the line ends: its start and its thickness.
    fn end(self) -> Length {
        self.start + self.thick
    }
}

/// A side of a cell: its left or its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CellSide {
    Left,
    Right,
}

/// An edge of the line on a side of a cell: the one toward the cell's inside or the one toward
/// its outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineEdge {
    Inner,
    Outer,
}

/// The side lines of a cell: the parts of its left and right lines as they are drawn
/// ([`vertical_parts`]), made once with the cell's slot. A side without a line has no parts.
/// They also hold where the cell's fill starts and ends between them on the device grid
/// ([`SideLines::fill`]), and the places on the device grid from which they are centered
/// ([`SideLines::centers`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SideLines {
    left: Vec<LinePart>,
    right: Vec<LinePart>,
    fill: (Length, Length),
    centers: (Length, Length),
}

impl SideLines {
    /// The side lines of `slot`'s cell on `device`, from its left and right borders on its
    /// grid lines, and the ends of its fill on the device grid: on each side, the place from
    /// which a line on that grid line is centered under `TableLines::RoundsCenters`
    /// ([`line_place`]), moved toward the cell's inside by half the width of the cell's own
    /// border on that side rounded down to whole twips (none without a border of its own), and
    /// rounded to the device grid as that line's center is ([`center_dot`]).
    pub(super) fn of(device: &Device, slot: &Slot) -> Self {
        let parts = |border: Option<Border>, x| {
            border.map_or_else(Vec::new, |border| vertical_parts(device, border, x, slot))
        };
        let inset = |border: Option<Border>| {
            width(border)
                .div_toward_zero(2)
                .down_to_whole(Length::UNITS_PER_TWIP)
        };
        let fill_end = |x, inset| center_dot(device, slot, line_place(slot, x) + inset);
        Self {
            left: parts(slot.borders.left, slot.left),
            right: parts(slot.borders.right, slot.right),
            fill: (
                fill_end(slot.left, inset(slot.own_borders.left)),
                fill_end(slot.right, -inset(slot.own_borders.right)),
            ),
            centers: (
                fill_end(slot.left, Length::ZERO),
                fill_end(slot.right, Length::ZERO),
            ),
        }
    }

    /// The left and right places from which lines on the cell's grid lines are centered, on
    /// the device grid: the ends of its fill before half its own borders' widths move them in.
    pub(super) const fn centers(&self) -> (Length, Length) {
        self.centers
    }

    /// The left and right x of the cell's fill on the device grid, as [`SideLines::of`] makes
    /// them.
    pub(super) const fn fill(&self) -> (Length, Length) {
        self.fill
    }

    /// The parts of the line on `side`.
    pub(super) fn parts(&self, side: CellSide) -> &[LinePart] {
        match side {
            CellSide::Left => &self.left,
            CellSide::Right => &self.right,
        }
    }

    /// The edge `edge` of the line on `side`, or `None` when the side has no line: the right
    /// edge of the left line's rightmost part and the left edge of the right line's leftmost
    /// part inside, and the other two outside.
    pub(super) fn edge(&self, side: CellSide, edge: LineEdge) -> Option<Length> {
        let parts = self.parts(side).iter();
        match (side, edge) {
            (CellSide::Left, LineEdge::Inner) | (CellSide::Right, LineEdge::Outer) => {
                parts.map(|part| part.end()).max()
            }
            (CellSide::Left, LineEdge::Outer) | (CellSide::Right, LineEdge::Inner) => {
                parts.map(|part| part.start).min()
            }
        }
    }
}

/// The place from which a line whose middle lies at `middle` is centered under
/// `TableLines::RoundsCenters`: measured from the column edge rounded to the device grid
/// (`slot.rounding`), and moved right by what the table's grid shift gains in whole twips
/// (`slot.twip_rest`).
fn line_place(slot: &Slot, middle: Length) -> Length {
    middle + slot.twip_rest - slot.rounding.unwrap_or(Length::ZERO)
}

/// The dot of a line's center `center` under `TableLines::RoundsCenters`: the nearest dot, an
/// exact half up, or down for a center left of the dot `slot.halves_away_from`.
fn center_dot(device: &Device, slot: &Slot, center: Length) -> Length {
    match slot.halves_away_from {
        Some(edge) if center < edge => device.snap_half_down(center),
        _ => device.snap(center),
    }
}

/// The start and the width of each line of a vertical border on the grid line `x`, on the
/// device grid, as the target's quirk `TableLines` says. Under `RoundsStarts`, the border
/// at the table's left edge, and every border of a centered or right-aligned table, is
/// centered on its grid line, and each of its lines is then rounded to the device grid;
/// inside a left-aligned table, each line of a border is centered on its own place
/// measured from the text column's edge rounded to the device grid, and then rounded.
/// Under `RoundsCenters`, each line is centered on its own place, measured in a
/// left-aligned table from the text column's edge rounded to the device grid, a half down,
/// or in a centered table under `CenteredTableLines::FromOuterEdge` from the outer edge of
/// its left border rounded to the device grid, and moved right by what the table's grid
/// shift gains in whole twips, or before mode 15 under
/// `CenteredTableLinesBefore15::FromColumnEdge` from the text column's edge rounded to the
/// device grid, and moved left by the half twip of an odd free width; the
/// center is then rounded to the device grid, an exact half up, or down for a center left
/// of the column edge's dot. Of a line an odd number of device dots wide, the extra unit
/// lies on the left. A border that the device places as one line
/// ([`Device::whole_table_border`]) is placed so, as one line of all its parts on the
/// border's middle, and its lines lie in it one after the other.
fn vertical_parts(device: &Device, border: Border, x: Length, slot: &Slot) -> Vec<LinePart> {
    let left = x - border.width.div_toward_zero(2);
    // The start of a line `thick` wide whose middle lies at `middle` and whose exact start lies
    // at `exact`.
    let start_of = |middle: Length, exact: Length, thick: Length| {
        let around_center = || {
            around(
                device,
                center_dot(device, slot, line_place(slot, middle)),
                thick,
            )
        };
        device
            .centered_table_line(around_center)
            .unwrap_or_else(|| match slot.rounding {
                Some(rounding) if x != slot.edge => centered(device, middle - rounding, thick),
                _ => device.snap(exact),
            })
    };
    if let Some(parts) = device.whole_table_border(&border) {
        let middle = left + border.width.div_toward_zero(2);
        let whole: Length = parts.iter().copied().sum();
        return whole_parts(start_of(middle, left, whole), &parts);
    }
    border
        .lines()
        .into_iter()
        .map(|(offset, thickness)| {
            let thick = device.table_line_thickness(thickness);
            let middle = left + offset + thickness.div_toward_zero(2);
            LinePart {
                start: start_of(middle, left + offset, thick),
                thick,
            }
        })
        .collect()
}

/// The lines of a border that the device places as one line from `start`
/// ([`Device::whole_table_border`]), whose parts on the device are `parts`, a line, a gap, a
/// line and so on: the lines one after the other with their gaps between them.
fn whole_parts(start: Length, parts: &[Length]) -> Vec<LinePart> {
    parts
        .iter()
        .scan(start, |at, thick| {
            let line = LinePart {
                start: *at,
                thick: *thick,
            };
            *at += *thick;
            Some(line)
        })
        .step_by(2)
        .collect()
}

/// A drawn line: its edges, its color, the dashes that it is to be drawn with, the number and
/// border of the side of a cell's border whose lines it is among, if any, and whether it closes
/// a table or its part on a page ([`LineMark`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrawnLine {
    edges: Edges<Length>,
    color: Rgb,
    dash: Option<DashStyle>,
    side: Option<(usize, Border)>,
    closing: bool,
}

impl DrawnLine {
    /// Whether the line is drawn as dashes ([`DashStyle::breaks_line`]).
    fn breaks(&self) -> bool {
        self.dash.is_some_and(DashStyle::breaks_line)
    }

    /// The style of the waves that the line shows, if any: of a line that lies as a solid one.
    fn waves(&self) -> Option<DashStyle> {
        self.dash.filter(|dash| !dash.breaks_line())
    }
}

/// A cut of a dashed line across where it passes from one cell to the next ([`cell_cuts`]): the
/// room that [`cut`] cuts the line at, and the square drawn for it, at whose end the piece after
/// the pass starts ([`started`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellCut {
    room: Junction,
    square: Junction,
}

/// A junction square: its edges, its color, the style and the direction of the waves of the line
/// that it belongs to, if that line shows any, and how many times it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Junction {
    edges: Edges<Length>,
    color: Rgb,
    waves: Option<(DashStyle, Direction)>,
    count: usize,
}

/// The lines across and the lines down of `lines`, the rectangles of the items from `from` on
/// in their order: a rectangle before item `down` runs as its shape says ([`Direction::of`]),
/// and one from `down` on runs down, as the end of a vertical line through a line across that
/// can be wider than that line is high.
fn by_direction(
    lines: Vec<DrawnLine>,
    (from, down): (usize, usize),
) -> (Vec<DrawnLine>, Vec<DrawnLine>) {
    let mut across = Vec::new();
    let mut down_lines = Vec::new();
    for (at, line) in (from..).zip(lines) {
        if at < down && Direction::of(line.edges) == Direction::Across {
            across.push(line);
        } else {
            down_lines.push(line);
        }
    }
    (across, down_lines)
}

/// The rectangles of `items`, each with the dashes and the side of the mark that `mark` gives
/// for its place, or `None` when anything else is among them or a rectangle's edge lies beyond
/// the range of a length. The lines of a row are only rectangles ([`Layout::push_line`]), so
/// only an edge beyond the range gives `None`.
fn drawn_lines<'i>(
    items: impl Iterator<Item = (usize, &'i Item)>,
    mark: impl Fn(usize) -> LineMark,
) -> Option<Vec<DrawnLine>> {
    items
        .map(|(at, item)| match item {
            Item::Rect(r) => {
                let LineMark {
                    dash,
                    side,
                    closing,
                } = mark(at);
                Some(DrawnLine {
                    edges: Edges::placed(r.x, r.y, r.width, r.height)?,
                    color: r.color,
                    dash,
                    side,
                    closing,
                })
            }
            _ => None,
        })
        .collect()
}

/// Joins the horizontal lines that continue each other, as the top lines of cells side by
/// side do, into one line. A line of a side of several lines joins only one of a side that draws
/// the same lines, so that the lines of a side stay as long as each other.
fn joined(mut lines: Vec<DrawnLine>) -> Vec<DrawnLine> {
    lines.sort_by_key(|line| (line.edges.top, line.edges.bottom, line.edges.left));
    let alike = |one: &DrawnLine, other: &DrawnLine| match (one.side, other.side) {
        (Some((_, one)), Some((_, other))) => {
            one == other || [one, other].iter().all(|side| side.lines().len() == 1)
        }
        _ => true,
    };
    let mut out: Vec<DrawnLine> = Vec::new();
    for line in lines {
        let b = line.edges;
        match out.last_mut() {
            Some(last)
                if (last.color, last.dash, last.closing)
                    == (line.color, line.dash, line.closing)
                    && (last.edges.top, last.edges.bottom) == (b.top, b.bottom)
                    && b.left <= last.edges.right
                    && alike(last, &line) =>
            {
                last.edges.right = last.edges.right.max(b.right);
            }
            _ => out.push(line),
        }
    }
    out
}

/// The vertical lines of a row with each line that lies on another one, at the same place, as
/// wide and in the same color, taken into the first as one line over both lengths, in the order
/// of the first lines. In a table's last row, the two cells beside a vertical line each give
/// it, and a cell with a bottom border ends it where its bottom line ends, a cell without one
/// at the row's bottom: the two lines differ in length, so [`Layout::push_line`] keeps both,
/// and Word draws one line.
fn drawn_once(lines: &[DrawnLine]) -> Vec<DrawnLine> {
    let mut out: Vec<DrawnLine> = Vec::new();
    // The places in `out` of the lines with each left and right edge, color and dashes.
    let mut alike: HashMap<_, Vec<usize>> = HashMap::new();
    for &line in lines {
        let b = line.edges;
        let places = alike
            .entry((b.left, b.right, line.color, line.dash))
            .or_default();
        let on = places
            .iter()
            .filter_map(|&at| out.get(at).map(|o| (at, o.edges)))
            .find(|(_, o)| b.top < o.bottom && o.top < b.bottom);
        if let Some(o) = on.and_then(|(at, _)| out.get_mut(at)) {
            o.edges.top = o.edges.top.min(b.top);
            o.edges.bottom = o.edges.bottom.max(b.bottom);
        } else {
            places.push(out.len());
            out.push(line);
        }
    }
    out
}

/// Takes out the pieces of the lines of a right border (its `parts`) that lie beside a band
/// from `y0` to `y1`, among the items from `from`, and returns them, cut at `y1`, for painting
/// after the band. The pieces below `y1` stay in place. A piece that goes out whole leaves its
/// place empty ([`PageItems::take_out`]).
fn lift(
    items: &mut PageItems,
    from: usize,
    parts: &[LinePart],
    (y0, y1): (Length, Length),
) -> Vec<Item> {
    let mut lifted = Vec::new();
    for index in from..items.len() {
        let Some(Item::Rect(r)) = items.item(index) else {
            continue;
        };
        let (top, bottom) = (r.y, r.y + r.height);
        if !parts.contains(&LinePart {
            start: r.x,
            thick: r.width,
        }) || top >= y1
            || bottom <= y0
        {
            continue;
        }
        let cut = bottom.min(y1);
        lifted.push(Item::Rect(Rect {
            height: cut - top,
            ..r.clone()
        }));
        if cut < bottom {
            if let Some(Item::Rect(r)) = items.item_mut(index) {
                r.y = cut;
                r.height = bottom - cut;
            }
        } else {
            items.take_out(index);
        }
    }
    lifted
}

/// The cuts of the dashed lines across `horizontal`, as the cells of a row draw them, where one
/// cell's line passes on into the next cell's with no line of `vertical` down between them:
/// for each such pass, a room that starts at the next cell's line and is as long as the line is
/// wide, which [`cut`] cuts the lines at, and the square drawn once for it in the line's color:
/// the room itself, or on a line that closes a table or its part on a page, the room `lead`
/// further left where the target draws it so. A pass is also where the next cell's line starts
/// after the line before it ends, by less than the line is wide, as the rounded ends of two
/// cells' lines can leave.
fn cell_cuts(
    horizontal: &[DrawnLine],
    vertical: &[DrawnLine],
    lead: Option<Length>,
) -> Vec<CellCut> {
    let mut lines: Vec<DrawnLine> = horizontal
        .iter()
        .copied()
        .filter(DrawnLine::breaks)
        .collect();
    lines.sort_by_key(|line| (line.edges.top, line.edges.bottom, line.edges.left));
    lines
        .windows(2)
        .filter_map(|pair| {
            let [before, after] = pair else {
                return None;
            };
            let (a, b) = (before.edges, after.edges);
            let thick = b.height();
            let continues = (before.color, before.dash) == (after.color, after.dash)
                && (a.top, a.bottom) == (b.top, b.bottom)
                && a.left < b.left
                && b.left < a.right + thick;
            let room = Edges {
                right: b.left + thick,
                ..b
            };
            // A line down within a line's width of the pass meets the line there already.
            let crossed = vertical.iter().any(|v| {
                let v = v.edges;
                v.left < room.right
                    && v.right > room.left - thick
                    && v.top < room.bottom
                    && v.bottom > room.top
            });
            let room = Junction {
                edges: room,
                color: after.color,
                waves: None,
                count: 1,
            };
            let shift = lead.filter(|_| after.closing).unwrap_or(Length::ZERO);
            let square = Junction {
                edges: Edges {
                    left: room.edges.left - shift,
                    right: room.edges.right - shift,
                    ..room.edges
                },
                ..room
            };
            (continues && !crossed).then_some(CellCut { room, square })
        })
        .collect()
}

/// Where the piece `piece` of `line`, which runs in `direction`, starts. A piece of a dashed line
/// across that starts after the room of a cut at a pass `cuts` starts at the end of the cut's
/// square. A piece that starts at the own end of a line that closes a table or its part on a
/// page, dashed or not, starts `lead` further left, where the target starts it so. Every other
/// piece starts where it is cut.
fn started(
    piece: Edges<Length>,
    (line, direction): (&DrawnLine, Direction),
    (cuts, lead): (&[CellCut], Option<Length>),
) -> Edges<Length> {
    if direction != Direction::Across {
        return piece;
    }
    let after_cut = cuts.iter().find(|cell_cut| {
        let room = cell_cut.room.edges;
        (room.right, room.top, room.bottom) == (piece.left, piece.top, piece.bottom)
    });
    let left = match (after_cut, lead) {
        (Some(cell_cut), _) => cell_cut.square.edges.right,
        (None, Some(lead)) if line.closing && piece.left == line.edges.left => piece.left - lead,
        (None, _) => piece.left,
    };
    Edges { left, ..piece }
}

/// The squares where horizontal and vertical lines meet, each with the number of times Word
/// draws it: once for each line that ends there, and at least once. A vertical line whose left
/// edge and top are in `above` runs on from the row above.
fn junctions(horizontal: &[DrawnLine], vertical: &[DrawnLine], above: &[Point]) -> Vec<Junction> {
    let mut squares: Vec<Junction> = Vec::new();
    let mut seen = HashSet::new();
    for line in horizontal {
        let h = line.edges;
        for down in vertical {
            let v = down.edges;
            let j = Edges {
                left: h.left.max(v.left),
                top: h.top.max(v.top),
                right: h.right.min(v.right),
                bottom: h.bottom.min(v.bottom),
            };
            if j.right <= j.left
                || j.bottom <= j.top
                || !seen.insert((j.left, j.top, j.right, j.bottom))
            {
                continue;
            }
            let h_ends = j.left <= h.left || j.right >= h.right;
            let runs_on = above.contains(&Point {
                x: v.left,
                y: v.top,
            });
            let v_ends = (j.top <= v.top && !runs_on) || j.bottom >= v.bottom;
            let ends = usize::from(h_ends) + usize::from(v_ends);
            squares.push(Junction {
                edges: j,
                color: line.color,
                waves: line.waves().map(|style| {
                    // The waves of a line down show where it runs on or the line across ends.
                    let shows_down = (down.waves(), down.color) == (Some(style), line.color)
                        && (h_ends || !v_ends);
                    let direction = if shows_down {
                        Direction::Down
                    } else {
                        Direction::Across
                    };
                    (style, direction)
                }),
                count: ends.max(1),
            });
        }
    }
    squares
}

/// The squares where the lines of a row meet, as [`cut`] reads them: down by their tops and
/// across by their left edges, with the height of the highest and the width of the widest.
struct SquareOrder {
    down: Vec<Edges<Length>>,
    across: Vec<Edges<Length>>,
    height: Length,
    width: Length,
}

impl SquareOrder {
    fn of(mut down: Vec<Edges<Length>>) -> Self {
        let mut across = down.clone();
        down.sort_unstable_by_key(|j| j.top);
        across.sort_unstable_by_key(|j| j.left);
        let most = |size: fn(Edges<Length>) -> Length| {
            down.iter().copied().map(size).max().unwrap_or(Length::ZERO)
        };
        let (height, width) = (most(Edges::height), most(Edges::width));
        Self {
            down,
            across,
            height,
            width,
        }
    }

    /// The squares that can lie on the line `b` that runs in `direction`: for a line across,
    /// those whose top is above its bottom and less than the highest square's height above
    /// its top, and for a line down the same across.
    fn near(&self, b: Edges<Length>, direction: Direction) -> &[Edges<Length>] {
        let (order, size, start, end, first): (_, _, _, _, fn(&Edges<Length>) -> Length) =
            match direction {
                Direction::Across => (&self.down, self.height, b.top, b.bottom, |j| j.top),
                Direction::Down => (&self.across, self.width, b.left, b.right, |j| j.left),
            };
        let from = order.partition_point(|j| first(j) + size <= start);
        let to = order.partition_point(|j| first(j) < end);
        order.get(from..to.max(from)).unwrap_or_default()
    }
}

/// The pieces of a line `b` that runs in `direction` between the squares on it, along its
/// length.
fn cut(b: Edges<Length>, squares: &SquareOrder, direction: Direction) -> Vec<Edges<Length>> {
    let mut gaps: Vec<(Length, Length)> = squares
        .near(b, direction)
        .iter()
        .copied()
        .filter(|j| j.left < b.right && j.right > b.left && j.top < b.bottom && j.bottom > b.top)
        .map(|j| span(j, direction))
        .collect();
    gaps.sort_unstable();
    let (start, end) = span(b, direction);
    let mut spans = Vec::new();
    let mut at = start;
    for (g0, g1) in gaps {
        if g0 > at {
            spans.push((at, g0.min(end)));
        }
        at = at.max(g1);
    }
    if at < end {
        spans.push((at, end));
    }
    spans
        .into_iter()
        .map(|span| along(b, span, direction))
        .collect()
}

/// The row-level geometry shared by the cell-spacing gutters of one row.
#[derive(Clone, Copy)]
struct GutterBand {
    top: Length,
    content_bottom: Length,
    sy0: Length,
    sy1: Length,
    min_left: Length,
    max_right: Length,
    outer_left: Length,
    outer_right: Length,
    row_continues: bool,
    color: Rgb,
}

/// Where a side line of a table with cell spacing is cut for the part of it that one call of
/// [`Layout::table_outline`] draws: the part above the place or the part from it down.
#[derive(Clone, Copy, Debug)]
enum SideCut {
    Above(Length),
    Below(Length),
}

/// The far edge on `device` of the lines of `border` drawn starting at `start`.
fn border_drawn_end(device: &Device, border: Border, start: Length) -> Length {
    border
        .lines()
        .into_iter()
        .map(|(offset, thick)| device.snap(start + offset) + device.table_line_thickness(thick))
        .max()
        .unwrap_or_else(|| device.snap(start))
}

/// A single solid line of a cell's own box and its thickness on the device.
#[derive(Clone, Copy)]
struct BoxLine {
    border: Border,
    thick: Length,
}

/// Where the table's own lines beside a row of a table with cell spacing lie
/// ([`Layout::outline_frame`]).
struct OutlineFrame {
    /// The table's own lines beside the row, the line above it and the line below it where the
    /// outline closes there, each in its shade.
    lines: Sides<Option<Border>>,
    /// The left and right ends of the lines across.
    across: (Length, Length),
    /// The places that the left and the right line are centered on.
    centers: (Length, Length),
    /// The row's top, on its dot where `on_dots` holds.
    top: Length,
    /// The bottom of the spacing below the cells' boxes.
    bottom: Length,
    /// The text tops of the cells beside the left and the right line, where those are cut.
    cuts: [Length; 2],
    /// Whether the cells' boxes touch and their lines lie by their inner edges.
    on_dots: bool,
    /// When the lines across are painted beside the side lines.
    order: AcrossOrder,
    /// The top of the line that closes the table or its part on the page below the row.
    closing_top: Length,
    /// The row's index, the cell spacing, the line above the row as the table sets it and where
    /// the outline ends, which the fills of the spacing take ([`Layout::table_gutters`]).
    gutters: (usize, Length, Option<Border>, OutlineEnd),
}

impl OutlineFrame {
    /// The places on the dots of `device` where the pieces of the outline lie, as its whole
    /// lines would: the lines across from the left end, the right line's left edge, and the side
    /// lines from the top down `length`, with the line below's top at `bottom_line`.
    fn place(&self, device: &Device, length: Length, bottom_line: Length) -> BoxPlace {
        let (x0, x1) = self.across;
        let left = device.snap(x0);
        let right = left + device.snap(x1 - x0);
        let right_line = self.lines.right.map_or(right, |border| {
            device.snap(self.centers.1 - border.width.div_toward_zero(2))
        });
        let top = device.snap(self.top);
        BoxPlace {
            left,
            right,
            top,
            bottom: top + device.snap(length),
            right_line,
            bottom_line,
        }
    }
}

/// Where the lines of a cell's own box lie: the box's outer edges, and the left edge of its
/// right line and the top edge of its bottom line.
#[derive(Clone, Copy)]
struct BoxPlace {
    left: Length,
    right: Length,
    top: Length,
    bottom: Length,
    right_line: Length,
    bottom_line: Length,
}

impl BoxPlace {
    /// The height `at` within the box: no higher than its top and no lower than its bottom.
    fn down_to(&self, at: Length) -> Length {
        at.clamp(self.top, self.bottom)
    }

    /// The box on the dots of `device` where its whole lines lie: its left and top edges and the
    /// edges of its right and bottom lines on their nearest dots, and its right and bottom edges
    /// its width and height, each on whole dots, from its left and top edges.
    fn snapped(&self, device: &Device) -> Self {
        let left = device.snap(self.left);
        let top = device.snap(self.top);
        Self {
            left,
            right: left + device.snap(self.right - self.left),
            top,
            bottom: top + device.snap(self.bottom - self.top),
            right_line: device.snap(self.right_line),
            bottom_line: device.snap(self.bottom_line),
        }
    }

    /// The box from `left` to `right` across and from `top` to `bottom` down, each line of
    /// `borders` inside its edge.
    fn new(
        (borders, (left, right)): (&Sides<Option<Border>>, (Length, Length)),
        (top, bottom): (Length, Length),
    ) -> Self {
        Self {
            left,
            right,
            top,
            bottom,
            right_line: right - width(borders.right),
            bottom_line: bottom - width(borders.bottom),
        }
    }

    /// Moves each line that `edges` places to its inner edge, with its thickness outward, and
    /// the box's edge to the line's outer edge.
    fn take_inner_edges(&mut self, edges: &Sides<Option<(Length, Length)>>) {
        if let Some((at, thick)) = edges.left {
            self.left = at - thick;
        }
        if let Some((at, thick)) = edges.right {
            (self.right_line, self.right) = (at, at + thick);
        }
        if let Some((at, thick)) = edges.top {
            self.top = at - thick;
        }
        if let Some((at, thick)) = edges.bottom {
            (self.bottom_line, self.bottom) = (at, at + thick);
        }
    }
}

/// The inner edge of each single side line of a cell's own box, the edge toward the cell's
/// content, with the line's thickness on `device`, in a table whose cell spacing is zero, for a
/// box of the cell `margins` whose exact edges lie at `left` and `right` across, and whose row
/// runs down from `top` to `bottom`, with the widths of the table's own lines above the box,
/// `opening`, and below it, `closing` (zero where none).
///
/// Each line's inner edge lies its side's margin, rounded to the nearest whole dots, outside the
/// edge of the cell's text on the dots, but the line stays inside the box: its outer edge lies
/// no further out than the box edge's nearest dot, a half up. Across, each edge of the box goes
/// to whole twips, a half up, and the edge of the text, the line's width and the margin inside
/// that edge, rounds to the nearest dot, a half up. Down, the row's top and the outer edge of the
/// table's line below the box go to their nearest dots, a half up, and the box lies inside the
/// table's lines above and below; the top of the text lies the line's own width and the top
/// margin below the box's top, and the bottom of the text the line's own width and the bottom
/// margin above the box's bottom, each rounded to the nearest dot, a half toward the content.
/// The line keeps its thickness on the device outward from its inner edge.
fn inner_edges(
    device: &Device,
    (borders, margins): (&Sides<Option<Border>>, &Sides<Length>),
    (left, right): (Length, Length),
    (top, bottom): (Length, Length),
    (opening, closing): (Length, Length),
) -> Sides<Option<(Length, Length)>> {
    let single = |border: Option<Border>| {
        border
            .filter(|border| border.lines().len() == 1)
            .map(|border| (border.width, device.table_line_thickness(border.width)))
    };
    let twips = |v: Length| v.nearest_whole(Length::UNITS_PER_TWIP);
    let (m, on_dots) = (margins, |margin: Length| device.snap(margin));
    let (left, right) = (twips(left), twips(right));
    let (top, foot) = (
        device.snap(top) + opening,
        device.snap(bottom + closing) - closing,
    );
    Sides {
        left: single(borders.left).map(|(width, thick)| {
            let text = device.snap(left + width + m.left);
            (
                (text - on_dots(m.left)).max(device.snap(left) + thick),
                thick,
            )
        }),
        right: single(borders.right).map(|(width, thick)| {
            let text = device.snap(right - width - m.right);
            (
                (text + on_dots(m.right)).min(device.snap(right) - thick),
                thick,
            )
        }),
        top: single(borders.top).map(|(width, thick)| {
            let text = device.snap(top + width + m.top);
            ((text - on_dots(m.top)).max(device.snap(top) + thick), thick)
        }),
        bottom: single(borders.bottom).map(|(width, thick)| {
            let text = device.snap_half_down(foot - width - m.bottom);
            (
                (text + on_dots(m.bottom)).min(device.snap(foot) - thick),
                thick,
            )
        }),
    }
}

#[cfg(test)]
mod tests;
