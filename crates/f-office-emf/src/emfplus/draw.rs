//! Geometry construction, opaque fills, and pen strokes for the EMF+ player.

use f_office_paint::stroke as paint_stroke;
use f_office_paint::stroke::StrokeCap;
use f_office_paint::{FillRule, Item, PathCommand, PathItem};
use f_office_units::Length;
use f_office_units::scale::DRAWING_WHOLE;

use crate::geometry::Point;
use crate::map::{Affine, units, units_f64};
use crate::stroke::DashEnds;
use crate::{Drawing, Frame, stroke};

use super::objects::{EpDashStyle, EpPath, EpPen};
use super::read::{Argb, EpRect};

/// EMF+ point-type codes (MS-EMFPLUS 2.1.1.24 `PathPointType`).
const PT_START: u8 = 0;
const PT_LINE: u8 = 1;
const PT_BEZIER: u8 = 3;
const PT_CLOSE: u8 = 0x80;

/// EMF+ unit codes (MS-EMFPLUS 2.1.1.33 `UnitType`).
pub(super) const UNIT_WORLD: u32 = 0;
pub(super) const UNIT_DISPLAY: u32 = 1;
pub(super) const UNIT_PIXEL: u32 = 2;
pub(super) const UNIT_POINT: u32 = 3;
pub(super) const UNIT_INCH: u32 = 4;
pub(super) const UNIT_DOCUMENT: u32 = 5;
pub(super) const UNIT_MILLIMETER: u32 = 6;

/// One figure (subpath) in page display-list coordinates.
#[derive(Clone, Debug)]
pub(super) struct EpFigure {
    pub(super) points: Vec<Point>,
    pub(super) closed: bool,
}

/// Converts an `EpRect` into a closed 4-corner figure mapped by `transform`.
pub(super) fn rect_figure(rect: EpRect, transform: Affine) -> EpFigure {
    EpFigure {
        points: rect.corners().map(|p| transform.apply(p)).to_vec(),
        closed: true,
    }
}

/// Converts an `EpRect` into a closed ellipse figure using 4 cubic Bézier quarter curves.
pub(super) fn ellipse_figure(rect: EpRect, transform: Affine) -> Option<EpFigure> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "both constants are well below 2^52"
    )]
    let kappa = paint_stroke::KAPPA as f64 / DRAWING_WHOLE as f64;
    let cx = rect.x + rect.w / 2.0;
    let cy = rect.y + rect.h / 2.0;
    let rx = rect.w / 2.0;
    let ry = rect.h / 2.0;
    let (kx, ky) = (rx * kappa, ry * kappa);
    let at = |dx: f64, dy: f64| transform.apply(Point::new(cx + dx, cy + dy));
    let quarters = [
        [at(rx, 0.0), at(rx, ky), at(kx, ry), at(0.0, ry)],
        [at(0.0, ry), at(-kx, ry), at(-rx, ky), at(-rx, 0.0)],
        [at(-rx, 0.0), at(-rx, -ky), at(-kx, -ry), at(0.0, -ry)],
        [at(0.0, -ry), at(kx, -ry), at(rx, -ky), at(rx, 0.0)],
    ];
    let mut points = vec![quarters[0][0]];
    for quarter in quarters {
        points.extend(stroke::cubic(quarter)?);
    }
    Some(EpFigure {
        points,
        closed: true,
    })
}

struct PathBuilder {
    transform: Affine,
    figures: Vec<EpFigure>,
    cur: Vec<Point>,
    current: Point,
    start: Point,
}

impl PathBuilder {
    const fn new(transform: Affine) -> Self {
        Self {
            transform,
            figures: Vec::new(),
            cur: Vec::new(),
            current: Point::ORIGIN,
            start: Point::ORIGIN,
        }
    }

    fn flush(&mut self, closed: bool) {
        let points = std::mem::take(&mut self.cur);
        if points.len() >= 2 {
            self.figures.push(EpFigure { points, closed });
        }
        if closed {
            self.current = self.start;
        }
    }

    fn step(&mut self, path: &EpPath, idx: usize) -> Option<usize> {
        let pt = *path.points.get(idx)?;
        let ty = *path.types.get(idx)?;
        match ty & 0x07 {
            PT_START => {
                self.flush(false);
                self.current = pt;
                self.start = pt;
                self.cur.push(self.transform.apply(pt));
                Some(idx + 1)
            }
            PT_LINE => {
                self.step_line(pt, ty & PT_CLOSE != 0);
                Some(idx + 1)
            }
            PT_BEZIER => self.step_bezier(path, idx, pt),
            _ => None,
        }
    }

    fn step_line(&mut self, pt: Point, closes: bool) {
        if self.cur.is_empty() {
            self.cur.push(self.transform.apply(self.current));
        }
        self.current = pt;
        self.cur.push(self.transform.apply(pt));
        if closes {
            self.flush(true);
        }
    }

    fn step_bezier(&mut self, path: &EpPath, idx: usize, c1: Point) -> Option<usize> {
        let (c2, end) = (*path.points.get(idx + 1)?, *path.points.get(idx + 2)?);
        let end_ty = *path.types.get(idx + 2)?;
        if self.cur.is_empty() {
            self.cur.push(self.transform.apply(self.current));
        }
        let controls = [self.current, c1, c2, end].map(|p| self.transform.apply(p));
        self.cur.extend(stroke::cubic(controls)?);
        self.current = end;
        if end_ty & PT_CLOSE != 0 {
            self.flush(true);
        }
        Some(idx + 3)
    }
}

/// Converts an [`EpPath`] into page-space [`EpFigure`]s, flattening cubic Bézier segments in page
/// space.
pub(super) fn path_to_figures(path: &EpPath, transform: Affine) -> Option<Vec<EpFigure>> {
    if path.points.len() != path.types.len() {
        return None;
    }
    let mut builder = PathBuilder::new(transform);
    let mut idx = 0_usize;
    while idx < path.points.len() {
        idx = builder.step(path, idx)?;
    }
    builder.flush(false);
    Some(builder.figures)
}

/// Converts page-space figures into closed `PathCommand`s suitable for a fill or clip.
pub(super) fn closed_commands(figures: &[EpFigure]) -> Option<Vec<PathCommand>> {
    let mut commands = Vec::new();
    for figure in figures {
        let mut points = figure.points.iter();
        if let Some(first) = points.next() {
            commands.push(PathCommand::MoveTo(stroke::point(*first)?));
            for p in points {
                commands.push(PathCommand::LineTo(stroke::point(*p)?));
            }
            commands.push(PathCommand::Close);
        }
    }
    Some(commands)
}

/// Builds display-list drawings for filling `figures` with `argb` under `fill_rule`.
///
/// Opaque colors emit a crisp vector [`Item::Path`]; fully transparent colors emit nothing;
/// semi-transparent colors (`0 < a < 255`) fail closed (`None`) so dual EMF+ files fall back to
/// GDI until vector alpha is represented directly in `f-office-paint`.
pub(super) fn fill_figures(
    figures: &[EpFigure],
    argb: Argb,
    fill_rule: FillRule,
) -> Option<Vec<Drawing>> {
    if argb.is_clear() {
        return Some(Vec::new());
    }
    if !argb.is_opaque() {
        return None;
    }
    let commands = closed_commands(figures)?;
    fill_commands(commands, argb, fill_rule)
}

/// Emits a filled vector path for opaque `argb`, nothing for clear, and `None` for partial alpha.
fn fill_commands(
    commands: Vec<PathCommand>,
    argb: Argb,
    fill_rule: FillRule,
) -> Option<Vec<Drawing>> {
    if commands.is_empty() || argb.is_clear() {
        return Some(Vec::new());
    }
    if !argb.is_opaque() {
        return None;
    }
    Some(vec![Drawing::Item(Item::Path(PathItem {
        commands,
        color: argb.rgb(),
        fill_rule,
    }))])
}

/// Scale factor from an EMF+ unit to reference-device pixels `(sx, sy)` at `dpi`.
pub(super) fn unit_to_device(unit: u32, dpi: (f64, f64)) -> Option<(f64, f64)> {
    match unit {
        UNIT_WORLD | UNIT_DISPLAY | UNIT_PIXEL => Some((1.0, 1.0)),
        UNIT_POINT => Some((dpi.0 / 72.0, dpi.1 / 72.0)),
        UNIT_INCH => Some(dpi),
        UNIT_DOCUMENT => Some((dpi.0 / 300.0, dpi.1 / 300.0)),
        UNIT_MILLIMETER => Some((dpi.0 / 25.4, dpi.1 / 25.4)),
        _ => None,
    }
}

/// Strokes `figures` with `pen` into display-list drawings.
///
/// When the pen's mapping to the page scales across and down without shear or rotation, the stroke
/// and its dashes are built where the pen's units are square (`y / stretch`) and the outline is
/// stretched back onto the page (`y * stretch`), so dashes walk in the pen's own units and do not
/// drift across anisotropic frames.
pub(super) fn stroke_figures(
    figures: &[EpFigure],
    pen: &EpPen,
    world_to_page: Affine,
    device_to_page: Affine,
    dpi: (f64, f64),
    hairline: f64,
) -> Option<Vec<Drawing>> {
    if pen.color.is_clear() {
        return Some(Vec::new());
    }
    let (stroke_width, stretch) =
        pen_width_and_stretch(pen, world_to_page, device_to_page, dpi, hairline)?;
    let half = stroke_width / 2.0;
    let pattern = dash_pattern(&pen.dash, stroke_width, pen.dash_cap);
    let mut commands = Vec::new();
    for figure in figures {
        commands.extend(stroke_figure(
            figure,
            pen,
            (half, stretch),
            pattern.as_deref(),
        )?);
    }
    stretch_y(&mut commands, stretch)?;
    fill_commands(commands, pen.color, FillRule::NonZero)
}

fn stroke_figure(
    figure: &EpFigure,
    pen: &EpPen,
    (half, stretch): (f64, f64),
    pattern: Option<&[f64]>,
) -> Option<Vec<PathCommand>> {
    let mut pts: Vec<Point> = figure
        .points
        .iter()
        .map(|p| Point {
            x: p.x,
            y: p.y / stretch,
        })
        .collect();
    if figure.closed {
        pts.extend(pts.first().copied());
    }
    let Some(pat) = pattern else {
        return stroke::line(&pts, half, (pen.cap, pen.join), figure.closed);
    };
    // A closed figure has no ends: every end of its dashes is a dash's.
    let (start, end) = if figure.closed {
        (pen.dash_cap, pen.dash_cap)
    } else {
        pen.line_caps
    };
    let ends = DashEnds {
        start,
        dash: pen.dash_cap,
        end,
    };
    stroke::dashed_line_with_ends(&pts, half, pat, ends)
}

fn stretch_y(commands: &mut [PathCommand], stretch: f64) -> Option<()> {
    if (stretch - 1.0).abs() > f64::EPSILON {
        for point in commands.iter_mut().flat_map(PathCommand::points_mut) {
            point.y = Length::from_units(units(units_f64(point.y) * stretch)?);
        }
    }
    Some(())
}

/// The stroke width in the isotropic space where `y` is divided by `stretch`, and that `stretch`
/// (`scale_y / scale_x` when the pen's mapping is axis-aligned, else `1.0`).
fn pen_width_and_stretch(
    pen: &EpPen,
    world_to_page: Affine,
    device_to_page: Affine,
    dpi: (f64, f64),
    hairline: f64,
) -> Option<(f64, f64)> {
    let (transform, (ux, uy)) = if pen.unit == UNIT_WORLD {
        (world_to_page, (1.0, 1.0))
    } else {
        (device_to_page, unit_to_device(pen.unit, dpi)?)
    };
    let sx = ux * transform.scale_x();
    let sy = uy * transform.scale_y();
    let axis_aligned = transform.0[1] == 0.0 && transform.0[2] == 0.0 && sx > 0.0 && sy > 0.0;
    if pen.width == 0.0 {
        return Some((hairline, 1.0));
    }
    if axis_aligned {
        let stretch = sy / sx;
        Some(((pen.width * sx).max(hairline), stretch))
    } else {
        let scale = f64::midpoint(sx, sy);
        Some(((pen.width * scale).max(hairline), 1.0))
    }
}

/// The centerline pattern of a pen's dashes at stroke width `width`, on and off lengths in turn:
/// each dash's ink, its ends included, spans its entry times the width, so round ends `cap`
/// shorten each dash's centerline by one width and lengthen each gap by one width.
fn dash_pattern(style: &EpDashStyle, width: f64, cap: StrokeCap) -> Option<Vec<f64>> {
    let entries: &[f64] = match style {
        EpDashStyle::Solid => return None,
        EpDashStyle::Dash => &[3.0, 1.0],
        EpDashStyle::Dot => &[1.0, 1.0],
        EpDashStyle::DashDot => &[3.0, 1.0, 1.0, 1.0],
        EpDashStyle::DashDotDot => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        EpDashStyle::Custom(entries) => entries,
    };
    let ends = if cap == StrokeCap::Round { width } else { 0.0 };
    Some(
        entries
            .iter()
            .enumerate()
            .map(|(index, &entry)| {
                if index % 2 == 0 {
                    (entry * width - ends).max(0.0)
                } else {
                    entry * width + ends
                }
            })
            .collect(),
    )
}

/// Computes the hairline width in display list units for `frame` and `natural_size`.
pub(super) fn hairline_units(frame: Frame, natural_size: Option<(f64, f64)>) -> f64 {
    const NATURAL_HAIRLINE_UNITS: f64 = 3_556.0;
    let scale = match natural_size {
        Some((nat_w, nat_h)) if nat_w > 0.0 && nat_h > 0.0 => f64::midpoint(
            units_f64(frame.width) / nat_w,
            units_f64(frame.height) / nat_h,
        ),
        _ => 1.0,
    };
    NATURAL_HAIRLINE_UNITS * scale
}
