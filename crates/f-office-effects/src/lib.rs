//! Effect pictures. Word draws some parts of a page as one picture of pixels instead of paths,
//! such as the plot area of a 3-D chart or the blurred shadow of a shape. A [`Picture`] holds
//! what such a picture shows: its size in pixels and its [`Scene`]. The layout writes a picture into bytes
//! ([`Picture::encode`]), which a display list carries as an image, and the outputs draw the
//! bytes into pixels ([`draw`]). Each pixel takes 8 samples, and an edge pixel's alpha says how
//! many of them the scene covers. The arithmetic uses only additions, multiplications and
//! divisions of `f64` values, each rounded on its own, so the pixels are the same on every
//! machine.

mod bytes;
mod columns;
mod gradient;
mod pie;
mod reflection;
mod samples;
mod shadow;
mod soft_edge;
mod trig;

/// The units of an angle in one degree.
pub(crate) const DEGREE: i64 = 60_000;

/// The units of a share in one whole.
pub(crate) const WHOLE: u32 = 100_000;

/// The units of a [`PixelLength`] in one pixel.
pub(crate) const SUBPIXELS: i64 = 1_024;

/// An angle, a whole number of 60,000ths of a degree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Angle(i64);

impl Angle {
    /// The angle of `units` 60,000ths of a degree.
    #[must_use]
    pub const fn from_sixty_thousandths(units: i64) -> Self {
        Self(units)
    }
}

/// A share of a whole, such as a thickness or a margin: a whole number of 100,000ths, rounded
/// down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Share(u32);

impl Share {
    /// The share `part` of `whole`, rounded down to a 100,000th, or `None` when `whole` is not
    /// above 0, `part` is below 0 or the share is too large.
    #[must_use]
    pub fn ratio(part: i64, whole: i64) -> Option<Self> {
        if whole <= 0 || part < 0 {
            return None;
        }
        let units = i64::from(WHOLE).checked_mul(part)?.checked_div(whole)?;
        u32::try_from(units).ok().map(Self)
    }

    /// The share in 100,000ths of the whole.
    #[must_use]
    pub const fn hundred_thousandths(self) -> u32 {
        self.0
    }
}

/// A length or a distance in a picture: a whole number of 1,024ths of a pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PixelLength(i64);

impl PixelLength {
    /// Zero pixels.
    pub const ZERO: Self = Self(0);

    /// The length of `part` over `whole` pixels, rounded to the nearest 1,024th, a half up, or
    /// `None` when `whole` is not above 0 or the length is too large.
    #[must_use]
    pub fn ratio(part: i64, whole: i64) -> Option<Self> {
        if whole <= 0 {
            return None;
        }
        let (part, whole) = (i128::from(part), i128::from(whole));
        let units = (part * i128::from(SUBPIXELS) * 2 + whole).div_euclid(whole * 2);
        i64::try_from(units).ok().map(Self)
    }
}

/// An effect picture: its size and what it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The picture's width in pixels.
    pub width: u32,
    /// The picture's height in pixels.
    pub height: u32,
    /// What the picture shows.
    pub scene: Scene,
}

/// What kind of scene an encoded [`Picture`] holds, read from its header without decoding its
/// outlines or raster data ([`Picture::encoded_header`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SceneKind {
    /// A 3-D pie ([`Scene::Pie`]).
    Pie,
    /// A shape or picture outer shadow or glow ([`Scene::Shadow`]).
    Shadow,
    /// An inner shadow ([`Scene::InnerShadow`]).
    InnerShadow,
    /// A soft-edge raster picture ([`Scene::SoftEdge`]).
    SoftEdge,
    /// A shape gradient fill ([`Scene::Gradient`]).
    Gradient,
    /// A text reflection ([`Scene::Reflection`]).
    Reflection,
    /// A picture or shape surface reflection ([`Scene::SurfaceReflection`]).
    SurfaceReflection,
    /// A 3-D column chart ([`Scene::Columns`]).
    Columns,
    /// A 1-bit stencil ([`Scene::Stencil`]).
    Stencil,
    /// Explicit RGBA pixels ([`Scene::Pixels`]).
    Pixels,
}

/// What an effect picture shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scene {
    /// A 3-D pie.
    Pie(Pie),
    /// The shadow of a shape.
    Shadow(Shadow),
    /// An inner shadow of a shape or picture (`a:innerShdw`).
    InnerShadow(InnerShadow),
    /// A raster picture feathered around its edges (`a:softEdge`).
    SoftEdge(SoftEdge),
    /// A shape gradient fill (path gradient or translucent linear gradient).
    Gradient(Gradient),
    /// A vertically reflected shape or text run with linear opacity fade and optional blur.
    Reflection(Reflection),
    /// A vertically reflected picture or multi-color shape with linear opacity fade and optional
    /// blur.
    SurfaceReflection(SurfaceReflection),
    /// The columns of a 3-D column chart with the gridlines of its walls.
    Columns(ColumnChart),
    /// A picture of one color whose pixels are each inked or clear, such as a piece of a page
    /// border that Word draws as a small picture with a mask of one bit a pixel.
    Stencil(Stencil),
    /// A picture whose pixels the layout gives one by one, such as the cell of a pattern fill
    /// that Word draws as a small picture of two or three colors.
    Pixels(Pixels),
}

/// A picture whose pixels the layout gives one by one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pixels {
    /// Each pixel's red, green, blue and alpha, the colors straight (not multiplied by the
    /// alpha), row by row from the top left: as many as the picture's width times its height.
    pub rgba: Vec<[u8; 4]>,
}

impl Pixels {
    /// The picture whose pixels, row by row from the top left, are `rgba`.
    #[must_use]
    pub const fn new(rgba: Vec<[u8; 4]>) -> Self {
        Self { rgba }
    }

    /// The RGBA bytes of the picture of `width` × `height` pixels, or [`DrawError::Unfit`] when
    /// it holds another number of pixels.
    fn bytes(&self, (width, height): (u32, u32)) -> Result<Vec<u8>, DrawError> {
        let count = u64::from(width) * u64::from(height);
        if usize::try_from(count).ok() != Some(self.rgba.len()) {
            return Err(DrawError::Unfit);
        }
        Ok(self.rgba.iter().flatten().copied().collect())
    }
}

/// A picture of one color whose pixels are each inked or clear.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stencil {
    /// The color of every pixel: an inked pixel shows it, a clear one shows nothing.
    pub color: [u8; 3],
    /// Whether each pixel is inked, row by row from the top left: as many as the picture's
    /// width times its height.
    pub inked: Vec<bool>,
}

impl Stencil {
    /// A stencil of `color` whose pixels, row by row from the top left, are inked where
    /// `inked` holds `true`.
    #[must_use]
    pub const fn new(color: [u8; 3], inked: Vec<bool>) -> Self {
        Self { color, inked }
    }

    /// The RGBA pixels of the stencil in a picture of `width` × `height` pixels: the color, opaque
    /// where a pixel is inked and clear elsewhere.
    fn pixels(&self, (width, height): (u32, u32)) -> Result<Vec<u8>, DrawError> {
        let count = u64::from(width) * u64::from(height);
        if usize::try_from(count).ok() != Some(self.inked.len()) {
            return Err(DrawError::Unfit);
        }
        let [red, green, blue] = self.color;
        Ok(self
            .inked
            .iter()
            .flat_map(|&inked| [red, green, blue, if inked { 255 } else { 0 }])
            .collect())
    }
}

/// One colored vector layer of a [`SurfaceReflection`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColoredLayer {
    /// The outline in picture pixels, already vertically mirrored.
    pub outline: Outline,
    /// Its RGB color.
    pub color: [u8; 3],
    /// Its opacity as a share of `WHOLE`.
    pub opacity: Share,
}

/// The content reflected by a [`SurfaceReflection`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReflectionContent {
    /// A raster picture resampled vertically mirrored inside `(pad_x, pad_y, content_width,
    /// content_height)`.
    Picture {
        /// The encoded format of `data`.
        format: MaskFormat,
        /// The encoded raster image bytes.
        data: Vec<u8>,
        /// Crop fractions `[left, top, right, bottom]` in `WHOLE` units.
        crop: [i32; 4],
        /// Optional solid border drawn around the picture box.
        border: Option<SoftEdgeBorder>,
        /// Optional clip outline in picture pixels (already vertically mirrored).
        clip: Option<Outline>,
        /// Horizontal offset of the reflected content box from the picture's left edge.
        pad_x: PixelLength,
        /// Vertical offset of the reflected content box from the picture's top edge.
        pad_y: PixelLength,
        /// Width of the reflected content box in picture pixels.
        content_width: PixelLength,
        /// Height of the reflected content box in picture pixels.
        content_height: PixelLength,
    },
    /// Colored vector layers (fill and/or stroke), composited back-to-front.
    Layers(Vec<ColoredLayer>),
}

/// A vertically reflected DrawingML picture or shape (`a:reflection`) with a linear vertical
/// opacity fade and optional Gaussian blur.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceReflection {
    /// The reflected content (raster picture or colored vector layers).
    pub content: ReflectionContent,
    /// The standard deviation of the Gaussian blur in effect-picture pixels.
    pub blur: PixelLength,
    /// Start of the vertical opacity fade in effect-picture pixels (`stPos`).
    pub fade_start_y: PixelLength,
    /// End of the vertical opacity fade in effect-picture pixels (`endPos`).
    pub fade_end_y: PixelLength,
    /// Opacity at and above `fade_start_y`, at most one whole.
    pub start_opacity: Share,
    /// Opacity at and below `fade_end_y`, at most one whole.
    pub end_opacity: Share,
}

/// A vertically reflected shape or text run drawn as an effect picture: rasterizes `outlines`
/// with 8-sample antialiasing, clips coverage above `clip_y`, multiplies by a linear vertical
/// fade from `start_opacity` at `fade_start_y` to `end_opacity` at `fade_end_y`, blurs by a
/// Gaussian of standard deviation `blur`, and paints in `color`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reflection {
    /// The reflected outlines in effect-picture pixels.
    pub outlines: Vec<Outline>,
    /// The standard deviation of the Gaussian blur in effect-picture pixels.
    pub blur: PixelLength,
    /// The vertical clip edge in effect-picture pixels: coverage above `clip_y` is zeroed
    /// before blurring.
    pub clip_y: PixelLength,
    /// Start of the vertical opacity fade in effect-picture pixels.
    pub fade_start_y: PixelLength,
    /// End of the vertical opacity fade in effect-picture pixels.
    pub fade_end_y: PixelLength,
    /// Opacity at and above `fade_start_y` (below `clip_y`), at most one whole.
    pub start_opacity: Share,
    /// Opacity at and below `fade_end_y`, at most one whole.
    pub end_opacity: Share,
    /// The color: red, green, and blue.
    pub color: [u8; 3],
}

/// The spatial mapping of a [`Gradient`] effect picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientKind {
    /// Linear gradient from `start` to `end` in effect-picture pixels.
    Linear {
        /// Start of the gradient axis (`0%`).
        start: Place,
        /// End of the gradient axis (`100%`).
        end: Place,
    },
    /// Radial (circle or ellipse) gradient centered at `center` with semi-axes `rx` and `ry` in
    /// effect-picture pixels.
    Radial {
        /// Focus center (`0%`).
        center: Place,
        /// Horizontal semi-axis radius (`100%`).
        rx: PixelLength,
        /// Vertical semi-axis radius (`100%`).
        ry: PixelLength,
    },
    /// Rectangular Chebyshev gradient centered at `center` across `[left, top, right, bottom]` in
    /// effect-picture pixels.
    Rect {
        /// Focus center (`0%`).
        center: Place,
        /// Left edge of the gradient box (`100%`).
        left: PixelLength,
        /// Top edge of the gradient box (`100%`).
        top: PixelLength,
        /// Right edge of the gradient box (`100%`).
        right: PixelLength,
        /// Bottom edge of the gradient box (`100%`).
        bottom: PixelLength,
    },
    /// Shape-contour ray-to-boundary gradient centered at `center` toward the boundary of the
    /// shape's fill outline.
    Shape {
        /// Focus center (`0%`).
        center: Place,
    },
}

/// One RGBA color stop of a [`Gradient`] effect picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GradientStop {
    /// Position along the gradient axis in millionths (`0..=1_000_000`).
    pub place: u32,
    /// Straight RGBA color: red, green, blue, and alpha (`0..=255`).
    pub rgba: [u8; 4],
}

/// A gradient fill drawn as an effect picture: fills `outline` with 8-sample antialiased edges
/// using the gradient mapping `kind` and sorted RGBA `stops`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gradient {
    /// Closed fill outline in effect-picture pixels.
    pub outline: Outline,
    /// Spatial gradient mapping.
    pub kind: GradientKind,
    /// Sorted gradient stops (`place` in `0..=1_000_000`).
    pub stops: Vec<GradientStop>,
}

/// A solid outside border baked around a soft-edged picture before feathering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoftEdgeBorder {
    /// The width of the border on each side, in effect-picture pixels.
    pub width: PixelLength,
    /// The border color: red, green, and blue.
    pub color: [u8; 3],
}

/// A raster picture feathered around its edges (`a:softEdge`): resampled with its crop and
/// optional solid outside border onto the effect-picture grid, eroded by a Euclidean disk of
/// radius `erode`, blurred by a Gaussian of standard deviation `blur`, and multiplied onto the
/// picture's alpha channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoftEdge {
    /// The encoded source image format.
    pub format: MaskFormat,
    /// The encoded source image bytes.
    pub data: Vec<u8>,
    /// The crop `[left, top, right, bottom]` in thousandths of a percent (`100_000` is 100%).
    pub crop: [i32; 4],
    /// Optional solid outside border baked around the picture before feathering.
    pub border: Option<SoftEdgeBorder>,
    /// Optional closed clip outline in effect-picture pixels applied before erosion and blur.
    pub clip: Option<Outline>,
    /// Euclidean disk erosion radius in effect-picture pixels.
    pub erode: PixelLength,
    /// Standard deviation of the separable Gaussian blur in effect-picture pixels.
    pub blur: PixelLength,
}

/// A 3-D pie of radius 1 standing on its bottom face, seen in perspective from above at the
/// tilt by a camera aimed at the bottom face's center, which lands at the picture's middle. The
/// angle of view runs down the picture, and the camera stands as near as lets the whole pie fit
/// inside the picture less the margin on each side. Each slice shows its top in its color and
/// its outer wall and its cut faces in darker tones of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pie {
    /// How far the view looks down onto the pie from its side: none shows the pie's side
    /// alone, a quarter turn its top alone.
    pub tilt: Angle,
    /// The angle of view down the picture.
    pub angle_of_view: Angle,
    /// The pie's thickness as a share of its radius.
    pub thickness: Share,
    /// The room that the pie leaves at each side of the picture, as a share of the picture's
    /// width or height.
    pub margin: Share,
    /// The slices.
    pub slices: Vec<Slice>,
}

/// The columns of a 3-D column chart whose axes stand at right angles, seen in an oblique
/// projection: the front of the floor, of the walls and of each column lies flat in the
/// picture, and each unit of depth goes the sine of the turn to the right and the sine of the
/// tilt up. The floor and the walls have no fill; the gridlines lie on the back wall and on the
/// side wall at the left. The figure is the front, the floor's depth and the gridlines, with the
/// margin at each side and the room times the sine beyond the floor's depth at the right and at
/// the top. Its box, scaled to the largest size that fits the front with the figure's shape,
/// gives the picture's pixels; the figure is scaled to fill them across and down, each with its
/// own scale, with the floor's front left corner the margin from the picture's left and bottom
/// edges.
///
/// Lengths are in pixels before the scale, from the floor's front left corner: across to the
/// right, up, and in depth away from the viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColumnChart {
    /// How far the view looks down onto the floor.
    pub tilt: Angle,
    /// How far the view looks from the right onto the columns' sides.
    pub turn: Angle,
    /// The width of the floor's front edge.
    pub front_width: PixelLength,
    /// The height of the walls at the front, the value axis' span.
    pub front_height: PixelLength,
    /// The depth of the floor and the walls.
    pub floor_depth: PixelLength,
    /// The room at each side of the figure.
    pub margin: PixelLength,
    /// The room beyond the floor's depth, at the right and at the top, for a sine of one.
    pub room: PixelLength,
    /// The floor, left side wall, and back wall surfaces (`[floor, side_wall, back_wall]`).
    pub walls: [WallSurface; 3],
    /// The horizontal value gridlines on the left side wall and back wall.
    pub gridlines: Vec<WallLine>,
    /// The vertical value gridlines on the floor and back wall (for horizontal 3-D bars), where
    /// each [`WallLine::height`] holds the distance across the floor from the left edge.
    pub vertical_gridlines: Vec<WallLine>,
    /// The columns, in the order in which they are drawn, each over those before it.
    pub columns: Vec<Column>,
}

/// The fill and border stroke of a 3-D chart wall or floor (`c:floor`, `c:sideWall`, `c:backWall`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WallSurface {
    /// The wall's fill, which the figure lights as the face that the wall faces like: the back
    /// wall as a box's front, the side wall as its right side and the floor as its top; or
    /// `None` for no fill.
    pub fill: Option<[u8; 3]>,
    /// The border stroke `(width, color)`, or `None` for no border.
    pub border: Option<(PixelLength, [u8; 3])>,
}

impl WallSurface {
    /// A wall surface with optional `fill` and optional `(width, color)` `border`.
    #[must_use]
    pub const fn new(fill: Option<[u8; 3]>, border: Option<(PixelLength, [u8; 3])>) -> Self {
        Self { fill, border }
    }
}

impl ColumnChart {
    /// A chart seen at `tilt` and `turn`, whose front is `front` wide and high, whose floor is
    /// `floor_depth` deep, and whose figure has `margin` at each side and `room` beyond the
    /// floor's depth, without wall fills, gridlines, or columns.
    #[must_use]
    pub const fn new(
        (tilt, turn): (Angle, Angle),
        front: (PixelLength, PixelLength),
        floor_depth: PixelLength,
        (margin, room): (PixelLength, PixelLength),
    ) -> Self {
        Self {
            tilt,
            turn,
            front_width: front.0,
            front_height: front.1,
            floor_depth,
            margin,
            room,
            walls: [WallSurface::new(None, None); 3],
            gridlines: Vec::new(),
            vertical_gridlines: Vec::new(),
            columns: Vec::new(),
        }
    }

    /// The box of the figure with its margins, scaled to the largest size that fits the front:
    /// its width and height as shares of the front's width and height. `None` when the front
    /// has no width or height.
    #[must_use]
    pub fn box_shares(&self) -> Option<(Share, Share)> {
        columns::box_shares_in(self, (self.front_width, self.front_height))
    }

    /// The box of the figure with its margins, scaled to the largest size that fits inside
    /// `bounds` (`(width, height)`): its width and height as shares of `bounds`. `None` when
    /// the front or `bounds` has no width or height.
    #[must_use]
    pub fn box_shares_in(&self, bounds: (PixelLength, PixelLength)) -> Option<(Share, Share)> {
        columns::box_shares_in(self, bounds)
    }
}

/// A gridline on the walls of a [`ColumnChart`]: along the side wall from the front to the
/// back and along the back wall from the left to the right, with square ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WallLine {
    /// The height above the floor.
    pub height: PixelLength,
    /// The width.
    pub width: PixelLength,
    /// The color: red, green and blue.
    pub color: [u8; 3],
}

impl WallLine {
    /// A gridline at `height`, `width` wide, in `color`.
    #[must_use]
    pub const fn new(height: PixelLength, width: PixelLength, color: [u8; 3]) -> Self {
        Self {
            height,
            width,
            color,
        }
    }
}

/// A column of a [`ColumnChart`]: a box standing on the floor, or a round or pointed shape in
/// that box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Column {
    /// The left edge of its front, from the floor's left edge.
    pub left: PixelLength,
    /// The right edge of its front, from the floor's left edge.
    pub right: PixelLength,
    /// The height of its base above the floor (`PixelLength::ZERO` for floor-standing columns).
    pub bottom: PixelLength,
    /// Its height above `bottom`.
    pub height: PixelLength,
    /// The depth of its front, from the floor's front edge.
    pub front: PixelLength,
    /// The depth of its back, from the floor's front edge.
    pub back: PixelLength,
    /// Its fill, which the figure lights: each face of a box by its direction, and the surface
    /// of another shape by its direction at each point.
    pub fill: [u8; 3],
    /// Its shape in its box.
    pub shape: ColumnShape,
}

impl Column {
    /// A box column from `left` to `right` across, `height` high from the floor, from the depth
    /// `front` to `back`, of the fill `fill`.
    #[must_use]
    pub const fn new(
        (left, right): (PixelLength, PixelLength),
        height: PixelLength,
        (front, back): (PixelLength, PixelLength),
        fill: [u8; 3],
    ) -> Self {
        Self {
            left,
            right,
            bottom: PixelLength::ZERO,
            height,
            front,
            back,
            fill,
            shape: ColumnShape::Box,
        }
    }

    /// Returns this column with its base raised to `bottom` above the floor.
    #[must_use]
    pub const fn with_bottom(mut self, bottom: PixelLength) -> Self {
        self.bottom = bottom;
        self
    }

    /// Returns this column in the shape `shape`.
    #[must_use]
    pub const fn with_shape(mut self, shape: ColumnShape) -> Self {
        self.shape = shape;
        self
    }
}

/// The shape of a [`Column`] in its box (`c:shape`). A round or pointed shape stands in the
/// box's footprint: its base is the ellipse inscribed in the footprint or, for a pyramid, the
/// footprint itself, and its apex stands over the footprint's middle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColumnShape {
    /// The box, its front, top and right side each in the light of its direction.
    #[default]
    Box,
    /// The elliptic cylinder on the base ellipse, as high as the box.
    Cylinder,
    /// The cone on the base ellipse whose apex stands `apex` above the base, cut flat at the
    /// box's height when the apex stands higher.
    Cone {
        /// The height of the apex above the base.
        apex: PixelLength,
    },
    /// The pyramid on the footprint whose apex stands `apex` above the base, cut flat at the
    /// box's height when the apex stands higher.
    Pyramid {
        /// The height of the apex above the base.
        apex: PixelLength,
    },
}

/// Where a point of a picture's scene lands in the picture: its shares of the picture's width
/// and height, from the picture's top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PicturePoint {
    /// The share of the picture's width from its left edge.
    pub across: Share,
    /// The share of the picture's height from its top edge.
    pub down: Share,
}

/// A linear gradient mapped across a 3-D pie [`Slice`] in its 2-D planar coordinates relative to
/// the slice apex (`x` right, `y` down), with axis endpoints in 100,000ths of the slice radius.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceGradient {
    /// Start of the linear gradient axis `(x, y)` in 100,000ths of the slice radius.
    pub start: [i32; 2],
    /// End of the linear gradient axis `(x, y)` in 100,000ths of the slice radius.
    pub end: [i32; 2],
    /// Sorted gradient stops along the axis (`place` in `0..=1_000_000`).
    pub stops: Vec<GradientStop>,
}

impl SliceGradient {
    /// A linear gradient across a 3-D pie slice from `start` to `end` through `stops`.
    #[must_use]
    pub const fn new(start: [i32; 2], end: [i32; 2], stops: Vec<GradientStop>) -> Self {
        Self { start, end, stops }
    }
}

/// One slice of a pie: where it starts, how wide it is and its color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slice {
    /// Where the slice starts, clockwise from the pie's right, seen from above.
    pub start: Angle,
    /// How wide the slice is, clockwise.
    pub swing: Angle,
    /// The color of its top: red, green and blue.
    pub color: [u8; 3],
    /// How far the slice is pulled out along its bisector, as a percentage of its radius
    /// (`c:explosion`); `0` for an unexploded slice.
    pub explosion: u32,
    /// Optional flat-colored edge outline `(width, color)` in picture pixels, or `None` for none.
    pub outline: Option<(PixelLength, [u8; 3])>,
    /// Optional linear gradient over the slice's 2-D planar coordinates, replacing `color` when
    /// present.
    pub gradient: Option<SliceGradient>,
}

/// The shadow of a shape or a picture: the places that any of its outlines or its picture mask
/// covers, blurred by a Gaussian and painted in one color. Each pixel takes 8 samples, and a
/// pixel's alpha before the blur is the mean cover across its samples. Every pixel has the color,
/// and its alpha is the opacity times the blurred cover, rounded to the nearest level, a half up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shadow {
    /// The outlines of the shape in the picture, such as its fill and its line.
    pub outlines: Vec<Outline>,
    /// An optional raster picture whose alpha channel casts a shadow alongside the outlines.
    pub mask: Option<PictureMask>,
    /// The standard deviation of the Gaussian blur, which reaches three times as far; none for
    /// a sharp shadow.
    pub blur: PixelLength,
    /// The Euclidean disk dilation radius applied to the rasterized cover mask before the
    /// Gaussian blur; [`PixelLength::ZERO`] for an undilated shadow.
    pub dilate: PixelLength,
    /// The color: red, green and blue.
    pub color: [u8; 3],
    /// The opacity where the outlines or mask cover all of a pixel's samples, at most one whole.
    pub opacity: Share,
}

/// An inner shadow of a shape or picture (`a:innerShdw`): rasterizes the inverted shifted
/// `outlines`, blurs with a Gaussian of standard deviation `blur`, clips to the unshifted
/// `outlines`, and paints in `color` at `opacity`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InnerShadow {
    /// The unshifted interior outlines in effect-picture pixels.
    pub outlines: Vec<Outline>,
    /// The shadow offset `(dx, dy)` in effect-picture pixels: the interior cutout shifts by
    /// `(-dx, -dy)` so the shadow enters from the `(+dx, +dy)` edges.
    pub offset: Place,
    /// The standard deviation of the Gaussian blur in effect-picture pixels;
    /// [`PixelLength::ZERO`] for a sharp inner shadow.
    pub blur: PixelLength,
    /// The color: red, green, and blue.
    pub color: [u8; 3],
    /// The opacity at full shadow cover, at most one whole.
    pub opacity: Share,
}

impl InnerShadow {
    /// An inner shadow of `outlines`, shifted by `offset`, blurred by `blur`, painted in `color`
    /// at `opacity`.
    #[must_use]
    pub const fn new(
        outlines: Vec<Outline>,
        offset: Place,
        blur: PixelLength,
        color: [u8; 3],
        opacity: Share,
    ) -> Self {
        Self {
            outlines,
            offset,
            blur,
            color,
            opacity,
        }
    }
}

/// The format of a raster file carried by a [`PictureMask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskFormat {
    /// A PNG file.
    Png,
    /// A JPEG file.
    Jpeg,
    /// A GIF file.
    Gif,
    /// A BMP file.
    Bmp,
    /// A TIFF file.
    Tiff,
}

/// Where the alpha of a [`PictureMask`] comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaskSource {
    /// Every pixel inside the picture's bounds is opaque before the picture's opacity multiplier.
    Opaque,
    /// The alpha channel of an encoded raster file, decoded when the effect picture draws.
    Image {
        /// The file's format.
        format: MaskFormat,
        /// The encoded file bytes.
        data: Vec<u8>,
    },
}

/// A raster picture whose alpha channel casts a shadow: its source, its own opacity multiplier,
/// the affine frame of the whole uncropped picture in the shadow picture's pixels (`origin` is
/// the top-left corner, `across` is the top-right corner, `down` is the bottom-left corner), and
/// the visible crop bounds `[left, top, right, bottom]` as shares of the whole picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureMask {
    /// Whether the picture is opaque inside its bounds or carries an encoded raster file.
    pub source: MaskSource,
    /// The picture's own opacity multiplier, at most one whole.
    pub opacity: Share,
    /// Where the whole picture's top-left corner `(0, 0)` lands in the shadow picture.
    pub origin: Place,
    /// Where the whole picture's top-right corner `(1, 0)` lands in the shadow picture.
    pub across: Place,
    /// Where the whole picture's bottom-left corner `(0, 1)` lands in the shadow picture.
    pub down: Place,
    /// The visible slice `[left, top, right, bottom]` in shares of the whole picture, each in
    /// `0..=100_000`.
    pub clip: [Share; 4],
}

/// The decoded 8-bit alpha channel of a raster picture, row by row from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlphaChannel {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// One alpha byte per pixel (`width * height` bytes).
    pub alphas: Vec<u8>,
}

/// The contours of one filled part of a shape, such as its fill or the ring of its line, and
/// the rule that decides which places they enclose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    /// The contours, piece by piece. Each contour is closed, also without [`Segment::Close`].
    pub segments: Vec<Segment>,
    /// The rule that decides which places the contours enclose.
    pub rule: FillRule,
    /// The width of a round-join stroke along the contours that joins the fill; [`PixelLength::ZERO`]
    /// for a filled outline alone.
    pub stroke: PixelLength,
}

/// The rule that decides which places the contours of an [`Outline`] enclose, as PDF and SVG
/// define them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    /// The places around which the contours wind a number of times other than zero.
    NonZero,
    /// The places that an odd number of contours surround.
    EvenOdd,
}

/// One piece of a contour. A line or a curve starts where the piece before it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// Starts a new contour at a place.
    MoveTo(Place),
    /// A straight line to a place.
    LineTo(Place),
    /// A quadratic Bézier curve through a control place to an end place.
    QuadTo(Place, Place),
    /// A cubic Bézier curve through two control places to an end place.
    CubicTo(Place, Place, Place),
    /// A straight line back to the start of the contour, which ends it.
    Close,
}

/// A place in a picture, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The distance from the left edge.
    pub x: PixelLength,
    /// The distance from the top edge.
    pub y: PixelLength,
}

impl Picture {
    /// The bytes of the picture, which [`draw`] reads.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        bytes::write(self)
    }

    /// Reads `(width, height, kind)` from bytes written by [`Self::encode`] without decoding the
    /// scene body, or `None` when the header is missing or malformed.
    #[must_use]
    pub fn encoded_header(data: &[u8]) -> Option<(u32, u32, SceneKind)> {
        bytes::read_header(data)
    }

    /// Where the point of a pie's top face at `reach` of its radius from its center, in the
    /// direction `angle` clockwise from the pie's right seen from above, lands in the picture.
    /// `None` for a scene that is not a pie, a pie that fits the picture from no view, or a
    /// point outside the picture.
    #[must_use]
    pub fn top_point(&self, angle: Angle, reach: Share) -> Option<PicturePoint> {
        self.slice_top_point(angle, reach, 0)
    }

    /// Like [`Self::top_point`], for a slice pulled out by `explosion` percent of its radius along
    /// `angle`.
    #[must_use]
    pub fn slice_top_point(
        &self,
        angle: Angle,
        reach: Share,
        explosion: u32,
    ) -> Option<PicturePoint> {
        match &self.scene {
            Scene::Pie(pie) => {
                pie::top_point((self.width, self.height), pie, angle, reach, explosion)
            }
            Scene::Shadow(_)
            | Scene::InnerShadow(_)
            | Scene::SoftEdge(_)
            | Scene::Gradient(_)
            | Scene::Reflection(_)
            | Scene::SurfaceReflection(_)
            | Scene::Columns(_)
            | Scene::Stencil(_)
            | Scene::Pixels(_) => None,
        }
    }

    /// Where the outer silhouette rim of a slice pulled out by `explosion` percent of its radius
    /// along `angle` lands in the picture (bottom rim on the front half, top rim on the back half).
    #[must_use]
    pub fn slice_rim_point(&self, angle: Angle, explosion: u32) -> Option<PicturePoint> {
        match &self.scene {
            Scene::Pie(pie) => pie::rim_point((self.width, self.height), pie, angle, explosion),
            Scene::Shadow(_)
            | Scene::InnerShadow(_)
            | Scene::SoftEdge(_)
            | Scene::Gradient(_)
            | Scene::Reflection(_)
            | Scene::SurfaceReflection(_)
            | Scene::Columns(_)
            | Scene::Stencil(_)
            | Scene::Pixels(_) => None,
        }
    }

    /// Where the point of a column chart's front, `across` from the floor's front left corner
    /// and `up` from the floor, lands in the picture. `None` for a scene that is not a column
    /// chart, a chart without a front, or a point outside the picture.
    #[must_use]
    pub fn front_point(&self, across: PixelLength, up: PixelLength) -> Option<PicturePoint> {
        match &self.scene {
            Scene::Columns(chart) => {
                columns::front_point((self.width, self.height), chart, (across, up))
            }
            Scene::Pie(_)
            | Scene::Shadow(_)
            | Scene::InnerShadow(_)
            | Scene::SoftEdge(_)
            | Scene::Gradient(_)
            | Scene::Reflection(_)
            | Scene::SurfaceReflection(_)
            | Scene::Stencil(_)
            | Scene::Pixels(_) => None,
        }
    }
}

/// The pixels of a drawn picture: straight RGBA with 8 bits a channel, row by row from the
/// top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The pixels, 4 bytes each.
    pub pixels: Vec<u8>,
}

/// Why a picture does not draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawError {
    /// The bytes are not those of a picture.
    Unreadable,
    /// The picture's pixels need more bytes than the limit, or its shape more pieces.
    Limit,
    /// The picture has no pixels, its scene fits it from no view, or its blur is too wide.
    Unfit,
}

impl std::fmt::Display for DrawError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "the bytes are not those of an effect picture",
            Self::Limit => "the picture's pixels need more bytes than the limit",
            Self::Unfit => "the picture has no pixels, or its scene does not fit it",
        })
    }
}

impl std::error::Error for DrawError {}

/// Draws the picture of `data`, the bytes of [`Picture::encode`], into its pixels, when they
/// need at most `max_bytes`.
///
/// # Errors
///
/// [`DrawError::Unreadable`] for bytes that are not a picture, [`DrawError::Limit`] for a
/// picture whose pixels need more than `max_bytes` or a shadow whose outlines make more than
/// 65,536 straight pieces, and [`DrawError::Unfit`] for a picture without pixels, whose scene
/// does not fit it, a shadow whose blur is wider than 4,096 pixels, or a shadow whose picture
/// mask requires an image decoder (use [`draw_with`] for those).
pub fn draw(data: &[u8], max_bytes: u64) -> Result<Rgba, DrawError> {
    draw_with(data, max_bytes, |_, _, _| Err(DrawError::Unfit))
}

/// Like [`draw`], calling `decode_alpha` to decode the alpha channel of a shadow's encoded
/// picture mask (`MaskSource::Image`), passing the remaining byte budget.
///
/// # Errors
///
/// As [`draw`], plus any [`DrawError`] returned by `decode_alpha`, and [`DrawError::Unfit`] for
/// a [`Scene::SoftEdge`] picture (use [`draw_with_rgba`] for those).
pub fn draw_with<F>(data: &[u8], max_bytes: u64, decode_alpha: F) -> Result<Rgba, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<AlphaChannel, DrawError>,
{
    let picture = bytes::read(data).ok_or(DrawError::Unreadable)?;
    let (width, height, remaining) = checked_size(&picture, max_bytes)?;
    let pixels = match &picture.scene {
        Scene::Pie(pie) => pie::draw((width, height), pie).ok_or(DrawError::Unfit)?,
        Scene::Shadow(shadow) => shadow::draw((width, height), shadow, remaining, decode_alpha)?,
        Scene::InnerShadow(inner) => shadow::draw_inner((width, height), inner, max_bytes)?,
        Scene::SoftEdge(_) => return Err(DrawError::Unfit),
        Scene::Gradient(gradient) => gradient::draw((width, height), gradient)?,
        Scene::Reflection(reflection) => reflection::draw((width, height), reflection)?,
        Scene::SurfaceReflection(sr) => {
            reflection::draw_surface((width, height), sr, remaining, |_, _, _| {
                Err(DrawError::Unfit)
            })?
        }
        Scene::Columns(chart) => {
            let triangles = columns::triangles((width, height), chart).ok_or(DrawError::Unfit)?;
            samples::draw((width, height), &triangles)
        }
        Scene::Stencil(stencil) => stencil.pixels((width, height))?,
        Scene::Pixels(given) => given.bytes((width, height))?,
    };
    Ok(Rgba {
        width,
        height,
        pixels,
    })
}

/// Like [`draw`], calling `decode_rgba` to decode an encoded raster image for a shadow's picture
/// mask, a [`Scene::SoftEdge`] picture, or a [`Scene::SurfaceReflection`] picture, passing the
/// remaining byte budget.
///
/// # Errors
///
/// As [`draw`], plus any [`DrawError`] returned by `decode_rgba`.
pub fn draw_with_rgba<F>(data: &[u8], max_bytes: u64, decode_rgba: F) -> Result<Rgba, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<Rgba, DrawError>,
{
    let picture = bytes::read(data).ok_or(DrawError::Unreadable)?;
    let (width, height, remaining) = checked_size(&picture, max_bytes)?;
    let pixels = match &picture.scene {
        Scene::Pie(pie) => pie::draw((width, height), pie).ok_or(DrawError::Unfit)?,
        Scene::Shadow(shadow) => {
            shadow::draw((width, height), shadow, remaining, |fmt, b, lim| {
                let rgba = decode_rgba(fmt, b, lim)?;
                let alphas = rgba
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[3])
                    .collect();
                Ok(AlphaChannel {
                    width: rgba.width,
                    height: rgba.height,
                    alphas,
                })
            })?
        }
        Scene::InnerShadow(inner) => shadow::draw_inner((width, height), inner, max_bytes)?,
        Scene::SoftEdge(soft_edge) => {
            soft_edge::draw((width, height), soft_edge, remaining, decode_rgba)?
        }
        Scene::Gradient(gradient) => gradient::draw((width, height), gradient)?,
        Scene::Reflection(reflection) => reflection::draw((width, height), reflection)?,
        Scene::SurfaceReflection(sr) => {
            reflection::draw_surface((width, height), sr, remaining, decode_rgba)?
        }
        Scene::Columns(chart) => {
            let triangles = columns::triangles((width, height), chart).ok_or(DrawError::Unfit)?;
            samples::draw((width, height), &triangles)
        }
        Scene::Stencil(stencil) => stencil.pixels((width, height))?,
        Scene::Pixels(given) => given.bytes((width, height))?,
    };
    Ok(Rgba {
        width,
        height,
        pixels,
    })
}

/// Validates a picture's dimensions against `max_bytes` and returns `(width, height, remaining)`.
fn checked_size(picture: &Picture, max_bytes: u64) -> Result<(u32, u32, u64), DrawError> {
    let (width, height) = (picture.width, picture.height);
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(DrawError::Unfit);
    }
    let output_bytes = pixels.saturating_mul(samples::RGBA);
    if output_bytes > max_bytes {
        return Err(DrawError::Limit);
    }
    Ok((width, height, max_bytes.saturating_sub(output_bytes)))
}

#[cfg(test)]
mod tests;
