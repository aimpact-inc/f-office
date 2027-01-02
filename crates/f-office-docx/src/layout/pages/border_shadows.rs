//! The shadows of a page border's sides, on a target that draws them
//! (`PageBorderShadows::Bars`): the room that each takes on the outside of its side, the corners
//! that they change, and their black bars.

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::{Edges, Length};

use super::Nest;
use crate::body::PageSide;

/// Something at each corner of a page border.
#[derive(Clone, Copy, Debug)]
pub(super) struct Corners<T> {
    /// At the top left corner.
    pub(super) top_left: T,
    /// At the top right corner.
    pub(super) top_right: T,
    /// At the bottom left corner.
    pub(super) bottom_left: T,
    /// At the bottom right corner.
    pub(super) bottom_right: T,
}

/// The shadows of a page border's sides.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shadows {
    /// The room of each side's shadow outside its lines: as wide as the side, or none.
    pub(super) room: Edges<Length>,
    /// Whether a side with a shadow meets a side that does not draw like it at the corner, where
    /// the side across runs over the room of the side down.
    pub(super) apart: Corners<bool>,
}

/// Whether the page border's side `side` has a shadow.
const fn shadowed(side: PageSide) -> bool {
    match side {
        PageSide::Line(border) => border.shadow,
        PageSide::Pieces(pieces) => pieces.shadow,
        PageSide::Art(_) => false,
    }
}

/// Whether the two sides draw alike: the same lines or pieces in either order, in any color, and
/// both with a shadow or both without one.
fn alike(one: PageSide, other: PageSide) -> bool {
    let lines = match (one, other) {
        (PageSide::Line(a), PageSide::Line(b)) => {
            a.dash == b.dash && (a.draws_like(&b) || a.mirrored().draws_like(&b))
        }
        (PageSide::Pieces(a), PageSide::Pieces(b)) => {
            a.style == b.style && a.style.band_and_tile(a.size) == b.style.band_and_tile(b.size)
        }
        _ => false,
    };
    lines && shadowed(one) == shadowed(other)
}

impl Shadows {
    /// The shadows of the page border's sides `sides` with the nests `nests`, each as wide as its
    /// side is drawn.
    pub(super) fn of(sides: &Edges<Option<PageSide>>, nests: &Edges<Nest>) -> Self {
        let room = |side: Option<PageSide>, nest: &Nest| {
            if side.is_some_and(shadowed) {
                nest.inner
            } else {
                Length::ZERO
            }
        };
        let apart = |across: Option<PageSide>, down: Option<PageSide>| match (across, down) {
            (Some(across), Some(down)) => {
                (shadowed(across) || shadowed(down)) && !alike(across, down)
            }
            _ => false,
        };
        Self {
            room: Edges {
                left: room(sides.left, &nests.left),
                top: room(sides.top, &nests.top),
                right: room(sides.right, &nests.right),
                bottom: room(sides.bottom, &nests.bottom),
            },
            apart: Corners {
                top_left: apart(sides.top, sides.left),
                top_right: apart(sides.top, sides.right),
                bottom_left: apart(sides.bottom, sides.left),
                bottom_right: apart(sides.bottom, sides.right),
            },
        }
    }

    /// The outer edges of the lines of a page border whose sides with their shadows have the
    /// outer edges `outer`.
    pub(super) fn line_edges(&self, outer: Edges<Length>) -> Edges<Length> {
        Edges {
            left: outer.left + self.room.left,
            top: outer.top + self.room.top,
            right: outer.right - self.room.right,
            bottom: outer.bottom - self.room.bottom,
        }
    }

    /// Adds to `items` the black bars of the shadows of the page border's sides `sides`, whose
    /// lines have the outer edges `edges` and the nests `nests`: one beside the right side and one
    /// below the bottom side, from the inner edges of the sides across their start to the inner
    /// edges of those at their end, and those of the right corners. Where the sides at the bottom
    /// right corner draw alike, each closes the corner with a bar of its own, in its color when
    /// the two colors differ.
    pub(super) fn bars(
        &self,
        items: &mut Vec<Item>,
        sides: &Edges<Option<PageSide>>,
        (edges, nests): (Edges<Length>, &Edges<Nest>),
    ) {
        let Self { room, apart } = self;
        let inner = Edges {
            left: edges.left + nests.left.inner,
            top: edges.top + nests.top.inner,
            right: edges.right - nests.right.inner,
            bottom: edges.bottom - nests.bottom.inner,
        };
        let outer = Edges {
            left: edges.left - room.left,
            top: edges.top - room.top,
            right: edges.right + room.right,
            bottom: edges.bottom + room.bottom,
        };
        let mut bar = |(x, to_x): (Length, Length), (y, to_y): (Length, Length), color: Rgb| {
            if x < to_x && y < to_y {
                items.push(Item::Rect(Rect {
                    x,
                    y,
                    width: to_x - x,
                    height: to_y - y,
                    color,
                }));
            }
        };
        let corner = (inner.right, outer.right);
        if apart.top_right {
            bar(corner, (outer.top, edges.top), Rgb::BLACK);
        }
        bar(
            (edges.right, outer.right),
            (inner.top, inner.bottom),
            Rgb::BLACK,
        );
        let start = if apart.bottom_left {
            outer.left
        } else {
            inner.left
        };
        bar(
            (start, inner.right),
            (edges.bottom, outer.bottom),
            Rgb::BLACK,
        );
        if apart.bottom_right {
            bar(
                corner,
                (inner.bottom, inner.bottom + room.bottom),
                Rgb::BLACK,
            );
        } else if let (Some(bottom), Some(right)) = (sides.bottom, sides.right) {
            let (down, across) = match (right.line(), bottom.line()) {
                (Some(right), Some(bottom)) if right.color != bottom.color => {
                    (right.color.drawn(), bottom.color.drawn())
                }
                _ => (Rgb::BLACK, Rgb::BLACK),
            };
            bar(
                (edges.right, outer.right),
                (inner.bottom, outer.bottom),
                down,
            );
            bar(corner, (edges.bottom, outer.bottom), across);
        }
    }
}
