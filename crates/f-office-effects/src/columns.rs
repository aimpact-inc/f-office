//! The triangles of a 3-D column chart in its picture: the gridlines on its walls, then each
//! column, each over what comes before it, in an oblique projection: a box column's right
//! side, top and front, or the lit surface of a round or pointed column.

mod light;
mod shapes;

use crate::samples::{CornerLight, Projected, Triangle, TriangleFill};
use crate::{ColumnChart, ColumnShape, PicturePoint, PixelLength, SUBPIXELS, Share, WHOLE, trig};
use light::{FRONT, FlatLight, SIDE, TOP};

/// A point or a direction in the chart before the projection: across to the right, up, and in
/// depth away from the viewer.
type Vector = [f64; 3];

/// The direction straight up.
const UP: Vector = [0.0, 1.0, 0.0];

/// The dot product of `a` and `b`.
fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `vector` made of length one; a vector of no length stays as it is.
fn unit(vector: Vector) -> Vector {
    let length = dot(vector, vector).sqrt();
    if length == 0.0 {
        vector
    } else {
        vector.map(|part| part / length)
    }
}

/// The figure of a chart in a picture: the scales from the chart's pixels to the picture's
/// across and down, where the floor's front left corner lands, and the steps of one unit of
/// depth.
struct Projection {
    scale: (f64, f64),
    origin: (f64, f64),
    depth_step: (f64, f64),
}

impl Projection {
    /// The figure of `chart` in a picture of `size`, or `None` when the chart has no front.
    /// The figure fills the picture's pixels across and down, each with its own scale: the
    /// box has the figure's shape, and its picture has its sides' pixels rounded up, so that
    /// the figure keeps its shape on the page, where the picture covers the box.
    fn of((width, height): (u32, u32), chart: &ColumnChart) -> Option<Self> {
        let needs = Needs::of(chart)?;
        let scale = (
            f64::from(width) / needs.width,
            f64::from(height) / needs.height,
        );
        let margin = pixels(chart.margin);
        Some(Self {
            scale,
            origin: (scale.0 * margin, f64::from(height) - scale.1 * margin),
            depth_step: (needs.sin_turn, needs.sin_tilt),
        })
    }

    /// Where the point `across`, `up` and `depth` of the chart lands in the picture, in pixels.
    fn project(&self, (across, up, depth): (f64, f64, f64)) -> (f64, f64) {
        (
            self.origin.0 + self.scale.0 * (across + depth * self.depth_step.0),
            self.origin.1 - self.scale.1 * (up + depth * self.depth_step.1),
        )
    }
}

/// The size of a chart's figure with its margins before the scale, with the sines of its view.
struct Needs {
    width: f64,
    height: f64,
    sin_turn: f64,
    sin_tilt: f64,
}

impl Needs {
    /// The needs of `chart`, or `None` when its front has no width or height.
    fn of(chart: &ColumnChart) -> Option<Self> {
        let front = (pixels(chart.front_width), pixels(chart.front_height));
        if front.0 <= 0.0 || front.1 <= 0.0 {
            return None;
        }
        let (sin_turn, _) = trig::sin_cos(chart.turn.0);
        let (sin_tilt, _) = trig::sin_cos(chart.tilt.0);
        let depth = pixels(chart.floor_depth);
        let (margin, room) = (pixels(chart.margin), pixels(chart.room));
        Some(Self {
            width: front.0 + (depth + room) * sin_turn + 2.0 * margin,
            height: front.1 + (depth + room) * sin_tilt + 2.0 * margin,
            sin_turn,
            sin_tilt,
        })
    }
}

/// The share of `bounds` that the box of `chart`'s figure takes.
pub(crate) fn box_shares_in(
    chart: &ColumnChart,
    (bound_width, bound_height): (PixelLength, PixelLength),
) -> Option<(Share, Share)> {
    let needs = Needs::of(chart)?;
    let (bw, bh) = (pixels(bound_width), pixels(bound_height));
    if bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let scale = (bw / needs.width).min(bh / needs.height);
    Some((
        share_of(scale * needs.width / bw)?,
        share_of(scale * needs.height / bh)?,
    ))
}

/// Where the point `across` and `up` of `chart`'s front lands in a picture of `size`.
pub(crate) fn front_point(
    size: (u32, u32),
    chart: &ColumnChart,
    (across, up): (PixelLength, PixelLength),
) -> Option<PicturePoint> {
    let projection = Projection::of(size, chart)?;
    let (x, y) = projection.project((pixels(across), pixels(up), 0.0));
    Some(PicturePoint {
        across: share_of(x / f64::from(size.0))?,
        down: share_of(y / f64::from(size.1))?,
    })
}

/// The triangles of `chart` in a picture of `size`, the later over the earlier, or `None`
/// when the chart has no front.
pub(crate) fn triangles(size: (u32, u32), chart: &ColumnChart) -> Option<Vec<Triangle>> {
    let projection = Projection::of(size, chart)?;
    let light = FlatLight::of(projection.depth_step);
    let mut faces = Faces::default();
    let (width, height, depth) = (
        pixels(chart.front_width),
        pixels(chart.front_height),
        pixels(chart.floor_depth),
    );
    push_walls(
        (&projection, &light),
        &mut faces,
        chart,
        (width, height, depth),
    );
    for line in &chart.gridlines {
        let up = pixels(line.height);
        let half = projection.scale.1 * pixels(line.width) / 2.0;
        let back_left = projection.project((0.0, up, depth));
        let back_right = projection.project((width, up, depth));
        let front_left = projection.project((0.0, up, 0.0));
        faces.line((front_left, back_left), half, line.color);
        faces.line((back_left, back_right), half, line.color);
    }
    for line in &chart.vertical_gridlines {
        let across = pixels(line.height);
        let half = projection.scale.0 * pixels(line.width) / 2.0;
        let front_bottom = projection.project((across, 0.0, 0.0));
        let back_bottom = projection.project((across, 0.0, depth));
        let back_top = projection.project((across, height, depth));
        faces.line((front_bottom, back_bottom), half, line.color);
        faces.line((back_bottom, back_top), half, line.color);
    }
    for column in &chart.columns {
        push_column((&projection, &light), &mut faces, column);
    }
    Some(faces.triangles)
}

/// Paints the back wall, left side wall, and floor quads and borders before gridlines and columns,
/// each fill in the light of the face that the wall faces like: the back wall a front's, the side
/// wall a right side's and the floor a top's.
fn push_walls(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
) {
    let at = |across, up, z| projection.project((across, up, z));
    let [floor, side, back] = chart.walls;
    let surfaces = [
        (
            back,
            FRONT,
            [
                at(0.0, 0.0, depth),
                at(width, 0.0, depth),
                at(width, height, depth),
                at(0.0, height, depth),
            ],
        ),
        (
            side,
            SIDE,
            [
                at(0.0, 0.0, 0.0),
                at(0.0, 0.0, depth),
                at(0.0, height, depth),
                at(0.0, height, 0.0),
            ],
        ),
        (
            floor,
            TOP,
            [
                at(0.0, 0.0, 0.0),
                at(width, 0.0, 0.0),
                at(width, 0.0, depth),
                at(0.0, 0.0, depth),
            ],
        ),
    ];
    for (surface, normal, [c0, c1, c2, c3]) in surfaces {
        if let Some(fill) = surface.fill {
            faces.quad([c0, c1, c2, c3], light.face(normal, fill));
        }
        if let Some((stroke_w, color)) = surface.border {
            let half = projection.scale.1 * pixels(stroke_w) / 2.0;
            for edge in [(c0, c1), (c1, c2), (c2, c3), (c3, c0)] {
                faces.line(edge, half, color);
            }
        }
    }
}

/// Paints one 3-D column segment from `column.bottom` to `column.bottom + column.height`: a
/// box's right side, top and front each in the light of its direction.
fn push_column(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    column: &crate::Column,
) {
    if column.shape != ColumnShape::Box {
        shapes::push(projection, faces, column);
        return;
    }
    let (left, right) = (pixels(column.left), pixels(column.right));
    let (front, back) = (pixels(column.front), pixels(column.back));
    let bottom = pixels(column.bottom);
    let height = pixels(column.height);
    let top = bottom + height;
    let [front_color, top_color, side_color] =
        [FRONT, TOP, SIDE].map(|normal| light.face(normal, column.fill));
    let at = |across, up, depth| projection.project((across, up, depth));
    if height > 0.0 {
        faces.quad(
            [
                at(right, bottom, front),
                at(right, bottom, back),
                at(right, top, back),
                at(right, top, front),
            ],
            side_color,
        );
    }
    faces.quad(
        [
            at(left, top, front),
            at(right, top, front),
            at(right, top, back),
            at(left, top, back),
        ],
        top_color,
    );
    if height > 0.0 {
        faces.quad(
            [
                at(left, bottom, front),
                at(right, bottom, front),
                at(right, top, front),
                at(left, top, front),
            ],
            front_color,
        );
    }
}

/// The triangles of the faces drawn so far, each face nearer than those before it.
#[derive(Default)]
struct Faces {
    triangles: Vec<Triangle>,
    count: u32,
}

impl Faces {
    /// Adds the four-cornered face `corners` in `color`, over the faces before it.
    fn quad(&mut self, corners: [(f64, f64); 4], color: [u8; 3]) {
        self.count += 1;
        let depth = 1.0 / f64::from(self.count);
        let [a, b, c, d] = corners.map(|(x, y)| Projected { x, y, depth });
        self.triangles.push(Triangle::solid([a, b, c], color));
        self.triangles.push(Triangle::solid([a, c, d], color));
    }

    /// Adds the face of the triangles `triangles`, each corner a place in the picture with its
    /// light, over the faces before it.
    fn lit(&mut self, triangles: &[[((f64, f64), CornerLight); 3]]) {
        self.count += 1;
        let depth = 1.0 / f64::from(self.count);
        for corners in triangles {
            self.triangles.push(Triangle {
                corners: corners.map(|((x, y), _)| Projected { x, y, depth }),
                fill: TriangleFill::Lit(corners.map(|(_, light)| light)),
            });
        }
    }

    /// Adds the line from `from` to `to`, `half` on each side and past each end, in `color`.
    fn line(&mut self, (from, to): ((f64, f64), (f64, f64)), half: f64, color: [u8; 3]) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 || half <= 0.0 {
            return;
        }
        let (ux, uy) = (dx / length * half, dy / length * half);
        let (nx, ny) = (-uy, ux);
        self.quad(
            [
                (from.0 - ux - nx, from.1 - uy - ny),
                (to.0 + ux - nx, to.1 + uy - ny),
                (to.0 + ux + nx, to.1 + uy + ny),
                (from.0 - ux + nx, from.1 - uy + ny),
            ],
            color,
        );
    }
}

/// `length` in pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "a picture's lengths are far below 2^52 1,024ths of a pixel"
)]
fn pixels(length: PixelLength) -> f64 {
    length.0 as f64 / SUBPIXELS as f64
}

/// `value` as a share of a whole, rounded to the nearest, or `None` outside 0 to the whole.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is checked to lie between 0 and the whole before the cast"
)]
fn share_of(value: f64) -> Option<Share> {
    let units = (value * f64::from(WHOLE)).round();
    (0.0..=f64::from(WHOLE))
        .contains(&units)
        .then_some(Share(units as u32))
}
