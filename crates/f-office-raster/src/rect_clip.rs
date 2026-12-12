//! The exact overlap of a filled path and a group clip that is an axis-aligned rectangle.
//!
//! A clip mask multiplies the coverage of an item by the coverage of the clip in each pixel
//! that both cover in part, so a thin line along the clip's edge loses ink that it has inside
//! the clip. Here the path is cut by the rectangle before the scan, and the pixel gets the
//! coverage of the overlap of the two areas. The cut works on the
//! lines that the rasterizer's own flattener makes of the path, so each line inside the
//! rectangle stays the line that the scan of the whole path sees, and a pixel away from the
//! rectangle's sides keeps its coverage.

use vello_common::flatten::{self, FlattenCtx};
use vello_common::geometry::RectU16;
use vello_cpu::Level;
use vello_cpu::kurbo::{Affine, BezPath, PathEl, Point, Rect};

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

/// The part of a filled path inside `rect`: the lines that the rasterizer's flattener makes of
/// the path at the SIMD `level` of the context, joined into closed polygons, and each polygon cut
/// by the four sides of the rectangle in turn. A point inside the rectangle and the picture keeps
/// its winding number, so either fill rule fills the same area there as it does in the whole
/// path.
pub(crate) fn cut_to_rect(path: &BezPath, rect: Rect, level: Level) -> BezPath {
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
    let mut cut = BezPath::new();
    let mut polygon: Vec<Point> = Vec::new();
    let mut end = None;
    for line in &lines {
        // The flattener writes the lines of a subpath one after the other, each starting where
        // the one before it ends.
        if end != Some(line.p0) {
            add_polygon(&mut polygon, rect, &mut cut);
            polygon.push(pixel_point(line.p0));
        }
        polygon.push(pixel_point(line.p1));
        end = Some(line.p1);
    }
    add_polygon(&mut polygon, rect, &mut cut);
    cut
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

/// Cuts `polygon` by `rect`, adds what is left to `cut` as a closed subpath, and empties
/// `polygon`. A polygon with fewer than three points left adds nothing.
fn add_polygon(polygon: &mut Vec<Point>, rect: Rect, cut: &mut BezPath) {
    let mut points = std::mem::take(polygon);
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
    if let [first, second, third, rest @ ..] = points.as_slice() {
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

#[cfg(test)]
mod tests {
    use vello_cpu::Level;
    use vello_cpu::kurbo::{self, BezPath, Join, Point, Rect, Shape as _, Stroke, StrokeOpts};

    use super::{axis_rect, cut_to_rect};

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
        let cut = cut_to_rect(&triangle, Rect::new(0.0, 0.0, 5.0, 10.0), Level::baseline());
        // Of the triangle's 50, the part left of x = 5 holds 50 - 12.5.
        assert!((cut.area().abs() - 37.5).abs() < 1e-9, "{}", cut.area());
        let away = cut_to_rect(
            &triangle,
            Rect::new(20.0, 20.0, 30.0, 30.0),
            Level::baseline(),
        );
        assert_eq!(away.elements(), []);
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
        let cut = cut_to_rect(&path, Rect::new(5.0, 0.0, 10.0, 10.0), Level::baseline());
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
        let cut = cut_to_rect(&ring, Rect::new(0.0, 10.0, 400.0, 400.0), Level::baseline());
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
