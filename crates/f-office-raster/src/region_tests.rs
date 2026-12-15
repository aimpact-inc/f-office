//! Region drawings against the same pixels of the page drawn whole, for each kind of item, on
//! pages whose items lie at places of any half-EMU, so that their edges fall between pixels.
//! Each pixel of a region must be the page's pixel, byte for byte.

use f_office_fonts::{FontDb, FontId};
use f_office_paint::testing::{carlito, encoded};
use f_office_paint::{
    FillRule, Glyph, GlyphRun, GradientItem, GradientShape, GradientStop, Group, GroupClip,
    GroupPlaces, Image, ImageItem, Item, Join, Opacity, Orientation, Outline, Page, PathCommand,
    PathItem, Point, Rect, Rgb, TilingItem, Turn,
};
use f_office_units::Length;

use crate::{PixelRegion, Pixmap, Rasterizer, render_page};

/// The resolution of the editor's drawings at 100% on a screen of 2 device pixels per CSS pixel.
const DPI: u32 = 192;

/// Half-EMUs in one point.
const POINT: i64 = 25_400;

/// Half-EMUs in one millimetre.
const MILLIMETRE: i64 = 72_000;

/// An A4 page, 210 by 297 millimetres: at 192 dpi it is 1,587 by 2,245 pixels, so that neither
/// side ends on the rasterizer's grid of 256 columns and 4 rows.
const PAGE: (i64, i64) = (210 * MILLIMETRE, 297 * MILLIMETRE);

/// A small generator of numbers, so that each page has the same items in each run.
struct Steps(u64);

impl Steps {
    /// A number from `low` to below `high`.
    fn within(&mut self, low: i64, high: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let span = u64::try_from(high - low).expect("a range of positive length");
        low + i64::try_from((self.0 >> 33) % span).expect("a number within the range")
    }

    fn color(&mut self) -> Rgb {
        let mut channel = || u8::try_from(self.within(0, 256)).expect("a channel");
        Rgb {
            r: channel(),
            g: channel(),
            b: channel(),
        }
    }

    /// A point within the page, `margin` half-EMUs from each edge.
    fn point(&mut self, margin: i64) -> Point {
        at(
            self.within(margin, PAGE.0 - margin),
            self.within(margin, PAGE.1 - margin),
        )
    }
}

const fn at(x: i64, y: i64) -> Point {
    Point {
        x: Length::from_units(x),
        y: Length::from_units(y),
    }
}

const fn units(value: i64) -> Length {
    Length::from_units(value)
}

fn a4(items: Vec<Item>) -> Page {
    Page::new(units(PAGE.0), units(PAGE.1), Orientation::Portrait, items)
}

/// A closed polygon through `points`.
fn polygon(points: &[Point]) -> Vec<PathCommand> {
    let mut commands = vec![PathCommand::MoveTo(points[0])];
    commands.extend(points[1..].iter().map(|&p| PathCommand::LineTo(p)));
    commands.push(PathCommand::Close);
    commands
}

/// An ellipse about `centre` with the radii `rx` and `ry` in half-EMUs, of four cubic curves.
fn ellipse(centre: Point, rx: i64, ry: i64) -> Vec<PathCommand> {
    let (cx, cy) = (centre.x.units(), centre.y.units());
    // The distance of the control points from the ends of a quarter, as a share of the radius.
    let (kx, ky) = (rx * 552 / 1000, ry * 552 / 1000);
    vec![
        PathCommand::MoveTo(at(cx + rx, cy)),
        PathCommand::CubicTo(at(cx + rx, cy + ky), at(cx + kx, cy + ry), at(cx, cy + ry)),
        PathCommand::CubicTo(at(cx - kx, cy + ry), at(cx - rx, cy + ky), at(cx - rx, cy)),
        PathCommand::CubicTo(at(cx - rx, cy - ky), at(cx - kx, cy - ry), at(cx, cy - ry)),
        PathCommand::CubicTo(at(cx + kx, cy - ry), at(cx + rx, cy - ky), at(cx + rx, cy)),
        PathCommand::Close,
    ]
}

/// A shape with quadratic curves: a lens between two points.
fn lens(from: Point, to: Point, bulge: i64) -> Vec<PathCommand> {
    let mid = |a: Length, b: Length| i64::midpoint(a.units(), b.units());
    vec![
        PathCommand::MoveTo(from),
        PathCommand::QuadTo(at(mid(from.x, to.x), mid(from.y, to.y) - bulge), to),
        PathCommand::QuadTo(at(mid(from.x, to.x), mid(from.y, to.y) + bulge), from),
        PathCommand::Close,
    ]
}

fn path(commands: Vec<PathCommand>, color: Rgb) -> Item {
    Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    })
}

fn picture() -> Image {
    let pixels = image::RgbaImage::from_fn(24, 16, |x, y| {
        let x = u8::try_from(x * 10).expect("a channel");
        let y = u8::try_from(y * 15).expect("a channel");
        image::Rgba([x, y, 255 - x / 2, 255])
    });
    encoded(pixels, image::ImageFormat::Png).expect("a PNG file")
}

/// A turn by about 30 degrees.
const TURN: Turn = Turn {
    xx: 866_025,
    yx: 500_000,
    xy: -500_000,
    yy: 866_025,
};

/// Lines of glyphs at sizes and places of any half-EMU, filled, and some with a line along
/// their outlines.
fn glyph_page(font: FontId, steps: &mut Steps) -> Page {
    let items = (0..34)
        .map(|line| {
            let size = units(9 * POINT + steps.within(0, 4 * POINT));
            let top = (40 + line * 21) * POINT + steps.within(0, POINT);
            let mut x = 30 * POINT + steps.within(0, POINT);
            let glyphs = (0..60)
                .map(|_| {
                    x += 8 * POINT + steps.within(0, POINT);
                    Glyph {
                        id: u32::try_from(steps.within(3, 90)).expect("a glyph ID"),
                        x: units(x),
                        y: units(top + steps.within(0, 400)),
                        text_start: 0,
                        text_end: 0,
                    }
                })
                .collect();
            let outline = (line % 5 == 0).then(|| Outline {
                width: units(steps.within(2_000, 20_000)),
                color: steps.color(),
                join: if line % 2 == 0 {
                    Join::Miter
                } else {
                    Join::Round
                },
            });
            Item::Glyphs(GlyphRun {
                font,
                size,
                color: steps.color(),
                text: String::new(),
                glyphs,
                outline,
                filled: true,
                effect: false,
                turn: (line % 7 == 3).then_some(TURN),
            })
        })
        .collect();
    a4(items)
}

fn rect_page(steps: &mut Steps) -> Page {
    let items = (0..400)
        .map(|_| {
            let corner = steps.point(80 * POINT);
            Item::Rect(Rect {
                x: corner.x,
                y: corner.y,
                width: units(steps.within(POINT / 10, 60 * POINT)),
                height: units(steps.within(POINT / 10, 60 * POINT)),
                color: steps.color(),
            })
        })
        .collect();
    a4(items)
}

fn line_page(steps: &mut Steps) -> Page {
    let items = (0..300)
        .map(|_| {
            let a = steps.point(80 * POINT);
            let mut near = || {
                at(
                    a.x.units() + steps.within(-70 * POINT, 70 * POINT),
                    a.y.units() + steps.within(-70 * POINT, 70 * POINT),
                )
            };
            let (b, c) = (near(), near());
            path(polygon(&[a, b, c]), steps.color())
        })
        .collect();
    a4(items)
}

fn curve_page(steps: &mut Steps) -> Page {
    let items = (0..240)
        .map(|index| {
            let centre = steps.point(80 * POINT);
            let commands = if index % 2 == 0 {
                ellipse(
                    centre,
                    steps.within(POINT, 60 * POINT),
                    steps.within(POINT, 60 * POINT),
                )
            } else {
                let to = at(
                    centre.x.units() + steps.within(-70 * POINT, 70 * POINT),
                    centre.y.units() + steps.within(-70 * POINT, 70 * POINT),
                );
                lens(centre, to, steps.within(POINT, 40 * POINT))
            };
            path(commands, steps.color())
        })
        .collect();
    a4(items)
}

fn image_page(steps: &mut Steps) -> Page {
    let image = picture();
    let items = (0..60)
        .map(|index| {
            let corner = steps.point(100 * POINT);
            Item::Image(ImageItem {
                x: corner.x,
                y: corner.y,
                width: units(steps.within(5 * POINT, 90 * POINT)),
                height: units(steps.within(5 * POINT, 90 * POINT)),
                clip: None,
                turn: (index % 4 == 1).then_some(TURN),
                image: image.clone(),
            })
        })
        .collect();
    a4(items)
}

fn gradient_page(steps: &mut Steps) -> Page {
    let items = (0..60)
        .map(|index| {
            let centre = steps.point(100 * POINT);
            let commands = ellipse(
                centre,
                steps.within(5 * POINT, 70 * POINT),
                steps.within(5 * POINT, 70 * POINT),
            );
            let colors = vec![
                GradientStop::new(GradientStop::START, steps.color()),
                GradientStop::new(GradientStop::END, steps.color()),
            ];
            let start = at(centre.x.units() - 40 * POINT, centre.y.units());
            let end = at(
                centre.x.units() + 40 * POINT,
                centre.y.units() + steps.within(-30 * POINT, 30 * POINT),
            );
            let mut gradient = GradientItem::new(commands, FillRule::NonZero, (start, end), colors);
            if index % 2 == 1 {
                gradient.shape = GradientShape::Radial {
                    start_radius: units(0),
                    end_radius: units(steps.within(20 * POINT, 80 * POINT)),
                };
            }
            Item::Gradient(gradient)
        })
        .collect();
    a4(items)
}

fn tiling_page(steps: &mut Steps) -> Page {
    let image = picture();
    let items = (0..16)
        .map(|index| {
            let centre = steps.point(100 * POINT);
            Item::Tiling(TilingItem::new(
                ellipse(
                    centre,
                    steps.within(20 * POINT, 90 * POINT),
                    steps.within(20 * POINT, 90 * POINT),
                ),
                FillRule::NonZero,
                steps.point(100 * POINT),
                (
                    units(steps.within(3 * POINT, 20 * POINT)),
                    units(steps.within(3 * POINT, 20 * POINT)),
                ),
                (index % 3 == 1).then_some(TURN),
                image.clone(),
            ))
        })
        .collect();
    a4(items)
}

/// Groups at an opacity, groups cut by a rectangle that cuts their items, and groups clipped to
/// a triangle.
fn group_page(steps: &mut Steps) -> Page {
    let items = (0..90)
        .map(|index| {
            let centre = steps.point(100 * POINT);
            let inner = vec![
                path(
                    ellipse(
                        centre,
                        steps.within(5 * POINT, 50 * POINT),
                        steps.within(5 * POINT, 50 * POINT),
                    ),
                    steps.color(),
                ),
                Item::Rect(Rect {
                    x: units(centre.x.units() - steps.within(0, 40 * POINT)),
                    y: units(centre.y.units() - steps.within(0, 40 * POINT)),
                    width: units(steps.within(POINT, 50 * POINT)),
                    height: units(steps.within(POINT, 50 * POINT)),
                    color: steps.color(),
                }),
            ];
            let clip = match index % 3 {
                0 => None,
                1 => Some(GroupClip::rect(
                    units(centre.x.units() - steps.within(0, 30 * POINT)),
                    units(centre.y.units() - steps.within(0, 30 * POINT)),
                    units(steps.within(5 * POINT, 40 * POINT)),
                    units(steps.within(5 * POINT, 40 * POINT)),
                )),
                _ => Some(GroupClip {
                    commands: polygon(&[
                        at(centre.x.units(), centre.y.units() - 45 * POINT),
                        at(centre.x.units() + 40 * POINT, centre.y.units() + 30 * POINT),
                        at(centre.x.units() - 40 * POINT, centre.y.units() + 30 * POINT),
                    ]),
                    fill_rule: FillRule::NonZero,
                }),
            };
            Item::Group(Group {
                items: inner,
                clip,
                places: GroupPlaces::Own,
                opacity: if index % 2 == 0 {
                    Opacity::clamped(steps.within(10_000, 90_000))
                } else {
                    Opacity::FULL
                },
            })
        })
        .collect();
    a4(items)
}

/// Short glyph runs in groups cut by a rectangle that cuts some of their glyphs: filled, some
/// with a line along their outlines and some with that line only, some turned, at an opacity
/// or not.
fn clipped_glyph_page(font: FontId, steps: &mut Steps) -> Page {
    let items = (0..60)
        .map(|index| {
            let origin = steps.point(60 * POINT);
            let mut x = origin.x.units() - 30 * POINT;
            let glyphs = (0..6)
                .map(|_| {
                    x += 9 * POINT + steps.within(0, 4 * POINT);
                    Glyph {
                        id: u32::try_from(steps.within(3, 90)).expect("a glyph ID"),
                        x: units(x),
                        y: units(origin.y.units() + steps.within(0, 400)),
                        text_start: 0,
                        text_end: 0,
                    }
                })
                .collect();
            let outline = (index % 2 == 0).then(|| Outline {
                width: units(steps.within(2_000, 40_000)),
                color: steps.color(),
                join: if index % 4 == 0 {
                    Join::Miter
                } else {
                    Join::Round
                },
            });
            let run = Item::Glyphs(GlyphRun {
                font,
                size: units(12 * POINT + steps.within(0, 30 * POINT)),
                color: steps.color(),
                text: String::new(),
                glyphs,
                outline,
                filled: index % 6 != 4,
                effect: false,
                turn: (index % 3 == 1).then_some(TURN),
            });
            Item::Group(Group {
                items: vec![run],
                clip: Some(GroupClip::rect(
                    units(origin.x.units() - steps.within(0, 30 * POINT)),
                    units(origin.y.units() - steps.within(0, 30 * POINT)),
                    units(steps.within(5 * POINT, 60 * POINT)),
                    units(steps.within(5 * POINT, 40 * POINT)),
                )),
                places: GroupPlaces::Own,
                opacity: if index % 2 == 1 {
                    Opacity::clamped(steps.within(10_000, 90_000))
                } else {
                    Opacity::FULL
                },
            })
        })
        .collect();
    a4(items)
}

/// The regions of the page `width` by `height` pixels that the tests draw: full-width strips of
/// 256 and 512 rows, bands of 173 rows at odd offsets, tiles away from the left edge, and a tile
/// at the far corner, which ends at the page's right and bottom edges.
fn regions((width, height): (u32, u32)) -> Vec<(&'static str, PixelRegion)> {
    let strips = |rows: u32, name: &'static str| {
        (0..height.div_ceil(rows)).map(move |index| {
            let y = index * rows;
            (
                name,
                PixelRegion {
                    x: 0,
                    y,
                    width,
                    height: rows.min(height - y),
                },
            )
        })
    };
    let odd = (0..)
        .map(|index| 37 + index * 301)
        .take_while(|&y| y < height);
    let odd = odd.map(|y| {
        (
            "odd 173",
            PixelRegion {
                x: 0,
                y,
                width,
                height: 173.min(height - y),
            },
        )
    });
    let corner = (width - 150, height - 70);
    let tiles = [(101, 333), (517, 1201), (1003, 1999), corner].map(|(x, y)| {
        (
            "tile 301",
            PixelRegion {
                x,
                y,
                width: 301.min(width - x),
                height: 113.min(height - y),
            },
        )
    });
    strips(256, "strip 256")
        .chain(strips(512, "strip 512"))
        .chain(odd)
        .chain(tiles)
        .collect()
}

/// The largest difference of a color channel between `tile` and the same pixels of `whole`,
/// and how many pixels differ.
fn difference(tile: &Pixmap, whole: &Pixmap, region: PixelRegion) -> (u8, usize) {
    let stride = whole.width() as usize * 4;
    let (mut largest, mut pixels) = (0, 0);
    for row in 0..region.height as usize {
        let start = (region.y as usize + row) * stride + region.x as usize * 4;
        let page_row = &whole.data()[start..start + region.width as usize * 4];
        let tile_row = &tile.data()[row * region.width as usize * 4..][..region.width as usize * 4];
        for (a, b) in tile_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(page_row.as_chunks::<4>().0)
        {
            let most = a
                .iter()
                .zip(b)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            largest = largest.max(most);
            pixels += usize::from(most > 0);
        }
    }
    (largest, pixels)
}

/// The pages of each kind of item.
fn pages() -> Vec<(&'static str, Page, FontDb)> {
    let (fonts, font) = carlito().expect("Carlito");
    let mut steps = Steps(20_261_215);
    vec![
        ("glyphs", glyph_page(font, &mut steps), fonts.clone()),
        ("rects", rect_page(&mut steps), FontDb::new()),
        ("straight paths", line_page(&mut steps), FontDb::new()),
        ("curved paths", curve_page(&mut steps), FontDb::new()),
        ("images", image_page(&mut steps), FontDb::new()),
        ("gradients", gradient_page(&mut steps), FontDb::new()),
        ("tilings", tiling_page(&mut steps), FontDb::new()),
        ("groups and clips", group_page(&mut steps), FontDb::new()),
        (
            "glyphs in clips",
            clipped_glyph_page(font, &mut steps),
            fonts,
        ),
    ]
}

#[test]
fn each_region_has_the_pixels_of_the_page_drawn_whole() {
    // One rasterizer draws every region, so that its buffers and caches carry from one to the
    // next, as in a viewer.
    let mut rasterizer = Rasterizer::new();
    for (kind, page, fonts) in pages() {
        let whole = render_page(&page, &fonts, DPI).expect("the page").value;
        for (name, region) in regions((whole.width(), whole.height())) {
            let tile = rasterizer
                .render_region(&page, &fonts, region, DPI)
                .expect("the region")
                .value;
            assert_eq!((tile.width(), tile.height()), (region.width, region.height));
            let (largest, pixels) = difference(&tile, &whole, region);
            assert_eq!(
                (largest, pixels),
                (0, 0),
                "{kind}, {name} at {region:?}: a channel differs by up to {largest} in {pixels} pixels"
            );
        }
    }
}
