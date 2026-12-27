//! Lowers a parsed `usvg::Tree` into display-list [`Drawing`] items.

use f_office_paint::{
    FillRule, GradientItem, GradientStop, GroupClip, Image, ImageItem, Item, PathCommand, PathItem,
    Point,
};
use usvg::tiny_skia_path::{self, PathSegment};
use usvg::{
    ClipPath, Fill, Group, ImageKind, Node, Paint, PaintOrder, Path, Stroke, Transform, Tree,
};

use crate::{
    Clipped, Drawing, Frame, MAX_SVG_DEPTH, MAX_SVG_NODES, PlayOptions, SvgError, resolve_rgb,
    shared_bytes, units_to_length,
};

/// 2-D affine transform in `f64` from SVG user coordinates to page display-list half-EMUs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Affine {
    pub(crate) xx: f64,
    pub(crate) yx: f64,
    pub(crate) xy: f64,
    pub(crate) yy: f64,
    pub(crate) dx: f64,
    pub(crate) dy: f64,
}

impl Affine {
    /// Builds the SVG-canvas (`0..width x 0..height`) to page [`Frame`] transform, composed with
    /// any optional [`PlayOptions::turn`] around the pivot point.
    pub(crate) fn svg_to_page(size: usvg::Size, frame: Frame, options: &PlayOptions) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "display list coordinates fit well inside f64 significand"
        )]
        let base = Self {
            xx: frame.width.units() as f64 / f64::from(size.width()),
            yx: 0.0,
            xy: 0.0,
            yy: frame.height.units() as f64 / f64::from(size.height()),
            dx: frame.x.units() as f64,
            dy: frame.y.units() as f64,
        };
        let Some(turn) = options.turn else {
            return base;
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "display list coordinates fit well inside f64 significand"
        )]
        let (px, py) = match options.pivot {
            Some((x, y)) => (x.units() as f64, y.units() as f64),
            None => (
                frame.x.units() as f64 + frame.width.units() as f64 * 0.5,
                frame.y.units() as f64 + frame.height.units() as f64 * 0.5,
            ),
        };
        let scale = f64::from(f_office_paint::Turn::SCALE);
        let txx = f64::from(turn.xx) / scale;
        let tyx = f64::from(turn.yx) / scale;
        let txy = f64::from(turn.xy) / scale;
        let tyy = f64::from(turn.yy) / scale;
        let rot = Self {
            xx: txx,
            yx: tyx,
            xy: txy,
            yy: tyy,
            dx: px - txx * px - txy * py,
            dy: py - tyx * px - tyy * py,
        };
        rot.concat(base)
    }

    pub(crate) fn from_usvg(ts: Transform) -> Self {
        Self {
            xx: f64::from(ts.sx),
            yx: f64::from(ts.ky),
            xy: f64::from(ts.kx),
            yy: f64::from(ts.sy),
            dx: f64::from(ts.tx),
            dy: f64::from(ts.ty),
        }
    }

    /// Concatenates `self * next` (`self` applied after `next`).
    pub(crate) fn concat(self, next: Self) -> Self {
        Self {
            xx: self.xx * next.xx + self.xy * next.yx,
            yx: self.yx * next.xx + self.yy * next.yx,
            xy: self.xx * next.xy + self.xy * next.yy,
            yy: self.yx * next.xy + self.yy * next.yy,
            dx: self.xx * next.dx + self.xy * next.dy + self.dx,
            dy: self.yx * next.dx + self.yy * next.dy + self.dy,
        }
    }

    pub(crate) fn apply_point(self, x: f64, y: f64) -> Option<Point> {
        let px = self.xx * x + self.xy * y + self.dx;
        let py = self.yx * x + self.yy * y + self.dy;
        Some(Point {
            x: units_to_length(px)?,
            y: units_to_length(py)?,
        })
    }

    /// Approximate horizontal scale factor (for the moves of text spans).
    pub(crate) fn horizontal_scale(self) -> f64 {
        self.xx.hypot(self.yx)
    }

    /// Approximate vertical scale factor (for font sizing).
    pub(crate) fn vertical_scale(self) -> f64 {
        self.xy.hypot(self.yy)
    }
}

struct Lowerer<'a> {
    page_ts: Affine,
    options: &'a PlayOptions,
    nodes_visited: usize,
}

pub(crate) fn lower_tree(
    tree: &Tree,
    frame: Frame,
    options: &PlayOptions,
) -> Result<Vec<Drawing>, SvgError> {
    let size = tree.size();
    if size.width() <= 0.0 || size.height() <= 0.0 {
        return Err(SvgError::Parse);
    }
    let mut lowerer = Lowerer {
        page_ts: Affine::svg_to_page(size, frame, options),
        options,
        nodes_visited: 0,
    };
    let root_opacity = crate::opacity_f32(options.opacity);
    lowerer.lower_group(tree.root(), root_opacity, 0)
}

impl Lowerer<'_> {
    fn bump_node(&mut self) -> Result<(), SvgError> {
        self.nodes_visited = self.nodes_visited.saturating_add(1);
        if self.nodes_visited > MAX_SVG_NODES {
            return Err(SvgError::Limit);
        }
        Ok(())
    }

    fn lower_group(
        &mut self,
        group: &Group,
        parent_opacity: f32,
        depth: u32,
    ) -> Result<Vec<Drawing>, SvgError> {
        if depth > MAX_SVG_DEPTH {
            return Err(SvgError::Limit);
        }
        self.bump_node()?;
        if !group.filters().is_empty() {
            return Err(SvgError::Unsupported("filter"));
        }
        if group.mask().is_some() {
            return Err(SvgError::Unsupported("mask"));
        }
        if group.blend_mode() != usvg::BlendMode::Normal {
            return Err(SvgError::Unsupported("blend mode"));
        }
        if !self.options.allow_opaque_blend && group.opacity().get() < 1.0 {
            return Err(SvgError::Unsupported("alpha compositing"));
        }
        let opacity = parent_opacity * group.opacity().get();
        if opacity <= 0.0 {
            return Ok(Vec::new());
        }
        let mut children = Vec::new();
        for node in group.children() {
            match node {
                Node::Group(sub) => {
                    children.extend(self.lower_group(sub, opacity, depth + 1)?);
                }
                Node::Path(path) => {
                    self.lower_path(path, opacity, &mut children)?;
                }
                Node::Image(img) => {
                    self.lower_image(img, opacity, &mut children)?;
                }
                Node::Text(_) => {}
            }
        }
        if children.is_empty() {
            return Ok(children);
        }
        if let Some(clip_path) = group.clip_path() {
            return self.wrap_clip(clip_path, group.abs_transform(), children, depth + 1);
        }
        Ok(children)
    }

    fn wrap_clip(
        &mut self,
        clip_path: &ClipPath,
        owner_abs: Transform,
        mut drawings: Vec<Drawing>,
        depth: u32,
    ) -> Result<Vec<Drawing>, SvgError> {
        if depth > MAX_SVG_DEPTH {
            return Err(SvgError::Limit);
        }
        let clip_base = owner_abs.pre_concat(clip_path.transform());
        let Some(clip) = self.collect_clip_group(clip_path.root(), clip_base, depth)? else {
            return Ok(Vec::new());
        };
        drawings = vec![Drawing::Clipped(Clipped { clip, drawings })];
        if let Some(nested) = clip_path.clip_path() {
            return self.wrap_clip(nested, owner_abs, drawings, depth + 1);
        }
        Ok(drawings)
    }

    fn collect_clip_group(
        &mut self,
        group: &Group,
        base_ts: Transform,
        depth: u32,
    ) -> Result<Option<GroupClip>, SvgError> {
        if depth > MAX_SVG_DEPTH {
            return Err(SvgError::Limit);
        }
        let mut commands = Vec::new();
        let mut fill_rule = FillRule::NonZero;
        self.append_clip_nodes(group, base_ts, depth, &mut commands, &mut fill_rule)?;
        Ok((!commands.is_empty()).then_some(GroupClip {
            commands,
            fill_rule,
        }))
    }

    fn append_clip_nodes(
        &mut self,
        group: &Group,
        base_ts: Transform,
        depth: u32,
        commands: &mut Vec<PathCommand>,
        fill_rule: &mut FillRule,
    ) -> Result<(), SvgError> {
        if depth > MAX_SVG_DEPTH {
            return Err(SvgError::Limit);
        }
        for node in group.children() {
            self.bump_node()?;
            match node {
                Node::Group(sub) => {
                    if sub.clip_path().is_some() {
                        return Err(SvgError::Unsupported("nested clipPath"));
                    }
                    self.append_clip_nodes(sub, base_ts, depth + 1, commands, fill_rule)?;
                }
                Node::Path(path) => {
                    if !path.is_visible() {
                        continue;
                    }
                    let ts = self
                        .page_ts
                        .concat(Affine::from_usvg(base_ts.pre_concat(path.abs_transform())));
                    if let Some(fill) = path.fill() {
                        *fill_rule = map_fill_rule(fill.rule());
                    }
                    if let Some(cmds) = convert_path(path.data(), ts) {
                        commands.extend(cmds);
                    }
                }
                Node::Image(_) | Node::Text(_) => {}
            }
        }
        Ok(())
    }

    fn lower_path(
        &mut self,
        path: &Path,
        opacity: f32,
        out: &mut Vec<Drawing>,
    ) -> Result<(), SvgError> {
        self.bump_node()?;
        if !path.is_visible() {
            return Ok(());
        }
        let abs = Affine::from_usvg(path.abs_transform());
        let ts = self.page_ts.concat(abs);
        match path.paint_order() {
            PaintOrder::FillAndStroke => {
                if let Some(fill) = path.fill() {
                    self.emit_fill(path, fill, ts, opacity, out)?;
                }
                if let Some(stroke) = path.stroke() {
                    self.emit_stroke(path, stroke, ts, opacity, out)?;
                }
            }
            PaintOrder::StrokeAndFill => {
                if let Some(stroke) = path.stroke() {
                    self.emit_stroke(path, stroke, ts, opacity, out)?;
                }
                if let Some(fill) = path.fill() {
                    self.emit_fill(path, fill, ts, opacity, out)?;
                }
            }
        }
        Ok(())
    }

    fn emit_fill(
        &self,
        path: &Path,
        fill: &Fill,
        ts: Affine,
        opacity: f32,
        out: &mut Vec<Drawing>,
    ) -> Result<(), SvgError> {
        if !self.options.allow_opaque_blend && fill.opacity().get() < 1.0 {
            return Err(SvgError::Unsupported("alpha compositing"));
        }
        let eff = opacity * fill.opacity().get();
        if eff <= 0.0 {
            return Ok(());
        }
        let Some(commands) = convert_path(path.data(), ts) else {
            return Ok(());
        };
        if commands.is_empty() {
            return Ok(());
        }
        let rule = map_fill_rule(fill.rule());
        if let Some(item) = self.paint_commands(commands, rule, fill.paint(), ts, eff)? {
            out.push(Drawing::Item(item));
        }
        Ok(())
    }

    fn emit_stroke(
        &self,
        path: &Path,
        stroke: &Stroke,
        ts: Affine,
        opacity: f32,
        out: &mut Vec<Drawing>,
    ) -> Result<(), SvgError> {
        if !self.options.allow_opaque_blend && stroke.opacity().get() < 1.0 {
            return Err(SvgError::Unsupported("alpha compositing"));
        }
        let eff = opacity * stroke.opacity().get();
        if eff <= 0.0 {
            return Ok(());
        }
        let mut sk_stroke = stroke.to_tiny_skia();
        let dashed;
        let source = if let Some(dash) = sk_stroke.dash.take() {
            dashed = path.data().dash(&dash, 4.0);
            let Some(d) = dashed.as_ref() else {
                return Ok(());
            };
            d
        } else {
            path.data()
        };
        // Stroke in local SVG coordinates before transforming to page space so anisotropic
        // viewport scaling matches Word's vector rendering.
        let Some(stroked) = source.stroke(&sk_stroke, 4.0) else {
            return Ok(());
        };
        let Some(commands) = convert_path(&stroked, ts) else {
            return Ok(());
        };
        if commands.is_empty() {
            return Ok(());
        }
        if let Some(item) =
            self.paint_commands(commands, FillRule::NonZero, stroke.paint(), ts, eff)?
        {
            out.push(Drawing::Item(item));
        }
        Ok(())
    }

    fn paint_commands(
        &self,
        commands: Vec<PathCommand>,
        fill_rule: FillRule,
        paint: &Paint,
        ts: Affine,
        opacity: f32,
    ) -> Result<Option<Item>, SvgError> {
        match paint {
            Paint::Color(color) => {
                let rgb = resolve_rgb(*color, opacity, &self.options.color);
                Ok(Some(Item::Path(PathItem {
                    commands,
                    color: rgb,
                    fill_rule,
                })))
            }
            Paint::LinearGradient(grad) => {
                if !self.options.allow_gradients {
                    return Err(SvgError::Unsupported("linear gradient"));
                }
                if grad.spread_method() != usvg::SpreadMethod::Pad {
                    return Err(SvgError::Unsupported("gradient spread method"));
                }
                if !self.options.allow_opaque_blend
                    && grad.stops().iter().any(|stop| stop.opacity().get() < 1.0)
                {
                    return Err(SvgError::Unsupported("alpha compositing"));
                }
                let grad_ts = ts.concat(Affine::from_usvg(grad.transform()));
                let Some((start, end)) = linear_gradient_axis(
                    grad_ts,
                    (f64::from(grad.x1()), f64::from(grad.y1())),
                    (f64::from(grad.x2()), f64::from(grad.y2())),
                ) else {
                    return Ok(None);
                };
                let stops: Vec<GradientStop> = grad
                    .stops()
                    .iter()
                    .map(|stop| {
                        let off = (f64::from(stop.offset().get()).clamp(0.0, 1.0)
                            * f64::from(GradientStop::END))
                        .round();
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "clamped to 0..=GradientStop::END"
                        )]
                        let place = off.clamp(0.0, f64::from(GradientStop::END)) as u32;
                        let rgb = resolve_rgb(
                            stop.color(),
                            opacity * stop.opacity().get(),
                            &self.options.color,
                        );
                        GradientStop::new(place, rgb)
                    })
                    .collect();
                if stops.is_empty() {
                    return Ok(None);
                }
                if stops.len() == 1 || start == end {
                    return Ok(stops.last().map(|s| {
                        Item::Path(PathItem {
                            commands,
                            color: s.color,
                            fill_rule,
                        })
                    }));
                }
                Ok(Some(Item::Gradient(GradientItem::new(
                    commands,
                    fill_rule,
                    (start, end),
                    stops,
                ))))
            }
            Paint::RadialGradient(_) => Err(SvgError::Unsupported("radial gradient")),
            Paint::Pattern(_) => Err(SvgError::Unsupported("pattern")),
        }
    }

    fn lower_image(
        &mut self,
        img: &usvg::Image,
        opacity: f32,
        out: &mut Vec<Drawing>,
    ) -> Result<(), SvgError> {
        self.bump_node()?;
        if !img.is_visible() {
            return Ok(());
        }
        let bytes = match img.kind() {
            ImageKind::PNG(data) | ImageKind::JPEG(data) => shared_bytes(data),
            ImageKind::GIF(_) | ImageKind::WEBP(_) | ImageKind::SVG(_) => {
                return Err(SvgError::Unsupported("embedded image format"));
            }
        };
        let ts = self.page_ts.concat(Affine::from_usvg(img.abs_transform()));
        if !self.options.allow_opaque_blend
            && (opacity < 1.0
                || ts.yx.abs() > 1e-6
                || ts.xy.abs() > 1e-6
                || ts.xx <= 0.0
                || ts.yy <= 0.0)
        {
            return Err(SvgError::Unsupported("transformed embedded image"));
        }
        let size = img.size();
        let Some(p0) = ts.apply_point(0.0, 0.0) else {
            return Ok(());
        };
        let Some(p1) = ts.apply_point(f64::from(size.width()), f64::from(size.height())) else {
            return Ok(());
        };
        let x = p0.x.min(p1.x);
        let y = p0.y.min(p1.y);
        let width = p0.x.max(p1.x) - x;
        let height = p0.y.max(p1.y) - y;
        if width <= f_office_units::Length::ZERO || height <= f_office_units::Length::ZERO {
            return Ok(());
        }
        let mut item = ImageItem {
            x,
            y,
            width,
            height,
            clip: None,
            turn: self.options.turn,
            image: Image::new(bytes),
        };
        let _ = opacity;
        let _ = &mut item;
        out.push(Drawing::Item(Item::Image(item)));
        Ok(())
    }
}

fn map_fill_rule(rule: usvg::FillRule) -> FillRule {
    match rule {
        usvg::FillRule::NonZero => FillRule::NonZero,
        usvg::FillRule::EvenOdd => FillRule::EvenOdd,
    }
}

/// Maps a linear gradient axis `(p1 -> p2)` through an arbitrary 2-D affine transform `ts` into
/// page space while preserving iso-color lines perpendicular to the axis (`g = (M^-1)^T (d/|d|^2)`).
fn linear_gradient_axis(
    ts: Affine,
    (x1, y1): (f64, f64),
    (x2, y2): (f64, f64),
) -> Option<(Point, Point)> {
    let start_x = ts.xx * x1 + ts.xy * y1 + ts.dx;
    let start_y = ts.yx * x1 + ts.yy * y1 + ts.dy;
    let start = Point {
        x: units_to_length(start_x)?,
        y: units_to_length(start_y)?,
    };
    let dx = x2 - x1;
    let dy = y2 - y1;
    let d2 = dx * dx + dy * dy;
    let det = ts.xx * ts.yy - ts.xy * ts.yx;
    if d2 <= 1e-12 || det.abs() <= 1e-12 {
        let end = ts.apply_point(x2, y2)?;
        return Some((start, end));
    }
    let scale = det * d2;
    let gx = (ts.yy * dx - ts.yx * dy) / scale;
    let gy = (-ts.xy * dx + ts.xx * dy) / scale;
    let g2 = gx * gx + gy * gy;
    if g2 <= 1e-24 {
        let end = ts.apply_point(x2, y2)?;
        return Some((start, end));
    }
    let end = Point {
        x: units_to_length(start_x + gx / g2)?,
        y: units_to_length(start_y + gy / g2)?,
    };
    Some((start, end))
}

fn convert_path(path: &tiny_skia_path::Path, ts: Affine) -> Option<Vec<PathCommand>> {
    let mut commands = Vec::new();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                commands.push(PathCommand::MoveTo(
                    ts.apply_point(f64::from(p.x), f64::from(p.y))?,
                ));
            }
            PathSegment::LineTo(p) => {
                commands.push(PathCommand::LineTo(
                    ts.apply_point(f64::from(p.x), f64::from(p.y))?,
                ));
            }
            PathSegment::QuadTo(c, p) => {
                commands.push(PathCommand::QuadTo(
                    ts.apply_point(f64::from(c.x), f64::from(c.y))?,
                    ts.apply_point(f64::from(p.x), f64::from(p.y))?,
                ));
            }
            PathSegment::CubicTo(c0, c1, p) => {
                commands.push(PathCommand::CubicTo(
                    ts.apply_point(f64::from(c0.x), f64::from(c0.y))?,
                    ts.apply_point(f64::from(c1.x), f64::from(c1.y))?,
                    ts.apply_point(f64::from(p.x), f64::from(p.y))?,
                ));
            }
            PathSegment::Close => commands.push(PathCommand::Close),
        }
    }
    Some(commands)
}
