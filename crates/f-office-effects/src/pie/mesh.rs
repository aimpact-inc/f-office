//! The triangles of a pie in its picture: for each slice its top, its outer wall and its two
//! cut faces, each in the slice's color lit by one light fixed to the camera. The rim of a slice
//! is cut into steps of at most [`STEP`], each step of the wall with its own light.

use super::camera::Camera;
use crate::samples::{Projected, Triangle, TriangleFill};
use crate::{DEGREE, GradientStop, Pie, SUBPIXELS, Slice, SliceGradient, WHOLE, trig};

/// The widest step of a slice's rim.
const STEP: i64 = DEGREE;

/// A full turn.
const FULL_TURN: i64 = 360 * DEGREE;

/// The share of a face's color that it keeps without light.
const AMBIENT: f64 = 0.3895;

/// The light in the camera's space, to the right, up the picture and away from the viewer: a
/// face whose outward normal is `n` keeps [`AMBIENT`] and the dot product of `n` and this, when
/// above 0, of its color. It comes from the left, from above and from the viewer's side alike.
const LIGHT: (f64, f64, f64) = (-LIGHT_PART, LIGHT_PART, -LIGHT_PART);

/// Each part of [`LIGHT`].
const LIGHT_PART: f64 = 0.4355;

/// The triangles of `pie` seen by `camera`, alongside the slice-gradient stop tables indexed by
/// gradient triangles.
pub(crate) fn triangles<'a>(
    pie: &'a Pie,
    camera: &Camera,
) -> (Vec<Triangle>, Vec<&'a [GradientStop]>) {
    let mut out = Vec::new();
    let mut gradients = Vec::new();
    for slice in &pie.slices {
        if slice.swing.0 > 0 {
            slice_triangles(slice, camera, &mut out, &mut gradients);
        }
    }
    (out, gradients)
}

/// Prepared linear gradient axis for evaluating parameter `t` in a slice's 2-D planar coordinates
/// (`u = cos`, `v = sin`, relative to the slice apex).
struct SliceAxis {
    gradient: usize,
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
    len2: f64,
}

impl SliceAxis {
    fn from_slice<'a>(
        gradient: Option<&'a SliceGradient>,
        gradients: &mut Vec<&'a [GradientStop]>,
    ) -> Option<Self> {
        let grad = gradient.filter(|g| !g.stops.is_empty())?;
        let index = gradients.len();
        gradients.push(grad.stops.as_slice());
        let whole = f64::from(WHOLE);
        let (sx, sy) = (
            f64::from(grad.start[0]) / whole,
            f64::from(grad.start[1]) / whole,
        );
        let (ex, ey) = (
            f64::from(grad.end[0]) / whole,
            f64::from(grad.end[1]) / whole,
        );
        let (dx, dy) = (ex - sx, ey - sy);
        Some(Self {
            gradient: index,
            sx,
            sy,
            dx,
            dy,
            len2: dx * dx + dy * dy,
        })
    }

    fn param(&self, u: f64, v: f64) -> f64 {
        if self.len2 > 0.0 {
            ((u - self.sx) * self.dx + (v - self.sy) * self.dy) / self.len2
        } else {
            0.0
        }
    }

    fn fill(&self, t: [f64; 3], light: f64) -> TriangleFill {
        TriangleFill::Gradient {
            gradient: self.gradient,
            t,
            brightness: light,
        }
    }
}

/// The triangles of `slice` seen by `camera`, added to `out`.
fn slice_triangles<'a>(
    slice: &'a Slice,
    camera: &Camera,
    out: &mut Vec<Triangle>,
    gradients: &mut Vec<&'a [GradientStop]>,
) {
    let swing = slice.swing.0.min(FULL_TURN);
    let steps = (swing + STEP - 1) / STEP;
    let (bottom, top) = (camera.z_bottom, camera.z_top);
    let r = camera.slice_radius;
    let shift = f64::from(slice.explosion) / 100.0 * r;
    let (bsin, bcos) = trig::sin_cos(slice.start.0 + swing / 2);
    let (ox, oy) = (shift * bcos, -shift * bsin);
    let rim: Vec<(f64, f64)> = (0..=steps)
        .map(|step| {
            let (sin, cos) = trig::sin_cos(slice.start.0 + swing * step / steps);
            (cos, -sin)
        })
        .collect();
    let axis = SliceAxis::from_slice(slice.gradient.as_ref(), gradients);
    let param = |x: f64, y: f64| axis.as_ref().map_or(0.0, |a| a.param(x, -y));
    let shade = |normal, t: [f64; 3]| {
        let light = brightness(camera.turned(normal));
        match &axis {
            Some(a) => a.fill(t, light),
            None => TriangleFill::Solid(tone(slice.color, light)),
        }
    };
    let t_apex = param(0.0, 0.0);
    let center = (
        camera.project((ox, oy, bottom)),
        camera.project((ox, oy, top)),
    );
    for pair in rim.windows(2) {
        let &[(x0, y0), (x1, y1)] = pair else {
            continue;
        };
        let (p0, p1) = ((ox + r * x0, oy + r * y0), (ox + r * x1, oy + r * y1));
        let low = [(p0.0, p0.1, bottom), (p1.0, p1.1, bottom)].map(|p| camera.project(p));
        let high = [(p0.0, p0.1, top), (p1.0, p1.1, top)].map(|p| camera.project(p));
        let (x, y) = (x0 + x1, y0 + y1);
        let length = x.hypot(y);
        let wall_normal = (x / length, y / length, 0.0);
        let (t0, t1) = (param(x0, y0), param(x1, y1));
        out.push(Triangle {
            corners: [center.1, high[0], high[1]],
            fill: shade((0.0, 0.0, 1.0), [t_apex, t0, t1]),
        });
        out.push(Triangle {
            corners: [low[0], high[0], high[1]],
            fill: shade(wall_normal, [t0, t0, t1]),
        });
        out.push(Triangle {
            corners: [low[0], high[1], low[1]],
            fill: shade(wall_normal, [t0, t1, t1]),
        });
    }
    if swing < FULL_TURN {
        // Word lights a 3-D pie's radial cut faces with the inward-pointing horizontal normal
        // (`(y, -x)` at `start`, `(-y, x)` at `end`).
        let start = rim.first().map(|&(x, y)| ((x, y), (y, -x)));
        let end = rim.last().map(|&(x, y)| ((x, y), (-y, x)));
        for ((x, y), (across, along)) in [start, end].into_iter().flatten() {
            let cut_normal = (across, along, 0.0);
            let t_edge = param(x, y);
            let (px, py) = (ox + r * x, oy + r * y);
            let edge = [(px, py, bottom), (px, py, top)].map(|p| camera.project(p));
            out.push(Triangle {
                corners: [center.0, center.1, edge[1]],
                fill: shade(cut_normal, [t_apex, t_apex, t_edge]),
            });
            out.push(Triangle {
                corners: [center.0, edge[1], edge[0]],
                fill: shade(cut_normal, [t_apex, t_edge, t_edge]),
            });
        }
    }
    if let Some((width, color)) = slice.outline
        && width.0 > 0
    {
        #[expect(
            clippy::cast_precision_loss,
            reason = "outline width in subpixels fits comfortably in f64 mantissa"
        )]
        let width_px = width.0 as f64 / SUBPIXELS as f64;
        let geom = SliceOutlineGeom {
            rim: &rim,
            center,
            origin: (ox, oy),
            radius: r,
            z_span: (bottom, top),
            has_cuts: swing < FULL_TURN,
        };
        slice_outlines(&geom, (width_px, color), camera, out);
    }
}

/// Projected geometry inputs for drawing a 3-D slice's edge outlines.
struct SliceOutlineGeom<'a> {
    rim: &'a [(f64, f64)],
    center: (Projected, Projected),
    origin: (f64, f64),
    radius: f64,
    z_span: (f64, f64),
    has_cuts: bool,
}

/// Adds flat-colored depth-buffered 3-D edge ribbons around `geom`'s top rim, bottom rim, outer
/// wall silhouette generators, and (when `geom.has_cuts`) radial top/bottom edges and vertical
/// corners.
fn slice_outlines(
    geom: &SliceOutlineGeom<'_>,
    (width_px, color): (f64, [u8; 3]),
    camera: &Camera,
    out: &mut Vec<Triangle>,
) {
    let (ox, oy) = geom.origin;
    let (bottom, top) = geom.z_span;
    let r = geom.radius;
    let low: Vec<Projected> = geom
        .rim
        .iter()
        .map(|&(x, y)| camera.project((ox + r * x, oy + r * y, bottom)))
        .collect();
    let high: Vec<Projected> = geom
        .rim
        .iter()
        .map(|&(x, y)| camera.project((ox + r * x, oy + r * y, top)))
        .collect();
    let mut front = Vec::with_capacity(geom.rim.len().saturating_sub(1));
    for (lo, hi) in low.windows(2).zip(high.windows(2)) {
        let (&[lo0, lo1], &[hi0, hi1]) = (lo, hi) else {
            continue;
        };
        push_edge((hi0, hi1), width_px, color, camera, out);
        push_edge((lo0, lo1), width_px, color, camera, out);
        let cross = (hi0.x - lo0.x) * (lo1.y - lo0.y) - (hi0.y - lo0.y) * (lo1.x - lo0.x);
        front.push(cross < 0.0);
    }
    for ((pair, &lo), &hi) in front
        .windows(2)
        .zip(low.iter().skip(1))
        .zip(high.iter().skip(1))
    {
        if let &[prev, next] = pair
            && prev != next
        {
            push_edge((lo, hi), width_px, color, camera, out);
        }
    }
    if !geom.has_cuts
        && let (Some(&first), Some(&last), Some(&lo0), Some(&hi0)) =
            (front.first(), front.last(), low.first(), high.first())
        && first != last
    {
        push_edge((lo0, hi0), width_px, color, camera, out);
    }
    if geom.has_cuts
        && let (Some(&lo0), Some(&hi0), Some(&lo1), Some(&hi1)) =
            (low.first(), high.first(), low.last(), high.last())
    {
        for edge in [
            (geom.center.1, hi0),
            (geom.center.1, hi1),
            (geom.center.0, lo0),
            (geom.center.0, lo1),
            (lo0, hi0),
            (lo1, hi1),
            (geom.center.0, geom.center.1),
        ] {
            push_edge(edge, width_px, color, camera, out);
        }
    }
}

/// Appends one depth-biased screen-space ribbon quad (two triangles) of `color` along `(a, b)`.
fn push_edge(
    (a, b): (Projected, Projected),
    width_px: f64,
    color: [u8; 3],
    camera: &Camera,
    out: &mut Vec<Triangle>,
) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);
    let (ha, ba) = camera.outline_half_and_bias(width_px, a.depth);
    let (hb, bb) = camera.outline_half_and_bias(width_px, b.depth);
    let da = (a.depth - ba).max(a.depth * 0.5);
    let db = (b.depth - bb).max(b.depth * 0.5);
    let a0 = Projected {
        x: a.x - ux * ha - nx * ha,
        y: a.y - uy * ha - ny * ha,
        depth: da,
    };
    let a1 = Projected {
        x: a.x - ux * ha + nx * ha,
        y: a.y - uy * ha + ny * ha,
        depth: da,
    };
    let b0 = Projected {
        x: b.x + ux * hb - nx * hb,
        y: b.y + uy * hb - ny * hb,
        depth: db,
    };
    let b1 = Projected {
        x: b.x + ux * hb + nx * hb,
        y: b.y + uy * hb + ny * hb,
        depth: db,
    };
    out.push(Triangle::solid([a0, b0, b1], color));
    out.push(Triangle::solid([a0, b1, a1], color));
}

/// The share of its color that a face keeps whose outward normal in the camera's space is
/// `normal`.
fn brightness((x, y, z): (f64, f64, f64)) -> f64 {
    let (lx, ly, lz) = LIGHT;
    AMBIENT + (x * lx + y * ly + z * lz).max(0.0)
}

/// `color` at `share` of each channel, rounded to the nearest, at most 255.
pub(crate) fn tone(color: [u8; 3], share: f64) -> [u8; 3] {
    color.map(|channel| crate::samples::level(f64::from(channel) * share))
}
