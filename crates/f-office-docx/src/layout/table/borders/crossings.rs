//! The boxes where the vertical lines of a table meet the lines across it, on a target whose
//! lines nest there (`TableJoints::Nested`): which of the sides that meet covers the box, and
//! what it draws there.

use f_office_paint::{Point, Rgb};
use f_office_units::{Edges, Length};

use super::{DrawnLine, Junction, nested};
use crate::layout::dashes::Direction;
use crate::layout::decisions::weighs_more;
use crate::props::{Border, DashStyle};

/// A vertical line of a row that ends at the row's bottom, as the row below meets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout::table) struct LineAbove {
    /// The line's left edge and its bottom.
    pub(in crate::layout::table) at: Point,
    /// The line's width.
    width: Length,
    /// The line's color.
    color: Rgb,
    /// The dashes or the waves that the line shows, if any.
    dash: Option<DashStyle>,
    /// The side of a cell's border whose lines the line is among, by the place of its first
    /// line among the lines of its row.
    side: Option<(usize, Border)>,
}

impl LineAbove {
    /// The vertical lines `lines` of a row as the row below meets them.
    pub(super) fn all(lines: &[DrawnLine]) -> Vec<Self> {
        let number = |line: &DrawnLine| line.side.map(|(number, _)| number);
        lines
            .iter()
            .map(|line| Self {
                at: Point {
                    x: line.edges.left,
                    y: line.edges.bottom,
                },
                width: line.edges.width(),
                color: line.color,
                dash: line.dash,
                side: line.side.and_then(|(_, border)| {
                    let first = lines.iter().position(|l| number(l) == number(line))?;
                    Some((first, border))
                }),
            })
            .collect()
    }

    /// The line of the side `side` whose piece from `at` on is `width` wide in `color`: a line
    /// of the row that runs on through the line at a page's foot.
    pub(super) const fn run_on(
        at: Point,
        (width, color): (Length, Rgb),
        side: (usize, Border),
    ) -> Self {
        Self {
            at,
            width,
            color,
            dash: None,
            side: Some(side),
        }
    }

    /// The line as a line of its row, of no height at the row's bottom.
    fn drawn(&self) -> DrawnLine {
        DrawnLine {
            edges: Edges {
                left: self.at.x,
                top: self.at.y,
                right: self.at.x + self.width,
                bottom: self.at.y,
            },
            color: self.color,
            dash: self.dash,
            side: self.side,
            closing: false,
        }
    }
}

/// A line of a side, across the side: its top and bottom for a side that runs across, its left
/// and right edges for one that runs down, with its color.
pub(super) type Band = ((Length, Length), Rgb);

/// A side of a cell's border whose lines reach a crossing: its border, its lines from its top
/// or left edge, and the rectangle around them.
#[derive(Clone, Debug)]
struct Side {
    border: Border,
    dash: Option<DashStyle>,
    bands: Vec<Band>,
    edges: Edges<Length>,
}

impl Side {
    /// Whether two sides draw the same lines, in whatever color.
    fn like(&self, other: &Self) -> bool {
        self.border.weight() == other.border.weight() && self.border.draws_like(&other.border)
    }

    /// Whether two sides draw the same lines in one color.
    fn same(&self, other: &Self) -> bool {
        self.like(other) && self.border.color.drawn() == other.border.color.drawn()
    }

    /// The side that a cell draws of two that meet, `self` of two alike.
    fn or_heavier<'s>(&'s self, other: &'s Self) -> &'s Self {
        if weighs_more(&other.border, &self.border) {
            other
        } else {
            self
        }
    }
}

/// Where a line that runs in `direction` lies along it and across it.
const fn spans(e: Edges<Length>, direction: Direction) -> ((Length, Length), (Length, Length)) {
    match direction {
        Direction::Across => ((e.left, e.right), (e.top, e.bottom)),
        Direction::Down => ((e.top, e.bottom), (e.left, e.right)),
    }
}

/// The part of the box `edges` that a line of `direction` between `start` and `end` takes.
const fn part(
    edges: Edges<Length>,
    (start, end): (Length, Length),
    direction: Direction,
) -> Edges<Length> {
    match direction {
        Direction::Across => Edges {
            top: start,
            bottom: end,
            ..edges
        },
        Direction::Down => Edges {
            left: start,
            right: end,
            ..edges
        },
    }
}

/// The sides of the lines `lines`, which run in `direction`, in the order of their first
/// lines. A side whose lines do not all run over one length, and a line without a side, is none.
fn sides(lines: &[DrawnLine], direction: Direction) -> Vec<Side> {
    let mut groups: Vec<(usize, Border, Vec<&DrawnLine>)> = Vec::new();
    for line in lines {
        let Some((number, border)) = line.side else {
            continue;
        };
        match groups.iter_mut().find(|(other, ..)| *other == number) {
            Some((.., lines)) => lines.push(line),
            None => groups.push((number, border, vec![line])),
        }
    }
    (groups.into_iter())
        .filter_map(|(_, border, lines)| side(border, &lines, direction))
        .collect()
}

/// The side of `border` whose lines are `lines` in `direction`, or `None` where they do not all
/// run over one length.
fn side(border: Border, lines: &[&DrawnLine], direction: Direction) -> Option<Side> {
    let first = lines.first()?;
    let long = spans(first.edges, direction).0;
    let mut bands: Vec<Band> = (lines.iter())
        .map(|line| (spans(line.edges, direction).1, line.color))
        .collect();
    bands.sort_unstable_by_key(|&(band, _)| band);
    let whole = (bands.first()?.0.0, bands.last()?.0.1);
    let even = (lines.iter()).all(|line| spans(line.edges, direction).0 == long);
    even.then(|| Side {
        border,
        dash: first.dash,
        edges: part(first.edges, whole, direction),
        bands,
    })
}

/// The sides that meet at a crossing, each from its own end.
#[derive(Clone, Copy, Debug)]
struct Arms<'s> {
    up: Option<&'s Side>,
    left: Option<&'s Side>,
    right: Option<&'s Side>,
    down: Option<&'s Side>,
}

/// The arm whose lines cover a crossing: the side that runs down through it, or the one across
/// from the left or from the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Covers {
    Down,
    Left,
    Right,
}

impl<'s> Arms<'s> {
    /// The arm that covers the crossing with its side, or `None` where no side across meets it.
    /// Two sides that draw the same lines run on through the crossing, in the color of the
    /// upper or the right one. Of two sides the heavier one is the one that a cell draws where
    /// two cells meet ([`weighs_more`]).
    ///
    /// - Where both the vertical side and the side across run on, the heavier one covers the
    ///   box, the one across of two as heavy.
    /// - Where only the vertical side does, it covers the box, unless the one arm across is as
    ///   heavy and darker.
    /// - Where it does not, the heavier arm across covers the box, but the left one where it
    ///   looks as the heavier vertical arm does: that line turns there.
    /// - On the table's top or bottom line (`outer`), the right arm covers the box unless the
    ///   left one looks as the vertical arm does or is as heavy and darker.
    fn covering(&self, outer: bool) -> Option<(Covers, &'s Side)> {
        let (left, right) = match (self.left, self.right) {
            (None, None) => return None,
            (Some(left), Some(right)) => (left, right),
            (Some(arm), None) | (None, Some(arm)) => (arm, arm),
        };
        if let (Some(up), Some(down), false) = (self.up, self.down, outer)
            && up.like(down)
        {
            return Some(self.run_past(up, (left, right)));
        }
        let vertical = match (self.up, self.down) {
            (Some(up), Some(down)) => Some(up.or_heavier(down)),
            (up, down) => up.or(down),
        };
        let turns = |arm: &Side| vertical.is_some_and(|vertical| vertical.same(arm));
        let as_heavy = left.border.weight() == right.border.weight();
        // On an outer line, a dashed line yields to a solid one of its width.
        let last = outer && (turns(right) || !left.border.draws_like(&right.border));
        let arm = if as_heavy && self.up.is_none() && !outer || !as_heavy && turns(left) {
            left
        } else if !as_heavy && last {
            right
        } else {
            left.or_heavier(right)
        };
        Some(self.across(arm))
    }

    /// The arm that covers the crossing that the vertical side `up` runs through, whose arms
    /// across are `left` and `right`, one arm twice where it is alone.
    fn run_past(&self, up: &'s Side, (left, right): (&'s Side, &'s Side)) -> (Covers, &'s Side) {
        let heavier = left.or_heavier(right);
        let through = self.left.is_some() && self.right.is_some() && left.like(right);
        let as_heavy = heavier.border.weight() == up.border.weight();
        if through && up.border.weight() <= right.border.weight() {
            self.across(right)
        } else if !through && as_heavy && !std::ptr::eq(up.or_heavier(heavier), up) {
            self.across(heavier)
        } else {
            (Covers::Down, up)
        }
    }

    /// The arm across `arm` as the one that covers the crossing.
    fn across(&self, arm: &'s Side) -> (Covers, &'s Side) {
        let from_left = self.left.is_some_and(|left| std::ptr::eq(left, arm));
        if from_left {
            (Covers::Left, arm)
        } else {
            (Covers::Right, arm)
        }
    }

    /// Whether the vertical side runs on through the crossing as the same lines.
    fn runs_down(&self) -> bool {
        (self.up.zip(self.down)).is_some_and(|(up, down)| up.like(down))
    }

    /// The bands of each arm across and of each arm down that draws the lines of `side`, where
    /// an arm of each direction does and `side` has several lines, whose box is `edges`.
    fn nesting(&self, side: &Side, edges: Edges<Length>) -> Option<[[Option<Vec<Band>>; 2]; 2]> {
        let bands = |arm: Option<&Side>| {
            arm.filter(|arm| arm.like(side))
                .map(|arm| arm.bands.clone())
        };
        let across = [bands(self.left), bands(self.right)];
        let down = [bands(self.up), bands(self.down)];
        // A box that is wider than the lines, for a wider line on its other side, holds no nest.
        let fills = [self.up, self.down].into_iter().flatten().all(|arm| {
            !arm.like(side) || (arm.edges.left, arm.edges.right) == (edges.left, edges.right)
        });
        let meet = [&across, &down]
            .iter()
            .all(|arms| arms.iter().any(Option::is_some));
        (side.bands.len() > 1 && meet && fills).then_some([across, down])
    }
}

/// A piece that a crossing draws: a rectangle in a color, with the dashes or the waves of its
/// line and their direction, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ink {
    pub(super) edges: Edges<Length>,
    pub(super) color: Rgb,
    pub(super) dash: Option<(DashStyle, Direction)>,
}

/// The lines of `side` as they run in `direction` through the box `edges`. A dashed line that is
/// as wide as its piece there is long shows a whole square.
fn through(side: &Side, direction: Direction, edges: Edges<Length>) -> Vec<Ink> {
    let (long, _) = spans(edges, direction);
    let (_, wide) = spans(side.edges, direction);
    let square = long.1 - long.0 == wide.1 - wide.0;
    let dash = (side.dash).filter(|dash| !dash.breaks_line() || !square);
    (side.bands.iter())
        .map(|&(band, color)| Ink {
            edges: part(edges, band, direction),
            color,
            dash: dash.map(|dash| (dash, direction)),
        })
        .collect()
}

/// The dashed line `side` across the box `edges`, whose pieces start afresh at each edge of the
/// vertical line where that line does not run on, as they do where the line passes from one cell
/// to the next: with a square where the line comes from the left, and with a square past the box
/// (clamped to the right arm's end) where it goes on to the right. Returns the box's pieces and
/// any right-arm restart square that cuts only dashed horizontal lines without widening the box.
fn dashed(arms: &Arms<'_>, side: &Side, edges: Edges<Length>) -> (Vec<Ink>, Vec<Edges<Length>>) {
    let square = |left: Length, side: &Side| {
        let right = (left + side.edges.height()).min(side.edges.right);
        (right > left).then(|| Ink {
            edges: Edges {
                left,
                right,
                ..side.edges
            },
            color: side.border.color.drawn(),
            dash: None,
        })
    };
    let from_left = arms.left.filter(|left| left.same(side));
    let mut inked: Vec<Ink> = from_left
        .and_then(|_| square(edges.left, side))
        .into_iter()
        .collect();
    let start = inked.last().map_or(edges.left, |ink| ink.edges.right);
    if start < edges.right {
        let rest = Edges {
            left: start,
            ..edges
        };
        inked.extend(through(side, Direction::Across, rest));
    }
    let on = (arms.right).filter(|right| right.dash.is_some_and(DashStyle::breaks_line));
    let mut cuts = Vec::new();
    if let Some(tail) = on.and_then(|right| square(edges.right, right)) {
        cuts.push(tail.edges);
        inked.push(tail);
    }
    (inked, cuts)
}

/// What the crossing of `arms` draws in its box `edges`, and past the box's right edge, where
/// the lines across do not hide it. The side `side` covers the box as `covers` says.
///
/// - A side of several lines that turns or branches there, and whose arms are as wide as the
///   box, nests with the arms that draw the same lines ([`nested::nested`]).
/// - A side across runs over the box. One from the left that covers it ends as far right of
///   the box's left edge as it is high, below the lines of a lower arm on the right.
/// - Below a side across, the lower arm's lines start at that side's bottom.
fn inks(
    arms: &Arms<'_>,
    (covers, side): (Covers, &Side),
    edges: Edges<Length>,
    outer: bool,
) -> (Vec<Ink>, Vec<Ink>, Vec<Edges<Length>>) {
    let nesting = arms.nesting(side, edges);
    if covers == Covers::Down && nesting.is_none() {
        return (
            through(side, Direction::Down, edges),
            Vec::new(),
            Vec::new(),
        );
    }
    // The top and bottom of the lines across that the box shows.
    let shown = [arms.left, arms.right].into_iter().flatten();
    let mut shown = shown.filter(|arm| arm.like(side)).map(|arm| arm.edges);
    let own = shown.next_back().map_or(edges, |e| Edges {
        top: e.top,
        bottom: e.bottom,
        ..edges
    });
    let mut inked = beside(arms, own, edges);
    let mut cuts = Vec::new();
    if let Some([across, down]) = nesting {
        let pieces = nested::nested(&across, &down, own);
        inked.extend(pieces.into_iter().map(|(edges, color)| Ink {
            edges,
            color,
            dash: None,
        }));
    } else if side.dash.is_some_and(DashStyle::breaks_line) && !outer && !arms.runs_down() {
        let (pieces, tail_cuts) = dashed(arms, side, own);
        inked.extend(pieces);
        cuts = tail_cuts;
    } else {
        inked.extend(through(side, Direction::Across, own));
    }
    let end = edges.left + own.height();
    let lower = (arms.right).is_none_or(|right| right.edges.bottom < side.edges.bottom);
    let past = if covers == Covers::Left && !outer && end > edges.right && lower {
        let past = Edges {
            left: edges.right,
            right: end,
            ..own
        };
        through(side, Direction::Across, past)
    } else {
        Vec::new()
    };
    (inked, past, cuts)
}

/// The vertical lines in the box `edges` above and below the lines across that show in it at
/// `own`.
fn beside(arms: &Arms<'_>, own: Edges<Length>, edges: Edges<Length>) -> Vec<Ink> {
    let above = Edges {
        bottom: own.top,
        ..edges
    };
    let below = Edges {
        top: own.bottom,
        ..edges
    };
    [(arms.up, above), (arms.down, below)]
        .into_iter()
        .filter(|(_, edges)| edges.top < edges.bottom)
        .filter_map(|(arm, edges)| Some(through(arm?, Direction::Down, edges)))
        .flatten()
        .collect()
}

/// The crossing of a vertical side from above, `up`, and one below it, `down`, at the place
/// `top` of a line across, where the row's band of top lines ends at `band` where it is known,
/// on the table's own top or bottom line where `outer` says so.
struct Crossing<'s> {
    up: Option<&'s Side>,
    down: Option<&'s Side>,
    top: Length,
    last_top: Length,
    band: Option<Length>,
    outer: bool,
}

/// What a crossing draws: its box, the pieces that it draws in the box, in their order,
/// those of the side from the left that show past the box under the other lines, and any
/// right-arm dashed restart squares that cut only dashed horizontal lines.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Drawn {
    pub(super) edges: Edges<Length>,
    pub(super) inked: Vec<Ink>,
    pub(super) past: Vec<Ink>,
    pub(super) cuts: Vec<Edges<Length>>,
}

impl Crossing<'_> {
    /// What the crossing draws among the sides across `horizontal`, or `None` where the lines
    /// meet no other line there.
    fn drawn(&self, horizontal: &[Side]) -> Option<Drawn> {
        let verticals = || [self.up, self.down].into_iter().flatten();
        let left = verticals().map(|side| side.edges.left).min()?;
        let right = verticals().map(|side| side.edges.right).max()?;
        let beside = || {
            (horizontal.iter())
                .filter(|h| (self.top..=self.last_top).contains(&h.edges.top))
                .filter(move |h| h.edges.left <= right && h.edges.right >= left)
        };
        let heaviest = |reaches: &dyn Fn(Edges<Length>) -> bool| {
            beside()
                .filter(|h| reaches(h.edges))
                .reduce(|one, other| one.or_heavier(other))
        };
        let lowest = |lines: &mut dyn Iterator<Item = &Side>| lines.map(|h| h.edges.bottom).max();
        let lowest = lowest(&mut beside())
            .or_else(|| lowest(&mut horizontal.iter().filter(|h| h.edges.top == self.top)));
        // A line that ends with the lines across is no arm: it stands for the parts of the line
        // over a cell below several cells, which meet as the parts of the table's bottom line.
        let stub = self
            .down
            .is_some_and(|down| Some(down.edges.bottom) <= lowest);
        let (down, outer) = (self.down.filter(|_| !stub), self.outer || stub);
        let arms = Arms {
            up: self.up,
            left: heaviest(&|h| h.left < left),
            right: heaviest(&|h| h.right > right),
            down,
        };
        let covering = arms.covering(outer);
        let (covers, side) = match (covering, self.up) {
            (Some(covering), _) => covering,
            // Without a line across, as inside merged cells, the upper line covers the box of a
            // line that goes on otherwise. One that runs on or ends has no box of its own.
            (None, Some(up)) if down.is_some_and(|down| !down.same(up)) => (Covers::Down, up),
            _ => return None,
        };
        // The band also holds the lines that a merged cell leaves out: a vertical line runs down
        // to its end, but a dashed one starts afresh below the lines that are there.
        let runs_on = covers == Covers::Down && !side.dash.is_some_and(DashStyle::breaks_line);
        let bottom = lowest.max(self.band.filter(|_| runs_on))?;
        if bottom <= self.top {
            return None;
        }
        let edges = Edges {
            left,
            top: self.top,
            right,
            bottom,
        };
        let (mut inked, past, cuts) = inks(&arms, (covers, side), edges, outer);
        // Two lines of one wave style show the waves of the line down, unless it ends at a line
        // across that runs on.
        let both = self.up.is_some() && down.is_some();
        let crossed = both || arms.left.is_none() || arms.right.is_none();
        let waves = |side: &Side| side.dash.filter(|dash| !dash.breaks_line());
        let turned =
            |arm: &Side| waves(arm).is_some() && waves(arm) == waves(side) && arm.same(side);
        if crossed && self.up.or(down).is_some_and(turned) {
            for ink in &mut inked {
                ink.dash = ink.dash.map(|(dash, _)| (dash, Direction::Down));
            }
        }
        Some(Drawn {
            edges,
            inked,
            past,
            cuts,
        })
    }
}

/// The place of a row's lines among the lines of its table: below the vertical lines of the
/// row above, with the end of the band of its top lines where it is known, or at a page's foot,
/// where those lines run on through the line below the row.
#[derive(Clone, Copy)]
pub(in crate::layout::table) struct RowLines<'l> {
    pub(in crate::layout::table) above: &'l [LineAbove],
    pub(in crate::layout::table) band: Option<Length>,
    pub(in crate::layout::table) foot: bool,
    /// Whether no row of the table stands above the row on its page.
    pub(in crate::layout::table) first: bool,
}

/// Whether two sides down share a part of the place across.
fn shares(one: &Side, other: &Side) -> bool {
    !std::ptr::eq(one, other)
        && one.edges.left < other.edges.right
        && one.edges.right > other.edges.left
}

/// The crossings below the vertical sides `up` of the row above, where the row's own are
/// `down`. A crossing is left out where several sides of one row share its box.
fn below_row<'s>(up: &'s [Side], down: &'s [Side], row: RowLines<'_>) -> Vec<Crossing<'s>> {
    let mut out = Vec::new();
    for side in up {
        let top = side.edges.bottom;
        let mut below = (down.iter())
            .filter(|other| !row.foot && other.edges.top == top && shares(side, other));
        let (first, second) = (below.next(), below.next());
        let shared = (up.iter()).any(|other| other.edges.bottom == top && shares(side, other));
        if second.is_none() && !shared {
            out.push(Crossing {
                up: Some(side),
                down: first,
                top,
                last_top: top,
                band: row.band,
                outer: row.foot,
            });
        }
    }
    out
}

/// The crossing where the row's side `side` of its vertical sides `down` starts, below none of
/// the sides `up` of the row above.
fn starting<'s>(
    side: &'s Side,
    (up, down): (&[Side], &[Side]),
    row: RowLines<'_>,
) -> Option<Crossing<'s>> {
    let top = side.edges.top;
    let runs_on = (up.iter()).any(|other| other.edges.bottom == top && shares(side, other));
    let shared = (down.iter()).any(|other| other.edges.top == top && shares(side, other));
    (!row.foot && !runs_on && !shared).then_some(Crossing {
        up: None,
        down: Some(side),
        top,
        last_top: top,
        band: None,
        outer: row.first,
    })
}

/// The crossing where the row's side `side` of its vertical sides `down` ends in the table's
/// bottom line, whose sides are among the sides `across`. They can start a dot apart.
fn closing<'s>(side: &'s Side, down: &[Side], across: &[Side]) -> Option<Crossing<'s>> {
    let (v, bottom) = (side.edges, side.edges.bottom);
    let shared = (down.iter()).any(|other| other.edges.bottom == bottom && shares(side, other));
    let tops = || {
        (across.iter().map(|side| side.edges))
            .filter(|h| h.top > v.top && h.bottom <= bottom)
            .filter(|h| h.left <= v.right && h.right >= v.left)
            .map(|h| h.top)
    };
    (!shared).then_some(Crossing {
        up: Some(side),
        down: None,
        top: tops().min()?,
        last_top: tops().max()?,
        band: None,
        outer: true,
    })
}

/// What the crossings of a row's lines draw, where the row's lines are `horizontal` across and
/// `vertical` down at the place `row`: the crossings below the row above, those of the row's
/// vertical lines that start there, and those of a table's bottom line. Takes the junctions that
/// lie in the box of each crossing out of `squares`, and puts a crossing that draws one rectangle
/// there in their place, drawn as often as they were.
pub(super) fn cover_crossings(
    (horizontal, vertical): (&[DrawnLine], &[DrawnLine]),
    row: RowLines<'_>,
    squares: &mut Vec<Junction>,
) -> Vec<Drawn> {
    let across = sides(horizontal, Direction::Across);
    let down = sides(vertical, Direction::Down);
    let above: Vec<DrawnLine> = row.above.iter().map(LineAbove::drawn).collect();
    let mut up = sides(&above, Direction::Down);
    // Two cells side by side each give the line between them.
    let mut seen: Vec<Side> = Vec::new();
    up.retain(|side| {
        let new = !(seen.iter()).any(|other| other.edges == side.edges && other.same(side));
        if new {
            seen.push(side.clone());
        }
        new
    });
    let mut crossings = below_row(&up, &down, row);
    for side in &down {
        crossings.extend(starting(side, (&up, &down), row));
        if !row.foot {
            crossings.extend(closing(side, &down, &across));
        }
    }
    (crossings.iter())
        .filter_map(|crossing| {
            let between = crossing.up.is_some() && !crossing.outer;
            place(crossing.drawn(&across)?, between, squares)
        })
        .collect()
}

/// Takes the junctions in the box of `drawn` out of `squares`, and puts one there in their place
/// where `drawn` is one rectangle, else gives it back. A junction that already is that rectangle
/// keeps its place among the junctions, except `between` two rows.
fn place(drawn: Drawn, between: bool, squares: &mut Vec<Junction>) -> Option<Drawn> {
    let b = drawn.edges;
    let inside = |e: Edges<Length>| {
        b.left <= e.left && e.right <= b.right && b.top <= e.top && e.bottom <= b.bottom
    };
    let held: Vec<Junction> = (squares.iter().copied())
        .filter(|square| inside(square.edges))
        .collect();
    let breaks = |ink: &Ink| ink.dash.is_some_and(|(dash, _)| dash.breaks_line());
    let square = match (
        drawn.inked.as_slice(),
        drawn.past.as_slice(),
        drawn.cuts.as_slice(),
    ) {
        ([ink], [], []) if ink.edges == b && !breaks(ink) => Some(Junction {
            edges: b,
            color: ink.color,
            waves: ink.dash,
            count: held.iter().map(|held| held.count).max().unwrap_or(1),
        }),
        _ => None,
    };
    if !between && square.is_some_and(|square| held == [square]) {
        return None;
    }
    squares.retain(|square| !inside(square.edges));
    squares.extend(square);
    square.is_none().then_some(drawn)
}

#[cfg(test)]
mod tests;
