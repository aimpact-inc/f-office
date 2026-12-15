//! Drawing one page.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::sync::Arc;

use f_office_fonts::{FontDb, FontId, OutlineError, PathCommand, Point};
use f_office_paint::{
    self as paint, GlyphRun, GradientItem, GradientStop, Image, ImageFault, ImageFormat, ImageItem,
    Join, Page, PageSink, PathItem, Rect, Rgb, TilingItem,
};
use f_office_units::Length;
use vello_cpu::color::palette::css::WHITE;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{self, Affine, BezPath, Shape as _};
use vello_cpu::peniko::{Extend, Fill, ImageAlphaType, ImageQuality, ImageSampler};
use vello_cpu::{ImageSource, Level, RasterizerSettings, RenderContext, Resources, TargetInit};

use crate::cache::{DEFAULT_IMAGE_CACHE_BYTES, ImageCache, ImageKey};
use crate::canvas::{Canvas, STRIP_ROWS, WIDE_TILE_COLUMNS};
use crate::{Pixmap, picture, rect_clip};

/// Half-EMUs in one inch, unsigned.
const UNITS_PER_INCH: u64 = Length::UNITS_PER_INCH.unsigned_abs();

/// The longest miter of a miter join, as a ratio of the miter's length to the line width:
/// PDF's default miter limit.
const MITER_LIMIT: f64 = 10.0;

/// The longest side of a page in pixels.
///
/// `vello_cpu` takes sides up to `u16::MAX`, but version 0.3.0 panics on a side of 65,472
/// pixels while it draws one of 65,408. This limit leaves a wide margin below that edge.
const MAX_SIDE: u16 = 32_768;

/// The most pixels that one page image may have: 2^26, which is 256 MiB of RGBA.
///
/// The image and the rasterizer's own buffers take their memory at once, and a failed
/// allocation stops the process instead of returning an error. The page size comes from the
/// file, so [`render_page`] refuses a larger image before it allocates one. The limit still
/// allows a Letter or A4 page at 600 dpi.
pub const MAX_PIXELS: u64 = 1 << 26;

/// Why a page could not be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterError {
    /// The page has a negative size, or a side longer than 32,768 pixels at this resolution.
    PageSize,
    /// The page image would have more than [`MAX_PIXELS`] pixels at this resolution.
    TooManyPixels {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
    },
    /// A glyph run names a font that the font database does not hold.
    UnknownFont(FontId),
    /// A glyph run names a glyph that its font does not have, as the PDF output's error of
    /// the same name.
    UnknownGlyph {
        /// The font of the run.
        font: FontId,
        /// The glyph ID.
        glyph: u32,
    },
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PageSize => f.write_str("the page size cannot be drawn"),
            Self::TooManyPixels { width, height } => write!(
                f,
                "the page image would be {width} by {height} pixels, which is more than \
                 {MAX_PIXELS} pixels"
            ),
            Self::UnknownFont(id) => write!(f, "the font database has no font {}", id.index()),
            Self::UnknownGlyph { font, glyph } => {
                write!(f, "font {} has no glyph {glyph}", font.index())
            }
        }
    }
}

impl std::error::Error for RasterError {}

/// What the raster left out of a page, and went on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// An image that would show on the page and is left out: its format, and why.
    ImageSkipped {
        /// The image's format.
        format: ImageFormat,
        /// Why the page image leaves it out.
        fault: ImageFault,
    },
    /// A glyph that its font has but gives no outline of, left out of the page image: its
    /// font, the glyph ID and why. It comes once for each font and glyph of a page.
    GlyphSkipped {
        /// The font of the run.
        font: FontId,
        /// The glyph ID.
        glyph: u32,
        /// Why the font gives no outline: it has no table of outlines, or the glyph's outline
        /// does not read.
        cause: OutlineError,
    },
}

impl Warning {
    /// The warning's kind, a short name that stays the same across versions, for a caller
    /// that counts warnings.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ImageSkipped { .. } => "raster-image-skipped",
            Self::GlyphSkipped { .. } => "raster-glyph-skipped",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ImageSkipped { format, fault } => {
                write!(
                    f,
                    "an image in {format} format is left out of the page image: {fault}"
                )
            }
            Self::GlyphSkipped { font, glyph, cause } => write!(
                f,
                "glyph {glyph} of font {} is left out of the page image: {cause}",
                font.index()
            ),
        }
    }
}

/// The warnings of a drawn page.
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// A drawn page with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// A rectangle of whole pixels on a page drawn at some resolution.
///
/// Used with [`render_region`] to draw only a part of a page, such as the part that a viewer
/// shows at a high zoom, with memory in proportion to the region's size rather than the page's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRegion {
    /// Horizontal offset from the page's left edge, in pixels.
    pub x: u32,
    /// Vertical offset from the page's top edge, in pixels.
    pub y: u32,
    /// Tile width, in pixels.
    pub width: u32,
    /// Tile height, in pixels.
    pub height: u32,
}

/// Cached font-unit outline path and its bounding box for one `(FontId, glyph_id)`.
type CachedOutline = (BezPath, kurbo::Rect);

/// Reusable page and tile rasterizer that retains its internal `vello_cpu` scratch buffers,
/// glyph outline map capacity, and a bounded LRU cache of decoded images across calls.
///
/// Reusing one `Rasterizer` across consecutive pages, horizontal export bands, or viewport tiles
/// avoids reallocating raster buffers and re-decoding repeated images (such as document logos or
/// photos spanning adjacent tiles). Call [`Rasterizer::clear_caches`] to release all scratch
/// buffers and cached images.
pub struct Rasterizer {
    context: Option<RenderContext>,
    resources: Resources,
    outlines: HashMap<(FontId, u32), CachedOutline>,
    images: ImageCache,
}

impl fmt::Debug for Rasterizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rasterizer")
            .field(
                "context_size",
                &self.context.as_ref().map(|c| (c.width(), c.height())),
            )
            .field("images", &self.images)
            .finish_non_exhaustive()
    }
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    /// Creates a reusable rasterizer with the default decoded-image cache budget
    /// ([`DEFAULT_IMAGE_CACHE_BYTES`]).
    #[must_use]
    pub fn new() -> Self {
        Self::with_image_cache_bytes(DEFAULT_IMAGE_CACHE_BYTES)
    }

    /// Creates a reusable rasterizer whose cross-call decoded-image cache stays at or below
    /// `max_bytes` bytes. Pass `0` to disable cross-call image caching while still reusing
    /// raster scratch buffers.
    #[must_use]
    pub fn with_image_cache_bytes(max_bytes: usize) -> Self {
        Self {
            context: None,
            resources: Resources::new(),
            outlines: HashMap::new(),
            images: ImageCache::new(max_bytes),
        }
    }

    /// Releases all retained raster buffers, glyph outline capacity, and cached decoded images.
    pub fn clear_caches(&mut self) {
        self.context = None;
        self.resources = Resources::new();
        self.outlines.clear();
        self.outlines.shrink_to_fit();
        self.images.clear();
    }

    /// Draws one page at `dpi` pixels per inch, on a white background, reusing internal buffers
    /// and the decoded-image cache.
    ///
    /// # Errors
    ///
    /// As [`render_page`].
    pub fn render_page(
        &mut self,
        page: &Page,
        fonts: &FontDb,
        dpi: u32,
    ) -> Result<Warned<Pixmap>, RasterError> {
        let (width, height) = sides(page, dpi)?;
        check_pixels(width, height)?;
        self.render_inner(page, fonts, (width, height), None, dpi)
    }

    /// As [`render_region`], with the rasterizer's buffers and its cache of decoded images.
    ///
    /// # Errors
    ///
    /// As [`render_region`].
    pub fn render_region(
        &mut self,
        page: &Page,
        fonts: &FontDb,
        region: PixelRegion,
        dpi: u32,
    ) -> Result<Warned<Pixmap>, RasterError> {
        let (width, height) = region_sides(page, region)?;
        check_pixels(width, height)?;
        let page_size = sides(page, dpi)?;
        let Drawing { corner, size } = drawing_of(region, page_size)?;
        check_pixels(size.0, size.1)?;
        let drawn = self.render_inner(page, fonts, size, Some(corner), dpi)?;
        let lead = (region.x - corner.0, region.y - corner.1);
        Ok(drawn.map(|pixmap| pixmap.crop(lead, (width, height))))
    }

    #[cfg(test)]
    pub(crate) fn cached_image_bytes(&self) -> usize {
        self.images.used_bytes()
    }

    #[cfg(test)]
    pub(crate) fn cached_image_count(&self) -> usize {
        self.images.len()
    }

    /// Draws `page` into an image of `width` by `height` pixels: the page, or the drawing of a
    /// region whose top left corner lies at `corner` on the page.
    fn render_inner(
        &mut self,
        page: &Page,
        fonts: &FontDb,
        (width, height): (u16, u16),
        corner: Option<(u32, u32)>,
        dpi: u32,
    ) -> Result<Warned<Pixmap>, RasterError> {
        let page_size = sides(page, dpi)?;
        let context = prepare_context(&mut self.context, width, height);
        self.outlines.clear();
        let canvas = match corner {
            Some(corner) => Canvas::region(context, page_size, corner),
            None => Canvas::page(context, page_size),
        };
        let mut painter = Painter::new(canvas, fonts, dpi, &mut self.outlines, &mut self.images);
        let replayed = page.replay(&mut painter);
        let warnings = painter.warnings;
        replayed?;
        let context = painter.canvas.context;
        context.flush();
        let mut target = vello_cpu::Pixmap::new(width, height);
        // The default render mode is the u8 pipeline, the only one that this crate enables.
        let settings = RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..RasterizerSettings::default()
        };
        context.render_with(&mut target, &mut self.resources, settings);
        Ok(Warned::new(Pixmap::drawn(target), warnings))
    }
}

fn prepare_context(
    slot: &mut Option<RenderContext>,
    width: u16,
    height: u16,
) -> &mut RenderContext {
    match slot {
        Some(context) => {
            if (context.width(), context.height()) == (width, height) {
                context.reset();
            } else {
                context.reset_and_resize(width, height);
            }
            context
        }
        None => slot.insert(RenderContext::new(width, height)),
    }
}

fn region_sides(page: &Page, region: PixelRegion) -> Result<(u16, u16), RasterError> {
    if page.width().units() < 0 || page.height().units() < 0 {
        return Err(RasterError::PageSize);
    }
    let width = u16::try_from(region.width)
        .ok()
        .filter(|&w| w <= MAX_SIDE)
        .ok_or(RasterError::PageSize)?;
    let height = u16::try_from(region.height)
        .ok()
        .filter(|&h| h <= MAX_SIDE)
        .ok_or(RasterError::PageSize)?;
    Ok((width, height))
}

/// The part of a page that the rasterizer draws for a region, in the page's pixels.
struct Drawing {
    /// The top left pixel.
    corner: (u32, u32),
    /// The width and the height.
    size: (u16, u16),
}

/// The drawing that holds `region` of a page of `page` pixels: its top left corner on the
/// rasterizer's grid of wide tiles and strips at or before the region's, and its size, to the
/// next line of that grid after the region's far sides, or to the page's sides where they come
/// first, or to the region's sides where they lie past the page. So each strip and wide tile of
/// the drawing is one of the page's, and the rasterizer draws it from the same lines.
fn drawing_of(
    region: PixelRegion,
    (page_width, page_height): (u16, u16),
) -> Result<Drawing, RasterError> {
    let corner = (
        region.x / WIDE_TILE_COLUMNS * WIDE_TILE_COLUMNS,
        region.y / STRIP_ROWS * STRIP_ROWS,
    );
    let far = |start: u32, length: u32, grid: u32, page: u16| {
        let end = start.checked_add(length)?;
        Some(end.next_multiple_of(grid).min(u32::from(page)).max(end))
    };
    let side = |start: u32, end: Option<u32>| {
        end.and_then(|end| u16::try_from(end - start).ok())
            .filter(|&side| side <= MAX_SIDE)
            .ok_or(RasterError::PageSize)
    };
    let right = far(region.x, region.width, WIDE_TILE_COLUMNS, page_width);
    let bottom = far(region.y, region.height, STRIP_ROWS, page_height);
    Ok(Drawing {
        corner,
        size: (side(corner.0, right)?, side(corner.1, bottom)?),
    })
}

/// Draws one page at `dpi` pixels per inch, on a white background, and returns it with the
/// warnings of the images and glyphs that it left out.
///
/// Each side of the image has the page's length in pixels, rounded down. Items paint in order.
/// Glyphs are filled from their unhinted outlines, and rectangles and paths are filled with the
/// same anti-aliasing.
///
/// # Errors
///
/// Returns an error when the page size cannot be drawn, when the image would have more than
/// [`MAX_PIXELS`] pixels, or when a glyph run names a font that `fonts` does not hold or a
/// glyph that its font does not have.
pub fn render_page(page: &Page, fonts: &FontDb, dpi: u32) -> Result<Warned<Pixmap>, RasterError> {
    Rasterizer::with_image_cache_bytes(0).render_page(page, fonts, dpi)
}

/// Draws only the rectangle `region` of `page` at `dpi` pixels per inch, on a white background,
/// and returns it with the warnings of the images and glyphs that touch it.
///
/// Each pixel of the region is the same pixel of [`render_page`], byte for byte. The rasterizer
/// draws the region from a corner on its own grid of 256 columns and 4 rows, so it draws at most
/// 255 more columns and 3 more rows on each side of the region, within the page, and its memory
/// follows the region's size rather than the page's. Images that lie wholly outside that
/// drawing are not decoded, and a glyph run whose ink lies wholly outside it reads no glyph
/// outline: the font database's glyph boxes bound it.
///
/// # Errors
///
/// Returns an error when the tile dimensions exceed `32,768` pixels on a side or [`MAX_PIXELS`]
/// pixels in area, when `dpi` is zero or the page size is invalid, or when a glyph run names a
/// missing font or glyph.
pub fn render_region(
    page: &Page,
    fonts: &FontDb,
    region: PixelRegion,
    dpi: u32,
) -> Result<Warned<Pixmap>, RasterError> {
    Rasterizer::with_image_cache_bytes(0).render_region(page, fonts, region, dpi)
}

/// Returns the width and height in pixels of the image that [`render_page`] draws for `page`
/// at `dpi` pixels per inch, without drawing it. A size of more than [`MAX_PIXELS`] pixels is
/// given too, though [`render_page`] refuses to draw it.
///
/// # Errors
///
/// Returns an error when the page size cannot be drawn.
pub fn page_size(page: &Page, dpi: u32) -> Result<(u32, u32), RasterError> {
    let (width, height) = sides(page, dpi)?;
    Ok((width.into(), height.into()))
}

fn sides(page: &Page, dpi: u32) -> Result<(u16, u16), RasterError> {
    Ok((
        page_pixels(page.width(), dpi)?,
        page_pixels(page.height(), dpi)?,
    ))
}

/// Refuses an image of more than [`MAX_PIXELS`] pixels.
pub(crate) fn check_pixels(width: u16, height: u16) -> Result<(), RasterError> {
    let (width, height) = (u32::from(width), u32::from(height));
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(RasterError::TooManyPixels { width, height });
    }
    Ok(())
}

/// Returns a page length in whole pixels, rounded down, as PDF rasterizers such as hayro do.
fn page_pixels(length: Length, dpi: u32) -> Result<u16, RasterError> {
    let units = u64::try_from(length.units()).map_err(|_| RasterError::PageSize)?;
    let scaled = units
        .checked_mul(u64::from(dpi))
        .ok_or(RasterError::PageSize)?;
    u16::try_from(scaled / UNITS_PER_INCH)
        .ok()
        .filter(|&pixels| pixels <= MAX_SIDE)
        .ok_or(RasterError::PageSize)
}

/// The scaled pixmap of one use of an image, or why the image is left out, retaining inline
/// source bytes only when needed to prevent pointer reuse while the painter lives.
type Scaled = (
    Option<Arc<[u8]>>,
    Result<Arc<vello_cpu::Pixmap>, ImageFault>,
);

/// Draws the items of one page.
struct Painter<'a> {
    /// The rasterizer's context, on the page or on a region's drawing. The painter gives every
    /// shape in the pixels of the page.
    canvas: Canvas<'a>,
    fonts: &'a FontDb,
    dpi: f64,
    /// Glyph outlines and font-unit bounding boxes, by font and glyph ID (cleared between pages).
    outlines: &'a mut HashMap<(FontId, u32), CachedOutline>,
    /// Bounded cross-page/cross-tile cache of decoded, scaled images.
    shared_images: &'a mut ImageCache,
    /// Per-page fallback cache for decode failures and images larger than the shared cache budget.
    pixmaps: HashMap<ImageKey, Scaled>,
    /// The group clips that hold the item being drawn, from the outermost.
    clips: Vec<AppliedClip>,
    warnings: Warnings,
}

/// How a group clip is applied while its items are drawn.
enum AppliedClip {
    /// An axis-aligned rectangle in pixels, by which each item is cut, so that a pixel at its
    /// edge gets the coverage of the overlap ([`rect_clip`]).
    Rect(kurbo::Rect),
    /// Any other outline, pushed on the context as a mask.
    Mask,
}

impl<'a> Painter<'a> {
    fn new(
        canvas: Canvas<'a>,
        fonts: &'a FontDb,
        dpi: u32,
        outlines: &'a mut HashMap<(FontId, u32), CachedOutline>,
        shared_images: &'a mut ImageCache,
    ) -> Self {
        Self {
            canvas,
            fonts,
            dpi: f64::from(dpi),
            outlines,
            shared_images,
            pixmaps: HashMap::new(),
            clips: Vec::new(),
            warnings: Warnings::new(),
        }
    }

    /// Whether an item whose ink lies within `bounds`, in the page's pixels, misses the drawing
    /// of a region, so that it paints none of the drawing's strips and wide tiles.
    fn culls(&self, bounds: kurbo::Rect) -> bool {
        self.canvas
            .drawing()
            .is_some_and(|drawing| misses(drawing, bounds))
    }

    /// The overlap of the rectangle clips that hold the item being drawn, or `None` when none
    /// holds it.
    fn rect_clip(&self) -> Option<kurbo::Rect> {
        self.clips
            .iter()
            .filter_map(|clip| match clip {
                AppliedClip::Rect(rect) => Some(*rect),
                AppliedClip::Mask => None,
            })
            .reduce(|overlap, rect| overlap.intersect(rect))
    }

    /// Converts a length to pixels, as `units * dpi / (25,400 * 72)`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "page coordinates stay far below 2^53 half-EMUs, so the conversion is exact"
    )]
    fn pixels(&self, length: Length) -> f64 {
        length.units() as f64 * self.dpi / UNITS_PER_INCH as f64
    }

    /// Draws an image scaled to its rectangle, inside its clip. The image is first scaled down
    /// to about the size that it covers in pixels, and then sampled with bilinear filtering.
    /// An image without area, or whose clip leaves no area, shows nothing and is left out; one
    /// that does not decode is left out with a warning.
    fn draw_image(&mut self, item: &ImageItem) {
        if item.width.units() <= 0 || item.height.units() <= 0 {
            return;
        }
        let bounds = self.pixel_rect(item.x, item.y, item.width, item.height);
        if let Some(turn) = item.turn {
            self.draw_turned_image(item, bounds, turned_about(turn, bounds.center()));
            return;
        }
        let room = self.pixels(paint::CLIP_ROOM);
        let area = item.clip.map_or(bounds, |clip| {
            let rect = self.pixel_rect(clip.x, clip.y, clip.width, clip.height);
            if holds(rect, bounds, room) {
                bounds
            } else {
                bounds.intersect(rect)
            }
        });
        let area = self.rect_clip().map_or(area, |rect| {
            if holds(rect, area, room) {
                area
            } else {
                area.intersect(rect)
            }
        });
        // Nothing shows, so the image need not be decoded.
        if area.is_zero_area() || self.culls(area) {
            return;
        }
        if !self.set_image_paint(&item.image, bounds, None, ImageSampler::default()) {
            return;
        }
        self.canvas.fill_rect(&area);
        self.canvas.context.reset_paint_transform();
    }

    /// Draws an image whose upright rectangle in pixels is `bounds`, turned by `turn`, inside
    /// its clip and the rectangle clips that hold it: the turned rectangle is filled with the
    /// image under the same turn, with the overlap of the clips as a mask.
    fn draw_turned_image(&mut self, item: &ImageItem, bounds: kurbo::Rect, turn: Affine) {
        let room = self.pixels(paint::CLIP_ROOM);
        let shape = turn.transform_rect_bbox(bounds);
        let own = item
            .clip
            .map(|clip| self.pixel_rect(clip.x, clip.y, clip.width, clip.height))
            .filter(|&rect| !holds(rect, shape, room));
        let rect = self.rect_clip().filter(|&rect| !holds(rect, shape, room));
        let clip = match (own, rect) {
            (Some(own), Some(rect)) => Some(own.intersect(rect)),
            (own, rect) => own.or(rect),
        };
        let shown = clip.map_or(shape, |clip| shape.intersect(clip));
        if shown.is_zero_area() || self.culls(shown) {
            return;
        }
        if !self.set_image_paint(&item.image, bounds, Some(turn), ImageSampler::default()) {
            return;
        }
        self.canvas.context.set_fill_rule(Fill::NonZero);
        if let Some(clip) = clip {
            self.canvas.push_clip_path(&clip.to_path(PATH_TOLERANCE));
        }
        self.canvas
            .fill_path(&(turn * bounds.to_path(PATH_TOLERANCE)), Affine::IDENTITY);
        if clip.is_some() {
            self.canvas.context.pop_clip();
        }
        self.canvas.context.reset_paint_transform();
    }

    /// Makes `image` the paint, decoded and scaled down to about the size of its upright
    /// rectangle in pixels, `bounds`, and placed on it, under `turn` when it has one, sampled by
    /// `sampler`, which says what the paint shows outside the rectangle. Gives false, with the
    /// warning of [`Self::pixmap`], when the image is left out.
    fn set_image_paint(
        &mut self,
        image: &Image,
        bounds: kurbo::Rect,
        turn: Option<Affine>,
        sampler: ImageSampler,
    ) -> bool {
        let Some(pixmap) = self.pixmap(image, bounds) else {
            return false;
        };
        let scale_x = bounds.width() / f64::from(pixmap.width());
        let scale_y = bounds.height() / f64::from(pixmap.height());
        let place = Affine::new([scale_x, 0.0, 0.0, scale_y, bounds.x0, bounds.y0]);
        self.canvas.context.set_transform(Affine::IDENTITY);
        self.canvas
            .set_paint_transform(turn.map_or(place, |turn| turn * place));
        self.canvas.context.set_paint(vello_cpu::Image {
            image: ImageSource::Pixmap(pixmap),
            sampler,
        });
        true
    }

    /// Decodes an image and scales it down to about the size of its rectangle in pixels,
    /// `bounds`, or warns that it is left out. Another use of the same image at the same size
    /// takes the cached pixmap, and another use of an image that is left out warns again, so the
    /// warnings count each use.
    fn pixmap(&mut self, image: &Image, bounds: kurbo::Rect) -> Option<Arc<vello_cpu::Pixmap>> {
        let size = (whole_pixels(bounds.width()), whole_pixels(bounds.height()));
        let key = ImageCache::key(image, size);
        if let Some(cached) = self.shared_images.get(&key) {
            return Some(cached);
        }
        if let Some((_, local)) = self.pixmaps.get(&key) {
            return match local {
                Ok(pixmap) => Some(Arc::clone(pixmap)),
                Err(fault) => {
                    let fault = *fault;
                    self.warnings.push(Warning::ImageSkipped {
                        format: image.format,
                        fault,
                    });
                    None
                }
            };
        }
        let decoded = picture::decode(image)
            .and_then(|pixels| picture::pixmap(pixels, size))
            .map(Arc::new);
        let inline_pin = image.data.inline_bytes().cloned();
        match decoded {
            Ok(pixmap) => {
                if !self
                    .shared_images
                    .insert(key.clone(), inline_pin.clone(), Arc::clone(&pixmap))
                {
                    self.pixmaps
                        .insert(key, (inline_pin, Ok(Arc::clone(&pixmap))));
                }
                Some(pixmap)
            }
            Err(fault) => {
                self.pixmaps.insert(key, (inline_pin, Err(fault)));
                self.warnings.push(Warning::ImageSkipped {
                    format: image.format,
                    fault,
                });
                None
            }
        }
    }

    /// The rectangle in the page's pixels with its sides in increasing order.
    fn pixel_rect(&self, x: Length, y: Length, width: Length, height: Length) -> kurbo::Rect {
        let (x, y) = (self.pixels(x), self.pixels(y));
        kurbo::Rect::new(x, y, x + self.pixels(width), y + self.pixels(height)).abs()
    }

    /// Fills a path whose points are converted to pixels, so that the rasterizer flattens its
    /// curves at the pixel scale, as it does for glyphs. Inside rectangle clips, the path is
    /// first cut by their overlap, unless the overlap [`holds`] it. A path that
    /// [`paint::path_shows`] does not pass paints nothing, as in a PDF that the writer makes.
    fn fill_path(&mut self, item: &PathItem) {
        if !paint::path_shows(&item.commands) {
            return;
        }
        let path = page_path(&item.commands, |length| self.pixels(length));
        if self.culls(path.bounding_box()) {
            return;
        }
        let path = match self.rect_clip() {
            Some(rect) => clip_path(
                path,
                rect,
                self.pixels(paint::CLIP_ROOM),
                self.canvas.context.render_settings().level,
                fill_rule(item.fill_rule),
            ),
            None => path,
        };
        self.canvas.context.set_fill_rule(fill_rule(item.fill_rule));
        self.canvas.context.set_paint(color(item.color));
        self.canvas.fill_path(&path, Affine::IDENTITY);
    }

    /// Fills a path with an axial or a radial gradient, cut as a filled path is
    /// ([`Self::fill_path`]). The color of each pixel that the path's box covers on the page is
    /// the gradient's color at the pixel's centre ([`gradient_pixels`]), and the path is filled
    /// with those pixels as an image placed on them, so that a pixel inside the path takes its
    /// own color and a pixel on the path's edge its color with the coverage of the edge.
    fn fill_gradient(&mut self, item: &GradientItem) {
        if !paint::path_shows(&item.commands) {
            return;
        }
        let path = page_path(&item.commands, |length| self.pixels(length));
        if self.culls(path.bounding_box()) {
            return;
        }
        let path = match self.rect_clip() {
            Some(rect) => clip_path(
                path,
                rect,
                self.pixels(paint::CLIP_ROOM),
                self.canvas.context.render_settings().level,
                fill_rule(item.fill_rule),
            ),
            None => path,
        };
        // A region needs the colors of its drawing's pixels only; each pixel's color is that of
        // its centre on the page.
        let shown = self.canvas.page_rect();
        let shown = self
            .canvas
            .drawing()
            .map_or(shown, |drawing| drawing.intersect(shown));
        let covered = path.bounding_box().intersect(shown);
        if covered.is_zero_area() {
            return;
        }
        let covered = covered.expand();
        let (start, end) = (
            kurbo::Point::new(self.pixels(item.start.x), self.pixels(item.start.y)),
            kurbo::Point::new(self.pixels(item.end.x), self.pixels(item.end.y)),
        );
        let shape = match item.shape {
            paint::GradientShape::Radial {
                start_radius,
                end_radius,
            } if (start, start_radius) != (end, end_radius) => PixelShape::Radial {
                start: (start, self.pixels(start_radius)),
                end: (end, self.pixels(end_radius)),
            },
            // A radial gradient whose two circles are one has no direction, as an axis of no
            // length has none: each pixel takes the color at its start.
            paint::GradientShape::Radial { .. } => PixelShape::Axial(start, start),
            _ => PixelShape::Axial(start, end),
        };
        let Some(pixmap) = gradient_pixels(item, shape, covered) else {
            return;
        };
        self.canvas
            .set_paint_transform(Affine::translate((covered.x0, covered.y0)));
        self.canvas.context.set_paint(vello_cpu::Image {
            image: ImageSource::Pixmap(Arc::new(pixmap)),
            sampler: ImageSampler {
                quality: ImageQuality::Low,
                ..ImageSampler::default()
            },
        });
        self.canvas.context.set_fill_rule(fill_rule(item.fill_rule));
        self.canvas.fill_path(&path, Affine::IDENTITY);
        self.canvas.context.reset_paint_transform();
    }

    /// Fills a path with copies of a picture laid edge to edge, cut as a filled path is
    /// ([`Self::fill_path`]). The picture is decoded and scaled once to about the size of one
    /// copy in pixels, as an image item's is ([`Self::set_image_paint`]), and the paint repeats
    /// it in both directions, so that two copies side by side meet without a seam. A copy
    /// without area paints nothing; a picture that does not decode is left out with a warning.
    fn fill_tiling(&mut self, item: &TilingItem) {
        if !paint::path_shows(&item.commands) || item.width.units() <= 0 || item.height.units() <= 0
        {
            return;
        }
        let path = page_path(&item.commands, |length| self.pixels(length));
        if self.culls(path.bounding_box()) {
            return;
        }
        let path = match self.rect_clip() {
            Some(rect) => clip_path(
                path,
                rect,
                self.pixels(paint::CLIP_ROOM),
                self.canvas.context.render_settings().level,
                fill_rule(item.fill_rule),
            ),
            None => path,
        };
        if path.bounding_box().is_zero_area() {
            return;
        }
        let bounds = self.pixel_rect(item.x, item.y, item.width, item.height);
        let turn = item.turn.map(|turn| turned_about(turn, bounds.center()));
        let repeat = ImageSampler {
            x_extend: Extend::Repeat,
            y_extend: Extend::Repeat,
            ..ImageSampler::default()
        };
        if !self.set_image_paint(&item.image, bounds, turn, repeat) {
            return;
        }
        self.canvas.context.set_fill_rule(fill_rule(item.fill_rule));
        self.canvas.fill_path(&path, Affine::IDENTITY);
        self.canvas.context.reset_paint_transform();
    }

    /// Fills a rectangle inside the rectangle clips that hold it, unless their overlap [`holds`]
    /// it. A rectangle that [`paint::fill_shows`] does not pass paints nothing, as in a PDF that
    /// the writer makes.
    fn fill_rect(&mut self, rect: &Rect) {
        if !paint::fill_shows(rect.width, rect.height) {
            return;
        }
        let area = self.pixel_rect(rect.x, rect.y, rect.width, rect.height);
        let room = self.pixels(paint::CLIP_ROOM);
        let area = self.rect_clip().map_or(area, |clip| {
            if holds(clip, area, room) {
                area
            } else if clip.intersect(area).is_zero_area() {
                kurbo::Rect::ZERO
            } else {
                area.intersect(cutting_rect(clip, area, room))
            }
        });
        if area.is_zero_area() || self.culls(area) {
            return;
        }
        self.canvas.context.set_paint(color(rect.color));
        self.canvas.fill_rect(&area);
    }

    /// Fills the glyphs of a run, and strokes their outlines when the run has a line along
    /// them. Inside rectangle clips, whose overlap is `clip`, the outline of a glyph that the
    /// overlap does not [`hold`](holds) is cut by it before the scan, as a filled path is, so
    /// that a pixel on the clip's edge gets the coverage of the overlap; a glyph wholly outside
    /// it is left out. The line along the outlines is not cut: when the overlap does not hold
    /// every glyph, it is the line's mask, and else the line is drawn whole, as the glyphs are.
    ///
    /// In the drawing of a region, a run that [`Painter::run_misses`] reads no outline of its
    /// glyphs and draws nothing. A run with a line along its outlines inside a clip measures
    /// each glyph all the same, since whether the clip holds every glyph decides the line's
    /// mask.
    fn fill_glyphs(
        &mut self,
        run: &GlyphRun,
        clip: Option<kurbo::Rect>,
    ) -> Result<(), RasterError> {
        if run.size == Length::ZERO {
            return Ok(());
        }
        let metrics = self
            .fonts
            .metrics(run.font)
            .ok_or(RasterError::UnknownFont(run.font))?;
        let scale = self.pixels(run.size) / f64::from(metrics.units_per_em);
        let line = run.outline.filter(|line| line.width > Length::ZERO);
        if !run.filled && line.is_none() {
            return Ok(());
        }
        // A miter reaches at most half the miter limit's widths from the outline.
        let reach = line.map_or(0.0, |line| self.pixels(line.width) / 2.0 * MITER_LIMIT);
        if (clip.is_none() || line.is_none()) && self.run_misses(run, scale, reach)? {
            return Ok(());
        }
        let level = self.canvas.context.render_settings().level;
        let room = self.pixels(paint::CLIP_ROOM);
        let mut held = run.filled;
        if run.filled {
            self.canvas.context.set_fill_rule(Fill::NonZero);
            self.canvas.context.set_paint(color(run.color));
            let cut = clip.map(|rect| GlyphCut { rect, level, room });
            self.glyph_paths(
                run,
                (scale, GlyphPoints::OnHalfEmus),
                (0.0, cut.is_some()),
                |canvas, outline, transform, shows| {
                    held &= fill_glyph(canvas, outline, transform, shows, cut);
                },
            )?;
        }
        let mask = clip.filter(|_| !held);
        // The line along the outlines goes over the fill of every glyph in the run. Its width
        // is in pixels, and the glyph transform scales it, so it is given in font units.
        if let Some(line) = line {
            let width = self.pixels(line.width) / scale;
            let stroke = match line.join {
                Join::Round => kurbo::Stroke::new(width).with_join(kurbo::Join::Round),
                Join::Miter => kurbo::Stroke::new(width)
                    .with_join(kurbo::Join::Miter)
                    .with_miter_limit(MITER_LIMIT),
            };
            if let Some(rect) = mask {
                self.canvas.push_clip_path(&rect.to_path(PATH_TOLERANCE));
            }
            self.canvas.context.set_stroke(stroke);
            self.canvas.context.set_paint(color(line.color));
            let stroked = self.glyph_paths(
                run,
                (scale, GlyphPoints::InFontUnits),
                (reach, false),
                |canvas, outline, transform, _| canvas.stroke_path(outline, transform),
            );
            if mask.is_some() {
                self.canvas.context.pop_clip();
            }
            stroked?;
        }
        Ok(())
    }

    /// Whether no glyph of `run`, with ink `reach` pixels past its outline, can show in the
    /// drawing of a region, from the glyph boxes of the run's font and the glyphs' places, so
    /// that the answer reads no outline. On the page every run can show.
    ///
    /// # Errors
    ///
    /// As [`Painter::glyph_paths`], for a glyph that the run's font does not have.
    fn run_misses(&self, run: &GlyphRun, scale: f64, reach: f64) -> Result<bool, RasterError> {
        let Some(drawing) = self.canvas.drawing() else {
            return Ok(false);
        };
        // A point of an outline moves by up to half a half-EMU when it is placed on the page.
        let room = reach + self.pixels(Length::from_units(1));
        Ok(match self.run_ink(run, scale)? {
            RunInk::Nothing => true,
            RunInk::Within(ink) => misses(drawing, ink.inflate(room, room)),
            RunInk::Unread => false,
        })
    }

    /// Where the outlines of the glyphs of `run` lie on the page in pixels, from the glyph
    /// boxes of its font: within the box of the glyphs' places, grown by the run's turn and
    /// scale of the box of their glyph boxes.
    fn run_ink(&self, run: &GlyphRun, scale: f64) -> Result<RunInk, RasterError> {
        let mut places: Option<kurbo::Rect> = None;
        let mut boxes: Option<kurbo::Rect> = None;
        for glyph in &run.glyphs {
            let found = match self.fonts.glyph_box(run.font, glyph.id) {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(cause) => {
                    return outline_fault(run.font, glyph.id, cause)
                        .map_or(Ok(RunInk::Unread), Err);
                }
            };
            let place = kurbo::Point::new(self.pixels(glyph.x), self.pixels(glyph.y));
            let own = kurbo::Rect::new(
                f64::from(found.min.x),
                f64::from(found.min.y),
                f64::from(found.max.x),
                f64::from(found.max.y),
            );
            places = Some(places.map_or_else(
                || kurbo::Rect::from_points(place, place),
                |held| held.union_pt(place),
            ));
            boxes = Some(boxes.map_or(own, |held| held.union(own)));
        }
        let (Some(places), Some(boxes)) = (places, boxes) else {
            return Ok(RunInk::Nothing);
        };
        let [xx, yx, xy, yy] = turn_of(run);
        let turned = Affine::new([xx * scale, yx * scale, -xy * scale, -yy * scale, 0.0, 0.0])
            .transform_rect_bbox(boxes);
        Ok(RunInk::Within(kurbo::Rect::new(
            places.x0 + turned.x0,
            places.y0 + turned.y0,
            places.x1 + turned.x1,
            places.y1 + turned.y1,
        )))
    }

    /// Calls `paint` with the outline of each glyph of a run, in font units, and the transform
    /// that puts it on the page in pixels, and whether the glyph's ink, which reaches `reach`
    /// pixels past its outline, can show in the drawing of a region. A glyph that cannot show
    /// is given to `paint` only when `hidden` asks for it. A glyph whose font gives no outline
    /// of it, because the font has no table of outlines or the glyph's outline does not read,
    /// is left out with a warning, once for each font and glyph, as an image that does not
    /// decode is: the rest of the page is drawn.
    ///
    /// # Errors
    ///
    /// Returns [`RasterError::UnknownGlyph`] for a glyph that the run's font does not have, as
    /// the PDF output does, so that both outputs give one answer for one display list.
    fn glyph_paths(
        &mut self,
        run: &GlyphRun,
        (scale, points): (f64, GlyphPoints),
        (reach, hidden): (f64, bool),
        mut paint: impl FnMut(&mut Canvas<'a>, &BezPath, Affine, bool),
    ) -> Result<(), RasterError> {
        let per_unit = self.pixels(Length::from_units(1));
        let drawing = self.canvas.drawing();
        let [xx, yx, xy, yy] = turn_of(run);
        let mut placed = BezPath::new();
        for glyph in &run.glyphs {
            let transform = Affine::new([
                xx * scale,
                yx * scale,
                -xy * scale,
                -yy * scale,
                self.pixels(glyph.x),
                self.pixels(glyph.y),
            ]);
            let (outline, bbox) = glyph_outline_entry(
                self.outlines,
                self.fonts,
                &mut self.warnings,
                run.font,
                glyph.id,
            )?;
            let ink = transform.transform_rect_bbox(*bbox).inflate(reach, reach);
            let shows = drawing.is_none_or(|drawing| !misses(drawing, ink));
            if !shows && !hidden {
                continue;
            }
            match points {
                GlyphPoints::InFontUnits => paint(&mut self.canvas, outline, transform, shows),
                GlyphPoints::OnHalfEmus => {
                    // Each point of the outline on the page, at the nearest half-EMU.
                    let to_units = Affine::scale(1.0 / per_unit) * transform;
                    placed.truncate(0);
                    placed.extend(outline.elements().iter().map(|element| {
                        let mut element = to_units * *element;
                        for point in element_points(&mut element) {
                            *point = kurbo::Point::new(point.x.round(), point.y.round());
                        }
                        element
                    }));
                    paint(&mut self.canvas, &placed, Affine::scale(per_unit), shows);
                }
            }
        }
        Ok(())
    }
}

/// The overlap of rectangle clips that holds a glyph run, with what cutting a glyph by it needs.
#[derive(Clone, Copy)]
struct GlyphCut {
    rect: kurbo::Rect,
    level: Level,
    room: f64,
}

/// Fills one glyph's `outline` under `transform`, cut by `cut` when it does not hold the glyph,
/// and returns whether it holds it. A glyph that does not `shows` in a region's drawing is only
/// measured. A glyph without an outline, such as a space, has no box to hold.
fn fill_glyph(
    canvas: &mut Canvas<'_>,
    outline: &BezPath,
    transform: Affine,
    shows: bool,
    cut: Option<GlyphCut>,
) -> bool {
    let Some(GlyphCut { rect, level, room }) = cut else {
        if shows {
            canvas.fill_path(outline, transform);
        }
        return true;
    };
    if outline.elements().is_empty() {
        return true;
    }
    let path = transform * outline.clone();
    let bounds = path.bounding_box();
    if holds(rect, bounds, room) {
        if shows {
            canvas.fill_path(outline, transform);
        }
        return true;
    }
    if shows && !rect.intersect(bounds).is_zero_area() {
        let cut = rect_clip::cut_to_rect(
            &path,
            cutting_rect(rect, bounds, room),
            level,
            Fill::NonZero,
        );
        canvas.fill_path(&cut, Affine::IDENTITY);
    }
    false
}

/// Whether ink within `bounds` paints none of the pixels of `drawing`, both in the page's
/// pixels. A pixel takes ink that lies within it only, and the room of 2 pixels keeps the
/// rounding of a box's sides from leaving out ink at the drawing's edge.
fn misses(drawing: kurbo::Rect, bounds: kurbo::Rect) -> bool {
    drawing.intersect(bounds.inflate(2.0, 2.0)).is_zero_area()
}

fn glyph_outline_entry<'a>(
    outlines: &'a mut HashMap<(FontId, u32), CachedOutline>,
    fonts: &FontDb,
    warnings: &mut Warnings,
    font: FontId,
    glyph_id: u32,
) -> Result<&'a CachedOutline, RasterError> {
    match outlines.entry((font, glyph_id)) {
        Entry::Occupied(known) => Ok(known.into_mut()),
        Entry::Vacant(new) => {
            let commands = match fonts.outline(font, glyph_id) {
                Ok(commands) => commands,
                Err(cause) => {
                    if let Some(error) = outline_fault(font, glyph_id, cause) {
                        return Err(error);
                    }
                    warnings.push(Warning::GlyphSkipped {
                        font,
                        glyph: glyph_id,
                        cause,
                    });
                    Vec::new()
                }
            };
            let path = outline_path(&commands);
            let bbox = path.bounding_box();
            Ok(new.insert((path, bbox)))
        }
    }
}

/// Where the outlines of a glyph run's glyphs lie on the page, as the glyph boxes of its font
/// say.
enum RunInk {
    /// No glyph of the run has contours.
    Nothing,
    /// Every outline lies within this box, in pixels.
    Within(kurbo::Rect),
    /// The outline of a glyph does not read, so the run is drawn as on the page, which leaves
    /// the glyph out with its warning.
    Unread,
}

/// The error that stops a page for a glyph run that names a font or a glyph that the font
/// database lacks, or `None` for another cause, for which the glyph is left out.
fn outline_fault(font: FontId, glyph: u32, cause: OutlineError) -> Option<RasterError> {
    match cause {
        OutlineError::UnknownFont => Some(RasterError::UnknownFont(font)),
        OutlineError::UnknownGlyph => Some(RasterError::UnknownGlyph { font, glyph }),
        _ => None,
    }
}

/// The painter draws a page's items as [`Page::replay`] gives them: a glyph run whose font the
/// database lacks, or that names a glyph that its font does not have, stops the page, and an
/// image that does not decode or a glyph whose outline the font cannot give is left out with a
/// warning.
impl PageSink for Painter<'_> {
    type Error = RasterError;

    /// Inside rectangle clips, glyph outlines are cut by their overlap, as filled paths are.
    fn glyphs(&mut self, run: &GlyphRun) -> Result<(), RasterError> {
        let clip = self.rect_clip();
        self.fill_glyphs(run, clip)
    }

    fn rect(&mut self, rect: &Rect) -> Result<(), RasterError> {
        self.fill_rect(rect);
        Ok(())
    }

    fn path(&mut self, path: &PathItem) -> Result<(), RasterError> {
        self.fill_path(path);
        Ok(())
    }

    fn gradient(&mut self, gradient: &GradientItem) -> Result<(), RasterError> {
        self.fill_gradient(gradient);
        Ok(())
    }

    fn tiling(&mut self, tiling: &TilingItem) -> Result<(), RasterError> {
        self.fill_tiling(tiling);
        Ok(())
    }

    fn image(&mut self, image: &ImageItem) -> Result<(), RasterError> {
        self.draw_image(image);
        Ok(())
    }

    /// A clip that is a rectangle ([`paint::GroupClip::rectangle`]) cuts the items that it
    /// holds; any other clip is a mask.
    fn clip_start(&mut self, clip: &paint::GroupClip) -> Result<(), RasterError> {
        if let Some((start, end)) = clip.rectangle() {
            let rect = self.pixel_rect(start.x, start.y, end.x - start.x, end.y - start.y);
            self.clips.push(AppliedClip::Rect(rect));
            return Ok(());
        }
        let path = page_path(&clip.commands, |length| self.pixels(length));
        // The canvas puts the clip on the context without the transform that a glyph run
        // leaves at its last glyph's; the path is in pixels already.
        self.canvas.context.set_fill_rule(fill_rule(clip.fill_rule));
        self.canvas.push_clip_path(&path);
        self.clips.push(AppliedClip::Mask);
        Ok(())
    }

    fn clip_end(&mut self) -> Result<(), RasterError> {
        if let Some(AppliedClip::Mask) = self.clips.pop() {
            self.canvas.context.pop_clip();
        }
        Ok(())
    }

    /// The items of a layer paint into a clear picture of their own, which then lies over the
    /// page at the layer's opacity.
    fn layer_start(&mut self, opacity: paint::Opacity) -> Result<(), RasterError> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "an opacity's share is at most 100,000"
        )]
        let alpha = opacity.share() as f32 / f_office_units::scale::DRAWING_WHOLE as f32;
        self.canvas.context.push_opacity_layer(alpha);
        Ok(())
    }

    fn layer_end(&mut self) -> Result<(), RasterError> {
        self.canvas.context.pop_layer();
        Ok(())
    }
}

/// The tolerance in pixels of a path made from a shape. Rectangles, the only shapes made here,
/// are straight lines and come out exact.
const PATH_TOLERANCE: f64 = 0.1;

/// The map in pixels that turns a point about `centre` by `turn`.
fn turned_about(turn: paint::Turn, centre: kurbo::Point) -> Affine {
    let [xx, yx, xy, yy] = fractions(turn);
    Affine::translate(centre.to_vec2())
        * Affine::new([xx, yx, xy, yy, 0.0, 0.0])
        * Affine::translate(-centre.to_vec2())
}

/// The number of whole pixels that a length in pixels covers at least partly, at least 1 and at
/// most `u32::MAX`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is rounded up and clamped inside u32"
)]
fn whole_pixels(length: f64) -> u32 {
    length.ceil().clamp(1.0, f64::from(u32::MAX)) as u32
}

/// The shape of a gradient in pixels on the page.
#[derive(Clone, Copy, Debug)]
enum PixelShape {
    /// An axis from its start to its end.
    Axial(kurbo::Point, kurbo::Point),
    /// The circles at the start and at the end, each a centre and a radius.
    Radial {
        start: (kurbo::Point, f64),
        end: (kurbo::Point, f64),
    },
}

impl PixelShape {
    /// The place of `point` from the start, 0, to the end, 1, or `None` where the gradient
    /// shows nothing. On an axis it is the place of the point's projection, and the start's
    /// place on an axis without length. Between two circles it is the last `t` at which the
    /// circle whose centre and radius lie `t` of the way from the first circle's to the last
    /// one's passes through the point with a radius that is not negative, and `None` when no
    /// such circle does.
    fn fraction(self, point: kurbo::Point) -> Option<f64> {
        match self {
            Self::Axial(start, end) => {
                let along = end - start;
                let length_squared = along.hypot2();
                Some(if length_squared > 0.0 {
                    (point - start).dot(along) / length_squared
                } else {
                    0.0
                })
            }
            Self::Radial {
                start: (start, start_radius),
                end: (end, end_radius),
            } => {
                // The circle at t passes through the point where
                // |point - start - t (end - start)| = start_radius + t (end_radius - start_radius),
                // which squared is a t^2 - 2 b t + c = 0.
                let centres = end - start;
                let radii = end_radius - start_radius;
                let from_start = point - start;
                let a = centres.hypot2() - radii * radii;
                let b = from_start.dot(centres) + start_radius * radii;
                let c = from_start.hypot2() - start_radius * start_radius;
                let roots = if a.abs() <= f64::EPSILON * (centres.hypot2() + radii * radii) {
                    // The circles grow as fast as their centres move: one circle at most.
                    [(b != 0.0).then(|| c / (2.0 * b)), None]
                } else {
                    let discriminant = b * b - a * c;
                    if discriminant < 0.0 {
                        return None;
                    }
                    let root = discriminant.sqrt();
                    [Some((b + root) / a), Some((b - root) / a)]
                };
                roots
                    .into_iter()
                    .flatten()
                    .filter(|t| start_radius + t * radii >= 0.0)
                    .max_by(f64::total_cmp)
            }
        }
    }
}

/// The pixels of `gradient` in the whole pixels of `covered`, a rectangle on the page in pixels
/// whose sides lie on whole pixels: each takes the gradient's color at the place of the pixel's
/// centre in `shape` ([`PixelShape::fraction`]), measured in millionths and rounded to the
/// nearest one, and is opaque, or clear where the gradient shows nothing. `None` when
/// `covered` has more pixels than an image of one side may have.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the sides lie on whole pixels inside the page, and the place is clamped"
)]
fn gradient_pixels(
    gradient: &GradientItem,
    shape: PixelShape,
    covered: kurbo::Rect,
) -> Option<vello_cpu::Pixmap> {
    let width = u16::try_from(covered.width() as i64).ok()?;
    let height = u16::try_from(covered.height() as i64).ok()?;
    let end = f64::from(GradientStop::END);
    let mut data = Vec::with_capacity(usize::from(width) * usize::from(height) * 4);
    let mut clear = false;
    for row in 0..height {
        for column in 0..width {
            let centre = kurbo::Point::new(
                covered.x0 + f64::from(column) + 0.5,
                covered.y0 + f64::from(row) + 0.5,
            );
            let Some(fraction) = shape.fraction(centre) else {
                data.extend_from_slice(&[0, 0, 0, 0]);
                clear = true;
                continue;
            };
            // Places far beyond the ends take the ends' colors, so the clamp changes nothing.
            let place = (fraction * end).round().clamp(-end, 2.0 * end) as i64;
            let color = gradient.color_at(place);
            data.extend_from_slice(&[color.r, color.g, color.b, u8::MAX]);
        }
    }
    let metadata = vello_cpu::PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, clear);
    Some(vello_cpu::Pixmap::from_parts(data, width, height, metadata))
}

fn color(rgb: Rgb) -> AlphaColor<Srgb> {
    AlphaColor::from_rgb8(rgb.r, rgb.g, rgb.b)
}

/// Whether the overlap of rectangle clips `rect` holds the box `bounds`, both in pixels, to
/// within `room` pixels: an item that reaches less far past the overlap is drawn whole.
fn holds(rect: kurbo::Rect, bounds: kurbo::Rect, room: f64) -> bool {
    rect.inflate(room, room).contains_rect(bounds)
}

/// The sides of `rect` that actually cut `bounds` beyond `room` pixels, with each non-cutting
/// side pushed to a whole pixel outside `bounds` so that a side which holds the item cannot
/// enter [`rect_clip::cut_to_rect`]'s edge bands and alter pixels along an uncut edge.
///
/// Requires `rect` and `bounds` to overlap (non-zero intersection) so the resulting rectangle is
/// never inverted.
fn cutting_rect(rect: kurbo::Rect, bounds: kurbo::Rect, room: f64) -> kurbo::Rect {
    kurbo::Rect::new(
        if bounds.x0 < rect.x0 - room {
            rect.x0
        } else {
            (bounds.x0 - 1.0).floor()
        },
        if bounds.y0 < rect.y0 - room {
            rect.y0
        } else {
            (bounds.y0 - 1.0).floor()
        },
        if bounds.x1 > rect.x1 + room {
            rect.x1
        } else {
            (bounds.x1 + 1.0).ceil()
        },
        if bounds.y1 > rect.y1 + room {
            rect.y1
        } else {
            (bounds.y1 + 1.0).ceil()
        },
    )
}

/// Clips `path` to the sides of `rect` that actually cut its bounding box beyond `room` pixels.
fn clip_path(path: BezPath, rect: kurbo::Rect, room: f64, level: Level, fill: Fill) -> BezPath {
    let bounds = path.bounding_box();
    if holds(rect, bounds, room) {
        return path;
    }
    if rect.intersect(bounds).is_zero_area() {
        return BezPath::new();
    }
    rect_clip::cut_to_rect(&path, cutting_rect(rect, bounds, room), level, fill)
}

/// How [`Painter::glyph_paths`] gives a glyph's outline: in font units with the transform
/// that puts it on the page, or on the page with each point at the nearest half-EMU, as a
/// reader of a PDF puts the points of a glyph that it reads into a display list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlyphPoints {
    /// In font units, for a line along the outline, whose width the transform scales.
    InFontUnits,
    /// On the page, each point at the nearest half-EMU, for the fill.
    OnHalfEmus,
}

/// The points of a path element: its end point and its control points.
fn element_points(element: &mut kurbo::PathEl) -> impl Iterator<Item = &mut kurbo::Point> {
    let points = match element {
        kurbo::PathEl::MoveTo(a) | kurbo::PathEl::LineTo(a) => [Some(a), None, None],
        kurbo::PathEl::QuadTo(a, b) => [Some(a), Some(b), None],
        kurbo::PathEl::CurveTo(a, b, c) => [Some(a), Some(b), Some(c)],
        kurbo::PathEl::ClosePath => [None, None, None],
    };
    points.into_iter().flatten()
}

/// Converts outline commands to a path, keeping their units.
fn outline_path(commands: &[PathCommand]) -> BezPath {
    let mut path = BezPath::new();
    for command in commands {
        match *command {
            PathCommand::MoveTo(p) => path.move_to(point(p)),
            PathCommand::LineTo(p) => path.line_to(point(p)),
            PathCommand::QuadTo(c, p) => path.quad_to(point(c), point(p)),
            PathCommand::CubicTo(c0, c1, p) => path.curve_to(point(c0), point(c1), point(p)),
            PathCommand::Close => path.close_path(),
        }
    }
    path
}

fn point(p: Point) -> kurbo::Point {
    kurbo::Point::new(f64::from(p.x), f64::from(p.y))
}

/// Converts the commands of a display list path to a path in pixels, as the commands that the
/// PDF writer writes ([`paint::fill_commands`]). A cubic curve that is a raised quadratic curve,
/// within the whole units to which `fill_commands` rounds its control points, is drawn as that
/// quadratic curve ([`raised_quadratic`]): the raster flattens a cubic curve in other steps than
/// a quadratic one, so a quadratic curve of the display list and its cubic curve in a PDF are
/// then drawn alike, and as a quadratic curve, as the glyph outlines of a font are.
fn page_path(commands: &[paint::PathCommand], pixels: impl Fn(Length) -> f64) -> BezPath {
    use paint::PathCommand::{Close, CubicTo, LineTo, MoveTo, QuadTo};
    let at = |p: paint::Point| kurbo::Point::new(pixels(p.x), pixels(p.y));
    let mut path = BezPath::new();
    let (mut current, mut start) = (None, None);
    for command in &paint::fill_commands(commands) {
        match *command {
            MoveTo(p) => {
                path.move_to(at(p));
                (current, start) = (Some(p), Some(p));
            }
            LineTo(p) => {
                path.line_to(at(p));
                current = Some(p);
            }
            QuadTo(c, p) => {
                path.quad_to(at(c), at(p));
                current = Some(p);
            }
            CubicTo(c0, c1, p) => {
                match current.and_then(|from| raised_quadratic(from, c0, c1, p)) {
                    Some((x, y)) => {
                        let quarter = |sum: i64| pixels(Length::from_units(sum)) / 4.0;
                        path.quad_to(kurbo::Point::new(quarter(x), quarter(y)), at(p));
                    }
                    None => path.curve_to(at(c0), at(c1), at(p)),
                }
                current = Some(p);
            }
            Close => {
                path.close_path();
                current = start;
            }
        }
    }
    path
}

/// For the cubic curve from `from` over `c0` and `c1` to `to`: four times the control point of
/// the quadratic curve that it raises, in units across and down, when it raises one within the
/// rounding of [`paint::fill_commands`]. A quadratic curve with the control point `q` raises to
/// the control points `from + 2/3 (q - from)` and `to + 2/3 (q - to)`, so that `3 c0 - from` and
/// `3 c1 - to` each give `2 q`; rounded to whole units, they lie at most 3 units apart.
fn raised_quadratic(
    from: paint::Point,
    c0: paint::Point,
    c1: paint::Point,
    to: paint::Point,
) -> Option<(i64, i64)> {
    let twice = |end: Length, control: Length| 3 * control.units() - end.units();
    let near = |a: i64, b: i64| (a - b).abs() <= RAISED_ROUNDING;
    let (x0, x1) = (twice(from.x, c0.x), twice(to.x, c1.x));
    let (y0, y1) = (twice(from.y, c0.y), twice(to.y, c1.y));
    (near(x0, x1) && near(y0, y1)).then_some((x0 + x1, y0 + y1))
}

/// How far apart, in units, the two estimates of twice a raised quadratic curve's control point
/// may lie: three times the two roundings of half a unit each.
const RAISED_ROUNDING: i64 = 3;

fn fill_rule(rule: paint::FillRule) -> Fill {
    match rule {
        paint::FillRule::NonZero => Fill::NonZero,
        paint::FillRule::EvenOdd => Fill::EvenOdd,
    }
}

/// The entries of a glyph run's turn as fractions, or those of an upright run.
fn turn_of(run: &GlyphRun) -> [f64; 4] {
    run.turn.map_or([1.0, 0.0, 0.0, 1.0], fractions)
}

/// The entries of a turn as fractions: xx, yx, xy and yy.
fn fractions(turn: paint::Turn) -> [f64; 4] {
    [turn.xx, turn.yx, turn.xy, turn.yy]
        .map(|entry| f64::from(entry) / f64::from(paint::Turn::SCALE))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use f_office_fonts::{FontDb, PathCommand, Point};
    use f_office_paint::{Image, ImageFault, ImageFormat, ImageItem};
    use f_office_units::Length;
    use vello_cpu::color::palette::css::WHITE;
    use vello_cpu::kurbo::{PathEl, Point as KurboPoint};
    use vello_cpu::{RasterizerSettings, RenderContext, Resources, TargetInit};

    use crate::canvas::Canvas;

    use super::{
        ImageCache, Painter, PixelRegion, Pixmap, Rasterizer, Warned, Warning, Warnings,
        outline_path, page_path, render_page, render_region,
    };

    /// A use of `image` at `x` points from the page's left edge, at its top, with sides of
    /// `side` points.
    fn image_use(image: &Image, x: i64, side: i64) -> ImageItem {
        let pt = |points| Length::from_points(points).unwrap();
        ImageItem {
            x: pt(x),
            y: Length::ZERO,
            width: pt(side),
            height: pt(side),
            clip: None,
            turn: None,
            image: image.clone(),
        }
    }

    /// `image` with the same bytes in data of its own.
    fn copy_of(image: &Image) -> Image {
        let bytes = image.load_bytes().unwrap();
        Image {
            data: Arc::<[u8]>::from(&bytes[..]).into(),
            ..image.clone()
        }
    }

    #[test]
    fn keeps_one_pixmap_for_each_use_of_an_image_and_warns_of_each_use_left_out() {
        let fonts = FontDb::new();
        let pixels = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([
                10,
                u8::try_from(x * 30).unwrap(),
                u8::try_from(y * 30).unwrap(),
                255,
            ])
        });
        let png = f_office_paint::testing::encoded(pixels, image::ImageFormat::Png).unwrap();
        let broken = Image::new(b"\x89PNG\r\n\x1a\n".to_vec());
        // At 72 pixels to the inch, a point is a pixel: two uses of the picture at 4 pixels,
        // one at 6 pixels and two uses of the image that does not decode.
        let uses = [
            (&png, 0, 4),
            (&png, 10, 4),
            (&png, 20, 6),
            (&broken, 30, 4),
            (&broken, 40, 4),
        ];
        let mut context = RenderContext::new(50, 10);
        let mut outlines = HashMap::new();
        let mut shared = ImageCache::new(0);
        let mut painter = Painter::new(
            Canvas::page(&mut context, (50, 10)),
            &fonts,
            72,
            &mut outlines,
            &mut shared,
        );
        for &(image, x, side) in &uses {
            painter.draw_image(&image_use(image, x, side));
        }
        assert_eq!(painter.pixmaps.len(), 3);
        let warnings = painter.warnings;
        let drawn = render_context(&mut context, &mut Resources::new(), warnings);
        let warning = Warning::ImageSkipped {
            format: ImageFormat::Png,
            fault: ImageFault::Data,
        };
        assert_eq!(drawn.warnings.iter().collect::<Vec<_>>(), [(&warning, 2)]);
        // Each use drawn from data of its own gives the same page and the same warnings. Each
        // copy is dropped after its use, so the next copy can get its address: the painter
        // holds the data of each entry, so the address stays the entry's own.
        let mut alone_context = RenderContext::new(50, 10);
        let mut alone_outlines = HashMap::new();
        let mut alone_shared = ImageCache::new(0);
        let mut alone = Painter::new(
            Canvas::page(&mut alone_context, (50, 10)),
            &fonts,
            72,
            &mut alone_outlines,
            &mut alone_shared,
        );
        for &(image, x, side) in &uses {
            alone.draw_image(&image_use(&copy_of(image), x, side));
        }
        assert_eq!(alone.pixmaps.len(), uses.len());
        let alone_warnings = alone.warnings;
        let alone = render_context(&mut alone_context, &mut Resources::new(), alone_warnings);
        assert_eq!(drawn.value, alone.value);
        assert_eq!(drawn.warnings, alone.warnings);
    }

    fn render_context(
        context: &mut RenderContext,
        resources: &mut Resources,
        warnings: Warnings,
    ) -> Warned<Pixmap> {
        context.flush();
        let mut target = vello_cpu::Pixmap::new(context.width(), context.height());
        let settings = RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..RasterizerSettings::default()
        };
        context.render_with(&mut target, resources, settings);
        Warned::new(Pixmap::drawn(target), warnings)
    }

    fn solid_png(rgb: [u8; 3]) -> Image {
        let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
        f_office_paint::testing::encoded(pixels, image::ImageFormat::Png).unwrap()
    }

    #[test]
    fn rasterizer_reuses_buffers_and_evicts_cached_images_within_budget() {
        let fonts = FontDb::new();
        let first = solid_png([200, 40, 20]);
        let second = solid_png([20, 40, 200]);
        let page_one = f_office_paint::testing::page(
            16,
            16,
            vec![f_office_paint::Item::Image(image_use(&first, 0, 8))],
        );
        let page_two = f_office_paint::testing::page(
            24,
            12,
            vec![f_office_paint::Item::Image(image_use(&second, 0, 8))],
        );

        // Each 8x8 RGBA pixmap is 256 bytes: a 256-byte budget holds one image at a time.
        let mut rasterizer = Rasterizer::with_image_cache_bytes(256);
        let one_a = rasterizer.render_page(&page_one, &fonts, 72).unwrap();
        assert_eq!(rasterizer.cached_image_count(), 1);
        assert_eq!(rasterizer.cached_image_bytes(), 256);
        assert_eq!(
            one_a.value,
            rasterizer.render_page(&page_one, &fonts, 72).unwrap().value
        );
        assert_eq!(
            one_a.value,
            render_page(&page_one, &fonts, 72).unwrap().value
        );

        // Rendering a different-sized page resizes the reusable context and evicts the older image.
        let two = rasterizer.render_page(&page_two, &fonts, 72).unwrap();
        assert_eq!(two.value, render_page(&page_two, &fonts, 72).unwrap().value);
        assert_eq!(rasterizer.cached_image_count(), 1);
        assert_eq!(rasterizer.cached_image_bytes(), 256);
    }

    #[test]
    fn rasterizer_region_matches_render_region_and_clears_caches() {
        let fonts = FontDb::new();
        let image = solid_png([20, 40, 200]);
        let page = f_office_paint::testing::page(
            24,
            12,
            vec![f_office_paint::Item::Image(image_use(&image, 0, 8))],
        );
        let region = PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        };
        let mut rasterizer = Rasterizer::new();
        let tile = rasterizer.render_region(&page, &fonts, region, 72).unwrap();
        assert_eq!(
            tile.value,
            render_region(&page, &fonts, region, 72).unwrap().value
        );
        assert_eq!(rasterizer.cached_image_count(), 1);
        rasterizer.clear_caches();
        assert_eq!(rasterizer.cached_image_count(), 0);
        assert_eq!(rasterizer.cached_image_bytes(), 0);
    }

    #[test]
    fn draws_a_quadratic_curve_and_its_cubic_curve_as_one_quadratic_curve() {
        let p = |x: i64, y: i64| f_office_paint::Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let pixels = |length: Length| f64::from(i32::try_from(length.units()).unwrap()) / 100.0;
        let quadratic = [
            f_office_paint::PathCommand::MoveTo(p(1_000, 2_000)),
            f_office_paint::PathCommand::QuadTo(p(4_001, 7_003), p(9_002, 2_005)),
        ];
        let raised = f_office_paint::fill_commands(&quadratic);
        assert!(matches!(
            raised[1],
            f_office_paint::PathCommand::CubicTo(..)
        ));
        let drawn = page_path(&quadratic, pixels);
        assert_eq!(drawn, page_path(&raised, pixels));
        let [PathEl::MoveTo(_), PathEl::QuadTo(control, end)] = drawn.elements() else {
            panic!("{drawn:?}");
        };
        assert!((control.x - 40.01).abs() < 0.01 && (control.y - 70.03).abs() < 0.01);
        assert_eq!(*end, KurboPoint::new(90.02, 20.05));
        // A cubic curve that raises no quadratic curve stays a cubic curve.
        let cubic = [
            f_office_paint::PathCommand::MoveTo(p(0, 0)),
            f_office_paint::PathCommand::CubicTo(p(0, 3_000), p(3_000, 3_000), p(3_000, 0)),
        ];
        assert!(matches!(
            page_path(&cubic, pixels).elements(),
            [PathEl::MoveTo(_), PathEl::CurveTo(..)]
        ));
    }

    #[test]
    fn converts_every_outline_command() {
        let p = |x, y| Point { x, y };
        let k = |x, y| KurboPoint::new(x, y);
        let path = outline_path(&[
            PathCommand::MoveTo(p(1.0, 2.0)),
            PathCommand::LineTo(p(3.0, 4.0)),
            PathCommand::QuadTo(p(5.0, 6.0), p(7.0, 8.0)),
            PathCommand::CubicTo(p(9.0, 10.0), p(11.0, 12.0), p(13.0, 14.5)),
            PathCommand::Close,
        ]);
        assert_eq!(
            path.elements(),
            [
                PathEl::MoveTo(k(1.0, 2.0)),
                PathEl::LineTo(k(3.0, 4.0)),
                PathEl::QuadTo(k(5.0, 6.0), k(7.0, 8.0)),
                PathEl::CurveTo(k(9.0, 10.0), k(11.0, 12.0), k(13.0, 14.5)),
                PathEl::ClosePath,
            ]
        );
    }
}
