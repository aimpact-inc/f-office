//! The clips of table cells: the rectangle outside which what a cell draws shows nothing, on a
//! target that cuts it there (quirk `CellClip`).

use std::cmp::Reverse;
use std::iter::Peekable;
use std::ops::Range;
use std::vec;

use f_office_paint::{Group, GroupClip, GroupPlaces, Item};
use f_office_units::{Edges, Length};

use super::borders::{CellSide, LineEdge, RowTop};
use super::merges::Open;
use super::{Shape, Slot};
use crate::layout::page_items::ItemPlaces;
use crate::layout::{Layout, decisions};

/// The clip of the rectangle `rect` of a cell on the page, as a group of the page's items
/// takes it. A rectangle without area gives a clip without area, which shows nothing.
fn group_clip(rect: Edges<Length>) -> GroupClip {
    let (left, right) = (rect.left.min(rect.right), rect.left.max(rect.right));
    let height = (rect.bottom - rect.top).max(Length::ZERO);
    GroupClip::rect(left, rect.top, right - left, height)
}

/// The intersection of two clip rectangles, clamped to zero width/height when disjoint.
fn intersect_rect(a: Edges<Length>, b: Edges<Length>) -> Edges<Length> {
    let left = a.left.max(b.left);
    let right = a.right.min(b.right).max(left);
    let top = a.top.max(b.top);
    let bottom = a.bottom.min(b.bottom).max(top);
    Edges {
        left,
        top,
        right,
        bottom,
    }
}

/// Whether `item` is an inline raster picture emitted by picture layout: a bare `Item::Image`, or
/// a page-placed clip group holding only raster picture items. Metafile groups
/// (`GroupPlaces::Own`) stay inside `Group::of_cell` so metafiles containing text keep their text
/// box and cell clips unchanged.
fn is_raster_picture_item(item: &Item) -> bool {
    match item {
        Item::Image(_) => true,
        Item::Group(group) if group.places == GroupPlaces::Page => {
            !group.items.is_empty() && group.items.iter().all(is_raster_picture_item)
        }
        _ => false,
    }
}

/// The clip of a merged region's first cell, before the row that ends the region gives its
/// bottom: the page that the region starts on, its text/fill clip rectangle (when not a spaced
/// table), and its picture clip rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RegionClip {
    page: usize,
    rect: Option<Edges<Length>>,
    picture_rect: Edges<Length>,
}

impl Layout<'_> {
    /// Snaps all four edges of `rect` onto the target device grid.
    fn snapped_edges(&self, rect: Edges<Length>) -> Edges<Length> {
        Edges {
            left: self.device.snap(rect.left),
            top: self.device.snap(rect.top),
            right: self.device.snap(rect.right),
            bottom: self.device.snap(rect.bottom),
        }
    }

    /// Adds the clip of each cell of row `index` whose row ends here, from the row's `top`,
    /// the top of its cells below their top lines `inner` and its `bottom`, with the items of
    /// each cell as `laid` gives them, on a target that cuts what a cell draws: the clip of
    /// each cell outside a merged region, and that of each region in `closed`, which the row
    /// ends, when the region started on this page. A cell of turned text gets none; a cell of a
    /// table with cell spacing clips its inline pictures at its inner box without changing text
    /// clips.
    pub(super) fn clip_row(
        &mut self,
        (shape, index): (&Shape, usize),
        (slots, laid): (&[Slot], &[(Range<usize>, Length)]),
        (top, inner, bottom): (RowTop, Length, Length),
        closed: &[Open],
    ) {
        let Some(slots) = decisions::clipped_cells(&self.context.quirks, slots) else {
            return;
        };
        for (slot, (items, _)) in slots.iter().zip(laid) {
            if !slot.upright() || slot.merged_above() || slot.merged_below {
                continue;
            }
            self.clip_cell((shape, index), slot, items.clone(), (top, inner, bottom));
        }
        let page = self.output.pages.len();
        for open in closed {
            let Some(clip) = open.clip.filter(|clip| clip.page == page) else {
                continue;
            };
            let last = slots
                .iter()
                .find(|slot| slot.first == open.first && slot.merged_above());
            if let Some(slot) = last {
                let (rect, picture_rect) =
                    self.closed_region_rects((shape, index), slot, (top, inner, bottom), clip);
                self.items.clip_cell(open.items.clone(), rect, picture_rect);
            }
        }
    }

    /// Adds the clip of the upright cell `slot` of row `index`, outside every merged region,
    /// whose content is `items`, in a row from `top`, whose cells' top lines end at `inner`,
    /// down to `bottom`.
    pub(super) fn clip_cell(
        &mut self,
        (shape, index): (&Shape, usize),
        slot: &Slot,
        items: Range<usize>,
        (top, inner, bottom): (RowTop, Length, Length),
    ) {
        let (rect, picture_rect) = self.cell_clip_rects((shape, index), slot, (top, inner, bottom));
        self.items.clip_cell(items, rect, picture_rect);
    }

    /// Computes `(text_and_fill_rect, device_snapped_picture_rect)` for a single upright cell.
    fn cell_clip_rects(
        &self,
        (shape, index): (&Shape, usize),
        slot: &Slot,
        (top, inner, bottom): (RowTop, Length, Length),
    ) -> (Option<Edges<Length>>, Edges<Length>) {
        if let Some(gaps) = slot.gaps {
            let inner_box = self.cell_box_inner(slot, gaps, (top.at, inner, bottom));
            (None, self.snapped_edges(inner_box))
        } else {
            let rect = Edges {
                bottom: self.clip_bottom((shape, index), slot, bottom),
                ..self.clip_sides(slot, (top, inner))
            };
            (Some(rect), self.snapped_edges(rect))
        }
    }

    /// Computes `(text_and_fill_rect, device_snapped_picture_rect)` for a merged region closing at
    /// row `index`.
    fn closed_region_rects(
        &self,
        (shape, index): (&Shape, usize),
        slot: &Slot,
        (top, inner, bottom): (RowTop, Length, Length),
        clip: RegionClip,
    ) -> (Option<Edges<Length>>, Edges<Length>) {
        if let Some(gaps) = slot.gaps {
            let end = self
                .cell_box_inner(slot, gaps, (top.at, inner, bottom))
                .bottom;
            let picture_rect = Edges {
                bottom: self.device.snap(end),
                ..clip.picture_rect
            };
            (None, picture_rect)
        } else {
            let bottom_edge = self.clip_bottom((shape, index), slot, bottom);
            let rect = clip.rect.map(|r| Edges {
                bottom: bottom_edge,
                ..r
            });
            let picture_rect = Edges {
                bottom: self.device.snap(bottom_edge),
                ..clip.picture_rect
            };
            (rect, picture_rect)
        }
    }

    /// The clip of the merged region that `slot` starts in a row from `top`, whose cells' top
    /// lines end at `inner`, on a target that cuts what a cell draws.
    pub(super) fn region_clip(
        &self,
        slot: &Slot,
        (top, inner): (RowTop, Length),
    ) -> Option<RegionClip> {
        decisions::clipped_cells(&self.context.quirks, slot)
            .filter(|slot| slot.upright())
            .map(|slot| {
                let (rect, picture_rect) = if let Some(gaps) = slot.gaps {
                    let inner_box = self.cell_box_inner(slot, gaps, (top.at, inner, inner));
                    (None, self.snapped_edges(inner_box))
                } else {
                    let sides = self.clip_sides(slot, (top, inner));
                    (Some(sides), self.snapped_edges(sides))
                };
                RegionClip {
                    page: self.output.pages.len(),
                    rect,
                    picture_rect,
                }
            })
    }

    /// The sides of the clip of `slot`'s cell but its bottom, in a row from `top` whose cells'
    /// top lines end at `inner`: across, the inner edges of the cell's lines as they are
    /// drawn, or its grid lines where it has none; down, the top of its text area when it has
    /// a top margin, else the inner edge of its top line, or the row's top.
    fn clip_sides(&self, slot: &Slot, (top, inner): (RowTop, Length)) -> Edges<Length> {
        let left = slot.sides.edge(CellSide::Left, LineEdge::Inner);
        let right = slot.sides.edge(CellSide::Right, LineEdge::Inner);
        let line = (slot.borders.top).map_or(top.at, |border| self.top_line_end(border, top));
        Edges {
            left: left.unwrap_or(slot.left),
            top: if slot.margins.top > Length::ZERO {
                inner + slot.margins.top
            } else {
                line
            },
            right: right.unwrap_or(slot.right),
            bottom: line,
        }
    }

    /// The bottom of the clip of `slot`'s cell in row `index`, which ends at `bottom`: the top
    /// of the line that the cell draws below itself, in the last row and above no cell, as it
    /// is drawn; else, with a line below the cell, where the next row's top line starts, on the
    /// device grid; and without a line, the row's bottom itself, off the device grid, as Word's
    /// clips show.
    fn clip_bottom(&self, (shape, index): (&Shape, usize), slot: &Slot, bottom: Length) -> Length {
        let Some(border) = slot.borders.bottom else {
            return bottom;
        };
        let last = index + 1 == shape.grid.table.rows.len() && !shape.grid.continues_after();
        let drawn = (last || shape.grid.open_below(index, slot)).then(|| {
            self.bottom_parts(border, bottom)
                .into_iter()
                .map(|part| part.start)
                .min()
        });
        drawn.flatten().unwrap_or_else(|| self.device.snap(bottom))
    }
}

/// A cell's clip: the items of its content among the items being filled, its text/fill clip
/// rectangle (`None` for a table with cell spacing), and its device-snapped picture clip
/// rectangle.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cell {
    items: Range<usize>,
    rect: Option<Edges<Length>>,
    picture_rect: Edges<Length>,
}

/// The cell clip list: the clip of each cell laid out on the page being filled, with the items
/// of its content, and the items of the floating drawings anchored in cells, which no cell
/// clip cuts: a drawing in front of the text lies above all the page's items, as the page's
/// own drawings in front of the text do, on every target and in a cell with no clip too, and
/// one behind the text keeps its place. Like the border line list, it follows the items: a cut
/// of the items drops the clips and drawings that reach past the cut, and items that move down
/// move the clips that hold them. A row's trial takes back the clips that it added ([`super::super::columns::RowMark`]). When the page's items are taken, each
/// cell's items become one group of the page's items under its clip, the inner cells of a
/// nested table first ([`Self::apply`]). The part of a cell of a row that splits keeps the
/// page's list while it fills its own, and the clips of such a part are dropped: the parts on
/// later pages show uncut.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct CellClips {
    cells: Vec<Cell>,
    /// The items of each floating drawing anchored in a cell.
    drawings: Vec<CellDrawing>,
}

/// A floating drawing anchored in a cell: its items, and whether it lies in front of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CellDrawing {
    items: Range<usize>,
    front: bool,
}

impl CellClips {
    /// An empty list.
    pub(in crate::layout) const fn new() -> Self {
        Self {
            cells: Vec::new(),
            drawings: Vec::new(),
        }
    }

    /// The count of the clips, which a row mark keeps.
    pub(in crate::layout) const fn count(&self) -> usize {
        self.cells.len()
    }

    /// Drops the clips added after the first `count`, when a row is laid out again.
    pub(in crate::layout) fn truncate(&mut self, count: usize) {
        self.cells.truncate(count);
    }

    /// Adds the clip of a cell whose content is `items`: `rect` for its text and fills (`None` in
    /// tables with cell spacing), and `picture_rect` (snapped to the device grid) for its inline
    /// pictures.
    pub(in crate::layout) fn push(
        &mut self,
        items: Range<usize>,
        rect: Option<Edges<Length>>,
        picture_rect: Edges<Length>,
    ) {
        if !items.is_empty() {
            self.cells.push(Cell {
                items,
                rect,
                picture_rect,
            });
        }
    }

    /// Notes the items of a floating drawing anchored in a cell, which no cell clip cuts, and
    /// whether it lies in front of the text.
    pub(in crate::layout) fn drawing(&mut self, items: Range<usize>, front: bool) {
        if !items.is_empty() {
            self.drawings.push(CellDrawing { items, front });
        }
    }

    /// Drops the clips and drawings that reach past `len`, when the items are cut to `len`.
    pub(in crate::layout) fn cut(&mut self, len: usize) {
        self.cells.retain(|cell| cell.items.end <= len);
        self.drawings.retain(|drawing| drawing.items.end <= len);
    }

    /// Moves down by `dy` the clip of each cell whose items lie in `range`, when those items
    /// move down.
    pub(in crate::layout) fn moved(&mut self, range: &Range<usize>, dy: Length) {
        for cell in &mut self.cells {
            if range.start <= cell.items.start && cell.items.end <= range.end {
                if let Some(rect) = &mut cell.rect {
                    rect.top += dy;
                    rect.bottom += dy;
                }
                cell.picture_rect.top += dy;
                cell.picture_rect.bottom += dy;
            }
        }
    }

    /// Puts the items of each cell into groups of the page's items under the cell's clip, in
    /// one walk of `items`, and empties the list. A cell inside another, in a nested table,
    /// makes its groups inside the groups of the cell around it. A floating drawing anchored in
    /// a cell stays out of every group. An inline picture inside one or more open cells closes
    /// the open cell groups around it and is wrapped in a `GroupPlaces::Page` clip equal to the
    /// intersection of the open cells' device-snapped picture rectangles (without the writer's
    /// cell-clip page offset). The list names places of entries, and `starts` gives the index in
    /// `items` of the first item of each entry, and last the count of the items. Gives the
    /// page's items with the **item places** of `items`.
    pub(in crate::layout) fn apply(
        &mut self,
        items: Vec<Item>,
        starts: &[usize],
    ) -> (Vec<Item>, ItemPlaces) {
        let (cells, drawings) = self.walk_order(starts);
        let count = items.len();
        let mut walk = Walk {
            out: Vec::with_capacity(count),
            open: Vec::new(),
            cells: cells.into_iter().peekable(),
            drawings: drawings.into_iter().peekable(),
            alone_to: 0,
            lifted: false,
            front: Vec::new(),
            places: ItemPlaces::default(),
            taken_alone: false,
        };
        for (at, item) in items.into_iter().enumerate() {
            walk.reach(at);
            walk.take(at, item);
        }
        while !walk.open.is_empty() {
            walk.close();
        }
        walk.note_place(count);
        walk.out.append(&mut walk.front);
        (walk.out, walk.places)
    }

    /// Empties the list, and gives its cells and drawings as ranges of the items that `starts`
    /// places, in the order in which a walk of the items meets them. The cells come by their
    /// start, the longer of two with one start first, and of two with one range the later one
    /// first, around the earlier one; a cell or a drawing without items is left out. The
    /// drawings come by their start.
    fn walk_order(&mut self, starts: &[usize]) -> (Vec<Cell>, Vec<CellDrawing>) {
        let among =
            |places: &Range<usize>| Some(*starts.get(places.start)?..*starts.get(places.end)?);
        let mut cells: Vec<(usize, Cell)> = std::mem::take(&mut self.cells)
            .into_iter()
            .enumerate()
            .filter_map(|(order, cell)| {
                let items = among(&cell.items).filter(|items| !items.is_empty())?;
                Some((
                    order,
                    Cell {
                        items,
                        rect: cell.rect,
                        picture_rect: cell.picture_rect,
                    },
                ))
            })
            .collect();
        cells.sort_by_key(|(order, cell)| {
            (cell.items.start, Reverse(cell.items.end), Reverse(*order))
        });
        let mut drawings: Vec<CellDrawing> = std::mem::take(&mut self.drawings)
            .into_iter()
            .filter_map(|drawing| {
                Some(CellDrawing {
                    items: among(&drawing.items).filter(|items| !items.is_empty())?,
                    front: drawing.front,
                })
            })
            .collect();
        drawings.sort_by_key(|drawing| drawing.items.start);
        (cells.into_iter().map(|(_, cell)| cell).collect(), drawings)
    }
}

/// A cell that the walk of [`CellClips::apply`] is in: the start and the end of its items, its
/// text/fill clip (`None` for a spaced table), its device-snapped picture clip, its items since
/// its group last opened, and whether it made a group already.
struct OpenCell {
    start: usize,
    end: usize,
    rect: Option<Edges<Length>>,
    picture_rect: Edges<Length>,
    run: Vec<Item>,
    grouped: bool,
}

impl OpenCell {
    /// The group of the cell's items since its group last opened, if it has a text/fill clip and
    /// any items, and opens the group again.
    fn group(&mut self) -> Option<Item> {
        let rect = self.rect?;
        (!self.run.is_empty()).then(|| {
            self.grouped = true;
            Item::Group(Group::of_cell(
                std::mem::take(&mut self.run),
                group_clip(rect),
            ))
        })
    }

    /// Whether the cell's next group holds each of its items alone: it made no group before,
    /// and each of its items joined its run, none in a group of a cell inside it or alone.
    fn whole(&self) -> bool {
        !self.grouped && self.run.len() == self.end - self.start
    }
}

/// The walk of [`CellClips::apply`]: the page's items so far, the cells open where it stands,
/// the innermost last, the cells and the floating drawings that it has not reached yet, the
/// end of the drawing whose items stand alone and whether they go in front, the items of the
/// drawings in front of the text, which come after all the others, the **item places** of the
/// places outside every cell group so far, and whether the item last taken joined the page's
/// items alone, outside every cell group.
struct Walk {
    out: Vec<Item>,
    open: Vec<OpenCell>,
    cells: Peekable<vec::IntoIter<Cell>>,
    drawings: Peekable<vec::IntoIter<CellDrawing>>,
    alone_to: usize,
    lifted: bool,
    front: Vec<Item>,
    places: ItemPlaces,
    taken_alone: bool,
}

impl Walk {
    /// Comes to the item `at`: ends the cells that end before it, notes its place when it lies
    /// outside every cell group, opens the cells that start at it, and passes the drawings that start
    /// before it.
    fn reach(&mut self, at: usize) {
        while self.open.last().is_some_and(|cell| cell.end <= at) {
            self.close();
        }
        self.note_place(at);
        while let Some(cell) = self.cells.next_if(|cell| cell.items.start <= at) {
            self.open.push(OpenCell {
                start: cell.items.start,
                end: cell.items.end,
                rect: cell.rect,
                picture_rect: cell.picture_rect,
                run: Vec::new(),
                grouped: false,
            });
        }
        while self
            .drawings
            .next_if(|drawing| drawing.items.start < at)
            .is_some()
        {}
    }

    /// Takes `item`, the item `at`: an item of a floating drawing in front of the text stands
    /// alone after all the page's items, whether a cell clip holds it or not; an item of a
    /// floating drawing behind the text in the innermost open cell stands alone in its place; an
    /// inline picture inside open cells stands alone wrapped in a `GroupPlaces::Page` clip equal
    /// to the intersection of the open cells' picture rectangles; and any other item joins the
    /// innermost open cell with a text/fill clip.
    fn take(&mut self, at: usize, item: Item) {
        self.taken_alone = false;
        if at >= self.alone_to {
            let innermost_end = self.open.last().map(|cell| cell.end);
            let drawing = self.drawings.next_if(|drawing| {
                drawing.items.start == at
                    && (drawing.front || innermost_end.is_some_and(|end| drawing.items.end <= end))
            });
            if let Some(drawing) = drawing {
                (self.alone_to, self.lifted) = (drawing.items.end, drawing.front);
            } else if !self.open.is_empty() && is_raster_picture_item(&item) {
                self.lifted = false;
                let clipped = self.clip_picture(item);
                self.stand_alone(clipped);
                return;
            } else {
                self.taken_alone = self.outside_cell_groups();
                self.push(item);
                return;
            }
        }
        self.stand_alone(item);
    }

    /// Notes the place `at` among the **item places** when it lies outside every cell group
    /// and no drawing's items that stand alone reach past it.
    fn note_place(&mut self, at: usize) {
        if self.outside_cell_groups() && at >= self.alone_to {
            self.places.note(at, self.out.len(), self.taken_alone);
        }
    }

    /// Wraps `item` in a `GroupPlaces::Page` clip equal to the intersection of all open cells'
    /// device-snapped picture rectangles.
    fn clip_picture(&self, item: Item) -> Item {
        let Some(first) = self.open.first() else {
            return item;
        };
        let rect = self
            .open
            .iter()
            .skip(1)
            .fold(first.picture_rect, |acc, cell| {
                intersect_rect(acc, cell.picture_rect)
            });
        Item::Group(Group::of_page(vec![item], group_clip(rect)))
    }

    /// Puts `item`, which stands alone, after the items of the page when it belongs to a
    /// drawing in front of the text, and otherwise after the groups of the open cells so far.
    fn stand_alone(&mut self, item: Item) {
        if self.lifted {
            self.front.push(item);
        } else {
            self.close_runs();
            self.out.push(item);
        }
    }

    /// Adds `item` to the group of the innermost open cell with a text/fill clip, or to the
    /// page's items.
    fn push(&mut self, item: Item) {
        match self.open.iter_mut().rev().find(|cell| cell.rect.is_some()) {
            Some(cell) => cell.run.push(item),
            None => self.out.push(item),
        }
    }

    /// Ends the innermost open cell: its group joins the group of the cell around it, or the
    /// page's items, where the **item places** note it when it holds each of the cell's items.
    fn close(&mut self) {
        let Some(mut cell) = self.open.pop() else {
            return;
        };
        let whole = cell.whole();
        if let Some(group) = cell.group() {
            if whole && self.outside_cell_groups() {
                self.places.note_cell(cell.start..cell.end, self.out.len());
            }
            self.push(group);
        }
    }

    /// Whether the walk stands outside every cell group: no open cell has a text/fill clip,
    /// whose group would take the next item. A cell of a table with cell spacing has none, so
    /// its items, other than its inline pictures, join the page's items one by one.
    fn outside_cell_groups(&self) -> bool {
        self.open.iter().all(|cell| cell.rect.is_none())
    }

    /// Closes the groups of all the open cells, the innermost first, each into the group of
    /// the cell around it, before an item that stands alone.
    fn close_runs(&mut self) {
        let mut inner = None;
        for cell in self.open.iter_mut().rev() {
            if cell.rect.is_some() {
                cell.run.extend(inner.take());
                inner = cell.group();
            }
        }
        self.out.extend(inner);
    }
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Group, GroupPlaces, Image, ImageItem, Item, Rect, Rgb};
    use f_office_units::{Edges, Length};

    use super::{CellClips, ItemPlaces, group_clip, intersect_rect};

    fn fill(y: i64) -> Item {
        Item::Rect(Rect {
            x: Length::ZERO,
            y: Length::from_units(y),
            width: Length::from_units(1),
            height: Length::from_units(1),
            color: Rgb::BLACK,
        })
    }

    fn rect(top: i64) -> Edges<Length> {
        Edges {
            left: Length::ZERO,
            top: Length::from_units(top),
            right: Length::from_units(10),
            bottom: Length::from_units(top + 10),
        }
    }

    fn picture(y: i64) -> Item {
        Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::from_units(y),
            width: Length::from_units(1),
            height: Length::from_units(1),
            clip: None,
            turn: None,
            image: Image::new(Vec::new()),
        })
    }

    /// The items as a tree of their `y`, with a cell group as `[...]`, a page-placed picture
    /// group as `(...)`, and a picture as its `y` after `p`.
    fn shape(items: &[Item]) -> String {
        items
            .iter()
            .map(|item| match item {
                Item::Rect(r) => r.y.units().to_string(),
                Item::Image(i) => format!("p{}", i.y.units()),
                Item::Group(g) if g.places == GroupPlaces::Page => format!("({})", shape(&g.items)),
                Item::Group(g) => format!("[{}]", shape(&g.items)),
                _ => "?".to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The items of an outer cell 1..9 with a nested cell 3..5 and a floating drawing at 6, and
    /// a second cell 9..10, after one fill before them, grouped under the cells' clips, with
    /// their item places and the clips after their groups.
    fn nested_cells_with_a_drawing() -> (Vec<Item>, ItemPlaces, CellClips) {
        let items: Vec<Item> = (0..10).map(fill).collect();
        let mut clips = CellClips::new();
        clips.push(3..5, Some(rect(3)), rect(3));
        clips.drawing(6..7, false);
        clips.push(1..9, Some(rect(1)), rect(1));
        clips.push(9..10, Some(rect(9)), rect(9));
        let starts: Vec<usize> = (0..=items.len()).collect();
        let (items, places) = clips.apply(items, &starts);
        (items, places, clips)
    }

    #[test]
    fn groups_each_cell_with_its_nested_cells_inside_and_leaves_its_drawings_out() {
        let (items, places, clips) = nested_cells_with_a_drawing();
        assert_eq!(shape(&items), "0 [1 2 [3 4] 5] 6 [7 8] [9]");
        assert_eq!(clips, CellClips::new());
        // Only the item before the cells keeps a place of its own, and the places before the
        // first cell and after the last stand before and after their groups.
        assert_eq!(places.finished(0..1), Some(0..1));
        assert_eq!(places.finished(1..1), Some(1..1));
        assert_eq!(places.finished(1..2), None);
        assert_eq!(places.finished(9..10), None);
        assert_eq!(places.finished(10..10), Some(5..5));
    }

    /// The last cell's group holds its item alone; the outer cell's items lie in two groups
    /// around its drawing, and the nested cell's group lies in the outer cell's.
    #[test]
    fn a_cell_has_the_place_of_its_group_when_the_group_holds_each_of_its_items_alone() {
        let (_, places, _) = nested_cells_with_a_drawing();
        assert_eq!(places.cell_group(&(9..10)), Some(4));
        assert_eq!(places.cell_group(&(1..9)), None);
        assert_eq!(places.cell_group(&(3..5)), None);
    }

    #[test]
    fn clips_cell_pictures_in_page_groups_with_nested_intersection() {
        let items: Vec<Item> = vec![fill(0), fill(1), picture(2), fill(3), picture(4)];
        let mut clips = CellClips::new();
        // A nested cell 1..3 that holds a picture, in an outer cell 0..5 that ends with one.
        clips.push(1..3, Some(rect(1)), rect(1));
        clips.push(0..5, Some(rect(0)), rect(0));
        let starts: Vec<usize> = (0..=items.len()).collect();
        let (items, _) = clips.apply(items, &starts);
        assert_eq!(shape(&items), "[0 [1]] (p2) [3] (p4)");
        let Item::Group(nested_pic) = &items[1] else {
            panic!("expected page clip group for nested cell picture");
        };
        assert_eq!(nested_pic.places, GroupPlaces::Page);
        assert_eq!(
            nested_pic.clip,
            Some(group_clip(intersect_rect(rect(0), rect(1))))
        );
        let Item::Group(outer_pic) = &items[3] else {
            panic!("expected page clip group for outer cell picture");
        };
        assert_eq!(outer_pic.places, GroupPlaces::Page);
        assert_eq!(outer_pic.clip, Some(group_clip(rect(0))));
    }

    #[test]
    fn spaced_cell_clips_only_pictures_and_leaves_floating_pictures_unclipped() {
        let items: Vec<Item> = vec![fill(0), picture(1), picture(2)];
        let mut clips = CellClips::new();
        clips.push(0..3, None, rect(2));
        clips.drawing(2..3, true);
        let starts: Vec<usize> = (0..=items.len()).collect();
        let (items, _) = clips.apply(items, &starts);
        assert_eq!(shape(&items), "0 (p1) p2");
    }

    /// Three cells of a table with cell spacing, of two items, a picture and two items, between
    /// two items outside the table: the items of the cells join the page one by one at their
    /// places, and only the picture's clip group ends a stretch of places.
    #[test]
    fn the_items_of_a_spaced_cell_keep_their_places_on_the_page() {
        let items: Vec<Item> = vec![
            fill(0),
            fill(1),
            fill(2),
            picture(3),
            fill(4),
            fill(5),
            fill(6),
        ];
        let mut clips = CellClips::new();
        clips.push(1..3, None, rect(1));
        clips.push(3..4, None, rect(3));
        clips.push(4..6, None, rect(4));
        let starts: Vec<usize> = (0..=items.len()).collect();
        let (items, places) = clips.apply(items, &starts);
        assert_eq!(shape(&items), "0 1 2 (p3) 4 5 6");
        assert_eq!(places.finished(1..3), Some(1..3));
        assert_eq!(places.finished(4..6), Some(4..6));
        assert_eq!(places.finished(3..4), None);
        assert_eq!(places.cell_group(&(1..3)), None);
    }

    /// Two cells, the second with a floating drawing at its start.
    fn two_cells() -> CellClips {
        let mut clips = CellClips::new();
        clips.push(4..6, Some(rect(0)), rect(0));
        clips.push(7..10, Some(rect(0)), rect(0));
        clips.drawing(7..8, false);
        clips
    }

    #[test]
    fn moves_the_clip_of_a_cell_whose_items_move() {
        let mut clips = two_cells();
        clips.moved(&(0..6), Length::from_units(5));
        let rects: Vec<_> = clips.cells.iter().map(|cell| cell.rect).collect();
        assert_eq!(rects, [Some(rect(5)), Some(rect(0))]);
        let pic_rects: Vec<_> = clips.cells.iter().map(|cell| cell.picture_rect).collect();
        assert_eq!(pic_rects, [rect(5), rect(0)]);
    }

    #[test]
    fn groups_the_items_of_the_entries_at_a_cell_s_places() {
        // Four entries: an item, a fills entry of two items, an empty place and an item.
        let items: Vec<Item> = (0..4).map(fill).collect();
        let starts = [0, 1, 3, 3, 4];
        let mut clips = CellClips::new();
        clips.push(1..3, Some(rect(1)), rect(1));
        clips.push(3..4, Some(rect(3)), rect(3));
        let (items, _) = clips.apply(items, &starts);
        assert_eq!(shape(&items), "0 [1 2] [3]");
    }

    #[test]
    fn nests_the_earlier_of_two_cells_with_one_range_in_the_later() {
        let items: Vec<Item> = (0..2).map(fill).collect();
        let mut clips = CellClips::new();
        clips.push(0..2, Some(rect(0)), rect(0));
        clips.push(0..2, Some(rect(5)), rect(5));
        let starts: Vec<usize> = (0..=items.len()).collect();
        let inner = Item::Group(Group::of_cell(items.clone(), group_clip(rect(0))));
        let outer = Item::Group(Group::of_cell(vec![inner], group_clip(rect(5))));
        assert_eq!(clips.apply(items, &starts).0, [outer]);
    }

    #[test]
    fn leaves_a_drawing_at_a_cell_s_first_item_out_of_its_group() {
        let items: Vec<Item> = (0..4).map(fill).collect();
        let mut clips = CellClips::new();
        clips.push(1..4, Some(rect(1)), rect(1));
        clips.drawing(1..3, false);
        let starts: Vec<usize> = (0..=items.len()).collect();
        assert_eq!(shape(&clips.apply(items, &starts).0), "0 1 2 [3]");
    }

    #[test]
    fn puts_a_drawing_in_front_of_the_text_of_a_cell_after_all_the_page_s_items() {
        let items: Vec<Item> = (0..7).map(fill).collect();
        let mut clips = CellClips::new();
        // A drawing in front of the text at 2..4 in a cell 1..5, and a second cell 5..7 below
        // it: the drawing comes last, and the first cell's group stays whole.
        clips.push(1..5, Some(rect(1)), rect(1));
        clips.drawing(2..4, true);
        clips.push(5..7, Some(rect(5)), rect(5));
        let starts: Vec<usize> = (0..=items.len()).collect();
        assert_eq!(shape(&clips.apply(items, &starts).0), "0 [1 4] [5 6] 2 3");
    }

    #[test]
    fn puts_a_drawing_in_front_of_the_text_last_without_a_cell_clip() {
        // A target that cuts no cell: a drawing in front of the text at 1..3 comes after the
        // page's items, and one behind the text at 4..5 keeps its place.
        let items: Vec<Item> = (0..6).map(fill).collect();
        let mut clips = CellClips::new();
        clips.drawing(1..3, true);
        clips.drawing(4..5, false);
        let starts: Vec<usize> = (0..=items.len()).collect();
        assert_eq!(shape(&clips.apply(items, &starts).0), "0 3 4 5 1 2");
    }

    #[test]
    fn leaves_out_a_drawing_without_items() {
        // A drawing at the place 2, whose entry holds no item, makes the cell's third item, at
        // the next place, stand alone no more than any other item of the cell.
        let items: Vec<Item> = (0..4).map(fill).collect();
        let mut clips = CellClips::new();
        clips.push(0..5, Some(rect(0)), rect(0));
        clips.drawing(2..3, false);
        let starts = [0, 1, 2, 2, 3, 4];
        assert_eq!(shape(&clips.apply(items, &starts).0), "[0 1 2 3]");
    }

    #[test]
    fn follows_cuts_of_the_items_and_of_a_row_s_trial() {
        let mut clips = two_cells();
        clips.cut(9);
        assert_eq!((clips.count(), clips.drawings.len()), (1, 1));
        clips.truncate(0);
        assert_eq!(clips.count(), 0);
    }
}
