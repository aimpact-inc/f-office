//! Pattern fills (`a:pattFill`) of shapes, lines and charts as Word for Windows paints them: a
//! path filled with copies of one picture of the preset's eight by eight cells, which repeat
//! upright from the page's top left corner. Each cell is a square of pixels in the
//! foreground's color, the background's, or, for a preset with a third color, a mix of the
//! two; a translucent color keeps its opacity as the pixels' alpha, and its channels are the
//! ones that Word writes multiplied by the alpha, divided by the alpha again as a reader of
//! Word's black matte divides them.

use f_office_drawingml::color::SchemeColors;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::ShapeItems;
use f_office_effects::{Picture, Pixels, Scene};
use f_office_paint::{
    FillRule, Image, ImageColor, ImageFormat, InkConversion, Item, Opacity, PathCommand, Point,
    Rgb, TilingItem, divided_by_alpha,
};
use f_office_units::scale::DRAWING_WHOLE;

use crate::params::{
    PATTERN_BITMAPS, PATTERN_CELL, PATTERN_CELL_PIXELS, PATTERN_CELLS,
    PATTERN_OPACITY_INVERSE_BITS, PATTERN_OPACITY_ROUND_TRIPS, PATTERN_THIRD_COLOR_BESIDE_SHARE,
    PATTERN_THIRD_COLOR_PRESETS, PATTERN_THIRD_COLOR_SET_SHARE,
};

/// The largest value of a channel or an alpha, the largest value of a byte.
const FULL: i64 = (1 << u8::BITS) - 1;

/// The bit of the left cell of a row of cells, the highest bit of the row's byte.
const LEFT_CELL: u8 = 1 << (u8::BITS - 1);

/// A color of a pattern's cells: its red, green and blue multiplied by its alpha, each rounded
/// to the nearest whole number, a half up, and its alpha, each from 0 to [`FULL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellColor {
    channels: [i64; 3],
    alpha: i64,
}

impl CellColor {
    /// The color `rgb` at `opacity`: its alpha is the opacity's share of [`FULL`], rounded to
    /// the nearest whole number, a half up.
    fn new(rgb: Rgb, opacity: Opacity) -> Self {
        let alpha = (opacity.share() * 2 * FULL + DRAWING_WHOLE) / (2 * DRAWING_WHOLE);
        let multiplied = |channel: u8| (2 * i64::from(channel) * alpha + FULL) / (2 * FULL);
        Self {
            channels: [multiplied(rgb.r), multiplied(rgb.g), multiplied(rgb.b)],
            alpha,
        }
    }

    /// The mix of `self` and `other` with `self`'s share `share`, each channel and the alpha
    /// rounded down.
    fn mixed(self, other: Self, (part, whole): (i64, i64)) -> Self {
        let mix = |a: i64, b: i64| (part * a + (whole - part) * b) / whole;
        let mut channels = self.channels;
        for (channel, theirs) in channels.iter_mut().zip(other.channels) {
            *channel = mix(*channel, theirs);
        }
        Self {
            channels,
            alpha: mix(self.alpha, other.alpha),
        }
    }

    /// The pixel that Word writes for the color: each channel divided by the alpha and
    /// multiplied by it again [`PATTERN_OPACITY_ROUND_TRIPS`] times, through the alpha's
    /// fixed-point inverse, and the alpha.
    fn written(self) -> [u8; 4] {
        let channel = |value: i64| match self.alpha {
            0 => 0,
            FULL => value,
            alpha => {
                let inverse = (FULL << PATTERN_OPACITY_INVERSE_BITS) / alpha;
                (1..=PATTERN_OPACITY_ROUND_TRIPS).fold(value, |value, trip| {
                    let product =
                        ((value * inverse) >> PATTERN_OPACITY_INVERSE_BITS).min(FULL) * alpha;
                    if trip < PATTERN_OPACITY_ROUND_TRIPS {
                        (2 * product + FULL) / (2 * FULL)
                    } else {
                        product / FULL
                    }
                })
            }
        };
        let byte = |value: i64| u8::try_from(value.clamp(0, FULL)).unwrap_or(u8::MAX);
        let [red, green, blue] = self.channels.map(|value| byte(channel(value)));
        [red, green, blue, byte(self.alpha)]
    }

    /// The pixel that Word's page shows for the color: the pixel that Word writes, whose soft
    /// mask has a black matte, so that a reader divides its channels by the alpha again.
    fn shown(self) -> [u8; 4] {
        divided_by_alpha(self.written())
    }
}

/// The pixels that Word's page shows for the three kinds of cell of a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellPixels {
    /// A set cell.
    set: [u8; 4],
    /// A clear cell beside a set cell in its row.
    beside: [u8; 4],
    /// Any other clear cell.
    clear: [u8; 4],
}

/// The pixels of `pattern`'s cells, with its colors resolved against `colors`, or `None` when
/// a color does not resolve. A preset with a third color mixes the foreground and the
/// background in its set cells and in the clear cells beside them; any other preset paints its
/// set cells in the foreground and every clear cell in the background.
fn cell_pixels(pattern: &PatternFill, colors: &SchemeColors) -> Option<CellPixels> {
    let [fg, bg] = [&pattern.fg, &pattern.bg].map(|color| {
        color
            .resolve(colors)
            .map(|(rgb, opacity)| CellColor::new(rgb, opacity))
    });
    let (fg, bg) = (fg?, bg?);
    let clear = bg.shown();
    let third = PATTERN_THIRD_COLOR_PRESETS.contains(&pattern.preset);
    Some(if third {
        CellPixels {
            set: fg.mixed(bg, PATTERN_THIRD_COLOR_SET_SHARE).shown(),
            beside: fg.mixed(bg, PATTERN_THIRD_COLOR_BESIDE_SHARE).shown(),
            clear,
        }
    } else {
        CellPixels {
            set: fg.shown(),
            beside: clear,
            clear,
        }
    })
}

/// The pixels of the picture of the cells `rows`, row by row, each cell a square of
/// [`PATTERN_CELL_PIXELS`] pixels in the pixel of its kind in `cells`.
fn picture_pixels(rows: [u8; PATTERN_CELLS], cells: CellPixels) -> Vec<[u8; 4]> {
    let side = PATTERN_CELLS * PATTERN_CELL_PIXELS;
    let mut rgba = Vec::with_capacity(side * side);
    for row in rows.into_iter().flat_map(|row| [row; PATTERN_CELL_PIXELS]) {
        let beside = (row.rotate_left(1) | row.rotate_right(1)) & !row;
        for cell in 0..PATTERN_CELLS {
            let bit = LEFT_CELL >> cell;
            let pixel = match (row & bit != 0, beside & bit != 0) {
                (true, _) => cells.set,
                (false, true) => cells.beside,
                (false, false) => cells.clear,
            };
            rgba.extend([pixel; PATTERN_CELL_PIXELS]);
        }
    }
    rgba
}

/// The picture of `pattern`'s cells, with its colors resolved against `colors`, or `None` when
/// a color does not resolve.
pub(crate) fn picture(pattern: &PatternFill, colors: &SchemeColors) -> Option<Image> {
    let rows = *PATTERN_BITMAPS.get(pattern.preset.index())?;
    let rgba = picture_pixels(rows, cell_pixels(pattern, colors)?);
    let side = u32::try_from(PATTERN_CELLS * PATTERN_CELL_PIXELS).ok()?;
    let picture = Picture {
        width: side,
        height: side,
        scene: Scene::Pixels(Pixels::new(rgba)),
    };
    Some(Image {
        format: ImageFormat::EffectPicture,
        data: picture.encode().into(),
        opacity: Opacity::FULL,
        color: ImageColor::Original,
        inks: InkConversion::EmbeddedProfile,
    })
}

/// The items of a shape, `drawn`, in their order, with the path that fills its area filled with
/// the first picture of `pictures` and the paths of its line with the second, each when it is
/// given.
pub(crate) fn patterned(drawn: ShapeItems, [area, line]: [Option<Image>; 2]) -> Vec<Item> {
    let fill = |item: Item, picture: Option<&Image>| match (item, picture) {
        (Item::Path(path), Some(image)) => tiling(path.commands, path.fill_rule, image.clone()),
        (item, _) => item,
    };
    let mut items = Vec::with_capacity(usize::from(drawn.fill.is_some()) + drawn.line.len());
    items.extend(drawn.fill.map(|item| fill(item, area.as_ref())));
    items.extend(drawn.line.into_iter().map(|item| fill(item, line.as_ref())));
    items
}

/// The path of `commands` filled by `fill_rule` with copies of the pattern picture `image`,
/// one on each square of eight cells from the page's top left corner.
pub(crate) fn tiling(commands: Vec<PathCommand>, fill_rule: FillRule, image: Image) -> Item {
    // The cells of a row are the bits of a byte.
    let step = PATTERN_CELL * i64::from(u8::BITS);
    Item::Tiling(TilingItem::new(
        commands,
        fill_rule,
        Point::default(),
        (step, step),
        None,
        image,
    ))
}

#[cfg(test)]
mod tests {
    use f_office_warnings::Warnings;
    use f_office_xml::{Document, Limits};

    use super::*;
    use crate::ns::A;

    /// The pixels of the picture of the preset `preset` with `fg` and `bg`, each a color in
    /// hexadecimal and an opacity in thousandths of a percent.
    fn pixels(preset: &str, fg: (&str, i64), bg: (&str, i64)) -> Vec<[u8; 4]> {
        let color = |name: &str, (hex, share): (&str, i64)| {
            format!(
                r#"<a:{name}><a:srgbClr val="{hex}"><a:alpha val="{share}"/></a:srgbClr></a:{name}>"#
            )
        };
        let xml = format!(
            r#"<a:pattFill xmlns:a="{A}" prst="{preset}">{}{}</a:pattFill>"#,
            color("fgClr", fg),
            color("bgClr", bg)
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let fill = PatternFill::read(&doc, doc.root().unwrap(), &mut Warnings::new()).unwrap();
        let image = picture(&fill, &SchemeColors::default()).unwrap();
        let drawn = f_office_effects::draw(&image.data.bytes().unwrap(), u64::MAX).unwrap();
        drawn.pixels.as_chunks::<4>().0.to_vec()
    }

    /// The pixel of the cell at `column` and `row`.
    fn cell(pixels: &[[u8; 4]], column: usize, row: usize) -> [u8; 4] {
        pixels[row * 2 * 16 + column * 2]
    }

    #[test]
    fn two_colors_fill_the_set_and_clear_cells_of_two_by_two_pixels() {
        let drawn = pixels("pct5", ("013366", 100_000), ("FFFFFF", 100_000));
        assert_eq!(drawn.len(), 256);
        assert_eq!(cell(&drawn, 0, 0), [0x01, 0x33, 0x66, 255]);
        assert_eq!(drawn[1], drawn[0]);
        assert_eq!(drawn[16], drawn[0]);
        assert_eq!(cell(&drawn, 1, 0), [255, 255, 255, 255]);
        assert_eq!(cell(&drawn, 4, 4), [0x01, 0x33, 0x66, 255]);
    }

    #[test]
    fn a_diagonal_mixes_a_third_color_beside_its_set_cells() {
        // The foreground 117/128 and the background 11/128 on the diagonal, and a quarter of
        // the foreground beside it, each rounded down.
        let drawn = pixels("dnDiag", ("000000", 100_000), ("FFFFFF", 100_000));
        assert_eq!(cell(&drawn, 0, 0), [21, 21, 21, 255]);
        assert_eq!(cell(&drawn, 1, 0), [191, 191, 191, 255]);
        assert_eq!(cell(&drawn, 7, 0), [191, 191, 191, 255]);
        assert_eq!(cell(&drawn, 3, 0), [255, 255, 255, 255]);
    }

    #[test]
    fn a_translucent_color_keeps_its_alpha_and_shows_the_channels_word_writes_divided_by_it() {
        // At half opacity the alpha is 128. Word writes 0x40 as 31: multiplied by the alpha it
        // is 32, divided by it and multiplied again four times. A reader shows 31 times 255
        // over 128, 62. 0x80 is written as 63 and shown as 126, and 0xFF is written as 128 and
        // shown as 255.
        let drawn = pixels("horz", ("4080FF", 50_000), ("FFFFFF", 100_000));
        assert_eq!(cell(&drawn, 0, 0), [62, 126, 255, 128]);
        assert_eq!(cell(&drawn, 0, 1), [255, 255, 255, 255]);
    }

    #[test]
    fn a_white_and_a_blue_at_80_percent_show_white_and_the_blue() {
        // White at an alpha of 204 is written as 204 and shown as 255 again, so white at 80%
        // over a white page stays white.
        let drawn = pixels("ltVert", ("1B8BD4", 80_000), ("FFFFFF", 80_000));
        assert_eq!(cell(&drawn, 1, 0), [255, 255, 255, 204]);
        assert_eq!(cell(&drawn, 0, 0)[3], 204);
    }
}
