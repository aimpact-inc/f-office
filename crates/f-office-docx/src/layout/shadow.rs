//! The outer shadow of a shape. A shadow with a blur, or less than opaque, is one picture of
//! pixels before the shape: the shape's filled paths moved by the shadow's offset, blurred, in
//! the shadow's color. An opaque shadow without a blur is the shape's paths moved, in its
//! color.

#[cfg(doc)]
use f_office_drawingml::effect::OuterShadow;
use f_office_drawingml::effect::{
    Reflection as DrawingMlReflection, ShadowColor, ShadowOffset, ShadowScale,
};
use f_office_drawingml::gradient::{ResolvedEffectGradient, ResolvedEffectGradientKind};
use f_office_effects::{
    ColoredLayer, FillRule as ShadowRule, Gradient as EffectGradient,
    GradientKind as EffectGradientKind, GradientStop as EffectGradientStop,
    InnerShadow as EffectInnerShadow, MaskFormat, MaskSource, Outline, Picture, PictureMask,
    PixelLength, Place, Reflection as EffectReflection, ReflectionContent, Scene, SceneKind,
    Segment, Shadow, Share, SoftEdge, SoftEdgeBorder, SurfaceReflection,
};
use f_office_paint::{
    FillRule, GroupPlaces, Image, ImageColor, ImageFormat, ImageItem, InkConversion, Item, Opacity,
    Page, PathCommand, PathItem, Point, Rect, Rgb, Turn, stroke,
};
use f_office_units::scale::DRAWING_WHOLE;
use f_office_units::{Edges, Length, div_round, div_round_i128};

use crate::params::{
    CHART_SHADOW_CLIP_ROOM, CHART_SHADOW_TRIM, GRADIENT_MAX_SIDE, SHADOW_BLUR_PIXELS,
    SHADOW_BLUR_SPREAD, SHADOW_BOX_ROOM, SHADOW_BOX_STEP, SHADOW_PIXELS_PER_INCH,
};

/// One filled outline of a shape: its commands and its rule.
type Filled = (Vec<PathCommand>, FillRule);

/// The items of an outer shadow of the blur radius `blur` that lies `offset` right of and below
/// a shape whose items are `items` ([`OuterShadow`]), in the shadow's color and opacity
/// `color`, which go before the shape's items. The shape casts its filled
/// paths and rectangles. An opaque shadow without a blur is each of them moved by the
/// shadow's offset, in its color. Another shadow is one effect picture ([`Scene::Shadow`]):
/// its box is the outline's bounds moved by the offset, each edge rounded to the nearest
/// [`SHADOW_BOX_STEP`] and grown by the blur radius rounded up to whole steps and
/// [`SHADOW_BOX_ROOM`] more; its pixels are the box's at [`SHADOW_PIXELS_PER_INCH`] over the
/// least whole number that lets the blur radius span at most [`SHADOW_BLUR_PIXELS`], rounded;
/// and its blur has a standard deviation of [`SHADOW_BLUR_SPREAD`] of the radius. `None` when
/// the items cast nothing, or a place leaves the range of a length or of a picture.
pub(super) fn items(
    blur: Length,
    offset: ShadowOffset,
    ShadowColor { rgb, opacity }: ShadowColor,
    items: &[Item],
) -> Option<Vec<Item>> {
    let outlines: Vec<Filled> = outlined(items).into_iter().filter_map(filled).collect();
    if outlines.is_empty() {
        return None;
    }
    if blur <= Length::ZERO && opacity == Opacity::FULL {
        return Some(
            outlines
                .into_iter()
                .map(|(commands, fill_rule)| {
                    Item::Path(PathItem {
                        commands: commands.iter().map(|c| moved(*c, offset)).collect(),
                        color: rgb,
                        fill_rule,
                    })
                })
                .collect(),
        );
    }
    let frame = picture_box(bounds(&outlines)?, offset, blur)?;
    let refs: Vec<(&[PathCommand], FillRule, Length)> = outlines
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    Some(vec![picture_item(
        &refs,
        None,
        frame,
        offset,
        Length::ZERO,
        blur,
        ShadowColor { rgb, opacity },
    )?])
}

/// The outer shadow of a chart's shape: its paths moved, or one picture ([`chart_items`]).
pub(super) enum ChartShadow {
    /// An opaque shadow without a blur: the shape's paths scaled, moved and in its color.
    Paths(Vec<Item>),
    /// Another shadow: one effect picture.
    Picture(Item),
}

impl ChartShadow {
    /// The items that draw the shadow.
    pub(super) fn into_items(self) -> Vec<Item> {
        match self {
            Self::Paths(paths) => paths,
            Self::Picture(picture) => vec![picture],
        }
    }
}

/// How a chart's shape casts its outer shadow: the shadow's blur radius, its offset, its scale
/// and its color, and the clip that the chart draws its shadows in.
pub(super) struct ChartCast {
    /// The radius of its blur (`blurRad`).
    pub(super) blur: Length,
    /// How far right of and below the shape it lies.
    pub(super) offset: ShadowOffset,
    /// Its size against the shape's, about the point of the shape's box that stays.
    pub(super) scale: ShadowScale,
    /// Its color and opacity.
    pub(super) color: ShadowColor,
    /// The clip that the chart draws its shadows in, on the page.
    pub(super) clip: Edges<Length>,
}

/// The outer shadow `cast` of a chart's shape whose items are `items`, which goes before all the
/// shapes of its chart group. The shape casts its filled paths and rectangles, scaled by the
/// shadow's scale about the point of their bounds that its alignment names and moved by its
/// offset. An opaque shadow without a blur is those paths in the shadow's color
/// ([`ChartShadow::Paths`]). Another is one effect picture ([`ChartShadow::Picture`]): its box
/// is the cast outline's bounds, by the turning points of its curves rather than their control
/// points, each edge rounded to the nearest [`SHADOW_BOX_STEP`], held [`CHART_SHADOW_CLIP_ROOM`]
/// steps inside the clip and grown by the blur radius rounded up to whole steps and
/// [`SHADOW_BOX_ROOM`] more; its pixels are the box's, as [`items`] counts them, drawn in the
/// box with its right and bottom edges [`CHART_SHADOW_TRIM`] of one of its own pixels in, the
/// box's width over its pixels across and its height over its pixels down. `None` when the
/// items cast nothing, the picture's box lies outside the clip, or a place leaves the range of
/// a length or of a picture.
pub(super) fn chart_items(cast: &ChartCast, items: &[Item]) -> Option<ChartShadow> {
    let outlines: Vec<Filled> = outlined(items).into_iter().filter_map(filled).collect();
    let bounds = outlines
        .iter()
        .filter_map(|(commands, _)| bounds_of(commands, Curves::Turns))
        .reduce(|a, b| Edges {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        })?;
    let scaled = scale_about(bounds, cast.scale);
    let place = |point: Point| {
        let point = scaled(point)?;
        Some(Point {
            x: point.x + cast.offset.across,
            y: point.y + cast.offset.down,
        })
    };
    if cast.blur <= Length::ZERO && cast.color.opacity == Opacity::FULL {
        let paths = outlines
            .into_iter()
            .map(|(commands, fill_rule)| {
                let commands = commands
                    .iter()
                    .map(|command| placed(*command, &place))
                    .collect::<Option<Vec<_>>>()?;
                Some(Item::Path(PathItem {
                    commands,
                    color: cast.color.rgb,
                    fill_rule,
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        return Some(ChartShadow::Paths(paths));
    }
    let corner = |x: Length, y: Length| place(Point { x, y });
    let (first, last) = (
        corner(bounds.left, bounds.top)?,
        corner(bounds.right, bounds.bottom)?,
    );
    let frame = chart_picture_box(
        Edges {
            left: first.x.min(last.x),
            top: first.y.min(last.y),
            right: first.x.max(last.x),
            bottom: first.y.max(last.y),
        },
        cast.clip,
        cast.blur,
    )?;
    let refs: Vec<(&[PathCommand], FillRule, Length)> = outlines
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    let picture = shadow_picture(
        &refs,
        None,
        frame,
        &place,
        (Length::ZERO, cast.blur),
        cast.color,
    )?;
    let drawn = Edges {
        right: frame.right - half_pixel_trim(frame.right - frame.left, picture.width)?,
        bottom: frame.bottom - half_pixel_trim(frame.bottom - frame.top, picture.height)?,
        ..frame
    };
    Some(ChartShadow::Picture(effect_image_item(drawn, &picture)))
}

/// One side's inward half-pixel trim (`side * CHART_SHADOW_TRIM.0 / (CHART_SHADOW_TRIM.1 * pixels)`),
/// rounded to the nearest unit.
fn half_pixel_trim(side: Length, pixels: u32) -> Option<Length> {
    if pixels == 0 {
        return None;
    }
    let (trim, whole) = CHART_SHADOW_TRIM;
    let units = div_round_i128(
        i128::from(side.units()) * i128::from(trim),
        i128::from(whole) * i128::from(pixels),
    );
    Some(Length::from_units(i64::try_from(units).ok()?))
}

/// Applies Word for Windows' document-wide half-pixel right/bottom trim to effect pictures
/// (`Scene::Shadow`, `Scene::SoftEdge`, `Scene::Reflection`, `Scene::SurfaceReflection`).
///
/// Word leaves only the very first effect picture untrimmed when no prior image or `OfficeArt`
/// graphic (`Item::Path`, `Item::Image`, `Item::Gradient`, `Item::Tiling`) has been painted yet
/// in the document; native Word text (`Item::Glyphs`) and borders/shading (`Item::Rect`) do not
/// flip that state. Once any prior image or `OfficeArt` graphic has been painted on the same or an
/// earlier page, every subsequent effect picture keeps its exact pixel bitmap while its drawn box
/// trims its right and bottom edges inward by [`CHART_SHADOW_TRIM`] (half) of one of its own
/// pixels. Chart shadows inside `GroupPlaces::Own` are already trimmed by [`chart_items`] and are
/// not trimmed a second time, though they still mark `OfficeArt` state as seen for later pages.
pub(super) fn trim_effect_pictures(pages: &mut Vec<Page>) {
    let mut seen_office_art = false;
    *pages = std::mem::take(pages)
        .into_iter()
        .map(|page| {
            page.map_items(|mut items| {
                trim_items(&mut items, &mut seen_office_art);
                items
            })
        })
        .collect();
}

fn trim_items(items: &mut [Item], seen_office_art: &mut bool) {
    for item in items {
        match item {
            Item::Group(group) => {
                if group.places == GroupPlaces::Own {
                    if contains_office_art(&group.items) {
                        *seen_office_art = true;
                    }
                } else {
                    trim_items(&mut group.items, seen_office_art);
                }
            }
            Item::Path(_) | Item::Gradient(_) | Item::Tiling(_) => {
                *seen_office_art = true;
            }
            Item::Image(image) => {
                if *seen_office_art && image.image.format == ImageFormat::EffectPicture {
                    trim_effect_image(image);
                }
                *seen_office_art = true;
            }
            Item::Glyphs(_) | Item::Rect(_) => {}
        }
    }
}

fn contains_office_art(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Path(_) | Item::Image(_) | Item::Gradient(_) | Item::Tiling(_) => true,
        Item::Group(group) => contains_office_art(&group.items),
        Item::Glyphs(_) | Item::Rect(_) => false,
    })
}

/// Reads `(width, height)` from an encoded effect picture when its scene is one of Word's
/// half-pixel-trimmed `OfficeArt` effects (`Shadow`, `SoftEdge`, `Reflection`, `SurfaceReflection`).
fn trimmable_effect_pixels(bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height, kind) = Picture::encoded_header(bytes)?;
    matches!(
        kind,
        SceneKind::Shadow
            | SceneKind::SoftEdge
            | SceneKind::Reflection
            | SceneKind::SurfaceReflection
    )
    .then_some((width, height))
}

fn trim_effect_image(image: &mut ImageItem) {
    let Some(bytes) = image.image.load_bytes() else {
        return;
    };
    let Some((width_px, height_px)) = trimmable_effect_pixels(&bytes) else {
        return;
    };
    if let (Some(dw), Some(dh)) = (
        half_pixel_trim(image.width, width_px),
        half_pixel_trim(image.height, height_px),
    ) {
        image.width = (image.width - dw).max(Length::ZERO);
        image.height = (image.height - dh).max(Length::ZERO);
    }
}

/// The place of each point of a shape whose outline has the bounds `bounds` under the scale
/// `scale`: its distance from the point of the bounds that the scale's alignment names, scaled
/// across and down, each rounded to the nearest unit.
fn scale_about(bounds: Edges<Length>, scale: ShadowScale) -> impl Fn(Point) -> Option<Point> {
    let (across, down) = scale.align.halves();
    let anchor = |first: Length, last: Length, halves: i64| {
        Some(first + (last - first).checked_mul(halves)?.div_round(2))
    };
    let origin = anchor(bounds.left, bounds.right, across)
        .zip(anchor(bounds.top, bounds.bottom, down))
        .map(|(x, y)| Point { x, y });
    move |point: Point| {
        let origin = origin?;
        let scaled = |value: Length, from: Length, by: i64| {
            let units = div_round_i128(
                i128::from((value - from).units()) * i128::from(by),
                i128::from(ShadowScale::UNITS),
            );
            Some(from + Length::from_units(i64::try_from(units).ok()?))
        };
        Some(Point {
            x: scaled(point.x, origin.x, scale.across)?,
            y: scaled(point.y, origin.y, scale.down)?,
        })
    }
}

/// `command` with each of its points carried to `place`.
fn placed(command: PathCommand, place: &impl Fn(Point) -> Option<Point>) -> Option<PathCommand> {
    Some(match command {
        PathCommand::MoveTo(point) => PathCommand::MoveTo(place(point)?),
        PathCommand::LineTo(point) => PathCommand::LineTo(place(point)?),
        PathCommand::QuadTo(control, point) => PathCommand::QuadTo(place(control)?, place(point)?),
        PathCommand::CubicTo(first, second, point) => {
            PathCommand::CubicTo(place(first)?, place(second)?, place(point)?)
        }
        PathCommand::Close => PathCommand::Close,
    })
}

/// The box of a chart shadow's picture for a cast outline of `bounds` blurred by the radius
/// `blur` inside the clip `clip`, as [`chart_items`] says, or `None` when it lies outside the
/// clip.
fn chart_picture_box(
    bounds: Edges<Length>,
    clip: Edges<Length>,
    blur: Length,
) -> Option<Edges<Length>> {
    let step = SHADOW_BOX_STEP.units();
    let grow = (blur.units().max(0) + step - 1) / step + SHADOW_BOX_ROOM;
    let room = CHART_SHADOW_CLIP_ROOM * step;
    let edge = |value: Length| div_round(value.units(), step) * step;
    let held = Edges {
        left: edge(bounds.left).max(clip.left.units() + room),
        top: edge(bounds.top).max(clip.top.units() + room),
        right: edge(bounds.right).min(clip.right.units() - room),
        bottom: edge(bounds.bottom).min(clip.bottom.units() - room),
    };
    if held.right <= held.left || held.bottom <= held.top {
        return None;
    }
    let out = grow * step;
    Some(Edges {
        left: Length::from_units(held.left - out),
        top: Length::from_units(held.top - out),
        right: Length::from_units(held.right + out),
        bottom: Length::from_units(held.bottom + out),
    })
}

/// The effect picture of a glow (`a:glow`) of radius `radius` in `color` around a shape whose
/// items are `items`, which goes before the shape's items: the shape's filled paths dilated by
/// half the radius and blurred by half the radius at zero offset.
pub(super) fn glow_items(radius: Length, color: ShadowColor, items: &[Item]) -> Option<Vec<Item>> {
    if radius <= Length::ZERO || color.opacity.share() <= 0 {
        return None;
    }
    let outlines: Vec<Filled> = outlined(items).into_iter().filter_map(filled).collect();
    if outlines.is_empty() {
        return None;
    }
    let half = radius.div_round(2);
    let zero_offset = ShadowOffset {
        across: Length::ZERO,
        down: Length::ZERO,
    };
    let frame = picture_box(bounds(&outlines)?, zero_offset, radius)?;
    let refs: Vec<(&[PathCommand], FillRule, Length)> = outlines
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    Some(vec![picture_item(
        &refs,
        None,
        frame,
        zero_offset,
        half,
        half,
        color,
    )?])
}

/// The effect picture ([`Scene::InnerShadow`]) of an inner shadow (`a:innerShdw`) of blur radius
/// `blur` and inward offset `offset` in `color`, clipped to the filled outlines of `items`.
pub(super) fn inner_shadow_item(
    blur: Length,
    offset: ShadowOffset,
    ShadowColor { rgb, opacity }: ShadowColor,
    items: &[Item],
) -> Option<Item> {
    if opacity.share() <= 0 {
        return None;
    }
    let filled_outlines: Vec<Filled> = outlined(items).into_iter().filter_map(filled).collect();
    if filled_outlines.is_empty() {
        return None;
    }
    let frame = bounds(&filled_outlines)?;
    let (width, height, inch_units) = inner_shadow_grid(frame, blur)?;
    let place = frame_placer(frame, (width, height));
    let refs: Vec<(&[PathCommand], FillRule, Length)> = filled_outlines
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    let outlines = build_outlines(&refs, inch_units, &place)?;
    let offset_px = Place {
        x: axis_pixel(offset.across, Length::ZERO, frame.width(), width)?,
        y: axis_pixel(offset.down, Length::ZERO, frame.height(), height)?,
    };
    let sigma = blur_sigma(blur, inch_units)?;
    let picture = Picture {
        width,
        height,
        scene: Scene::InnerShadow(EffectInnerShadow::new(
            outlines,
            offset_px,
            sigma,
            [rgb.r, rgb.g, rgb.b],
            Share::ratio(opacity.share(), DRAWING_WHOLE)?,
        )),
    };
    Some(effect_image_item(frame, &picture))
}

/// Computes bounded `(width, height, inch_units)` for an inner shadow over `frame` with `blur`
/// at [`SHADOW_PIXELS_PER_INCH`], scaling down only if the blur-padded grid exceeds
/// [`GRADIENT_MAX_SIDE`].
fn inner_shadow_grid(frame: Edges<Length>, blur: Length) -> Option<(u32, u32, i64)> {
    if frame.width() <= Length::ZERO || frame.height() <= Length::ZERO {
        return None;
    }
    let per_inch = i128::from(SHADOW_PIXELS_PER_INCH);
    let unit_inch = i128::from(Length::UNITS_PER_INCH);
    let raw_w = div_round_i128(i128::from(frame.width().units()) * per_inch, unit_inch).max(1);
    let raw_h = div_round_i128(i128::from(frame.height().units()) * per_inch, unit_inch).max(1);
    let raw_pad = div_round_i128(i128::from(blur.units().max(0)) * per_inch, unit_inch);
    let raw_span = (raw_w + 2 * raw_pad).max(raw_h + 2 * raw_pad);
    let parts = ((raw_span + GRADIENT_MAX_SIDE - 1) / GRADIENT_MAX_SIDE).max(1);
    let inch = unit_inch * parts;
    let width =
        u32::try_from(div_round_i128(i128::from(frame.width().units()) * per_inch, inch).max(1))
            .ok()?;
    let height =
        u32::try_from(div_round_i128(i128::from(frame.height().units()) * per_inch, inch).max(1))
            .ok()?;
    let inch_units = i64::try_from(inch).ok()?;
    Some((width, height, inch_units))
}

/// Renders a path or translucent shape gradient fill as an effect picture ([`Scene::Gradient`])
/// masked to `fill`'s closed path.
pub(super) fn effect_gradient_item(
    gradient: &ResolvedEffectGradient,
    fill: &PathItem,
) -> Option<Item> {
    let frame = bounds(&[(fill.commands.clone(), fill.fill_rule)])?;
    let (width, height) = gradient_picture_size(frame)?;
    let place = frame_placer(frame, (width, height));
    let outline = Outline {
        segments: segments(&fill.commands, &place)?,
        rule: match fill.fill_rule {
            FillRule::NonZero => ShadowRule::NonZero,
            FillRule::EvenOdd => ShadowRule::EvenOdd,
        },
        stroke: PixelLength::ZERO,
    };
    let kind = gradient_picture_kind(gradient.kind, frame, (width, height), &place)?;
    let stops = gradient
        .stops
        .iter()
        .map(|&(place, rgba)| EffectGradientStop { place, rgba })
        .collect();
    let picture = Picture {
        width,
        height,
        scene: Scene::Gradient(EffectGradient {
            outline,
            kind,
            stops,
        }),
    };
    Some(Item::Image(ImageItem {
        x: frame.left,
        y: frame.top,
        width: frame.width(),
        height: frame.height(),
        clip: None,
        turn: None,
        image: Image {
            format: ImageFormat::EffectPicture,
            data: picture.encode().into(),
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            inks: InkConversion::EmbeddedProfile,
        },
    }))
}

/// Computes bounded pixel dimensions `(width, height)` for a gradient picture covering `frame`.
fn gradient_picture_size(frame: Edges<Length>) -> Option<(u32, u32)> {
    if frame.width() <= Length::ZERO || frame.height() <= Length::ZERO {
        return None;
    }
    let per_inch = i128::from(SHADOW_PIXELS_PER_INCH);
    let unit_inch = i128::from(Length::UNITS_PER_INCH);
    let raw_w = div_round_i128(i128::from(frame.width().units()) * per_inch, unit_inch).max(1);
    let raw_h = div_round_i128(i128::from(frame.height().units()) * per_inch, unit_inch).max(1);
    let parts = ((raw_w.max(raw_h) + GRADIENT_MAX_SIDE - 1) / GRADIENT_MAX_SIDE).max(1);
    let inch = unit_inch * parts;
    let width =
        u32::try_from(div_round_i128(i128::from(frame.width().units()) * per_inch, inch).max(1))
            .ok()?;
    let height =
        u32::try_from(div_round_i128(i128::from(frame.height().units()) * per_inch, inch).max(1))
            .ok()?;
    Some((width, height))
}

/// Maps one page coordinate `coord` relative to `[origin, origin + span]` onto `count` pixels.
fn axis_pixel(coord: Length, origin: Length, span: Length, count: u32) -> Option<PixelLength> {
    let delta = coord.units().checked_sub(origin.units())?;
    PixelLength::ratio(delta.checked_mul(i64::from(count))?, span.units())
}

/// Returns a mapper from page points inside `frame` to effect-picture pixels on `(width, height)`.
fn frame_placer(
    frame: Edges<Length>,
    (width, height): (u32, u32),
) -> impl Fn(Point) -> Option<Place> {
    move |pt: Point| {
        Some(Place {
            x: axis_pixel(pt.x, frame.left, frame.width(), width)?,
            y: axis_pixel(pt.y, frame.top, frame.height(), height)?,
        })
    }
}

/// Maps a page-space [`ResolvedEffectGradientKind`] into effect-picture pixel coordinates.
fn gradient_picture_kind(
    kind: ResolvedEffectGradientKind,
    frame: Edges<Length>,
    (width, height): (u32, u32),
    place: &impl Fn(Point) -> Option<Place>,
) -> Option<EffectGradientKind> {
    Some(match kind {
        ResolvedEffectGradientKind::Linear { start, end } => EffectGradientKind::Linear {
            start: place(start)?,
            end: place(end)?,
        },
        ResolvedEffectGradientKind::Radial { center, rx, ry } => EffectGradientKind::Radial {
            center: place(center)?,
            rx: axis_pixel(rx, Length::ZERO, frame.width(), width)?,
            ry: axis_pixel(ry, Length::ZERO, frame.height(), height)?,
        },
        ResolvedEffectGradientKind::Rect { center, bounds } => {
            let [top_left, bottom_right] = [
                place(Point {
                    x: bounds.left,
                    y: bounds.top,
                })?,
                place(Point {
                    x: bounds.right,
                    y: bounds.bottom,
                })?,
            ];
            EffectGradientKind::Rect {
                center: place(center)?,
                left: top_left.x,
                top: top_left.y,
                right: bottom_right.x,
                bottom: bottom_right.y,
            }
        }
        ResolvedEffectGradientKind::Shape { center } => EffectGradientKind::Shape {
            center: place(center)?,
        },
    })
}

/// The effect picture of an outer shadow cast by a shape that also carries a glow of radius
/// `glow_radius`: dilated by half the glow radius and blurred by the quadrature sum of half the
/// glow radius and the shadow's blur radius.
pub(super) fn items_with_glow(
    blur: Length,
    offset: ShadowOffset,
    color: ShadowColor,
    glow_radius: Length,
    items: &[Item],
) -> Option<Vec<Item>> {
    if glow_radius <= Length::ZERO {
        return self::items(blur, offset, color, items);
    }
    let outlines: Vec<Filled> = outlined(items).into_iter().filter_map(filled).collect();
    if outlines.is_empty() {
        return None;
    }
    let half = glow_radius.div_round(2);
    let total_blur = combined_blur(half, blur);
    let grow = glow_radius.checked_add(blur.max(Length::ZERO))?;
    let frame = picture_box(bounds(&outlines)?, offset, grow)?;
    let refs: Vec<(&[PathCommand], FillRule, Length)> = outlines
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    Some(vec![picture_item(
        &refs, None, frame, offset, half, total_blur, color,
    )?])
}

/// Integer Euclidean norm `round(sqrt(first^2 + second^2))` for non-negative blur radii.
pub(super) fn combined_blur(first: Length, second: Length) -> Length {
    let a = i128::from(first.units().max(0));
    let b = i128::from(second.units().max(0));
    let sum = a * a + b * b;
    let root = sum.isqrt();
    let rounded = if sum > root * root + root {
        root + 1
    } else {
        root
    };
    Length::from_units(i64::try_from(rounded).unwrap_or(i64::MAX))
}

/// The placement of a raster picture's alpha mask on the page before a shadow's offset.
pub(super) struct MaskPlacement {
    /// Whether the picture is opaque inside its bounds or carries an encoded raster file.
    pub(super) source: MaskSource,
    /// The picture's own opacity (`a:alphaModFix`).
    pub(super) opacity: Opacity,
    /// The top-left, top-right, and bottom-left corners of the whole uncropped image after the
    /// picture's turn.
    pub(super) corners: [Point; 3],
    /// The picture's crop (`a:srcRect`) in thousandths of a percent.
    pub(super) crop: Edges<i64>,
}

/// The effect picture of an outer shadow cast by a raster picture's alpha mask (`mask`), whose
/// visible box on the page is `covered`, together with its optional border `line`, moved by
/// `offset`, blurred by `blur`, in `color`. Always produces an effect picture (even for sharp
/// opaque shadows).
pub(super) fn masked_picture(
    covered: Edges<Length>,
    line: Option<&Item>,
    mask: MaskPlacement,
    offset: ShadowOffset,
    blur: Length,
    color: ShadowColor,
) -> Option<Item> {
    masked_picture_effect(
        covered,
        line,
        mask,
        offset,
        (Length::ZERO, blur, blur),
        color,
    )
}

/// The effect picture of a glow (`a:glow`) of `radius` in `color` cast by a raster picture's
/// alpha mask (`mask`) together with its optional border `line`.
pub(super) fn masked_picture_glow(
    covered: Edges<Length>,
    line: Option<&Item>,
    mask: MaskPlacement,
    radius: Length,
    color: ShadowColor,
) -> Option<Item> {
    if radius <= Length::ZERO || color.opacity.share() <= 0 {
        return None;
    }
    let half = radius.div_round(2);
    masked_picture_effect(
        covered,
        line,
        mask,
        ShadowOffset {
            across: Length::ZERO,
            down: Length::ZERO,
        },
        (half, half, radius),
        color,
    )
}

/// The effect picture of an outer shadow cast by a raster picture that also carries a glow of
/// `glow_radius`.
pub(super) fn masked_picture_with_glow(
    covered: Edges<Length>,
    line: Option<&Item>,
    mask: MaskPlacement,
    offset: ShadowOffset,
    blur: Length,
    glow_radius: Length,
    color: ShadowColor,
) -> Option<Item> {
    if glow_radius <= Length::ZERO {
        return masked_picture(covered, line, mask, offset, blur, color);
    }
    let half = glow_radius.div_round(2);
    let total_blur = combined_blur(half, blur);
    let grow = glow_radius.checked_add(blur.max(Length::ZERO))?;
    masked_picture_effect(covered, line, mask, offset, (half, total_blur, grow), color)
}

fn masked_picture_effect(
    covered: Edges<Length>,
    line: Option<&Item>,
    mask: MaskPlacement,
    offset: ShadowOffset,
    (dilate, blur, grow): (Length, Length, Length),
    color: ShadowColor,
) -> Option<Item> {
    let line_outline = line.and_then(filled);
    let mut union = covered;
    if let Some(ref outline) = line_outline
        && let Some(line_bounds) = bounds(std::slice::from_ref(outline))
    {
        union = Edges {
            left: union.left.min(line_bounds.left),
            top: union.top.min(line_bounds.top),
            right: union.right.max(line_bounds.right),
            bottom: union.bottom.max(line_bounds.bottom),
        };
    }
    let frame = picture_box(union, offset, grow)?;
    let refs: Vec<(&[PathCommand], FillRule, Length)> = line_outline
        .iter()
        .map(|(commands, rule)| (commands.as_slice(), *rule, Length::ZERO))
        .collect();
    picture_item(&refs, Some(mask), frame, offset, dilate, blur, color)
}

/// The effect picture of a shadow cast by `commands` (filled by `fill_rule` and stroked along
/// the contours by `stroke_width`), moved by `offset`, blurred by `blur`, in `color`: its box is
/// the exact curve bounds of `commands` grown on each side by half `stroke_width`, rounded to
/// [`SHADOW_BOX_STEP`] and grown by `blur` rounded up to whole steps and [`SHADOW_BOX_ROOM`]
/// more, at [`SHADOW_PIXELS_PER_INCH`] over the least whole number that lets `blur` span at most
/// [`SHADOW_BLUR_PIXELS`]. `None` when `commands` has no points or a place leaves the range of a
/// length or picture.
pub(super) fn stroked_picture(
    commands: &[PathCommand],
    fill_rule: FillRule,
    stroke_width: Length,
    offset: ShadowOffset,
    blur: Length,
    color: ShadowColor,
) -> Option<Item> {
    stroked_effect_picture(
        commands,
        fill_rule,
        stroke_width,
        offset,
        (Length::ZERO, blur, blur),
        color,
    )
}

/// The effect picture of a dilated and blurred effect (text glow or shadow of glowing text)
/// cast by `commands` (filled by `fill_rule` and stroked by `stroke_width`), moved by `offset`,
/// dilated by `dilate`, blurred by `blur`, grown by `grow` around the stroked bounds, in `color`.
pub(super) fn stroked_effect_picture(
    commands: &[PathCommand],
    fill_rule: FillRule,
    stroke_width: Length,
    offset: ShadowOffset,
    (dilate, blur, grow): (Length, Length, Length),
    color: ShadowColor,
) -> Option<Item> {
    let ink = exact_bounds(commands)?;
    let half = stroke_width.max(Length::ZERO).div_toward_zero(2);
    let grown = Edges {
        left: ink.left - half,
        top: ink.top - half,
        right: ink.right + half,
        bottom: ink.bottom + half,
    };
    let frame = picture_box(grown, offset, grow)?;
    picture_item(
        &[(commands, fill_rule, stroke_width.max(Length::ZERO))],
        None,
        frame,
        offset,
        dilate,
        blur,
        color,
    )
}

/// Computes the snapped page frame of a reflection effect picture from its visible clipped bounds.
fn reflection_frame(
    commands: &[PathCommand],
    stroke_width: Length,
    (clip_y, fade_end_y): (Length, Length),
    end_opacity: Opacity,
    blur: Length,
) -> Option<Edges<Length>> {
    let ink = exact_bounds(commands)?;
    let half = stroke_width.max(Length::ZERO).div_toward_zero(2);
    let top = (ink.top - half).max(clip_y);
    let bottom = if end_opacity.share() <= 0 {
        (ink.bottom + half).min(fade_end_y)
    } else {
        ink.bottom + half
    };
    if top >= bottom {
        return None;
    }
    let visible = Edges {
        left: ink.left - half,
        top,
        right: ink.right + half,
        bottom,
    };
    let zero_offset = ShadowOffset {
        across: Length::ZERO,
        down: Length::ZERO,
    };
    picture_box(visible, zero_offset, blur)
}

/// The effect picture ([`Scene::Reflection`]) of mirrored glyph outlines `commands` (filled by
/// `fill_rule` and stroked along contours by `stroke_width`), clipped above `clip_y`, faded
/// linearly from `start_opacity` at `fade_start_y` to `end_opacity` at `fade_end_y`, blurred by
/// `blur`, in `color`.
pub(super) fn reflection_picture(
    commands: &[PathCommand],
    fill_rule: FillRule,
    stroke_width: Length,
    (clip_y, fade_start_y, fade_end_y): (Length, Length, Length),
    (start_opacity, end_opacity): (Opacity, Opacity),
    blur: Length,
    color: Rgb,
) -> Option<Item> {
    let frame = reflection_frame(
        commands,
        stroke_width,
        (clip_y, fade_end_y),
        end_opacity,
        blur,
    )?;
    let parts = blur_parts(blur);
    let size = (
        effect_pixels(frame.width(), parts)?,
        effect_pixels(frame.height(), parts)?,
    );
    let at_y = |y: Length| {
        let from_top = y.units() - frame.top.units();
        PixelLength::ratio(
            from_top.checked_mul(i64::from(size.1))?,
            frame.height().units(),
        )
    };
    let place = |point: Point| {
        let from_left = point.x.units() - frame.left.units();
        Some(Place {
            x: PixelLength::ratio(
                from_left.checked_mul(i64::from(size.0))?,
                frame.width().units(),
            )?,
            y: at_y(point.y)?,
        })
    };
    let inch_units = Length::UNITS_PER_INCH.checked_mul(i64::try_from(parts).ok()?)?;
    let outlines = build_outlines(
        &[(commands, fill_rule, stroke_width.max(Length::ZERO))],
        inch_units,
        &place,
    )?;
    let sigma = blur_sigma(blur, inch_units)?;
    let picture = Picture {
        width: size.0,
        height: size.1,
        scene: Scene::Reflection(EffectReflection {
            outlines,
            blur: sigma,
            clip_y: at_y(clip_y)?,
            fade_start_y: at_y(fade_start_y)?,
            fade_end_y: at_y(fade_end_y)?,
            start_opacity: Share::ratio(start_opacity.share(), DRAWING_WHOLE)?,
            end_opacity: Share::ratio(end_opacity.share(), DRAWING_WHOLE)?,
            color: [color.r, color.g, color.b],
        }),
    };
    Some(effect_image_item(frame, &picture))
}

/// Pixel count along one side of an effect picture at `SHADOW_PIXELS_PER_INCH / parts`, at least 1.
fn effect_pixels(side: Length, parts: i128) -> Option<u32> {
    let per_inch = i128::from(SHADOW_PIXELS_PER_INCH);
    let inch = i128::from(Length::UNITS_PER_INCH) * parts;
    let count = div_round_i128(i128::from(side.units()) * per_inch, inch).max(1);
    u32::try_from(count).ok()
}

/// Gaussian blur standard deviation in effect-picture pixels (`blur * SHADOW_BLUR_SPREAD`).
fn blur_sigma(blur: Length, inch_units: i64) -> Option<PixelLength> {
    let (spread, over) = SHADOW_BLUR_SPREAD;
    PixelLength::ratio(
        blur.units()
            .checked_mul(SHADOW_PIXELS_PER_INCH)?
            .checked_mul(spread)?,
        inch_units.checked_mul(over)?,
    )
}

/// Wraps an encoded effect [`Picture`] in an [`Item::Image`] spanning `frame`.
fn effect_image_item(frame: Edges<Length>, picture: &Picture) -> Item {
    Item::Image(ImageItem {
        x: frame.left,
        y: frame.top,
        width: frame.width(),
        height: frame.height(),
        clip: None,
        turn: None,
        image: Image {
            format: ImageFormat::EffectPicture,
            data: picture.encode().into(),
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            inks: InkConversion::EmbeddedProfile,
        },
    })
}

/// Inputs to [`soft_edge_picture`]: source raster bytes, picture frame, crop, optional outside
/// border `(color, width)`, color effects, opacity, turn, and soft-edge radius.
pub(super) struct SoftEdgePlacement<'a> {
    pub(super) format: MaskFormat,
    pub(super) data: &'a [u8],
    pub(super) shown: Edges<Length>,
    pub(super) crop: Edges<i64>,
    pub(super) border: Option<(Rgb, Length)>,
    pub(super) clip: Option<(Vec<PathCommand>, FillRule)>,
    pub(super) opacity: Opacity,
    pub(super) color: ImageColor,
    pub(super) turn: Option<Turn>,
    pub(super) radius: Length,
}

/// Converts `(w_len, h_len)` into `200 ppi` pixel dimensions when within [`f_office_paint::MAX_DECODED_BYTES`].
fn soft_edge_pixels(w_len: Length, h_len: Length) -> Option<(u32, u32)> {
    if w_len <= Length::ZERO || h_len <= Length::ZERO {
        return None;
    }
    let ppi = i128::from(SHADOW_PIXELS_PER_INCH);
    let inch = i128::from(Length::UNITS_PER_INCH);
    let ceil_px = |side: Length| {
        let count = ((i128::from(side.units()) * ppi + inch - 1) / inch).max(1);
        u32::try_from(count).ok()
    };
    let (w_px, h_px) = (ceil_px(w_len)?, ceil_px(h_len)?);
    let bytes_per_pixel = u64::from(u32::BITS / u8::BITS);
    let bytes = u64::from(w_px)
        .checked_mul(u64::from(h_px))?
        .checked_mul(bytes_per_pixel)?;
    (bytes <= f_office_paint::MAX_DECODED_BYTES).then_some((w_px, h_px))
}

/// Pixel dimensions `(w_px, h_px)` and centered page box for a soft-edged picture expanded by `bw`
/// on each side at [`SHADOW_PIXELS_PER_INCH`].
fn soft_edge_frame(shown: Edges<Length>, bw: Length) -> Option<((u32, u32), Edges<Length>)> {
    let expanded = Edges {
        left: shown.left.checked_sub(bw)?,
        top: shown.top.checked_sub(bw)?,
        right: shown.right.checked_add(bw)?,
        bottom: shown.bottom.checked_add(bw)?,
    };
    let (w_len, h_len) = (expanded.width(), expanded.height());
    let (w_px, h_px) = soft_edge_pixels(w_len, h_len)?;
    let ppi = i128::from(SHADOW_PIXELS_PER_INCH);
    let inch = i128::from(Length::UNITS_PER_INCH);
    let px_to_len = |px: u32| {
        let units = div_round_i128(i128::from(px) * inch, ppi);
        i64::try_from(units).ok().map(Length::from_units)
    };
    let (draw_w, draw_h) = (px_to_len(w_px)?, px_to_len(h_px)?);
    let draw_left = expanded.left.checked_sub((draw_w - w_len).div_round(2))?;
    let draw_top = expanded.top.checked_sub((draw_h - h_len).div_round(2))?;
    let placed = Edges::placed(draw_left, draw_top, draw_w, draw_h)?;
    Some(((w_px, h_px), placed))
}

/// Validates and converts `crop` to signed 32-bit shares when a positive visible slice remains.
fn soft_edge_crop(crop: Edges<i64>) -> Option<[i32; 4]> {
    if DRAWING_WHOLE - crop.left - crop.right <= 0 || DRAWING_WHOLE - crop.top - crop.bottom <= 0 {
        return None;
    }
    Some([
        i32::try_from(crop.left).ok()?,
        i32::try_from(crop.top).ok()?,
        i32::try_from(crop.right).ok()?,
        i32::try_from(crop.bottom).ok()?,
    ])
}

/// Computes `(erode, blur)` pixel lengths for a soft edge of `radius` at [`SHADOW_PIXELS_PER_INCH`].
fn soft_edge_radii(radius: Length) -> Option<(PixelLength, PixelLength)> {
    let ppi = i128::from(SHADOW_PIXELS_PER_INCH);
    let inch = i128::from(Length::UNITS_PER_INCH);
    let parts = blur_parts(radius);
    let erode_whole = (i128::from(radius.units()) * ppi / (inch * parts)) * parts;
    let erode = PixelLength::ratio(i64::try_from(erode_whole).ok()?, 1)?;
    let (spread, over) = SHADOW_BLUR_SPREAD;
    let blur = PixelLength::ratio(
        radius
            .units()
            .checked_mul(SHADOW_PIXELS_PER_INCH)?
            .checked_mul(spread)?,
        Length::UNITS_PER_INCH.checked_mul(over)?,
    )?;
    Some((erode, blur))
}

/// One effect picture ([`Scene::SoftEdge`]) for a raster picture with `a:softEdge`, sampled at
/// [`SHADOW_PIXELS_PER_INCH`] over the picture's shown box expanded by any solid outside border.
pub(super) fn soft_edge_picture(spec: SoftEdgePlacement<'_>) -> Option<Item> {
    if spec.radius <= Length::ZERO {
        return None;
    }
    let crop = soft_edge_crop(spec.crop)?;
    let bw = spec
        .border
        .map_or(Length::ZERO, |(_, w)| w.max(Length::ZERO));
    let ((w_px, h_px), placed) = soft_edge_frame(spec.shown, bw)?;
    let (erode, blur) = soft_edge_radii(spec.radius)?;
    let border = match spec.border {
        Some((rgb, _)) => Some(SoftEdgeBorder {
            width: PixelLength::ratio(
                bw.units().checked_mul(SHADOW_PIXELS_PER_INCH)?,
                Length::UNITS_PER_INCH,
            )?,
            color: [rgb.r, rgb.g, rgb.b],
        }),
        None => None,
    };
    let clip = match spec.clip {
        Some((commands, rule)) => Some(soft_edge_clip(&commands, rule, placed, (w_px, h_px))?),
        None => None,
    };
    let picture = Picture {
        width: w_px,
        height: h_px,
        scene: Scene::SoftEdge(SoftEdge {
            format: spec.format,
            data: spec.data.to_vec(),
            crop,
            border,
            clip,
            erode,
            blur,
        }),
    };
    Some(Item::Image(ImageItem {
        x: placed.left,
        y: placed.top,
        width: placed.width(),
        height: placed.height(),
        clip: None,
        turn: spec.turn,
        image: Image {
            format: ImageFormat::EffectPicture,
            data: picture.encode().into(),
            opacity: spec.opacity,
            color: spec.color,
            inks: InkConversion::EmbeddedProfile,
        },
    }))
}

/// Converts a page-space clip path into an effect-picture [`Outline`] over `placed` of `size` px.
fn soft_edge_clip(
    commands: &[PathCommand],
    rule: FillRule,
    placed: Edges<Length>,
    (w_px, h_px): (u32, u32),
) -> Option<Outline> {
    let place = |point: Point| {
        let at = |value: Length, first: Length, side: Length, count: u32| {
            PixelLength::ratio(
                (value.units() - first.units()).checked_mul(i64::from(count))?,
                side.units(),
            )
        };
        Some(Place {
            x: at(point.x, placed.left, placed.width(), w_px)?,
            y: at(point.y, placed.top, placed.height(), h_px)?,
        })
    };
    Some(Outline {
        segments: segments(commands, &place)?,
        rule: match rule {
            FillRule::NonZero => ShadowRule::NonZero,
            FillRule::EvenOdd => ShadowRule::EvenOdd,
        },
        stroke: PixelLength::ZERO,
    })
}

/// Inputs to [`picture_reflection_item`]: source raster bytes, picture frame, crop, optional
/// outside border `(color, width)`, clip outline, color effects, opacity, turn, and reflection.
pub(super) struct PictureReflectionPlacement<'a> {
    pub(super) format: MaskFormat,
    pub(super) data: &'a [u8],
    pub(super) shown: Edges<Length>,
    pub(super) crop: Edges<i64>,
    pub(super) border: Option<(Rgb, Length)>,
    pub(super) clip: Option<(Vec<PathCommand>, FillRule)>,
    pub(super) opacity: Opacity,
    pub(super) color: ImageColor,
    pub(super) turn: Option<Turn>,
    pub(super) reflection: DrawingMlReflection,
}

struct SurfaceReflectionFrame {
    refl_box: Edges<Length>,
    padded: Edges<Length>,
    size: (u32, u32),
    inch_units: i64,
}

/// Computes the reflected content box, blur-padded frame, pixel size, and inch scale for a
/// downward reflection of an object whose outer box is `outer`.
fn surface_reflection_frame(
    outer: Edges<Length>,
    reflection: DrawingMlReflection,
) -> Option<SurfaceReflectionFrame> {
    let (w, h) = (outer.width(), outer.height());
    if w <= Length::ZERO || h <= Length::ZERO {
        return None;
    }
    let refl_top = outer.bottom.checked_add(reflection.distance)?;
    let refl_box = Edges::placed(outer.left, refl_top, w, h)?;
    let pad = reflection.blur.max(Length::ZERO);
    let padded = Edges {
        left: refl_box.left.checked_sub(pad)?,
        top: refl_box.top.checked_sub(pad)?,
        right: refl_box.right.checked_add(pad)?,
        bottom: refl_box.bottom.checked_add(pad)?,
    };
    let parts = blur_parts(pad);
    let (w_px, h_px) = (
        effect_pixels(padded.width(), parts)?,
        effect_pixels(padded.height(), parts)?,
    );
    let bytes_per_pixel = u64::from(u32::BITS / u8::BITS);
    let bytes = u64::from(w_px)
        .checked_mul(u64::from(h_px))?
        .checked_mul(bytes_per_pixel)?;
    if bytes > f_office_paint::MAX_DECODED_BYTES {
        return None;
    }
    let inch_units = Length::UNITS_PER_INCH.checked_mul(i64::try_from(parts).ok()?)?;
    Some(SurfaceReflectionFrame {
        refl_box,
        padded,
        size: (w_px, h_px),
        inch_units,
    })
}

/// Computes `(fade_start_y, fade_end_y, start_opacity, end_opacity)` in effect-picture pixels.
fn surface_reflection_fade(
    frame: &SurfaceReflectionFrame,
    reflection: DrawingMlReflection,
) -> Option<(PixelLength, PixelLength, Share, Share)> {
    let h = frame.refl_box.height();
    let fade_y = |pos: i64| {
        let units = i64::try_from(div_round_i128(
            i128::from(h.units()) * i128::from(pos),
            i128::from(DRAWING_WHOLE),
        ))
        .ok()?;
        let y = frame.refl_box.top.checked_add(Length::from_units(units))?;
        axis_pixel(y, frame.padded.top, frame.padded.height(), frame.size.1)
    };
    Some((
        fade_y(reflection.start_pos)?,
        fade_y(reflection.end_pos)?,
        Share::ratio(reflection.start_alpha, DRAWING_WHOLE)?,
        Share::ratio(reflection.end_alpha, DRAWING_WHOLE)?,
    ))
}

/// Mirrors `command` vertically across the reflection axis so `outer_bottom` maps to `refl_top`.
fn mirror_command_y(command: PathCommand, axis_sum: Length) -> Option<PathCommand> {
    let flip = |p: Point| {
        Some(Point {
            x: p.x,
            y: axis_sum.checked_sub(p.y)?,
        })
    };
    Some(match command {
        PathCommand::MoveTo(p) => PathCommand::MoveTo(flip(p)?),
        PathCommand::LineTo(p) => PathCommand::LineTo(flip(p)?),
        PathCommand::QuadTo(c, p) => PathCommand::QuadTo(flip(c)?, flip(p)?),
        PathCommand::CubicTo(a, b, p) => PathCommand::CubicTo(flip(a)?, flip(b)?, flip(p)?),
        PathCommand::Close => PathCommand::Close,
    })
}

/// Builds the mirrored clip [`Outline`] of a shaped picture inside `frame`.
fn mirrored_picture_clip(
    clip: (Vec<PathCommand>, FillRule),
    outer_bottom: Length,
    frame: &SurfaceReflectionFrame,
) -> Option<Outline> {
    let axis_sum = frame.refl_box.top.checked_add(outer_bottom)?;
    let mirrored: Vec<PathCommand> = clip
        .0
        .into_iter()
        .map(|command| mirror_command_y(command, axis_sum))
        .collect::<Option<_>>()?;
    soft_edge_clip(&mirrored, clip.1, frame.padded, frame.size)
}

/// Builds the [`ReflectionContent::Picture`] payload for `spec` inside `frame`.
fn picture_reflection_content(
    spec: &PictureReflectionPlacement<'_>,
    outer_bottom: Length,
    bw: Length,
    frame: &SurfaceReflectionFrame,
    clip: Option<(Vec<PathCommand>, FillRule)>,
) -> Option<ReflectionContent> {
    let crop = soft_edge_crop(spec.crop)?;
    let border = match spec.border {
        Some((rgb, _)) => Some(SoftEdgeBorder {
            width: to_pixel_length(bw, frame.inch_units)?,
            color: [rgb.r, rgb.g, rgb.b],
        }),
        None => None,
    };
    let clip = match clip {
        Some(shape) => Some(mirrored_picture_clip(shape, outer_bottom, frame)?),
        None => None,
    };
    let (w_px, h_px) = frame.size;
    let (refl_box, padded) = (frame.refl_box, frame.padded);
    Some(ReflectionContent::Picture {
        format: spec.format,
        data: spec.data.to_vec(),
        crop,
        border,
        clip,
        pad_x: axis_pixel(refl_box.left, padded.left, padded.width(), w_px)?,
        pad_y: axis_pixel(refl_box.top, padded.top, padded.height(), h_px)?,
        content_width: axis_pixel(refl_box.right, refl_box.left, padded.width(), w_px)?,
        content_height: axis_pixel(refl_box.bottom, refl_box.top, padded.height(), h_px)?,
    })
}

/// One effect picture ([`Scene::SurfaceReflection`]) for an upright raster picture with
/// `a:reflection`, placed below the picture's outer bottom edge.
pub(super) fn picture_reflection_item(mut spec: PictureReflectionPlacement<'_>) -> Option<Item> {
    if spec.turn.is_some() {
        return None;
    }
    let bw = spec
        .border
        .map_or(Length::ZERO, |(_, w)| w.max(Length::ZERO));
    let outer = Edges {
        left: spec.shown.left.checked_sub(bw)?,
        top: spec.shown.top.checked_sub(bw)?,
        right: spec.shown.right.checked_add(bw)?,
        bottom: spec.shown.bottom.checked_add(bw)?,
    };
    let frame = surface_reflection_frame(outer, spec.reflection)?;
    let (fade_start_y, fade_end_y, start_opacity, end_opacity) =
        surface_reflection_fade(&frame, spec.reflection)?;
    let clip = spec.clip.take();
    let content = picture_reflection_content(&spec, outer.bottom, bw, &frame, clip)?;
    let picture = Picture {
        width: frame.size.0,
        height: frame.size.1,
        scene: Scene::SurfaceReflection(SurfaceReflection {
            content,
            blur: blur_sigma(spec.reflection.blur, frame.inch_units)?,
            fade_start_y,
            fade_end_y,
            start_opacity,
            end_opacity,
        }),
    };
    Some(Item::Image(ImageItem {
        x: frame.padded.left,
        y: frame.padded.top,
        width: frame.padded.width(),
        height: frame.padded.height(),
        clip: None,
        turn: None,
        image: Image {
            format: ImageFormat::EffectPicture,
            data: picture.encode().into(),
            opacity: spec.opacity,
            color: spec.color,
            inks: InkConversion::EmbeddedProfile,
        },
    }))
}

/// Converts a solid-colored shape item (`Path` or `Rect`) into its outline and RGB color.
fn colored_filled(item: &Item) -> Option<(Filled, Rgb)> {
    match item {
        Item::Path(path) => Some(((path.commands.clone(), path.fill_rule), path.color)),
        Item::Rect(rect) => Some((filled(item)?, rect.color)),
        Item::Gradient(_) | Item::Tiling(_) | Item::Glyphs(_) | Item::Image(_) | Item::Group(_) => {
            None
        }
    }
}

/// One effect picture ([`Scene::SurfaceReflection`]) for a solid-colored shape with
/// `a:reflection`, placed below the shape's outer bottom edge.
pub(super) fn shape_reflection_item(
    reflection: DrawingMlReflection,
    items: &[Item],
) -> Option<Item> {
    if items.is_empty() {
        return None;
    }
    let colored: Vec<(Filled, Rgb)> = items
        .iter()
        .map(colored_filled)
        .collect::<Option<Vec<_>>>()?;
    let outlines: Vec<Filled> = colored.iter().map(|(f, _)| f.clone()).collect();
    let outer = bounds(&outlines)?;
    let frame = surface_reflection_frame(outer, reflection)?;
    let (fade_start_y, fade_end_y, start_opacity, end_opacity) =
        surface_reflection_fade(&frame, reflection)?;
    let axis_sum = frame.refl_box.top.checked_add(outer.bottom)?;
    let (w_px, h_px) = frame.size;
    let place = |pt: Point| {
        Some(Place {
            x: axis_pixel(pt.x, frame.padded.left, frame.padded.width(), w_px)?,
            y: axis_pixel(pt.y, frame.padded.top, frame.padded.height(), h_px)?,
        })
    };
    let mut layers = Vec::with_capacity(colored.len());
    for ((commands, rule), color) in colored {
        let mirrored: Vec<PathCommand> = commands
            .into_iter()
            .map(|c| mirror_command_y(c, axis_sum))
            .collect::<Option<_>>()?;
        layers.push(ColoredLayer {
            outline: Outline {
                segments: segments(&mirrored, &place)?,
                rule: match rule {
                    FillRule::NonZero => ShadowRule::NonZero,
                    FillRule::EvenOdd => ShadowRule::EvenOdd,
                },
                stroke: PixelLength::ZERO,
            },
            color: [color.r, color.g, color.b],
            opacity: Share::ratio(DRAWING_WHOLE, DRAWING_WHOLE)?,
        });
    }
    let picture = Picture {
        width: w_px,
        height: h_px,
        scene: Scene::SurfaceReflection(SurfaceReflection {
            content: ReflectionContent::Layers(layers),
            blur: blur_sigma(reflection.blur, frame.inch_units)?,
            fade_start_y,
            fade_end_y,
            start_opacity,
            end_opacity,
        }),
    };
    Some(effect_image_item(frame.padded, &picture))
}

/// One effect picture ([`Scene::Shadow`]) of `outlines` (each with its fill rule and stroke
/// width) and an optional raster picture `mask`, placed inside `frame`, moved by `offset`,
/// blurred by `blur`, in `color`.
fn picture_item(
    outlines: &[(&[PathCommand], FillRule, Length)],
    mask: Option<MaskPlacement>,
    frame: Edges<Length>,
    offset: ShadowOffset,
    dilate: Length,
    blur: Length,
    color: ShadowColor,
) -> Option<Item> {
    let moved = |point: Point| {
        Some(Point {
            x: point.x + offset.across,
            y: point.y + offset.down,
        })
    };
    let picture = shadow_picture(outlines, mask, frame, &moved, (dilate, blur), color)?;
    Some(effect_image_item(frame, &picture))
}

/// The effect picture of a shadow whose box on the page is `frame`: the outlines `outlines`
/// and the mask `mask`, each point carried to its place on the page by `cast`, dilated by
/// `dilate` and blurred by the radius `blur`, in `color`; its pixels are the box's at
/// [`SHADOW_PIXELS_PER_INCH`] over the least whole number that lets the larger of the two span
/// at most [`SHADOW_BLUR_PIXELS`], rounded. `None` when a place leaves the range of a length or
/// of a picture.
fn shadow_picture(
    outlines: &[(&[PathCommand], FillRule, Length)],
    mask: Option<MaskPlacement>,
    frame: Edges<Length>,
    cast: &impl Fn(Point) -> Option<Point>,
    (dilate, blur): (Length, Length),
    ShadowColor { rgb, opacity }: ShadowColor,
) -> Option<Picture> {
    let parts = blur_parts(blur.max(dilate));
    let size = (
        effect_pixels(frame.width(), parts)?,
        effect_pixels(frame.height(), parts)?,
    );
    let place = |point: Point| {
        let point = cast(point)?;
        let at = |value: Length, first: Length, side: Length, count: u32| {
            let from_first = value.units() - first.units();
            PixelLength::ratio(from_first.checked_mul(i64::from(count))?, side.units())
        };
        Some(Place {
            x: at(point.x, frame.left, frame.width(), size.0)?,
            y: at(point.y, frame.top, frame.height(), size.1)?,
        })
    };
    let inch_units = Length::UNITS_PER_INCH.checked_mul(i64::try_from(parts).ok()?)?;
    let outlines = build_outlines(outlines, inch_units, &place)?;
    let sigma = blur_sigma(blur, inch_units)?;
    let dilate_px = to_pixel_length(dilate, inch_units)?;
    let mask = match mask {
        Some(mask) => Some(place_mask(mask, &place)?),
        None => None,
    };
    Some(Picture {
        width: size.0,
        height: size.1,
        scene: Scene::Shadow(Shadow {
            outlines,
            mask,
            blur: sigma,
            dilate: dilate_px,
            color: [rgb.r, rgb.g, rgb.b],
            opacity: Share::ratio(opacity.share(), DRAWING_WHOLE)?,
        }),
    })
}

/// Converts a positive page length to effect-picture pixels at `SHADOW_PIXELS_PER_INCH / parts`.
fn to_pixel_length(length: Length, inch_units: i64) -> Option<PixelLength> {
    if length <= Length::ZERO {
        return Some(PixelLength::ZERO);
    }
    PixelLength::ratio(
        length.units().checked_mul(SHADOW_PIXELS_PER_INCH)?,
        inch_units,
    )
}

/// Converts page-space outlines and stroke widths to effect-picture [`Outline`] values.
fn build_outlines(
    outlines: &[(&[PathCommand], FillRule, Length)],
    inch_units: i64,
    place: &impl Fn(Point) -> Option<Place>,
) -> Option<Vec<Outline>> {
    outlines
        .iter()
        .map(|&(commands, rule, stroke_width)| {
            let stroke = to_pixel_length(stroke_width, inch_units)?;
            Some(Outline {
                segments: segments(commands, place)?,
                rule: match rule {
                    FillRule::NonZero => ShadowRule::NonZero,
                    FillRule::EvenOdd => ShadowRule::EvenOdd,
                },
                stroke,
            })
        })
        .collect()
}

/// Converts a page-space [`MaskPlacement`] into shadow-picture pixel coordinates via `place`.
fn place_mask(mask: MaskPlacement, place: &impl Fn(Point) -> Option<Place>) -> Option<PictureMask> {
    let [origin, across, down] = mask.corners;
    let crop_min = |share: i64| Share::ratio(share.clamp(0, DRAWING_WHOLE), DRAWING_WHOLE);
    let crop_max = |share: i64| {
        Share::ratio(
            (DRAWING_WHOLE - share).clamp(0, DRAWING_WHOLE),
            DRAWING_WHOLE,
        )
    };
    Some(PictureMask {
        source: mask.source,
        opacity: Share::ratio(mask.opacity.share(), DRAWING_WHOLE)?,
        origin: place(origin)?,
        across: place(across)?,
        down: place(down)?,
        clip: [
            crop_min(mask.crop.left)?,
            crop_min(mask.crop.top)?,
            crop_max(mask.crop.right)?,
            crop_max(mask.crop.bottom)?,
        ],
    })
}

/// The items of `items` whose outlines a shadow, a glow or an inner shadow casts, with the items
/// of each layer of a translucent paint (a group of the page's items without a clip) in the
/// layer's place: such a paint casts the outlines of its items as an opaque one does.
fn outlined(items: &[Item]) -> Vec<&Item> {
    let mut found = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Item::Group(group) if group.clip.is_none() && group.places == GroupPlaces::Page => {
                found.extend(outlined(&group.items));
            }
            item => found.push(item),
        }
    }
    found
}

/// The filled outline of a shape's item: a path's, a gradient's, a tiling's or a rectangle's;
/// `None` for another item.
fn filled(item: &Item) -> Option<Filled> {
    match item {
        Item::Path(path) => Some((path.commands.clone(), path.fill_rule)),
        Item::Gradient(gradient) => Some((gradient.commands.clone(), gradient.fill_rule)),
        Item::Tiling(tiling) => Some((tiling.commands.clone(), tiling.fill_rule)),
        Item::Rect(Rect {
            x,
            y,
            width,
            height,
            ..
        }) => {
            let corner = |dx: Length, dy: Length| Point {
                x: *x + dx,
                y: *y + dy,
            };
            let zero = Length::ZERO;
            Some((
                vec![
                    PathCommand::MoveTo(corner(zero, zero)),
                    PathCommand::LineTo(corner(*width, zero)),
                    PathCommand::LineTo(corner(*width, *height)),
                    PathCommand::LineTo(corner(zero, *height)),
                    PathCommand::Close,
                ],
                FillRule::NonZero,
            ))
        }
        Item::Glyphs(_) | Item::Image(_) | Item::Group(_) => None,
    }
}

/// `command` moved by `offset`.
fn moved(command: PathCommand, offset: ShadowOffset) -> PathCommand {
    let to = |point: Point| Point {
        x: point.x + offset.across,
        y: point.y + offset.down,
    };
    match command {
        PathCommand::MoveTo(point) => PathCommand::MoveTo(to(point)),
        PathCommand::LineTo(point) => PathCommand::LineTo(to(point)),
        PathCommand::QuadTo(control, point) => PathCommand::QuadTo(to(control), to(point)),
        PathCommand::CubicTo(first, second, point) => {
            PathCommand::CubicTo(to(first), to(second), to(point))
        }
        PathCommand::Close => PathCommand::Close,
    }
}

/// The points of a command, its control points with its end.
fn points(command: &PathCommand) -> Vec<Point> {
    match *command {
        PathCommand::MoveTo(point) | PathCommand::LineTo(point) => vec![point],
        PathCommand::QuadTo(control, point) => vec![control, point],
        PathCommand::CubicTo(first, second, point) => vec![first, second, point],
        PathCommand::Close => Vec::new(),
    }
}

/// The bounds of the points of `outlines`, their control points among them, or `None` when
/// they have none.
fn bounds(outlines: &[Filled]) -> Option<Edges<Length>> {
    let mut all = outlines
        .iter()
        .flat_map(|(commands, _)| commands.iter().flat_map(points));
    let first = all.next()?;
    Some(all.fold(
        Edges {
            left: first.x,
            top: first.y,
            right: first.x,
            bottom: first.y,
        },
        |edges, point| Edges {
            left: edges.left.min(point.x),
            top: edges.top.min(point.y),
            right: edges.right.max(point.x),
            bottom: edges.bottom.max(point.y),
        },
    ))
}

/// The bounds of `commands`, taking the turning points of quadratic curves rather than their
/// control points, or `None` when `commands` has no points.
fn exact_bounds(commands: &[PathCommand]) -> Option<Edges<Length>> {
    bounds_of(commands, Curves::ControlPoints)
}

/// What the bounds of a path take of a cubic curve.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Curves {
    /// Its control points.
    ControlPoints,
    /// The points where it turns between its ends, as of a quadratic curve.
    Turns,
}

/// The bounds of `commands`, taking the turning points of quadratic curves rather than their
/// control points and of cubic curves as `cubics` says, or `None` when `commands` has no
/// points.
fn bounds_of(commands: &[PathCommand], cubics: Curves) -> Option<Edges<Length>> {
    let mut bounds = None::<Edges<Length>>;
    let mut at = None;
    for command in commands {
        for (x, y) in command_points(*command, at, cubics) {
            bounds = Some(bounds.map_or(
                Edges {
                    left: x,
                    top: y,
                    right: x,
                    bottom: y,
                },
                |edges| Edges {
                    left: edges.left.min(x),
                    top: edges.top.min(y),
                    right: edges.right.max(x),
                    bottom: edges.bottom.max(y),
                },
            ));
        }
        at = command_end(*command).or(at);
    }
    bounds
}

/// The point at which `command` ends, or `None` for a close, which leaves the pen where it is.
const fn command_end(command: PathCommand) -> Option<Point> {
    match command {
        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => Some(p),
        PathCommand::QuadTo(_, end) | PathCommand::CubicTo(_, _, end) => Some(end),
        PathCommand::Close => None,
    }
}

/// The points of `command` that its bounds hold, from the pen at `at`: its end, and the turning
/// points of a quadratic curve, and of a cubic curve the turning points or the control points
/// as `cubics` says.
fn command_points(
    command: PathCommand,
    at: Option<Point>,
    cubics: Curves,
) -> Vec<(Length, Length)> {
    let (mut points, end) = match command {
        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => (Vec::new(), p),
        PathCommand::QuadTo(control, end) => (
            at.map_or_else(Vec::new, |start| quadratic_turns(start, control, end)),
            end,
        ),
        PathCommand::CubicTo(first, second, end) => (
            at.filter(|_| cubics == Curves::Turns).map_or_else(
                || vec![(first.x, first.y), (second.x, second.y)],
                |start| cubic_turn_points([start, first, second, end]),
            ),
            end,
        ),
        PathCommand::Close => return Vec::new(),
    };
    points.push((end.x, end.y));
    points
}

/// The points at which the quadratic curve from `start` through `control` to `end` turns across
/// and down, each paired with the end's other coordinate, as the bounds take them.
fn quadratic_turns(start: Point, control: Point, end: Point) -> Vec<(Length, Length)> {
    let across = curve_extreme([start.x, control.x, end.x].map(Length::units))
        .map(|x| (Length::from_units(x), end.y));
    let down = curve_extreme([start.y, control.y, end.y].map(Length::units))
        .map(|y| (end.x, Length::from_units(y)));
    across.into_iter().chain(down).collect()
}

/// The value at the turning point of the quadratic curve through `[p0, p1, p2]` along one axis,
/// to the nearest half-EMU, where that point lies strictly between the ends; `None` where the
/// curve turns at no point between them.
fn curve_extreme([p0, p1, p2]: [i64; 3]) -> Option<i64> {
    let (p0, p1, p2) = (i128::from(p0), i128::from(p1), i128::from(p2));
    let bend = p0 - 2 * p1 + p2;
    let lead = p0 - p1;
    // The curve turns at t = lead / bend, which lies strictly between 0 and 1.
    let inside = (bend > 0 && 0 < lead && lead < bend) || (bend < 0 && bend < lead && lead < 0);
    if !inside {
        return None;
    }
    // There it reaches (p0 p2 - p1^2) / bend, rounded with a positive divisor.
    let (reach, bend) = if bend < 0 {
        (p1 * p1 - p0 * p2, -bend)
    } else {
        (p0 * p2 - p1 * p1, bend)
    };
    i64::try_from(f_office_units::div_round_i128(reach, bend)).ok()
}

/// The points at which the cubic curve of `points` turns across and down, each paired with the
/// end's other coordinate, as the bounds take them; the control points' coordinates where the
/// arithmetic of a turn leaves its range.
fn cubic_turn_points(points: [Point; 4]) -> Vec<(Length, Length)> {
    let [_, first, second, end] = points;
    let turns = |coordinate: fn(Point) -> Length| {
        stroke::cubic_turns(points.map(|point| coordinate(point).units())).map_or_else(
            || vec![coordinate(first), coordinate(second)],
            |turns| turns.into_iter().map(Length::from_units).collect(),
        )
    };
    let across = turns(|p| p.x).into_iter().map(|x| (x, end.y));
    let down = turns(|p| p.y).into_iter().map(|y| (end.x, y));
    across.chain(down).collect()
}

/// The box of a shadow's picture for an outline of `bounds`, moved by `offset`, blurred by the
/// radius `blur`, as [`items`] says. `None` when the box has no width or height.
fn picture_box(bounds: Edges<Length>, offset: ShadowOffset, blur: Length) -> Option<Edges<Length>> {
    let step = SHADOW_BOX_STEP.units();
    let grow = (blur.units().max(0) + step - 1) / step + SHADOW_BOX_ROOM;
    let edge = |value: Length, moved: Length, out: i64| {
        Length::from_units((div_round(value.units() + moved.units(), step) + out) * step)
    };
    let frame = Edges {
        left: edge(bounds.left, offset.across, -grow),
        top: edge(bounds.top, offset.down, -grow),
        right: edge(bounds.right, offset.across, grow),
        bottom: edge(bounds.bottom, offset.down, grow),
    };
    (frame.width() > Length::ZERO && frame.height() > Length::ZERO).then_some(frame)
}

/// The least whole number of parts of [`SHADOW_PIXELS_PER_INCH`] that lets the blur radius
/// `blur` span at most [`SHADOW_BLUR_PIXELS`] pixels, at least 1.
fn blur_parts(blur: Length) -> i128 {
    let span = i128::from(SHADOW_BLUR_PIXELS) * i128::from(Length::UNITS_PER_INCH);
    let reach = i128::from(blur.units().max(0)) * i128::from(SHADOW_PIXELS_PER_INCH);
    ((reach + span - 1) / span).max(1)
}

/// The pieces of the outline of `commands` at the places that `place` gives. `None` when a
/// place does not fit.
fn segments(
    commands: &[PathCommand],
    place: &impl Fn(Point) -> Option<Place>,
) -> Option<Vec<Segment>> {
    commands
        .iter()
        .map(|command| {
            Some(match *command {
                PathCommand::MoveTo(point) => Segment::MoveTo(place(point)?),
                PathCommand::LineTo(point) => Segment::LineTo(place(point)?),
                PathCommand::QuadTo(control, point) => {
                    Segment::QuadTo(place(control)?, place(point)?)
                }
                PathCommand::CubicTo(first, second, point) => {
                    Segment::CubicTo(place(first)?, place(second)?, place(point)?)
                }
                PathCommand::Close => Segment::Close,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
