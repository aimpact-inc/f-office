//! Compound lines as filled outlines: parallel bands along a line, with a gap between each two.

use super::{along, disc};
use crate::{PathCommand, Point};
use f_office_units::Length;
use f_office_units::scale::DRAWING_WHOLE;

/// The outlines of a compound line through `points`, with round caps and round joins: one band
/// between each pair of `edges` in turn, and a half disc of radius `half` beyond each end of the
/// line, which covers the ends of the bands and of the gaps between them.
///
/// `edges` are the signed distances of the bands' edges from the line, across it toward its
/// normal `(-dy, dx)`, in increasing order, two for each band. Each edge follows the line at its
/// distance. On the outer side of a bend it goes round the bend's point on an arc of radius its
/// distance. On the inner side it stops where its two moved pieces cross; where they do not cross
/// within both, it runs to the end of the first and straight on to the start of the next. Every
/// outline turns the same way as the pieces of [`super::round_line`], and a line of one point is
/// a disc of radius `half`.
#[must_use]
pub fn compound_round_line(points: &[Point], half: Length, edges: &[Length]) -> Vec<PathCommand> {
    let mut points = points.to_vec();
    points.dedup();
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let ([.., before_last, _], [_, second, ..]) = (points.as_slice(), points.as_slice()) else {
        return disc(first, half).to_vec();
    };
    let (before_last, second) = (*before_last, *second);
    let mut commands = Vec::new();
    for &[low, high] in edges.as_chunks::<2>().0 {
        let (start, forward) = edge(&points, high);
        let (back_start, back) = reversed(edge(&points, low));
        commands.push(PathCommand::MoveTo(start));
        commands.extend(forward);
        commands.push(PathCommand::LineTo(back_start));
        commands.extend(back);
        commands.push(PathCommand::Close);
    }
    commands.extend(start_cap(first, second, half));
    commands.extend(end_cap(before_last, last, half));
    commands
}

/// The outline of one edge of a compound line through `points`, at the signed distance `offset`
/// across it: its start and the commands after it, to its end.
fn edge(points: &[Point], offset: Length) -> (Point, Vec<PathCommand>) {
    let radius = Length::from_units(offset.units().abs());
    let side = offset.units().signum();
    // Each piece of the line moved across by `offset`, with its step of length `radius` along it.
    let moved: Vec<(Point, Point, Step)> = points
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = *pair else { return None };
            let (ux, uy) = along(a, b, radius)?;
            let step = Step(ux, uy);
            let across = step.normal().times(side);
            Some((across.from(a), across.from(b), step))
        })
        .collect();
    let Some(&(start, _, _)) = moved.first() else {
        return (points.first().copied().unwrap_or_default(), Vec::new());
    };
    let mut commands = Vec::new();
    // Where the current piece starts, as a share of its length (0, or past a crossing).
    let mut from = Share::ZERO;
    for (index, (&(a, b, u), &(c, d, v))) in moved.iter().zip(moved.iter().skip(1)).enumerate() {
        let corner = points.get(index + 1).copied().unwrap_or(b);
        let cross = u.cross(v);
        if cross == 0 && u.dot(v) > 0 {
            commands.push(PathCommand::LineTo(b));
            from = Share::ZERO;
            continue;
        }
        if i128::from(side) * cross < 0 {
            commands.push(PathCommand::LineTo(b));
            commands.extend(arc(corner, (b, u), (c, v), radius, side));
            from = Share::ZERO;
            continue;
        }
        if let Some((point, share)) = crossing((a, b), (c, d), from) {
            commands.push(PathCommand::LineTo(point));
            from = share;
        } else {
            commands.push(PathCommand::LineTo(b));
            commands.push(PathCommand::LineTo(c));
            from = Share::ZERO;
        }
    }
    if let Some(&(_, end, _)) = moved.last() {
        commands.push(PathCommand::LineTo(end));
    }
    (start, commands)
}

/// The commands of the edge that starts at `start` with `commands`, the other way round: its
/// end, and the commands from there back to `start`.
fn reversed((start, commands): (Point, Vec<PathCommand>)) -> (Point, Vec<PathCommand>) {
    let ends: Vec<Point> = std::iter::once(start)
        .chain(commands.iter().filter_map(end_of))
        .collect();
    let mut back = Vec::with_capacity(commands.len());
    for (command, &to) in commands.iter().zip(&ends).rev() {
        back.push(match *command {
            PathCommand::CubicTo(first, second, _) => PathCommand::CubicTo(second, first, to),
            _ => PathCommand::LineTo(to),
        });
    }
    (ends.last().copied().unwrap_or(start), back)
}

/// The point at which a line or curve command ends.
const fn end_of(command: &PathCommand) -> Option<Point> {
    match *command {
        PathCommand::MoveTo(p)
        | PathCommand::LineTo(p)
        | PathCommand::QuadTo(_, p)
        | PathCommand::CubicTo(_, _, p) => Some(p),
        PathCommand::Close => None,
    }
}

/// The curves of the arc of radius `radius` round `corner` from `from` to `to`, whose steps along
/// their pieces are `u` and `v`, on the side `side` of the line: one curve for a turn of up to a
/// right angle, else two, each of the cubic curve of a circle's arc.
fn arc(
    corner: Point,
    (from, u): (Point, Step),
    (to, v): (Point, Step),
    radius: Length,
    side: i64,
) -> Vec<PathCommand> {
    if u.dot(v) >= 0 {
        return vec![arc_piece((from, u), (to, v), radius)];
    }
    let middle = u.plus(v).scaled(radius);
    let point = middle.normal().times(side).from(corner);
    vec![
        arc_piece((from, u), (point, middle), radius),
        arc_piece((point, middle), (to, v), radius),
    ]
}

/// The cubic curve of a circle's arc of radius `radius`, of a turn of at most a right angle, from
/// `from` to `to`, whose directions there are the steps `u` and `v`: its control points lie
/// `4/3 tan(turn / 4)` radii along them.
fn arc_piece((from, u): (Point, Step), (to, v): (Point, Step), radius: Length) -> PathCommand {
    let r = i128::from(radius.units());
    let dot = u.dot(v);
    // `r cos(turn / 2)` and `r sin(turn / 2)` from `r² cos(turn)`.
    let half_cos = ((r * r + dot).max(0) / 2).isqrt();
    let half_sin = ((r * r - dot).max(0) / 2).isqrt();
    // The control points' distance as a share of `r`: `4/3 tan(turn / 4)`, `tan(turn / 4)`
    // being `sin(turn / 2) / (1 + cos(turn / 2))`.
    let (share, whole) = (4 * half_sin, 3 * (r + half_cos));
    if whole == 0 {
        return PathCommand::LineTo(to);
    }
    let along = |step: Step| step.share(share, whole);
    PathCommand::CubicTo(along(u).from(from), along(v).times(-1).from(to), to)
}

/// Where the pieces `first` and `second` of an edge cross, and how far along `second` as a share
/// of its length, when they cross within both and past `from` along `first`.
fn crossing(
    (first_start, first_end): (Point, Point),
    (second_start, second_end): (Point, Point),
    from: Share,
) -> Option<(Point, Share)> {
    let first = Step::between(first_start, first_end);
    let second = Step::between(second_start, second_end);
    let between = Step::between(first_start, second_start);
    let det = first.cross(second);
    if det == 0 {
        return None;
    }
    let along_first = Share::of(between.cross(second), det);
    let along_second = Share::of(between.cross(first), det);
    let within = |share: Share| share.at_least(Share::ZERO) && Share::ONE.at_least(share);
    (within(along_first) && within(along_second) && along_first.at_least(from)).then(|| {
        let point = first.share(along_first.0, along_first.1).from(first_start);
        (point, along_second)
    })
}

/// The half disc of radius `half` beyond the start `a` of the line's first piece `a` to `b`.
fn start_cap(a: Point, b: Point, half: Length) -> Vec<PathCommand> {
    cap(a, along(a, b, half).map(|(ux, uy)| Step(-ux, -uy)))
}

/// The half disc of radius `half` beyond the end `b` of the line's last piece `a` to `b`.
fn end_cap(a: Point, b: Point, half: Length) -> Vec<PathCommand> {
    cap(b, along(a, b, half).map(|(ux, uy)| Step(ux, uy)))
}

/// The half disc round `center` toward the step `out`, whose length is its radius, as two
/// quarter curves that turn as the bands do: from its edge toward the step's normal `(-dy, dx)`
/// to the other.
fn cap(center: Point, out: Option<Step>) -> Vec<PathCommand> {
    let Some(out) = out else {
        return Vec::new();
    };
    let left = out.normal();
    let kappa = |step: Step| step.share(i128::from(super::KAPPA), i128::from(DRAWING_WHOLE));
    let (start, tip, end) = (
        left.from(center),
        out.from(center),
        left.times(-1).from(center),
    );
    vec![
        PathCommand::MoveTo(start),
        PathCommand::CubicTo(kappa(out).from(start), kappa(left).from(tip), tip),
        PathCommand::CubicTo(kappa(left).times(-1).from(tip), kappa(out).from(end), end),
        PathCommand::Close,
    ]
}

/// A step across the page: its lengths across and down.
#[derive(Clone, Copy, Debug)]
struct Step(Length, Length);

impl Step {
    /// The step from `a` to `b`.
    fn between(a: Point, b: Point) -> Self {
        Self(b.x - a.x, b.y - a.y)
    }

    /// The step of the same length turned a right angle toward the normal `(-dy, dx)`.
    fn normal(self) -> Self {
        Self(-self.1, self.0)
    }

    /// The step times `factor`.
    fn times(self, factor: i64) -> Self {
        Self(self.0 * factor, self.1 * factor)
    }

    /// The sum of two steps.
    fn plus(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }

    /// The step `numerator / denominator` of this one, each length rounded toward zero in
    /// `i128`.
    fn share(self, numerator: i128, denominator: i128) -> Self {
        let part = |length: Length| {
            let units = i128::from(length.units()) * numerator / denominator.max(1);
            Length::from_units(i64::try_from(units).unwrap_or(0))
        };
        Self(part(self.0), part(self.1))
    }

    /// The step in the same direction, of length `length`; this step when it has no length.
    fn scaled(self, length: Length) -> Self {
        let (x, y) = (i128::from(self.0.units()), i128::from(self.1.units()));
        let size = (x * x + y * y).isqrt();
        if size == 0 {
            return self;
        }
        self.share(i128::from(length.units()), size)
    }

    /// The point `point` moved by this step.
    fn from(self, point: Point) -> Point {
        Point {
            x: point.x + self.0,
            y: point.y + self.1,
        }
    }

    /// The cross product of two steps, in units squared.
    fn cross(self, other: Self) -> i128 {
        i128::from(self.0.units()) * i128::from(other.1.units())
            - i128::from(self.1.units()) * i128::from(other.0.units())
    }

    /// The dot product of two steps, in units squared.
    fn dot(self, other: Self) -> i128 {
        i128::from(self.0.units()) * i128::from(other.0.units())
            + i128::from(self.1.units()) * i128::from(other.1.units())
    }
}

/// A share of a length, `.0 / .1`, with `.1` above zero.
#[derive(Clone, Copy, Debug)]
struct Share(i128, i128);

impl Share {
    const ZERO: Self = Self(0, 1);
    const ONE: Self = Self(1, 1);

    /// The share `numerator / denominator`, with the sign in the numerator.
    const fn of(numerator: i128, denominator: i128) -> Self {
        if denominator < 0 {
            Self(-numerator, -denominator)
        } else {
            Self(numerator, denominator)
        }
    }

    /// Whether this share is at least `other`.
    fn at_least(self, other: Self) -> bool {
        self.0 * other.1 >= other.0 * self.1
    }
}

#[cfg(test)]
mod tests {
    use super::super::{compound_round_dashes, disc};
    use super::compound_round_line;
    use crate::{PathCommand, Point};
    use f_office_units::Length;

    fn at(x: i64, y: i64) -> Point {
        Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        }
    }

    fn lengths(units: &[i64]) -> Vec<Length> {
        units.iter().copied().map(Length::from_units).collect()
    }

    /// The outlines of `commands`, each from its `MoveTo` to its `Close`.
    fn outlines(commands: &[PathCommand]) -> Vec<&[PathCommand]> {
        commands
            .split_inclusive(|command| matches!(command, PathCommand::Close))
            .collect()
    }

    /// The points at which the commands of an outline end.
    fn corners(commands: &[PathCommand]) -> Vec<Point> {
        commands.iter().filter_map(super::end_of).collect()
    }

    /// Whether every outline turns, and all turn the same way, as the pieces of a round line
    /// do.
    fn turn_alike(outlines: &[&[PathCommand]]) -> bool {
        let turns: Vec<i128> = outlines.iter().map(|outline| turn(outline)).collect();
        turns
            .iter()
            .all(|t| *t != 0 && t.signum() == turns[0].signum())
    }

    /// Twice the signed area of an outline's corners, which gives the way it turns.
    fn turn(commands: &[PathCommand]) -> i128 {
        let corners = corners(commands);
        corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| {
                i128::from(a.x.units()) * i128::from(b.y.units())
                    - i128::from(b.x.units()) * i128::from(a.y.units())
            })
            .sum()
    }

    #[test]
    fn a_straight_double_line_is_two_bands_and_a_half_disc_at_each_end() {
        let commands = compound_round_line(
            &[at(0, 0), at(1000, 0)],
            Length::from_units(30),
            &lengths(&[-30, -10, 10, 30]),
        );
        let outlines = outlines(&commands);
        assert_eq!(outlines.len(), 4);
        assert_eq!(
            outlines[1],
            [
                PathCommand::MoveTo(at(0, 30)),
                PathCommand::LineTo(at(1000, 30)),
                PathCommand::LineTo(at(1000, 10)),
                PathCommand::LineTo(at(0, 10)),
                PathCommand::Close,
            ]
        );
        // The caps span the full width, from one outer edge to the other, beyond the ends.
        assert_eq!(corners(outlines[2]), [at(0, -30), at(-30, 0), at(0, 30)]);
        assert_eq!(
            corners(outlines[3]),
            [at(1000, 30), at(1030, 0), at(1000, -30)]
        );
        assert!(turn_alike(&outlines));
    }

    #[test]
    fn an_edge_goes_round_the_outer_side_of_a_bend_and_stops_at_the_crossing_inside() {
        // The line turns toward its normal (-dy, dx), so the edges at -30 and -10 are outer.
        let commands = compound_round_line(
            &[at(0, 0), at(1000, 0), at(1000, 600)],
            Length::from_units(30),
            &lengths(&[-30, -10, 10, 30]),
        );
        let outlines = outlines(&commands);
        assert_eq!(
            outlines[1][..3],
            [
                PathCommand::MoveTo(at(0, 30)),
                PathCommand::LineTo(at(970, 30)),
                PathCommand::LineTo(at(970, 600)),
            ]
        );
        // The outer band runs out along its edge at -10, round the bend on an arc of radius 10,
        // and comes back along its edge at -30, round the bend on an arc of radius 30.
        let outer = outlines[0];
        let curve_to = |end: Point| {
            outer
                .iter()
                .any(|c| matches!(c, PathCommand::CubicTo(_, _, p) if *p == end))
        };
        assert!(outer.contains(&PathCommand::LineTo(at(1000, -10))));
        assert!(curve_to(at(1010, 0)));
        assert!(outer.contains(&PathCommand::LineTo(at(1030, 0))));
        assert!(curve_to(at(1000, -30)));
        assert!(turn_alike(&outlines));
    }

    #[test]
    fn an_arc_of_a_right_angle_takes_its_controls_at_the_share_of_a_quarter_circle() {
        let radius = 100_000;
        let commands = compound_round_line(
            &[at(0, 0), at(1_000_000, 0), at(1_000_000, 600_000)],
            Length::from_units(radius),
            &lengths(&[-radius, radius]),
        );
        // The outer edge at -radius comes back round the bend, from (1_100_000, 0) to
        // (1_000_000, -radius).
        let end = at(1_000_000, -radius);
        let Some(PathCommand::CubicTo(first, second, _)) = commands
            .iter()
            .find(|c| matches!(c, PathCommand::CubicTo(_, _, p) if *p == end))
            .copied()
        else {
            panic!("no arc at the bend");
        };
        // A quarter circle's controls lie 0.55228 of its radius along its ends' directions.
        assert!(first.x == at(1_100_000, 0).x && (first.y.units() + 55_228).abs() <= 2);
        assert!(second.y == end.y && (second.x.units() - 1_055_228).abs() <= 2);
    }

    #[test]
    fn a_wide_turn_takes_two_curves_round_the_bend() {
        let commands = compound_round_line(
            &[at(0, 0), at(1000, 0), at(0, 300)],
            Length::from_units(30),
            &lengths(&[-30, 30]),
        );
        let curves = outlines(&commands)[0]
            .iter()
            .filter(|c| matches!(c, PathCommand::CubicTo(..)))
            .count();
        // The outer edge, at -30, comes back round the bend in two curves; the inner edge has
        // none.
        assert_eq!(curves, 2);
    }

    #[test]
    fn a_line_of_one_point_is_a_disc() {
        let half = Length::from_units(30);
        let commands = compound_round_line(&[at(5, 5), at(5, 5)], half, &lengths(&[-30, 30]));
        assert_eq!(commands, disc(at(5, 5), half));
    }

    #[test]
    fn each_dash_of_a_dashed_compound_line_is_a_short_compound_line() {
        let half = Length::from_units(3);
        let edges = lengths(&[-3, -1, 1, 3]);
        // Dashes start at 0, 30, 60 and 90; the last ends at the line's end.
        let dashes = compound_round_dashes(
            &[at(0, 0), at(100, 0)],
            half,
            &edges,
            &lengths(&[10, 20]),
            100,
        )
        .unwrap();
        assert_eq!(outlines(&dashes).len(), 4 * 4);
        let first = compound_round_line(&[at(0, 0), at(10, 0)], half, &edges);
        assert_eq!(dashes[..first.len()], first[..]);
    }
}
