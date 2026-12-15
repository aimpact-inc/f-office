//! Tests that draw pages with rectangles, paths, images and glyphs from Carlito.

use f_office_fonts::{FontDb, FontId, OutlineError};
use f_office_paint::testing::{CARLITO, carlito, encoded, image_item, page, pt, rect};
use f_office_paint::{
    Clip, FillRule, Glyph, GlyphRun, Image, ImageFault, ImageFormat, ImageItem, Item, Join,
    Orientation, Outline, Page, PathCommand, PathItem, Point, Rect, Rgb, TilingItem, Turn,
};

/// A page `width` by `height` with `items`, in a portrait section.
const fn sized(width: Length, height: Length, items: Vec<Item>) -> Page {
    Page::new(width, height, Orientation::Portrait, items)
}
use f_office_units::Length;

use super::render::check_pixels;
use super::{Pixmap, RasterError, Warning, page_size, render_page as render_warned};

const WHITE: [u8; 4] = [255, 255, 255, 255];

/// No painted pixels.
const NOTHING: [(u32, u32); 0] = [];

/// The glyph of "H" in Carlito, whose outline spans x 140 to 1136 and y 0 to 1314 of 2048 units.
const CARLITO_H: u32 = 15;

/// The page image without its warnings, for the tests that do not read them.
fn render_page(page: &Page, fonts: &FontDb, dpi: u32) -> Result<Pixmap, RasterError> {
    render_warned(page, fonts, dpi).map(|drawn| drawn.value)
}

/// A run of glyphs at `size` points, each with its origin in points.
fn run(font: FontId, size: i32, color: Rgb, glyphs: &[(u32, i32, i32)]) -> Item {
    Item::Glyphs(GlyphRun {
        font,
        size: pt(size),
        color,
        text: String::new(),
        glyphs: glyphs
            .iter()
            .map(|&(id, x, y)| Glyph {
                id,
                x: pt(x),
                y: pt(y),
                text_start: 0,
                text_end: 0,
            })
            .collect(),
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    })
}

fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * pixmap.width() + x) * 4) as usize;
    pixmap.data()[at..at + 4].try_into().unwrap()
}

/// Returns the position of every pixel that is not white.
fn painted(pixmap: &Pixmap) -> Vec<(u32, u32)> {
    let positions = (0..pixmap.height()).flat_map(|y| (0..pixmap.width()).map(move |x| (x, y)));
    positions
        .filter(|&(x, y)| pixel(pixmap, x, y) != WHITE)
        .collect()
}

/// Returns the number of pixels that black covers more than half of: each of red, green and
/// blue below half of white. The tests that count it draw in black.
fn ink(pixmap: &Pixmap) -> usize {
    (pixmap.data().as_chunks::<4>().0.iter())
        .filter(|pixel| pixel[..3].iter().all(|&value| 2 * u16::from(value) < 255))
        .count()
}

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const TEAL: Rgb = Rgb {
    r: 10,
    g: 120,
    b: 130,
};

#[test]
fn draws_a_white_page() {
    let fonts = FontDb::new();
    let pixmap = render_page(&page(2, 1, vec![]), &fonts, 72).unwrap();
    assert_eq!(pixmap, Pixmap::new(2, 1, [WHITE, WHITE].concat()).unwrap());
}

#[test]
fn page_sizes_round_down_to_whole_pixels() {
    let fonts = FontDb::new();
    let letter = render_page(&page(612, 792, vec![]), &fonts, 144).unwrap();
    assert_eq!((letter.width(), letter.height()), (1224, 1584));
    assert_eq!(letter.data().len(), 1224 * 1584 * 4);

    let wide = sized(Length::from_units(25_400 * 2 - 1), pt(1), vec![]);
    let wide = render_page(&wide, &fonts, 72).unwrap();
    assert_eq!((wide.width(), wide.height()), (1, 1));
}

#[test]
fn reports_the_size_that_it_draws() {
    let fonts = FontDb::new();
    let odd = sized(Length::from_units(25_401), pt(792), vec![]);
    for dpi in [72, 96, 300] {
        let pixmap = render_page(&odd, &fonts, dpi).unwrap();
        assert_eq!(page_size(&odd, dpi), Ok((pixmap.width(), pixmap.height())));
    }
    assert_eq!(page_size(&odd, 72), Ok((1, 792)));
    assert_eq!(
        page_size(&page(10, -1, vec![]), 72),
        Err(RasterError::PageSize)
    );
    assert_eq!(
        page_size(&page(-1, 10, vec![]), 72),
        Err(RasterError::PageSize)
    );
}

#[test]
fn a_page_without_area_has_no_pixels() {
    let (fonts, font) = carlito().unwrap();
    for (width, height) in [(0_u16, 10_u16), (10, 0), (0, 0)] {
        let items = vec![
            rect(0, 0, 5, 5, RED),
            run(font, 10, RED, &[(CARLITO_H, 0, 8)]),
        ];
        let empty = page(width.into(), height.into(), items);
        let pixmap = render_page(&empty, &fonts, 72).unwrap();
        assert_eq!(
            (pixmap.width(), pixmap.height()),
            (width.into(), height.into())
        );
        assert_eq!(pixmap.data(), [] as [u8; 0]);
    }
}

#[test]
fn rejects_page_sizes_that_cannot_be_drawn() {
    let fonts = FontDb::new();
    let draw = |page: &Page, dpi| render_page(page, &fonts, dpi).map(|pixmap| pixmap.width());
    assert_eq!(draw(&page(-1, 10, vec![]), 72), Err(RasterError::PageSize));
    assert_eq!(draw(&page(10, -1, vec![]), 72), Err(RasterError::PageSize));
    for (width, height) in [(32_769, 1), (1, 32_769), (65_536, 1)] {
        let pixmap = draw(&page(width, height, vec![]), 72);
        assert_eq!(pixmap, Err(RasterError::PageSize));
    }
    assert_eq!(draw(&page(32_768, 1, vec![]), 72), Ok(32_768));
    let huge = sized(Length::from_units(i64::MAX), pt(1), vec![]);
    assert_eq!(draw(&huge, 2), Err(RasterError::PageSize));
}

/// A page whose image would have more than `MAX_PIXELS` pixels is refused before its pixels are
/// allocated, though each side is within the longest side; `page_size` still gives its size.
#[test]
fn refuses_a_page_image_of_more_than_the_most_pixels() {
    let fonts = FontDb::new();
    let draw = |page: &Page| render_page(page, &fonts, 72).map(|pixmap| pixmap.width());
    let too_many = |width, height| Err(RasterError::TooManyPixels { width, height });
    let over = page(8_192, 8_193, vec![]);
    assert_eq!(draw(&over), too_many(8_192, 8_193));
    assert_eq!(page_size(&over, 72), Ok((8_192, 8_193)));
    assert_eq!(
        draw(&page(32_768, 32_768, vec![])),
        too_many(32_768, 32_768)
    );
    assert_eq!(check_pixels(8_192, 8_192), Ok(()));
    assert_eq!(check_pixels(4_096, 16_384), Ok(()));
    let error = RasterError::TooManyPixels {
        width: 65_535,
        height: 65_535,
    };
    assert_eq!(check_pixels(u16::MAX, u16::MAX), Err(error));
}

#[test]
fn items_far_outside_the_page_draw_nothing() {
    let (fonts, font) = carlito().unwrap();
    let far = 1_000_000_000;
    let items = vec![
        rect(far, far, 10, 10, RED),
        rect(-far, -far, 10, 10, RED),
        run(
            font,
            100,
            RED,
            &[(CARLITO_H, far, far), (CARLITO_H, -far, -far)],
        ),
    ];
    let pixmap = render_page(&page(20, 20, items), &fonts, 72).unwrap();
    assert_eq!(painted(&pixmap), NOTHING);
}

#[test]
fn fills_the_pixels_of_a_rect() {
    let fonts = FontDb::new();
    let pixmap = render_page(&page(10, 10, vec![rect(2, 3, 4, 5, TEAL)]), &fonts, 72).unwrap();
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let inside = (2..6).contains(&x) && (3..8).contains(&y);
        let expected = if inside { [10, 120, 130, 255] } else { WHITE };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

#[test]
fn fills_a_path_with_the_color_of_its_gradient_at_each_pixels_centre() {
    use f_office_paint::{GradientItem, GradientStop};
    let at = |x, y| Point { x: pt(x), y: pt(y) };
    let gray = |v| Rgb { r: v, g: v, b: v };
    // A path 10 by 2 pixels at 72 dpi, whose gradient runs from black at x 0 to a gray of 200
    // at x 5: the pixels past x 5 take the gray of the end.
    let outline = vec![
        PathCommand::MoveTo(at(0, 1)),
        PathCommand::LineTo(at(10, 1)),
        PathCommand::LineTo(at(10, 3)),
        PathCommand::LineTo(at(0, 3)),
        PathCommand::Close,
    ];
    let stops = vec![
        GradientStop::new(GradientStop::START, gray(0)),
        GradientStop::new(GradientStop::END, gray(200)),
    ];
    let gradient = GradientItem::new(outline, FillRule::NonZero, (at(0, 0), at(5, 0)), stops);
    let fonts = FontDb::new();
    let pixmap = render_page(&page(12, 4, vec![Item::Gradient(gradient)]), &fonts, 72).unwrap();
    for (x, y) in (0..4).flat_map(|y| (0..12).map(move |x| (x, y))) {
        let expected = match x {
            _ if !(1..3).contains(&y) => WHITE,
            0..5 => {
                let v = [20, 60, 100, 140, 180][x as usize];
                [v, v, v, 255]
            }
            5..10 => [200, 200, 200, 255],
            _ => WHITE,
        };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

/// A square path of 10 by 10 points filled with a radial gradient from black at the circle
/// `start` to a gray of 200 at the circle `end`, each a centre in points and a radius, drawn at
/// 72 dpi on a page of 10 by 10 pixels.
fn radial_square(start: ((i32, i32), i32), end: ((i32, i32), i32)) -> Pixmap {
    use f_office_paint::{GradientItem, GradientStop};
    let at = |(x, y): (i32, i32)| Point { x: pt(x), y: pt(y) };
    let gray = |v| Rgb { r: v, g: v, b: v };
    let outline = vec![
        PathCommand::MoveTo(at((0, 0))),
        PathCommand::LineTo(at((10, 0))),
        PathCommand::LineTo(at((10, 10))),
        PathCommand::LineTo(at((0, 10))),
        PathCommand::Close,
    ];
    let stops = vec![
        GradientStop::new(GradientStop::START, gray(0)),
        GradientStop::new(GradientStop::END, gray(200)),
    ];
    let gradient = GradientItem::radial(
        outline,
        FillRule::NonZero,
        (at(start.0), pt(start.1)),
        (at(end.0), pt(end.1)),
        stops,
    );
    render_page(
        &page(10, 10, vec![Item::Gradient(gradient)]),
        &FontDb::new(),
        72,
    )
    .unwrap()
}

/// The gray of the gradient of [`radial_square`] at `fraction` of the way from its start to
/// its end: its place in millionths, rounded, and the gray in proportion, rounded half up.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the place is clamped to the gradient's millionths"
)]
fn radial_gray(fraction: f64) -> [u8; 4] {
    let place = (fraction * 1e6).round().clamp(0.0, 1e6) as i64;
    let v = u8::try_from((place * 200 + 500_000) / 1_000_000).unwrap();
    [v, v, v, 255]
}

#[test]
fn fills_a_path_with_the_color_of_the_circle_through_each_pixels_centre() {
    // Circles about the page's centre grow from a point to a radius of 5 pt: the place of a
    // pixel is its centre's distance from the page's centre over 5, and the corners lie past
    // the last circle and take its color.
    let pixmap = radial_square(((5, 5), 0), ((5, 5), 5));
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let distance = (f64::from(x) + 0.5 - 5.0).hypot(f64::from(y) + 0.5 - 5.0);
        assert_eq!(
            pixel(&pixmap, x, y),
            radial_gray(distance / 5.0),
            "pixel {x}, {y}"
        );
    }
}

#[test]
fn takes_the_last_circle_through_a_pixel_and_leaves_out_pixels_that_no_circle_passes() {
    // Circles of 1 pt whose centres run from x 2 to x 8 at y 5 sweep the band from y 4 to y 6:
    // a pixel in the band takes the last circle through its centre, before the start the first
    // stop's color, and a pixel outside the band shows nothing.
    let pixmap = radial_square(((2, 5), 1), ((8, 5), 1));
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let across = f64::from(y) + 0.5 - 5.0;
        let expected = if across.abs() > 1.0 {
            WHITE
        } else {
            let fraction = (f64::from(x) + 0.5 - 2.0 + (1.0 - across * across).sqrt()) / 6.0;
            radial_gray(fraction)
        };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

#[test]
fn fills_the_items_of_a_group_only_inside_its_clip_and_ends_the_clip_after_them() {
    // A glyph above the page comes first, so that its own transform is the context's when
    // the clip starts.
    let (fonts, font) = carlito().unwrap();
    let before = run(font, 10, RED, &[(CARLITO_H, 0, -20)]);
    let clip = f_office_paint::GroupClip::rect(pt(3), pt(4), pt(2), pt(3));
    let group = Item::Group(f_office_paint::Group {
        items: vec![rect(2, 3, 4, 5, TEAL)],
        clip: Some(clip),
        places: f_office_paint::GroupPlaces::Own,
        opacity: f_office_paint::Opacity::FULL,
    });
    let after = rect(8, 8, 1, 1, TEAL);
    let pixmap = render_page(&page(10, 10, vec![before, group, after]), &fonts, 72).unwrap();
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let inside = (3..5).contains(&x) && (4..7).contains(&y) || (x, y) == (8, 8);
        let expected = if inside { [10, 120, 130, 255] } else { WHITE };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

#[test]
fn lays_a_groups_items_over_the_page_at_its_opacity_as_one_picture() {
    // Black from x 0 to 5, then a group at 40% of two red squares from 1 to 7 and from 3 to 9:
    // the red shows once where they overlap, over black where black lies under it and over
    // white elsewhere.
    let fonts = FontDb::new();
    let group = Item::Group(f_office_paint::Group::at_opacity(
        vec![rect(1, 0, 6, 10, RED), rect(3, 0, 6, 10, RED)],
        f_office_paint::Opacity::clamped(40_000),
    ));
    let items = vec![rect(0, 0, 5, 10, Rgb::BLACK), group];
    let pixmap = render_page(&page(10, 10, items), &fonts, 72).unwrap();
    for x in 0..10 {
        let expected = match x {
            0 => [0, 0, 0, 255],
            1..=4 => [102, 0, 0, 255],
            5..=8 => [255, 153, 153, 255],
            _ => WHITE,
        };
        let drawn = pixel(&pixmap, x, 5);
        let near = drawn.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "pixel {x}: {drawn:?}, not within 1 of {expected:?}");
    }
}

#[test]
fn clips_a_group_to_a_path_by_the_clips_fill_rule() {
    // The clip holds the square from 1 to 9 and the square from 3 to 7, drawn the same way
    // round: the even-odd rule keeps only the ring between them, the nonzero rule all of it.
    let fonts = FontDb::new();
    let square = |from: i32, to: i32| {
        let at = |x: i32, y: i32| Point { x: pt(x), y: pt(y) };
        [
            PathCommand::MoveTo(at(from, from)),
            PathCommand::LineTo(at(to, from)),
            PathCommand::LineTo(at(to, to)),
            PathCommand::LineTo(at(from, to)),
            PathCommand::Close,
        ]
    };
    let clipped = |fill_rule: FillRule| {
        let commands = square(1, 9).into_iter().chain(square(3, 7)).collect();
        let group = Item::Group(f_office_paint::Group {
            items: vec![rect(0, 0, 10, 10, TEAL)],
            clip: Some(f_office_paint::GroupClip {
                commands,
                fill_rule,
            }),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        });
        render_page(&page(10, 10, vec![group]), &fonts, 72).unwrap()
    };
    let (ring, whole) = (clipped(FillRule::EvenOdd), clipped(FillRule::NonZero));
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let in_outer = (1..9).contains(&x) && (1..9).contains(&y);
        let in_inner = (3..7).contains(&x) && (3..7).contains(&y);
        let color = |inside: bool| if inside { [10, 120, 130, 255] } else { WHITE };
        assert_eq!(
            pixel(&ring, x, y),
            color(in_outer && !in_inner),
            "ring {x}, {y}"
        );
        assert_eq!(pixel(&whole, x, y), color(in_outer), "whole {x}, {y}");
    }
}

#[test]
fn gives_a_pixel_at_a_rectangle_clips_edge_the_coverage_of_the_overlap() {
    // A line 1.5 pt high whose top is at 10.5 pt, in a clip whose top is at 10.5 pt, at 72 dpi:
    // in row 10 the line and the clip each cover the lower half, and their overlap is that
    // half. A mask would multiply the two coverages and give a quarter.
    let fonts = FontDb::new();
    let half = |halves: i64| Length::from_units(halves * Length::UNITS_PER_POINT / 2);
    let at = |x: i64, y: i64| Point {
        x: half(x),
        y: half(y),
    };
    let line = [
        Item::Rect(Rect {
            x: pt(0),
            y: half(21),
            width: pt(10),
            height: half(3),
            color: TEAL,
        }),
        Item::Path(PathItem {
            commands: vec![
                PathCommand::MoveTo(at(0, 21)),
                PathCommand::LineTo(at(20, 21)),
                PathCommand::LineTo(at(20, 24)),
                PathCommand::LineTo(at(0, 24)),
                PathCommand::Close,
            ],
            color: TEAL,
            fill_rule: FillRule::NonZero,
        }),
    ];
    for item in line {
        let group = Item::Group(f_office_paint::Group {
            items: vec![item],
            clip: Some(f_office_paint::GroupClip::rect(
                pt(0),
                half(21),
                pt(10),
                pt(10),
            )),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        });
        let pixmap = render_page(&page(10, 20, vec![group]), &fonts, 72).unwrap();
        // Half of the teal over white: 255 - (255 - 10) / 2 = 132.5 in the red channel.
        let [red, ..] = pixel(&pixmap, 5, 10);
        assert!((128..=137).contains(&red), "row 10 red {red}");
        assert_eq!(pixel(&pixmap, 5, 11), TEAL_PIXEL);
        assert_eq!(pixel(&pixmap, 5, 9), WHITE);
    }
}

#[test]
fn gives_a_pixel_at_a_rectangle_clips_edge_the_coverage_of_the_overlap_of_nested_outlines() {
    // Two squares drawn the same way round, the smaller inside the larger, both reaching past a
    // clip's top at 2.5 pt and its left side at 20.5 pt, at 72 dpi: the clip keeps half of
    // each pixel of row 2 and of column 20. The even-odd path fills the ring between the squares
    // and leaves the inner square open; the nonzero path fills the outer square once. So a pixel
    // of row 2 or column 20 over the inner square gets nothing from the even-odd path and half
    // from the nonzero path, and a pixel there over the ring half from both.
    let fonts = FontDb::new();
    let half = |halves: i32| Length::from_units(i64::from(halves) * Length::UNITS_PER_POINT / 2);
    let nested = || [square(0, 0, 10, true), square(3, 1, 4, true)].concat();
    let below = |rule| path(nested(), RED, rule);
    let beside = |rule| {
        let turned = |p: Point| Point {
            x: p.y + pt(18),
            y: p.x + pt(20),
        };
        let commands = nested().into_iter().map(|command| match command {
            PathCommand::MoveTo(p) => PathCommand::MoveTo(turned(p)),
            PathCommand::LineTo(p) => PathCommand::LineTo(turned(p)),
            other => other,
        });
        path(commands.collect(), RED, rule)
    };
    let clipped = |item| {
        Item::Group(f_office_paint::Group {
            items: vec![item],
            clip: Some(f_office_paint::GroupClip::rect(
                pt(0),
                half(5),
                pt(40),
                pt(40),
            )),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })
    };
    let left_cut = |item| {
        Item::Group(f_office_paint::Group {
            items: vec![item],
            clip: Some(f_office_paint::GroupClip::rect(
                half(41),
                pt(0),
                pt(20),
                pt(40),
            )),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })
    };
    let half_red = |[red, green, blue, alpha]: [u8; 4]| {
        red == 255 && (126..=129).contains(&green) && green == blue && alpha == 255
    };
    for (rule, inner) in [(FillRule::EvenOdd, false), (FillRule::NonZero, true)] {
        let items = vec![clipped(below(rule)), left_cut(beside(rule))];
        let pixmap = render_page(&page(40, 40, items), &fonts, 72).unwrap();
        for (ring, over_inner, whole) in [((1, 2), (5, 2), (5, 3)), ((20, 21), (20, 25), (21, 25))]
        {
            assert!(
                half_red(pixel(&pixmap, ring.0, ring.1)),
                "{rule:?} ring {ring:?}"
            );
            let over = pixel(&pixmap, over_inner.0, over_inner.1);
            assert!(
                if inner { half_red(over) } else { over == WHITE },
                "{rule:?} over the inner square {over_inner:?}: {over:?}"
            );
            let full = pixel(&pixmap, whole.0, whole.1);
            assert_eq!(
                full,
                if inner { [255, 0, 0, 255] } else { WHITE },
                "{rule:?} {whole:?}"
            );
        }
    }
}

#[test]
fn keeps_each_pixel_away_from_a_rectangle_clips_edge_as_the_whole_path_draws_it() {
    // A circle of curves, cut at y = 25.5 by a rectangle clip: below row 25 every pixel is the
    // pixel of the circle without the clip, because the cut keeps the rasterizer's own lines.
    let fonts = FontDb::new();
    let at = |x: i32, y: i32| Point { x: pt(x), y: pt(y) };
    let circle = Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(at(50, 30)),
            PathCommand::CubicTo(at(50, 41), at(41, 50), at(30, 50)),
            PathCommand::CubicTo(at(19, 50), at(10, 41), at(10, 30)),
            PathCommand::CubicTo(at(10, 19), at(19, 10), at(30, 10)),
            PathCommand::CubicTo(at(41, 10), at(50, 19), at(50, 30)),
            PathCommand::Close,
        ],
        color: TEAL,
        fill_rule: FillRule::NonZero,
    });
    let half = Length::from_units(51 * Length::UNITS_PER_POINT / 2);
    let group = Item::Group(f_office_paint::Group {
        items: vec![circle.clone()],
        clip: Some(f_office_paint::GroupClip::rect(pt(0), half, pt(60), pt(30))),
        places: f_office_paint::GroupPlaces::Own,
        opacity: f_office_paint::Opacity::FULL,
    });
    let whole = render_page(&page(60, 60, vec![circle]), &fonts, 72).unwrap();
    let cut = render_page(&page(60, 60, vec![group]), &fonts, 72).unwrap();
    for y in 26..60 {
        for x in 0..60 {
            assert_eq!(pixel(&cut, x, y), pixel(&whole, x, y), "pixel ({x}, {y})");
        }
    }
    for x in 0..60 {
        assert_eq!(pixel(&cut, x, 24), WHITE, "pixel ({x}, 24)");
    }
}

#[test]
fn non_cutting_rectangle_clip_sides_do_not_alter_overlapping_subpaths() {
    // Two overlapping NonZero quads whose left, right, and bottom edges land on fractional pixels
    // (x = 10.2..20.4, y = 10.0..20.6). An outer clip cuts only the top edge (y = 11.5); adding
    // an inner clip that holds the whole path (x = 10.1..20.7, y = 9.8..20.8) must not change any
    // pixel along the uncut sides, even though its edges share pixels with the overlapping quads.
    let fonts = FontDb::new();
    let tenths = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT / 10);
    let quad = |x0, y0, x1, y1| {
        let p = |x, y| Point {
            x: tenths(x),
            y: tenths(y),
        };
        [
            PathCommand::MoveTo(p(x0, y0)),
            PathCommand::LineTo(p(x1, y0)),
            PathCommand::LineTo(p(x1, y1)),
            PathCommand::LineTo(p(x0, y1)),
            PathCommand::Close,
        ]
    };
    let mut commands = Vec::new();
    commands.extend(quad(102, 100, 204, 206));
    commands.extend(quad(102, 120, 204, 206));
    let item = Item::Path(PathItem {
        commands,
        color: Rgb::BLACK,
        fill_rule: FillRule::NonZero,
    });
    let outer_clip =
        f_office_paint::GroupClip::rect(tenths(0), tenths(115), tenths(400), tenths(200));
    let inner_clip =
        f_office_paint::GroupClip::rect(tenths(101), tenths(98), tenths(106), tenths(110));
    let wrap = |clip, items| {
        Item::Group(f_office_paint::Group {
            items,
            clip: Some(clip),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })
    };
    let without_inner = render_page(
        &page(40, 40, vec![wrap(outer_clip.clone(), vec![item.clone()])]),
        &fonts,
        72,
    )
    .unwrap();
    let with_inner = render_page(
        &page(
            40,
            40,
            vec![wrap(outer_clip, vec![wrap(inner_clip, vec![item])])],
        ),
        &fonts,
        72,
    )
    .unwrap();
    assert_eq!(with_inner.data(), without_inner.data());
}

#[test]
fn scales_with_the_resolution() {
    let fonts = FontDb::new();
    let pixmap = render_page(&page(10, 10, vec![rect(2, 3, 4, 5, TEAL)]), &fonts, 144).unwrap();
    let painted = painted(&pixmap);
    assert_eq!(painted.len(), 8 * 10);
    assert_eq!(painted.first(), Some(&(4, 6)));
    assert_eq!(painted.last(), Some(&(11, 15)));
}

#[test]
fn fills_a_rect_with_a_negative_size() {
    let fonts = FontDb::new();
    let normal = render_page(&page(10, 10, vec![rect(2, 3, 4, 5, TEAL)]), &fonts, 72).unwrap();
    let flipped = render_page(&page(10, 10, vec![rect(6, 8, -4, -5, TEAL)]), &fonts, 72).unwrap();
    assert_eq!(normal, flipped);
}

#[test]
fn later_items_paint_over_earlier_ones() {
    let fonts = FontDb::new();
    let items = vec![rect(0, 0, 4, 4, TEAL), rect(2, 2, 4, 4, RED)];
    let pixmap = render_page(&page(8, 8, items), &fonts, 72).unwrap();
    assert_eq!(pixel(&pixmap, 1, 1), [10, 120, 130, 255]);
    assert_eq!(pixel(&pixmap, 3, 3), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 5, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 7, 7), WHITE);
}

#[test]
fn draws_a_glyph_inside_its_outline_box() {
    let (fonts, font) = carlito().unwrap();
    // At 100 pt and 72 dpi, one font unit is 100 / 2048 pixels. The baseline starts at (50, 150),
    // so the outline box spans x 56.8 to 105.5 and y 85.8 to 150.
    let items = vec![run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 150)])];
    let pixmap = render_page(&page(200, 200, items), &fonts, 72).unwrap();
    for (x, y) in painted(&pixmap) {
        assert!(
            (56..=105).contains(&x) && (85..150).contains(&y),
            "pixel {x}, {y}"
        );
    }
    // The left stem starts at x 140 units, which is 56.8 pixels.
    assert_eq!(pixel(&pixmap, 60, 120), [0, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 55, 120), WHITE);
    assert!(ink(&pixmap) > 500);
}

#[test]
fn leans_each_glyph_of_a_slanted_run_about_its_origin() {
    let (fonts, font) = carlito().unwrap();
    let upright = run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 150)]);
    let mut slanted = upright.clone();
    if let Item::Glyphs(glyphs) = &mut slanted {
        // A step up the glyph goes a third of the step to the right.
        glyphs.turn = Some(Turn {
            xx: Turn::SCALE,
            yx: 0,
            xy: -333_333,
            yy: Turn::SCALE,
        });
    }
    let upright = render_page(&page(200, 200, vec![upright]), &fonts, 72).unwrap();
    let slanted = render_page(&page(200, 200, vec![slanted]), &fonts, 72).unwrap();
    // The left stem spans x 56.8 to about 65.6 upright. On the baseline it stays there; 62
    // pixels up it lies 20.7 pixels to the right.
    assert_eq!(pixel(&slanted, 60, 148), [0, 0, 0, 255]);
    assert_eq!(pixel(&upright, 60, 88), [0, 0, 0, 255]);
    assert_eq!(pixel(&slanted, 60, 88), WHITE);
    assert_eq!(pixel(&slanted, 81, 88), [0, 0, 0, 255]);
    // The slant keeps the area of the ink: the sum of each pixel's coverage, since a slanted
    // edge covers more pixels in part.
    let coverage = |pixmap: &Pixmap| -> u64 {
        (pixmap.data().as_chunks::<4>().0.iter())
            .flat_map(|pixel| &pixel[..3])
            .map(|&value| u64::from(255 - value))
            .sum()
    };
    let (before, after) = (coverage(&upright), coverage(&slanted));
    assert!(before.abs_diff(after) * 50 < before, "{before} {after}");
}

#[test]
fn draws_glyphs_in_the_color_of_their_run() {
    let (fonts, font) = carlito().unwrap();
    let items = vec![run(font, 100, RED, &[(CARLITO_H, 50, 150)])];
    let pixmap = render_page(&page(200, 200, items), &fonts, 72).unwrap();
    assert_eq!(pixel(&pixmap, 60, 120), [255, 0, 0, 255]);
}

#[test]
fn gives_a_glyph_at_a_rectangle_clips_edge_the_coverage_of_the_overlap() {
    // At 108 dpi a point is 1.5 pixels, so the baseline at 101 pt lies at 151.5 pixels, and
    // the stem of "H" covers the upper half of row 151. A clip whose bottom is the baseline
    // covers the same half, and the overlap is that half; a mask would multiply the two
    // coverages and give a quarter. At 205 font units across, x 90 lies inside the left stem.
    let (fonts, font) = carlito().unwrap();
    let glyph = || run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 101)]);
    let clipped = Item::Group(f_office_paint::Group {
        items: vec![glyph()],
        clip: Some(f_office_paint::GroupClip::rect(
            pt(0),
            pt(0),
            pt(200),
            pt(101),
        )),
        places: f_office_paint::GroupPlaces::Own,
        opacity: f_office_paint::Opacity::FULL,
    });
    let whole = render_page(&page(200, 200, vec![glyph()]), &fonts, 108).unwrap();
    let cut = render_page(&page(200, 200, vec![clipped]), &fonts, 108).unwrap();
    let [edge, ..] = pixel(&whole, 90, 151);
    assert!(
        (120..=136).contains(&edge),
        "row 151 of the whole glyph {edge}"
    );
    assert_eq!(pixel(&cut, 90, 151), pixel(&whole, 90, 151));
    assert_eq!(pixel(&cut, 90, 150), [0, 0, 0, 255]);
    // The clip cuts nothing that its rectangle holds.
    assert_eq!(painted(&cut), painted(&whole));
}

#[test]
fn leaves_out_a_glyph_outside_its_rectangle_clip_and_cuts_one_across_its_edge() {
    // Two "H" side by side; the clip ends between them, at 100 pt, and halves nothing.
    let (fonts, font) = carlito().unwrap();
    let pair = || {
        run(
            font,
            100,
            Rgb::BLACK,
            &[(CARLITO_H, 30, 150), (CARLITO_H, 110, 150)],
        )
    };
    let group = |width: i32| {
        Item::Group(f_office_paint::Group {
            items: vec![pair()],
            clip: Some(f_office_paint::GroupClip::rect(
                pt(0),
                pt(0),
                pt(width),
                pt(200),
            )),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })
    };
    let first = render_page(
        &page(
            200,
            200,
            vec![run(font, 100, Rgb::BLACK, &[(CARLITO_H, 30, 150)])],
        ),
        &fonts,
        72,
    )
    .unwrap();
    let kept = render_page(&page(200, 200, vec![group(100)]), &fonts, 72).unwrap();
    assert_eq!(painted(&kept), painted(&first));
    // A clip through the second glyph's left stem keeps the stem's part inside it.
    let across = render_page(&page(200, 200, vec![group(122)]), &fonts, 72).unwrap();
    assert!(ink(&across) > ink(&first));
    assert!(painted(&across).iter().all(|&(x, _)| x < 122));
}

#[test]
fn strokes_the_outline_of_each_glyph_over_its_fill() {
    let (fonts, font) = carlito().unwrap();
    let outlined = |width: Length| {
        let mut item = run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 150)]);
        if let Item::Glyphs(glyphs) = &mut item {
            glyphs.outline = Some(Outline {
                width,
                color: RED,
                join: Join::Round,
            });
        }
        render_page(&page(200, 200, vec![item]), &fonts, 72).unwrap()
    };
    // A line of 4 pixels is centered on the left edge of the stem at x 56.8, so it covers
    // x 54.8 to 58.8, and the fill shows to its right.
    let pixmap = outlined(pt(4));
    assert_eq!(pixel(&pixmap, 55, 100), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 57, 100), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 60, 100), [0, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 53, 100), WHITE);
    // A line without width draws nothing.
    let plain = render_page(
        &page(
            200,
            200,
            vec![run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 150)])],
        ),
        &fonts,
        72,
    )
    .unwrap();
    assert_eq!(outlined(Length::ZERO).data(), plain.data());
}

#[test]
fn masks_the_line_along_the_outlines_only_when_the_clip_cuts_a_glyph() {
    let (fonts, font) = carlito().unwrap();
    let clipped = |left: i32| {
        let mut item = run(font, 100, Rgb::BLACK, &[(CARLITO_H, 50, 150)]);
        if let Item::Glyphs(glyphs) = &mut item {
            glyphs.outline = Some(Outline {
                width: pt(4),
                color: RED,
                join: Join::Round,
            });
        }
        let group = Item::Group(f_office_paint::Group {
            items: vec![item],
            clip: Some(f_office_paint::GroupClip::rect(
                pt(left),
                pt(0),
                pt(200 - left),
                pt(200),
            )),
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        });
        render_page(&page(200, 200, vec![group]), &fonts, 72).unwrap()
    };
    // The stem's left edge lies at x 56.8, and its line covers x 54.8 to 58.8. A clip from
    // x 56 holds the glyph, so the line is drawn whole, past the clip's edge.
    assert_eq!(pixel(&clipped(56), 55, 100), [255, 0, 0, 255]);
    // A clip from x 58 cuts the stem, and masks the line too.
    let cut = clipped(58);
    assert_eq!(pixel(&cut, 55, 100), WHITE);
    assert_eq!(pixel(&cut, 60, 100), [0, 0, 0, 255]);
}

#[test]
fn draws_each_glyph_at_its_own_origin() {
    let (fonts, font) = carlito().unwrap();
    let one = vec![run(font, 100, Rgb::BLACK, &[(CARLITO_H, 0, 100)])];
    let two = vec![run(
        font,
        100,
        Rgb::BLACK,
        &[(CARLITO_H, 0, 100), (CARLITO_H, 100, 100)],
    )];
    let one = render_page(&page(200, 100, one), &fonts, 72).unwrap();
    let two = render_page(&page(200, 100, two), &fonts, 72).unwrap();
    assert_eq!(ink(&two), 2 * ink(&one));
    assert_eq!(pixel(&two, 110, 70), [0, 0, 0, 255]);
}

/// A glyph draws the pixels of its outline filled as a path, each point put on the page at the
/// glyph's place and rounded to the nearest half-EMU there, as a reader of a PDF gives a glyph
/// that it reads.
#[test]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "the points of one glyph near the page's corner are exact in f64 and fit i64"
)]
fn draws_a_glyph_with_each_point_of_its_outline_on_a_half_emu() {
    let (fonts, font) = carlito().unwrap();
    let (size, y) = (pt(11), pt(100));
    let glyph = Glyph {
        id: CARLITO_H,
        x: pt(72) + Length::from_units(7),
        y,
        text_start: 0,
        text_end: 0,
    };
    let across = glyph.x.units() as f64;
    let glyphs = Item::Glyphs(GlyphRun {
        font,
        size,
        color: Rgb::BLACK,
        text: String::new(),
        glyphs: vec![glyph],
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    });
    let scale = size.units() as f64 / 2048.0;
    let on_page = |point: f_office_fonts::Point| Point {
        x: Length::from_units((across + f64::from(point.x) * scale).round() as i64),
        y: Length::from_units((y.units() as f64 - f64::from(point.y) * scale).round() as i64),
    };
    let commands = fonts
        .outline(font, CARLITO_H)
        .unwrap()
        .into_iter()
        .map(|command| match command {
            f_office_fonts::PathCommand::MoveTo(a) => PathCommand::MoveTo(on_page(a)),
            f_office_fonts::PathCommand::LineTo(a) => PathCommand::LineTo(on_page(a)),
            f_office_fonts::PathCommand::QuadTo(a, b) => {
                PathCommand::QuadTo(on_page(a), on_page(b))
            }
            f_office_fonts::PathCommand::CubicTo(a, b, c) => {
                PathCommand::CubicTo(on_page(a), on_page(b), on_page(c))
            }
            f_office_fonts::PathCommand::Close => PathCommand::Close,
        })
        .collect();
    let path = Item::Path(PathItem {
        commands,
        color: Rgb::BLACK,
        fill_rule: FillRule::NonZero,
    });
    let drawn = render_page(&page(200, 200, vec![glyphs]), &fonts, 144).unwrap();
    let read = render_page(&page(200, 200, vec![path]), &fonts, 144).unwrap();
    assert!(ink(&drawn) > 0);
    assert_eq!(drawn.data(), read.data());
}

#[test]
fn glyphs_without_outlines_draw_nothing() {
    let (fonts, font) = carlito().unwrap();
    let items = vec![run(font, 100, Rgb::BLACK, &[(2, 50, 150)])];
    let pixmap = render_page(&page(200, 200, items), &fonts, 72).unwrap();
    assert_eq!(painted(&pixmap), NOTHING);
}

/// A glyph that the font does not have stops the page with the error that the PDF output
/// gives for it, in place of drawing nothing.
#[test]
fn rejects_a_run_with_a_glyph_that_its_font_does_not_have() {
    let (fonts, font) = carlito().unwrap();
    let items = vec![run(
        font,
        100,
        Rgb::BLACK,
        &[(CARLITO_H, 50, 150), (60_000, 100, 150)],
    )];
    assert_eq!(
        render_page(&page(200, 200, items), &fonts, 72),
        Err(RasterError::UnknownGlyph {
            font,
            glyph: 60_000
        })
    );
}

#[test]
fn rejects_a_run_with_an_unknown_font() {
    let (fonts, _) = carlito().unwrap();
    let unknown = FontId::from_index(9);
    let items = vec![run(unknown, 10, Rgb::BLACK, &[(CARLITO_H, 0, 10)])];
    assert_eq!(
        render_page(&page(20, 20, items), &fonts, 72),
        Err(RasterError::UnknownFont(unknown))
    );
}

fn at(x: i32, y: i32) -> Point {
    Point { x: pt(x), y: pt(y) }
}

fn path(commands: Vec<PathCommand>, color: Rgb, fill_rule: FillRule) -> Item {
    Item::Path(PathItem {
        commands,
        color,
        fill_rule,
    })
}

/// The outline of a square, clockwise on the page, with or without a closing command.
fn square(x: i32, y: i32, side: i32, close: bool) -> Vec<PathCommand> {
    let mut commands = vec![
        PathCommand::MoveTo(at(x, y)),
        PathCommand::LineTo(at(x + side, y)),
        PathCommand::LineTo(at(x + side, y + side)),
        PathCommand::LineTo(at(x, y + side)),
    ];
    commands.extend(close.then_some(PathCommand::Close));
    commands
}

#[test]
fn fills_a_path_like_a_rect() {
    let fonts = FontDb::new();
    let draw = |item| render_page(&page(10, 10, vec![item]), &fonts, 144).unwrap();
    let expected = draw(rect(2, 3, 4, 4, TEAL));
    for close in [true, false] {
        let square = path(square(2, 3, 4, close), TEAL, FillRule::NonZero);
        assert_eq!(draw(square), expected, "close: {close}");
    }
}

#[test]
fn fills_a_rect_like_its_path_where_an_edge_covers_half_a_row() {
    // A rule 0.47998 pt high at 50.88 pt from the left and 492.19 pt above the foot of a page
    // 841.92 pt high: its top lies at 698.50008 pixels at 144 dpi, so it covers half of row 698.
    let fonts = FontDb::new();
    let (left, right) = (1_292_352, 12_319_508);
    let (top, bottom) = (8_870_951, 8_883_142);
    let units = |x, y| Point {
        x: Length::from_units(x),
        y: Length::from_units(y),
    };
    let draw = |item| {
        let page = sized(pt(600), Length::from_units(21_384_768), vec![item]);
        render_page(&page, &fonts, 144).unwrap()
    };
    let rect = draw(Item::Rect(Rect {
        x: Length::from_units(left),
        y: Length::from_units(top),
        width: Length::from_units(right - left),
        height: Length::from_units(bottom - top),
        color: Rgb { r: 0, g: 0, b: 0 },
    }));
    let corners = vec![
        PathCommand::MoveTo(units(left, bottom)),
        PathCommand::LineTo(units(right, bottom)),
        PathCommand::LineTo(units(right, top)),
        PathCommand::LineTo(units(left, top)),
        PathCommand::Close,
    ];
    let path = draw(path(corners, Rgb { r: 0, g: 0, b: 0 }, FillRule::EvenOdd));
    let row = |pixmap: &Pixmap| -> Vec<[u8; 4]> {
        (0..pixmap.width()).map(|x| pixel(pixmap, x, 698)).collect()
    };
    let (rect_row, path_row) = (row(&rect), row(&path));
    assert_eq!(
        rect_row, path_row,
        "row 698 at x 200: rect {:?} path {:?}",
        rect_row[200], path_row[200]
    );
    assert_eq!(rect, path);
}

#[test]
fn fills_curves_inside_their_control_points() {
    let fonts = FontDb::new();
    // A dome from (0, 20) over (10, 0) to (20, 20), and a bowl back below the line.
    let commands = vec![
        PathCommand::MoveTo(at(0, 20)),
        PathCommand::QuadTo(at(10, 0), at(20, 20)),
        PathCommand::CubicTo(at(20, 30), at(0, 30), at(0, 20)),
        PathCommand::Close,
    ];
    let item = path(commands, Rgb::BLACK, FillRule::NonZero);
    let pixmap = render_page(&page(20, 30, vec![item]), &fonts, 72).unwrap();
    // The dome reaches y 10 in the middle, and the bowl reaches y 27.5.
    assert_eq!(pixel(&pixmap, 10, 12), [0, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 10, 26), [0, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 10, 8), WHITE);
    assert_eq!(pixel(&pixmap, 10, 29), WHITE);
    assert_eq!(pixel(&pixmap, 1, 12), WHITE);
}

#[test]
fn each_path_uses_its_own_fill_rule() {
    let fonts = FontDb::new();
    let nested = || [square(0, 0, 10, true), square(3, 3, 4, true)].concat();
    let items = vec![
        path(nested(), RED, FillRule::EvenOdd),
        path(
            nested().into_iter().map(|c| shift(c, 20)).collect(),
            RED,
            FillRule::NonZero,
        ),
    ];
    let pixmap = render_page(&page(30, 10, items), &fonts, 72).unwrap();
    assert_eq!(pixel(&pixmap, 1, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 5, 5), WHITE);
    assert_eq!(pixel(&pixmap, 21, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixmap, 25, 5), [255, 0, 0, 255]);
}

/// Moves a command `dx` points to the right.
fn shift(command: PathCommand, dx: i32) -> PathCommand {
    let moved = |p: Point| Point {
        x: p.x.checked_add(pt(dx)).unwrap(),
        y: p.y,
    };
    match command {
        PathCommand::MoveTo(p) => PathCommand::MoveTo(moved(p)),
        PathCommand::LineTo(p) => PathCommand::LineTo(moved(p)),
        other => other,
    }
}

/// Carlito with its `glyf` table under another tag: a face that has its glyphs and their
/// advances but no table of outlines.
fn carlito_without_outlines() -> (FontDb, FontId) {
    let mut data = CARLITO.to_vec();
    let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
    let record = (0..tables)
        .map(|index| 12 + 16 * index)
        .find(|&at| &data[at..at + 4] == b"glyf")
        .unwrap();
    data[record..record + 4].copy_from_slice(b"zzzz");
    let mut fonts = FontDb::new();
    let font = fonts.add_font(data).unwrap()[0];
    (fonts, font)
}

/// A glyph that its font has but gives no outline of is left out with one warning for each
/// font and glyph, however often the page draws it, and the page is drawn.
#[test]
fn leaves_out_a_glyph_without_an_outline_with_one_warning_for_each_glyph() {
    let (fonts, font) = carlito_without_outlines();
    let items = vec![
        run(
            font,
            100,
            Rgb::BLACK,
            &[(CARLITO_H, 0, 150), (3, 60, 150), (CARLITO_H, 120, 150)],
        ),
        run(font, 100, Rgb::BLACK, &[(CARLITO_H, 0, 190)]),
    ];
    let drawn = render_warned(&page(200, 200, items), &fonts, 72).unwrap();
    assert_eq!(painted(&drawn.value), NOTHING);
    let skipped = |glyph| Warning::GlyphSkipped {
        font,
        glyph,
        cause: OutlineError::NoOutlines,
    };
    assert_eq!(
        drawn.warnings.iter().collect::<Vec<_>>(),
        [(&skipped(CARLITO_H), 1), (&skipped(3), 1)]
    );
    assert_eq!(skipped(3).kind(), "raster-glyph-skipped");
    assert_eq!(
        skipped(3).to_string(),
        "glyph 3 of font 0 is left out of the page image: the font has no glyph outlines"
    );
}

#[test]
fn errors_print() {
    assert_eq!(
        RasterError::PageSize.to_string(),
        "the page size cannot be drawn"
    );
    assert_eq!(
        RasterError::UnknownFont(FontId::from_index(3)).to_string(),
        "the font database has no font 3"
    );
    assert_eq!(
        RasterError::UnknownGlyph {
            font: FontId::from_index(3),
            glyph: 7
        }
        .to_string(),
        "font 3 has no glyph 7"
    );
}

/// An opaque image of `width` by `height` pixels in one color.
fn filled(width: u32, height: u32, [r, g, b]: [u8; 3]) -> image::RgbaImage {
    image::RgbaImage::from_pixel(width, height, image::Rgba([r, g, b, 255]))
}

const TEAL_PIXEL: [u8; 4] = [10, 120, 130, 255];

#[test]
fn picture_opacity_multiplies_source_alpha_over_existing_ink_in_a_group() {
    let fonts = FontDb::new();
    let pixels = image::RgbaImage::from_fn(4, 1, |x, _| {
        image::Rgba([0, 0, 0, [0, 64, 128, 255][x as usize]])
    });
    let mut png = encoded(pixels, image::ImageFormat::Png).unwrap();
    png.opacity = f_office_paint::Opacity::clamped(50_000);
    let background = Item::Rect(Rect {
        x: pt(0),
        y: pt(0),
        width: pt(4),
        height: pt(3),
        color: Rgb {
            r: 40,
            g: 100,
            b: 160,
        },
    });
    let list = page(
        4,
        3,
        vec![
            background,
            Item::Group(f_office_paint::Group::new(vec![image_item(
                &png,
                (0, 0, 4, 1),
                None,
            )])),
        ],
    );
    let pixmap = render_page(&list, &fonts, 72).unwrap();
    for (x, expected) in [
        [40, 100, 160, 255],
        [35, 87, 140, 255],
        [30, 75, 120, 255],
        [20, 50, 80, 255],
    ]
    .into_iter()
    .enumerate()
    {
        let actual = pixel(&pixmap, u32::try_from(x).unwrap(), 0);
        for (a, b) in actual.into_iter().zip(expected) {
            assert!(a.abs_diff(b) <= 1, "{x}: {actual:?}");
        }
    }
    assert_eq!(pixel(&pixmap, 0, 2), [40, 100, 160, 255]);
    png.opacity = f_office_paint::Opacity::clamped(0);
    let list = page(4, 1, vec![image_item(&png, (0, 0, 4, 1), None)]);
    let pixmap = render_page(&list, &fonts, 72).unwrap();
    assert!((0..4).all(|x| pixel(&pixmap, x, 0) == WHITE));
}

#[test]
fn draws_an_image_scaled_into_its_rectangle() {
    let fonts = FontDb::new();
    let png = encoded(filled(3, 2, [10, 120, 130]), image::ImageFormat::Png).unwrap();
    let items = vec![image_item(&png, (2, 3, 4, 5), None)];
    let pixmap = render_page(&page(10, 10, items), &fonts, 72).unwrap();
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let inside = (2..6).contains(&x) && (3..8).contains(&y);
        let expected = if inside { TEAL_PIXEL } else { WHITE };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

#[test]
fn keeps_the_first_row_and_column_of_an_image_at_its_top_left() {
    let fonts = FontDb::new();
    // Black in the top left quarter and white elsewhere, stretched to 40 by 60 pixels.
    let corner = image::RgbaImage::from_fn(8, 8, |x, y| {
        let gray = if x < 4 && y < 4 { 0 } else { 255 };
        image::Rgba([gray, gray, gray, 255])
    });
    for encoding in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
        let image = encoded(corner.clone(), encoding).unwrap();
        let items = vec![image_item(&image, (0, 0, 40, 60), None)];
        let pixmap = render_page(&page(40, 60, items), &fonts, 72).unwrap();
        let gray = |x, y| pixel(&pixmap, x, y)[0];
        assert!(gray(10, 15) < 16, "{encoding:?}");
        assert!(gray(30, 15) > 240 && gray(10, 45) > 240, "{encoding:?}");
    }
}

/// A tiling of a square from 0 to `extent` points, filled with copies of `image` of `step` by
/// `step` from the corner `corner`, with no turn.
fn tiling(extent: i32, image: Image, corner: Point, step: Length) -> Item {
    Item::Tiling(TilingItem::new(
        square(0, 0, extent, true),
        FillRule::NonZero,
        corner,
        (step, step),
        None,
        image,
    ))
}

#[test]
fn fills_a_path_with_copies_of_a_picture_from_its_corner_in_every_direction() {
    let fonts = FontDb::new();
    // Black in the top left pixel of four; each copy covers 2 by 2 points from (1, 1).
    let corner = image::RgbaImage::from_fn(2, 2, |x, y| {
        let gray = if x == 0 && y == 0 { 0 } else { 255 };
        image::Rgba([gray, gray, gray, 255])
    });
    let image = encoded(corner, image::ImageFormat::Png).unwrap();
    let items = vec![tiling(8, image, at(1, 1), pt(2))];
    let pixmap = render_page(&page(10, 10, items), &fonts, 72).unwrap();
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let gray = pixel(&pixmap, x, y)[0];
        // The copies repeat above and left of the corner as well, and stop at the path.
        if x < 8 && y < 8 && x % 2 == 1 && y % 2 == 1 {
            assert!(gray < 16, "pixel {x}, {y}: {gray}");
        } else {
            assert!(gray > 240, "pixel {x}, {y}: {gray}");
        }
    }
}

#[test]
fn copies_of_a_picture_meet_without_a_seam() {
    let fonts = FontDb::new();
    // Copies of 1.5 points from (0.25, 0.25): drawn one by one, each copy would smooth its own
    // edges, and the page would show through where two copies meet.
    let black = encoded(filled(2, 2, [0, 0, 0]), image::ImageFormat::Png).unwrap();
    let quarter = Length::from_units(Length::UNITS_PER_POINT / 4);
    let corner = Point {
        x: quarter,
        y: quarter,
    };
    let size = Length::from_units(Length::UNITS_PER_POINT * 3 / 2);
    let items = vec![tiling(10, black, corner, size)];
    let pixmap = render_page(&page(12, 12, items), &fonts, 72).unwrap();
    for (x, y) in (0..12).flat_map(|y| (0..12).map(move |x| (x, y))) {
        let expected = if x < 10 && y < 10 {
            [0, 0, 0, 255]
        } else {
            WHITE
        };
        assert_eq!(pixel(&pixmap, x, y), expected, "pixel {x}, {y}");
    }
}

#[test]
fn turns_an_image_about_the_centre_of_its_rectangle() {
    let fonts = FontDb::new();
    // Black in the top left quarter and white elsewhere, in a rectangle of 40 by 20 pixels.
    let corner = image::RgbaImage::from_fn(8, 8, |x, y| {
        let gray = if x < 4 && y < 4 { 0 } else { 255 };
        image::Rgba([gray, gray, gray, 255])
    });
    let image = encoded(corner, image::ImageFormat::Png).unwrap();
    let one = Turn::SCALE;
    let turned = |turn: Turn, clip| {
        let Item::Image(item) = image_item(&image, (20, 20, 40, 20), clip) else {
            unreachable!("image_item makes images");
        };
        let items = vec![Item::Image(ImageItem {
            turn: Some(turn),
            ..item
        })];
        let pixmap = render_page(&page(80, 60, items), &fonts, 72).unwrap();
        move |x, y| pixel(&pixmap, x, y)[0] < 16
    };
    // Flipped left to right, the black quarter is at the top right.
    let flipped = turned(
        Turn {
            xx: -one,
            yx: 0,
            xy: 0,
            yy: one,
        },
        None,
    );
    assert!(flipped(50, 24) && !flipped(30, 24));
    // A quarter turn clockwise about the centre (40, 30) stands the rectangle on end, from
    // x 30 to 50 and y 10 to 50, with the black quarter at its top right.
    let quarter = Turn {
        xx: 0,
        yx: one,
        xy: -one,
        yy: 0,
    };
    let stood = turned(quarter, None);
    assert!(stood(45, 15) && !stood(35, 15) && !stood(45, 45) && !stood(25, 15));
    // A clip keeps only its own part of the turned image.
    let clip = Clip {
        x: pt(30),
        y: pt(30),
        width: pt(20),
        height: pt(20),
    };
    let clipped = turned(quarter, Some(clip));
    assert!(!clipped(45, 15));
}

#[test]
fn shows_only_the_part_of_an_image_inside_its_clip() {
    let fonts = FontDb::new();
    let png = encoded(filled(2, 2, [10, 120, 130]), image::ImageFormat::Png).unwrap();
    let clip = Clip {
        x: pt(4),
        y: pt(0),
        width: pt(20),
        height: pt(5),
    };
    let items = vec![image_item(&png, (2, 3, 4, 5), Some(clip))];
    let pixmap = render_page(&page(10, 10, items), &fonts, 72).unwrap();
    let expected: Vec<(u32, u32)> = (3..5).flat_map(|y| (4..6).map(move |x| (x, y))).collect();
    assert_eq!(painted(&pixmap), expected);
    assert_eq!(pixel(&pixmap, 4, 3), TEAL_PIXEL);
}

#[test]
fn averages_the_pixels_of_an_image_that_it_scales_down() {
    let fonts = FontDb::new();
    let checkers = image::RgbaImage::from_fn(200, 200, |x, y| {
        let gray = if (x + y) % 2 == 0 { 0 } else { 255 };
        image::Rgba([gray, gray, gray, 255])
    });
    let png = encoded(checkers, image::ImageFormat::Png).unwrap();
    let items = vec![image_item(&png, (0, 0, 20, 20), None)];
    let pixmap = render_page(&page(20, 20, items), &fonts, 72).unwrap();
    for (x, y) in (0..20).flat_map(|y| (0..20).map(move |x| (x, y))) {
        let [r, ..] = pixel(&pixmap, x, y);
        assert!((100..=155).contains(&r), "pixel {x}, {y} is {r}");
    }
}

#[test]
fn leaves_out_images_that_it_cannot_draw() {
    let fonts = FontDb::new();
    let png = encoded(filled(2, 2, [0, 0, 0]), image::ImageFormat::Png).unwrap();
    let emf = Image {
        format: ImageFormat::Emf,
        ..png.clone()
    };
    let outside = Clip {
        x: pt(50),
        y: pt(50),
        width: pt(5),
        height: pt(5),
    };
    let items = vec![
        image_item(&emf, (0, 0, 10, 10), None),
        image_item(
            &Image::new(b"\x89PNG\r\n\x1a\n".to_vec()),
            (0, 0, 10, 10),
            None,
        ),
        image_item(&png, (0, 0, 0, 10), None),
        image_item(&png, (0, 10, 10, -10), None),
        image_item(&png, (10, 0, -10, 10), None),
        image_item(&png, (0, 0, 10, 10), Some(outside)),
    ];
    let drawn = render_warned(&page(20, 20, items), &fonts, 72).unwrap();
    assert_eq!(painted(&drawn.value), NOTHING);
    // Only the images that would show are warned of: the metafile and the PNG data that does
    // not decode. An image without area, or outside its clip, shows nothing.
    let warnings: Vec<(Warning, u32)> = drawn
        .warnings
        .iter()
        .map(|(warning, count)| (warning.clone(), count))
        .collect();
    let skipped = |format, fault| Warning::ImageSkipped { format, fault };
    assert_eq!(
        warnings,
        [
            (skipped(ImageFormat::Emf, ImageFault::Format), 1),
            (skipped(ImageFormat::Png, ImageFault::Data), 1),
        ]
    );
}

#[test]
fn warns_of_each_use_of_an_image_that_it_leaves_out_and_names_its_kind() {
    let fonts = FontDb::new();
    let broken = Image::new(b"\x89PNG\r\n\x1a\n".to_vec());
    let turned = Turn {
        xx: 0,
        yx: Turn::SCALE,
        xy: -Turn::SCALE,
        yy: 0,
    };
    let mut items = vec![image_item(&broken, (0, 0, 10, 10), None)];
    let mut turned_item = image_item(&broken, (0, 0, 10, 10), None);
    if let Item::Image(image) = &mut turned_item {
        image.turn = Some(turned);
    }
    items.push(turned_item);
    let drawn = render_warned(&page(20, 20, items), &fonts, 72).unwrap();
    let warning = Warning::ImageSkipped {
        format: ImageFormat::Png,
        fault: ImageFault::Data,
    };
    assert_eq!(drawn.warnings.iter().collect::<Vec<_>>(), [(&warning, 2)]);
    assert_eq!(warning.kind(), "raster-image-skipped");
    assert_eq!(
        warning.to_string(),
        "an image in PNG format is left out of the page image: its data does not decode"
    );
}

#[test]
fn skips_a_zero_size_outlined_glyph_run_without_dividing_by_zero() {
    let (fonts, font) = carlito().unwrap();
    let mut item = run(font, 0, Rgb::BLACK, &[(CARLITO_H, 10, 20)]);
    if let Item::Glyphs(glyphs) = &mut item {
        glyphs.outline = Some(Outline {
            width: pt(1),
            color: Rgb::BLACK,
            join: Join::Round,
        });
    }
    let drawn = render_page(&page(40, 40, vec![item]), &fonts, 72).unwrap();
    assert_eq!(painted(&drawn), NOTHING);
}

#[test]
fn render_region_matches_full_page_slice_bit_for_bit() {
    let (fonts, font) = carlito().unwrap();
    let items = vec![
        rect(5, 5, 30, 10, RED),
        run(font, 18, Rgb::BLACK, &[(CARLITO_H, 12, 32)]),
    ];
    let p = page(60, 60, items);
    let full = render_page(&p, &fonts, 144).unwrap();
    let region = crate::PixelRegion {
        x: 16,
        y: 12,
        width: 48,
        height: 60,
    };
    let tile = crate::render_region(&p, &fonts, region, 144).unwrap().value;
    assert_eq!((tile.width(), tile.height()), (region.width, region.height));
    for row in 0..region.height {
        for col in 0..region.width {
            assert_eq!(
                pixel(&tile, col, row),
                pixel(&full, region.x + col, region.y + row),
                "mismatch at tile ({col}, {row})"
            );
        }
    }
}

#[test]
fn render_region_culls_off_strip_glyph_runs_bit_exact() {
    let (fonts, font) = carlito().unwrap();
    let mut items = Vec::new();
    for line in 0..24_i32 {
        let y = 20 + line * 20;
        let glyphs: Vec<(u32, i32, i32)> = (0..12_i32)
            .map(|col| (CARLITO_H, 12 + col * 10, y))
            .collect();
        items.push(run(font, 14, Rgb::BLACK, &glyphs));
    }
    let p = page(200, 520, items);
    let full = render_page(&p, &fonts, 144).unwrap();
    let region = crate::PixelRegion {
        x: 0,
        y: 200,
        width: 400,
        height: 48,
    };
    let mut rasterizer = crate::Rasterizer::new();
    let tile = rasterizer
        .render_region(&p, &fonts, region, 144)
        .unwrap()
        .value;
    for row in 0..region.height {
        for col in 0..region.width {
            assert_eq!(
                pixel(&tile, col, row),
                pixel(&full, region.x + col, region.y + row),
                "mismatch at tile ({col}, {row})"
            );
        }
    }
}

/// A region off a glyph run warns of each glyph of the run without an outline, once, as the
/// page does: the region draws a run whose glyph boxes do not read as the page draws it.
#[test]
fn a_region_warns_of_a_glyph_without_an_outline_off_it_as_the_page_does() {
    let (fonts, font) = carlito_without_outlines();
    let glyphs = [(CARLITO_H, 10, 350), (3, 30, 350), (CARLITO_H, 50, 350)];
    let p = page(200, 400, vec![run(font, 20, Rgb::BLACK, &glyphs)]);
    let whole = render_warned(&p, &fonts, 72).unwrap();
    let region = crate::PixelRegion {
        x: 0,
        y: 0,
        width: 200,
        height: 48,
    };
    let tile = crate::Rasterizer::new()
        .render_region(&p, &fonts, region, 72)
        .unwrap();
    let skipped = |glyph| Warning::GlyphSkipped {
        font,
        glyph,
        cause: OutlineError::NoOutlines,
    };
    let expected = [(&skipped(CARLITO_H), 1), (&skipped(3), 1)];
    assert_eq!(whole.warnings.iter().collect::<Vec<_>>(), expected);
    assert_eq!(tile.warnings.iter().collect::<Vec<_>>(), expected);
    assert_eq!(painted(&tile.value), NOTHING);
}

/// A region off a glyph run that names a glyph that its font does not have stops with the
/// error that the page gives, so that a page gives one answer however it is drawn.
#[test]
fn a_region_rejects_a_run_off_it_with_a_glyph_that_its_font_does_not_have() {
    let (fonts, font) = carlito().unwrap();
    let glyphs = [
        (CARLITO_H, 10, 350),
        (60_000, 30, 350),
        (CARLITO_H, 50, 350),
    ];
    let p = page(200, 400, vec![run(font, 20, Rgb::BLACK, &glyphs)]);
    let region = crate::PixelRegion {
        x: 0,
        y: 0,
        width: 200,
        height: 48,
    };
    let unknown = RasterError::UnknownGlyph {
        font,
        glyph: 60_000,
    };
    assert_eq!(render_page(&p, &fonts, 72), Err(unknown));
    let tile = crate::Rasterizer::new().render_region(&p, &fonts, region, 72);
    assert_eq!(tile.map(|drawn| drawn.value), Err(unknown));
}

/// The filled outline of the ink of a line `width` points wide with round corners along the
/// rectangle from `left` and `top` to `right` and `bottom` points, drawn from its bottom left
/// corner as a PDF's `re` draws it, in `color`.
fn round_cornered_line(
    (left, top, right, bottom): (f64, f64, f64, f64),
    width: f64,
    color: Rgb,
) -> Item {
    use vello_cpu::kurbo::{self, PathEl};
    let mut frame = kurbo::BezPath::new();
    frame.move_to((left, bottom));
    frame.line_to((right, bottom));
    frame.line_to((right, top));
    frame.line_to((left, top));
    frame.close_path();
    let line = kurbo::Stroke::new(width).with_join(kurbo::Join::Round);
    let outline = kurbo::stroke(frame, &line, &kurbo::StrokeOpts::default(), 0.001);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the test's points lie within a page of a few hundred points"
    )]
    let units = |points: f64| {
        let unit = Length::from_units(1).points_f64();
        Length::from_units((points / unit).round() as i64)
    };
    let at = |p: kurbo::Point| Point {
        x: units(p.x),
        y: units(p.y),
    };
    let commands = outline
        .elements()
        .iter()
        .map(|element| match *element {
            PathEl::MoveTo(p) => PathCommand::MoveTo(at(p)),
            PathEl::LineTo(p) => PathCommand::LineTo(at(p)),
            PathEl::QuadTo(c, p) => PathCommand::QuadTo(at(c), at(p)),
            PathEl::CurveTo(c0, c1, p) => PathCommand::CubicTo(at(c0), at(c1), at(p)),
            PathEl::ClosePath => PathCommand::Close,
        })
        .collect();
    Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    })
}

#[test]
fn a_region_draws_a_cut_path_whose_corners_lie_above_it_as_the_page_does() {
    let fonts = FontDb::new();
    // A line 6 points wide along a rectangle whose top lies 20 points down, cut by a clip from
    // 18 points down, so that the clip does not hold it. The region starts 30 points down,
    // below the curves of the line's two top corners, which lie between 17 and 20 points down.
    let line = round_cornered_line((10.0, 20.0, 50.0, 70.0), 6.0, RED);
    let clipped = Item::Group(f_office_paint::Group::of_page(
        vec![line],
        f_office_paint::GroupClip::rect(pt(0), pt(18), pt(60), pt(62)),
    ));
    let p = page(60, 90, vec![clipped]);
    let full = render_page(&p, &fonts, 144).unwrap();
    let region = crate::PixelRegion {
        x: 0,
        y: 60,
        width: 120,
        height: 100,
    };
    let tile = crate::render_region(&p, &fonts, region, 144).unwrap().value;
    for row in 0..region.height {
        for col in 0..region.width {
            assert_eq!(
                pixel(&tile, col, row),
                pixel(&full, region.x + col, region.y + row),
                "mismatch at tile ({col}, {row})"
            );
        }
    }
}

#[test]
fn draws_an_image_whole_when_a_rectangle_clip_holds_it_within_clip_room() {
    let fonts = FontDb::new();
    let png = encoded(
        image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255])),
        image::ImageFormat::Png,
    )
    .unwrap();
    let image = |y_units| {
        Item::Image(ImageItem {
            x: pt(4),
            y: Length::from_units(y_units),
            width: pt(10),
            height: pt(10),
            clip: None,
            turn: None,
            image: png.clone(),
        })
    };
    // Place the top edge right below a pixel coverage step so even a 10-half-EMU shift changes
    // the top row's 8-bit coverage unless CLIP_ROOM treats the clip as non-cutting.
    let y_units = 4 * Length::UNITS_PER_POINT + 64;
    let whole = render_page(&page(20, 20, vec![image(y_units)]), &fonts, 144).unwrap();
    let within_room = Item::Group(f_office_paint::Group::of_page(
        vec![image(y_units)],
        f_office_paint::GroupClip::rect(
            pt(4),
            Length::from_units(y_units + 10),
            pt(10),
            Length::from_units(10 * Length::UNITS_PER_POINT - 10),
        ),
    ));
    let clipped_within = render_page(&page(20, 20, vec![within_room]), &fonts, 144).unwrap();
    assert_eq!(clipped_within.data(), whole.data());
    let past_room = Item::Group(f_office_paint::Group::of_page(
        vec![image(y_units)],
        f_office_paint::GroupClip::rect(
            pt(4),
            Length::from_units(y_units + Length::UNITS_PER_POINT),
            pt(10),
            pt(9),
        ),
    ));
    let clipped_past = render_page(&page(20, 20, vec![past_room]), &fonts, 144).unwrap();
    assert_ne!(clipped_past.data(), whole.data());
}

#[test]
fn draws_a_rect_whole_when_a_rectangle_clip_holds_it_within_clip_room() {
    let fonts = FontDb::new();
    let rect = |y_units| {
        Item::Rect(Rect {
            x: pt(4),
            y: Length::from_units(y_units),
            width: pt(10),
            height: pt(10),
            color: Rgb::BLACK,
        })
    };
    // Place the top edge right below a pixel coverage step so even a 14-half-EMU shift changes
    // the top row's 8-bit coverage unless CLIP_ROOM treats the clip as non-cutting.
    let y_units = 4 * Length::UNITS_PER_POINT + 64;
    let whole = render_page(&page(20, 20, vec![rect(y_units)]), &fonts, 144).unwrap();
    let within_room = Item::Group(f_office_paint::Group::of_page(
        vec![rect(y_units)],
        f_office_paint::GroupClip::rect(
            pt(4),
            Length::from_units(y_units + 14),
            pt(10),
            Length::from_units(10 * Length::UNITS_PER_POINT - 14),
        ),
    ));
    let clipped_within = render_page(&page(20, 20, vec![within_room]), &fonts, 144).unwrap();
    assert_eq!(clipped_within.data(), whole.data());
    let past_room = Item::Group(f_office_paint::Group::of_page(
        vec![rect(y_units)],
        f_office_paint::GroupClip::rect(
            pt(4),
            Length::from_units(y_units + Length::UNITS_PER_POINT),
            pt(10),
            pt(9),
        ),
    ));
    let clipped_past = render_page(&page(20, 20, vec![past_room]), &fonts, 144).unwrap();
    assert_ne!(clipped_past.data(), whole.data());
}

#[test]
fn draws_an_item_whole_inside_a_clip_whose_corner_leans_within_clip_room() {
    let fonts = FontDb::new();
    // The box's left side and the clip's bottom left corner lie a quarter of a pixel into a
    // pixel at 144 dpi, so that a mask along the clip's side would change that column.
    let left = 4 * Length::UNITS_PER_POINT + 3_000;
    let rect = Item::Rect(Rect {
        x: Length::from_units(left),
        y: pt(4),
        width: pt(8),
        height: pt(10),
        color: Rgb::BLACK,
    });
    let point = |x: i64, y: i64| Point {
        x: Length::from_units(x),
        y: Length::from_units(y),
    };
    // A clip from its bottom left corner round to its top left corner, which leans right.
    let leaning = |lean: i64| {
        let (top, bottom, right) = (
            2 * Length::UNITS_PER_POINT,
            18 * Length::UNITS_PER_POINT,
            16 * Length::UNITS_PER_POINT,
        );
        Item::Group(f_office_paint::Group::of_page(
            vec![rect.clone()],
            f_office_paint::GroupClip {
                commands: vec![
                    PathCommand::MoveTo(point(left, bottom)),
                    PathCommand::LineTo(point(right, bottom)),
                    PathCommand::LineTo(point(right, top)),
                    PathCommand::LineTo(point(left + lean, top)),
                    PathCommand::Close,
                ],
                fill_rule: FillRule::EvenOdd,
            },
        ))
    };
    let whole = render_page(&page(20, 20, vec![rect.clone()]), &fonts, 144).unwrap();
    for lean in [0, 4, 19, 25] {
        let clipped = render_page(&page(20, 20, vec![leaning(lean)]), &fonts, 144).unwrap();
        assert_eq!(clipped.data(), whole.data(), "lean of {lean} half-EMUs");
    }
}
