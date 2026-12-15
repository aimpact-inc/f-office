//! Lines and curves as filled outlines, through the strokes of `f_office_paint::stroke`.
//!
//! The player keeps its points as floats in display list units; here they become whole units,
//! and a curve is cut on the page, after the transform, which keeps a Bézier curve's form.

use crate::geometry::Point;
use crate::map::{units, units_f64};
use f_office_paint::stroke::StrokeCap;
use f_office_paint::{self as paint, PathCommand, stroke};
use f_office_units::Length;

/// Upper bound on dashes per polyline to guard against broken files with tiny patterns.
const MAX_DASHES: usize = 16_384;

/// A point in display list units; `None` for a place beyond the range of a length.
pub(crate) fn point(Point { x, y }: Point) -> Option<paint::Point> {
    Some(paint::Point {
        x: Length::from_units(units(x)?),
        y: Length::from_units(units(y)?),
    })
}

/// How the pieces of a stroked line meet at a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Join {
    /// A disc of the line's half width around the corner's point.
    Round,
    /// The outer edges of both pieces run on until they meet; a miter that would reach more than
    /// [`MITER_LIMIT`] half widths past the corner's point is cut there, across the corner's
    /// bisector.
    Miter,
    /// The outer corners of both pieces joined by a straight edge.
    Bevel,
}

/// How far past its corner's point a miter reaches at most, in half widths of the line.
const MITER_LIMIT: f64 = 10.0;

/// One straight piece of a line with a length: its ends and its direction, of length 1.
struct Piece {
    from: paint::Point,
    to: paint::Point,
    direction: (f64, f64),
}

/// The outlines of a line through `points`, `half` thick on each side: a band along each
/// straight piece with a length, `join` at each corner between two pieces, and `cap` at both
/// ends of an open line. A closed line, whose last point repeats its first, is joined at that
/// point too and has no ends. Every outline turns the same way, so that their overlaps stay
/// filled under the nonzero rule. `None` for a place or a thickness beyond the range of a
/// length.
pub(crate) fn line(
    points: &[Point],
    half: f64,
    (cap, join): (StrokeCap, Join),
    closed: bool,
) -> Option<Vec<PathCommand>> {
    let ends: Vec<paint::Point> = points.iter().copied().map(point).collect::<Option<_>>()?;
    let half_len = Length::from_units(units(half)?);
    let pieces = pieces_of(&ends);
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        // A line without length is a dot under round caps, and nothing otherwise.
        let dot = ends.first().filter(|_| !closed && cap == StrokeCap::Round);
        return Some(dot.map_or_else(Vec::new, |at| stroke::disc(*at, half_len).to_vec()));
    };
    let mut out = bands(
        &pieces,
        (half, half_len),
        !closed && cap == StrokeCap::Square,
    )?;
    let closing = (closed && pieces.len() > 1).then_some((last, first));
    for (before, after) in pieces.iter().zip(pieces.iter().skip(1)).chain(closing) {
        out.extend(joint(
            before.to,
            (before.direction, after.direction),
            half,
            join,
        )?);
    }
    if !closed && cap == StrokeCap::Round {
        out.extend(stroke::disc(first.from, half_len));
        out.extend(stroke::disc(last.to, half_len));
    }
    Some(out)
}

/// The straight pieces with a length of a line through `ends`.
fn pieces_of(ends: &[paint::Point]) -> Vec<Piece> {
    ends.windows(2)
        .filter_map(|pair| match pair {
            [from, to] => {
                let (dx, dy) = (units_f64(to.x - from.x), units_f64(to.y - from.y));
                let length = dx.hypot(dy);
                (length > 0.0).then(|| Piece {
                    from: *from,
                    to: *to,
                    direction: (dx / length, dy / length),
                })
            }
            _ => None,
        })
        .collect()
}

/// The bands along `pieces`, `half` thick on each side (as a float and as a length), run on by
/// `half` at the two ends of the line when `square`; `None` for a place beyond the range of a
/// length.
fn bands(
    pieces: &[Piece],
    (half, half_len): (f64, Length),
    square: bool,
) -> Option<Vec<PathCommand>> {
    let mut out = Vec::new();
    let last = pieces.len().saturating_sub(1);
    for (index, piece) in pieces.iter().enumerate() {
        let from = if square && index == 0 {
            shifted(piece.from, piece.direction, -half)?
        } else {
            piece.from
        };
        let to = if square && index == last {
            shifted(piece.to, piece.direction, half)?
        } else {
            piece.to
        };
        out.extend(stroke::band(from, to, half_len).into_iter().flatten());
    }
    Some(out)
}

/// The point `distance` display list units from `at` in the direction `direction`; `None` beyond
/// the range of a length.
fn shifted(at: paint::Point, (dx, dy): (f64, f64), distance: f64) -> Option<paint::Point> {
    point(Point::new(
        units_f64(at.x) + dx * distance,
        units_f64(at.y) + dy * distance,
    ))
}

/// The outline of `join` at `corner`, between a piece that arrives in the direction `before` and
/// one that leaves in the direction `after`, `half` thick on each side; nothing where the line
/// goes straight on. `None` for a place beyond the range of a length.
fn joint(
    corner: paint::Point,
    (before, after): ((f64, f64), (f64, f64)),
    half: f64,
    join: Join,
) -> Option<Vec<PathCommand>> {
    let turn = before.0 * after.1 - before.1 * after.0;
    let along = before.0 * after.0 + before.1 * after.1;
    if turn.abs() < f64::EPSILON && along > 0.0 {
        return Some(Vec::new());
    }
    if join == Join::Round {
        return Some(stroke::disc(corner, Length::from_units(units(half)?)).to_vec());
    }
    // The outer side of the corner is the side away from the turn.
    let side = if turn > 0.0 { -half } else { half };
    let outward = |(x, y): (f64, f64)| (-y * side, x * side);
    let (out_before, out_after) = (outward(before), outward(after));
    let at = (units_f64(corner.x), units_f64(corner.y));
    let step =
        |(x, y): (f64, f64), (dx, dy): (f64, f64), times: f64| (x + dx * times, y + dy * times);
    let end = step(at, out_before, 1.0);
    let start = step(at, out_after, 1.0);
    if join == Join::Bevel {
        return outline(&[at, end, start]);
    }
    // The miter reaches `half` over the cosine of half the turn past the corner's point.
    let cos_half = f64::midpoint(1.0, along).max(0.0).sqrt();
    if cos_half * MITER_LIMIT >= 1.0 {
        let tip = step(
            at,
            (out_before.0 + out_after.0, out_before.1 + out_after.1),
            1.0 / (1.0 + along),
        );
        return outline(&[at, end, tip, start]);
    }
    // A longer miter is cut where it reaches `MITER_LIMIT` half widths along the bisector: each
    // outer edge runs on by `run` to that line.
    let sin_half = f64::midpoint(1.0, -along).max(0.0).sqrt();
    let run = half * (MITER_LIMIT - cos_half) / sin_half;
    let cut_before = step(end, before, run);
    let cut_after = step(start, after, -run);
    outline(&[at, end, cut_before, cut_after, start])
}

/// The closed outline through `corners`, turned as [`stroke::band`] turns; `None` for a place
/// beyond the range of a length.
fn outline(corners: &[(f64, f64)]) -> Option<Vec<PathCommand>> {
    // Twice the signed area: a band's is below 0.
    let area: f64 = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    let mut ordered: Vec<paint::Point> = corners
        .iter()
        .map(|&(x, y)| point(Point::new(x, y)))
        .collect::<Option<_>>()?;
    if area > 0.0 {
        ordered.reverse();
    }
    let mut commands: Vec<PathCommand> = ordered
        .into_iter()
        .enumerate()
        .map(|(index, at)| {
            if index == 0 {
                PathCommand::MoveTo(at)
            } else {
                PathCommand::LineTo(at)
            }
        })
        .collect();
    commands.push(PathCommand::Close);
    Some(commands)
}

/// The outlines of a dashed line through `points`, `half` thick on each side, using `pattern` in
/// display list units and `cap` for dash ends; falls back to the pieces of the solid line when the
/// pattern exceeds [`MAX_DASHES`] or has no positive period.
pub(crate) fn dashed_line(
    points: &[Point],
    half: f64,
    pattern: &[f64],
    cap: StrokeCap,
) -> Option<Vec<PathCommand>> {
    let pts: Vec<paint::Point> = points.iter().copied().map(point).collect::<Option<_>>()?;
    let half_len = Length::from_units(units(half)?);
    let lengths: Option<Vec<Length>> = pattern
        .iter()
        .map(|&v| units(v.max(0.0)).map(Length::from_units))
        .collect();
    if let Some(lengths) = lengths
        && let Some(cmds) = stroke::dashes(&pts, half_len, &lengths, cap, MAX_DASHES)
    {
        return Some(cmds);
    }
    Some(stroke::line_pieces(&pts, half_len))
}

/// The ends of the dashes of a dashed line: the start of its first dash, the end of a last dash
/// that reaches the line's end, and every other end of a dash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DashEnds {
    /// The start of the first dash.
    pub(crate) start: StrokeCap,
    /// Every end of a dash inside the line.
    pub(crate) dash: StrokeCap,
    /// The end of a last dash that reaches the line's end.
    pub(crate) end: StrokeCap,
}

/// The outlines of a dashed line through `points`, `half` thick on each side, by the on and off
/// lengths of `pattern` in display list units along its centerline, from a dash at its first
/// point, with each end of a dash shaped as `ends` says: round ends add a disc and square ends
/// lengthen the dash by `half`, outside the dash's centerline. A last dash of length 0 at the
/// line's end is left out, a length within the rounding of the pattern's lengths to whole units
/// counting as 0: half a unit for each length walked. Falls back to the line's flat pieces when the pattern exceeds
/// [`MAX_DASHES`] or has no positive period; `None` for a place or a length beyond the range of a
/// length.
pub(crate) fn dashed_line_with_ends(
    points: &[Point],
    half: f64,
    pattern: &[f64],
    ends: DashEnds,
) -> Option<Vec<PathCommand>> {
    let pts: Vec<paint::Point> = points.iter().copied().map(point).collect::<Option<_>>()?;
    let half_len = Length::from_units(units(half)?);
    let lengths: Option<Vec<Length>> = pattern
        .iter()
        .map(|&v| units(v.max(0.0)).map(Length::from_units))
        .collect();
    let Some(lines) = lengths.and_then(|lengths| stroke::dash_lines(&pts, &lengths, MAX_DASHES))
    else {
        return Some(stroke::line_pieces(&pts, half_len));
    };
    let line_end = pts.last().copied();
    let mut out = Vec::new();
    for (index, dash) in lines.iter().enumerate() {
        let Some(&last) = dash.last() else {
            continue;
        };
        let reaches_end = index + 1 == lines.len() && Some(last) == line_end;
        // Each dash and gap before this dash rounds its length by at most half a unit.
        let rounding = f64::from(u32::try_from(index).unwrap_or(u32::MAX));
        if reaches_end && index > 0 && centerline_length(dash) <= rounding {
            continue;
        }
        let start = if index == 0 { ends.start } else { ends.dash };
        let end = if reaches_end { ends.end } else { ends.dash };
        out.extend(capped_dash(dash, half_len, start, end));
    }
    Some(out)
}

/// The length of the line through `points`, in display list units.
fn centerline_length(points: &[paint::Point]) -> f64 {
    points
        .windows(2)
        .map(|pair| match pair {
            [a, b] => units_f64(b.x - a.x).hypot(units_f64(b.y - a.y)),
            _ => 0.0,
        })
        .sum()
}

/// The outline of one dash through `dash`, `half` thick on each side, with round joins, the end
/// `start` at its first point and `end` at its last.
fn capped_dash(
    dash: &[paint::Point],
    half: Length,
    start: StrokeCap,
    end: StrokeCap,
) -> Vec<PathCommand> {
    let mut centerline = dash.to_vec();
    if start == StrokeCap::Square
        && let Some(first) = centerline.first_mut()
        && let Some(step) = dash
            .iter()
            .find(|&&p| p != *first)
            .map(|&p| step(p, *first, half))
    {
        first.x += step.0;
        first.y += step.1;
    }
    if end == StrokeCap::Square
        && let Some(last) = centerline.last_mut()
        && let Some(step) = dash
            .iter()
            .rev()
            .find(|&&p| p != *last)
            .map(|&p| step(p, *last, half))
    {
        last.x += step.0;
        last.y += step.1;
    }
    let mut out = stroke::flat_line(&centerline, half);
    for (cap, place) in [(start, dash.first()), (end, dash.last())] {
        if cap == StrokeCap::Round
            && let Some(&place) = place
        {
            out.extend(stroke::disc(place, half));
        }
    }
    out
}

/// The step of length `half` from `from` toward `to` and on past it, in whole units.
fn step(from: paint::Point, to: paint::Point, half: Length) -> (Length, Length) {
    let (dx, dy) = (units_f64(to.x - from.x), units_f64(to.y - from.y));
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return (Length::ZERO, Length::ZERO);
    }
    let share = |d: f64| Length::from_units(units(d * units_f64(half) / length).unwrap_or(0));
    (share(dx), share(dy))
}

/// The points of a cubic Bézier curve after its start, with its controls on the page, in the
/// straight pieces of `f_office_paint::stroke`; `None` for a control beyond the range of a
/// length.
pub(crate) fn cubic(controls: [Point; 4]) -> Option<Vec<Point>> {
    let [a, b, c, d] = controls.map(point);
    let points = stroke::cubic_points([a?, b?, c?, d?])
        .into_iter()
        .map(|p| Point::new(units_f64(p.x), units_f64(p.y)))
        .collect();
    Some(points)
}
