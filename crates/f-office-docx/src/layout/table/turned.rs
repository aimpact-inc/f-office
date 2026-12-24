//! The text of a table cell with a turned text direction (`w:textDirection` of `btLr` or
//! `tbRl`).

use super::{Slot, align};
use crate::grid::TextObject;
use crate::layout::{
    CellPlace, Column, Layout, LineTurn, PlacedLine, TurnedGlyphs, Within, decisions,
};
use crate::table::{TextDirection, VerticalAlign};
use f_office_paint::{FillRule, GroupPlaces, Item, PathCommand, PathItem, Point, Turn};
use f_office_units::Length;

/// The turn of the text that reads from bottom to top: a step along a line goes up the page,
/// and a step down a glyph goes right.
pub(in crate::layout) const UP: Turn = Turn {
    xx: 0,
    yx: -Turn::SCALE,
    xy: Turn::SCALE,
    yy: 0,
};

/// The turn of the text that reads from top to bottom: a step along a line goes down the page,
/// and a step down a glyph goes left.
pub(in crate::layout) const DOWN: Turn = Turn {
    xx: 0,
    yx: Turn::SCALE,
    xy: -Turn::SCALE,
    yy: 0,
};

impl Layout<'_> {
    /// Lays out the turned cells of a row from `top` to `bottom` ([`Self::turned_content`]).
    pub(super) fn turned_contents(&mut self, slots: &[Slot], (top, bottom): (Length, Length)) {
        for slot in slots.iter().filter(|slot| slot.turned()) {
            self.turned_content(slot, (top, bottom));
        }
    }

    /// Lays out the content of a turned cell of a row from `top` to `bottom`, the row's top
    /// below its border and its bottom: upright, in a frame as wide as the row is high less the
    /// cell's top and bottom margins and as high as the cell's text is wide, aligned across the
    /// frame as the cell's vertical alignment says, then turned onto the cell. The lines run
    /// along the cell's height and stack across it, past its sides where they do not fit. The
    /// records of the turned lines keep the places of the frame, with the frame's turn onto the
    /// page.
    pub(super) fn turned_content(&mut self, slot: &Slot, (top, bottom): (Length, Length)) {
        let (turn, glyphs) = match slot.cell.direction {
            TextDirection::Upright => return,
            TextDirection::BottomToTop => (UP, TurnedGlyphs::WithLine),
            TextDirection::TopToBottom => (DOWN, TurnedGlyphs::WithLine),
            TextDirection::EastAsianTopToBottom => (DOWN, TurnedGlyphs::EastAsianUpright),
        };
        let upright = slot.column(&self.context.quirks);
        let (left, across) = (upright.left, upright.width);
        let row_top = top + slot.margins.top;
        let along = (bottom - slot.margins.bottom - row_top).max(Length::ZERO);
        let dots = self.turned_dots(turn, slot.align());
        // For text that reads up, the frame's top side turns to the cell's text start.
        let frame_top = self.turned_frame_top(row_top, left, dots);
        let (start, lines) = (self.items.len(), self.output.placed.len());
        // The frame keeps the edge of the page's column, from which the cells after it take
        // their text edges.
        let origin = self.column.origin;
        let outer_column = std::mem::replace(
            &mut self.column,
            Column {
                width: along,
                within: Within::TurnedFrame(dots, turn, glyphs),
                origin,
                cell_box: None,
                ..upright.clone()
            },
        );
        self.move_to(frame_top);
        // The frame's top carries the side on which the fixed-point sum of the cell's text side
        // lies, so that a line's place exactly half a dot past a whole dot rounds as that sum.
        self.y_rest = self.turned_side_rest(&upright, dots);
        self.previous = None;
        // A turned cell lays out in an unrotated frame whose coordinates are not in page space,
        // so outer wrap squares and bands do not apply inside it.
        let outer_floor = self.cell_floor.replace(super::CellFloor::Clear);
        let outer_place = self.cell_place.replace(CellPlace {
            table: self.table_number,
            row: slot.row + 1,
            column: slot.first + 1,
        });
        let prev_style = self.cell_prev_style(slot);
        let outer_prev_style = std::mem::replace(&mut self.cell_prev_style, prev_style);
        let outer_start = std::mem::replace(&mut self.cell_start, crate::layout::CellStart::Top);
        let outer_squares = std::mem::take(&mut self.squares);
        let outer_bands = std::mem::take(&mut self.bands);
        // A cell that hides its end-of-cell mark leaves out an empty unnumbered last paragraph.
        self.blocks(self.cell_shown_blocks(slot.cell));
        self.squares = outer_squares;
        self.bands = outer_bands;
        self.cell_floor = outer_floor;
        self.cell_place = outer_place;
        self.cell_prev_style = outer_prev_style;
        self.cell_start = outer_start;
        self.column = outer_column;
        let previous = self.previous.take();
        let next_style = self.cell_next_style(slot);
        let after = previous
            .filter(|p| p.keeps_after_at_cell_end(&self.context.quirks))
            .filter(|p| !p.drops_after_before(next_style))
            .map_or(Length::ZERO, |p| p.after);
        let used = self.y - frame_top + after;
        let room = across + self.turned_far_margin_extra(slot, turn);
        let down = align(slot.align(), room - used);
        // The frame's top side lies at the cell's text start for text that reads up, and at
        // its text end for text that reads down; its start lies at the cell's bottom or top.
        let origin = if turn == UP {
            (left, bottom - slot.margins.bottom)
        } else {
            (left + across, row_top)
        };
        let from = (left, frame_top - down);
        let images = if decisions::upright_picture(&self.context.quirks, ()).is_some() {
            TurnedImages::MoveUpright
        } else {
            TurnedImages::KeepPlace
        };
        for item in self.items.items_mut_from(start) {
            turn_item(item, (from, origin), turn, images);
        }
        // Lines on the page's dots take the place across that the writer writes for a text
        // object's start there.
        if dots {
            let object = TextObject::of(&self.device);
            for item in self.items.items_mut_from(start) {
                write_across(item, &object);
            }
        }
        let placed = self.output.placed.get_mut(lines..).unwrap_or_default();
        turn_lines(placed, (from, origin), turn);
    }

    /// Extra room across a turned cell on its far side (the right side for `btLr`, the left side
    /// for `tbRl`) in compatibility modes before `TURNED_FAR_MARGIN_MODE`, where Word omits the
    /// far-side cell margin beyond half the far-side border width (or the full far-side margin in
    /// spaced tables).
    fn turned_far_margin_extra(&self, slot: &Slot, turn: Turn) -> Length {
        if self.context.settings.mode_rules.keeps_turned_far_margin() {
            return Length::ZERO;
        }
        let (margin, border) = if turn == UP {
            (slot.margins.right, slot.borders.right)
        } else {
            (slot.margins.left, slot.borders.left)
        };
        if slot.gaps.is_some() {
            margin
        } else {
            let half_line = super::width(border).div_toward_zero(2);
            (margin - half_line).max(Length::ZERO)
        }
    }

    /// Whether the lines of a turned cell whose text turns by `turn` and that is aligned as
    /// `align` says lie on the page's dots across the page: where the target puts them there
    /// ([`decisions::page_dots_turn`]), for text that reads up in a cell aligned to the top;
    /// every other turned cell's lines lie on the frame's dots.
    fn turned_dots(&self, turn: Turn, align: Option<VerticalAlign>) -> bool {
        decisions::page_dots_turn(&self.context.quirks, turn)
            .is_some_and(|turn| turn == UP && matches!(align, Some(VerticalAlign::Top) | None))
    }

    /// The height rest that the top of a turned cell's frame carries: where its lines lie on
    /// the page's dots, one part of a half-EMU to the side on which the fixed-point sum of the
    /// cell's text side lies from the exact side (`Device::parts_side`), so that a place of a
    /// line exactly half a dot past a whole dot takes the dot that the sum gives; none for other
    /// frames, and none where the device does not sum the side in fixed point.
    fn turned_side_rest(&self, upright: &Column, dots: bool) -> i64 {
        let Within::Cell(parts, _) = upright.within else {
            return 0;
        };
        let inner = parts.inner;
        if !dots {
            return 0;
        }
        let (side, origin) = (upright.left, self.column.origin);
        self.device.parts_side(origin, side - inner - origin, inner)
    }

    /// The top of a turned cell's upright frame for a row whose text starts at `row_top`, when
    /// the frame's top side turns to `side` across the page and its lines lie on the page's dots
    /// where `dots`: the row's top for lines on the frame's dots, and for lines on the page's
    /// the place at or above it that lies as far into a dot as `side`, so that the frame's whole
    /// dots turn into whole dots of the page.
    fn turned_frame_top(&self, row_top: Length, side: Length, dots: bool) -> Length {
        if dots {
            let across = row_top - side;
            row_top - (across - self.device.floor(across))
        } else {
            row_top
        }
    }
}

/// Moves each glyph of an item that turned onto the page, across the page, to where `object`'s
/// writer writes a text object's start at the glyph's place: the glyphs of a turned line share
/// one place across.
fn write_across(item: &mut Item, object: &TextObject) {
    match item {
        Item::Glyphs(run) => {
            for glyph in &mut run.glyphs {
                glyph.x = object.written_start_of(glyph.x);
            }
        }
        Item::Group(group) => {
            for item in &mut group.items {
                write_across(item, object);
            }
        }
        Item::Rect(_) | Item::Path(_) | Item::Gradient(_) | Item::Tiling(_) | Item::Image(_) => {}
    }
}

/// Moves a point `(x, y)` of the upright frame that starts at `from` to the page: its offset
/// from `from` turned by `turn` and added to `to`.
fn turn_point(
    (x, y): (Length, Length),
    ((fx, fy), (tx, ty)): Places,
    turn: Turn,
) -> (Length, Length) {
    let scale = i128::from(Turn::SCALE);
    let (dx, dy) = (i128::from((x - fx).units()), i128::from((y - fy).units()));
    let rx =
        f_office_units::div_round_i128(dx * i128::from(turn.xx) + dy * i128::from(turn.xy), scale);
    let ry =
        f_office_units::div_round_i128(dx * i128::from(turn.yx) + dy * i128::from(turn.yy), scale);
    (
        tx + Length::from_units(i64::try_from(rx).unwrap_or(0)),
        ty + Length::from_units(i64::try_from(ry).unwrap_or(0)),
    )
}

/// Turns each of `points` of the upright frame onto the page ([`turn_point`]).
fn turn_points<'a>(
    points: impl Iterator<Item = &'a mut f_office_paint::Point>,
    places: Places,
    turn: Turn,
) {
    for point in points {
        (point.x, point.y) = turn_point((point.x, point.y), places, turn);
    }
}

/// The start of an upright frame and the place on the page that it moves to.
pub(in crate::layout) type Places = ((Length, Length), (Length, Length));

/// Records on each of `lines` of an upright frame that `places` and `turn` move the frame onto
/// the page.
pub(in crate::layout) fn turn_lines(lines: &mut [PlacedLine], places: Places, turn: Turn) {
    for line in lines {
        let own = line.text.turn.as_deref().copied();
        line.text.turn = Some(Box::new(turn_frame(own, places, turn)));
    }
}

/// The turn of a line of the upright frame that `places` and `turn` move onto the page, which
/// lay in a frame of its own that `own` moved into this frame, if it did.
fn turn_frame(own: Option<LineTurn>, places: Places, turn: Turn) -> LineTurn {
    match own {
        Some(own) => LineTurn {
            from: own.from,
            to: turn_point(own.to, places, turn),
            turn: after(turn, own.turn),
        },
        None => LineTurn {
            from: places.0,
            to: places.1,
            turn,
        },
    }
}

/// The turn that draws as `own` does and then as `turn` does.
pub(in crate::layout) fn after(turn: Turn, own: Turn) -> Turn {
    let scale = i64::from(Turn::SCALE);
    let entry = |a: i32, b: i32, c: i32, d: i32| {
        let value = f_office_units::div_round(
            i64::from(a) * i64::from(b) + i64::from(c) * i64::from(d),
            scale,
        );
        i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
    };
    Turn {
        xx: entry(turn.xx, own.xx, turn.xy, own.yx),
        yx: entry(turn.yx, own.xx, turn.yy, own.yx),
        xy: entry(turn.xx, own.xy, turn.xy, own.yy),
        yy: entry(turn.yx, own.xy, turn.yy, own.yy),
    }
}

/// How [`turn_item`] handles inline images inside a turned frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum TurnedImages {
    /// Leave the image where the upright frame drew it.
    KeepPlace,
    /// Move the image's center with the frame while keeping the image upright.
    MoveUpright,
    /// Move the image's center and rotate the image with the frame.
    TurnWithFrame,
}

/// Whether `turn` is axis-aligned (an orthogonal multiple of 90 degrees).
const fn is_quarter_turn(turn: Turn) -> bool {
    (turn.xx == 0 && turn.yy == 0) || (turn.xy == 0 && turn.yx == 0)
}

/// Turns an item of the upright frame onto the page: each glyph's origin and the glyph itself,
/// a rectangle's corners (converted to a filled quadrilateral path for non-quarter angles), the
/// points of a path, of a gradient and its axis, and of a group's clip. Inline images are handled
/// according to `images`.
pub(in crate::layout) fn turn_item(
    item: &mut Item,
    places: Places,
    turn: Turn,
    images: TurnedImages,
) {
    match item {
        Item::Glyphs(run) => turn_glyph_run(run, places, turn),
        Item::Rect(_) => turn_rect(item, places, turn),
        Item::Path(path) => {
            let outline = path.commands.iter_mut().flat_map(PathCommand::points_mut);
            turn_points(outline, places, turn);
        }
        Item::Gradient(gradient) => {
            let axis = [&mut gradient.start, &mut gradient.end];
            let outline = gradient
                .commands
                .iter_mut()
                .flat_map(PathCommand::points_mut);
            turn_points(outline.chain(axis), places, turn);
        }
        Item::Tiling(tiling) => {
            let outline = tiling.commands.iter_mut().flat_map(PathCommand::points_mut);
            turn_points(outline, places, turn);
            turn_copies(tiling, places, turn);
        }
        Item::Image(image) => turn_image(image, places, turn, images),
        Item::Group(group) => {
            for child in &mut group.items {
                turn_item(child, places, turn, images);
            }
            let clip = group.clip.iter_mut().flat_map(|clip| &mut clip.commands);
            turn_points(clip.flat_map(PathCommand::points_mut), places, turn);
            if let GroupPlaces::Dashes { across } = group.places {
                group.places = turned_dashes(across, turn);
            }
        }
    }
}

/// How the writer places the dashes of a line across the page when `across`, else down it,
/// after `turn`: along the same axis after a turn that keeps the page's axes, along the other
/// after a quarter turn that swaps them, and as items of the page under the turned clip of
/// their line after any other turn, whose dashes no longer run along an axis.
const fn turned_dashes(across: bool, turn: Turn) -> GroupPlaces {
    if turn.xy == 0 && turn.yx == 0 {
        GroupPlaces::Dashes { across }
    } else if turn.xx == 0 && turn.yy == 0 {
        GroupPlaces::Dashes { across: !across }
    } else {
        GroupPlaces::Page
    }
}

/// Turns every glyph origin and matrix in `run` by `turn` about `places`.
fn turn_glyph_run(run: &mut f_office_paint::GlyphRun, places: Places, turn: Turn) {
    for glyph in &mut run.glyphs {
        (glyph.x, glyph.y) = turn_point((glyph.x, glyph.y), places, turn);
    }
    // A glyph that the run already draws with a factor of its own, such as a scaled run's,
    // takes that first.
    run.turn = Some(run.turn.map_or(turn, |own| after(turn, own)));
    if !is_quarter_turn(turn) {
        run.effect = true;
    }
}

/// Turns a filled rectangle item by `turn`, keeping it as `Item::Rect` for quarter turns and
/// converting it to a 4-vertex filled `Item::Path` for arbitrary angles.
fn turn_rect(item: &mut Item, places: Places, turn: Turn) {
    let Item::Rect(rect) = item else {
        return;
    };
    let place = |x: Length, y: Length| turn_point((x, y), places, turn);
    if is_quarter_turn(turn) {
        let (a, b) = (
            place(rect.x, rect.y),
            place(rect.x + rect.width, rect.y + rect.height),
        );
        let (left, right) = (a.0.min(b.0), a.0.max(b.0));
        let (upper, lower) = (a.1.min(b.1), a.1.max(b.1));
        (rect.x, rect.y, rect.width, rect.height) = (left, upper, right - left, lower - upper);
        return;
    }
    let p0 = place(rect.x, rect.y);
    let p1 = place(rect.x + rect.width, rect.y);
    let p2 = place(rect.x + rect.width, rect.y + rect.height);
    let p3 = place(rect.x, rect.y + rect.height);
    *item = Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(Point { x: p0.0, y: p0.1 }),
            PathCommand::LineTo(Point { x: p1.0, y: p1.1 }),
            PathCommand::LineTo(Point { x: p2.0, y: p2.1 }),
            PathCommand::LineTo(Point { x: p3.0, y: p3.1 }),
            PathCommand::Close,
        ],
        color: rect.color,
        fill_rule: FillRule::NonZero,
    });
}

/// Moves and optionally rotates an inline image item according to `images`.
fn turn_image(
    image: &mut f_office_paint::ImageItem,
    places: Places,
    turn: Turn,
    images: TurnedImages,
) {
    if images == TurnedImages::KeepPlace {
        return;
    }
    let (half_width, half_height) = (
        image.width.div_toward_zero(2),
        image.height.div_toward_zero(2),
    );
    let centre = turn_point((image.x + half_width, image.y + half_height), places, turn);
    let (dx, dy) = (
        centre.0 - half_width - image.x,
        centre.1 - half_height - image.y,
    );
    (image.x, image.y) = (image.x + dx, image.y + dy);
    if let Some(clip) = &mut image.clip {
        (clip.x, clip.y) = (clip.x + dx, clip.y + dy);
    }
    if images == TurnedImages::TurnWithFrame {
        image.turn = Some(image.turn.map_or(turn, |own| after(turn, own)));
    }
}

/// Moves the first copy of a tiling item's picture to the place of its centre in the frame,
/// and turns the copies with the frame, as the path that they fill turns.
fn turn_copies(tiling: &mut f_office_paint::TilingItem, places: Places, turn: Turn) {
    let (half_width, half_height) = (
        tiling.width.div_toward_zero(2),
        tiling.height.div_toward_zero(2),
    );
    let centre = turn_point(
        (tiling.x + half_width, tiling.y + half_height),
        places,
        turn,
    );
    (tiling.x, tiling.y) = (centre.0 - half_width, centre.1 - half_height);
    tiling.turn = Some(tiling.turn.map_or(turn, |own| after(turn, own)));
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Clip, Image, ImageItem, Item};
    use f_office_units::Length;

    use super::{DOWN, TurnedImages, UP, turn_item, turn_point};

    /// A length of `points` points.
    fn pt(points: i64) -> Length {
        Length::from_units(points * Length::UNITS_PER_POINT)
    }

    /// A picture of 40 by 20 pt at (100, 200) in the frame, clipped to its left half.
    fn picture() -> Item {
        Item::Image(ImageItem {
            x: pt(100),
            y: pt(200),
            width: pt(40),
            height: pt(20),
            clip: Some(Clip {
                x: pt(100),
                y: pt(200),
                width: pt(20),
                height: pt(20),
            }),
            turn: None,
            image: Image::new(Vec::new()),
        })
    }

    #[test]
    fn moves_an_upright_picture_with_the_frame_by_its_centre() {
        // A frame from (100, 150) whose start moves to (300, 500) on the page.
        let places = ((pt(100), pt(150)), (pt(300), pt(500)));
        for turn in [UP, DOWN] {
            let mut item = picture();
            turn_item(&mut item, places, turn, TurnedImages::MoveUpright);
            let Item::Image(image) = item else {
                panic!("not a picture");
            };
            // The box keeps its size and stays upright, its centre lands where the frame's
            // point lands, and the clip moves with it.
            let centre = turn_point((pt(120), pt(210)), places, turn);
            assert_eq!(
                (image.width, image.height, image.turn),
                (pt(40), pt(20), None)
            );
            assert_eq!((image.x + pt(20), image.y + pt(10)), centre);
            let clip = image.clip.unwrap();
            assert_eq!((clip.x, clip.y), (image.x, image.y));
            assert_eq!((clip.width, clip.height), (pt(20), pt(20)));
        }
    }

    #[test]
    fn leaves_a_picture_where_the_frame_drew_it() {
        let places = ((pt(100), pt(150)), (pt(300), pt(500)));
        let mut item = picture();
        turn_item(&mut item, places, UP, TurnedImages::KeepPlace);
        assert_eq!(item, picture());
    }

    #[test]
    fn rotates_rect_to_quad_path_and_turns_picture_for_arbitrary_angle() {
        use f_office_paint::{PathCommand, Rect, Rgb};

        let turn30 = crate::picture::any_turn(30 * 60_000, [false, false]).unwrap();
        let centre = (pt(120), pt(210));
        let mut rect_item = Item::Rect(Rect {
            x: pt(100),
            y: pt(200),
            width: pt(40),
            height: pt(20),
            color: Rgb::BLACK,
        });
        turn_item(
            &mut rect_item,
            (centre, centre),
            turn30,
            TurnedImages::TurnWithFrame,
        );
        let Item::Path(path) = rect_item else {
            panic!("expected arbitrary-angle rect to become a path");
        };
        assert_eq!(path.commands.len(), 5);
        assert!(matches!(
            (path.commands.first(), path.commands.last()),
            (Some(PathCommand::MoveTo(_)), Some(PathCommand::Close))
        ));

        let mut img_item = picture();
        turn_item(
            &mut img_item,
            (centre, centre),
            turn30,
            TurnedImages::TurnWithFrame,
        );
        let Item::Image(img) = img_item else {
            panic!("not an image");
        };
        assert_eq!(img.turn, Some(turn30));
    }

    #[test]
    fn marks_non_quarter_turned_glyph_runs_as_effects() {
        use f_office_paint::{GlyphRun, Rgb, Turn};

        let turn30 = crate::picture::any_turn(30 * 60_000, [false, false]).unwrap();
        let turn90 = Turn {
            xx: 0,
            yx: Turn::SCALE,
            xy: -Turn::SCALE,
            yy: 0,
        };
        let centre = (pt(120), pt(210));
        let run_effect = |turn: Turn| {
            let mut item = Item::Glyphs(GlyphRun {
                font: f_office_fonts::FontId::from_index(0),
                size: pt(10),
                color: Rgb::BLACK,
                text: "A".to_owned(),
                glyphs: vec![f_office_paint::Glyph {
                    id: 1,
                    x: pt(120),
                    y: pt(210),
                    text_start: 0,
                    text_end: 1,
                }],
                outline: None,
                filled: true,
                effect: false,
                turn: None,
            });
            turn_item(
                &mut item,
                (centre, centre),
                turn,
                TurnedImages::TurnWithFrame,
            );
            let Item::Glyphs(run) = item else {
                panic!("not glyphs");
            };
            (run.effect, run.turn)
        };
        assert_eq!(run_effect(turn30), (true, Some(turn30)));
        assert_eq!(run_effect(turn90), (false, Some(turn90)));
    }
}
