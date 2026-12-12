//! The exact overlap of a filled path and a group clip that is an axis-aligned rectangle.
//!
//! A clip mask multiplies the coverage of an item by the coverage of the clip in each pixel
//! that both cover in part, so a thin line along the clip's edge loses ink that it has inside
//! the clip. Here the path is cut by the rectangle before the scan, and the pixel gets the
//! coverage of the overlap of the two areas. The cut works on the
//! lines that the rasterizer's own flattener makes of the path, so each line inside the
//! rectangle stays the line that the scan of the whole path sees, and a pixel away from the
//! rectangle's sides keeps its coverage.
//!
//! The rasterizer sums the signed area of each outline in a pixel and applies the fill rule to
//! the sum, which gives the coverage of the filled area only where the path winds at most once
//! in the pixel, and one way. In a pixel that a side of the rectangle crosses, the part outside
//! the rectangle has no winding, so where the path winds twice or more inside it, or both ways,
//! the cut fills the pixels along the rectangle's sides with the pieces of the area that the
//! fill rule fills, each wound once.

use vello_common::flatten::{self, FlattenCtx};
use vello_common::geometry::RectU16;
use vello_cpu::Level;
use vello_cpu::kurbo::{Affine, BezPath, PathEl, Point, Rect};
use vello_cpu::peniko::Fill;

/// Two coordinates in pixels closer than this are the same line of a rectangle.
const SAME_PIXELS: f64 = 1e-9;

/// The box in pixels that [`cut_to_rect`] gives the rasterizer's flattener: the largest that it
/// takes. The flattener leaves out a curve whose points all lie above the box's top, right of
/// its right side or below its bottom.
const FLATTENED: RectU16 = RectU16::new(0, 0, u16::MAX, u16::MAX);

/// The rectangle of a path that is one rectangle with horizontal and vertical sides, or `None`
/// for any other path: four corners, each side horizontal or vertical in turn, closed or not.
pub(crate) fn axis_rect(path: &BezPath) -> Option<Rect> {
    let mut corners: Vec<Point> = Vec::with_capacity(5);
    let mut closed = false;
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) if corners.is_empty() => corners.push(p),
            PathEl::LineTo(p) if !corners.is_empty() && !closed => corners.push(p),
            PathEl::ClosePath if !corners.is_empty() && !closed => closed = true,
            _ => return None,
        }
    }
    if corners.len() == 5
        && corners
            .first()
            .zip(corners.last())
            .is_some_and(|(a, b)| same(*a, *b))
    {
        corners.pop();
    }
    let [p0, p1, p2, p3] = <[Point; 4]>::try_from(corners).ok()?;
    let level = |from: Point, to: Point| {
        (from.y - to.y).abs() < SAME_PIXELS && (from.x - to.x).abs() >= SAME_PIXELS
    };
    let upright = |from: Point, to: Point| {
        (from.x - to.x).abs() < SAME_PIXELS && (from.y - to.y).abs() >= SAME_PIXELS
    };
    let level_first = level(p0, p1) && upright(p1, p2) && level(p2, p3) && upright(p3, p0);
    let upright_first = upright(p0, p1) && level(p1, p2) && upright(p2, p3) && level(p3, p0);
    (level_first || upright_first).then(|| Rect::from_points(p0, p2))
}

fn same(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < SAME_PIXELS && (a.y - b.y).abs() < SAME_PIXELS
}

/// The part of a path inside `rect` that `fill` fills: the lines that the rasterizer's
/// flattener makes of the path at the SIMD `level` of the context, joined into closed polygons,
/// and each polygon cut by the four sides of the rectangle in turn. A point inside the rectangle
/// and the picture keeps its winding number, so either fill rule fills the same area there as it
/// does in the whole path.
///
/// Where a pixel that a side of the rectangle crosses holds a part inside the rectangle that the
/// path winds twice or more, or parts that it winds both ways, the polygons are cut by the
/// rectangle of the whole pixels inside the rectangle instead, and the pixels along the sides
/// get the pieces of the area that `fill` fills there ([`Band::sweep`]), so that the rasterizer
/// gives each of them the coverage of that area.
pub(crate) fn cut_to_rect(path: &BezPath, rect: Rect, level: Level, fill: Fill) -> BezPath {
    let polygons = polygons(path, level);
    let (bands, whole) = edge_bands(rect);
    let sweeps = bands.map(|band| band.sweep(&polygons, fill));
    let mut cut = BezPath::new();
    if !sweeps.iter().any(|sweep| sweep.mixed) {
        for polygon in &polygons {
            add_closed(&cut_polygon(polygon, rect), &mut cut);
        }
        return cut;
    }
    if whole.area() > 0.0 {
        for polygon in &polygons {
            add_closed(&cut_polygon(polygon, whole), &mut cut);
        }
    }
    for piece in sweeps.iter().flat_map(|sweep| &sweep.pieces) {
        add_closed(piece, &mut cut);
    }
    cut
}

/// The closed polygons of the lines that the rasterizer's flattener makes of `path`.
fn polygons(path: &BezPath, level: Level) -> Vec<Vec<Point>> {
    let mut lines = Vec::new();
    // Each curve that the flattener would leave out goes in as the line between its ends, so
    // that every subpath stays closed; the scan of the cut path culls as the scan of the whole
    // path does.
    flatten::fill(
        level,
        with_outside_curves_as_lines(path),
        Affine::IDENTITY,
        &mut lines,
        &mut FlattenCtx::default(),
        FLATTENED,
    );
    let mut polygons: Vec<Vec<Point>> = Vec::new();
    let mut end = None;
    for line in &lines {
        // The flattener writes the lines of a subpath one after the other, each starting where
        // the one before it ends.
        if end != Some(line.p0) {
            polygons.push(vec![pixel_point(line.p0)]);
        }
        if let Some(polygon) = polygons.last_mut() {
            polygon.push(pixel_point(line.p1));
        }
        end = Some(line.p1);
    }
    polygons
}

/// The elements of `path`, with each curve that the flattener leaves out given as a line from
/// its start to its end: a curve whose start and control points and end all lie above the top of
/// [`FLATTENED`], all right of its right side or all below its bottom, as the flattener tests
/// them. The flattener makes no line of such a curve and starts its next line at the curve's
/// end, so the lines of the curve's subpath would no longer join into one closed polygon, and
/// [`cut_to_rect`] would close each piece on its own, across the picture. The line lies on the
/// same side of the box as the curve's points, so it changes the winding number of no point in
/// the box, and every other element keeps the lines that the flattener makes of it.
fn with_outside_curves_as_lines(path: &BezPath) -> impl Iterator<Item = PathEl> + '_ {
    let top = f64::from(FLATTENED.y0);
    let right = f64::from(FLATTENED.x1);
    let bottom = f64::from(FLATTENED.y1);
    let outside = move |points: &[Point]| {
        points.iter().all(|p| p.x > right)
            || points.iter().all(|p| p.y < top)
            || points.iter().all(|p| p.y > bottom)
    };
    // The current point and the start of the current subpath.
    let ends = (Point::ZERO, Point::ZERO);
    path.elements()
        .iter()
        .scan(ends, move |(current, start), &element| {
            let element = match element {
                PathEl::QuadTo(p1, p2) if outside(&[*current, p1, p2]) => PathEl::LineTo(p2),
                PathEl::CurveTo(p1, p2, p3) if outside(&[*current, p1, p2, p3]) => {
                    PathEl::LineTo(p3)
                }
                other => other,
            };
            match element {
                PathEl::MoveTo(p) => (*current, *start) = (p, p),
                PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                    *current = p;
                }
                PathEl::ClosePath => *current = *start,
            }
            Some(element)
        })
}

fn pixel_point(p: flatten::Point) -> Point {
    Point::new(f64::from(p.x), f64::from(p.y))
}

/// The part of `polygon` inside `rect`: the polygon cut by the four sides of the rectangle in
/// turn.
fn cut_polygon(polygon: &[Point], rect: Rect) -> Vec<Point> {
    let mut points = polygon.to_vec();
    // The signed distance inside each side: from the left, the right, the top and the bottom.
    let sides = [
        (true, rect.x0, 1.0),
        (true, rect.x1, -1.0),
        (false, rect.y0, 1.0),
        (false, rect.y1, -1.0),
    ];
    for (across, limit, sign) in sides {
        points = cut_by(&points, |p: Point| {
            let coordinate = if across { p.x } else { p.y };
            sign * (coordinate - limit)
        });
    }
    points
}

/// Adds `points` to `cut` as a closed subpath. Fewer than three points add nothing.
fn add_closed(points: &[Point], cut: &mut BezPath) {
    if let [first, second, third, rest @ ..] = points {
        cut.move_to(*first);
        for p in [second, third].into_iter().chain(rest) {
            cut.line_to(*p);
        }
        cut.close_path();
    }
}

/// The polygon `points` cut by one side, the points whose `inside` is at least 0: each point
/// inside stays, and each edge that crosses the side gives the point where it crosses.
fn cut_by(points: &[Point], inside: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut kept = Vec::with_capacity(points.len() + 2);
    let Some(&last) = points.last() else {
        return kept;
    };
    let mut previous = (last, inside(last));
    for &current in points {
        let distance = inside(current);
        if (previous.1 >= 0.0) != (distance >= 0.0) {
            kept.push(
                previous
                    .0
                    .lerp(current, previous.1 / (previous.1 - distance)),
            );
        }
        if distance >= 0.0 {
            kept.push(current);
        }
        previous = (current, distance);
    }
    kept
}

/// The pixels that the sides of `rect` cross, as four bands of the rectangle, and the rectangle
/// of the whole pixels inside them: a band along the top and one along the bottom, each the
/// rectangle's width and the part of one row of pixels inside it, and a band along each side
/// between them, the part of one column of pixels inside it. The bands and the rectangle of
/// whole pixels make the rectangle up; a side that lies between two rows or columns of pixels
/// has a band of no area.
fn edge_bands(rect: Rect) -> ([Band; 4], Rect) {
    let (left, right) = whole_pixels(rect.x0, rect.x1);
    let (top, bottom) = whole_pixels(rect.y0, rect.y1);
    let bands = [
        Band {
            along: (rect.x0, rect.x1),
            across: (rect.y0, top),
            upright: false,
        },
        Band {
            along: (rect.x0, rect.x1),
            across: (bottom, rect.y1),
            upright: false,
        },
        Band {
            along: (top, bottom),
            across: (rect.x0, left),
            upright: true,
        },
        Band {
            along: (top, bottom),
            across: (right, rect.x1),
            upright: true,
        },
    ];
    (bands, Rect::new(left, top, right, bottom))
}

/// The part of the span from `start` to `end` that whole pixels cover: from the first whole
/// pixel's start to the last one's end, or an empty part at `end` when no pixel lies wholly
/// inside the span.
fn whole_pixels(start: f64, end: f64) -> (f64, f64) {
    let first = start.ceil().min(end);
    (first, end.floor().max(first))
}

/// A part of the rectangle along one of its sides, inside one row or column of pixels. Its
/// frame gives each point as how far it lies along the band (`x`) and across it (`y`).
#[derive(Clone, Copy, Debug)]
struct Band {
    /// Where the band starts and ends along its length, in pixels.
    along: (f64, f64),
    /// Where it starts and ends across, in pixels, within one row or column of pixels.
    across: (f64, f64),
    /// Whether the band runs down the picture, along a side of the rectangle, so that its
    /// length lies along the picture's y and its width along x.
    upright: bool,
}

/// What [`Band::sweep`] finds in a band.
#[derive(Debug, Default)]
struct Sweep {
    /// Whether one pixel of the band holds a part that the path winds twice or more, or parts
    /// that it winds both ways.
    mixed: bool,
    /// The pieces of the band that the fill rule fills, each a polygon of the picture wound
    /// once, the same way as the others.
    pieces: Vec<Vec<Point>>,
}

/// A line of the path in a band's frame, from its end nearer the band's start across to the
/// other.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: Point,
    end: Point,
    /// What the winding number gains past the line, along the band: 1 when the path runs from
    /// `start` to `end`, and -1 when it runs back.
    turn: i32,
}

impl Span {
    /// The line from `from` to `to`, in a band's frame, or `None` when it runs along the band.
    fn of(from: Point, to: Point) -> Option<Self> {
        if from.y < to.y {
            Some(Self {
                start: from,
                end: to,
                turn: 1,
            })
        } else if to.y < from.y {
            Some(Self {
                start: to,
                end: from,
                turn: -1,
            })
        } else {
            None
        }
    }

    /// Where the line lies along the band at `across`.
    fn along_at(self, across: f64) -> f64 {
        let share = (across - self.start.y) / (self.end.y - self.start.y);
        self.start.x + (self.end.x - self.start.x) * share
    }

    /// Where across the band, between `low` and `high`, this line and `other` cross, or `None`
    /// when they do not cross there.
    fn crossing(self, other: Self, (low, high): (f64, f64)) -> Option<f64> {
        let from = self.start.y.max(other.start.y).max(low);
        let to = self.end.y.min(other.end.y).min(high);
        if to <= from {
            return None;
        }
        let gap = |across: f64| self.along_at(across) - other.along_at(across);
        let (before, after) = (gap(from), gap(to));
        ((before < 0.0 && after > 0.0) || (before > 0.0 && after < 0.0))
            .then(|| from + (to - from) * (before / (before - after)))
    }
}

/// A line of the path across one slab of a band: where it lies along the band at the slab's two
/// sides and at its middle.
#[derive(Clone, Copy, Debug)]
struct SlabLine {
    low: f64,
    high: f64,
    middle: f64,
    turn: i32,
}

/// The pixels along a band in which the path winds one way, and those in which it winds the
/// other, each as the start and the end of a run of whole pixels.
#[derive(Debug, Default)]
struct WindingPixels {
    positive: Vec<(f64, f64)>,
    negative: Vec<(f64, f64)>,
}

impl WindingPixels {
    /// Whether one pixel holds parts of both.
    fn meet(self) -> bool {
        let (positive, negative) = (joined(self.positive), joined(self.negative));
        let (mut one, mut other) = (positive.iter().peekable(), negative.iter().peekable());
        while let (Some(&&a), Some(&&b)) = (one.peek(), other.peek()) {
            if a.0 < b.1 && b.0 < a.1 {
                return true;
            }
            if a.1 <= b.1 {
                one.next();
            } else {
                other.next();
            }
        }
        false
    }
}

/// The runs `runs` in order, each run that meets the one before it joined to it.
fn joined(mut runs: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<(f64, f64)> = Vec::with_capacity(runs.len());
    for run in runs {
        match joined.last_mut() {
            Some(last) if run.0 <= last.1 => last.1 = last.1.max(run.1),
            _ => joined.push(run),
        }
    }
    joined
}

impl Band {
    /// A point of the picture in the band's frame, or a point of the frame in the picture.
    fn turned(self, p: Point) -> Point {
        if self.upright {
            Point::new(p.y, p.x)
        } else {
            p
        }
    }

    /// The winding of the polygons in the band, and the pieces of it that `fill` fills. The
    /// band is cut across at each end of a line of the polygons and at each crossing of two of
    /// them inside it, into slabs in which no two lines cross; in each slab, the lines are
    /// taken along the band in order, the winding number of each part between two of them is
    /// counted from the start, and each run of parts that the rule fills becomes one piece.
    fn sweep(self, polygons: &[Vec<Point>], fill: Fill) -> Sweep {
        let mut sweep = Sweep::default();
        if !(self.along.0 < self.along.1 && self.across.0 < self.across.1) {
            return sweep;
        }
        let spans = self.spans(polygons);
        let mut winding = WindingPixels::default();
        for slab in self.cuts(&spans).windows(2) {
            if let &[low, high] = slab {
                self.slab(&spans, (low, high), fill, &mut sweep, &mut winding);
            }
        }
        sweep.mixed |= winding.meet();
        sweep
    }

    /// The lines of the polygons, in the band's frame, that reach into the band.
    fn spans(self, polygons: &[Vec<Point>]) -> Vec<Span> {
        let (low, high) = self.across;
        polygons
            .iter()
            .flat_map(|polygon| polygon.iter().zip(polygon.iter().cycle().skip(1)))
            .filter_map(|(&from, &to)| Span::of(self.turned(from), self.turned(to)))
            .filter(|span| span.end.y > low && span.start.y < high)
            .collect()
    }

    /// Where the band is cut across, in order: its two sides, each end of a line inside it,
    /// and each crossing of two lines inside it.
    fn cuts(self, spans: &[Span]) -> Vec<f64> {
        let (low, high) = self.across;
        let inside = |across: f64| low < across && across < high;
        let mut cuts = vec![low, high];
        cuts.extend(
            spans
                .iter()
                .flat_map(|span| [span.start.y, span.end.y])
                .filter(|&across| inside(across)),
        );
        // Two lines can cross only where their places along the band overlap.
        let mut reach: Vec<(f64, f64, Span)> = spans
            .iter()
            .map(|&span| {
                let from = span.along_at(span.start.y.max(low));
                let to = span.along_at(span.end.y.min(high));
                (from.min(to), from.max(to), span)
            })
            .collect();
        reach.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (index, &(_, last, span)) in reach.iter().enumerate() {
            for &(first, _, other) in reach.iter().skip(index + 1) {
                if first > last {
                    break;
                }
                cuts.extend(
                    span.crossing(other, self.across)
                        .filter(|&across| inside(across)),
                );
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        cuts
    }

    /// Sweeps the slab of the band from `low` to `high` across it: adds the pieces that `fill`
    /// fills to `sweep`, and notes the winding of each part.
    fn slab(
        self,
        spans: &[Span],
        (low, high): (f64, f64),
        fill: Fill,
        sweep: &mut Sweep,
        winding: &mut WindingPixels,
    ) {
        let middle = f64::midpoint(low, high);
        let mut lines: Vec<SlabLine> = spans
            .iter()
            .filter(|span| span.start.y < high && span.end.y > low)
            .map(|span| SlabLine {
                low: span.along_at(low),
                high: span.along_at(high),
                middle: span.along_at(middle),
                turn: span.turn,
            })
            .collect();
        lines.sort_by(|a, b| a.middle.total_cmp(&b.middle));
        let mut number = 0;
        let mut filled_from = None;
        for (index, &line) in lines.iter().enumerate() {
            number += line.turn;
            let fills = match fill {
                Fill::NonZero => number != 0,
                Fill::EvenOdd => number % 2 != 0,
            };
            match filled_from {
                None if fills => filled_from = Some(line),
                Some(first) if !fills => {
                    sweep.pieces.push(self.piece(first, line, (low, high)));
                    filled_from = None;
                }
                _ => {}
            }
            if let Some(&next) = lines.get(index + 1) {
                self.note(line, next, number, sweep, winding);
            }
        }
    }

    /// Notes that the part of a slab between the lines `left` and `right` has the winding
    /// number `number`: a part with area inside the band that the path winds twice or more
    /// makes the band mixed, and one that it winds once adds its pixels to `winding`.
    fn note(
        self,
        left: SlabLine,
        right: SlabLine,
        number: i32,
        sweep: &mut Sweep,
        winding: &mut WindingPixels,
    ) {
        let width = (right.low - left.low) + (right.high - left.high);
        let from = left.low.min(left.high).max(self.along.0);
        let to = right.low.max(right.high).min(self.along.1);
        if number == 0 || width <= 0.0 || to <= from {
            return;
        }
        let pixels = (from.floor(), to.ceil());
        match number {
            1 => winding.positive.push(pixels),
            -1 => winding.negative.push(pixels),
            _ => sweep.mixed = true,
        }
    }

    /// The part of a slab from `low` to `high` across the band between the lines `left` and
    /// `right`, inside the band, as a polygon of the picture.
    fn piece(self, left: SlabLine, right: SlabLine, (low, high): (f64, f64)) -> Vec<Point> {
        let corners = [
            Point::new(left.low, low),
            Point::new(right.low, low),
            Point::new(right.high, high),
            Point::new(left.high, high),
        ];
        let after_start = cut_by(&corners, |p| p.x - self.along.0);
        let inside = cut_by(&after_start, |p| self.along.1 - p.x);
        let mut piece: Vec<Point> = inside.into_iter().map(|p| self.turned(p)).collect();
        // Turning the frame turns the polygon the other way round; this turns it back, so that
        // every piece winds the same way.
        if self.upright {
            piece.reverse();
        }
        piece
    }
}

#[cfg(test)]
mod tests {
    use vello_cpu::Level;
    use vello_cpu::kurbo::{
        self, BezPath, Join, PathEl, Point, Rect, Shape as _, Stroke, StrokeOpts,
    };

    use super::{axis_rect, cut_to_rect};
    use vello_cpu::peniko::Fill;

    fn polygon(points: &[(f64, f64)]) -> BezPath {
        let mut path = BezPath::new();
        let mut points = points.iter().map(|&(x, y)| Point::new(x, y));
        if let Some(first) = points.next() {
            path.move_to(first);
        }
        for p in points {
            path.line_to(p);
        }
        path.close_path();
        path
    }

    #[test]
    fn finds_a_rectangle_with_horizontal_and_vertical_sides_and_no_other_path() {
        let square = polygon(&[(1.0, 2.0), (5.0, 2.0), (5.0, 7.0), (1.0, 7.0)]);
        assert_eq!(axis_rect(&square), Some(Rect::new(1.0, 2.0, 5.0, 7.0)));
        let back = polygon(&[(1.0, 2.0), (1.0, 7.0), (5.0, 7.0), (5.0, 2.0), (1.0, 2.0)]);
        assert_eq!(axis_rect(&back), Some(Rect::new(1.0, 2.0, 5.0, 7.0)));
        let turned = polygon(&[(3.0, 0.0), (6.0, 3.0), (3.0, 6.0), (0.0, 3.0)]);
        assert_eq!(axis_rect(&turned), None);
        let triangle = polygon(&[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]);
        assert_eq!(axis_rect(&triangle), None);
        let mut two = square.clone();
        two.extend(
            polygon(&[(8.0, 8.0), (9.0, 8.0), (9.0, 9.0), (8.0, 9.0)])
                .elements()
                .iter()
                .copied(),
        );
        assert_eq!(axis_rect(&two), None);
    }

    #[test]
    fn keeps_the_area_of_the_path_inside_the_rectangle() {
        let triangle = polygon(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]);
        let cut = cut_to_rect(
            &triangle,
            Rect::new(0.0, 0.0, 5.0, 10.0),
            Level::baseline(),
            Fill::NonZero,
        );
        // Of the triangle's 50, the part left of x = 5 holds 50 - 12.5.
        assert!((cut.area().abs() - 37.5).abs() < 1e-9, "{}", cut.area());
        let away = cut_to_rect(
            &triangle,
            Rect::new(20.0, 20.0, 30.0, 30.0),
            Level::baseline(),
            Fill::NonZero,
        );
        assert_eq!(away.elements(), []);
    }

    /// Two squares drawn the same way round, the inner one from (2, 2) to (8, 8) inside the
    /// outer one from (0, 0) to (10, 10).
    fn nested_squares() -> BezPath {
        let mut path = polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        path.extend(
            polygon(&[(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)])
                .elements()
                .iter()
                .copied(),
        );
        path
    }

    #[test]
    fn fills_the_pixels_on_the_rectangles_sides_with_the_area_that_the_rule_fills() {
        // The rectangle's sides cross the pixels at 2.5 and at 8.5 across and down. Its edge
        // pixels along the top and the left hold parts that the squares wind twice, beside the
        // parts outside the rectangle that they do not wind: there the cut winds once wherever
        // the rule fills, and nowhere else. Inside the whole pixels, from 3 to 8, it keeps the
        // squares' winding.
        let rect = Rect::new(2.5, 2.5, 8.5, 8.5);
        for (fill, twice) in [(Fill::EvenOdd, 0), (Fill::NonZero, 1)] {
            let cut = cut_to_rect(&nested_squares(), rect, Level::baseline(), fill);
            let windings = [
                ((5.0, 2.75), twice),
                ((2.75, 5.0), twice),
                ((2.75, 2.75), twice),
                ((7.9, 2.75), twice),
                ((8.25, 2.75), 1),
                ((8.25, 5.0), 1),
                ((5.0, 8.4), 1),
                ((8.25, 8.25), 1),
                ((5.0, 5.0), 2),
                ((5.0, 2.4), 0),
                ((8.6, 5.0), 0),
            ];
            for ((x, y), expected) in windings {
                let winding = cut.winding(Point::new(x, y)).abs();
                assert_eq!(winding, expected, "{fill:?} at ({x}, {y})");
            }
        }
    }

    #[test]
    fn cuts_each_outline_on_its_own_where_no_edge_pixel_holds_two_windings() {
        // A square with a square hole drawn the other way round: inside the rectangle, the path
        // winds once or not at all, so the cut gives one polygon for each outline.
        let mut path = polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        path.extend(
            polygon(&[(2.0, 2.0), (2.0, 8.0), (8.0, 8.0), (8.0, 2.0)])
                .elements()
                .iter()
                .copied(),
        );
        let rect = Rect::new(2.5, 2.5, 8.5, 8.5);
        for fill in [Fill::EvenOdd, Fill::NonZero] {
            let cut = cut_to_rect(&path, rect, Level::baseline(), fill);
            let outlines = cut
                .elements()
                .iter()
                .filter(|element| matches!(element, PathEl::MoveTo(_)))
                .count();
            assert_eq!(outlines, 2, "{fill:?}");
            assert_eq!(cut.winding(Point::new(8.25, 5.0)).abs(), 1, "{fill:?}");
            assert_eq!(cut.winding(Point::new(5.0, 2.75)), 0, "{fill:?}");
        }
    }

    #[test]
    fn keeps_the_winding_of_each_point_inside_the_rectangle() {
        // Two squares drawn the same way round: the inner one has winding 2, which the
        // even-odd rule leaves empty. The cut keeps both parts of each square inside the
        // rectangle, with their direction.
        let mut path = polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        path.extend(
            polygon(&[(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)])
                .elements()
                .iter()
                .copied(),
        );
        let cut = cut_to_rect(
            &path,
            Rect::new(5.0, 0.0, 10.0, 10.0),
            Level::baseline(),
            Fill::NonZero,
        );
        assert_eq!(cut.winding(Point::new(6.0, 5.0)).abs(), 2);
        assert_eq!(cut.winding(Point::new(9.0, 5.0)).abs(), 1);
        assert_eq!(cut.winding(Point::new(4.0, 5.0)), 0);
    }

    #[test]
    fn keeps_each_subpath_closed_when_its_curves_lie_above_the_picture() {
        // The outline of a line 12 pixels wide with round corners along a rectangle drawn from
        // its bottom left corner, as a PDF's `re` draws one: its outer outline turns at each
        // corner along a curve, and the curves of the two top corners lie wholly above the
        // picture's top, y = 0, between the outline's lines up the right side and down the left.
        let mut frame = BezPath::new();
        frame.move_to((20.0, 300.0));
        frame.line_to((200.0, 300.0));
        frame.line_to((200.0, -20.0));
        frame.line_to((20.0, -20.0));
        frame.close_path();
        let line = Stroke::new(12.0).with_join(Join::Round);
        let ring = kurbo::stroke(frame, &line, &StrokeOpts::default(), 0.01);
        let cut = cut_to_rect(
            &ring,
            Rect::new(0.0, 10.0, 400.0, 400.0),
            Level::baseline(),
            Fill::NonZero,
        );
        for (x, y) in [(30.0, 20.0), (100.0, 50.0), (60.0, 250.0), (190.0, 290.0)] {
            assert_eq!(
                cut.winding(Point::new(x, y)),
                0,
                "inside the line at ({x}, {y})"
            );
        }
        for (x, y) in [(17.0, 50.0), (203.0, 50.0), (100.0, 303.0), (17.0, 290.0)] {
            assert_ne!(
                cut.winding(Point::new(x, y)),
                0,
                "on the line at ({x}, {y})"
            );
        }
    }
}
