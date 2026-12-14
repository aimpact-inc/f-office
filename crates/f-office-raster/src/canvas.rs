//! The rasterizer's context as the painter draws on it: the whole page, or the drawing of a
//! region of the page.
//!
//! The painter gives every shape in the pixels of the page. For the page, the canvas hands each
//! shape to the rasterizer as it is. For a region, the drawing is the part of the page from a
//! corner on the rasterizer's grid of strips and wide tiles, and the canvas hands the rasterizer
//! the lines into which the rasterizer itself flattens the shape on the page, each point moved by
//! the drawing's corner. The rasterizer keeps the points of its lines in single precision, and a
//! move by whole pixels keeps such a point exact wherever the moved point has a bit for each of
//! the point's bits, so the lines in the drawing are the page's lines moved, and each pixel of
//! the drawing is the page's pixel.

use vello_common::flatten::{self, FlattenCtx, Line, Point as LinePoint};
use vello_common::geometry::RectU16;
use vello_cpu::RenderContext;
use vello_cpu::kurbo::{self, Affine, BezPath, StrokeCtx};
use vello_cpu::peniko::Fill;

/// The rows of one strip of the rasterizer, which draws each strip from the items that reach it.
pub(crate) const STRIP_ROWS: u32 = 4;

/// The columns of one wide tile of the rasterizer, the part of a strip that it draws at once.
pub(crate) const WIDE_TILE_COLUMNS: u32 = 256;

/// The rasterizer's context, and where its drawing lies on the page.
pub(crate) struct Canvas<'a> {
    pub(crate) context: &'a mut RenderContext,
    /// The page's size in pixels.
    page: (u16, u16),
    /// The drawing of a region, or `None` for the page.
    region: Option<Region>,
}

/// The drawing of a region: its top left corner on the page, in whole pixels on the
/// rasterizer's grid, and the buffers of the flattening.
struct Region {
    corner: (u32, u32),
    lines: Vec<Line>,
    flatten: Box<FlattenCtx>,
    strokes: StrokeCtx,
}

impl<'a> Canvas<'a> {
    /// The canvas of the page, whose size in pixels is `page` and the context's.
    pub(crate) fn page(context: &'a mut RenderContext, page: (u16, u16)) -> Self {
        Self {
            context,
            page,
            region: None,
        }
    }

    /// The canvas of the drawing whose top left corner lies at `corner` on the page of `page`
    /// pixels, and whose size is the context's.
    pub(crate) fn region(
        context: &'a mut RenderContext,
        page: (u16, u16),
        corner: (u32, u32),
    ) -> Self {
        Self {
            context,
            page,
            region: Some(Region {
                corner,
                lines: Vec::new(),
                flatten: Box::default(),
                strokes: StrokeCtx::default(),
            }),
        }
    }

    /// The page in its pixels.
    pub(crate) fn page_rect(&self) -> kurbo::Rect {
        kurbo::Rect::new(0.0, 0.0, f64::from(self.page.0), f64::from(self.page.1))
    }

    /// The part of the page that a region's drawing holds, in the page's pixels, or `None` for
    /// the page.
    pub(crate) fn drawing(&self) -> Option<kurbo::Rect> {
        self.region.as_ref().map(|region| {
            let (x, y) = (f64::from(region.corner.0), f64::from(region.corner.1));
            kurbo::Rect::new(
                x,
                y,
                x + f64::from(self.context.width()),
                y + f64::from(self.context.height()),
            )
        })
    }

    /// Fills `path` under `transform`, which puts it on the page in pixels, with the context's
    /// paint and fill rule.
    pub(crate) fn fill_path(&mut self, path: &BezPath, transform: Affine) {
        let Some(region) = &mut self.region else {
            self.context.set_transform(transform);
            self.context.fill_path(path);
            return;
        };
        flatten::fill(
            self.context.render_settings().level,
            path.iter(),
            transform,
            &mut region.lines,
            &mut region.flatten,
            grid(self.page),
        );
        let lines = region.moved_lines();
        self.context.set_transform(Affine::IDENTITY);
        self.context.fill_path(&lines);
    }

    /// Strokes `path` under `transform`, which puts it on the page in pixels, with the
    /// context's paint and stroke. The rasterizer fills a stroke's outline by the nonzero rule.
    pub(crate) fn stroke_path(&mut self, path: &BezPath, transform: Affine) {
        let Some(region) = &mut self.region else {
            self.context.set_transform(transform);
            self.context.stroke_path(path);
            return;
        };
        flatten::stroke(
            self.context.render_settings().level,
            path.iter(),
            self.context.stroke(),
            transform,
            &mut region.lines,
            &mut region.flatten,
            &mut region.strokes,
            grid(self.page),
        );
        let lines = region.moved_lines();
        let rule = *self.context.fill_rule();
        self.context.set_transform(Affine::IDENTITY);
        self.context.set_fill_rule(Fill::NonZero);
        self.context.fill_path(&lines);
        self.context.set_fill_rule(rule);
    }

    /// Fills the rectangle `rect` on the page in pixels with the context's paint. The
    /// rasterizer fills an upright rectangle from its sides in single precision, so a region
    /// hands it the page's sides so rounded, moved by the drawing's corner.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the rasterizer keeps a rectangle's sides in single precision, and this rounds as it does"
    )]
    pub(crate) fn fill_rect(&mut self, rect: &kurbo::Rect) {
        self.context.set_transform(Affine::IDENTITY);
        let Some(region) = &self.region else {
            self.context.fill_rect(rect);
            return;
        };
        let (x, y) = (f64::from(region.corner.0), f64::from(region.corner.1));
        let side = |value: f64, corner: f64| f64::from(value as f32) - corner;
        self.context.fill_rect(&kurbo::Rect::new(
            side(rect.x0, x),
            side(rect.y0, y),
            side(rect.x1, x),
            side(rect.y1, y),
        ));
    }

    /// Clips what follows to `path`, on the page in pixels, by the context's fill rule.
    pub(crate) fn push_clip_path(&mut self, path: &BezPath) {
        self.context.set_transform(Affine::IDENTITY);
        let Some(region) = &mut self.region else {
            self.context.push_clip_path(path);
            return;
        };
        flatten::fill(
            self.context.render_settings().level,
            path.iter(),
            Affine::IDENTITY,
            &mut region.lines,
            &mut region.flatten,
            grid(self.page),
        );
        let lines = region.moved_lines();
        self.context.push_clip_path(&lines);
    }

    /// Places the paint by `transform`, which puts it on the page in pixels.
    pub(crate) fn set_paint_transform(&mut self, transform: Affine) {
        let moved = match &self.region {
            Some(region) => {
                let (x, y) = (f64::from(region.corner.0), f64::from(region.corner.1));
                Affine::translate((-x, -y)) * transform
            }
            None => transform,
        };
        self.context.set_paint_transform(moved);
    }
}

impl Region {
    /// The lines of the last flattening, moved by the drawing's corner, as a path of lines that
    /// the rasterizer takes as they are. Consecutive lines that meet make one subpath. A line
    /// that starts away from the end of a closed subpath starts a new one; one that starts away
    /// from the end of an open subpath, after a curve that the flattening left out because it
    /// lies wholly right of, above or below the page, is joined to it by a line that lies
    /// there too, and so paints nothing on the page.
    #[expect(
        clippy::cast_precision_loss,
        reason = "the corner lies within a page of at most 32,768 pixels, which single precision holds"
    )]
    fn moved_lines(&self) -> BezPath {
        let (x, y) = (self.corner.0 as f32, self.corner.1 as f32);
        let at =
            |point: LinePoint| kurbo::Point::new(f64::from(point.x - x), f64::from(point.y - y));
        let mut path = BezPath::new();
        let (mut start, mut end): (Option<LinePoint>, Option<LinePoint>) = (None, None);
        for line in &self.lines {
            if end != Some(line.p0) {
                if end.is_none() || end == start {
                    path.move_to(at(line.p0));
                    start = Some(line.p0);
                } else {
                    path.line_to(at(line.p0));
                }
            }
            path.line_to(at(line.p1));
            end = Some(line.p1);
        }
        path
    }
}

/// The box of the page within which the rasterizer flattens curves as they are when it draws
/// the page.
fn grid((width, height): (u16, u16)) -> RectU16 {
    RectU16::new(0, 0, width, height)
}
