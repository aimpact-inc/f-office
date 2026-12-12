//! Exhaustive content hashing for [`DisplayList`].
//!
//! Every struct and enum in `f-office-paint` — including private-field types (`DisplayList`,
//! `Page`) and `#[non_exhaustive]` types (`GradientItem`, `GradientStop`) — is destructured
//! exhaustively without `..` so adding any field produces a compile error until this walker
//! hashes it.

use crate::{
    Clip, ColorEffect, DisplayList, FillRule, Glyph, GlyphRun, GradientItem, GradientShape,
    GradientStop, Group, GroupClip, GroupPlaces, Image, ImageColor, ImageFormat, ImageItem,
    InkConversion, Item, Join, Orientation, Outline, Page, PathCommand, PathItem, Point, Rect, Rgb,
    TilingItem, Turn,
};

/// Sink fed canonical bytes by [`DisplayList::feed_content`].
pub trait ContentHasher {
    /// Absorbs raw bytes into the digest.
    fn update(&mut self, bytes: &[u8]);

    /// Absorbs the payload bytes (and effective format) of `image`. Callers may deduplicate
    /// repeated image payloads by [`Image::cache_key`].
    fn update_image_payload(&mut self, image: &Image);

    /// Absorbs a length-prefixed `usize` encoded as little-endian `u64`.
    fn update_usize(&mut self, value: usize) {
        self.update(&(value as u64).to_le_bytes());
    }

    /// Absorbs a length-prefixed UTF-8 string.
    fn update_str(&mut self, text: &str) {
        self.update_usize(text.len());
        self.update(text.as_bytes());
    }
}

impl DisplayList {
    /// Feeds every field of the display list into `hasher` in canonical byte order.
    pub fn feed_content(&self, hasher: &mut impl ContentHasher) {
        let Self { pages } = self;
        update_usize(hasher, pages.len());
        for page in pages {
            hash_page(hasher, page);
        }
    }
}

fn hash_page(hasher: &mut impl ContentHasher, page: &Page) {
    let Page {
        width,
        height,
        orientation,
        items,
    } = page;
    hasher.update(&(width.units()).to_le_bytes());
    hasher.update(&(height.units()).to_le_bytes());
    hasher.update(&[orientation_tag(*orientation)]);
    update_usize(hasher, items.len());
    for item in items {
        hash_item(hasher, item);
    }
}

fn hash_item(hasher: &mut impl ContentHasher, item: &Item) {
    match item {
        Item::Glyphs(run) => {
            hasher.update(&[0]);
            hash_glyph_run(hasher, run);
        }
        Item::Rect(rect) => {
            hasher.update(&[1]);
            hash_rect(hasher, rect);
        }
        Item::Path(path) => {
            hasher.update(&[2]);
            hash_path(hasher, path);
        }
        Item::Gradient(gradient) => {
            hasher.update(&[3]);
            hash_gradient(hasher, gradient);
        }
        Item::Image(image) => {
            hasher.update(&[4]);
            hash_image_item(hasher, image);
        }
        Item::Group(group) => {
            hasher.update(&[5]);
            hash_group(hasher, group);
        }
        Item::Tiling(tiling) => {
            hasher.update(&[6]);
            hash_tiling(hasher, tiling);
        }
    }
}

fn hash_glyph_run(hasher: &mut impl ContentHasher, run: &GlyphRun) {
    let GlyphRun {
        font,
        size,
        color,
        text,
        glyphs,
        outline,
        filled,
        effect,
        turn,
    } = run;
    hasher.update(&(font.index()).to_le_bytes());
    hasher.update(&(size.units()).to_le_bytes());
    hash_rgb(hasher, *color);
    update_str(hasher, text);
    update_usize(hasher, glyphs.len());
    for glyph in glyphs {
        let Glyph {
            id,
            x,
            y,
            text_start,
            text_end,
        } = *glyph;
        hasher.update(&(id).to_le_bytes());
        hasher.update(&(x.units()).to_le_bytes());
        hasher.update(&(y.units()).to_le_bytes());
        hasher.update(&(text_start).to_le_bytes());
        hasher.update(&(text_end).to_le_bytes());
    }
    hash_option_outline(hasher, *outline);
    hasher.update(&[u8::from(*filled), u8::from(*effect)]);
    hash_option_turn(hasher, *turn);
}

fn hash_rect(hasher: &mut impl ContentHasher, rect: &Rect) {
    let Rect {
        x,
        y,
        width,
        height,
        color,
    } = *rect;
    hasher.update(&(x.units()).to_le_bytes());
    hasher.update(&(y.units()).to_le_bytes());
    hasher.update(&(width.units()).to_le_bytes());
    hasher.update(&(height.units()).to_le_bytes());
    hash_rgb(hasher, color);
}

fn hash_path(hasher: &mut impl ContentHasher, path: &PathItem) {
    let PathItem {
        commands,
        color,
        fill_rule,
    } = path;
    hash_path_commands(hasher, commands);
    hash_rgb(hasher, *color);
    hasher.update(&[fill_rule_tag(*fill_rule)]);
}

fn hash_gradient(hasher: &mut impl ContentHasher, gradient: &GradientItem) {
    let GradientItem {
        commands,
        fill_rule,
        start,
        end,
        shape,
        stops,
    } = gradient;
    hash_path_commands(hasher, commands);
    hasher.update(&[fill_rule_tag(*fill_rule)]);
    hash_point(hasher, *start);
    hash_point(hasher, *end);
    match *shape {
        GradientShape::Axial => hasher.update(&[0]),
        GradientShape::Radial {
            start_radius,
            end_radius,
        } => {
            hasher.update(&[1]);
            hasher.update(&start_radius.units().to_le_bytes());
            hasher.update(&end_radius.units().to_le_bytes());
        }
    }
    update_usize(hasher, stops.len());
    for stop in stops {
        let GradientStop { place, color } = *stop;
        hasher.update(&(place).to_le_bytes());
        hash_rgb(hasher, color);
    }
}

fn hash_image_item(hasher: &mut impl ContentHasher, item: &ImageItem) {
    let ImageItem {
        x,
        y,
        width,
        height,
        clip,
        turn,
        image,
    } = item;
    hasher.update(&(x.units()).to_le_bytes());
    hasher.update(&(y.units()).to_le_bytes());
    hasher.update(&(width.units()).to_le_bytes());
    hasher.update(&(height.units()).to_le_bytes());
    hash_option_clip(hasher, *clip);
    hash_option_turn(hasher, *turn);
    hash_image(hasher, image);
}

fn hash_tiling(hasher: &mut impl ContentHasher, tiling: &TilingItem) {
    let TilingItem {
        commands,
        fill_rule,
        x,
        y,
        width,
        height,
        turn,
        image,
    } = tiling;
    hash_path_commands(hasher, commands);
    hasher.update(&[fill_rule_tag(*fill_rule)]);
    hasher.update(&(x.units()).to_le_bytes());
    hasher.update(&(y.units()).to_le_bytes());
    hasher.update(&(width.units()).to_le_bytes());
    hasher.update(&(height.units()).to_le_bytes());
    hash_option_turn(hasher, *turn);
    hash_image(hasher, image);
}

fn hash_image(hasher: &mut impl ContentHasher, image: &Image) {
    let Image {
        format,
        data: _,
        opacity,
        color,
        inks,
    } = image;
    hasher.update(&[image_format_tag(*format)]);
    hasher.update(&(opacity.share()).to_le_bytes());
    hash_image_color(hasher, color);
    hasher.update(&[ink_conversion_tag(*inks)]);
    hasher.update_image_payload(image);
}

fn hash_group(hasher: &mut impl ContentHasher, group: &Group) {
    let Group {
        items,
        clip,
        places,
        opacity,
    } = group;
    hasher.update(&(opacity.share()).to_le_bytes());
    match places {
        GroupPlaces::Own => hasher.update(&[0]),
        GroupPlaces::Page => hasher.update(&[1]),
        GroupPlaces::Cell => hasher.update(&[2]),
        GroupPlaces::Points => hasher.update(&[3]),
        GroupPlaces::Stroked { width } => {
            hasher.update(&[4]);
            hasher.update(&(width.units()).to_le_bytes());
        }
        GroupPlaces::Dashes { across } => hasher.update(&[5, u8::from(*across)]),
    }
    match clip {
        Some(GroupClip {
            commands,
            fill_rule,
        }) => {
            hasher.update(&[1, fill_rule_tag(*fill_rule)]);
            hash_path_commands(hasher, commands);
        }
        None => hasher.update(&[0]),
    }
    update_usize(hasher, items.len());
    for item in items {
        hash_item(hasher, item);
    }
}

fn hash_path_commands(hasher: &mut impl ContentHasher, commands: &[PathCommand]) {
    update_usize(hasher, commands.len());
    for &command in commands {
        match command {
            PathCommand::MoveTo(a) => {
                hasher.update(&[0]);
                hash_point(hasher, a);
            }
            PathCommand::LineTo(a) => {
                hasher.update(&[1]);
                hash_point(hasher, a);
            }
            PathCommand::QuadTo(a, b) => {
                hasher.update(&[2]);
                hash_point(hasher, a);
                hash_point(hasher, b);
            }
            PathCommand::CubicTo(a, b, c) => {
                hasher.update(&[3]);
                hash_point(hasher, a);
                hash_point(hasher, b);
                hash_point(hasher, c);
            }
            PathCommand::Close => hasher.update(&[4]),
        }
    }
}

fn hash_image_color(hasher: &mut impl ContentHasher, color: &ImageColor) {
    match color {
        ImageColor::Original => hasher.update(&[0]),
        ImageColor::Gray709 => hasher.update(&[1]),
        ImageColor::Effects(effects) => {
            hasher.update(&[2]);
            update_usize(hasher, effects.len());
            for &effect in effects.iter() {
                hash_color_effect(hasher, effect);
            }
        }
    }
}

fn hash_color_effect(hasher: &mut impl ContentHasher, effect: ColorEffect) {
    match effect {
        ColorEffect::Gray709 => hasher.update(&[0]),
        ColorEffect::Luminance { bright, contrast } => {
            hasher.update(&[1]);
            hasher.update(&(bright).to_le_bytes());
            hasher.update(&(contrast).to_le_bytes());
        }
        ColorEffect::BiLevel { threshold } => {
            hasher.update(&[2]);
            hasher.update(&(threshold).to_le_bytes());
        }
        ColorEffect::Duotone { dark, light } => {
            hasher.update(&[3]);
            hash_rgb(hasher, dark);
            hash_rgb(hasher, light);
        }
        ColorEffect::ColorChange {
            from,
            to,
            to_alpha,
            use_alpha,
        } => {
            hasher.update(&[4]);
            hash_rgb(hasher, from);
            hash_rgb(hasher, to);
            hasher.update(&[to_alpha, u8::from(use_alpha)]);
        }
    }
}

fn hash_option_outline(hasher: &mut impl ContentHasher, outline: Option<Outline>) {
    match outline {
        Some(Outline { width, color, join }) => {
            hasher.update(&[1, join_tag(join)]);
            hasher.update(&(width.units()).to_le_bytes());
            hash_rgb(hasher, color);
        }
        None => hasher.update(&[0]),
    }
}

fn hash_option_turn(hasher: &mut impl ContentHasher, turn: Option<Turn>) {
    match turn {
        Some(Turn { xx, yx, xy, yy }) => {
            hasher.update(&[1]);
            hasher.update(&(xx).to_le_bytes());
            hasher.update(&(yx).to_le_bytes());
            hasher.update(&(xy).to_le_bytes());
            hasher.update(&(yy).to_le_bytes());
        }
        None => hasher.update(&[0]),
    }
}

fn hash_option_clip(hasher: &mut impl ContentHasher, clip: Option<Clip>) {
    match clip {
        Some(Clip {
            x,
            y,
            width,
            height,
        }) => {
            hasher.update(&[1]);
            hasher.update(&(x.units()).to_le_bytes());
            hasher.update(&(y.units()).to_le_bytes());
            hasher.update(&(width.units()).to_le_bytes());
            hasher.update(&(height.units()).to_le_bytes());
        }
        None => hasher.update(&[0]),
    }
}

fn hash_point(hasher: &mut impl ContentHasher, Point { x, y }: Point) {
    hasher.update(&(x.units()).to_le_bytes());
    hasher.update(&(y.units()).to_le_bytes());
}

fn hash_rgb(hasher: &mut impl ContentHasher, Rgb { r, g, b }: Rgb) {
    hasher.update(&[r, g, b]);
}

const fn orientation_tag(orientation: Orientation) -> u8 {
    match orientation {
        Orientation::Portrait => 0,
        Orientation::Landscape => 1,
    }
}

const fn fill_rule_tag(rule: FillRule) -> u8 {
    match rule {
        FillRule::NonZero => 0,
        FillRule::EvenOdd => 1,
    }
}

const fn join_tag(join: Join) -> u8 {
    match join {
        Join::Round => 0,
        Join::Miter => 1,
    }
}

const fn ink_conversion_tag(inks: InkConversion) -> u8 {
    match inks {
        InkConversion::EmbeddedProfile => 0,
        InkConversion::InkTable => 1,
    }
}

/// Canonical tag byte for [`ImageFormat`], also shared with callers hashing image payloads.
#[must_use]
pub const fn image_format_tag(format: ImageFormat) -> u8 {
    match format {
        ImageFormat::Png => 0,
        ImageFormat::Jpeg => 1,
        ImageFormat::Gif => 2,
        ImageFormat::Bmp => 3,
        ImageFormat::Tiff => 4,
        ImageFormat::Emf => 5,
        ImageFormat::Wmf => 6,
        ImageFormat::EffectPicture => 7,
        ImageFormat::Unknown => 8,
        ImageFormat::Svg => 9,
    }
}

fn update_usize(hasher: &mut impl ContentHasher, value: usize) {
    hasher.update_usize(value);
}

fn update_str(hasher: &mut impl ContentHasher, text: &str) {
    hasher.update_str(text);
}
