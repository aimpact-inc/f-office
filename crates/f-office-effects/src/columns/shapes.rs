//! The round and pointed columns of a 3-D column chart: the triangles of each shape's surface
//! that face the viewer, each corner lit by the direction of the surface there, with the light
//! of the corners blended across each triangle.
//!
//! The side of a cylinder is 36 facets of 10 degrees each, counted from its front, each two
//! triangles between its base and its top; a facet shows when the direction of the surface at
//! its middle faces the viewer. Its top is a fan of 36 triangles from its middle, drawn when the
//! view looks down. A cone is the same mesh with each facet's top at the apex, where the facet
//! takes the direction of its later corner. A cone whose apex stands above the column is cut
//! flat at the column's height: each facet is two triangles between the base and the cut, with
//! the directions of the whole cone, and the cut has a top like a cylinder's. A pyramid is its
//! faces that face the viewer, each one triangle, or two below its cut, and the cut's top.
//!
//! A corner of a curved side keeps a share of each channel of its fill, [`AMBIENT`] and
//! [`DIFFUSE`] times the cosine of the angle between the surface's direction and the light, at
//! most 255, and adds the white of a highlight where the light that the surface mirrors meets
//! the viewer. A round column takes its light and its directions in its own space, where its
//! depth is as long as its width. The flat parts take the stepped light of a box column's
//! faces: a cylinder's top and a cut cone's top in the column's own space, and a pyramid's faces
//! and cut top as a box column's faces, with the directions of the faces in the chart.

use super::light::FlatLight;
use super::{Faces, Projection, UP, Vector, dot, pixels, unit};
use crate::samples::CornerLight;
use crate::{Column, ColumnShape, DEGREE, trig};

/// The share of each channel of a fill that a corner keeps without light.
const AMBIENT: f64 = 0.3895;

/// The share of each channel of a fill that the light adds where it meets the surface head on.
const DIFFUSE: f64 = 0.7543;

/// How far the direction toward the light turns to the right of the direction toward the
/// viewer, in [`DEGREE`]s: 21.75 degrees.
const LIGHT_TURN: i64 = 21 * DEGREE + 3 * DEGREE / 4;

/// How far the direction toward the light rises above the direction toward the viewer, in
/// [`DEGREE`]s: 29.5 degrees.
const LIGHT_RISE: i64 = 29 * DEGREE + DEGREE / 2;

/// The white of a highlight where the light that the surface mirrors meets the viewer head on,
/// in levels of 0 to 255.
const HIGHLIGHT: f64 = 56.29;

/// The power of the cosine by which a highlight falls off away from its middle.
const SHININESS: f64 = 8.1;

/// The angle of one facet of a round column's side, in [`DEGREE`]s.
const FACET: i64 = 10 * DEGREE;

/// The facets of a round column's side on each side of its back: half of a full turn.
const HALF_FACETS: i64 = 18;

/// The surface of one triangle: its corners in the chart and the directions of the surface
/// there.
type Corners = [(Vector, Vector); 3];

/// Adds the faces of `column`, a column of a shape other than a box, that face the viewer
/// seen through `projection`, each lit from its fill.
pub(super) fn push(projection: &Projection, faces: &mut Faces, column: &Column) {
    let Some(place) = Place::of(column) else {
        return;
    };
    let fill = column.fill;
    let view = projection.depth_step;
    let drawn = match column.shape {
        ColumnShape::Box => Vec::new(),
        ColumnShape::Cylinder => place.cylinder(view),
        ColumnShape::Cone { apex } => place.cone(view, pixels(apex)),
        ColumnShape::Pyramid { apex } => place.pyramid(view, pixels(apex)),
    };
    for (triangles, light) in &drawn {
        let lit: Vec<_> = triangles
            .iter()
            .map(|corners| {
                corners.map(|(point, normal)| {
                    (
                        projection.project((point[0], point[1], point[2])),
                        light.corner(normal, fill),
                    )
                })
            })
            .collect();
        faces.lit(&lit);
    }
}

/// The place of a column's shape in the chart: the middle of its footprint, half its width and
/// half its depth, and the heights of its base and its top.
struct Place {
    middle: (f64, f64),
    half: (f64, f64),
    bottom: f64,
    top: f64,
}

/// One face of a shape, the later over the earlier: its triangles and its light.
type Face = (Vec<Corners>, FaceLight);

/// The light of one face of a shape: the light of a curved side, or the stepped light of a box
/// column's faces for a flat part.
#[derive(Clone, Copy)]
enum FaceLight {
    /// The light of a curved side, without steps.
    Round(Light),
    /// The light of a flat part, in the steps of a box column's faces.
    Flat(FlatLight),
}

impl FaceLight {
    /// The light of a corner of the fill `fill` whose surface faces `normal`.
    fn corner(&self, normal: Vector, fill: [u8; 3]) -> CornerLight {
        match self {
            Self::Round(light) => light.corner(normal, fill),
            Self::Flat(light) => light.corner(normal, fill),
        }
    }
}

impl Place {
    /// The place of `column`, or `None` when its footprint has no width or no depth.
    fn of(column: &Column) -> Option<Self> {
        let (left, right) = (pixels(column.left), pixels(column.right));
        let (front, back) = (pixels(column.front), pixels(column.back));
        let half = ((right - left) / 2.0, (back - front) / 2.0);
        if half.0 <= 0.0 || half.1 <= 0.0 {
            return None;
        }
        let bottom = pixels(column.bottom);
        Some(Self {
            middle: (left + half.0, front + half.1),
            half,
            bottom,
            top: bottom + pixels(column.height),
        })
    }

    /// The depth of the column as a share of its width.
    fn ratio(&self) -> f64 {
        self.half.1 / self.half.0
    }

    /// The point of the base ellipse at `angle` [`DEGREE`]s from its front, at the height `up`.
    fn ring(&self, angle: i64, up: f64) -> Vector {
        let (sin, cos) = trig::sin_cos(angle);
        [
            self.middle.0 + self.half.0 * sin,
            up,
            self.middle.1 - self.half.1 * cos,
        ]
    }

    /// The middle of the footprint at the height `up`.
    const fn centre(&self, up: f64) -> Vector {
        [self.middle.0, up, self.middle.1]
    }

    /// The faces of the cylinder in this place seen at the sines `view` of the turn and the
    /// tilt.
    fn cylinder(&self, view: (f64, f64)) -> Vec<Face> {
        let seen = own_view(view, self.ratio());
        let mut out = Vec::new();
        for (from, to) in facets() {
            if dot(side_normal(from + FACET / 2), seen) <= 0.0 {
                continue;
            }
            let (normal_from, normal_to) = (side_normal(from), side_normal(to));
            let base = (self.ring(from, self.bottom), self.ring(to, self.bottom));
            let top = (self.ring(from, self.top), self.ring(to, self.top));
            out.push((
                vec![
                    [
                        (base.0, normal_from),
                        (base.1, normal_to),
                        (top.1, normal_to),
                    ],
                    [
                        (base.0, normal_from),
                        (top.1, normal_to),
                        (top.0, normal_from),
                    ],
                ],
                FaceLight::Round(Light::of(self.ratio(), view)),
            ));
        }
        if view.1 > 0.0 {
            out.push((
                self.fan(self.top, |angle| self.ring(angle, self.top)),
                FaceLight::Flat(FlatLight::own(self.ratio(), view)),
            ));
        }
        out
    }

    /// The faces of the cone in this place whose apex stands `apex` above its base, seen at
    /// the sines `view` of the turn and the tilt: cut flat at the column's top when the apex
    /// stands higher.
    fn cone(&self, view: (f64, f64), apex: f64) -> Vec<Face> {
        let seen = own_view(view, self.ratio());
        let rise = apex.max(0.0);
        let tip = self.centre(self.bottom + rise);
        let reach = self.reach(rise);
        let normal = |angle| cone_normal(angle, self.half.0, rise);
        let mut out = Vec::new();
        for (from, to) in facets() {
            if dot(normal(from + FACET / 2), seen) <= 0.0 {
                continue;
            }
            let (normal_from, normal_to) = (normal(from), normal(to));
            let base = (self.ring(from, self.bottom), self.ring(to, self.bottom));
            let triangles = match reach {
                None => vec![[(tip, normal_to), (base.0, normal_from), (base.1, normal_to)]],
                Some(reach) => {
                    let cut = (toward(base.0, tip, reach), toward(base.1, tip, reach));
                    vec![
                        [
                            (base.0, normal_from),
                            (base.1, normal_to),
                            (cut.1, normal_to),
                        ],
                        [
                            (base.0, normal_from),
                            (cut.1, normal_to),
                            (cut.0, normal_from),
                        ],
                    ]
                }
            };
            out.push((triangles, FaceLight::Round(Light::of(self.ratio(), view))));
        }
        if let Some(reach) = reach
            && view.1 > 0.0
        {
            out.push((
                self.fan(self.top, |angle| {
                    toward(self.ring(angle, self.bottom), tip, reach)
                }),
                FaceLight::Flat(FlatLight::own(self.ratio(), view)),
            ));
        }
        out
    }

    /// The faces of the pyramid in this place whose apex stands `apex` above its base, seen at
    /// the sines `view` of the turn and the tilt: cut flat at the column's top when the apex
    /// stands higher.
    fn pyramid(&self, view: (f64, f64), apex: f64) -> Vec<Face> {
        let rise = apex.max(0.0);
        let tip = self.centre(self.bottom + rise);
        let reach = self.reach(rise);
        let (half_width, half_depth) = self.half;
        let corner = |across: f64, depth: f64| {
            [
                self.middle.0 + across * half_width,
                self.bottom,
                self.middle.1 + depth * half_depth,
            ]
        };
        let (front_left, front_right) = (corner(-1.0, -1.0), corner(1.0, -1.0));
        let (back_right, back_left) = (corner(1.0, 1.0), corner(-1.0, 1.0));
        let sides = [
            (front_left, front_right, [0.0, half_depth, -rise]),
            (front_right, back_right, [rise, half_width, 0.0]),
            (back_left, front_left, [-rise, half_width, 0.0]),
            (back_right, back_left, [0.0, half_depth, rise]),
        ];
        let seen = [view.0, view.1, -1.0];
        let mut out = Vec::new();
        for (one, two, direction) in sides {
            let normal = unit(direction);
            if dot(normal, seen) <= 0.0 {
                continue;
            }
            let triangles = match reach {
                None => vec![[(one, normal), (two, normal), (tip, normal)]],
                Some(reach) => {
                    let cut = (toward(one, tip, reach), toward(two, tip, reach));
                    vec![
                        [(one, normal), (two, normal), (cut.1, normal)],
                        [(one, normal), (cut.1, normal), (cut.0, normal)],
                    ]
                }
            };
            out.push((triangles, FaceLight::Flat(FlatLight::of(view))));
        }
        if let Some(reach) = reach
            && view.1 > 0.0
        {
            let cut = [front_left, front_right, back_right, back_left]
                .map(|point| toward(point, tip, reach));
            out.push((
                vec![
                    [(cut[0], UP), (cut[1], UP), (cut[2], UP)],
                    [(cut[0], UP), (cut[2], UP), (cut[3], UP)],
                ],
                FaceLight::Flat(FlatLight::of(view)),
            ));
        }
        out
    }

    /// The share of the way from the base to an apex `rise` above it at which the column's top
    /// cuts the shape, or `None` when the apex stands no higher than the top.
    fn reach(&self, rise: f64) -> Option<f64> {
        let height = self.top - self.bottom;
        (rise > height).then(|| height / rise)
    }

    /// The fan of triangles from the middle of the footprint at the height `up` to the points
    /// `edge` of each facet's angles, a flat top facing up.
    fn fan(&self, up: f64, edge: impl Fn(i64) -> Vector) -> Vec<Corners> {
        let centre = self.centre(up);
        facets()
            .map(|(from, to)| [(centre, UP), (edge(from), UP), (edge(to), UP)])
            .collect()
    }
}

/// The angles of each facet of a round column's side, from its back round its front, in
/// [`DEGREE`]s.
fn facets() -> impl Iterator<Item = (i64, i64)> {
    (-HALF_FACETS..HALF_FACETS).map(|k| (k * FACET, (k + 1) * FACET))
}

/// The direction toward the viewer of a round column whose depth is `ratio` of its width, in
/// its own space, seen at the sines `view` of the turn and the tilt.
fn own_view((sin_turn, sin_tilt): (f64, f64), ratio: f64) -> Vector {
    [sin_turn, sin_tilt, -1.0 / ratio]
}

/// The direction of a cylinder's side at `angle` [`DEGREE`]s from its front, in its own space.
fn side_normal(angle: i64) -> Vector {
    let (sin, cos) = trig::sin_cos(angle);
    [sin, 0.0, -cos]
}

/// The direction of the side of a cone of the base radius `radius` whose apex stands `rise`
/// above its base, at `angle` [`DEGREE`]s from its front, in its own space.
fn cone_normal(angle: i64, radius: f64, rise: f64) -> Vector {
    let (sin, cos) = trig::sin_cos(angle);
    unit([rise * sin, radius, -rise * cos])
}

/// The point `reach` of the way from `from` to `to`.
fn toward(from: Vector, to: Vector, reach: f64) -> Vector {
    [
        from[0] + reach * (to[0] - from[0]),
        from[1] + reach * (to[1] - from[1]),
        from[2] + reach * (to[2] - from[2]),
    ]
}

/// The light of a round column's curved side: the directions toward the light and toward the
/// viewer.
#[derive(Clone, Copy)]
struct Light {
    toward_light: Vector,
    toward_viewer: Vector,
}

impl Light {
    /// The light of a column whose depth is `ratio` of its width, in its own space, seen at the
    /// sines `view` of the turn and the tilt: the depth of the direction toward the light is
    /// divided by `ratio` and the direction made of length one again; the direction toward the
    /// viewer is the direction of the projection with its depth divided by `ratio`, over the
    /// length of the direction of the projection.
    fn of(ratio: f64, (sin_turn, sin_tilt): (f64, f64)) -> Self {
        let (sin_turn_light, cos_turn_light) = trig::sin_cos(LIGHT_TURN);
        let (sin_rise, cos_rise) = trig::sin_cos(LIGHT_RISE);
        let toward_light = unit([
            sin_turn_light * cos_rise,
            sin_rise,
            -cos_turn_light * cos_rise / ratio,
        ]);
        let length = (sin_turn * sin_turn + sin_tilt * sin_tilt + 1.0).sqrt();
        let toward_viewer = [
            sin_turn / length,
            sin_tilt / length,
            -1.0 / (ratio * length),
        ];
        Self {
            toward_light,
            toward_viewer,
        }
    }

    /// The light of a corner of the fill `fill` whose surface faces `normal`.
    fn corner(&self, normal: Vector, fill: [u8; 3]) -> CornerLight {
        let lit = dot(normal, self.toward_light);
        let share = AMBIENT + DIFFUSE * lit.max(0.0);
        let colored = fill.map(|channel| (f64::from(channel) * share).min(255.0));
        let white = if lit > 0.0 {
            let light = self.toward_light;
            let mirror = [
                2.0 * lit * normal[0] - light[0],
                2.0 * lit * normal[1] - light[1],
                2.0 * lit * normal[2] - light[2],
            ];
            let facing = dot(mirror, self.toward_viewer).max(0.0);
            (HIGHLIGHT * facing.powf(SHININESS)).min(255.0)
        } else {
            0.0
        };
        CornerLight { colored, white }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_columns_front_top_and_side_keep_the_box_tones() {
        // The light of a box column's front, top and right side gives about 1.0, 0.762 and
        // 0.640 of its fill, the tones of a box column's faces.
        let light = Light::of(1.0, (0.342, 0.259));
        let shares = [[0.0, 0.0, -1.0], UP, [1.0, 0.0, 0.0]]
            .map(|normal| light.corner(normal, [200, 200, 200]).colored[0] / 200.0);
        assert!((shares[0] - 0.999).abs() < 0.002, "{shares:?}");
        assert!((shares[1] - 0.762).abs() < 0.003, "{shares:?}");
        assert!((shares[2] - 0.635).abs() < 0.006, "{shares:?}");
    }

    #[test]
    fn a_corner_facing_away_from_the_light_keeps_the_ambient_share_and_no_white() {
        let light = Light::of(1.0, (0.342, 0.259));
        let corner = light.corner([-1.0, 0.0, 0.0], [100, 0, 255]);
        assert!(corner.white.abs() < 1e-12);
        assert!((corner.colored[0] - 38.95).abs() < 1e-9);
        assert!((corner.colored[2] - 99.3225).abs() < 1e-9);
    }

    #[test]
    fn the_colored_part_stops_at_255() {
        let light = Light::of(1.0, (0.342, 0.259));
        let corner = light.corner([0.0, 0.0, -1.0], [255, 255, 255]);
        assert!(corner.colored.iter().all(|&part| part <= 255.0));
    }

    #[test]
    fn a_cylinder_shows_the_facets_that_face_the_viewer_and_its_top() {
        let place = Place {
            middle: (50.0, 50.0),
            half: (50.0, 50.0),
            bottom: 0.0,
            top: 100.0,
        };
        // At a turn and a tilt of 30 degrees and a depth equal to the width, the facets whose
        // middle lies within a quarter turn of the direction (0.5, 0, -1) toward the viewer
        // show: 18 of the 36, and the top.
        let faces = place.cylinder((0.5, 0.5));
        assert_eq!(faces.len(), 19);
        assert!(
            faces
                .iter()
                .take(18)
                .all(|(triangles, _)| triangles.len() == 2)
        );
        assert_eq!(faces[18].0.len(), 36);
        // Straight from the front and level, half the side shows and no top.
        assert_eq!(place.cylinder((0.0, 0.0)).len(), 18);
    }

    #[test]
    fn a_cones_apex_takes_the_direction_of_the_facets_later_corner() {
        let place = Place {
            middle: (50.0, 50.0),
            half: (50.0, 50.0),
            bottom: 0.0,
            top: 100.0,
        };
        // A cone's side leans back, so more of its facets face the viewer than a cylinder's:
        // those whose middle lies from -75 to 125 degrees.
        let faces = place.cone((0.5, 0.5), 100.0);
        assert_eq!(faces.len(), 21);
        for (triangles, _) in &faces {
            let [(tip, tip_normal), _, (_, later)] = triangles[0];
            assert_eq!(tip, [50.0, 100.0, 50.0]);
            assert_eq!(tip_normal, later);
        }
    }

    #[test]
    fn a_cone_cut_below_its_apex_has_two_triangles_a_facet_and_a_top() {
        let place = Place {
            middle: (50.0, 50.0),
            half: (50.0, 50.0),
            bottom: 0.0,
            top: 50.0,
        };
        let faces = place.cone((0.5, 0.5), 100.0);
        assert_eq!(faces.len(), 22);
        let (triangles, _) = &faces[0];
        assert_eq!(triangles.len(), 2);
        // The cut lies half way to the apex: at the height 50, half as far from the middle.
        let [_, _, (cut, _)] = triangles[0];
        assert!((cut[1] - 50.0).abs() < 1e-9);
        let (top, _) = &faces[21];
        assert_eq!(top.len(), 36);
        assert!(top.iter().all(|corners| {
            corners
                .iter()
                .all(|&(point, normal)| (point[1] - 50.0).abs() < 1e-9 && normal == UP)
        }));
    }

    #[test]
    fn a_deep_short_pyramid_shows_its_front_its_right_side_and_its_back() {
        // A pyramid 4 times as deep as it is wide and as high as it is wide, seen from where
        // the sine of the tilt is above 0.5, shows its back face too, and not its left side.
        let place = Place {
            middle: (10.0, 40.0),
            half: (10.0, 40.0),
            bottom: 0.0,
            top: 20.0,
        };
        let faces = place.pyramid((0.342, 0.6), 20.0);
        assert_eq!(faces.len(), 3);
        assert!(faces.iter().all(|(triangles, _)| triangles.len() == 1));
    }

    #[test]
    fn draws_a_cylinders_flat_top_in_the_light_of_its_corners() {
        // One cylinder 100 pixels wide and deep and 100 high, seen at a turn and a tilt of 30
        // degrees: the middle of its top has the color of a box column's top, on every sample
        // of its pixel.
        let whole = |pixels: i64| crate::PixelLength(pixels * crate::SUBPIXELS);
        let mut chart = crate::ColumnChart::new(
            (crate::Angle(30 * DEGREE), crate::Angle(30 * DEGREE)),
            (whole(200), whole(200)),
            whole(150),
            (whole(5), whole(10)),
        );
        let fill = [192, 80, 77];
        chart.columns = vec![
            Column::new(
                (whole(50), whole(150)),
                whole(100),
                (whole(25), whole(125)),
                fill,
            )
            .with_shape(ColumnShape::Cylinder),
        ];
        let size = (300, 300);
        let projection = Projection::of(size, &chart).unwrap();
        let (x, y) = projection.project((100.0, 100.0, 75.0));
        let triangles = super::super::triangles(size, &chart).unwrap();
        let pixels = crate::samples::draw(size, &triangles);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the point lies inside the picture"
        )]
        let at = (y as usize * 300 + x as usize) * 4;
        let expected = FlatLight::of(projection.depth_step).face(UP, fill);
        assert_eq!(
            pixels[at..at + 4],
            [expected[0], expected[1], expected[2], 255]
        );
    }

    #[test]
    fn a_pyramids_faces_and_cut_top_have_the_colors_of_a_box_columns_faces() {
        let place = Place {
            middle: (50.0, 50.0),
            half: (50.0, 50.0),
            bottom: 0.0,
            top: 50.0,
        };
        let view = (0.342, 0.259);
        let fill = [0x80, 0x40, 0xC0];
        for (triangles, light) in place.pyramid(view, 100.0) {
            let (_, normal) = triangles[0][0];
            let corner = light.corner(normal, fill);
            assert_eq!(
                corner.colored.map(|part| part + corner.white),
                FlatLight::of(view).face(normal, fill).map(f64::from)
            );
        }
    }

    #[test]
    fn a_pyramid_cut_below_its_apex_has_a_flat_top_of_two_triangles() {
        let place = Place {
            middle: (50.0, 50.0),
            half: (50.0, 50.0),
            bottom: 0.0,
            top: 50.0,
        };
        let faces = place.pyramid((0.342, 0.259), 100.0);
        let (top, _) = faces.last().unwrap();
        assert_eq!(top.len(), 2);
        assert!(
            top.iter()
                .all(|corners| corners.iter().all(|&(_, normal)| normal == UP))
        );
    }
}
