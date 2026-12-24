//! The joints of a table's lines where a side of a cell's border with more than one line meets
//! another side: which junction squares and which pieces of lines between them the joint
//! inks. Two sides that draw the same lines **nest**: each line turns the joint and meets the
//! line of the other side at the same depth. Two sides that differ meet with one side **over**:
//! its lines run through the joint, and the other side's lines stop at its edge.

use f_office_paint::{Point, Rgb};
use f_office_units::{Edges, Length};

use super::{DrawnLine, Junction};
use crate::props::Border;

/// A line of a joint's side, across the side: its top and bottom for a horizontal side, its
/// left and right edges for a vertical one, with its color.
type Band = ((Length, Length), Rgb);

/// The arms of a joint: whether its horizontal side runs on past the joint's box to the left
/// and to the right, and its vertical side up and down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Arms {
    across: [bool; 2],
    down: [bool; 2],
}

/// A joint of a horizontal and a vertical side of a row's lines, one of them of more than one
/// line: the numbers of the two sides, the joint's box from the first line to the last of each
/// side, and the rectangles of the box that the joint inks, each in its line's color, the
/// horizontal side's first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Joint {
    sides: (usize, usize),
    edges: Edges<Length>,
    inked: Vec<(Edges<Length>, Rgb)>,
}

impl Joint {
    /// Whether the joint's box holds `b`.
    fn holds(&self, b: Edges<Length>) -> bool {
        contains(self.edges, b)
    }

    /// The color of the first rectangle that the joint inks over all of `b`, if any.
    fn ink(&self, b: Edges<Length>) -> Option<Rgb> {
        self.inked
            .iter()
            .find(|(cover, _)| contains(*cover, b))
            .map(|&(_, color)| color)
    }
}

/// Whether `outer` holds all of `inner`.
fn contains(outer: Edges<Length>, inner: Edges<Length>) -> bool {
    outer.left <= inner.left
        && inner.right <= outer.right
        && outer.top <= inner.top
        && inner.bottom <= outer.bottom
}

/// The lines of one side of a cell's border among a row's lines: its number, its border, and
/// its lines.
struct Side<'l> {
    number: usize,
    border: Border,
    lines: Vec<&'l DrawnLine>,
}

/// The sides of `lines`, each with the lines that carry its number, in the order of their
/// first lines. A line without a side belongs to none.
fn sides(lines: &[DrawnLine]) -> Vec<Side<'_>> {
    let mut out: Vec<Side<'_>> = Vec::new();
    for line in lines {
        let Some((number, border)) = line.side else {
            continue;
        };
        match out.iter_mut().find(|side| side.number == number) {
            Some(side) => side.lines.push(line),
            None => out.push(Side {
                number,
                border,
                lines: vec![line],
            }),
        }
    }
    out
}

/// The joints of the horizontal lines `horizontal` and the vertical lines `vertical` of a row,
/// where a side of more than one line meets another side. A vertical line whose left edge and
/// top are in `above` runs on from the row above.
pub(super) fn joints(
    horizontal: &[DrawnLine],
    vertical: &[DrawnLine],
    above: &[Point],
) -> Vec<Joint> {
    let down = sides(vertical);
    sides(horizontal)
        .iter()
        .flat_map(|across| down.iter().filter_map(|side| joint(across, side, above)))
        .collect()
}

/// The joint of the horizontal side `across` and the vertical side `down`, where one of them
/// has more than one line, neither is dashed nor has lines that touch, each side's lines run
/// over the same length, and both run over the whole box where their lines cross. A side runs
/// on in an arm where its lines reach past the box by more than the box's size along them, or,
/// up, where a line runs on from the row above (`above`).
fn joint(across: &Side<'_>, down: &Side<'_>, above: &[Point]) -> Option<Joint> {
    if across.lines.len() < 2 && down.lines.len() < 2
        || across
            .lines
            .iter()
            .chain(&down.lines)
            .any(|line| line.dash.is_some())
    {
        return None;
    }
    let h = across.lines.first()?.edges;
    let v = down.lines.first()?.edges;
    let even = across
        .lines
        .iter()
        .all(|line| (line.edges.left, line.edges.right) == (h.left, h.right))
        && down
            .lines
            .iter()
            .all(|line| (line.edges.top, line.edges.bottom) == (v.top, v.bottom));
    if !even {
        return None;
    }
    let mut rows: Vec<Band> = across
        .lines
        .iter()
        .map(|line| ((line.edges.top, line.edges.bottom), line.color))
        .collect();
    let mut columns: Vec<Band> = down
        .lines
        .iter()
        .map(|line| ((line.edges.left, line.edges.right), line.color))
        .collect();
    rows.sort_unstable_by_key(|&(band, _)| band);
    columns.sort_unstable_by_key(|&(band, _)| band);
    let edges = Edges {
        left: columns.first()?.0.0,
        top: rows.first()?.0.0,
        right: columns.last()?.0.1,
        bottom: rows.last()?.0.1,
    };
    if h.left > edges.left || h.right < edges.right || v.top > edges.top || v.bottom < edges.bottom
    {
        return None;
    }
    let (wide, high) = (edges.width(), edges.height());
    let runs_on = down.lines.iter().any(|line| {
        above.contains(&Point {
            x: line.edges.left,
            y: line.edges.top,
        })
    });
    let arms = Arms {
        across: [h.left < edges.left - wide, h.right > edges.right + wide],
        down: [
            v.top < edges.top - high || runs_on,
            v.bottom > edges.bottom + high,
        ],
    };
    if arms.across == [false; 2] || arms.down == [false; 2] {
        return None;
    }
    let inked = if across.border.draws_like(&down.border) {
        nested(&rows, &columns, arms, edges)
    } else {
        over(&rows, &columns, arms, edges)
    };
    Some(Joint {
        sides: (across.number, down.number),
        edges,
        inked,
    })
}

/// For each of `count` lines of a side, counted from its first end, the depth of the line
/// from each end of the side whose quarter claims it: from the first end where `first` is set
/// and the line lies nearer to that end, from the last end likewise, and the middle line of an
/// odd count from both.
fn claims(count: usize, first: bool, last: bool) -> Vec<[Option<usize>; 2]> {
    (0..count)
        .map(|index| {
            let (from_first, from_last) = (index + 1, count - index);
            let to_first = first && (!last || from_first <= from_last);
            let to_last = last && (!first || from_last <= from_first);
            [to_first.then_some(from_first), to_last.then_some(from_last)]
        })
        .collect()
}

/// The inked rectangles of a joint of two sides that draw the same lines, whose lines `rows`
/// (top to bottom) and `columns` (left to right) cross in the box `edges`. Each quarter
/// between an arm across and an arm down claims the lines of those arms that lie nearer to
/// it ([`claims`]), and in a quarter the two lines of the same depth from its corner meet: the
/// line across runs from its arm to the far edge of the line down, and the line down from its
/// arm to the far edge of the line across. A line that meets none in an arm runs on through the
/// box, and a side draws nothing on the side of an arm that it lacks.
fn nested(
    rows: &[Band],
    columns: &[Band],
    arms: Arms,
    edges: Edges<Length>,
) -> Vec<(Edges<Length>, Rgb)> {
    let quarter = |across: usize, down: usize| {
        arms.across.get(across) == Some(&true) && arms.down.get(down) == Some(&true)
    };
    // For each arm across, the depths of each row from the top and the bottom end; for each
    // arm down, those of each column from the left and the right end.
    let row_claims =
        [0, 1].map(|across| claims(rows.len(), quarter(across, 0), quarter(across, 1)));
    let column_claims =
        [0, 1].map(|down| claims(columns.len(), quarter(0, down), quarter(1, down)));
    // The lines of the other side that a line meets in its arm `arm`, given the line's depths
    // `own` for that arm and the other side's depths `others` by its arm.
    let met = |own: &[Option<usize>; 2], others: &[Vec<[Option<usize>; 2]>; 2], arm: usize| {
        (0..2)
            .filter_map(|end| {
                let depth = (*own.get(end)?)?;
                others
                    .get(end)?
                    .iter()
                    .position(|depths| depths.get(arm) == Some(&Some(depth)))
            })
            .collect::<Vec<_>>()
    };
    let mut inked = Vec::new();
    for (index, &((top, bottom), color)) in rows.iter().enumerate() {
        for (arm, present) in arms.across.into_iter().enumerate() {
            let own = row_claims.get(arm).and_then(|claims| claims.get(index));
            let (Some(own), true) = (own, present) else {
                continue;
            };
            let partners = met(own, &column_claims, arm);
            let (left, right) = if arm == 0 {
                let end = partners
                    .iter()
                    .filter_map(|&j| columns.get(j))
                    .map(|c| c.0.1)
                    .max();
                (edges.left, end.unwrap_or(edges.right))
            } else {
                let start = partners
                    .iter()
                    .filter_map(|&j| columns.get(j))
                    .map(|c| c.0.0)
                    .min();
                (start.unwrap_or(edges.left), edges.right)
            };
            inked.push((
                Edges {
                    left,
                    top,
                    right,
                    bottom,
                },
                color,
            ));
        }
    }
    for (index, &((left, right), color)) in columns.iter().enumerate() {
        for (arm, present) in arms.down.into_iter().enumerate() {
            let own = column_claims.get(arm).and_then(|claims| claims.get(index));
            let (Some(own), true) = (own, present) else {
                continue;
            };
            let partners = met(own, &row_claims, arm);
            let (top, bottom) = if arm == 0 {
                let end = partners
                    .iter()
                    .filter_map(|&i| rows.get(i))
                    .map(|r| r.0.1)
                    .max();
                (edges.top, end.unwrap_or(edges.bottom))
            } else {
                let start = partners
                    .iter()
                    .filter_map(|&i| rows.get(i))
                    .map(|r| r.0.0)
                    .min();
                (start.unwrap_or(edges.top), edges.bottom)
            };
            inked.push((
                Edges {
                    left,
                    top,
                    right,
                    bottom,
                },
                color,
            ));
        }
    }
    inked
}

/// The inked rectangles of a joint of two sides that draw different lines, whose lines `rows`
/// and `columns` cross in the box `edges`: one side is over, and its lines cross the whole box.
/// At a T, the side that runs on through the joint is over; at a cross, the side whose lines
/// span more across it, the horizontal side where both span as much; at a corner, the
/// horizontal side.
fn over(
    rows: &[Band],
    columns: &[Band],
    arms: Arms,
    edges: Edges<Length>,
) -> Vec<(Edges<Length>, Rgb)> {
    let across_over = if arms.across == [true; 2] && arms.down == [true; 2] {
        edges.height() >= edges.width()
    } else {
        arms.down != [true; 2]
    };
    if across_over {
        rows.iter()
            .map(|&((top, bottom), color)| {
                (
                    Edges {
                        top,
                        bottom,
                        ..edges
                    },
                    color,
                )
            })
            .collect()
    } else {
        columns
            .iter()
            .map(|&((left, right), color)| {
                (
                    Edges {
                        left,
                        right,
                        ..edges
                    },
                    color,
                )
            })
            .collect()
    }
}

/// Whether the joints `joints` keep the piece `b` of a line of the side `side`: a piece that a
/// joint of the side holds in its box stays where the joint inks all of it.
pub(super) fn keeps(joints: &[Joint], side: Option<usize>, b: Edges<Length>) -> bool {
    let Some(side) = side else {
        return true;
    };
    joints
        .iter()
        .find(|joint| (joint.sides.0 == side || joint.sides.1 == side) && joint.holds(b))
        .is_none_or(|joint| joint.ink(b).is_some())
}

/// The color that the joints `joints` draw the junction square `square` in: the color of the
/// line that inks it where a joint of its two sides holds it, or `None` where that joint
/// leaves it empty; its own color where no joint holds it.
pub(super) fn square_color(joints: &[Joint], square: &Junction) -> Option<Rgb> {
    let (Some(across), Some(down)) = square.sides else {
        return Some(square.color);
    };
    joints
        .iter()
        .find(|joint| joint.sides == (across, down) && joint.holds(square.edges))
        .map_or(Some(square.color), |joint| joint.ink(square.edges))
}

#[cfg(test)]
mod tests;
