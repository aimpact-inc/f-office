//! Display list.
//!
//! A display list is a sequence of pages, and each page holds positioned glyph runs, filled
//! rectangles, filled paths, paths filled with gradients and images in integer units. It is
//! the only contract between layout and output: the format crates write display lists, and the
//! output crates read them without knowing the format.
//!
//! Positions are measured from the top left corner of the page, with y growing downwards. A
//! glyph's position is the point where its baseline starts.
//!
//! A group holds the items that a picture draws in its own space, such as the records of a
//! metafile. Output draws them in their place, and a target's PDF writer leaves them where the
//! layout puts them.
//!
//! [`Page::painted`] gives the items that paint, in painting order, with a group's items in its
//! place ([`Painted`]), and an output implements [`PageSink`], whose calls [`Page::replay`] makes
//! for them.
//!
//! An image keeps the encoded bytes of its file, and output decodes them when it draws the
//! image. The bytes are shared, so the pages and items that show the same image hold one copy
//! of them. The picture decode, the function `decode` that both outputs call, and its first
//! step `decode_file`, which the writer of pictures again calls too, lie behind the feature
//! `decode`, which only the output stage turns on: a format crate needs no decoder. The JPEG
//! files of four components and the CMYK profiles used by decode tests lie behind the feature `files`.

#![deny(clippy::float_arithmetic)]

use std::num::NonZeroU32;
use std::ops::Range;
use std::sync::Arc;

use f_office_fonts::FontId;
use f_office_units::binary::Binary32;
use f_office_units::{Edges, Length, div_round, div_round_i128};

mod color_effect;
#[cfg(feature = "development")]
mod content_hash;
#[cfg(feature = "decode")]
mod decode;
#[cfg(feature = "files")]
pub mod files;
pub mod image_header;
mod image_store;
mod page_sides;
mod page_sizes;
pub mod paper_forms;
mod sink;
pub mod stroke;
#[cfg(feature = "testing")]
pub mod testing;
mod text_runs;

pub use color_effect::{ColorEffect, ImageColor};
#[cfg(feature = "development")]
pub use content_hash::{ContentHasher, image_format_tag};
pub use image_store::{
    DEFAULT_IMAGE_BYTES_CACHE, ImageData, ImageId, ImageKey, ImageLoader, ImageRef, LruBytesCache,
    next_store_id,
};

#[cfg(feature = "decode")]
pub use decode::{converts_inks, decode, decode_file, decode_file_with_inks, without_profile};
pub use page_sides::PageSides;
pub use page_sizes::{GivenSize, PageSizes};
pub use sink::{PageSink, Painted};
pub use text_runs::{RunGlyph, TextRun, text_runs};

/// The pages of one rendered document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayList {
    /// The pages in order.
    pages: Vec<Page>,
}

/// One page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Page width.
    width: Length,
    /// Page height.
    height: Length,
    /// The orientation that the page's section sets, which a writer's page offsets read
    /// ([`WriterOffset::on_page`]).
    orientation: Orientation,
    /// Items in painting order: a later item paints over an earlier one.
    items: Vec<Item>,
}

/// The orientation that a page's section sets for the paper, whatever the page's sides: in
/// DOCX, `w:pgSz/@w:orient` (ECMA-376 Part 1, 17.6.13), portrait when it is missing. A writer
/// whose page offset follows the page's paper form gives a page in a portrait section no rotated
/// form ([`paper_forms::ClassRule`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    /// Portrait (`portrait`), and the orientation of a section that sets none.
    #[default]
    Portrait,
    /// Landscape (`landscape`).
    Landscape,
}

impl DisplayList {
    /// A display list of `pages`, in order. For the format crates, which build display lists;
    /// it carries no promise.
    #[must_use]
    pub const fn new(pages: Vec<Page>) -> Self {
        Self { pages }
    }

    /// The pages in order.
    #[must_use]
    pub const fn pages(&self) -> &[Page] {
        self.pages.as_slice()
    }

    /// The pages in order, out of the list. For the format crates, which build display lists;
    /// it carries no promise.
    #[must_use]
    pub fn into_pages(self) -> Vec<Page> {
        self.pages
    }
}

impl Page {
    /// A page `width` by `height`, in a section of `orientation`, that paints `items` in order:
    /// a later item paints over an earlier one. For the format crates, which build pages; it
    /// carries no promise.
    #[must_use]
    pub const fn new(
        width: Length,
        height: Length,
        orientation: Orientation,
        items: Vec<Item>,
    ) -> Self {
        Self {
            width,
            height,
            orientation,
            items,
        }
    }

    /// The orientation that the page's section sets.
    #[must_use]
    pub const fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// The page's width.
    #[must_use]
    pub const fn width(&self) -> Length {
        self.width
    }

    /// The page's height.
    #[must_use]
    pub const fn height(&self) -> Length {
        self.height
    }

    /// The items in painting order: a later item paints over an earlier one.
    #[must_use]
    pub const fn items(&self) -> &[Item] {
        self.items.as_slice()
    }

    /// The same page with the items that `change` makes of its items, such as the items of a
    /// header put behind them. Every other property of the page stays, so a change of the
    /// items names none of them. For the format crates, which build pages; it carries no
    /// promise.
    #[must_use]
    pub fn map_items(self, change: impl FnOnce(Vec<Item>) -> Vec<Item>) -> Self {
        Self {
            items: change(self.items),
            ..self
        }
    }
}

/// One thing to paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// Glyphs from one font at one size and color.
    Glyphs(GlyphRun),
    /// A filled rectangle, such as an underline, a highlight or shading.
    Rect(Rect),
    /// A filled path, such as a shape or a border.
    Path(PathItem),
    /// A path filled with an axial or a radial gradient, such as a bar of a chart.
    Gradient(GradientItem),
    /// A path filled with copies of a picture laid edge to edge, such as a pattern fill.
    Tiling(TilingItem),
    /// An image scaled to fill a rectangle, such as a picture.
    Image(ImageItem),
    /// Items in painting order, such as the records of a metafile that a picture draws in its
    /// own space or the text of a text box, with the outline
    /// outside which they show nothing and the opacity at which they lie over what is under
    /// them. A target's PDF writer leaves a picture's own items where
    /// the layout puts them, and places the page's as the page's ([`Writer::finish`],
    /// [`GroupPlaces`]).
    Group(Group),
}

/// The items of an [`Item::Group`], in painting order, the outline outside which they
/// show nothing, and the opacity at which they lie over what is under them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The items, in painting order.
    pub items: Vec<Item>,
    /// The outline outside which the items show nothing, or `None` when they show everywhere.
    /// A clip without area shows nothing.
    pub clip: Option<GroupClip>,
    /// Whose items the group holds, which says whether the writer places them.
    pub places: GroupPlaces,
    /// The opacity of the group: its items paint one over another as one picture of their own,
    /// which then lies over what is under the group at this opacity, as a PDF's transparency
    /// group of a constant alpha does. [`Opacity::FULL`] paints the items over what is under
    /// them as they are, and an opacity of none shows nothing.
    pub opacity: Opacity,
}

/// Whose items a group holds, which says whether a target's PDF writer places them
/// ([`Writer::finish`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupPlaces {
    /// A picture's own items, such as the records of a metafile, which the writer writes
    /// inside the picture: the writer leaves them where
    /// the layout puts them.
    #[default]
    Own,
    /// The page's items under a clip, such as the text of a text box: the writer places them
    /// as it places the page's, and stretches the clip's outline as it stretches a path.
    Page,
    /// A table cell's items under the cell's clip: the writer places them, and stretches the
    /// clip's outline, as for [`Self::Page`], and it also moves the clip's points by its
    /// offsets as it moves a filled rectangle's edges, so that the clip stays on the cell's
    /// lines and its text.
    Cell,
    /// The page's items whose every point the writer places, such as the pictures of an art
    /// border: as for [`Self::Page`], and it also moves the points of the group's clip and of
    /// the paths that the group holds, and the edges of its upright pictures, by its offsets, as
    /// it moves a filled rectangle's edges, and writes them with its digits, without holding
    /// them on steps.
    Points,
    /// Filled rectangles that the writer fills and strokes with an outline `width` wide, such
    /// as the rectangles of an art border's pictures: the writer places each edge at its own
    /// place, also between two device dots, by the page entry of its offset, holds the edges on
    /// steps as it holds a filled rectangle's, and then draws each rectangle as a PDF fills and
    /// strokes it: the rectangle, and after it the filled outline of its stroke, from half the
    /// width outside its edges, with round corners, to half the width inside them. The group
    /// holds filled rectangles only.
    Stroked {
        /// The width of the outline around each rectangle.
        width: Length,
    },
    /// The dashes of one straight line of a dash style, such as a dotted border: filled
    /// rectangles laid along the line from where its pattern starts and on past its end, under
    /// the clip of the line's box, which cuts them at the line's ends ([`Group::of_dashes`]).
    /// The writer places them after the page's other items, as its setting [`DashedLines`]
    /// says ([`Writer::with_dashed_lines`]), cuts them at the line's placed box and leaves the
    /// clip out. The group holds filled rectangles only.
    Dashes {
        /// Whether the line runs across the page, else down it.
        across: bool,
    },
}

impl Group {
    /// A group of a picture's own `items` that shows them everywhere.
    #[must_use]
    pub fn new(items: Vec<Item>) -> Self {
        Self::at_opacity(items, Opacity::FULL)
    }

    /// A group of a picture's own `items` that shows them everywhere, lying over what is under
    /// it at `opacity` ([`Group::opacity`]).
    #[must_use]
    pub fn at_opacity(items: Vec<Item>, opacity: Opacity) -> Self {
        Self {
            items,
            clip: None,
            places: GroupPlaces::Own,
            opacity,
        }
    }

    /// A group of the page's `items` that `clip` cuts, which the writer places as the page's.
    #[must_use]
    pub fn of_page(items: Vec<Item>, clip: GroupClip) -> Self {
        Self {
            items,
            clip: Some(clip),
            places: GroupPlaces::Page,
            opacity: Opacity::FULL,
        }
    }

    /// A group of a table cell's `items` that the cell's `clip` cuts, which the writer places
    /// as the page's, with the clip ([`GroupPlaces::Cell`]).
    #[must_use]
    pub fn of_cell(items: Vec<Item>, clip: GroupClip) -> Self {
        Self {
            items,
            clip: Some(clip),
            places: GroupPlaces::Cell,
            opacity: Opacity::FULL,
        }
    }

    /// A group of the dashes `items` of one straight line whose box is `[x, y, width, height]`,
    /// which runs across the page when `across`, else down it ([`GroupPlaces::Dashes`]): the
    /// box's clip cuts the dashes at the line's ends.
    #[must_use]
    pub fn of_dashes(items: Vec<Item>, [x, y, width, height]: [Length; 4], across: bool) -> Self {
        Self {
            items,
            clip: Some(GroupClip::rect(x, y, width, height)),
            places: GroupPlaces::Dashes { across },
            opacity: Opacity::FULL,
        }
    }

    /// The items that the writer places as the page's: those of a group of the page's items,
    /// and none of a picture's own, nor the dashes of a line, which the writer places in a step
    /// of their own ([`GroupPlaces::Dashes`]).
    fn placed_items(&mut self) -> &mut [Item] {
        match self.places {
            GroupPlaces::Page
            | GroupPlaces::Cell
            | GroupPlaces::Points
            | GroupPlaces::Stroked { .. } => &mut self.items,
            GroupPlaces::Own | GroupPlaces::Dashes { .. } => &mut [],
        }
    }

    /// The points of the group's clip and of the paths that it holds, not those of the groups
    /// in it.
    fn points_mut(&mut self) -> impl Iterator<Item = &mut Point> {
        let clip = self.clip.iter_mut().flat_map(|clip| &mut clip.commands);
        let items = self.items.iter_mut().flat_map(|item| -> Vec<&mut Point> {
            match item {
                Item::Path(PathItem { commands, .. })
                | Item::Tiling(TilingItem { commands, .. }) => commands
                    .iter_mut()
                    .flat_map(PathCommand::points_mut)
                    .collect(),
                Item::Gradient(GradientItem {
                    commands,
                    start,
                    end,
                    ..
                }) => commands
                    .iter_mut()
                    .flat_map(PathCommand::points_mut)
                    .chain([start, end])
                    .collect(),
                _ => Vec::new(),
            }
        });
        clip.flat_map(PathCommand::points_mut).chain(items)
    }

    /// Whether the group shows nothing, because its clip has no area or its opacity is none.
    #[must_use]
    pub fn shows_nothing(&self) -> bool {
        self.opacity.share() == 0 || self.clip.as_ref().is_some_and(|clip| !clip.has_area())
    }
}

/// The outline outside which the items of a group show nothing: a path, whose outlines close
/// as a fill closes them, and the rule that decides which points lie inside it, as a clip path
/// of a PDF has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupClip {
    /// The outlines of the clip.
    pub commands: Vec<PathCommand>,
    /// The rule that decides which points lie inside the outlines.
    pub fill_rule: FillRule,
}

impl GroupClip {
    /// The clip of the rectangle whose top left corner is at `x` and `y`, with `width` and
    /// `height`.
    #[must_use]
    pub fn rect(x: Length, y: Length, width: Length, height: Length) -> Self {
        let corner = |x, y| PathCommand::LineTo(Point { x, y });
        Self {
            commands: vec![
                PathCommand::MoveTo(Point { x, y }),
                corner(x + width, y),
                corner(x + width, y + height),
                corner(x, y + height),
                PathCommand::Close,
            ],
            fill_rule: FillRule::NonZero,
        }
    }

    /// The box around the clip's points, control points too, or `None` for a clip without
    /// points. For the clip of a rectangle ([`Self::rect`]) it is the rectangle.
    #[must_use]
    pub fn bounds(&self) -> Option<Edges<Length>> {
        let mut points = self.commands.iter().flat_map(PathCommand::points);
        let first = points.next()?;
        let start = Edges {
            left: first.x,
            top: first.y,
            right: first.x,
            bottom: first.y,
        };
        Some(points.fold(start, |edges, point| Edges {
            left: edges.left.min(point.x),
            top: edges.top.min(point.y),
            right: edges.right.max(point.x),
            bottom: edges.bottom.max(point.y),
        }))
    }

    /// The rectangle of the clip, as its top left and bottom right corners, when its outline is
    /// one figure of four corners, closed or not, after [`fill_commands`] drops zero-length
    /// lines, whose sides are level and upright in turn: each side ends within [`CLIP_ROOM`] of
    /// the level or upright line through its start, and is longer than that room. The rectangle
    /// is the box around the four corners, which a side that leans within the room passes by less
    /// than the room. `None` for any other outline. The raster cuts the items of a group by the
    /// rectangle of its clip, and a reader of a PDF asks the same of the clip that it reads, so
    /// that both make one choice.
    #[must_use]
    pub fn rectangle(&self) -> Option<(Point, Point)> {
        let near = |a: Length, b: Length| (a.units() - b.units()).abs() <= CLIP_ROOM.units();
        let mut corners: Vec<Point> = Vec::with_capacity(5);
        let mut closed = false;
        for command in fill_commands(&self.commands) {
            match command {
                PathCommand::MoveTo(point) if corners.is_empty() => corners.push(point),
                PathCommand::LineTo(point) if !corners.is_empty() && !closed => {
                    corners.push(point);
                }
                PathCommand::Close if !corners.is_empty() && !closed => closed = true,
                _ => return None,
            }
        }
        if corners.len() == 5
            && corners
                .first()
                .zip(corners.last())
                .is_some_and(|(first, last)| near(first.x, last.x) && near(first.y, last.y))
        {
            corners.pop();
        }
        let [p0, p1, p2, p3] = <[Point; 4]>::try_from(corners).ok()?;
        let level = |from: Point, to: Point| near(from.y, to.y) && !near(from.x, to.x);
        let upright = |from: Point, to: Point| near(from.x, to.x) && !near(from.y, to.y);
        let level_first = level(p0, p1) && upright(p1, p2) && level(p2, p3) && upright(p3, p0);
        let upright_first = upright(p0, p1) && level(p1, p2) && upright(p2, p3) && level(p3, p0);
        if !(level_first || upright_first) {
            return None;
        }
        let xs = [p0.x, p1.x, p2.x, p3.x];
        let ys = [p0.y, p1.y, p2.y, p3.y];
        let low = |values: [Length; 4]| values.into_iter().min().unwrap_or(Length::ZERO);
        let high = |values: [Length; 4]| values.into_iter().max().unwrap_or(Length::ZERO);
        Some((
            Point {
                x: low(xs),
                y: low(ys),
            },
            Point {
                x: high(xs),
                y: high(ys),
            },
        ))
    }

    /// Whether the clip can enclose area: whether the box around its points has both a width
    /// and a height. A clip without area shows nothing.
    #[must_use]
    pub fn has_area(&self) -> bool {
        let spread = |of: fn(Point) -> Length| {
            let mut values = self.commands.iter().flat_map(PathCommand::points).map(of);
            let first = values.next();
            first.is_some_and(|first| values.any(|value| value != first))
        };
        spread(|point| point.x) && spread(|point| point.y)
    }
}

impl Item {
    /// Maps the places and the lengths of this item, and of each item of a group, as a move
    /// or a scale of the whole item does. `place` maps each glyph's origin, each point of a
    /// path and of a group's clip, and the top left corner of a rectangle, of an image, of a
    /// tiling's copy and of an image's clip. `length` maps the size of a glyph run (the length
    /// of one em) and the width of its outline, and the width and the height of a rectangle, of
    /// an image, of a tiling's copy and of an image's clip. The colors, the turns, the text and
    /// the images stay.
    pub fn map_places(
        &mut self,
        mut place: impl FnMut(Point) -> Point,
        mut length: impl FnMut(Length) -> Length,
    ) {
        self.map_places_with(&mut place, &mut length);
    }

    /// The first place that [`Self::map_places`] maps, read without a copy: a glyph run's
    /// first origin, the first point of a path or of a tiling, the top left corner of a
    /// rectangle or of an image, and in a group the first place of its items, else of its clip.
    /// `None` for an item with no place, such as an empty group.
    #[must_use]
    pub fn first_place(&self) -> Option<Point> {
        let first_point =
            |commands: &[PathCommand]| commands.iter().flat_map(PathCommand::points).next();
        match self {
            Self::Glyphs(run) => run.glyphs.first().map(|glyph| Point {
                x: glyph.x,
                y: glyph.y,
            }),
            Self::Rect(rect) => Some(Point {
                x: rect.x,
                y: rect.y,
            }),
            Self::Path(path) => first_point(&path.commands),
            Self::Gradient(gradient) => first_point(&gradient.commands),
            Self::Tiling(tiling) => first_point(&tiling.commands),
            Self::Image(image) => Some(Point {
                x: image.x,
                y: image.y,
            }),
            Self::Group(group) => group.items.iter().find_map(Self::first_place).or_else(|| {
                group
                    .clip
                    .as_ref()
                    .and_then(|clip| first_point(&clip.commands))
            }),
        }
    }

    fn map_places_with(
        &mut self,
        place: &mut dyn FnMut(Point) -> Point,
        length: &mut dyn FnMut(Length) -> Length,
    ) {
        match self {
            Self::Glyphs(run) => {
                run.size = length(run.size);
                for glyph in &mut run.glyphs {
                    Point {
                        x: glyph.x,
                        y: glyph.y,
                    } = place(Point {
                        x: glyph.x,
                        y: glyph.y,
                    });
                }
                if let Some(outline) = &mut run.outline {
                    outline.width = length(outline.width);
                }
            }
            Self::Rect(rect) => {
                Point {
                    x: rect.x,
                    y: rect.y,
                } = place(Point {
                    x: rect.x,
                    y: rect.y,
                });
                rect.width = length(rect.width);
                rect.height = length(rect.height);
            }
            Self::Path(path) => map_points(&mut path.commands, place),
            Self::Gradient(gradient) => {
                map_points(&mut gradient.commands, place);
                gradient.start = place(gradient.start);
                gradient.end = place(gradient.end);
                if let GradientShape::Radial {
                    start_radius,
                    end_radius,
                } = &mut gradient.shape
                {
                    *start_radius = length(*start_radius);
                    *end_radius = length(*end_radius);
                }
            }
            Self::Tiling(tiling) => {
                map_points(&mut tiling.commands, place);
                Point {
                    x: tiling.x,
                    y: tiling.y,
                } = place(Point {
                    x: tiling.x,
                    y: tiling.y,
                });
                tiling.width = length(tiling.width);
                tiling.height = length(tiling.height);
            }
            Self::Image(image) => {
                Point {
                    x: image.x,
                    y: image.y,
                } = place(Point {
                    x: image.x,
                    y: image.y,
                });
                image.width = length(image.width);
                image.height = length(image.height);
                if let Some(clip) = &mut image.clip {
                    clip.map_places_with(place, length);
                }
            }
            Self::Group(group) => {
                for item in &mut group.items {
                    item.map_places_with(place, length);
                }
                if let Some(clip) = &mut group.clip {
                    map_points(&mut clip.commands, place);
                }
            }
        }
    }
}

/// Maps each point of the path `commands` by `place`.
fn map_points(commands: &mut [PathCommand], place: &mut dyn FnMut(Point) -> Point) {
    for point in commands.iter_mut().flat_map(PathCommand::points_mut) {
        *point = place(*point);
    }
}

impl Clip {
    fn map_places_with(
        &mut self,
        place: &mut dyn FnMut(Point) -> Point,
        length: &mut dyn FnMut(Length) -> Length,
    ) {
        Point {
            x: self.x,
            y: self.y,
        } = place(Point {
            x: self.x,
            y: self.y,
        });
        self.width = length(self.width);
        self.height = length(self.height);
    }
}

/// Glyphs from one font at one size and color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphRun {
    /// The font face in the font database.
    pub font: FontId,
    /// The font size, which is the length of one em.
    pub size: Length,
    /// The fill color.
    pub color: Rgb,
    /// The text that the glyphs show, so that output can carry it for search and copy.
    pub text: String,
    /// The glyphs in the order of the text.
    pub glyphs: Vec<Glyph>,
    /// The line drawn along the outline of each glyph, over its fill, if any.
    pub outline: Option<Outline>,
    /// Whether the glyphs' interiors are filled with [`Self::color`]. `false` for unfilled text
    /// such as hollow outlined text or gradient-filled text whose fill is painted as a path
    /// underneath, keeping the run's outline and selectable text.
    pub filled: bool,
    /// Whether the text has an effect that the output does not draw, such as a reflection or
    /// a 3-D format.
    pub effect: bool,
    /// How each glyph is turned, scaled or slanted about its origin, as the text of a table
    /// cell with a text direction turns or a slanted glyph leans: a step along the run goes `xx`
    /// right and `yx` down, and a step down the glyph goes `xy` right and `yy` down. `None`
    /// draws the glyphs upright.
    pub turn: Option<Turn>,
}

impl GlyphRun {
    /// The byte range of [`GlyphRun::text`] that `glyph` shows, or `None` when the range does
    /// not hold whole characters of the text: when it ends before it starts, ends beyond the
    /// text, or starts or ends inside a character.
    #[must_use]
    pub fn glyph_range(&self, glyph: &Glyph) -> Option<Range<usize>> {
        let start = usize::try_from(glyph.text_start).ok()?;
        let end = usize::try_from(glyph.text_end).ok()?;
        self.text.get(start..end).map(|_| start..end)
    }

    /// The text that `glyph` shows, from [`GlyphRun::glyph_range`].
    #[must_use]
    pub fn glyph_text(&self, glyph: &Glyph) -> Option<&str> {
        self.text.get(self.glyph_range(glyph)?)
    }
}

/// A line along the outline of each glyph of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Outline {
    /// The line width.
    pub width: Length,
    /// The line color.
    pub color: Rgb,
    /// How the line turns at the corners of the outline.
    pub join: Join,
}

/// How a line turns at a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Join {
    /// A round corner.
    Round,
    /// A pointed corner, cut off where the miter would be longer than 10 times the line
    /// width, PDF's default miter limit.
    Miter,
}

/// One positioned glyph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// The glyph ID in the font.
    pub id: u32,
    /// The x position of the glyph origin.
    pub x: Length,
    /// The y position of the baseline.
    pub y: Length,
    /// The byte range in [`GlyphRun::text`] that this glyph shows.
    pub text_start: u32,
    /// The end of the byte range in [`GlyphRun::text`] that this glyph shows.
    pub text_end: u32,
}

/// A filled rectangle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: Length,
    /// Top edge.
    pub y: Length,
    /// Width.
    pub width: Length,
    /// Height.
    pub height: Length,
    /// Fill color.
    pub color: Rgb,
}

/// A filled path: one or more outlines in page space, filled with one color.
///
/// Each outline starts with [`PathCommand::MoveTo`]. An outline that does not end with
/// [`PathCommand::Close`] is filled as if a straight line closed it, as in PDF and SVG. Output
/// fills a path with the same anti-aliasing as glyphs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathItem {
    /// The outlines, as a list of commands.
    pub commands: Vec<PathCommand>,
    /// The fill color.
    pub color: Rgb,
    /// The rule that decides which points lie inside the path.
    pub fill_rule: FillRule,
}

/// A path filled with a gradient: each point inside the path takes the color at its place
/// between `start` and `end`, which the gradient's [`GradientShape`] gives, between the colors
/// of the stops, and the color of the first stop before the start and of the last stop past the
/// end, as an axial or a radial shading of a PDF that extends at both ends paints it
/// (ISO 32000-2, 8.7.4.5.3 and 8.7.4.5.4).
///
/// The path's outlines close and fill as those of a [`PathItem`] do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GradientItem {
    /// The outlines, as a list of commands.
    pub commands: Vec<PathCommand>,
    /// The rule that decides which points lie inside the path.
    pub fill_rule: FillRule,
    /// The start of the axis, or the centre of the first circle, the place of
    /// [`GradientStop::START`].
    pub start: Point,
    /// The end of the axis, or the centre of the last circle, the place of
    /// [`GradientStop::END`].
    pub end: Point,
    /// How a point's place between the start and the end follows from where it lies.
    pub shape: GradientShape,
    /// The stops, in the order of their places. Two stops at one place change the color there
    /// at once.
    pub stops: Vec<GradientStop>,
}

/// How the place of a point of a [`GradientItem`] between its start and its end follows from
/// where the point lies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GradientShape {
    /// The place of the point's projection on the axis from the start to the end, as an axial
    /// shading of a PDF gives it.
    #[default]
    Axial,
    /// The place of the last of the circles through the point, as a radial shading of a PDF
    /// gives it: the circle at place `t` has its centre `t` of the way from the start to the
    /// end, and its radius `t` of the way from `start_radius` to `end_radius`, for any `t` at
    /// which the radius is not negative, also before the start and past the end. A point that
    /// no such circle passes through shows nothing of the gradient.
    Radial {
        /// The radius of the circle about the start.
        start_radius: Length,
        /// The radius of the circle about the end.
        end_radius: Length,
    },
}

impl GradientItem {
    /// A path filled with an axial gradient along `axis`, from its start to its end, through
    /// `stops`.
    #[must_use]
    pub fn new(
        commands: Vec<PathCommand>,
        fill_rule: FillRule,
        axis: (Point, Point),
        stops: Vec<GradientStop>,
    ) -> Self {
        Self {
            commands,
            fill_rule,
            start: axis.0,
            end: axis.1,
            shape: GradientShape::Axial,
            stops,
        }
    }

    /// A path filled with a radial gradient from the circle `start`, a centre and a radius, to
    /// the circle `end`, through `stops`.
    #[must_use]
    pub fn radial(
        commands: Vec<PathCommand>,
        fill_rule: FillRule,
        start: (Point, Length),
        end: (Point, Length),
        stops: Vec<GradientStop>,
    ) -> Self {
        Self {
            commands,
            fill_rule,
            start: start.0,
            end: end.0,
            shape: GradientShape::Radial {
                start_radius: start.1,
                end_radius: end.1,
            },
            stops,
        }
    }

    /// The color at `place` on the axis, in millionths of the axis from its start: the color of
    /// the first stop at or before the start, of the last stop at or past the end, and between
    /// two stops each channel in proportion to the place between theirs, rounded to the nearest
    /// value, a half up. A place where two stops meet takes the later stop's color. Black for a
    /// gradient without stops.
    #[must_use]
    pub fn color_at(&self, place: i64) -> Rgb {
        let (Some(first), Some(last)) = (self.stops.first(), self.stops.last()) else {
            return Rgb::BLACK;
        };
        if place < i64::from(first.place) {
            return first.color;
        }
        let after = self
            .stops
            .partition_point(|stop| i64::from(stop.place) <= place);
        let (Some(before), Some(next)) = (
            after.checked_sub(1).and_then(|at| self.stops.get(at)),
            self.stops.get(after),
        ) else {
            return last.color;
        };
        let span = i64::from(next.place) - i64::from(before.place);
        let along = place - i64::from(before.place);
        let mix = |from: u8, to: u8| {
            let from = i64::from(from);
            let value = from + div_round(along * (i64::from(to) - from), span);
            u8::try_from(value.clamp(0, 255)).unwrap_or(u8::MAX)
        };
        Rgb {
            r: mix(before.color.r, next.color.r),
            g: mix(before.color.g, next.color.g),
            b: mix(before.color.b, next.color.b),
        }
    }
}

/// One stop of a [`GradientItem`]: a place between its start and its end and its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct GradientStop {
    /// The place on the axis, in millionths of the axis from its start
    /// ([`GradientStop::START`]) to its end ([`GradientStop::END`]).
    pub place: u32,
    /// The color at the place.
    pub color: Rgb,
}

impl GradientStop {
    /// The place of the axis's start.
    pub const START: u32 = 0;
    /// The place of the axis's end: one million millionths.
    pub const END: u32 = 1_000_000;

    /// A stop at `place`, in millionths of the axis, with `color`.
    #[must_use]
    pub const fn new(place: u32, color: Rgb) -> Self {
        Self { place, color }
    }
}

/// A path filled with copies of a picture laid edge to edge: each point inside the path takes
/// the color of the copy under it, as a tiling pattern of a PDF whose cell is one picture that
/// covers the whole step paints it (ISO 32000-2, 8.7.3.1). One copy lies on the rectangle of
/// `x`, `y`, `width` and `height`, turned by `turn` about the rectangle's centre as an
/// [`ImageItem`] is, and the others lie whole widths and heights away along its turned sides,
/// in every direction.
///
/// The path's outlines close and fill as those of a [`PathItem`] do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TilingItem {
    /// The outlines, as a list of commands.
    pub commands: Vec<PathCommand>,
    /// The rule that decides which points lie inside the path.
    pub fill_rule: FillRule,
    /// Left edge of one copy.
    pub x: Length,
    /// Top edge of one copy.
    pub y: Length,
    /// Width of a copy, the step between two copies side by side.
    pub width: Length,
    /// Height of a copy, the step between two copies one above the other.
    pub height: Length,
    /// How the copies are turned about the centre of the first one's rectangle, or `None` for
    /// upright copies.
    pub turn: Option<Turn>,
    /// The encoded picture.
    pub image: Image,
}

impl TilingItem {
    /// A path filled with copies of `image`, one of which lies on the rectangle whose top left
    /// corner is `corner` and whose size is `size`, turned by `turn` about its centre.
    #[must_use]
    pub fn new(
        commands: Vec<PathCommand>,
        fill_rule: FillRule,
        corner: Point,
        size: (Length, Length),
        turn: Option<Turn>,
        image: Image,
    ) -> Self {
        Self {
            commands,
            fill_rule,
            x: corner.x,
            y: corner.y,
            width: size.0,
            height: size.1,
            turn,
            image,
        }
    }
}

/// One command of a [`PathItem`]. A curve or line starts at the end point of the command
/// before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathCommand {
    /// Starts a new outline at a point.
    MoveTo(Point),
    /// A straight line to a point.
    LineTo(Point),
    /// A quadratic Bézier curve through a control point to an end point.
    QuadTo(Point, Point),
    /// A cubic Bézier curve through two control points to an end point.
    CubicTo(Point, Point, Point),
    /// A straight line back to the start of the outline, which ends it.
    Close,
}

impl PathCommand {
    /// The points of this command in order: the point of a move or a line, the control points
    /// and the end point of a curve, and none for a close.
    pub fn points_mut(&mut self) -> impl Iterator<Item = &mut Point> {
        let points = match self {
            Self::MoveTo(a) | Self::LineTo(a) => [Some(a), None, None],
            Self::QuadTo(a, b) => [Some(a), Some(b), None],
            Self::CubicTo(a, b, c) => [Some(a), Some(b), Some(c)],
            Self::Close => [None, None, None],
        };
        points.into_iter().flatten()
    }

    /// The points of this command in order, as [`PathCommand::points_mut`] gives them.
    pub fn points(&self) -> impl Iterator<Item = Point> {
        let points = match *self {
            Self::MoveTo(a) | Self::LineTo(a) => [Some(a), None, None],
            Self::QuadTo(a, b) => [Some(a), Some(b), None],
            Self::CubicTo(a, b, c) => [Some(a), Some(b), Some(c)],
            Self::Close => [None, None, None],
        };
        points.into_iter().flatten()
    }
}

/// The rounding that the edges of a clip may carry: 25 half-EMUs, about 0.001 pt. An item that
/// reaches past the overlap of rectangle clips by no more than this shows whole, since cutting
/// it would change only how its curves are flattened, and a corner of a clip's outline that
/// lies no further off the line of its rectangle's side leaves the clip that rectangle
/// ([`GroupClip::rectangle`]). A reader of a PDF, whose numbers carry rounding, makes the same
/// choices with it.
pub const CLIP_ROOM: Length = Length::from_units(25);

/// The extent, 1/256 pt rounded up to whole half-EMUs, at or below which a fill paints nothing
/// in the outputs. A reader of a PDF paints a fill that thin as a line of its own width, at
/// least a pixel wide (hayro and pdf.js draw a line along the fill's box), so that a PDF cannot
/// show it as the faint fill that it is; the raster leaves it out, as the PDF writer does.
pub const THINNEST_FILL: Length = Length::from_units(100);

/// Whether a fill whose box is `across` wide and `down` tall paints: whether both exceed
/// [`THINNEST_FILL`]. A negative side counts by its size.
#[must_use]
pub const fn fill_shows(across: Length, down: Length) -> bool {
    across.units().abs() > THINNEST_FILL.units() && down.units().abs() > THINNEST_FILL.units()
}

/// Whether the filled path `commands` paints: whether the box of the points that
/// [`fill_commands`] gives, with the control points of its curves, passes [`fill_shows`].
#[must_use]
pub fn path_shows(commands: &[PathCommand]) -> bool {
    let drawn = fill_commands(commands);
    let mut points = drawn.iter().flat_map(PathCommand::points);
    let Some(first) = points.next() else {
        return false;
    };
    let (low, high) = points.fold((first, first), |(low, high), p| {
        (
            Point {
                x: low.x.min(p.x),
                y: low.y.min(p.y),
            },
            Point {
                x: high.x.max(p.x),
                y: high.y.max(p.y),
            },
        )
    });
    fill_shows(high.x - low.x, high.y - low.y)
}

/// The commands that every output draws for the filled path `commands`, so that a PDF file
/// holds the path that the raster draws. A quadratic curve, which PDF does not have, becomes the
/// cubic curve of [`stroke::quad_as_cubic`], as a stroke of it does; a quadratic curve with no
/// point before it starts at its control point. A straight line to the point where it
/// starts is left out: it adds nothing to a fill, and a reader of a PDF can make it longer so
/// that a stroke of it shows its round cap.
#[must_use]
pub fn fill_commands(commands: &[PathCommand]) -> Vec<PathCommand> {
    let mut current: Option<Point> = None;
    let mut start: Option<Point> = None;
    commands
        .iter()
        .filter_map(|&command| match command {
            PathCommand::MoveTo(p) => {
                (current, start) = (Some(p), Some(p));
                Some(command)
            }
            PathCommand::LineTo(p) => {
                let empty = current == Some(p);
                current = Some(p);
                (!empty).then_some(command)
            }
            PathCommand::CubicTo(_, _, p) => {
                current = Some(p);
                Some(command)
            }
            PathCommand::QuadTo(control, end) => {
                let from = current.unwrap_or(control);
                current = Some(end);
                let [_, first, second, _] = stroke::quad_as_cubic(from, control, end);
                Some(PathCommand::CubicTo(first, second, end))
            }
            PathCommand::Close => {
                current = start;
                Some(command)
            }
        })
        .collect()
}

/// A point on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    /// The distance from the left edge of the page.
    pub x: Length,
    /// The distance from the top edge of the page.
    pub y: Length,
}

/// The rule that decides which points lie inside a path, as PDF and SVG define them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FillRule {
    /// A point is inside when the outlines wind around it a number of times other than zero,
    /// counting each direction with its own sign.
    #[default]
    NonZero,
    /// A point is inside when a ray from it crosses the outlines an odd number of times.
    EvenOdd,
}

/// An image scaled to fill a rectangle.
///
/// The whole image fills the rectangle at `x` and `y` with `width` and `height`, turned about
/// its centre by `turn`, and only the part inside `clip` shows, so a cropped picture has a
/// rectangle larger than its clip. Output draws the formats that it can decode, and leaves out an image in another format, with data
/// that it cannot decode, or with a side that is not positive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageItem {
    /// Left edge of the whole image.
    pub x: Length,
    /// Top edge of the whole image.
    pub y: Length,
    /// Width of the whole image.
    pub width: Length,
    /// Height of the whole image.
    pub height: Length,
    /// The rectangle outside which nothing of the image shows, or `None` to show all of it.
    pub clip: Option<Clip>,
    /// How the image is turned about the centre of its rectangle, or `None` for an upright
    /// image.
    pub turn: Option<Turn>,
    /// The encoded image.
    pub image: Image,
}

/// How an image is turned on the page, as a PDF can rotate, flip or skew its images: the
/// linear map from the image's upright rectangle to the page, about the rectangle's centre. A
/// point `u` right of the centre and `v` below it lands `xx u + xy v` right of the centre and
/// `yx u + yy v` below it, with each entry in millionths ([`Turn::SCALE`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Turn {
    /// How far right a step right goes.
    pub xx: i32,
    /// How far down a step right goes.
    pub yx: i32,
    /// How far right a step down goes.
    pub xy: i32,
    /// How far down a step down goes.
    pub yy: i32,
}

impl Turn {
    /// The units of an entry in one: millionths.
    pub const SCALE: i32 = 1_000_000;
}

impl ImageItem {
    /// The part of the item's clip that lies on its upright rectangle, or `None` without a
    /// clip or with one that does not meet the rectangle. Nothing of the image shows outside
    /// either, so the item shows the same with this clip.
    #[must_use]
    pub fn shown(&self) -> Option<Clip> {
        let clip = self.clip?;
        let end = |start: Length, length: Length| start.units().checked_add(length.units());
        let left = clip.x.max(self.x).units();
        let top = clip.y.max(self.y).units();
        let right = end(clip.x, clip.width)?.min(end(self.x, self.width)?);
        let bottom = end(clip.y, clip.height)?.min(end(self.y, self.height)?);
        (left < right && top < bottom).then(|| Clip {
            x: Length::from_units(left),
            y: Length::from_units(top),
            width: Length::from_units(right - left),
            height: Length::from_units(bottom - top),
        })
    }
}

/// A rectangle outside which an item shows nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Clip {
    /// Left edge.
    pub x: Length,
    /// Top edge.
    pub y: Length,
    /// Width.
    pub width: Length,
    /// Height.
    pub height: Length,
}

/// The encoded payload of an image file with its format. A clone shares inline bytes or copies
/// only the lightweight lazy [`ImageRef`] handle.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Image {
    /// The format of the bytes.
    pub format: ImageFormat,
    /// Inline shared bytes or a lazy [`ImageRef`] handle loaded on demand.
    pub data: ImageData,
    /// Multiplier of the file's alpha; [`Opacity::FULL`] preserves the file's alpha.
    pub opacity: Opacity,
    /// Color conversion applied to decoded straight RGB, before alpha compositing.
    pub color: ImageColor,
    /// How the inks of a JPEG file of four components turn into RGB.
    pub inks: InkConversion,
}

/// An opacity, a share of [`f_office_units::scale::DRAWING_WHOLE`] from none to a whole: of a
/// picture, the multiplier of its file's alpha, and of a group, the opacity at which its items
/// lie over what is under it ([`Group::opacity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Opacity(i64);

impl Opacity {
    /// The opacity that preserves the file's alpha.
    pub const FULL: Self = Self(f_office_units::scale::DRAWING_WHOLE);

    /// The opacity of `share` thousandths of a percent, limited to none and a whole, as
    /// DrawingML limits a fixed alpha modifier before it multiplies the alpha.
    #[must_use]
    pub const fn clamped(share: i64) -> Self {
        let whole = f_office_units::scale::DRAWING_WHOLE;
        Self(if share < 0 {
            0
        } else if share > whole {
            whole
        } else {
            share
        })
    }

    /// The product of two opacities, rounded to the nearest thousandth of a percent, a half
    /// up; it lies between none and a whole, as each of them does.
    #[must_use]
    pub const fn times(self, other: Self) -> Self {
        Self(div_round(
            self.0 * other.0,
            f_office_units::scale::DRAWING_WHOLE,
        ))
    }

    /// The share, in thousandths of a percent: from 0 to 100,000.
    #[must_use]
    pub const fn share(self) -> i64 {
        self.0
    }
}

impl Image {
    /// Takes the bytes of an image file and detects their format.
    #[must_use]
    pub fn new(data: impl Into<Arc<[u8]>>) -> Self {
        let data = data.into();
        Self {
            format: ImageFormat::detect(&data),
            data: ImageData::Inline(data),
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            inks: InkConversion::EmbeddedProfile,
        }
    }

    /// Creates an image backed by a lazy [`ImageRef`] handle with detected `format`.
    #[must_use]
    pub const fn from_ref(format: ImageFormat, image_ref: ImageRef) -> Self {
        Self {
            format,
            data: ImageData::Lazy(image_ref),
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            inks: InkConversion::EmbeddedProfile,
        }
    }

    /// Loads the complete encoded bytes of this image (zero-copy `Arc::clone` for inline bytes,
    /// lazy read for [`ImageRef`] handles).
    #[must_use]
    pub fn load_bytes(&self) -> Option<Arc<[u8]>> {
        self.data.bytes()
    }

    /// Loads the complete encoded bytes together with their effective [`ImageFormat`].
    #[must_use]
    pub fn load_bytes_with_format(&self) -> Option<(Arc<[u8]>, ImageFormat)> {
        self.data.bytes_with_format(self.format)
    }

    /// Loads up to `max_bytes` leading bytes for header inspection without inflating the full
    /// image when backed by a lazy loader.
    #[must_use]
    pub fn load_prefix(&self, max_bytes: usize) -> Option<Arc<[u8]>> {
        self.data.prefix(max_bytes)
    }

    /// Returns a cache key uniquely identifying this image's encoded source.
    #[must_use]
    pub fn cache_key(&self) -> ImageKey {
        self.data.key()
    }
}

/// How the picture decode turns the ink amounts of a JPEG file of four components (CMYK or
/// YCCK) into RGB. The format crate chooses it from the target; the output crates apply it
/// without knowing the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InkConversion {
    /// Through the CMYK profile that the file embeds, with the perceptual intent, and by the
    /// plain conversion, R = (255 − C)(255 − K) / 255 and the same for G and B, for a file
    /// without one or whose profile does not read or convert.
    #[default]
    EmbeddedProfile,
    /// Through the ink table, the colors of six amounts of each ink,
    /// interpolated multilinear between them, whatever profile the file embeds.
    InkTable,
}

/// The most bytes of one image's RGBA pixels with 8 bits a channel, which the picture decode
/// keeps, and the most that its decoder may allocate: 256 MiB, the RGBA pixels of an image of
/// 8,192 by 8,192 pixels. The output crates leave a larger image out
/// ([`ImageFault::Limit`]), but for a JPEG file of its own colors, which the PDF output writes
/// as it is, without a decode; and the JPEG decoder refuses a frame whose coefficient blocks
/// need more.
pub const MAX_DECODED_BYTES: u64 = 256 << 20;

/// The most bytes of the RGBA pixels of one PNG picture that a target's PDF writer cuts or
/// resamples before the outputs draw it, and the most that its decoder may allocate: 512 MiB,
/// twice [`MAX_DECODED_BYTES`], the default limit of the `image` crate. The writer reads a larger picture than the outputs can draw
/// because it writes a smaller one, which the outputs then decode within
/// [`MAX_DECODED_BYTES`]. A PNG picture that needs more stays as it is, with a warning.
pub const MAX_DECODED_BYTES_TO_WRITE_AGAIN: u64 = 512 << 20;

/// The format of an image file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// PNG (ISO/IEC 15948).
    Png,
    /// JPEG (ISO/IEC 10918-1), in a JFIF or Exif file.
    Jpeg,
    /// GIF.
    Gif,
    /// Windows bitmap (BMP).
    Bmp,
    /// TIFF.
    Tiff,
    /// Windows Enhanced Metafile (EMF), defined by MS-EMF.
    Emf,
    /// Windows Metafile (WMF), defined by MS-WMF.
    Wmf,
    /// Scalable Vector Graphics (SVG 1.1 / SVG 2).
    Svg,
    /// An effect picture that a layout made: what a part of a page that Word draws as one
    /// picture of pixels shows, such as the plot area of a 3-D chart, which the output stage
    /// draws into pixels. No file of a document is in this format: [`ImageFormat::detect`]
    /// never gives it.
    EffectPicture,
    /// A format that none of the others matches.
    Unknown,
}

/// Why an output leaves an image of the display list out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageFault {
    /// The output draws no image of its format.
    Format,
    /// The image's data does not decode in its format.
    Data,
    /// The image is larger than the output's limits: its RGBA pixels, or what its decoder
    /// allocates, need more bytes than the output's limit, or a side is longer than the output
    /// holds.
    Limit,
}

impl std::fmt::Display for ImageFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Format => "the output draws no image of this format",
            Self::Data => "its data does not decode",
            Self::Limit => "it is larger than the output's limits",
        })
    }
}

impl std::fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
            Self::Emf => "EMF",
            Self::Wmf => "WMF",
            Self::Svg => "SVG",
            Self::EffectPicture => "effect picture",
            Self::Unknown => "unknown",
        })
    }
}

impl ImageFormat {
    /// Detects the format from the signature at the start of an image file.
    #[must_use]
    pub fn detect(data: &[u8]) -> Self {
        /// The `EMR_HEADER` record type that starts an EMF file, little-endian (MS-EMF 2.3.4.2).
        const EMR_HEADER: [u8; 4] = [1, 0, 0, 0];
        /// The `" EMF"` signature at byte 40 of the EMF header record.
        const EMF_SIGNATURE: &[u8] = b" EMF";
        const PREFIXES: &[(&[u8], ImageFormat)] = &[
            (b"\x89PNG\r\n\x1a\n", ImageFormat::Png),
            (&[0xFF, 0xD8, 0xFF], ImageFormat::Jpeg),
            (b"GIF87a", ImageFormat::Gif),
            (b"GIF89a", ImageFormat::Gif),
            (b"BM", ImageFormat::Bmp),
            (b"II*\0", ImageFormat::Tiff),
            (b"MM\0*", ImageFormat::Tiff),
        ];
        if let Some(&(_, format)) = PREFIXES.iter().find(|(sig, _)| data.starts_with(sig)) {
            return format;
        }
        if data.starts_with(&EMR_HEADER) && data.get(40..44) == Some(EMF_SIGNATURE) {
            Self::Emf
        } else if is_wmf(data) {
            Self::Wmf
        } else if is_svg(data) {
            Self::Svg
        } else {
            Self::Unknown
        }
    }
}

/// Whether `data` begins with an SVG root element (`<svg`), allowing a UTF-8 BOM, whitespace,
/// XML processing instructions (`<?...?>`), comments (`<!--...-->`), and `<!DOCTYPE ...>` within
/// the leading 1 KiB.
fn is_svg(data: &[u8]) -> bool {
    let prefix = data.get(..data.len().min(1024)).unwrap_or(data);
    let mut rest = prefix.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(prefix);
    loop {
        while let Some((&b, tail)) = rest.split_first() {
            if b.is_ascii_whitespace() {
                rest = tail;
            } else {
                break;
            }
        }
        if let Some(after) = rest.strip_prefix(b"<?") {
            let Some(end) = after.windows(2).position(|w| w == b"?>") else {
                return false;
            };
            rest = after.get(end + 2..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix(b"<!--") {
            let Some(end) = after.windows(3).position(|w| w == b"-->") else {
                return false;
            };
            rest = after.get(end + 3..).unwrap_or_default();
        } else if let Some(after) = rest
            .strip_prefix(b"<!DOCTYPE")
            .or_else(|| rest.strip_prefix(b"<!doctype"))
        {
            let Some(end) = after.iter().position(|&b| b == b'>') else {
                return false;
            };
            rest = after.get(end + 1..).unwrap_or_default();
        } else {
            break;
        }
    }
    let Some(after) = rest
        .strip_prefix(b"<svg")
        .or_else(|| rest.strip_prefix(b"<SVG"))
    else {
        return false;
    };
    after
        .first()
        .is_some_and(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/')
}

/// Whether the data starts a WMF file: either the placeable header's key (MS-WMF 2.3.2.3), or a
/// `META_HEADER` record of type 1 or 2 with a header size of 9 words (MS-WMF 2.3.2.2).
fn is_wmf(data: &[u8]) -> bool {
    data.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A])
        || data.starts_with(&[1, 0, 9, 0])
        || data.starts_with(&[2, 0, 9, 0])
}

/// An opaque color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// Black.
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    /// White.
    pub const WHITE: Self = Self {
        r: u8::MAX,
        g: u8::MAX,
        b: u8::MAX,
    };

    /// Reads a color of six hexadecimal digits of either case, such as `FF0080`: the shared
    /// simple type `ST_HexColorRGB` of ECMA-376, `xsd:hexBinary` of three bytes, which
    /// WordprocessingML colors and DrawingML's `a:srgbClr` use. Anything else, a sign
    /// included, gives `None`.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.as_bytes();
        if digits.len() != 6 || !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let value = u32::from_str_radix(text, 16).ok()?;
        let [_, r, g, b] = value.to_be_bytes();
        Some(Self { r, g, b })
    }
}

/// How far a target's PDF writer moves a place that it writes, across or down one page: the
/// offset on a page, which [`WriterOffset::on_page`] gives for the page's size and orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Offset {
    /// The writer moves no place.
    #[default]
    None,
    /// The place from the page's left edge divided by `share`, plus `bias`, rounded to the
    /// nearest whole `step`, a half up; `bias` and `step` in half-EMUs.
    Share {
        /// The divisor of the place.
        share: i64,
        /// What is added to the divided place, in half-EMUs.
        bias: i64,
        /// The step to which the offset rounds, in half-EMUs.
        step: i64,
    },
    /// Whole steps of `1/per_inch` inch, as if the page were `steps` steps larger along the
    /// place's side: the place times `steps`, divided by the page's side along it, is rounded
    /// to the nearest whole `parts` of a step first, and that count of parts is then divided
    /// by `parts` and rounded to the nearest step, a half up. `steps` is a fraction of steps.
    /// `product` says how the writer takes the product before it rounds it to parts.
    Page {
        /// The steps that the page's side gains.
        steps: Fraction,
        /// The parts of a step in which the product is rounded before the division.
        parts: i64,
        /// How many steps make an inch.
        per_inch: i64,
        /// How the writer takes the product of the place and the steps.
        product: OffsetProduct,
    },
}

/// How a writer whose offset takes whole steps as if the page were larger ([`Offset::Page`])
/// takes the product of a place and its page's steps before it rounds the product to parts of
/// a step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OffsetProduct {
    /// The exact product of the place and the steps over the page's side.
    #[default]
    Exact,
    /// The product of the place in whole dots of `1/dots_per_inch` inch, a half up, and the
    /// page entry, held as the nearest binary32 number: the page entry is `parts (per_inch /
    /// dots_per_inch + steps / D)`, D the page's side in whole dots, held as the nearest
    /// binary32 number too, so that the product counts the parts of the whole written place.
    /// Its count of parts, rounded a half up and divided by `parts`, rounded a half up, is the
    /// written place in steps, and the offset is that place less the dot's place.
    Binary32 {
        /// How many dots make an inch.
        dots_per_inch: i64,
    },
}

/// The offset of a target's PDF writer along one axis, as the target's profile gives it (the
/// writer offset): the same offset on every page, or one that each page's size and
/// orientation choose. Only the offset on a page ([`Offset`]) moves a place, so an offset that
/// no page has chosen cannot move one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterOffset {
    /// The same offset on every page.
    EveryPage(Offset),
    /// The page form with the steps that a page's size and orientation give ([`PageSizes`]):
    /// given steps for some sizes, and the page entry of the page's paper form for the others.
    Sizes(&'static PageSizes),
}

impl WriterOffset {
    /// The writer moves no place on any page.
    pub const NONE: Self = Self::EveryPage(Offset::None);

    /// The offsets across and down a page `width` by `height` half-EMUs in a section of
    /// `orientation`: those that [`PageSizes`] gives the page for [`Self::Sizes`], and the same
    /// offset on both axes otherwise.
    #[must_use]
    pub fn on_page(self, width: i64, height: i64, orientation: Orientation) -> (Offset, Offset) {
        match self {
            Self::Sizes(sizes) => sizes.offsets(width, height, orientation),
            Self::EveryPage(offset) => (offset, offset),
        }
    }
}

/// The parts of a step in which a profile gives the steps of the page form of a writer's
/// offset ([`Offset::Page`]): hundred-thousandths.
pub const STEP_PARTS: i64 = 100_000;

impl Offset {
    /// The offset of a place at `x` from the page's edge, on a page whose side along `x` is
    /// `side`, all in half-EMUs.
    #[must_use]
    pub fn of(self, x: i64, side: i64) -> i64 {
        self.of_in(x, side, 1)
    }

    /// The place at which the writer writes a filled rectangle's edge at `x` on a page whose
    /// side along `x` is `side`, all in half-EMUs, where the edge need not lie on a device dot.
    /// For a page offset whose product is binary32, it is the edge's own place in dots times
    /// the page entry, held as the nearest binary32 number, rounded to whole parts of a step
    /// and then to whole steps, each a half up, and taken to the nearest half-EMU: an edge
    /// between two dots takes the entry at its own place, not the offset of its nearest dot.
    /// For every other offset it is the edge moved by [`Self::of`].
    #[must_use]
    pub(crate) fn written_place(self, x: i64, side: i64) -> i64 {
        if let Self::Page {
            steps,
            parts,
            per_inch,
            product: OffsetProduct::Binary32 { dots_per_inch },
        } = self
            && let Some(place) =
                binary32_written_place(x, side, (steps, parts, per_inch), dots_per_inch)
        {
            return place;
        }
        x + self.of(x, side)
    }

    /// The offset of [`Self::of`] in `fraction`ths of a half-EMU, the nearest: the place is
    /// whole half-EMUs, and the offset a whole number of the writer's steps, which a
    /// half-EMU need not hold (the step of 1/3000 inch is 609.6 half-EMUs).
    #[must_use]
    pub fn of_in(self, x: i64, side: i64, fraction: i64) -> i64 {
        let fraction = i128::from(fraction.max(1));
        match self {
            Self::None => 0,
            Self::Share { share, bias, step } => {
                if share <= 0 || step <= 0 {
                    return 0;
                }
                let steps = div_round_i128(
                    i128::from(x) + i128::from(bias) * i128::from(share),
                    i128::from(step) * i128::from(share),
                );
                i64::try_from(steps * i128::from(step) * fraction).unwrap_or(0)
            }
            Self::Page {
                steps,
                parts,
                per_inch,
                product,
            } => {
                if side <= 0 || parts <= 0 || per_inch <= 0 || steps.1 <= 0 {
                    return 0;
                }
                if let OffsetProduct::Binary32 { dots_per_inch } = product {
                    return binary32_page_offset(
                        x,
                        side,
                        (steps, parts, per_inch),
                        (dots_per_inch, fraction),
                    )
                    .unwrap_or(0);
                }
                // The product rounds before the division.
                let parts = i128::from(parts);
                let product = div_round_i128(
                    i128::from(x) * i128::from(steps.0) * parts,
                    i128::from(steps.1) * i128::from(side),
                );
                let n = div_round_i128(product, parts);
                let inch = i128::from(Length::UNITS_PER_INCH);
                i64::try_from(div_round_i128(n * inch * fraction, i128::from(per_inch)))
                    .unwrap_or(0)
            }
        }
    }
}

/// The offset of [`OffsetProduct::Binary32`] of a place at `x` on a page whose side along `x` is
/// `side`, both in half-EMUs, with the page form's `steps`, `parts` and `per_inch`: the written
/// place of the place's whole dot less the dot's place, in `fraction`ths of a half-EMU. `None`
/// where a count does not fit or a number is not positive.
fn binary32_page_offset(
    x: i64,
    side: i64,
    (steps, parts, per_inch): (Fraction, i64, i64),
    (dots_per_inch, fraction): (i64, i128),
) -> Option<i64> {
    if dots_per_inch <= 0 {
        return None;
    }
    let inch = i128::from(Length::UNITS_PER_INCH);
    let dpi = i128::from(dots_per_inch);
    let dots = i64::try_from(div_round_i128(i128::from(side) * dpi, inch)).ok()?;
    let place = i64::try_from(div_round_i128(i128::from(x) * dpi, inch)).ok()?;
    let entry = page_entry(dots, (steps, parts, per_inch), dpi)?;
    // The whole parts of the written place, then its whole steps, each a half up.
    let written_parts = i128::from(entry.times(place).whole(false));
    let written = div_round_i128(written_parts, parts.into());
    // The written place less the dot's place, in half-EMUs: (written / per_inch - place / dpi)
    // inches.
    let difference = written
        .checked_mul(dpi)?
        .checked_sub(i128::from(place).checked_mul(per_inch.into())?)?;
    i64::try_from(div_round_i128(
        difference.checked_mul(inch)?.checked_mul(fraction)?,
        i128::from(per_inch).checked_mul(dpi)?,
    ))
    .ok()
}

/// The written place of [`Offset::written_place`] for [`OffsetProduct::Binary32`]: the place at
/// `x` in dots, `x dpi / inch`, times the page entry of the page's side `side`, held as the
/// nearest binary32 number, in whole parts and then whole steps, each a half up, back in
/// half-EMUs, the nearest. `None` where a count does not fit or a number is not positive.
fn binary32_written_place(
    x: i64,
    side: i64,
    (steps, parts, per_inch): (Fraction, i64, i64),
    dots_per_inch: i64,
) -> Option<i64> {
    if dots_per_inch <= 0 || parts <= 0 || per_inch <= 0 {
        return None;
    }
    let inch = i128::from(Length::UNITS_PER_INCH);
    let dpi = i128::from(dots_per_inch);
    let dots = i64::try_from(div_round_i128(i128::from(side) * dpi, inch)).ok()?;
    let entry = page_entry(dots, (steps, parts, per_inch), dpi)?;
    // entry * x dpi / inch, with the entry as its mantissa times a power of two.
    let (mantissa, exponent) = (i128::from(entry.mantissa()), entry.exponent());
    let mut numerator = mantissa.checked_mul(i128::from(x))?.checked_mul(dpi)?;
    let mut denominator = inch;
    let shift = exponent.unsigned_abs();
    if exponent >= 0 {
        numerator = numerator.checked_mul(1_i128.checked_shl(shift)?)?;
    } else {
        denominator = denominator.checked_mul(1_i128.checked_shl(shift)?)?;
    }
    let product = Binary32::nearest(numerator, denominator);
    let written_parts = i128::from(product.whole(false));
    let written = div_round_i128(written_parts, parts.into());
    i64::try_from(div_round_i128(
        written.checked_mul(inch)?,
        i128::from(per_inch),
    ))
    .ok()
}

/// The page entry of a side of `dots` whole dots, `dpi` to the inch, with the page form's
/// `steps`, `parts` and `per_inch`: `parts (per_inch / dpi + steps / dots)`, held as the nearest
/// binary32 number. `None` where the side is not positive or a count does not fit.
fn page_entry(
    dots: i64,
    (steps, parts, per_inch): (Fraction, i64, i64),
    dpi: i128,
) -> Option<Binary32> {
    if dots <= 0 {
        return None;
    }
    // parts (per_inch / dpi + c / D) = parts (per_inch D c.1 + c.0 dpi) / (dpi D c.1).
    let (gain, over) = (i128::from(steps.0), i128::from(steps.1));
    let numerator = i128::from(per_inch)
        .checked_mul(dots.into())?
        .checked_mul(over)?
        .checked_add(gain.checked_mul(dpi)?)?
        .checked_mul(parts.into())?;
    let denominator = dpi.checked_mul(dots.into())?.checked_mul(over)?;
    Some(Binary32::nearest(numerator, denominator))
}

/// A box's left edge, top edge, width and height, `(x, y, wide, tall)`, with each edge moved by
/// the writer's horizontal offset `across` or vertical offset `down` of its place, on a page
/// `width` by `height`.
fn offset_box(
    (x, y, wide, tall): (Length, Length, Length, Length),
    (across, down): (Offset, Offset),
    (width, height): (Length, Length),
) -> (Length, Length, Length, Length) {
    let moved = |place: i64, offset: Offset, side: Length| place + offset.of(place, side.units());
    let (left, right) = (
        moved(x.units(), across, width),
        moved(x.units() + wide.units(), across, width),
    );
    let (top, bottom) = (
        moved(y.units(), down, height),
        moved(y.units() + tall.units(), down, height),
    );
    (
        Length::from_units(left),
        Length::from_units(top),
        Length::from_units(right - left),
        Length::from_units(bottom - top),
    )
}

/// A number as a fraction: its numerator and its denominator, which is positive.
pub type Fraction = (i64, i64);

/// The most page heights for which a writer holds a factor of its stretch
/// ([`Writer::with_stretch_factors`]).
pub const STRETCH_HEIGHTS: usize = 16;

/// How a target's PDF writer writes the numbers of a page that it decides itself, such as the
/// page size, and the files of its pictures. Layout gives each page its exact size, and the
/// output stage applies the writer to the finished display list. The target's profile says
/// which writer it uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writer {
    page_sides: PageSides,
    vertical_stretch: i64,
    glyph_stretch_step: Option<Length>,
    stretch_offset: Fraction,
    stretch_factors: [(i64, Fraction); STRETCH_HEIGHTS],
    stretch_heights: usize,
    digits: Option<NonZeroU32>,
    least_decimals: u32,
    rectangle_steps: Option<NonZeroU32>,
    baseline_steps: Option<NonZeroU32>,
    picture_digits: Option<NonZeroU32>,
    horizontal_offset: WriterOffset,
    vertical_offset: WriterOffset,
    jpeg_quality: Option<JpegQuality>,
    jpeg_share: Option<JpegShare>,
    jpeg_sample: Option<JpegSample>,
    picture_density: Option<PictureDensity>,
    palette_density: Option<PaletteDensity>,
    picture_crop: PictureCrop,
    alpha_mix: AlphaMix,
    color_effects: ColorEffectsOrder,
    linear_limit: LinearLimit,
    dashed_lines: DashedLines,
}

/// How a writer mixes the colors of a picture with an alpha when it resamples the picture
/// ([`Writer::with_alpha_mix`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlphaMix {
    /// Each color as it is, whatever its alpha.
    Plain,
    /// Each color weighted by its alpha: the writer multiplies each color by its alpha over
    /// 255, rounds it to a whole level, resamples it with the alpha, and divides each new
    /// color by its new alpha. A clear pixel's color then adds nothing, and a color whose new
    /// alpha is 0 is 0.
    Weighted,
}

/// The color that a reader shows for a pixel whose color a writer multiplied by its alpha on a
/// black matte (a soft mask marked `/Matte [0 0 0]`): each color times 255 over the alpha,
/// rounded to the nearest level and at most 255, and 0 where the alpha is 0. The alpha stays.
#[must_use]
pub fn divided_by_alpha([red, green, blue, alpha]: [u8; 4]) -> [u8; 4] {
    let divided = |color: u8| match u32::from(alpha) {
        0 => 0,
        alpha => {
            let level = (u32::from(color) * u32::from(u8::MAX) * 2 + alpha) / (alpha * 2);
            u8::try_from(level).unwrap_or(u8::MAX)
        }
    };
    [divided(red), divided(green), divided(blue), alpha]
}

/// How a writer writes a cropped picture, a picture whose crop shows only its visible part
/// ([`Writer::with_picture_crop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PictureCrop {
    /// Its whole file, under a clip to the visible part.
    WholeFileUnderClip,
    /// The pixels of its visible part only, at the visible part's place and size and with no
    /// clip. The writer rounds the visible part's left and top edges and its size to the
    /// nearest whole pixels of the file, a half up, and resamples the part as a picture of its
    /// own. A side of the visible part beyond the file ends at the file's edge
    /// ([`ImageItem::shown`]).
    VisiblePart,
    /// The pixels of its visible part only, as [`Self::VisiblePart`], except that a part that
    /// the mean of the area resamples comes from the whole file at the part's scale: on each
    /// axis, the written count over the part's count. The writer resamples the whole file by
    /// the mean of the area to its count times that scale, rounded to the nearest whole pixel,
    /// a half up, and takes written pixel `x` at the place of the part's first pixel times the
    /// scale, plus `x`, by the linear interpolation.
    VisiblePartAtScale,
}

impl PictureCrop {
    /// Whether the writer keeps only the pixels of a cropped picture's visible part.
    #[must_use]
    pub const fn keeps_visible_part(self) -> bool {
        !matches!(self, Self::WholeFileUnderClip)
    }
}

/// When a writer applies a picture's color effects, such as gray or black and white, to a
/// picture that it resamples ([`Writer::with_color_effects`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorEffectsOrder {
    /// To the resampled pixels: the writer resamples the file's pixels and the picture's
    /// effects apply as the picture is drawn.
    AfterResampling,
    /// To the file's own pixels: the writer applies the picture's effects first, resamples
    /// the result and writes it, so a black and white picture keeps the filter's gray levels
    /// at its edges.
    BeforeResampling,
}

/// How a writer places the dashes of a line of a dash style, which a group of the line's
/// dashes holds ([`GroupPlaces::Dashes`], [`Writer::with_dashed_lines`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DashedLines {
    /// Each dash on its own: the dash, cut at the line's ends, at the places of a filled
    /// rectangle.
    EachDash,
    /// The line at once, as a PDF strokes a line with a dash array: the line's box at the
    /// places of a filled rectangle, and each dash from the box's placed start by its exact
    /// distance along the line, across at the box's placed edges, cut at the placed box.
    WholeLine,
}

/// The quality of the tables of ITU-T T.81 Annex K at which a writer writes a JPEG picture
/// again: 1 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegQuality(u8);

impl JpegQuality {
    /// The quality `quality`, or `None` outside 1 to 100.
    #[must_use]
    pub const fn new(quality: u8) -> Option<Self> {
        if quality >= 1 && quality <= 100 {
            Some(Self(quality))
        } else {
            None
        }
    }

    /// The quality, from 1 to 100.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// The share of a picture's color under Flate below which a writer writes a picture that is not
/// JPEG as a JPEG file ([`Writer::with_jpeg_share`]), in thousandths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegShare(u16);

impl JpegShare {
    /// The share of `thousandths` of a whole, or `None` outside 1 to 1,000.
    #[must_use]
    pub const fn new(thousandths: u16) -> Option<Self> {
        if thousandths >= 1 && thousandths <= 1000 {
            Some(Self(thousandths))
        } else {
            None
        }
    }

    /// The share in thousandths, from 1 to 1,000.
    #[must_use]
    pub const fn thousandths(self) -> u16 {
        self.0
    }

    /// Whether a JPEG file of `jpeg` bytes is smaller than this share of a Flate stream of
    /// `flate` bytes.
    #[must_use]
    pub fn takes(self, jpeg: usize, flate: usize) -> bool {
        let (Ok(jpeg), Ok(flate)) = (u128::try_from(jpeg), u128::try_from(flate)) else {
            return false;
        };
        jpeg * 1000 < u128::from(self.0) * flate
    }
}

/// The second test of a writer that writes a picture that its JPEG share takes as a JPEG file
/// ([`Writer::with_jpeg_sample`]). The picture stays a JPEG file when its color under Flate is
/// at least the whole share of its raw color, or when the estimate from its sample reaches both
/// the sample share of its color under Flate and the floor in bytes; else it stays lossless. The
/// sample is [`Self::STRIPS`] strips of [`Self::ROWS`] rows ([`Self::strips`]), and the estimate
/// is the sum of the strips' colors under Flate, each strip compressed on its own, times the
/// picture's height over the sample's [`Self::STRIPS`] times [`Self::ROWS`] rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegSample {
    share: u16,
    floor: u32,
    whole: u16,
}

impl JpegSample {
    /// The strips of the sample.
    pub const STRIPS: usize = 16;
    /// The rows of each strip of the sample.
    pub const ROWS: usize = 8;

    /// The test with the sample share and the whole share in thousandths, each from 1 to 1,000,
    /// and the floor in bytes, at least 1; `None` outside them.
    #[must_use]
    pub const fn new(share: u16, floor: u32, whole: u16) -> Option<Self> {
        if share >= 1 && share <= 1000 && whole >= 1 && whole <= 1000 && floor >= 1 {
            Some(Self {
                share,
                floor,
                whole,
            })
        } else {
            None
        }
    }

    /// The rows of each strip of the sample of a picture `height` rows high: from the row
    /// `k * height / STRIPS`, rounded down, for `k` from 0 to `STRIPS - 1`, [`Self::ROWS`] rows
    /// or as many as the picture has below it. The strips of a picture below `STRIPS` times
    /// `ROWS` rows overlap.
    pub fn strips(height: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        (0..Self::STRIPS).map(move |k| {
            let start = k.saturating_mul(height) / Self::STRIPS;
            start..start.saturating_add(Self::ROWS).min(height)
        })
    }

    /// Whether a picture `height` rows high whose sample takes `sample` bytes under Flate and
    /// whose color takes `flate` bytes under Flate of `raw` raw bytes stays a JPEG file.
    #[must_use]
    pub fn takes(self, sample: usize, height: usize, (flate, raw): (usize, usize)) -> bool {
        let (Ok(sample), Ok(height), Ok(flate), Ok(raw), Ok(rows)) = (
            u128::try_from(sample),
            u128::try_from(height),
            u128::try_from(flate),
            u128::try_from(raw),
            u128::try_from(Self::STRIPS * Self::ROWS),
        ) else {
            return false;
        };
        let estimate = sample * height;
        flate * 1000 >= u128::from(self.whole) * raw
            || (estimate * 1000 >= u128::from(self.share) * flate * rows
                && estimate >= u128::from(self.floor) * rows)
    }
}

/// The density to which a writer resamples a dense picture: a direction whose pixels lie at
/// `limit_ppi` per inch of its drawn size or closer gets the most pixels below `ppi` per inch
/// ([`Writer::resampled_size`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureDensity {
    /// The density from which a direction is resampled, in pixels per inch.
    pub limit_ppi: NonZeroU32,
    /// The density below which a resampled direction stays, in pixels per inch.
    pub ppi: NonZeroU32,
}

/// The class of a PNG picture file of a palette that a writer with a palette density
/// resamples by limits of its own ([`PaletteDensity`]). Each class has no `tRNS` chunk. A file
/// of another kind, a palette with a `tRNS` chunk, a palette of 2 bits and a palette of more
/// than 1 bit whose entries are all gray have no class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaletteClass {
    /// A palette of 1 bit, with gray or color entries.
    OneBit,
    /// A palette of 4 bits with an entry that is not gray.
    FourBitColor,
    /// A palette of 8 bits with an entry that is not gray.
    EightBitColor,
}

/// The limits and the density with which a writer resamples a PNG picture of a palette of a
/// class ([`PaletteClass`]) in place of those of its picture density ([`PictureDensity`]): a
/// direction is dense from its class's limit per inch, a dense direction of a 1-bit palette
/// gets the most pixels below `one_bit_ppi` per inch, each found by the file's pixel under its
/// centre ([`Resampler::CentrePixel`]), and a dense direction of another class gets the most
/// pixels below the picture density's pixels per inch, found by the filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteDensity {
    /// The density from which a direction of a 1-bit palette is resampled, in pixels per inch.
    pub one_bit_limit_ppi: NonZeroU32,
    /// The density below which a resampled direction of a 1-bit palette stays, in pixels per
    /// inch.
    pub one_bit_ppi: NonZeroU32,
    /// The density from which a direction of a 4-bit color palette is resampled, in pixels per
    /// inch.
    pub four_bits_limit_ppi: NonZeroU32,
    /// The density from which a direction of an 8-bit color palette is resampled, in pixels per
    /// inch.
    pub eight_bits_limit_ppi: NonZeroU32,
}

/// How a writer finds the pixels of a picture that it resamples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resampler {
    /// Its filter, which mixes the file's pixels that each new pixel covers: the linear
    /// interpolation for the pictures that the limit names, else the mean of the covered area.
    Filter(LinearLimit),
    /// Each new pixel takes the file's pixel under its centre.
    CentrePixel,
}

/// The pictures that a writer's filter resamples by the linear interpolation; it takes the mean
/// of the covered area for the others ([`Writer::with_linear_limit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinearLimit {
    /// The pictures of at most this many source pixels.
    Pixels(NonZeroU32),
    /// The pictures with no side of more than this many source pixels.
    Side(NonZeroU32),
}

impl LinearLimit {
    /// Whether the filter resamples a picture of `pixels` (across, down) by the linear
    /// interpolation.
    #[must_use]
    pub fn takes_linear(self, (width, height): (usize, usize)) -> bool {
        let most = |count: NonZeroU32| usize::try_from(count.get()).unwrap_or(usize::MAX);
        match self {
            Self::Pixels(count) => width.saturating_mul(height) <= most(count),
            Self::Side(count) => width.max(height) <= most(count),
        }
    }
}

/// The limit of a new writer: the linear interpolation up to 2^17 source pixels.
const DEFAULT_LINEAR_LIMIT: LinearLimit = match NonZeroU32::new(1 << 17) {
    Some(count) => LinearLimit::Pixels(count),
    None => LinearLimit::Pixels(NonZeroU32::MIN),
};

impl Writer {
    /// A writer that rounds the page size to the nearest whole step of `page_step`, a half
    /// step up, or `None` when the step is not positive ([`Self::with_page_sides`]).
    #[must_use]
    pub const fn new(page_step: Length) -> Option<Self> {
        if let Some(page_sides) = PageSides::new(page_step) {
            Some(Self {
                page_sides,
                vertical_stretch: 0,
                glyph_stretch_step: None,
                stretch_offset: (0, 1),
                stretch_factors: [(0, (1, 1)); STRETCH_HEIGHTS],
                stretch_heights: 0,
                digits: None,
                least_decimals: 0,
                rectangle_steps: None,
                baseline_steps: None,
                picture_digits: None,
                horizontal_offset: WriterOffset::NONE,
                vertical_offset: WriterOffset::NONE,
                jpeg_quality: None,
                jpeg_share: None,
                jpeg_sample: None,
                picture_density: None,
                palette_density: None,
                picture_crop: PictureCrop::WholeFileUnderClip,
                alpha_mix: AlphaMix::Plain,
                color_effects: ColorEffectsOrder::AfterResampling,
                linear_limit: DEFAULT_LINEAR_LIMIT,
                dashed_lines: DashedLines::EachDash,
            })
        } else {
            None
        }
    }

    /// The same writer, which writes the file of each JPEG picture of a page again as a
    /// baseline JPEG file with the quantization tables of ITU-T T.81 Annex K scaled to
    /// `quality`, its chroma halved across and down, or keeps each file for `None`. This
    /// crate holds no decoder, so the output stage writes the files ([`Self::jpeg_quality`]).
    #[must_use]
    pub const fn with_jpeg_quality(self, quality: Option<JpegQuality>) -> Self {
        Self {
            jpeg_quality: quality,
            ..self
        }
    }

    /// The quality at which the writer writes each JPEG picture of a page again, or `None`
    /// when it keeps each file ([`Self::with_jpeg_quality`]).
    #[must_use]
    pub const fn jpeg_quality(&self) -> Option<JpegQuality> {
        self.jpeg_quality
    }

    /// The same writer, which writes an opaque PNG picture without a palette as a JPEG file at
    /// its JPEG quality ([`Self::with_jpeg_quality`]) when that file is smaller than `share` of
    /// the picture's color under Flate, and keeps it lossless otherwise, or keeps every such
    /// picture lossless for `None`. The output stage writes the files ([`Self::jpeg_share`]).
    #[must_use]
    pub const fn with_jpeg_share(self, share: Option<JpegShare>) -> Self {
        Self {
            jpeg_share: share,
            ..self
        }
    }

    /// The share of the color under Flate below which the writer writes an opaque PNG picture
    /// as a JPEG file, or `None` when it keeps each one lossless ([`Self::with_jpeg_share`]).
    #[must_use]
    pub const fn jpeg_share(&self) -> Option<JpegShare> {
        self.jpeg_share
    }

    /// The same writer, which keeps a picture that its JPEG share takes ([`Self::jpeg_share`])
    /// a JPEG file only when `sample` takes it too, and writes it lossless otherwise, or which
    /// asks no second test for `None` ([`Self::jpeg_sample`]).
    #[must_use]
    pub const fn with_jpeg_sample(self, sample: Option<JpegSample>) -> Self {
        Self {
            jpeg_sample: sample,
            ..self
        }
    }

    /// The second test of a picture that the JPEG share takes, or `None` when the writer asks
    /// none ([`Self::with_jpeg_sample`]).
    #[must_use]
    pub const fn jpeg_sample(&self) -> Option<JpegSample> {
        self.jpeg_sample
    }

    /// The same writer, which writes a picture whose pixels lie as close as the density's
    /// limit per inch across or down, or closer, with fewer pixels in that direction: the most
    /// that stay below the density's pixels per inch ([`Self::resampled_size`]). `None` keeps
    /// every picture's pixels.
    #[must_use]
    pub const fn with_picture_density(self, density: Option<PictureDensity>) -> Self {
        Self {
            picture_density: density,
            ..self
        }
    }

    /// The same writer, which resamples a PNG picture of a palette of a class by the limits and
    /// the density of `density` ([`PaletteDensity`]). `None` resamples it as any other picture.
    /// A writer without a picture density keeps every picture's pixels, also with a palette
    /// density.
    #[must_use]
    pub const fn with_palette_density(self, density: Option<PaletteDensity>) -> Self {
        Self {
            palette_density: density,
            ..self
        }
    }

    /// The same writer, which writes a cropped picture as `crop` says ([`PictureCrop`]).
    #[must_use]
    pub const fn with_picture_crop(self, crop: PictureCrop) -> Self {
        Self {
            picture_crop: crop,
            ..self
        }
    }

    /// How the writer writes a cropped picture ([`Self::with_picture_crop`]). This crate holds
    /// no decoder, so the output stage cuts the files.
    #[must_use]
    pub const fn picture_crop(&self) -> PictureCrop {
        self.picture_crop
    }

    /// The same writer, which places the dashes of a line of a dash style as `lines` says
    /// ([`DashedLines`]). A new writer places each dash on its own.
    #[must_use]
    pub const fn with_dashed_lines(self, lines: DashedLines) -> Self {
        Self {
            dashed_lines: lines,
            ..self
        }
    }

    /// The same writer, which mixes the colors of a picture with an alpha as `mix` says when
    /// it resamples the picture ([`AlphaMix`]).
    #[must_use]
    pub const fn with_alpha_mix(self, mix: AlphaMix) -> Self {
        Self {
            alpha_mix: mix,
            ..self
        }
    }

    /// How the writer mixes the colors of a picture with an alpha when it resamples it
    /// ([`Self::with_alpha_mix`]). This crate holds no decoder, so the output stage resamples
    /// the files.
    #[must_use]
    pub const fn alpha_mix(&self) -> AlphaMix {
        self.alpha_mix
    }

    /// The same writer, which applies a picture's color effects to a picture that it
    /// resamples as `order` says ([`ColorEffectsOrder`]). A new writer applies them after the
    /// resampling.
    #[must_use]
    pub const fn with_color_effects(self, order: ColorEffectsOrder) -> Self {
        Self {
            color_effects: order,
            ..self
        }
    }

    /// When the writer applies a picture's color effects to a picture that it resamples
    /// ([`Self::with_color_effects`]). This crate holds no decoder, so the output stage
    /// resamples the files.
    #[must_use]
    pub const fn color_effects(&self) -> ColorEffectsOrder {
        self.color_effects
    }

    /// The same writer, whose filter resamples the pictures that `limit` names by the linear
    /// interpolation and the others by the mean of the covered area ([`LinearLimit`]). A new
    /// writer takes the linear interpolation up to 2^17 source pixels.
    #[must_use]
    pub const fn with_linear_limit(self, limit: LinearLimit) -> Self {
        Self {
            linear_limit: limit,
            ..self
        }
    }

    /// The significant digits with which the writer writes a glyph's baseline, and a
    /// rectangle's bottom edge and height ([`Self::with_digits`]); `None` keeps them exact.
    #[must_use]
    pub const fn digits(&self) -> Option<NonZeroU32> {
        self.digits
    }

    /// The least decimals with which the writer prints a glyph's baseline and a rectangle's
    /// numbers ([`Self::with_least_decimals`]).
    #[must_use]
    pub const fn least_decimals(&self) -> u32 {
        self.least_decimals
    }

    /// The steps per inch on which the writer holds a filled rectangle's edges
    /// ([`Self::with_rectangle_steps`]); `None` holds the exact edges.
    #[must_use]
    pub const fn rectangle_steps(&self) -> Option<NonZeroU32> {
        self.rectangle_steps
    }

    /// The steps per inch whose whole count the writer converts to the points of a glyph's
    /// baseline ([`Self::with_baseline_steps`]); `None` holds the baseline's own points.
    #[must_use]
    pub const fn baseline_steps(&self) -> Option<NonZeroU32> {
        self.baseline_steps
    }

    /// The pixel size at which the writer writes a picture of `pixels` that fills `size` on
    /// the page, or `None` when it keeps the picture's pixels: with a limit
    /// ([`Self::with_picture_density`]), a direction whose pixels lie at the limit per inch of
    /// its size or closer gets the largest pixel count below the writer's density on that
    /// size, and a direction that is less dense than the limit keeps its pixels, even when it
    /// is denser than the writer's density. The size is the one at which the picture is drawn,
    /// with no cut to whole twips of its own. A PNG picture of a palette of a `palette` class
    /// takes the limit and the density of the writer's palette density, when it has one
    /// ([`Self::with_palette_density`]). The answer also says how the writer finds the new
    /// pixels, its filter with the writer's limit ([`Self::with_linear_limit`]) for every class
    /// but a 1-bit palette.
    #[must_use]
    pub fn resampled_size(
        &self,
        pixels: (usize, usize),
        size: (Length, Length),
        palette: Option<PaletteClass>,
    ) -> Option<((usize, usize), Resampler)> {
        let density = self.picture_density?;
        let filter = Resampler::Filter(self.linear_limit);
        let (limit_ppi, ppi, resampler) = match (self.palette_density, palette) {
            (Some(palettes), Some(PaletteClass::OneBit)) => (
                palettes.one_bit_limit_ppi,
                palettes.one_bit_ppi,
                Resampler::CentrePixel,
            ),
            (Some(palettes), Some(PaletteClass::FourBitColor)) => {
                (palettes.four_bits_limit_ppi, density.ppi, filter)
            }
            (Some(palettes), Some(PaletteClass::EightBitColor)) => {
                (palettes.eight_bits_limit_ppi, density.ppi, filter)
            }
            _ => (density.limit_ppi, density.ppi, filter),
        };
        let inch = i128::from(Length::UNITS_PER_INCH);
        // A direction is dense when count * inch >= limit * size, and then gets the largest
        // count below the density on its size: count * inch < ppi * size. Another direction
        // keeps its count.
        let written = |count: usize, length: Length| {
            let units = i128::from(length.units());
            let pixels = i128::try_from(count).unwrap_or(i128::MAX);
            if pixels * inch < i128::from(limit_ppi.get()) * units {
                return count;
            }
            let most = (i128::from(ppi.get()) * units - 1) / inch;
            usize::try_from(most).map_or(count, |most| most.min(count))
        };
        let (width, height) = size;
        if width.units() <= 0 || height.units() <= 0 {
            return None;
        }
        let new = (written(pixels.0, width), written(pixels.1, height));
        (new != pixels && new.0 > 0 && new.1 > 0).then_some((new, resampler))
    }

    /// The writer that places every point of a page as if the page were `steps` page steps
    /// taller: a point at `y` from the page's top goes to `y (H + s) / H`, with `H` the page's
    /// height and `s` the steps' length.
    #[must_use]
    pub const fn with_vertical_stretch(self, steps: i64) -> Self {
        Self {
            vertical_stretch: steps,
            ..self
        }
    }

    /// The same writer, which rounds how far its vertical stretch moves a glyph's baseline, and
    /// a filled rectangle's top and bottom edges, to the nearest whole `step`, a half step up,
    /// and places them at their layout place plus that rounded distance. Other items, and all
    /// items for `None`, move by the exact stretch. `None` when the step is not positive.
    #[must_use]
    pub const fn with_glyph_stretch_step(self, step: Option<Length>) -> Option<Self> {
        match step {
            Some(step) if step.units() <= 0 => None,
            Some(step) => Some(Self {
                glyph_stretch_step: Some(step),
                ..self
            }),
            None => Some(Self {
                glyph_stretch_step: None,
                ..self
            }),
        }
    }

    /// The same writer, which counts the steps of a glyph's baseline, and of a filled
    /// rectangle's top and bottom edges, on a page whose written height `factors` names as
    /// `round(s × r + offset)`, a half up, with `s` the exact stretch in steps and `r` the
    /// height's factor, each a fraction. On a page of another height, it rounds `s` itself
    /// ([`Self::with_glyph_stretch_step`]). `None` when `factors` names more than
    /// [`STRETCH_HEIGHTS`] heights, or a fraction has no positive denominator.
    #[must_use]
    pub fn with_stretch_factors(
        self,
        offset: Fraction,
        factors: &[(Length, Fraction)],
    ) -> Option<Self> {
        if factors.len() > STRETCH_HEIGHTS
            || offset.1 <= 0
            || factors.iter().any(|(_, factor)| factor.1 <= 0)
        {
            return None;
        }
        let mut table = [(0, (1, 1)); STRETCH_HEIGHTS];
        for (slot, (height, factor)) in table.iter_mut().zip(factors) {
            *slot = (height.units(), *factor);
        }
        Some(Self {
            stretch_offset: offset,
            stretch_factors: table,
            stretch_heights: factors.len(),
            ..self
        })
    }

    /// The factor and offset with which the writer counts the steps of its stretch on a page
    /// whose written height is `height` ([`Self::with_stretch_factors`]): those of the table,
    /// or a factor of 1 and no offset for a height that it does not name.
    fn stretch_factor(&self, height: Length) -> (Fraction, Fraction) {
        self.stretch_factors
            .iter()
            .take(self.stretch_heights)
            .find(|(written, _)| *written == height.units())
            .map_or(((1, 1), (0, 1)), |(_, factor)| {
                (*factor, self.stretch_offset)
            })
    }

    /// The same writer, which writes a glyph's baseline, and a rectangle's bottom edge and
    /// height, as their distances from the page's bottom edge in points, subtracted in single
    /// precision and printed with `digits` significant digits, a half rounded up, and places
    /// them there. `None` keeps the places exact.
    #[must_use]
    pub const fn with_digits(self, digits: Option<NonZeroU32>) -> Self {
        Self { digits, ..self }
    }

    /// The same writer, which prints each number of a glyph's baseline, a filled rectangle, and
    /// an upright picture's matrix with its digits ([`Self::with_digits`],
    /// [`Self::with_picture_digits`]) but with at least `decimals` decimals: from 1,000 pt,
    /// where five significant digits leave one decimal, a writer with 2 prints a distance of
    /// 1,007.88 pt as `1007.88` and a picture height of 1,234.65 pt as `1234.65`. Zero leaves
    /// the significant digits alone.
    #[must_use]
    pub const fn with_least_decimals(self, decimals: u32) -> Self {
        Self {
            least_decimals: decimals,
            ..self
        }
    }

    /// The same writer, which holds each edge of a filled rectangle as the single-precision
    /// product of its whole steps of `1/per_inch` inch and the step in points in single
    /// precision, and writes with its digits the left edge, the bottom edge from the page's
    /// foot, and the width and height as differences of those edges subtracted in single
    /// precision. `None` keeps the single-precision numbers of the exact edge, width and
    /// height.
    #[must_use]
    pub const fn with_rectangle_steps(self, per_inch: Option<NonZeroU32>) -> Self {
        Self {
            rectangle_steps: per_inch,
            ..self
        }
    }

    /// The same writer, which holds a glyph's baseline as its whole count of steps of
    /// `1/per_inch` inch and converts the count to points in single precision, the count
    /// divided by `per_inch` and the quotient multiplied by 72, before it subtracts the
    /// baseline from the page's height and prints it with its digits. `None` holds the
    /// baseline's own points in single precision.
    #[must_use]
    pub const fn with_baseline_steps(self, per_inch: Option<NonZeroU32>) -> Self {
        Self {
            baseline_steps: per_inch,
            ..self
        }
    }

    /// The same writer, which writes an upright image's matrix as it writes a rectangle with
    /// `digits` significant digits ([`Self::with_digits`]): its left edge, width, height and
    /// bottom edge, and places the image there ([`Self::place_pictures`]). `None` keeps the
    /// image's place exact.
    #[must_use]
    pub const fn with_picture_digits(self, digits: Option<NonZeroU32>) -> Self {
        Self {
            picture_digits: digits,
            ..self
        }
    }

    /// Places each upright image of a display list where the writer writes its matrix with its
    /// picture digits ([`Self::with_picture_digits`]) on its page. The output stage calls this
    /// after it has written the pictures' files again, so that a cropped picture drawn at its
    /// clip is placed as it is drawn. Images inside a group of the page's items
    /// ([`GroupPlaces`]) are placed as the page's; images inside a group of a picture's
    /// own items ([`GroupPlaces::Own`]) keep their places, as in [`Self::finish`].
    pub fn place_pictures(&self, list: &mut DisplayList) {
        let Some(digits) = self.picture_digits else {
            return;
        };
        let digits = (digits.get(), self.least_decimals);
        for page in &mut list.pages {
            place_page_pictures(page.height, digits, &mut page.items);
        }
    }

    /// The same writer, which moves the left and right edges of a filled rectangle right by
    /// `offset` of each edge's place from the page's left edge, as the writer offsets a text
    /// object's start.
    #[must_use]
    pub const fn with_horizontal_offset(self, offset: WriterOffset) -> Self {
        Self {
            horizontal_offset: offset,
            ..self
        }
    }

    /// The same writer, which moves a glyph's baseline, and a filled rectangle's top and
    /// bottom edges, down by `offset` of each place from the page's top edge, after its
    /// vertical stretch.
    #[must_use]
    pub const fn with_vertical_offset(self, offset: WriterOffset) -> Self {
        Self {
            vertical_offset: offset,
            ..self
        }
    }

    /// The writer's offsets across and down a page `width` by `height` in a section of
    /// `orientation` ([`Self::with_horizontal_offset`], [`Self::with_vertical_offset`],
    /// [`WriterOffset::on_page`]).
    fn page_offsets(
        &self,
        width: Length,
        height: Length,
        orientation: Orientation,
    ) -> (Offset, Offset) {
        let (width, height) = (width.units(), height.units());
        (
            self.horizontal_offset.on_page(width, height, orientation).0,
            self.vertical_offset.on_page(width, height, orientation).1,
        )
    }

    /// The offsets across and down with which the writer places the items of a page `width` by
    /// `height` in a section of `orientation`; unstable helper behind the `development` feature.
    #[cfg(feature = "development")]
    #[must_use]
    pub fn development_page_offsets(
        &self,
        width: Length,
        height: Length,
        orientation: Orientation,
    ) -> (Offset, Offset) {
        self.page_offsets(width, height, orientation)
    }

    /// The page side that the writer writes for a side of `length`, as its page sides say
    /// ([`PageSides::side`]).
    #[must_use]
    pub const fn page_side(&self, length: Length) -> Length {
        self.page_sides.side(length)
    }

    /// The same writer, which writes the sides of a page as `sides` says, in their steps: the
    /// page box, and the page's side that the page offset reads. A new writer writes the
    /// nearest whole step of its page step to the exact side.
    #[must_use]
    pub const fn with_page_sides(self, sides: PageSides) -> Self {
        Self {
            page_sides: sides,
            ..self
        }
    }

    /// How the writer writes the sides of a page ([`Self::with_page_sides`]).
    #[must_use]
    pub const fn page_sides(&self) -> PageSides {
        self.page_sides
    }

    /// Gives every page of a display list the size that the writer writes, and places its
    /// points as the writer's vertical stretch, offsets and digits say. The items of a group of
    /// a picture's own items keep their places: the writer writes them inside the picture,
    /// where none of these reach them. The items of a group of the page's items, such as the
    /// text of a text box under its clip, take the page's places.
    pub fn finish(&self, list: &mut DisplayList) {
        for page in &mut list.pages {
            page.width = self.page_side(page.width);
            page.height = self.page_side(page.height);
            let extra = self.vertical_stretch * self.page_sides.step().units();
            let stretch = (extra != 0 && page.height.units() > 0).then(|| {
                let (factor, offset) = self.stretch_factor(page.height);
                Stretch {
                    taller: page.height.units() + extra,
                    height: page.height.units(),
                    glyph_step: self.glyph_stretch_step,
                    factor,
                    offset,
                }
            });
            if let Some(stretch) = &stretch {
                for item in &mut page.items {
                    stretch.item(item);
                }
            }
            self.offset_items(page);
            if let Some(digits) = self.digits {
                let digits = (digits.get(), self.least_decimals);
                for item in &mut page.items {
                    self.write_digits(page.height, digits, item);
                }
            }
            self.place_dashes(page, stretch.as_ref());
            stroke_items(&mut page.items);
        }
    }

    /// Moves the filled rectangles of a page by the writer's horizontal and vertical offsets,
    /// its glyphs' baselines by the vertical one, and the points of a table cell's clip
    /// ([`GroupPlaces::Cell`]) and the points and the upright pictures' edges of a group whose
    /// every point the writer places ([`GroupPlaces::Points`]) as a rectangle's edges, and each
    /// edge of a stroked rectangle ([`GroupPlaces::Stroked`]) at its own place.
    fn offset_items(&self, page: &mut Page) {
        let (width, height) = (page.width, page.height);
        let (across, down_offset) = self.page_offsets(width, height, page.orientation);
        let down =
            |y: Length| Length::from_units(y.units() + down_offset.of(y.units(), height.units()));
        let place = |point: &mut Point| {
            let x = point.x.units();
            point.x = Length::from_units(x + across.of(x, width.units()));
            point.y = down(point.y);
        };
        offset_all(&mut page.items, &|item| match item {
            Item::Rect(rect) => {
                (rect.x, rect.y, rect.width, rect.height) = offset_box(
                    (rect.x, rect.y, rect.width, rect.height),
                    (across, down_offset),
                    (width, height),
                );
            }
            Item::Glyphs(run) => {
                for glyph in &mut run.glyphs {
                    glyph.y = down(glyph.y);
                }
            }
            Item::Group(group) if group.places == GroupPlaces::Cell => {
                let clip = group.clip.iter_mut().flat_map(|clip| &mut clip.commands);
                clip.flat_map(PathCommand::points_mut).for_each(place);
            }
            Item::Group(group) if group.places == GroupPlaces::Points => {
                group.points_mut().for_each(place);
                place_pictures(&mut group.items, (across, down_offset), (width, height));
            }
            Item::Group(group) if matches!(group.places, GroupPlaces::Stroked { .. }) => {
                place_edges(&mut group.items, (across, down_offset), (width, height));
            }
            Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_)
            | Item::Image(_)
            | Item::Group(_) => {}
        });
    }

    /// A filled rectangle's left edge, top edge, width and height, `exact`, as the writer
    /// writes them with `digits`, its significant digits and least decimals, on a page of
    /// `height`: held on its steps where it has them ([`held_box`]), else as [`written_box`]
    /// writes them.
    fn written_rect(&self, height: Length, digits: Digits, exact: Box4) -> Box4 {
        self.rectangle_steps
            .and_then(|steps| held_box(height, exact, (digits, i64::from(steps.get()))))
            .unwrap_or_else(|| written_box(height, exact, digits))
    }

    /// Places the dashes of each line of a dash style on `page`, at any depth below the groups
    /// whose items the writer places ([`GroupPlaces::Dashes`]), after the page's other items,
    /// with the page's `stretch`, as [`DashedLines`] says ([`lay_dashes`]).
    fn place_dashes(&self, page: &mut Page, stretch: Option<&Stretch>) {
        let size = (page.width, page.height);
        let offsets = self.page_offsets(page.width, page.height, page.orientation);
        let place = |exact: Box4| self.placed_box(exact, stretch, offsets, size);
        lay_dashes(&mut page.items, &place, self.dashed_lines);
    }

    /// A filled rectangle's left edge, top edge, width and height, `exact`, where the writer
    /// places them on a page of `size` with the page's `stretch` and `offsets`: stretched,
    /// moved by the offsets and written with the writer's digits, as the steps of
    /// [`Self::finish`] place a filled rectangle of the page.
    fn placed_box(
        &self,
        exact: Box4,
        stretch: Option<&Stretch>,
        offsets: (Offset, Offset),
        size: (Length, Length),
    ) -> Box4 {
        let (x, mut y, width, mut height) = exact;
        if let Some(stretch) = stretch {
            (y, height) = stretch.stepped_span((y, height));
        }
        let moved = offset_box((x, y, width, height), offsets, size);
        match self.digits {
            Some(digits) => self.written_rect(size.1, (digits.get(), self.least_decimals), moved),
            None => moved,
        }
    }

    /// Places a glyph run's baselines, or a filled rectangle's edges, where the writer writes
    /// them with `digits`, its significant digits and least decimals, on a page of `height`.
    fn write_digits(&self, height: Length, digits: (u32, u32), item: &mut Item) {
        match item {
            Item::Glyphs(run) => {
                for glyph in &mut run.glyphs {
                    glyph.y = match self.baseline_steps {
                        Some(per_inch) => {
                            counted_y(height, glyph.y, digits, i64::from(per_inch.get()))
                        }
                        None => written_y(height, glyph.y, digits),
                    };
                }
            }
            Item::Rect(rect) => {
                (rect.x, rect.y, rect.width, rect.height) =
                    self.written_rect(height, digits, (rect.x, rect.y, rect.width, rect.height));
            }
            Item::Group(group) => {
                if group.places == GroupPlaces::Points {
                    for point in group.points_mut() {
                        *point = written_point(height, *point, digits);
                    }
                }
                for item in group.placed_items() {
                    self.write_digits(height, digits, item);
                }
            }
            Item::Path(_) | Item::Gradient(_) | Item::Tiling(_) | Item::Image(_) => {}
        }
    }
}

/// Places each upright image among `items` (including inside groups of the page's items) with
/// `digits` (`(significant, least_decimals)`) on a page of `height`.
fn place_page_pictures(height: Length, digits: (u32, u32), items: &mut [Item]) {
    for item in items {
        match item {
            Item::Image(image) if image.turn.is_none() => {
                (image.x, image.y, image.width, image.height) = written_box(
                    height,
                    (image.x, image.y, image.width, image.height),
                    digits,
                );
            }
            Item::Group(group) => place_page_pictures(height, digits, group.placed_items()),
            Item::Image(_)
            | Item::Glyphs(_)
            | Item::Rect(_)
            | Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_) => {}
        }
    }
}

/// Runs `place` on each of `items` and on each item of a group of the page's items in them,
/// but for the rectangles of a stroked group ([`GroupPlaces::Stroked`]), which `place` places
/// with their group.
fn offset_all(items: &mut [Item], place: &dyn Fn(&mut Item)) {
    for item in items {
        if let Item::Group(group) = item
            && !matches!(group.places, GroupPlaces::Stroked { .. })
        {
            offset_all(group.placed_items(), place);
        }
        place(item);
    }
}

/// Moves the edges of each upright picture of the `items` of a group whose every point the
/// writer places ([`GroupPlaces::Points`]) as a filled rectangle's edges, by the writer's offsets
/// across and down, `offsets`, on a page of the size `page`.
fn place_pictures(items: &mut [Item], offsets: (Offset, Offset), page: (Length, Length)) {
    for item in items {
        if let Item::Image(image) = item
            && image.turn.is_none()
        {
            (image.x, image.y, image.width, image.height) =
                offset_box((image.x, image.y, image.width, image.height), offsets, page);
        }
    }
}

/// Places the edges of each rectangle of a stroked group's `items` ([`GroupPlaces::Stroked`])
/// where the writer writes them with its offsets across and down ([`Offset::written_place`]),
/// on a page `width` by `height`.
fn place_edges(
    items: &mut [Item],
    (across, down): (Offset, Offset),
    (width, height): (Length, Length),
) {
    for item in items {
        let Item::Rect(rect) = item else {
            continue;
        };
        let (left, top) = (rect.x.units(), rect.y.units());
        let (right, bottom) = (left + rect.width.units(), top + rect.height.units());
        let (left, right) = (
            across.written_place(left, width.units()),
            across.written_place(right, width.units()),
        );
        let (top, bottom) = (
            down.written_place(top, height.units()),
            down.written_place(bottom, height.units()),
        );
        rect.x = Length::from_units(left);
        rect.y = Length::from_units(top);
        rect.width = Length::from_units(right - left);
        rect.height = Length::from_units(bottom - top);
    }
}

/// A box's left edge, top edge, width and height.
type Box4 = (Length, Length, Length, Length);

/// Lays the dashes of each group of a line's dashes among `items` ([`GroupPlaces::Dashes`]),
/// at any depth below the groups whose items the writer places, with `place`, which gives a
/// filled rectangle's places, as `lines` says: each dash cut at the line's box, the group's
/// clip, and placed as a filled rectangle ([`DashedLines::EachDash`]); or the line's box placed
/// so, and each dash moved along the line by the distance that the box's start moved, across
/// to the placed box's edges, and cut at the placed box ([`DashedLines::WholeLine`]). The clip
/// goes, since the dashes then end at the line's placed box.
fn lay_dashes(items: &mut [Item], place: &dyn Fn(Box4) -> Box4, lines: DashedLines) {
    for item in items {
        let Item::Group(group) = item else {
            continue;
        };
        let GroupPlaces::Dashes { across } = group.places else {
            lay_dashes(group.placed_items(), place, lines);
            continue;
        };
        let Some(line) = group.clip.as_ref().and_then(GroupClip::bounds) else {
            continue;
        };
        let line = (line.left, line.top, line.width(), line.height());
        let placed = place(line);
        let start = |(x, y, _, _): Box4| if across { x } else { y };
        let shift = start(placed) - start(line);
        group.items = std::mem::take(&mut group.items)
            .into_iter()
            .filter_map(|item| {
                let Item::Rect(dash) = item else {
                    return Some(item);
                };
                let exact = (dash.x, dash.y, dash.width, dash.height);
                let (x, y, width, height) = match lines {
                    DashedLines::EachDash => place(cut_along(exact, line, across)?),
                    DashedLines::WholeLine => {
                        cut_along(moved_along(exact, placed, shift, across), placed, across)?
                    }
                };
                Some(Item::Rect(Rect {
                    x,
                    y,
                    width,
                    height,
                    ..dash
                }))
            })
            .collect();
        group.clip = None;
    }
}

/// The part of the dash `dash` that lies within the line's box `line` along the line, across
/// the page when `across`, else down it, or `None` when none does.
fn cut_along(dash: Box4, line: Box4, across: bool) -> Option<Box4> {
    let (x, y, width, height) = dash;
    let (left, top, line_width, line_height) = line;
    let (from, to) = if across {
        (x.max(left), (x + width).min(left + line_width))
    } else {
        (y.max(top), (y + height).min(top + line_height))
    };
    (from < to).then(|| {
        if across {
            (from, y, to - from, height)
        } else {
            (x, from, width, to - from)
        }
    })
}

/// The dash `dash` moved along its line, across the page when `across`, else down it, by
/// `shift`, with its edges across the line at those of the line's placed box `placed`.
fn moved_along(dash: Box4, placed: Box4, shift: Length, across: bool) -> Box4 {
    let (x, y, width, height) = dash;
    let (left, top, line_width, line_height) = placed;
    if across {
        (x + shift, top, width, line_height)
    } else {
        (left, y + shift, line_width, height)
    }
}

/// Draws each rectangle of a stroked group in `items` ([`GroupPlaces::Stroked`]), at any depth,
/// as a PDF fills and then strokes it: the rectangle, then the filled outline of its stroke
/// ([`stroke_outline`]) in its color.
fn stroke_items(items: &mut [Item]) {
    for item in items {
        let Item::Group(group) = item else {
            continue;
        };
        if let GroupPlaces::Stroked { width } = group.places {
            let half = Length::from_units(div_round(width.units(), 2));
            group.items = std::mem::take(&mut group.items)
                .into_iter()
                .flat_map(|item| match item {
                    Item::Rect(rect) => {
                        let outline = stroke_outline(&rect, half);
                        vec![Item::Rect(rect), Item::Path(outline)]
                    }
                    other => vec![other],
                })
                .collect();
        }
        stroke_items(&mut group.items);
    }
}

/// The part of a circle's radius at which a cubic Bézier curve that draws a quarter of the
/// circle has its control points, `4/3 tan(π/8)`, in billionths.
const QUARTER_ARC_ARM: i64 = 552_284_750;

/// The filled outline of the stroke of `rect` with a round join, `half` its width on each side
/// of the edges: the outer outline, the rectangle grown by `half` with a quarter circle at each
/// corner, and the inner one through the ends of the edges moved `half` inward, which the
/// nonzero rule leaves empty inside them. A rectangle no wider or taller than the stroke has the
/// outer outline alone. The outlines run as the reader of a PDF expands a filled and stroked
/// rectangle's stroke, from the left end of the bottom edge.
fn stroke_outline(rect: &Rect, half: Length) -> PathItem {
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    let (outer_left, outer_top) = (left - half, top - half);
    let (outer_right, outer_bottom) = (right + half, bottom + half);
    let start = Point {
        x: left,
        y: outer_bottom,
    };
    // Each side of the outer outline as its end, the corner of the grown box after it and the
    // start of the next side, between which a quarter circle turns.
    let sides = [
        [
            (right, outer_bottom),
            (outer_right, outer_bottom),
            (outer_right, bottom),
        ],
        [
            (outer_right, top),
            (outer_right, outer_top),
            (right, outer_top),
        ],
        [
            (left, outer_top),
            (outer_left, outer_top),
            (outer_left, top),
        ],
        [
            (outer_left, bottom),
            (outer_left, outer_bottom),
            (left, outer_bottom),
        ],
    ];
    let mut commands = vec![PathCommand::MoveTo(start)];
    for [(end_x, end_y), (corner_x, corner_y), (next_x, next_y)] in sides {
        let end = Point { x: end_x, y: end_y };
        commands.push(PathCommand::LineTo(end));
        commands.push(quarter_arc(
            end,
            Point {
                x: corner_x,
                y: corner_y,
            },
            Point {
                x: next_x,
                y: next_y,
            },
        ));
    }
    commands.push(PathCommand::Close);
    if rect.width > half + half && rect.height > half + half {
        let inner = [
            (left, bottom - half),
            (left + half, bottom),
            (left + half, top),
            (left, top + half),
            (right, top + half),
            (right - half, top),
            (right - half, bottom),
            (right, bottom - half),
            (left, bottom - half),
        ];
        for (index, (x, y)) in inner.into_iter().enumerate() {
            let point = Point { x, y };
            commands.push(if index == 0 {
                PathCommand::MoveTo(point)
            } else {
                PathCommand::LineTo(point)
            });
        }
        commands.push(PathCommand::Close);
    }
    PathItem {
        commands,
        color: rect.color,
        fill_rule: FillRule::NonZero,
    }
}

/// The cubic Bézier curve of a quarter circle from `from` to `to`, whose tangents meet at
/// `corner`: each control point lies on its end's tangent, `QUARTER_ARC_ARM` of the way to the
/// corner.
fn quarter_arc(from: Point, corner: Point, to: Point) -> PathCommand {
    let arm = |distance: Length| {
        Length::from_units(div_round(
            distance.units().saturating_mul(QUARTER_ARC_ARM),
            1_000_000_000,
        ))
    };
    let toward = |point: Point| Point {
        x: point.x + arm(corner.x - point.x),
        y: point.y + arm(corner.y - point.y),
    };
    PathCommand::CubicTo(toward(from), toward(to), to)
}

/// A single-precision number of the page coordinates as its significand and the power of two
/// that divides it, `significand * 2^-shift`, which the writer's printing reads.
fn fraction(number: Binary32) -> (i128, u32) {
    let (mantissa, exponent) = (i128::from(number.mantissa()), number.exponent());
    match u32::try_from(exponent) {
        Ok(up) => (mantissa << up, 0),
        Err(_) => (mantissa, exponent.unsigned_abs()),
    }
}

/// `a` less `b`, both single-precision numbers, subtracted in single precision, or `None` when
/// the difference is not positive.
fn single_less(a: Binary32, b: Binary32) -> Option<Binary32> {
    let ((a, a_shift), (b, b_shift)) = (fraction(a), fraction(b));
    let shift = a_shift.max(b_shift);
    let exact = (a << (shift - a_shift)) - (b << (shift - b_shift));
    single(exact, 1_i128 << shift)
}

/// A place `units` from the page's left or top edge as a writer holds it on steps of
/// `1/per_inch` inch: the single-precision product of its whole number of steps, the nearest,
/// and the step in points as a single-precision number. A place at the edge is zero.
fn held(units: i64, per_inch: i64) -> Option<Binary32> {
    let inch = i128::from(Length::UNITS_PER_INCH);
    let per_inch = i128::from(per_inch);
    let steps = div_round_i128(i128::from(units) * per_inch, inch);
    if steps == 0 {
        return Some(Binary32::ZERO);
    }
    let (step, shift) = fraction(single(72, per_inch)?);
    single(steps * step, 1_i128 << shift)
}

/// A rectangle's left edge, top edge, width and height as a writer that holds its edges on
/// steps of `1/per_inch` inch writes them on a page of `height` ([`held`]): its left edge, its
/// bottom edge from the page's foot (the page's height, a single-precision number, less the
/// bottom edge), its width (the right edge less the left edge) and its height (the bottom edge
/// less the top edge), each subtracted in single precision and printed with `digits`
/// ([`Digits`]), a half rounded up. It places the edges where a reader of the PDF puts them,
/// the written corner plus the written width and height, each rounded to the nearest half-EMU.
/// `None` when a number is not positive.
fn held_box(
    height: Length,
    (x, y, width, tall): (Length, Length, Length, Length),
    (digits, per_inch): (Digits, i64),
) -> Option<(Length, Length, Length, Length)> {
    let point = i128::from(Length::UNITS_PER_POINT);
    let written = |number: Binary32| {
        let (significand, shift) = fraction(number);
        decimal(
            significand,
            shift,
            significant_decimals(significand, shift, digits),
        )
    };
    let edge = |units: i64| held(units, per_inch);
    let (left, right) = (edge(x.units())?, edge(x.units() + width.units())?);
    let (top, bottom) = (edge(y.units())?, edge(y.units() + tall.units())?);
    let foot = written(single_less(
        single(i128::from(height.units()), point)?,
        bottom,
    )?);
    let (left, across) = (written(left), written(single_less(right, left)?));
    let down = written(single_less(bottom, top)?);
    let (left_units, right_units) = (
        decimal_units(left)?,
        decimal_units(decimal_sum(left, across))?,
    );
    let bottom_units = height.units() - decimal_units(foot)?;
    let top_units = height.units() - decimal_units(decimal_sum(foot, down))?;
    Some((
        Length::from_units(left_units),
        Length::from_units(top_units),
        Length::from_units(right_units - left_units),
        Length::from_units(bottom_units - top_units),
    ))
}

/// A point of a path or a clip, from the top left corner of a page of `height`, as the writer
/// writes it with `digits` ([`Digits`]): its distance from the left edge as a single-precision
/// number, and its height as [`written_y`] writes a baseline, each printed with `digits`. The
/// writer holds no point on steps, also when it holds a rectangle's edges so: a point between
/// two steps stays between them. A point at or below the bottom edge keeps its height.
fn written_point(height: Length, point: Point, digits: Digits) -> Point {
    let unit = i128::from(Length::UNITS_PER_POINT);
    let x = single(i128::from(point.x.units()), unit)
        .map(fraction)
        .and_then(|(significand, shift)| printed(significand, shift, digits))
        .map_or(point.x, Length::from_units);
    Point {
        x,
        y: written_y(height, point.y, digits),
    }
}

/// How a writer prints a number of points: with a count of significant digits, but with at
/// least a count of decimals ([`Writer::with_digits`], [`Writer::with_least_decimals`]).
type Digits = (u32, u32);

/// The baseline `y` from the top of a page of `height` as the writer writes it: its distance
/// from the bottom edge in points, which the writer subtracts in single precision (the height
/// less the baseline, each a single-precision number, and the difference rounded to one),
/// printed with `digits` ([`Digits`]) and a half rounded up. A baseline at or below the bottom
/// edge, or one too far for the page sizes that the writer meets, stays.
fn written_y(height: Length, y: Length, digits: Digits) -> Length {
    let point = i128::from(Length::UNITS_PER_POINT);
    // A single-precision number is `significand * 2^-shift`, with a significand of 24 bits,
    // rounded to the nearest, a half to the even significand, as the processor rounds it.
    let difference = match (
        single(i128::from(height.units()), point),
        single(i128::from(y.units()), point),
    ) {
        (Some(top), Some(low)) => single_less(top, low),
        _ => single(i128::from(height.units() - y.units()), point),
    };
    let Some((significand, shift)) = difference.map(fraction) else {
        return y;
    };
    printed(significand, shift, digits)
        .map_or(y, |units| Length::from_units(height.units() - units))
}

/// The baseline `y` from the top of a page of `height` as a writer writes it that holds the
/// baseline as its whole count `n` of steps of `1/per_inch` inch, the nearest: the points
/// `(n / per_inch) × 72`, each step in single precision, subtracted from the page's height in
/// single precision and printed with `digits` ([`Digits`]), a half up. Where the distance from
/// the foot lies on a half of its last printed decimal, the single-precision numbers of the
/// quotient and the product decide its side: on a page of 792 pt, the baseline 582.925 pt
/// (23,317 steps of 1/2880 inch) is written 209.07 pt, where [`written_y`] writes 209.08 pt.
/// A baseline between two steps, which only an error of the layout gives, and a baseline at
/// the top edge or at or below the bottom edge are written as [`written_y`] writes them: a
/// nearest count would move a baseline between two steps by up to half a step.
fn counted_y(height: Length, y: Length, digits: Digits, per_inch: i64) -> Length {
    let point = i128::from(Length::UNITS_PER_POINT);
    let inch = i128::from(Length::UNITS_PER_INCH);
    let per_inch = i128::from(per_inch);
    let scaled = i128::from(y.units()) * per_inch;
    if scaled % inch != 0 {
        return written_y(height, y, digits);
    }
    let count = scaled / inch;
    let points = single(count, per_inch)
        .map(fraction)
        .and_then(|(significand, shift)| single(significand * 72, 1_i128 << shift));
    let difference = single(i128::from(height.units()), point)
        .zip(points)
        .and_then(|(top, low)| single_less(top, low));
    let Some((significand, shift)) = difference.map(fraction) else {
        return written_y(height, y, digits);
    };
    printed(significand, shift, digits)
        .map_or(y, |units| Length::from_units(height.units() - units))
}

/// A rectangle's left edge, top edge, width and height as the writer writes them on a page of
/// `height`: its left edge and width, held as single-precision numbers, and its height, and
/// its bottom edge as [`written_y`] writes a baseline, each printed with `digits`
/// ([`Digits`]), a half rounded up.
fn written_box(
    height: Length,
    (x, y, width, tall): (Length, Length, Length, Length),
    digits: Digits,
) -> (Length, Length, Length, Length) {
    let point = i128::from(Length::UNITS_PER_POINT);
    let written = |length: Length| {
        single(i128::from(length.units()), point)
            .map(fraction)
            .and_then(|(significand, shift)| printed(significand, shift, digits))
            .map_or(length, Length::from_units)
    };
    let written_tall = written(tall);
    let bottom = written_y(height, Length::from_units(y.units() + tall.units()), digits);
    (
        written(x),
        Length::from_units(bottom.units() - written_tall.units()),
        written(width),
        written_tall,
    )
}

/// The single-precision number `significand * 2^-shift` points printed with `digits`
/// significant digits, but with at least `least` decimals, a half up on its exact value, in
/// half-EMUs. A number below one point gets the decimals of a number of one digit before the
/// point.
fn printed(significand: i128, shift: u32, (digits, least): Digits) -> Option<i64> {
    let whole = (significand >> shift).max(1);
    let decimals = digits.saturating_sub(whole.ilog10() + 1).max(least);
    decimal_units(decimal(significand, shift, decimals))
}

/// The decimals with which a writer prints the single-precision number `significand *
/// 2^-shift` points with `digits` significant digits, counted from its first digit that is
/// not zero, also below one point: 0.47998 has five. A number of one point or more gets at
/// least `least` decimals.
fn significant_decimals(significand: i128, shift: u32, (digits, least): Digits) -> u32 {
    let whole = significand >> shift;
    if whole > 0 {
        return digits.saturating_sub(whole.ilog10() + 1).max(least);
    }
    let mut decimals = digits;
    let mut scaled = significand * 10;
    while significand > 0 && scaled < 1 << shift {
        decimals += 1;
        scaled *= 10;
    }
    decimals
}

/// A number as a writer prints it: a whole number of `scale`ths of a point, and `scale`.
type Decimal = (i128, i128);

/// The single-precision number `significand * 2^-shift` points printed with `decimals`
/// decimals, a half up on its exact value.
fn decimal(significand: i128, shift: u32, decimals: u32) -> Decimal {
    let scale = i128::from(f_office_units::scale::TENTHS).pow(decimals);
    (
        (significand * scale * 2 + (1 << shift)) >> (shift + 1),
        scale,
    )
}

/// The sum of two printed numbers, exact.
fn decimal_sum((a, a_scale): Decimal, (b, b_scale): Decimal) -> Decimal {
    let scale = a_scale.max(b_scale);
    (a * (scale / a_scale) + b * (scale / b_scale), scale)
}

/// A printed number of points in half-EMUs, the nearest, a half up.
fn decimal_units((value, scale): Decimal) -> Option<i64> {
    let point = i128::from(Length::UNITS_PER_POINT);
    i64::try_from(div_round_i128(value * point, scale)).ok()
}

/// The single-precision number nearest to `numerator / denominator`, both positive, or `None`
/// outside the range that the page coordinates use, from 2^-41 up to 2^24. Writers that hold a
/// number in single precision compute with it, without float arithmetic.
#[must_use]
pub fn single(numerator: i128, denominator: i128) -> Option<Binary32> {
    if numerator <= 0 || denominator <= 0 {
        return None;
    }
    // The power of two below the quotient, so that the significand gets its 24 bits.
    let mut exponent =
        i32::try_from(numerator.ilog2()).ok()? - i32::try_from(denominator.ilog2()).ok()?;
    let below = if exponent >= 0 {
        numerator < denominator << exponent
    } else {
        numerator << -exponent < denominator
    };
    if below {
        exponent -= 1;
    }
    let shift = u32::try_from(i32::try_from(Binary32::BITS).ok()? - 1 - exponent).ok()?;
    if shift > u32::BITS * 2 {
        return None;
    }
    Some(Binary32::nearest(numerator, denominator))
}

/// How a writer moves the points of one page down: each `y` times `taller / height`, and a
/// glyph's baseline by that distance in whole `glyph_step`s when it has a step, counted
/// with the page's stretch factor and offset ([`Writer::with_stretch_factors`]).
struct Stretch {
    taller: i64,
    height: i64,
    glyph_step: Option<Length>,
    factor: Fraction,
    offset: Fraction,
}

impl Stretch {
    /// A glyph's baseline `y` plus the distance that the stretch moves it in whole glyph steps:
    /// the exact distance in steps times the factor, plus the offset, rounded to the nearest
    /// whole step, a half step up; the exact stretch without a step.
    fn glyph_y(&self, y: Length) -> Length {
        let Some(glyph_step) = self.glyph_step else {
            return self.y(y);
        };
        let distance = i128::from(y.units()) * i128::from(self.taller - self.height);
        let per_step = i128::from(self.height) * i128::from(glyph_step.units());
        let (factor, of) = (i128::from(self.factor.0), i128::from(self.factor.1));
        let (offset, by) = (i128::from(self.offset.0), i128::from(self.offset.1));
        // round(distance / per_step × factor / of + offset / by), with a half up: the floor of
        // (2 distance factor by + 2 offset of per_step + of by per_step) / (2 of by per_step).
        let whole = of * by * per_step;
        let steps = div_round_i128(distance * factor * by + offset * of * per_step, whole);
        let moved = i64::try_from(steps * i128::from(glyph_step.units())).unwrap_or(i64::MAX);
        Length::from_units(y.units().saturating_add(moved))
    }

    /// `y` times `taller / height`, to the nearest unit.
    fn y(&self, y: Length) -> Length {
        let product = i128::from(y.units()) * i128::from(self.taller);
        let height = i128::from(self.height);
        let rounded = div_round_i128(product, height);
        Length::from_units(i64::try_from(rounded).unwrap_or(i64::MAX))
    }

    /// The new top and height of a filled rectangle, whose top and bottom edges move as a
    /// glyph's baseline does ([`Self::glyph_y`]).
    fn stepped_span(&self, (top, height): (Length, Length)) -> (Length, Length) {
        let new_top = self.glyph_y(top);
        let bottom = self.glyph_y(Length::from_units(top.units() + height.units()));
        (
            new_top,
            Length::from_units(bottom.units() - new_top.units()),
        )
    }

    fn point(&self, point: &mut Point) {
        point.y = self.y(point.y);
    }

    /// Moves the points of an item down; glyphs keep their size.
    fn item(&self, item: &mut Item) {
        match item {
            Item::Glyphs(run) => {
                for glyph in &mut run.glyphs {
                    glyph.y = self.glyph_y(glyph.y);
                }
            }
            Item::Rect(rect) => (rect.y, rect.height) = self.stepped_span((rect.y, rect.height)),
            // The copies of a tiling keep their place and size, as a picture does.
            Item::Path(PathItem { commands, .. }) | Item::Tiling(TilingItem { commands, .. }) => {
                for point in commands.iter_mut().flat_map(PathCommand::points_mut) {
                    self.point(point);
                }
            }
            Item::Gradient(gradient) => {
                let axis = [&mut gradient.start, &mut gradient.end];
                let outline = gradient
                    .commands
                    .iter_mut()
                    .flat_map(PathCommand::points_mut);
                for point in outline.chain(axis) {
                    self.point(point);
                }
            }
            Item::Group(group) => self.group(group),
            Item::Image(_) => {}
        }
    }

    /// The writer draws a picture, with its clip, at its layout place and size, and places the
    /// dashes of a line itself; the page's items under a clip stretch as the page's, with the
    /// clip.
    fn group(&self, group: &mut Group) {
        if !matches!(group.places, GroupPlaces::Own | GroupPlaces::Dashes { .. }) {
            let clip = group.clip.iter_mut().flat_map(|clip| &mut clip.commands);
            for point in clip.flat_map(PathCommand::points_mut) {
                self.point(point);
            }
        }
        for item in group.placed_items() {
            self.item(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use f_office_units::Length;

    use super::{
        CLIP_ROOM, DEFAULT_LINEAR_LIMIT, DisplayList, FillRule, Glyph, GlyphRun, GroupClip, Image,
        ImageFormat, JpegQuality, LinearLimit, Offset, OffsetProduct, Opacity, Orientation, Page,
        PaletteClass, PaletteDensity, PathCommand, PictureDensity, Point, Resampler, Rgb, Writer,
        WriterOffset,
    };

    /// A clip of one figure through the corners in half-EMUs, closed when `close` holds.
    fn figure(corners: &[(i64, i64)], close: bool) -> GroupClip {
        let point = |(x, y): (i64, i64)| Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let mut commands: Vec<PathCommand> = corners
            .iter()
            .enumerate()
            .map(|(index, &corner)| {
                if index == 0 {
                    PathCommand::MoveTo(point(corner))
                } else {
                    PathCommand::LineTo(point(corner))
                }
            })
            .collect();
        if close {
            commands.push(PathCommand::Close);
        }
        GroupClip {
            commands,
            fill_rule: FillRule::EvenOdd,
        }
    }

    #[test]
    fn finds_the_rectangle_of_a_clip_whose_corners_lie_within_the_room_of_its_sides() {
        const ROOM: i64 = CLIP_ROOM.units();
        /// A case's name, the corners of its figure in half-EMUs, whether the figure closes,
        /// and the rectangle that it gives.
        type Case = (
            &'static str,
            &'static [(i64, i64)],
            bool,
            Option<((i64, i64), (i64, i64))>,
        );
        let upright = Some(((100, 200), (900, 600)));
        let cases: [Case; 10] = [
            // Level side first or upright side first, closed, open or ending on its start.
            (
                "level first",
                &[(100, 200), (900, 200), (900, 600), (100, 600)],
                true,
                upright,
            ),
            (
                "upright first and open",
                &[(100, 600), (100, 200), (900, 200), (900, 600)],
                false,
                upright,
            ),
            (
                "ending on its start",
                &[(100, 200), (900, 200), (900, 600), (100, 600), (100, 200)],
                true,
                upright,
            ),
            // A zero-length line repeats its corner, which `fill_commands` drops for both the
            // raster and the PDF writer, leaving the same four corners.
            (
                "repeated corner",
                &[(100, 200), (900, 200), (900, 200), (900, 600), (100, 600)],
                true,
                upright,
            ),
            // A corner within the room of its sides leaves a rectangle, the box around the
            // corners; one corner further off makes the clip a figure that the room does not
            // cover.
            (
                "leaning within the room",
                &[(100, 600), (900, 600), (900, 200), (100 + ROOM, 200)],
                true,
                upright,
            ),
            (
                "leaning past the room",
                &[(100, 600), (900, 600), (900, 200), (100 + ROOM + 1, 200)],
                true,
                None,
            ),
            (
                "turned square",
                &[(500, 0), (900, 400), (500, 800), (100, 400)],
                true,
                None,
            ),
            (
                "triangle",
                &[(100, 200), (900, 200), (900, 600)],
                true,
                None,
            ),
            (
                "a side no longer than the room",
                &[(100, 200), (100 + ROOM, 200), (100 + ROOM, 600), (100, 600)],
                true,
                None,
            ),
            (
                "two figures",
                &[(100, 200), (900, 200), (900, 600), (100, 600), (100, 200)],
                true,
                None,
            ),
        ];
        for (name, corners, close, expected) in cases {
            let mut clip = figure(corners, close);
            if name == "two figures" {
                clip.commands.extend(figure(corners, close).commands);
            }
            let found = clip.rectangle().map(|(start, end)| {
                (
                    (start.x.units(), start.y.units()),
                    (end.x.units(), end.y.units()),
                )
            });
            assert_eq!(found, expected, "{name}");
        }
    }

    #[test]
    fn takes_the_linear_interpolation_up_to_a_count_or_up_to_a_side() {
        let count = |n| std::num::NonZeroU32::new(n).unwrap();
        let (pixels, side) = (
            LinearLimit::Pixels(count(1 << 17)),
            LinearLimit::Side(count(419)),
        );
        let cases = [
            (pixels, (400, 327), true),
            (pixels, (400, 328), false),
            (pixels, (480, 270), true),
            (side, (419, 419), true),
            (side, (420, 100), false),
            (side, (100, 420), false),
            (side, (480, 270), false),
        ];
        for (limit, size, linear) in cases {
            assert_eq!(limit.takes_linear(size), linear, "{limit:?} {size:?}");
        }
        assert_eq!(DEFAULT_LINEAR_LIMIT, pixels);
    }

    #[test]
    fn answers_with_the_filter_of_its_own_limit() {
        let side = LinearLimit::Side(std::num::NonZeroU32::new(419).unwrap());
        let density = PictureDensity {
            limit_ppi: std::num::NonZeroU32::new(275).unwrap(),
            ppi: std::num::NonZeroU32::new(200).unwrap(),
        };
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_picture_density(Some(density))
            .with_linear_limit(side);
        let inch = Length::from_units(Length::UNITS_PER_INCH);
        let answer = writer.resampled_size((600, 600), (inch, inch), None);
        assert_eq!(answer, Some(((199, 199), Resampler::Filter(side))));
    }

    #[test]
    fn a_filled_path_draws_quadratic_curves_as_cubic_curves_of_whole_units() {
        use super::PathCommand::{Close, CubicTo, LineTo, MoveTo, QuadTo};
        let at = |x, y| super::Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let commands = [
            MoveTo(at(0, 0)),
            QuadTo(at(30, 10), at(31, 0)),
            Close,
            QuadTo(at(3, 3), at(6, 0)),
            LineTo(at(9, 9)),
        ];
        // Two thirds of 30 and 10 are 20 and 6.67; of -1 and 10, -0.67 and 6.67. After the
        // close, the curve starts at the start of the outline.
        let expected = vec![
            MoveTo(at(0, 0)),
            CubicTo(at(20, 7), at(30, 7), at(31, 0)),
            Close,
            CubicTo(at(2, 2), at(4, 2), at(6, 0)),
            LineTo(at(9, 9)),
        ];
        assert_eq!(super::fill_commands(&commands), expected);
        assert_eq!(
            super::fill_commands(&[QuadTo(at(3, 3), at(6, 0))]),
            vec![CubicTo(at(3, 3), at(4, 2), at(6, 0))]
        );
    }

    #[test]
    fn a_filled_path_leaves_out_lines_to_their_own_start() {
        use super::PathCommand::{Close, LineTo, MoveTo};
        let at = |x, y| super::Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let commands = [
            MoveTo(at(5, 5)),
            LineTo(at(5, 5)),
            LineTo(at(9, 5)),
            LineTo(at(9, 5)),
            LineTo(at(9, 9)),
            Close,
            LineTo(at(5, 5)),
            LineTo(at(7, 7)),
        ];
        // After the close, the outline starts again at its first point.
        let expected = vec![
            MoveTo(at(5, 5)),
            LineTo(at(9, 5)),
            LineTo(at(9, 9)),
            Close,
            LineTo(at(7, 7)),
        ];
        assert_eq!(super::fill_commands(&commands), expected);
    }

    #[test]
    fn a_fill_at_most_the_thinnest_fill_across_paints_nothing() {
        use super::PathCommand::{Close, CubicTo, LineTo, MoveTo};
        let at = |x, y| super::Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let bar = |across| {
            [
                MoveTo(at(0, 0)),
                LineTo(at(across, 0)),
                LineTo(at(across, 5000)),
                LineTo(at(0, 5000)),
                Close,
            ]
        };
        assert!(!super::path_shows(&bar(100)));
        assert!(super::path_shows(&bar(101)));
        assert!(!super::fill_shows(
            Length::from_units(5000),
            Length::from_units(-100)
        ));
        assert!(super::fill_shows(
            Length::from_units(5000),
            Length::from_units(-101)
        ));
        // The control points of a curve widen the box, as a reader of a PDF measures it.
        let bowed = [
            MoveTo(at(0, 0)),
            CubicTo(at(150, 1000), at(150, 4000), at(0, 5000)),
            Close,
        ];
        assert!(super::path_shows(&bowed));
        assert!(!super::path_shows(&[]));
    }

    /// Places `item` where `writer`, which has digits, writes it with its digits and least
    /// decimals on a page of `height`.
    fn write_digits(writer: &Writer, height: Length, item: &mut super::Item) {
        let digits = (writer.digits().unwrap().get(), writer.least_decimals());
        writer.write_digits(height, digits, item);
    }

    #[test]
    fn gives_the_text_of_a_glyph_only_on_whole_characters() {
        let run = GlyphRun {
            font: f_office_fonts::FontId::from_index(0),
            size: Length::ZERO,
            color: Rgb::BLACK,
            text: "a\u{e9}".to_owned(),
            glyphs: Vec::new(),
            outline: None,
            filled: true,
            effect: false,
            turn: None,
        };
        let glyph = |text_start, text_end| Glyph {
            id: 0,
            x: Length::ZERO,
            y: Length::ZERO,
            text_start,
            text_end,
        };
        assert_eq!(run.glyph_text(&glyph(0, 1)), Some("a"));
        assert_eq!(run.glyph_range(&glyph(1, 3)), Some(1..3));
        assert_eq!(run.glyph_text(&glyph(1, 3)), Some("\u{e9}"));
        assert_eq!(run.glyph_text(&glyph(1, 1)), Some(""));
        // Inside the two bytes of the second character, backwards, and beyond the text.
        for (start, end) in [(1, 2), (2, 3), (1, 0), (0, 4)] {
            assert_eq!(run.glyph_range(&glyph(start, end)), None, "{start}..{end}");
            assert_eq!(run.glyph_text(&glyph(start, end)), None, "{start}..{end}");
        }
    }

    /// `count` as a count that is not zero.
    fn non_zero(count: u32) -> std::num::NonZeroU32 {
        std::num::NonZeroU32::new(count).unwrap()
    }

    /// The picture density with the limit `limit_ppi` and `ppi` pixels per inch.
    fn density(limit_ppi: u32, ppi: u32) -> PictureDensity {
        PictureDensity {
            limit_ppi: non_zero(limit_ppi),
            ppi: non_zero(ppi),
        }
    }

    #[test]
    fn reads_six_hexadecimal_digits_only() {
        let rgb = |r, g, b| Some(Rgb { r, g, b });
        assert_eq!(Rgb::from_hex("FF0080"), rgb(255, 0, 128));
        assert_eq!(Rgb::from_hex("1f3864"), rgb(31, 56, 100));
        for wrong in [
            "+FFFFF", "+F+F+F", "-FFFFF", "FFFFF", "FFFFFFF", "GGGGGG", " FFFFF", "auto",
        ] {
            assert_eq!(Rgb::from_hex(wrong), None, "{wrong}");
        }
    }

    /// A glyph run, a rectangle, a path of each command and a clipped image, each with the
    /// places `(1, 2)`, `(3, 4)`, ... and the lengths 10, 20, ..., in a group: the places are
    /// `at(n)` and the lengths `by(n)`.
    fn every_kind(at: impl Fn(i64) -> super::Point, by: impl Fn(i64) -> Length) -> super::Item {
        use super::{
            Clip, FillRule, Glyph, GlyphRun, Group, GroupClip, GroupPlaces, ImageItem, Item, Join,
            Outline, PathCommand, PathItem, Rect,
        };
        let glyph = |n: i64| Glyph {
            id: 1,
            x: at(n).x,
            y: at(n).y,
            text_start: 0,
            text_end: 1,
        };
        let run = GlyphRun {
            font: f_office_fonts::FontId::from_index(0),
            size: by(1),
            color: Rgb::BLACK,
            text: "a".to_owned(),
            glyphs: vec![glyph(1), glyph(2)],
            outline: Some(Outline {
                width: by(2),
                color: Rgb::BLACK,
                join: Join::Round,
            }),
            filled: true,
            effect: false,
            turn: None,
        };
        let rect = Rect {
            x: at(3).x,
            y: at(3).y,
            width: by(3),
            height: by(4),
            color: Rgb::BLACK,
        };
        let path = PathItem {
            commands: vec![
                PathCommand::MoveTo(at(4)),
                PathCommand::LineTo(at(5)),
                PathCommand::QuadTo(at(6), at(7)),
                PathCommand::CubicTo(at(8), at(9), at(10)),
                PathCommand::Close,
            ],
            color: Rgb::BLACK,
            fill_rule: FillRule::NonZero,
        };
        let image = ImageItem {
            x: at(11).x,
            y: at(11).y,
            width: by(5),
            height: by(6),
            clip: Some(Clip {
                x: at(12).x,
                y: at(12).y,
                width: by(7),
                height: by(8),
            }),
            turn: None,
            image: Image::new(vec![0]),
        };
        Item::Group(Group::new(vec![
            Item::Glyphs(run),
            Item::Group(Group {
                items: vec![Item::Rect(rect), Item::Path(path)],
                clip: Some(GroupClip {
                    commands: vec![
                        PathCommand::MoveTo(at(13)),
                        PathCommand::LineTo(at(14)),
                        PathCommand::QuadTo(at(15), at(16)),
                        PathCommand::Close,
                    ],
                    fill_rule: FillRule::EvenOdd,
                }),
                places: GroupPlaces::Own,
                opacity: Opacity::clamped(60_000),
            }),
            Item::Image(image),
        ]))
    }

    #[test]
    fn maps_every_place_and_length_of_an_item_and_of_the_items_of_its_groups() {
        use super::Point;
        let u = Length::from_units;
        let at = |n: i64| Point {
            x: u(2 * n - 1),
            y: u(2 * n),
        };
        let mut item = every_kind(at, |n| u(10 * n));
        // Each place moves one unit right and doubles down; each length triples.
        item.map_places(
            |p| Point {
                x: p.x + u(1),
                y: p.y * 2,
            },
            |v| v * 3,
        );
        let mapped = |n: i64| Point {
            x: u(2 * n),
            y: u(4 * n),
        };
        assert_eq!(item, every_kind(mapped, |n| u(30 * n)));
    }

    #[test]
    fn gives_the_pages_and_the_parts_that_it_was_built_from() {
        use super::Point;
        let u = Length::from_units;
        let at = |n: i64| Point { x: u(n), y: u(n) };
        let items = vec![every_kind(at, u), every_kind(at, |n| u(2 * n))];
        let landscape = Orientation::Landscape;
        let page = Page::new(u(300), u(400), landscape, items.clone());
        assert_eq!((page.width(), page.height()), (u(300), u(400)));
        assert_eq!(page.orientation(), landscape);
        assert_eq!(page.items(), items.as_slice());
        let empty = Page::new(u(5), u(6), Orientation::Portrait, Vec::new());
        let list = DisplayList::new(vec![page.clone(), empty.clone()]);
        assert_eq!(list.pages(), [page.clone(), empty.clone()].as_slice());
        assert_eq!(list.into_pages(), vec![page.clone(), empty]);
        let fewer = page.map_items(|mut kept| {
            kept.truncate(1);
            kept
        });
        assert_eq!(
            fewer,
            Page::new(u(300), u(400), landscape, items[..1].to_vec())
        );
    }

    #[test]
    fn writes_the_page_size_in_whole_steps() {
        assert_eq!(Writer::new(Length::ZERO), None);
        let step = Length::from_units(Length::UNITS_PER_DOT);
        let writer = Writer::new(step).unwrap();
        // An A4 page, 15,120,000 units wide, is 2,480.3 dots; half a dot rounds up.
        let page = |width, height| Page {
            width: Length::from_units(width),
            height: Length::from_units(height),
            orientation: Orientation::Portrait,
            items: Vec::new(),
        };
        let mut list = DisplayList {
            pages: vec![page(15_120_000, 3048 + 6096 * 3)],
        };
        writer.finish(&mut list);
        assert_eq!(list.pages[0].width.units(), 2480 * 6096);
        assert_eq!(list.pages[0].height.units(), 4 * 6096);
    }

    #[test]
    fn keeps_the_picture_files_unless_it_has_a_jpeg_quality() {
        let writer = Writer::new(Length::from_units(10)).unwrap();
        assert_eq!(writer.jpeg_quality(), None);
        let quality = JpegQuality::new(75);
        assert_eq!(writer.with_jpeg_quality(quality).jpeg_quality(), quality);
        assert_eq!(writer.with_jpeg_quality(None), writer);
    }

    #[test]
    fn keeps_an_opacity_between_none_and_a_whole() {
        use super::Opacity;
        assert_eq!(Opacity::clamped(-5).share(), 0);
        assert_eq!(Opacity::clamped(150_000), Opacity::FULL);
        assert_eq!(Opacity::FULL.share(), 100_000);
        // 50% of 50.001% is 25.0005%, which rounds a half up.
        let half = Opacity::clamped(50_000);
        assert_eq!(half.times(Opacity::clamped(50_001)).share(), 25_001);
        assert_eq!(Opacity::FULL.times(half), half);
    }

    #[test]
    fn takes_a_jpeg_quality_of_1_to_100_only() {
        assert_eq!(JpegQuality::new(1).map(JpegQuality::get), Some(1));
        assert_eq!(JpegQuality::new(100).map(JpegQuality::get), Some(100));
        assert_eq!(JpegQuality::new(0), None);
        assert_eq!(JpegQuality::new(101), None);
        assert_eq!(JpegQuality::new(255), None);
    }

    #[test]
    fn resamples_pictures_denser_than_the_limit_below_its_density() {
        let inches =
            |hundredths: i64| Length::from_units(Length::UNITS_PER_INCH * hundredths / 100);
        let size = (
            inches(150),
            Length::from_units(Length::UNITS_PER_POINT * 81),
        );
        let writer = Writer::new(Length::from_units(10)).unwrap();
        assert_eq!(writer.resampled_size((600, 450), size, None), None);
        let writer = writer.with_picture_density(Some(density(275, 200)));
        let filter = |pixels| Some((pixels, Resampler::Filter(DEFAULT_LINEAR_LIMIT)));
        // 275 ppi stays, 276 ppi becomes 299 by 224 pixels for 1.5 by 1.125 inches.
        assert_eq!(writer.resampled_size((412, 309), size, None), None);
        assert_eq!(
            writer.resampled_size((414, 311), size, None),
            filter((299, 224))
        );
        assert_eq!(
            writer.resampled_size((600, 450), size, None),
            filter((299, 224))
        );
        // 1.25 by 0.9375 inches: 249 by 187 pixels, the most below 200 ppi.
        let size = (
            inches(125),
            Length::from_units(Length::UNITS_PER_POINT * 135 / 2),
        );
        assert_eq!(
            writer.resampled_size((500, 375), size, None),
            filter((249, 187))
        );
        // Never more pixels than the picture has.
        assert_eq!(
            writer.resampled_size((600, 100), size, None),
            filter((249, 100))
        );
        assert_eq!(
            writer.resampled_size((600, 450), (Length::from_units(0), size.1), None),
            None
        );
    }

    #[test]
    fn resamples_a_palette_of_a_class_by_the_limits_of_its_class() {
        // One inch across and 0.3 inch down; the pixels give each class's density on both.
        let size = (
            Length::from_units(Length::UNITS_PER_INCH),
            Length::from_units(Length::UNITS_PER_INCH * 3 / 10),
        );
        let palettes = PaletteDensity {
            one_bit_limit_ppi: non_zero(750),
            one_bit_ppi: non_zero(600),
            four_bits_limit_ppi: non_zero(562),
            eight_bits_limit_ppi: non_zero(395),
        };
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_picture_density(Some(density(275, 200)));
        let (centre, filter) = (
            Resampler::CentrePixel,
            Resampler::Filter(DEFAULT_LINEAR_LIMIT),
        );
        let classes = [
            (
                Some(PaletteClass::OneBit),
                749_usize,
                750_usize,
                (599, 179),
                centre,
            ),
            (
                Some(PaletteClass::FourBitColor),
                561,
                562,
                (199, 59),
                filter,
            ),
            (
                Some(PaletteClass::EightBitColor),
                394,
                395,
                (199, 59),
                filter,
            ),
            (None, 274, 275, (199, 59), filter),
        ];
        let with = writer.with_palette_density(Some(palettes));
        for (class, kept, dense, new, resampler) in classes {
            // The pixels down at a density below `kept` and at `dense` or above.
            let (kept, dense) = ((kept, kept * 3 / 10), (dense, (dense * 3).div_ceil(10)));
            assert_eq!(with.resampled_size(kept, size, class), None);
            let written = with.resampled_size(dense, size, class);
            assert_eq!(written, Some((new, resampler)));
            // Without a palette density, every class takes the picture density.
            let general = writer.resampled_size(dense, size, class);
            assert_eq!(general, Some(((199, 59), filter)));
        }
        // Without a picture density, the palette density resamples nothing.
        let none = Writer::new(Length::from_units(10))
            .unwrap()
            .with_palette_density(Some(palettes));
        let one_bit = Some(PaletteClass::OneBit);
        assert_eq!(none.resampled_size((900, 270), size, one_bit), None);
    }

    /// The written sizes of a half-inch square of each of `pixels` with the density
    /// `limit_ppi` and `ppi`.
    fn half_inch_sizes(
        limit_ppi: u32,
        ppi: u32,
        pixels: &[(usize, usize)],
    ) -> Vec<Option<(usize, usize)>> {
        let half = Length::from_units(Length::UNITS_PER_POINT * 36);
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_picture_density(Some(density(limit_ppi, ppi)));
        pixels
            .iter()
            .map(|&pixels| writer.resampled_size(pixels, (half, half), None))
            .map(|written| written.map(|(pixels, _)| pixels))
            .collect()
    }

    #[test]
    fn resamples_only_the_directions_denser_than_a_limit_of_275_ppi() {
        // Half-inch squares: a writer with this limit writes
        // 290 by 260 ppi as 99 by 130 pixels and 290 by 276 ppi as 99 by 99.
        assert_eq!(
            half_inch_sizes(275, 200, &[(145, 130), (130, 145), (145, 138), (145, 137)]),
            [
                Some((99, 130)),
                Some((130, 99)),
                Some((99, 99)),
                Some((99, 137))
            ]
        );
    }

    #[test]
    fn resamples_only_the_directions_at_a_limit_of_450_ppi_or_denser() {
        // The writer with this limit and 300 ppi keeps 446 ppi and writes 450 by 350 ppi as
        // 149 by 175 pixels.
        assert_eq!(
            half_inch_sizes(
                450,
                300,
                &[(223, 223), (225, 225), (225, 175), (200, 225), (225, 150)]
            ),
            [
                None,
                Some((149, 149)),
                Some((149, 175)),
                Some((200, 149)),
                Some((149, 150))
            ]
        );
    }

    /// The written pixels across of `pixels` drawn across `units`, and 30 pixels down 0.15
    /// inch, with the density `limit_ppi` and `ppi`, or the pixels when the writer keeps them.
    fn across(limit_ppi: u32, ppi: u32, pixels: usize, units: i64) -> usize {
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_picture_density(Some(density(limit_ppi, ppi)));
        let size = (
            Length::from_units(units),
            Length::from_emus(137_160).unwrap(),
        );
        writer
            .resampled_size((pixels, 30), size, None)
            .map_or(pixels, |(written, _)| written.0)
    }

    #[test]
    fn tests_and_resamples_the_drawn_size_itself() {
        // Each case: limit and density in ppi, pixels across, drawn size in length units
        // (1,270 to a twip), written pixels.
        let cases = [
            // 225 pixels drawn on 720 twips are
            // 450 ppi and get 149 pixels at 300 ppi and 99 at 200 ppi; on 721 twips they stay
            // at 450 ppi and get 100 at 200 ppi.
            (450, 300, 225, 914_400, 149),
            (450, 300, 225, 915_670, 225),
            (275, 200, 225, 914_400, 99),
            (275, 200, 225, 915_670, 100),
            // A direction exactly at the limit is resampled, and one unit more keeps it: 275
            // pixels on an inch.
            (275, 200, 275, 1_828_800, 199),
            (275, 200, 275, 1_828_801, 275),
            // 211 pixels step up from 93 to 94 pixels past 573,024 units
            // at 300 ppi, and from 101 to 102 past 932,688 units at 200 ppi, before the next
            // whole twip; they are at 450 ppi on 857,504 units, and below it past them.
            (450, 300, 211, 573_024, 93),
            (450, 300, 211, 573_025, 94),
            (275, 200, 211, 932_688, 101),
            (275, 200, 211, 932_689, 102),
            (450, 300, 211, 857_504, 140),
            (450, 300, 211, 857_505, 211),
        ];
        for (limit, ppi, pixels, units, written) in cases {
            assert_eq!(
                across(limit, ppi, pixels, units),
                written,
                "{pixels} on {units}"
            );
        }
    }

    #[test]
    fn stretches_glyphs_and_rectangles_down_by_the_steps_of_the_page() {
        use super::Item;
        let page = stretched();
        let Item::Glyphs(run) = &page.items[0] else {
            panic!("no glyphs")
        };
        assert_eq!(
            (run.glyphs[0].x.units(), run.glyphs[0].y.units()),
            (500, 402)
        );
        assert_eq!(run.size.units(), 120);
        let Item::Rect(rect) = &page.items[1] else {
            panic!("no rect")
        };
        let units = [rect.x, rect.y, rect.width, rect.height].map(Length::units);
        assert_eq!(units, [100, 201, 300, 402]);
        // The page keeps its size.
        assert_eq!((page.width.units(), page.height.units()), (1000, 2000));
    }

    #[test]
    fn stretches_paths_down_and_leaves_pictures_and_everything_without_a_stretch() {
        use super::{Item, PathCommand, Point};
        let page = stretched();
        let Item::Path(path) = &page.items[2] else {
            panic!("no path")
        };
        let corner = Point {
            x: Length::from_units(1000),
            y: Length::from_units(2010),
        };
        assert_eq!(path.commands[0], PathCommand::MoveTo(corner));
        // A picture and its clip keep their layout place and size.
        assert_eq!(page.items[3], sample_page().items[3]);
        let mut plain = DisplayList {
            pages: vec![sample_page()],
        };
        Writer::new(Length::from_units(10))
            .unwrap()
            .finish(&mut plain);
        assert_eq!(plain.pages[0], sample_page());
    }

    #[test]
    fn holds_a_quotient_as_the_nearest_single_precision_number() {
        use super::{fraction, single};
        // Significands and powers of two as single-precision numbers hold the quotients:
        // 744.975 is 744.9749755859375, 434.125 is exact, 1/3 and 2/3 round up, and half of
        // 2^24 + 1 is a tie that goes to the even significand.
        let cases = [
            ((744_975, 1000), Some((12_205_670, 14))),
            ((434_125, 1000), Some((14_225_408, 15))),
            ((1, 3), Some((11_184_811, 25))),
            ((2, 3), Some((11_184_811, 24))),
            ((123_456_789, 25_400), Some((9_954_311, 11))),
            ((16_777_217, 2), Some((8_388_608, 0))),
            ((16_777_217, 1), None),
            ((0, 1), None),
            // 2^24 - 1/2 rounds up to 2^24 and stays in the range.
            (((1 << 25) - 1, 2), Some((1 << 24, 0))),
        ];
        for ((numerator, denominator), expected) in cases {
            assert_eq!(
                single(numerator, denominator).map(fraction),
                expected,
                "{numerator}/{denominator}"
            );
        }
    }

    #[test]
    fn writes_a_baseline_from_the_bottom_with_significant_digits() {
        use super::written_y;
        // Baselines on a page of 792 pt, written with five digits: the
        // distance 434.125 pt is a half and rounds up to 434.13 pt; 744.975 pt is held as
        // 744.97498 and goes down to 744.97 pt; 709.725 pt likewise goes to 709.72 pt; a
        // distance below 100 pt keeps three decimals. The baseline 586.425 pt is held as
        // 586.424988, so the distance, subtracted in single precision, is 205.575012 and rounds
        // up to 205.58 pt, where the exact 205.575 pt held as 205.574997 would go down.
        let point =
            |thousandths: i64| Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000);
        let page = point(792_000);
        assert_eq!(written_y(page, point(357_875), (5, 0)), point(357_870));
        assert_eq!(written_y(page, point(47_025), (5, 0)), point(47_030));
        assert_eq!(written_y(page, point(82_275), (5, 0)), point(82_280));
        assert_eq!(written_y(page, point(741_025), (5, 0)), point(741_025));
        assert_eq!(written_y(page, point(800_000), (5, 0)), point(800_000));
        assert_eq!(written_y(page, point(586_425), (5, 0)), point(586_420));
    }

    #[test]
    fn writes_a_baseline_from_its_count_of_steps() {
        use super::{counted_y, written_y};
        // On a page of 792 pt, a baseline whose distance from the foot lies on a half of its
        // last decimal takes the side of the single-precision points of its count of steps of
        // 1/2880 inch: 582.925 pt is 23,317 steps, whose points lie just above the half, so
        // the distance 209.075 pt is written 209.07 pt; 273.825 pt gives 518.18 pt. Both go
        // the other way from the baseline's own points. 587.925 pt and 586.425 pt
        // (205.58 pt) go the same way, and so does a half that binary numbers hold exactly.
        let point =
            |thousandths: i64| Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000);
        let page = point(792_000);
        let counted = |y: i64| counted_y(page, point(y), (5, 2), 2_880);
        let written = |y: i64| written_y(page, point(y), (5, 2));
        let pairs = [582_925, 273_825].map(|y| (counted(y), written(y)));
        assert_eq!(pairs[0], (point(582_930), point(582_920)));
        assert_eq!(pairs[1], (point(273_820), point(273_830)));
        for same in [587_925, 586_425, 357_875, 744_975, 300_000] {
            assert_eq!(counted(same), written(same), "{same}");
        }
    }

    #[test]
    fn writes_a_baseline_off_the_steps_from_its_own_points() {
        use super::{counted_y, written_y};
        // A baseline at the top, below the foot or between two steps is written as the
        // baseline's own points: 582.938 pt keeps 209.06 pt, where the nearest count, 23,318
        // steps (582.95 pt), would give 209.05 pt.
        let point =
            |thousandths: i64| Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000);
        let page = point(792_000);
        let counted = |y: i64| counted_y(page, point(y), (5, 2), 2_880);
        let written = |y: i64| written_y(page, point(y), (5, 2));
        for y in [0, 800_000, 582_938] {
            assert_eq!(counted(y), written(y), "{y}");
        }
        assert_eq!(counted(582_938), point(582_940));
    }

    #[test]
    fn writes_glyph_baselines_from_their_counts_where_the_writer_holds_steps() {
        use super::{Glyph, GlyphRun, Item};
        let point =
            |thousandths: i64| Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000);
        let glyphs = || {
            Item::Glyphs(GlyphRun {
                font: f_office_fonts::FontId::from_index(0),
                size: point(11_000),
                color: Rgb::BLACK,
                text: "a".to_owned(),
                glyphs: vec![Glyph {
                    id: 1,
                    x: point(72_000),
                    y: point(582_925),
                    text_start: 0,
                    text_end: 1,
                }],
                outline: None,
                filled: true,
                effect: false,
                turn: None,
            })
        };
        let baseline = |writer: &Writer| {
            let mut item = glyphs();
            write_digits(writer, point(792_000), &mut item);
            let Item::Glyphs(run) = item else {
                unreachable!()
            };
            run.glyphs[0].y
        };
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_digits(Some(non_zero(5)))
            .with_least_decimals(2);
        let counting = writer.with_baseline_steps(Some(non_zero(2_880)));
        assert_eq!(counting.baseline_steps(), Some(non_zero(2_880)));
        assert_eq!(writer.baseline_steps(), None);
        assert_eq!(baseline(&counting), point(582_930));
        assert_eq!(baseline(&writer), point(582_920));
    }

    #[test]
    fn writes_a_baseline_from_1000_pt_with_the_least_decimals() {
        use super::written_y;
        // A baseline 576.12 pt below the top of a page of 1,584 pt lies 1,007.88 pt above its
        // foot. Five significant digits print it as 1007.9, and two least decimals as 1007.88.
        let point =
            |thousandths: i64| Length::from_units(thousandths * Length::UNITS_PER_POINT / 1000);
        let page = point(1_584_000);
        assert_eq!(written_y(page, point(576_120), (5, 0)), point(576_100));
        assert_eq!(written_y(page, point(576_120), (5, 2)), point(576_120));
        // A distance whose second decimal is a 0 is the same with one or two.
        assert_eq!(written_y(page, point(576_400), (5, 2)), point(576_400));
        // Two least decimals change no number below 1,000 pt: on a Letter page, 434.125 pt
        // above the foot still rounds up to 434.13 pt, and 50.975 pt keeps three decimals.
        let letter = point(792_000);
        assert_eq!(written_y(letter, point(357_875), (5, 2)), point(357_870));
        assert_eq!(written_y(letter, point(741_025), (5, 2)), point(741_025));
    }

    #[test]
    fn offsets_a_rectangles_edges_as_a_text_objects_start() {
        // With a target's offset (1/2400 of the place plus 18 half-EMUs, on 635 half-EMUs), a
        // left edge at 66.5 pt moves by 0.025 pt to 66.525 pt, and a right edge at 186.75 pt by
        // 0.075 pt.
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_horizontal_offset(WriterOffset::EveryPage(Offset::Share {
                share: 2_400,
                bias: 18,
                step: 635,
            }));
        let point = |thousandths: i64| Length::from_units(thousandths * 254 / 10);
        let (width, height) = (point(612_000), point(792_000));
        let across = |writer: Writer, x: Length| {
            Length::from_units(
                writer
                    .page_offsets(width, height, Orientation::Portrait)
                    .0
                    .of(x.units(), width.units()),
            )
        };
        assert_eq!(across(writer, point(66_500)), point(25));
        assert_eq!(across(writer, point(186_750)), point(75));
        assert_eq!(
            across(Writer::new(Length::from_units(10)).unwrap(), point(66_500)),
            point(0)
        );
    }

    /// The page form of Word for Windows's writer with the steps `c` hundred-thousandths and
    /// the product rounded in `parts` of a step first.
    const fn page_form(c: i64, parts: i64) -> Offset {
        Offset::Page {
            steps: (c, 100_000),
            parts,
            per_inch: 3_000,
            product: OffsetProduct::Exact,
        }
    }

    /// The page form of [`page_form`] with the product of the dot and the page entry held in
    /// binary32, for dots of 1/600 inch.
    const fn binary32_page_form(c: i64) -> Offset {
        Offset::Page {
            steps: (c, 100_000),
            parts: 16,
            per_inch: 3_000,
            product: OffsetProduct::Binary32 { dots_per_inch: 600 },
        }
    }

    #[test]
    fn rounds_the_product_of_the_dot_and_the_page_entry_in_binary32() {
        // Across a Letter page 5,100 dots wide with c = 4.72515, the page entry is the binary32
        // number nearest 16 (5 + c / 5,100), 80.0148239. The exact rule changes from 3 to 4
        // steps at the dot 3,744; with the product of the dot 3,743 and the entry held in
        // binary32 it already gives 4 steps there, 0.096 pt, as Word does.
        let offset = |c, k: i64| binary32_page_form(c).of(k * DOT, LETTER);
        assert_eq!(page_form(472_515, 16).of(3_743 * DOT, LETTER), 1_829);
        assert_eq!(offset(472_515, 3_743), 2_438);
        assert_eq!(offset(472_515, 3_742), 1_829);
        // Elsewhere both take the same steps: the dots 1,585 and 1,586 change from 1 to 2.
        for k in [600, 1_585, 1_586, 2_664, 2_665, 3_744] {
            assert_eq!(
                offset(472_515, k),
                page_form(472_515, 16).of(k * DOT, LETTER)
            );
        }
        // A place inside a dot takes its dot's offset, and no page gives none.
        assert_eq!(
            binary32_page_form(472_515).of(3_743 * DOT + 1_000, LETTER),
            2_438
        );
        assert_eq!(binary32_page_form(472_515).of(3_743 * DOT, 0), 0);
    }

    /// A dot of 1/600 inch in half-EMUs; a step of 1/3000 inch is 609.6 half-EMUs, so that one
    /// step rounds to 610 half-EMUs and two to 1,219.
    const DOT: i64 = 3_048;

    /// The width of a Letter page, 12,240 twips, in half-EMUs.
    const LETTER: i64 = 12_240 * 1_270;

    #[test]
    fn offsets_a_place_by_whole_steps_as_if_the_page_were_larger() {
        // The page form writes a dot k of 1/600 inch as 5 k + round(round(16 k c / D) / 16)
        // in 1/3000 inch, D the page's side in dots: on a Letter page 5,100 dots wide, with
        // c = 4.72515, that gives the dots 600, 646 and 692 one step and the dot 0 none.
        for k in [600, 646, 692] {
            assert_eq!(page_form(472_515, 16).of(k * DOT, LETTER), 610);
        }
        assert_eq!(page_form(472_515, 16).of(0, LETTER), 0);
        assert_eq!(Offset::None.of(1_585 * DOT, LETTER), 0);
    }

    #[test]
    fn rounds_the_product_of_the_page_form_before_the_division() {
        // With c = 4.73073 the dot 1,585 gives 23.52 sixteenths, 24 rounded, which is 1.5
        // steps and rounds up to two, where the quotient 1.470 would round to one; the dot
        // 1,583 gives 23.49 sixteenths, 23 rounded.
        assert_eq!(page_form(473_073, 16).of(1_585 * DOT, LETTER), 1_219);
        assert_eq!(page_form(473_073, 16).of(1_583 * DOT, LETTER), 610);
        assert_eq!(page_form(473_073, 1).of(1_585 * DOT, LETTER), 610);
        assert_eq!(page_form(473_073, 0).of(1_585 * DOT, LETTER), 0);
    }

    #[test]
    fn writes_a_rectangle_with_significant_digits() {
        // A rule 0.5 pt high on a page of 842 pt, 646.7032 pt from the top: its bottom edge
        // lies 194.7968 pt above the page's foot and is written as 194.8 pt, so the rule moves
        // to 646.7 pt; its width of
        // 357.652 pt is written as 357.65 pt.
        use super::Item;
        let u = Length::from_units;
        let writer = Writer::new(u(10)).unwrap().with_digits(Some(non_zero(5)));
        let mut rect = Item::Rect(super::Rect {
            x: u(3_023_870),
            y: u(16_426_262),
            width: u(9_084_361),
            height: u(12_700),
            color: super::Rgb::BLACK,
        });
        write_digits(&writer, u(842 * 25_400), &mut rect);
        let Item::Rect(rect) = rect else {
            unreachable!()
        };
        assert_eq!(
            (
                rect.x.units(),
                rect.y.units(),
                rect.width.units(),
                rect.height.units()
            ),
            (3_023_870, 16_426_180, 9_084_310, 12_700)
        );
    }

    #[test]
    fn writes_a_rectangle_from_its_edges_on_the_steps() {
        // A rule 0.48 pt high and wide, at 13,172 and 21,198 steps of 1/3000 inch from the left
        // and top edges of a Letter page (316.128 and 508.752 pt). Its height and width are
        // written as 0.47998 and 0.48001 pt: the differences of the single-precision products of
        // its edges' steps and 0.024. A reader puts its top 508.75002 pt from the
        // page's top, at the nearest half-EMU.
        use super::Item;
        let u = Length::from_units;
        let writer = Writer::new(u(10))
            .unwrap()
            .with_digits(Some(non_zero(5)))
            .with_rectangle_steps(Some(non_zero(3_000)));
        let rect = |x, y, width, height| {
            Item::Rect(super::Rect {
                x: u(x),
                y: u(y),
                width: u(width),
                height: u(height),
                color: super::Rgb::BLACK,
            })
        };
        let mut rule = rect(8_029_651, 12_922_301, 12_192, 12_192);
        write_digits(&writer, u(792 * 25_400), &mut rule);
        let Item::Rect(rule) = rule else {
            unreachable!()
        };
        let edges = |r: &super::Rect| (r.x.units(), r.y.units(), r.width.units(), r.height.units());
        assert_eq!(edges(&rule), (8_029_702, 12_922_251, 12_192, 12_191));
        // A rectangle with an edge before the page's left edge keeps the single-precision
        // numbers of its exact size.
        let mut wide = rect(-25_400, 12_922_301, 50_800, 12_192);
        write_digits(&writer, u(792 * 25_400), &mut wide);
        let Item::Rect(wide) = wide else {
            unreachable!()
        };
        assert_eq!(edges(&wide).2, 50_800);
        assert_eq!(writer.rectangle_steps(), Some(non_zero(3_000)));
        // The same rule 42,609 steps from the left edge of a wide page (1,022.616 pt): five
        // significant digits print its left edge as 1022.6, and two least decimals as 1022.62.
        // Its other numbers lie below 1,000 pt and stay.
        let far = || rect(25_974_446, 12_922_301, 12_192, 12_192);
        let written = |writer: Writer| {
            let mut item = far();
            write_digits(&writer, u(792 * 25_400), &mut item);
            let Item::Rect(written) = item else {
                unreachable!()
            };
            edges(&written)
        };
        let (left, top, _, tall) = written(writer);
        assert_eq!((left, top, tall), (25_974_040, 12_922_251, 12_191));
        let (left, top, _, tall) = written(writer.with_least_decimals(2));
        assert_eq!((left, top, tall), (25_974_548, 12_922_251, 12_191));
    }

    #[test]
    fn writes_an_upright_image_with_significant_digits() {
        // A picture of 36 by 48 pt on a page of 792 pt, 66.25193 pt from the top: its bottom
        // edge lies 677.74807 pt above the page's foot and is written as 677.75 pt, so the
        // picture moves up to 66.25 pt.
        use super::{ImageItem, Item, Turn};
        let u = Length::from_units;
        let image = |turn| {
            Item::Image(ImageItem {
                x: u(1_143_000),
                y: u(1_682_799),
                width: u(914_400),
                height: u(1_219_200),
                clip: None,
                turn,
                image: Image::new(vec![0]),
            })
        };
        // A turned image keeps its place: its matrix is not a rectangle's numbers.
        let turn = Turn {
            xx: 0,
            xy: -Turn::SCALE,
            yx: Turn::SCALE,
            yy: 0,
        };
        let placed = |writer: Writer| {
            let mut list = DisplayList {
                pages: vec![Page {
                    width: u(612 * 25_400),
                    height: u(792 * 25_400),
                    orientation: Orientation::Portrait,
                    items: vec![image(None), image(Some(turn))],
                }],
            };
            writer.finish(&mut list);
            writer.place_pictures(&mut list);
            list.pages[0]
                .items
                .iter()
                .map(|item| match item {
                    Item::Image(image) => (image.x, image.y, image.width, image.height),
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>()
        };
        let exact = (u(1_143_000), u(1_682_799), u(914_400), u(1_219_200));
        let writer = Writer::new(u(10)).unwrap();
        assert_eq!(
            placed(writer.with_picture_digits(Some(non_zero(5)))),
            [
                (u(1_143_000), u(1_682_750), u(914_400), u(1_219_200)),
                exact
            ]
        );
        // The digits of glyphs and rectangles leave images where they are.
        assert_eq!(
            placed(writer.with_digits(Some(non_zero(5)))),
            [exact, exact]
        );

        // An upright image inside a page-placed clip group (`Group::of_page`) is placed with the
        // page's picture digits, while one inside a picture's own group (`Group::new`) keeps its
        // exact coordinates.
        let mut grouped = DisplayList {
            pages: vec![Page {
                width: u(612 * 25_400),
                height: u(792 * 25_400),
                orientation: Orientation::Portrait,
                items: vec![
                    Item::Group(super::Group::of_page(
                        vec![image(None)],
                        super::GroupClip::rect(
                            u(1_143_000),
                            u(1_682_799),
                            u(914_400),
                            u(1_219_200),
                        ),
                    )),
                    Item::Group(super::Group::new(vec![image(None)])),
                ],
            }],
        };
        writer
            .with_picture_digits(Some(non_zero(5)))
            .place_pictures(&mut grouped);
        let group_boxes: Vec<_> = grouped.pages[0]
            .items
            .iter()
            .map(|item| match item {
                Item::Group(group) => match &group.items[0] {
                    Item::Image(img) => (img.x, img.y, img.width, img.height),
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            group_boxes,
            [
                (u(1_143_000), u(1_682_750), u(914_400), u(1_219_200)),
                exact
            ]
        );
    }

    #[test]
    fn writes_an_upright_image_from_1000_pt_with_least_decimals() {
        use super::{ImageItem, Item};
        let u = Length::from_units;
        // An upright picture 1,000 pt or taller keeps the writer's least decimals (e.g. 1234.65 pt
        // stays 1234.65 pt with least_decimals = 2, instead of rounding to 5 sig figs = 1234.7 pt).
        let tall_box = |least_decimals: u32| {
            let mut tall = DisplayList {
                pages: vec![Page {
                    width: u(16_839 * 1_270),
                    height: u(11_907 * 1_270),
                    orientation: Orientation::Landscape,
                    items: vec![Item::Image(ImageItem {
                        x: u(345 * 1_270),
                        y: u(-1_497 * 1_270),
                        width: u(16_620 * 1_270),
                        height: u(24_693 * 1_270),
                        clip: None,
                        turn: None,
                        image: Image::new(vec![0]),
                    })],
                }],
            };
            let w = Writer::new(u(3_048))
                .unwrap()
                .with_picture_digits(Some(non_zero(5)))
                .with_least_decimals(least_decimals);
            w.finish(&mut tall);
            w.place_pictures(&mut tall);
            let Item::Image(img) = &tall.pages[0].items[0] else {
                unreachable!()
            };
            (img.y, img.height)
        };
        assert_eq!(tall_box(0), (u(-1_498 * 1_270), u(24_694 * 1_270)));
        assert_eq!(tall_box(2), (u(-1_497 * 1_270), u(24_693 * 1_270)));
    }

    #[test]
    fn rounds_the_stretch_of_a_glyph_to_whole_steps() {
        use super::Item;
        // The glyph's baseline and the rectangle's top after a stretch of one step of 10 units
        // on a page 2,000 units high, with glyph steps of `step` units.
        let moved = |step: Option<i64>| {
            let writer = Writer::new(Length::from_units(10))
                .unwrap()
                .with_vertical_stretch(1)
                .with_glyph_stretch_step(step.map(Length::from_units))
                .unwrap();
            let mut list = DisplayList {
                pages: vec![sample_page()],
            };
            writer.finish(&mut list);
            let (Item::Glyphs(run), Item::Rect(rect)) =
                (&list.pages[0].items[0], &list.pages[0].items[1])
            else {
                panic!("no glyphs or rect")
            };
            (run.glyphs[0].y.units(), rect.y.units())
        };
        // The exact stretch moves the baseline at 400 units by 2 units: 2/3 of a step of 3
        // rounds to one step, 2/5 of a step of 5 to none, and half a step of 4 up. The
        // rectangle's top at 200 units moves by 1 unit, which rounds to no step of 3, 4 or 5.
        assert_eq!(moved(None), (402, 201));
        assert_eq!(moved(Some(3)), (403, 200));
        assert_eq!(moved(Some(5)), (400, 200));
        assert_eq!(moved(Some(4)), (404, 200));
    }

    #[test]
    fn refuses_a_glyph_stretch_step_that_is_not_positive() {
        let writer = Writer::new(Length::from_units(10)).unwrap();
        assert_eq!(writer.with_glyph_stretch_step(Some(Length::ZERO)), None);
        assert_eq!(
            writer.with_glyph_stretch_step(Some(Length::from_units(-4))),
            None
        );
        assert_eq!(writer.with_glyph_stretch_step(None), Some(writer));
    }

    /// A writer with a stretch of one step of 10 units and glyph steps of 4 units.
    fn stepping_writer() -> Writer {
        Writer::new(Length::from_units(10))
            .unwrap()
            .with_vertical_stretch(1)
            .with_glyph_stretch_step(Some(Length::from_units(4)))
            .unwrap()
    }

    /// The glyph's baseline at 400 units and the rectangle's top at 200 units of
    /// [`sample_page`], 2,000 units high, after [`stepping_writer`] with a stretch offset and
    /// stretch factors: half a step and a quarter of one before the factor and the offset.
    fn moved(offset: super::Fraction, factors: &[(Length, super::Fraction)]) -> (i64, i64) {
        use super::Item;
        let mut list = DisplayList {
            pages: vec![sample_page()],
        };
        stepping_writer()
            .with_stretch_factors(offset, factors)
            .unwrap()
            .finish(&mut list);
        let (Item::Glyphs(run), Item::Rect(rect)) =
            (&list.pages[0].items[0], &list.pages[0].items[1])
        else {
            panic!("no glyphs or rect")
        };
        (run.glyphs[0].y.units(), rect.y.units())
    }

    #[test]
    fn counts_the_steps_of_the_stretch_with_the_factor_and_offset_of_the_page_height() {
        let u = Length::from_units;
        let page = u(2000);
        assert_eq!(moved((0, 1), &[]), (404, 200));
        // A factor below 1 takes the half step below a half, and an offset up again.
        assert_eq!(moved((0, 1), &[(page, (99, 100))]), (400, 200));
        assert_eq!(moved((1, 100), &[(page, (99, 100))]), (404, 200));
        assert_eq!(moved((-1, 100), &[(page, (1, 1))]), (400, 200));
        // A factor of 2 doubles both: a whole step, and half a step rounded up.
        assert_eq!(moved((0, 1), &[(page, (2, 1))]), (404, 204));
        // The factor of another page height leaves the page on the rounding of the exact
        // stretch, without the offset.
        assert_eq!(moved((-1, 100), &[(u(3000), (2, 1))]), (404, 200));
    }

    #[test]
    fn holds_no_stretch_factors_without_denominators_or_beyond_its_heights() {
        use super::STRETCH_HEIGHTS;
        let writer = stepping_writer();
        let page = Length::from_units(2000);
        assert_eq!(writer.with_stretch_factors((0, 0), &[]), None);
        assert_eq!(writer.with_stretch_factors((0, 1), &[(page, (1, 0))]), None);
        let many = [(page, (1, 1)); STRETCH_HEIGHTS + 1];
        assert_eq!(writer.with_stretch_factors((0, 1), &many), None);
    }

    #[test]
    fn leaves_the_items_of_a_group_where_the_layout_puts_them() {
        use super::Item;
        // The sample page's items in a group, after a writer with a stretch, glyph steps, an
        // offset of rectangles' edges and five digits: they keep every place, and output
        // paints them in their order.
        let grouped = || {
            let mut page = sample_page();
            page.items = vec![Item::Group(super::Group::new(page.items))];
            page
        };
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_vertical_stretch(1)
            .with_glyph_stretch_step(Some(Length::from_units(3)))
            .unwrap()
            .with_horizontal_offset(WriterOffset::EveryPage(Offset::Share {
                share: 2,
                bias: 0,
                step: 10,
            }))
            .with_digits(Some(non_zero(5)));
        let mut list = DisplayList {
            pages: vec![grouped()],
        };
        writer.finish(&mut list);
        assert_eq!(list.pages[0], grouped());
        let sample = sample_page();
        assert_eq!(list.pages[0].painted(), sample.painted());
    }

    #[test]
    fn places_the_items_of_a_group_of_the_page_as_the_pages_items() {
        use super::{Group, GroupClip, Item};
        // The sample page's items in a group of the page's items under a clip, after a writer
        // with a stretch, glyph steps, an offset of rectangles' edges and five digits: they
        // take the places that they take outside a group, and the clip stretches as a path.
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_vertical_stretch(1)
            .with_glyph_stretch_step(Some(Length::from_units(3)))
            .unwrap()
            .with_horizontal_offset(WriterOffset::EveryPage(Offset::Share {
                share: 2,
                bias: 0,
                step: 10,
            }))
            .with_digits(Some(non_zero(5)));
        let u = Length::from_units;
        let mut plain = DisplayList {
            pages: vec![sample_page()],
        };
        writer.finish(&mut plain);
        let mut page = sample_page();
        let clip = GroupClip::rect(u(0), u(1000), u(500), u(1000));
        page.items = vec![Item::Group(Group::of_page(page.items, clip))];
        let mut grouped = DisplayList { pages: vec![page] };
        writer.finish(&mut grouped);
        let placed = DisplayList {
            pages: vec![Page {
                items: vec![Item::Group(Group::of_page(
                    plain.pages[0].items.clone(),
                    GroupClip::rect(u(0), u(1005), u(500), u(1005)),
                ))],
                ..plain.pages.remove(0)
            }],
        };
        assert_eq!(grouped, placed);
    }

    #[test]
    fn moves_the_clip_of_a_table_cell_with_the_offsets_of_the_cells_items() {
        use super::{Group, GroupClip, Item, Rect, Rgb};
        // A cell's clip over a filled rectangle with the same edges, after a writer with an
        // offset across and down: the clip's edges stay on the rectangle's. A text box's clip
        // keeps its place.
        let offset = WriterOffset::EveryPage(Offset::Share {
            share: 2,
            bias: 0,
            step: 10,
        });
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_horizontal_offset(offset)
            .with_vertical_offset(offset);
        let u = Length::from_units;
        let (x, y, width, height) = (u(300), u(900), u(200), u(400));
        let fill = Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color: Rgb::BLACK,
        });
        let clip = GroupClip::rect(x, y, width, height);
        let page = |group: fn(Vec<Item>, GroupClip) -> Group| Page {
            width: u(1000),
            height: u(2000),
            items: vec![Item::Group(group(vec![fill.clone()], clip.clone()))],
            ..sample_page()
        };
        let mut list = DisplayList {
            pages: vec![page(Group::of_cell), page(Group::of_page)],
        };
        writer.finish(&mut list);
        let group = |page: &Page| match &page.items[0] {
            Item::Group(group) => group.clone(),
            _ => unreachable!("the page holds one group"),
        };
        let cell = group(&list.pages[0]);
        let Item::Rect(moved) = &cell.items[0] else {
            unreachable!("the group holds one rectangle")
        };
        assert_ne!((moved.x, moved.y), (x, y));
        assert_eq!(
            cell.clip,
            Some(GroupClip::rect(moved.x, moved.y, moved.width, moved.height))
        );
        assert_eq!(group(&list.pages[1]).clip, Some(clip));
    }

    #[test]
    fn moves_every_point_of_a_group_of_points_as_a_rectangles_edges() {
        use super::{Group, GroupClip, GroupPlaces, Item, PathItem, Rect, Rgb};
        // A path and a clip with the edges of a filled rectangle, in a group whose every point
        // the writer places, after a writer with an offset across and down: their points stay
        // on the rectangle's edges. In a group of the page's items, the path keeps its place.
        let offset = WriterOffset::EveryPage(Offset::Share {
            share: 2,
            bias: 0,
            step: 10,
        });
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_horizontal_offset(offset)
            .with_vertical_offset(offset);
        let u = Length::from_units;
        let (x, y, width, height) = (u(300), u(900), u(200), u(400));
        let fill = Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color: Rgb::BLACK,
        });
        let outline = |x, y, width, height| GroupClip::rect(x, y, width, height).commands;
        let path = Item::Path(PathItem {
            commands: outline(x, y, width, height),
            color: Rgb::BLACK,
            fill_rule: super::FillRule::NonZero,
        });
        let page = |places| Page {
            width: u(1000),
            height: u(2000),
            items: vec![Item::Group(Group {
                items: vec![fill.clone(), path.clone()],
                clip: Some(GroupClip::rect(x, y, width, height)),
                places,
                opacity: Opacity::FULL,
            })],
            ..sample_page()
        };
        let mut list = DisplayList {
            pages: vec![page(GroupPlaces::Points), page(GroupPlaces::Page)],
        };
        writer.finish(&mut list);
        let items = |page: &Page| match &page.items[0] {
            Item::Group(group) => (group.items.clone(), group.clip.clone()),
            _ => unreachable!("the page holds one group"),
        };
        let (moved, clip) = items(&list.pages[0]);
        let [Item::Rect(rect), Item::Path(drawn)] = moved.as_slice() else {
            unreachable!("the group holds a rectangle and a path")
        };
        assert_ne!((rect.x, rect.y), (x, y));
        let edges = outline(rect.x, rect.y, rect.width, rect.height);
        assert_eq!(drawn.commands, edges);
        assert_eq!(clip.map(|clip| clip.commands), Some(edges));
        let (kept, _) = items(&list.pages[1]);
        assert_eq!(kept[1], path);
    }

    #[test]
    fn moves_the_upright_pictures_of_a_group_of_points_as_a_rectangles_edges() {
        use super::{Group, GroupPlaces, Image, ImageItem, Item, Rect, Rgb};
        // A picture and a filled rectangle with the same edges, in a group whose every point
        // the writer places: the picture moves with the rectangle. A picture of the page, and
        // one in a group of the page's items, keep their places.
        let offset = WriterOffset::EveryPage(Offset::Share {
            share: 2,
            bias: 0,
            step: 10,
        });
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_horizontal_offset(offset)
            .with_vertical_offset(offset);
        let u = Length::from_units;
        let (x, y, width, height) = (u(300), u(900), u(200), u(400));
        let picture = ImageItem {
            x,
            y,
            width,
            height,
            clip: None,
            turn: None,
            image: Image::new(vec![0]),
        };
        let fill = Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color: Rgb::BLACK,
        });
        let group = |places| {
            Item::Group(Group {
                items: vec![Item::Image(picture.clone()), fill.clone()],
                clip: None,
                places,
                opacity: Opacity::FULL,
            })
        };
        let mut list = DisplayList {
            pages: vec![Page {
                width: u(1000),
                height: u(2000),
                items: vec![
                    group(GroupPlaces::Points),
                    group(GroupPlaces::Page),
                    Item::Image(picture.clone()),
                ],
                ..sample_page()
            }],
        };
        writer.finish(&mut list);
        let items = &list.pages[0].items;
        let Item::Group(placed) = &items[0] else {
            unreachable!("the page holds a group first")
        };
        let [Item::Image(moved), Item::Rect(rect)] = placed.items.as_slice() else {
            unreachable!("the group holds a picture and a rectangle")
        };
        assert_ne!((rect.x, rect.y), (x, y));
        assert_eq!(
            (moved.x, moved.y, moved.width, moved.height),
            (rect.x, rect.y, rect.width, rect.height)
        );
        let Item::Group(page_group) = &items[1] else {
            unreachable!("the page holds a group second")
        };
        assert_eq!(page_group.items[0], Item::Image(picture.clone()));
        assert_eq!(items[2], Item::Image(picture));
    }

    /// The writer offset of a Letter page of Word for Windows across: 4.72515 steps over the
    /// page, in sixteenths of a step, with a binary32 product of dots of 1/600 inch.
    const LETTER_ACROSS: Offset = Offset::Page {
        steps: (472_515, 100_000),
        parts: 16,
        per_inch: 3_000,
        product: super::OffsetProduct::Binary32 { dots_per_inch: 600 },
    };

    #[test]
    fn writes_an_edge_between_two_dots_by_the_entry_at_its_own_place() {
        // On a Letter page 612 pt wide, an edge 0.04 dot past dot 4,700 is written at step
        // 23,505 by the entry at its own place, where the offset of its nearest dot moves it to
        // 0.2 step past step 23,504; on a whole dot both give the same place.
        let side = 612 * 25_400;
        let between = 4_700 * 3_048 + 122;
        assert_eq!(LETTER_ACROSS.written_place(between, side), 14_328_648);
        assert_eq!(between + LETTER_ACROSS.of(between, side), 14_328_160);
        let dot = 4_800 * 3_048;
        assert_eq!(LETTER_ACROSS.written_place(dot, side), 14_632_838);
        assert_eq!(dot + LETTER_ACROSS.of(dot, side), 14_632_838);
        // Every other offset moves the edge as it moves a whole dot.
        let share = Offset::Share {
            share: 2,
            bias: 0,
            step: 10,
        };
        assert_eq!(
            share.written_place(between, side),
            between + share.of(between, side)
        );
    }

    /// The dashes that a writer draws, as left edge, top edge, width and height, which moves
    /// each place right by a tenth of its distance from the page's left edge and lays the
    /// dashes of a line as `lines` says, and whether their group keeps its clip. The line runs
    /// across from 1,000 to 2,000 units, 20 units wide, and the layout lays its dashes, 100
    /// units long every 200 from its start, to one repeat past its end.
    fn drawn_dashes(lines: super::DashedLines) -> (Vec<(i64, i64, i64, i64)>, bool) {
        use super::{Group, Item, Rect};
        let u = Length::from_units;
        let writer = Writer::new(u(1))
            .unwrap()
            .with_horizontal_offset(WriterOffset::EveryPage(Offset::Share {
                share: 10,
                bias: 0,
                step: 1,
            }))
            .with_dashed_lines(lines);
        let dashes = (0..6)
            .map(|n| {
                Item::Rect(Rect {
                    x: u(1_000 + 200 * n),
                    y: u(500),
                    width: u(100),
                    height: u(20),
                    color: Rgb::BLACK,
                })
            })
            .collect();
        let line = [u(1_000), u(500), u(1_000), u(20)];
        let mut list = DisplayList {
            pages: vec![Page {
                width: u(10_000),
                height: u(10_000),
                items: vec![Item::Group(Group::of_dashes(dashes, line, true))],
                ..sample_page()
            }],
        };
        writer.finish(&mut list);
        let Item::Group(group) = &list.pages[0].items[0] else {
            unreachable!("the page holds one group")
        };
        let boxes = group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => {
                    Some((r.x.units(), r.y.units(), r.width.units(), r.height.units()))
                }
                _ => None,
            })
            .collect();
        (boxes, group.clip.is_some())
    }

    #[test]
    fn lays_the_dashes_of_a_line_from_its_placed_start_or_each_dash_alone() {
        // The offset moves the line's start from 1,000 to 1,100 units and its end from 2,000 to
        // 2,200. Drawn as one line, the dashes keep their period of 200 from the placed start,
        // and the dash that the layout laid past the end, at 2,000, falls inside the placed line.
        let (whole, clipped) = drawn_dashes(super::DashedLines::WholeLine);
        let period = |count: i64, step: i64, long: i64| {
            (0..count)
                .map(|n| (1_100 + step * n, 500, long, 20))
                .collect::<Vec<_>>()
        };
        assert_eq!(whole, period(6, 200, 100));
        assert!(!clipped);
        // Drawn dash by dash, each dash is cut at the line's end and then moved as a filled
        // rectangle on its own: each grows to 110 units and the period to 220, and the dash past
        // the end is gone.
        let (each, clipped) = drawn_dashes(super::DashedLines::EachDash);
        assert_eq!(each, period(5, 220, 110));
        assert!(!clipped);
    }

    /// The items that the writer draws from a group of `places` on a Letter page of Word for
    /// Windows that holds two rectangles whose left edges lie 0.04 dot past dot 4,700: one dot
    /// wide, and four dots wide.
    fn drawn_rectangles(places: super::GroupPlaces) -> Vec<super::Item> {
        use super::{Group, Item, Rect};
        let u = Length::from_units;
        let writer = Writer::new(u(1))
            .unwrap()
            .with_horizontal_offset(WriterOffset::EveryPage(LETTER_ACROSS));
        let rect = Rect {
            x: u(4_700 * 3_048 + 122),
            y: u(9_000_000),
            width: u(3_048),
            height: u(50_000),
            color: Rgb::BLACK,
        };
        let wide = Rect {
            width: u(4 * 3_048),
            ..rect.clone()
        };
        let mut list = DisplayList {
            pages: vec![Page {
                width: u(612 * 25_400),
                height: u(792 * 25_400),
                items: vec![Item::Group(Group {
                    items: vec![Item::Rect(rect), Item::Rect(wide)],
                    clip: None,
                    places,
                    opacity: Opacity::FULL,
                })],
                ..sample_page()
            }],
        };
        writer.finish(&mut list);
        match &list.pages[0].items[0] {
            Item::Group(group) => group.items.clone(),
            _ => unreachable!("the page holds one group"),
        }
    }

    #[test]
    fn draws_a_stroked_rectangle_and_then_its_stroke_after_placing_its_edges() {
        use super::{FillRule, GroupPlaces, Item, PathCommand, Point};
        // A rectangle one dot wide whose edges lie 0.04 dot past dots 4,700 and 4,701 of a
        // Letter page, stroked 0.14 pt wide: its edges go to steps 23,505 and 23,510, and its
        // stroke's outline follows it, 0.07 pt outside the edges; it is narrower than the stroke,
        // so the outline has no inner part. In a group of points, the left edge takes the offset
        // of its nearest dot instead.
        let u = Length::from_units;
        let stroked = drawn_rectangles(GroupPlaces::Stroked { width: u(3_556) });
        let [Item::Rect(placed), Item::Path(outline), ..] = stroked.as_slice() else {
            unreachable!("each rectangle and then its stroke's outline")
        };
        assert_eq!(placed.x, u(14_328_648));
        assert_eq!(placed.width, u(14_331_696 - 14_328_648));
        assert_eq!((placed.y, placed.height), (u(9_000_000), u(50_000)));
        assert_eq!(
            (outline.color, outline.fill_rule),
            (Rgb::BLACK, FillRule::NonZero)
        );
        let (right, below) = (u(14_331_696), u(9_050_000) + u(1_778));
        let at = |x, y| Point { x, y };
        // The outer outline starts at the left end of the bottom edge, 0.07 pt below it, and its
        // corner's quarter circle has its arms 982 units long.
        assert_eq!(
            outline.commands[..3],
            [
                PathCommand::MoveTo(at(u(14_328_648), below)),
                PathCommand::LineTo(at(right, below)),
                PathCommand::CubicTo(
                    at(right + u(982), below),
                    at(right + u(1_778), u(9_050_000) + u(982)),
                    at(right + u(1_778), u(9_050_000)),
                ),
            ]
        );
        assert_eq!(outline.commands.len(), 10);
        let points = drawn_rectangles(GroupPlaces::Points);
        let [Item::Rect(nearest), Item::Rect(_)] = points.as_slice() else {
            unreachable!("a group of points draws the rectangles alone")
        };
        assert_eq!(nearest.x, u(14_328_160));
    }

    #[test]
    fn draws_the_inner_outline_of_the_stroke_of_a_rectangle_wider_than_the_stroke() {
        use super::{GroupPlaces, Item, PathCommand, Point};
        // A rectangle four dots wide, stroked 0.14 pt wide: the inner outline of its stroke
        // starts 0.07 pt above the left end of its bottom edge and goes through the ends of its
        // edges moved 0.07 pt inward.
        let u = Length::from_units;
        let stroked = drawn_rectangles(GroupPlaces::Stroked { width: u(3_556) });
        let [_, _, Item::Rect(wide), Item::Path(outline)] = stroked.as_slice() else {
            unreachable!("each rectangle and then its stroke's outline")
        };
        let (left, right, bottom) = (wide.x, wide.x + wide.width, u(9_050_000));
        assert_eq!(left, u(14_328_648));
        let at = |x, y| Point { x, y };
        assert_eq!(
            outline.commands[10..13],
            [
                PathCommand::MoveTo(at(left, bottom - u(1_778))),
                PathCommand::LineTo(at(left + u(1_778), bottom)),
                PathCommand::LineTo(at(left + u(1_778), u(9_000_000))),
            ]
        );
        assert_eq!(
            outline.commands[17],
            PathCommand::LineTo(at(right, bottom - u(1_778)))
        );
        assert_eq!(outline.commands.len(), 20);
    }

    #[test]
    fn writes_every_point_of_a_group_of_points_with_the_writers_digits() {
        use super::{Group, GroupPlaces, Item, PathCommand, PathItem, Point, Rgb};
        // A point at 123.4567 pt across and 700.1234 pt down a page of 792 pt, written with
        // five digits: 123.46 pt across, and its height as a baseline.
        let u = Length::from_units;
        let point = Point {
            x: u(3_135_800),
            y: u(17_783_134),
        };
        let height = u(792 * 25_400);
        let page = Page {
            width: u(612 * 25_400),
            height,
            items: vec![Item::Group(Group {
                items: vec![Item::Path(PathItem {
                    commands: vec![PathCommand::MoveTo(point), PathCommand::Close],
                    color: Rgb::BLACK,
                    fill_rule: super::FillRule::NonZero,
                })],
                clip: None,
                places: GroupPlaces::Points,
                opacity: Opacity::FULL,
            })],
            ..sample_page()
        };
        let written = |steps: Option<u32>| {
            let writer = Writer::new(Length::from_units(1))
                .unwrap()
                .with_digits(Some(non_zero(5)))
                .with_rectangle_steps(steps.map(non_zero));
            let mut list = DisplayList {
                pages: vec![page.clone()],
            };
            writer.finish(&mut list);
            match &list.pages[0].items[0] {
                Item::Group(group) => match &group.items[0] {
                    Item::Path(path) => path.commands[0].points().next(),
                    _ => None,
                },
                _ => None,
            }
        };
        let plain = written(None).unwrap();
        assert_eq!(plain.x, u(3_135_884));
        assert_eq!(plain.y, super::written_y(height, point.y, (5, 0)));
        // A writer that holds a rectangle's edges on steps of 1/3000 inch holds no point: on
        // steps, the point would lie at 29,172 steps down, 700.128 pt.
        assert_eq!(written(Some(3_000)), Some(plain));
    }

    /// [`sample_page`] after a writer with a step of 10 units and a vertical stretch of one
    /// step: y grows by 1/200, and x stays.
    fn stretched() -> Page {
        let writer = Writer::new(Length::from_units(10))
            .unwrap()
            .with_vertical_stretch(1);
        let mut list = DisplayList {
            pages: vec![sample_page()],
        };
        writer.finish(&mut list);
        list.pages.remove(0)
    }

    /// A page of 1,000 by 2,000 units with a glyph, a rectangle, a path and a clipped image.
    fn sample_page() -> Page {
        use super::{Clip, Glyph, GlyphRun, ImageItem, Item, PathCommand, PathItem, Point, Rect};
        let u = Length::from_units;
        let glyph = Glyph {
            id: 1,
            x: u(500),
            y: u(400),
            text_start: 0,
            text_end: 1,
        };
        let items = vec![
            Item::Glyphs(GlyphRun {
                font: f_office_fonts::FontId::from_index(0),
                size: u(120),
                color: super::Rgb::default(),
                text: "a".to_owned(),
                glyphs: vec![glyph],
                outline: None,
                filled: true,
                effect: false,
                turn: None,
            }),
            Item::Rect(Rect {
                x: u(100),
                y: u(200),
                width: u(300),
                height: u(400),
                color: super::Rgb::default(),
            }),
            Item::Path(PathItem {
                commands: vec![PathCommand::MoveTo(Point {
                    x: u(1000),
                    y: u(2000),
                })],
                color: super::Rgb::default(),
                fill_rule: super::FillRule::NonZero,
            }),
            Item::Image(ImageItem {
                x: u(0),
                y: u(0),
                width: u(1000),
                height: u(2000),
                clip: Some(Clip {
                    x: u(100),
                    y: u(200),
                    width: u(100),
                    height: u(200),
                }),
                turn: None,
                image: Image::new(vec![0]),
            }),
        ];
        Page {
            width: u(1000),
            height: u(2000),
            orientation: Orientation::Portrait,
            items,
        }
    }

    #[test]
    fn detects_formats_from_their_signatures() {
        let mut emf = vec![1, 0, 0, 0];
        emf.resize(40, 0);
        emf.extend_from_slice(b" EMF");
        let cases: [(&[u8], ImageFormat); 12] = [
            (b"\x89PNG\r\n\x1a\nrest", ImageFormat::Png),
            (&[0xFF, 0xD8, 0xFF, 0xE0], ImageFormat::Jpeg),
            (b"GIF89a", ImageFormat::Gif),
            (b"GIF87a", ImageFormat::Gif),
            (b"BM", ImageFormat::Bmp),
            (b"II*\0", ImageFormat::Tiff),
            (b"MM\0*", ImageFormat::Tiff),
            (&emf, ImageFormat::Emf),
            (&[0xD7, 0xCD, 0xC6, 0x9A], ImageFormat::Wmf),
            (&[1, 0, 9, 0], ImageFormat::Wmf),
            (&[2, 0, 9, 0], ImageFormat::Wmf),
            (&[1, 0, 0, 0], ImageFormat::Unknown),
        ];
        for (data, format) in cases {
            assert_eq!(ImageFormat::detect(data), format, "{data:?}");
        }
        assert_eq!(ImageFormat::detect(&emf[..43]), ImageFormat::Unknown);
        assert_eq!(ImageFormat::detect(b""), ImageFormat::Unknown);
    }

    #[test]
    fn shares_the_bytes_of_an_image() {
        let image = Image::new(vec![0xFF, 0xD8, 0xFF]);
        assert_eq!(image.format, ImageFormat::Jpeg);
        let copy = image.clone();
        assert!(Arc::ptr_eq(
            image.data.inline_bytes().unwrap(),
            copy.data.inline_bytes().unwrap()
        ));
    }

    #[test]
    fn shows_the_part_of_a_clip_that_lies_on_the_image() {
        let length = Length::from_units;
        let clip = |x, y, width, height| super::Clip {
            x: length(x),
            y: length(y),
            width: length(width),
            height: length(height),
        };
        let item = |clip| super::ImageItem {
            x: length(100),
            y: length(200),
            width: length(80),
            height: length(40),
            clip,
            turn: None,
            image: Image::new(vec![0xFF, 0xD8, 0xFF]),
        };
        // A clip beyond the image's right edge, from a crop below zero, and inside its bottom.
        assert_eq!(
            item(Some(clip(100, 200, 100, 30))).shown(),
            Some(clip(100, 200, 80, 30))
        );
        // A clip around the whole image shows all of it.
        assert_eq!(
            item(Some(clip(90, 190, 100, 60))).shown(),
            Some(clip(100, 200, 80, 40))
        );
        assert_eq!(item(Some(clip(180, 200, 10, 40))).shown(), None);
        assert_eq!(item(None).shown(), None);
    }

    #[test]
    fn first_place_is_the_first_place_that_map_places_maps() {
        use super::{Group, Item, Rect};
        let rect = |y| {
            Item::Rect(Rect {
                x: Length::from_units(1),
                y: Length::from_units(y),
                width: Length::from_units(2),
                height: Length::from_units(3),
                color: Rgb::BLACK,
            })
        };
        let group = |items| Item::Group(Group::new(items));
        let empty = group(Vec::new());
        let nested = group(vec![empty.clone(), rect(5), rect(7)]);
        for item in [rect(4), empty, nested] {
            let mut mapped = None;
            item.clone().map_places(
                |place| {
                    mapped.get_or_insert(place);
                    place
                },
                |length| length,
            );
            assert_eq!(item.first_place(), mapped);
        }
    }

    /// A gradient from black at 100,000 millionths through a red of 201, 10, 0 and, at the same
    /// place 500,000, blue, to white at the end.
    fn four_stops() -> super::GradientItem {
        use super::{FillRule, GradientItem, GradientStop, Point};
        let origin = Point {
            x: Length::ZERO,
            y: Length::ZERO,
        };
        let stops = vec![
            GradientStop::new(100_000, Rgb::BLACK),
            GradientStop::new(
                500_000,
                Rgb {
                    r: 201,
                    g: 10,
                    b: 0,
                },
            ),
            GradientStop::new(500_000, Rgb { r: 0, g: 0, b: 255 }),
            GradientStop::new(GradientStop::END, Rgb::WHITE),
        ];
        GradientItem::new(Vec::new(), FillRule::NonZero, (origin, origin), stops)
    }

    #[test]
    fn gives_the_color_of_a_gradient_between_its_stops_and_beyond_its_ends() {
        let gradient = four_stops();
        assert_eq!(gradient.color_at(-5), Rgb::BLACK);
        assert_eq!(gradient.color_at(50_000), Rgb::BLACK);
        assert_eq!(gradient.color_at(2_000_000), Rgb::WHITE);
        // A half of 201 rounds up and a half of 10 is 5.
        assert_eq!(gradient.color_at(300_000), Rgb { r: 101, g: 5, b: 0 });
        assert_eq!(
            gradient.color_at(750_000),
            Rgb {
                r: 128,
                g: 128,
                b: 255
            }
        );
    }

    #[test]
    fn gives_the_later_color_where_two_stops_meet_and_black_without_stops() {
        let gradient = four_stops();
        assert_eq!(
            gradient.color_at(499_999),
            Rgb {
                r: 201,
                g: 10,
                b: 0
            }
        );
        assert_eq!(gradient.color_at(500_000), Rgb { r: 0, g: 0, b: 255 });
        let mut empty = gradient;
        empty.stops.clear();
        assert_eq!(empty.color_at(0), Rgb::BLACK);
    }

    #[test]
    fn moves_the_axis_of_a_gradient_with_its_outline() {
        use super::{FillRule, GradientItem, Item, PathCommand, Point};
        let at = |x, y| Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        };
        let mut item = Item::Gradient(GradientItem::new(
            vec![PathCommand::MoveTo(at(1, 2)), PathCommand::LineTo(at(3, 4))],
            FillRule::NonZero,
            (at(0, 0), at(10, 0)),
            Vec::new(),
        ));
        item.map_places(
            |p| Point {
                x: p.x + Length::from_units(100),
                y: p.y,
            },
            |length| length,
        );
        let Item::Gradient(moved) = &item else {
            panic!("not a gradient");
        };
        assert_eq!(moved.commands[0], PathCommand::MoveTo(at(101, 2)));
        assert_eq!((moved.start, moved.end), (at(100, 0), at(110, 0)));
        assert_eq!(item.first_place(), Some(at(101, 2)));
    }
}
