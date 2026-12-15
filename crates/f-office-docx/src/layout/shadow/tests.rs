use super::*;
use f_office_drawingml::effect::RectAlignment;
use f_office_paint::Rgb;

/// A length of `hundredths` hundredths of a point.
fn hundredths(hundredths: i64) -> Length {
    Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
}

/// The filled rectangle of 144 × 72 pt at 144 pt from the page's left and top edges.
fn shape() -> Vec<Item> {
    vec![Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(Point {
                x: hundredths(14_400),
                y: hundredths(14_400),
            }),
            PathCommand::LineTo(Point {
                x: hundredths(28_800),
                y: hundredths(14_400),
            }),
            PathCommand::LineTo(Point {
                x: hundredths(28_800),
                y: hundredths(21_600),
            }),
            PathCommand::LineTo(Point {
                x: hundredths(14_400),
                y: hundredths(21_600),
            }),
            PathCommand::Close,
        ],
        color: Rgb {
            r: 68,
            g: 114,
            b: 196,
        },
        fill_rule: FillRule::NonZero,
    })]
}

/// The offset of a shadow 3 pt away at 45 degrees, each part rounded.
fn offset() -> ShadowOffset {
    let part = Length::from_units(53_882);
    ShadowOffset {
        across: part,
        down: part,
    }
}

/// Black at the opacity of `alpha` 1,000ths of a percent.
fn black(alpha: i64) -> ShadowColor {
    ShadowColor {
        rgb: BLACK,
        opacity: Opacity::clamped(alpha),
    }
}

/// The box in hundredths of a point and the pixels of the one picture of `items`.
fn picture(items: &[Item]) -> ([i64; 4], (u32, u32), Vec<u8>) {
    let [Item::Image(image)] = items else {
        panic!("not one picture: {items:?}");
    };
    assert_eq!(image.image.format, ImageFormat::EffectPicture);
    // Each edge to the nearest hundredth of a point, as Word writes a picture's place.
    let at = |length: Length| div_round(length.units() * 100, Length::UNITS_PER_POINT);
    let drawn = f_office_effects::draw(&image.image.load_bytes().unwrap(), u64::MAX).unwrap();
    (
        [
            at(image.x),
            at(image.y),
            at(image.x + image.width),
            at(image.y + image.height),
        ],
        (drawn.width, drawn.height),
        drawn.pixels,
    )
}

const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

#[test]
fn places_a_blurred_shadow_in_the_box_and_pixels_of_word_s() {
    // Word's shadows of a rectangle of 144 x 72 pt at 144 pt: the box of a radius of 0.5 pt,
    // 145.44 to 290.88 pt across, at 200 pixels per inch, and of 23 pt, at 25 pixels per inch.
    let color = black(43_000);
    let small = items(hundredths(50), offset(), color, &shape()).unwrap();
    let (frame, size, pixels) = picture(&small);
    assert_eq!(frame, [14_544, 14_544, 29_088, 21_888]);
    assert_eq!(size, (404, 204));
    // In the middle the shadow covers its pixel fully: 255 times 43%, rounded.
    let middle = ((102 * 404 + 202) * 4 + 3) as usize;
    assert_eq!(pixels[middle], 110);
    assert_eq!(pixels[3], 0);
    let large = items(hundredths(2_300), offset(), color, &shape()).unwrap();
    let (frame, size, _) = picture(&large);
    assert_eq!(frame, [12_300, 12_300, 31_332, 24_132]);
    assert_eq!(size, (66, 41));
}

#[test]
fn takes_fewer_pixels_for_each_inch_as_the_blur_spans_more() {
    // Radii of 2.5, 3, 6, 10 and 16 pt at 200 / 1, 2, 3, 4 and 6 pixels per inch: the blur
    // spans at most 8 pixels.
    for (radius, parts) in [(250, 1), (300, 2), (600, 3), (1_000, 4), (1_600, 6)] {
        assert_eq!(blur_parts(hundredths(radius)), parts, "{radius}");
    }
}

#[test]
fn draws_a_sharp_shadow_below_opaque_as_a_picture_and_an_opaque_one_as_paths() {
    let sharp = items(Length::ZERO, offset(), black(50_000), &shape()).unwrap();
    let (frame, size, _) = picture(&sharp);
    assert_eq!(frame, [14_604, 14_604, 29_028, 21_828]);
    assert_eq!(size, (401, 201));
    let opaque = items(Length::ZERO, offset(), black(100_000), &shape()).unwrap();
    let [Item::Path(path)] = opaque.as_slice() else {
        panic!("not one path: {opaque:?}");
    };
    assert_eq!(path.color, BLACK);
    assert_eq!(
        path.commands.first(),
        Some(&PathCommand::MoveTo(Point {
            x: hundredths(14_400) + offset().across,
            y: hundredths(14_400) + offset().down,
        }))
    );
}

#[test]
fn casts_the_shadow_of_a_translucent_paint_s_items_as_of_opaque_ones() {
    let layer = vec![Item::Group(f_office_paint::Group {
        items: shape(),
        clip: None,
        places: GroupPlaces::Page,
        opacity: f_office_paint::Opacity::clamped(50_000),
    })];
    let opaque = items(Length::ZERO, offset(), black(100_000), &shape());
    assert!(opaque.is_some());
    assert_eq!(
        items(Length::ZERO, offset(), black(100_000), &layer),
        opaque
    );
}

#[test]
fn casts_nothing_from_a_shape_without_filled_items() {
    assert_eq!(items(hundredths(400), offset(), black(100_000), &[]), None);
}

/// The bytes of a PNG file of 192 by 96 pixels with the color type `color_type` up to its
/// header, which is all that the layout reads of it.
fn png_header(color_type: u8) -> Vec<u8> {
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    file.extend_from_slice(&13_u32.to_be_bytes());
    file.extend_from_slice(b"IHDR");
    file.extend_from_slice(&192_u32.to_be_bytes());
    file.extend_from_slice(&96_u32.to_be_bytes());
    file.extend_from_slice(&[8, color_type, 0, 0, 0, 0, 0, 0, 0]);
    file
}

/// A picture of 72 by 36 pt of the file `file`, cropped by `crop`, with a black line of 3 pt
/// and an outer shadow with a blur radius of 4 pt, 3 pt away at 45 degrees, black at an alpha
/// of 43%.
fn shadowed_picture(file: Vec<u8>, crop: Edges<i64>) -> crate::picture::Picture {
    use crate::ns::A;
    use f_office_xml::{Document, Limits};
    let props = format!(
        r#"<a:spPr xmlns:a="{A}"><a:prstGeom prst="rect"/><a:ln w="38100"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln><a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="43000"/></a:srgbClr></a:outerShdw></a:effectLst></a:spPr>"#
    );
    let doc = Document::parse(props.as_bytes(), &Limits::default()).unwrap();
    let mut warnings = f_office_warnings::Warnings::new();
    let look =
        f_office_drawingml::shape::picture_properties(&doc, doc.root().unwrap(), &mut warnings);
    let point = |points: i64| Length::from_units(points * Length::UNITS_PER_POINT);
    let mut picture = crate::picture::Picture::new(
        "word/document.xml",
        "rId1",
        Edges::sized(point(72), point(36)),
        crop,
    );
    picture.image = Some(f_office_paint::Image::new(file));
    picture.line = look.line.map(Box::new);
    picture.shadow = look.shadow.map(|shadow| {
        Box::new(crate::picture::PictureShadow {
            shadow,
            part: f_office_warnings::Name::new("word/document.xml"),
        })
    });
    picture
}

/// The items of `picture` at the page's top left corner, with its line outside its box, on a
/// target whose `PictureShadows` is `shadows`, and whether the layout warned of a shadow that it
/// left out.
fn laid_picture(
    shadows: crate::quirks::PictureShadows,
    picture: &crate::picture::Picture,
) -> (Vec<Item>, bool) {
    use crate::layout::testing::with_layout_on;
    use crate::quirks::PictureLinePlace;
    use f_office_drawingml::{Feature, Warning as DrawingMlWarning};
    let mut out = (Vec::new(), false);
    let change = |profile: &crate::profile::Profile| {
        profile
            .with_variant(shadows)
            .with_variant(PictureLinePlace::Outside)
    };
    with_layout_on(change, |layout| {
        let items = layout.picture_items(picture, Length::ZERO, Length::ZERO);
        let warned = layout.output.warnings.iter().any(|(warning, _)| {
            matches!(
                warning,
                crate::Warning::DrawingMl {
                    warning: DrawingMlWarning::FeatureNotSupported {
                        feature: Feature::Shadow
                    },
                    ..
                }
            )
        });
        out = (items, warned);
    });
    out
}

/// A crop of `share` thousandths of a percent on each side.
fn crop_each_side(share: i64) -> Edges<i64> {
    Edges {
        left: share,
        top: share,
        right: share,
        bottom: share,
    }
}

#[test]
fn casts_an_opaque_picture_s_shadow_from_its_box_and_line_where_the_target_draws_it() {
    use crate::quirks::PictureShadows;
    let rgb = shadowed_picture(png_header(2), Edges::default());
    let (items, warned) = laid_picture(PictureShadows::Frame, &rgb);
    assert!(!warned);
    // The shadow's picture comes first, then the picture, then the line's ring, whose outer
    // edge bounds the frame that casts the shadow.
    let [Item::Image(shadow), Item::Image(_), Item::Path(ring)] = items.as_slice() else {
        panic!("not a shadow, a picture and a line: {items:?}");
    };
    assert_eq!(shadow.image.format, ImageFormat::EffectPicture);
    let frame = bounds(&[filled(&Item::Path(ring.clone())).unwrap()]).unwrap();
    let cast = picture_box(frame, offset(), hundredths(400)).unwrap();
    assert_eq!(
        (
            shadow.x,
            shadow.y,
            shadow.x + shadow.width,
            shadow.y + shadow.height
        ),
        (cast.left, cast.top, cast.right, cast.bottom)
    );
    // A picture of 72 by 36 pt with its line is 78 by 42 pt.
    assert_eq!(
        (frame.width(), frame.height()),
        (hundredths(7_800), hundredths(4_200))
    );
    // A cropped opaque picture casts too.
    let cropped = shadowed_picture(png_header(2), crop_each_side(10_000));
    assert_eq!(laid_picture(PictureShadows::Frame, &cropped).0.len(), 3);
}

#[test]
fn casts_alpha_masked_picture_shadows_and_warns_for_metafiles_or_other_targets() {
    use crate::quirks::PictureShadows;
    // A PNG with alpha, a negative crop, or picture opacity casts a masked shadow effect picture
    // on PictureShadows::Frame without warning.
    let alpha = shadowed_picture(png_header(6), Edges::default());
    let spaced = shadowed_picture(
        png_header(2),
        Edges {
            left: -10_000,
            ..Edges::default()
        },
    );
    let mut translucent = shadowed_picture(png_header(2), Edges::default());
    translucent.opacity = Opacity::clamped(50_000);
    for picture in [&alpha, &spaced, &translucent] {
        let (items, warned) = laid_picture(PictureShadows::Frame, picture);
        assert!(!warned);
        let [Item::Image(shadow), Item::Image(_), Item::Path(_)] = items.as_slice() else {
            panic!("not a shadow, a picture and a line: {items:?}");
        };
        assert_eq!(shadow.image.format, ImageFormat::EffectPicture);
    }
    // A metafile picture and a target that draws no picture's shadow still warn.
    let mut emf = shadowed_picture(Vec::new(), Edges::default());
    if let Some(image) = emf.image.as_mut() {
        image.format = ImageFormat::Emf;
    }
    let rgb = shadowed_picture(png_header(2), Edges::default());
    for (shadows, picture) in [
        (PictureShadows::Frame, &emf),
        (PictureShadows::Unknown, &rgb),
    ] {
        let (items, warned) = laid_picture(shadows, picture);
        assert!(warned);
        let effect_pictures = items
            .iter()
            .filter(|item| {
                matches!(item, Item::Image(image) if image.image.format == ImageFormat::EffectPicture)
            })
            .count();
        assert_eq!(effect_pictures, 0);
    }
}

#[test]
fn inner_shadow_paints_over_picture_and_under_border_and_handles_shapes() {
    use crate::picture::PictureInnerShadow;
    use crate::quirks::PictureShadows;
    use f_office_drawingml::shape::picture_properties;
    use f_office_warnings::{Name, Warnings};
    use f_office_xml::{Document, Limits};

    let rect = Item::Rect(Rect {
        x: hundredths(7_200),
        y: hundredths(10_800),
        width: hundredths(14_400),
        height: hundredths(9_000),
        color: Rgb {
            r: 0xE8,
            g: 0xF0,
            b: 0xFE,
        },
    });
    let item = inner_shadow_item(
        hundredths(600),
        offset(),
        ShadowColor {
            rgb: Rgb::BLACK,
            opacity: Opacity::clamped(50_000),
        },
        &[rect],
    )
    .unwrap();
    let Item::Image(img) = item else {
        panic!("expected effect picture");
    };
    assert_eq!(img.image.format, ImageFormat::EffectPicture);
    assert_eq!(
        (img.x, img.y, img.width, img.height),
        (
            hundredths(7_200),
            hundredths(10_800),
            hundredths(14_400),
            hundredths(9_000),
        )
    );

    let xml = format!(
        r#"<a:spPr xmlns:a="{}"><a:effectLst><a:innerShdw blurRad="63500" dist="50800" dir="5400000"><a:srgbClr val="000000"><a:alpha val="60000"/></a:srgbClr></a:innerShdw></a:effectLst></a:spPr>"#,
        crate::ns::A
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut warnings = Warnings::new();
    let look = picture_properties(&doc, doc.root().unwrap(), &mut warnings);
    assert!(warnings.is_empty());

    let mut picture = shadowed_picture(png_header(2), Edges::default());
    picture.shadow = None;
    picture.inner_shadow = Some(Box::new(PictureInnerShadow {
        shadow: look.inner_shadow.unwrap(),
        part: Name::new("word/document.xml"),
    }));
    let (items, warned) = laid_picture(PictureShadows::Frame, &picture);
    assert!(!warned);
    let [Item::Image(pic), Item::Image(inner), Item::Path(_border)] = items.as_slice() else {
        panic!("expected picture, inner shadow, then border: {items:?}");
    };
    assert_eq!(pic.image.format, ImageFormat::Png);
    assert_eq!(inner.image.format, ImageFormat::EffectPicture);

    let (_, warned_unknown) = laid_picture(PictureShadows::Unknown, &picture);
    assert!(warned_unknown);
}

/// The filled rectangle from `left`, `top` to `right`, `bottom` hundredths of a point.
fn filled_box([left, top, right, bottom]: [i64; 4]) -> Item {
    let at = |x, y| Point {
        x: hundredths(x),
        y: hundredths(y),
    };
    Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(at(left, top)),
            PathCommand::LineTo(at(right, top)),
            PathCommand::LineTo(at(right, bottom)),
            PathCommand::LineTo(at(left, bottom)),
            PathCommand::Close,
        ],
        color: BLACK,
        fill_rule: FillRule::NonZero,
    })
}

/// The edges from `left`, `top` to `right`, `bottom` hundredths of a point.
fn edges_of([left, top, right, bottom]: [i64; 4]) -> Edges<Length> {
    Edges {
        left: hundredths(left),
        top: hundredths(top),
        right: hundredths(right),
        bottom: hundredths(bottom),
    }
}

/// The clip of the shadows of a column chart of 432 by 252 pt at 72 pt from the page's left
/// edge and 85.43 pt from its top, in hundredths of a point.
const PLOT_CLIP: [i64; 4] = [9_132, 9_636, 49_368, 29_208];

/// The bounds of the four columns of a series of that chart, in hundredths of a point.
const SERIES_COLUMNS: [i64; 4] = [11_064, 14_520, 42_936, 29_135];

/// Red at the opacity of `alpha` 1,000ths of a percent.
fn red(alpha: i64) -> ShadowColor {
    ShadowColor {
        rgb: Rgb { r: 255, g: 0, b: 0 },
        opacity: Opacity::clamped(alpha),
    }
}

/// No offset.
const STILL: ShadowOffset = ShadowOffset {
    across: Length::ZERO,
    down: Length::ZERO,
};

#[test]
fn places_a_chart_shadow_inside_the_clip_with_its_right_and_bottom_half_a_pixel_in() {
    // Word 2007's shadow of the charts: a blur of 3.15 pt, 1.81 pt down, black at 35%.
    let cast = ChartCast {
        blur: Length::from_emus(40_000).unwrap(),
        offset: ShadowOffset::of(Length::from_emus(23_000).unwrap(), 5_400_000),
        scale: ShadowScale::WHOLE,
        color: black(35_000),
        clip: edges_of(PLOT_CLIP),
    };
    let Some(ChartShadow::Picture(item)) = chart_items(&cast, &[filled_box(SERIES_COLUMNS)]) else {
        panic!("not a picture");
    };
    // The bottom, 293.16 pt after the offset, holds at 291.96 pt, one step inside the clip, and
    // the box grows by 28 steps; the picture's 452 by 211 pixels of 0.72 pt fill the box less
    // 0.36 pt at the right and the bottom.
    let (frame, pixels, _) = picture(&[item]);
    assert_eq!(
        (frame, pixels),
        ([10_728, 14_364, 43_236, 29_496], (452, 211))
    );
}

#[test]
fn scales_a_chart_shadow_about_the_point_that_its_alignment_names() {
    for (align, frame, pixels) in [
        (
            RectAlignment::Center,
            [9_132, 13_044, 46_122, 29_190],
            (1_028, 449),
        ),
        (
            RectAlignment::TopLeft,
            [11_052, 14_508, 49_302, 29_190],
            (1_063, 408),
        ),
        (
            RectAlignment::Bottom,
            [9_132, 11_580, 46_122, 29_130],
            (1_028, 488),
        ),
    ] {
        let cast = ChartCast {
            blur: Length::ZERO,
            offset: STILL,
            scale: ShadowScale::new(120_000, 120_000, align),
            color: red(50_000),
            clip: edges_of(PLOT_CLIP),
        };
        let Some(ChartShadow::Picture(item)) = chart_items(&cast, &[filled_box(SERIES_COLUMNS)])
        else {
            panic!("not a picture");
        };
        let (found, size, _) = picture(&[item]);
        assert_eq!((found, size), (frame, pixels), "{align:?}");
    }
}

#[test]
fn casts_an_opaque_chart_shadow_without_a_blur_as_its_paths_scaled_and_moved() {
    let cast = ChartCast {
        blur: Length::ZERO,
        offset: ShadowOffset {
            across: hundredths(-600),
            down: Length::ZERO,
        },
        scale: ShadowScale::new(200_000, 100_000, RectAlignment::Left),
        color: red(100_000),
        clip: edges_of(PLOT_CLIP),
    };
    let Some(ChartShadow::Paths(paths)) =
        chart_items(&cast, &[filled_box([10_000, 10_000, 12_000, 11_000])])
    else {
        panic!("not paths");
    };
    let [Item::Path(path)] = paths.as_slice() else {
        panic!("not one path: {paths:?}");
    };
    // Twice as wide from its left edge, then 6 pt to the left.
    assert_eq!(path.color, Rgb { r: 255, g: 0, b: 0 });
    assert_eq!(
        bounds_of(&path.commands, Curves::ControlPoints),
        Some(edges_of([9_400, 10_000, 13_400, 11_000]))
    );
}

#[test]
fn casts_no_chart_shadow_picture_wholly_outside_the_clip() {
    let cast = ChartCast {
        blur: Length::from_emus(40_000).unwrap(),
        offset: STILL,
        scale: ShadowScale::WHOLE,
        color: black(35_000),
        clip: edges_of(PLOT_CLIP),
    };
    assert!(chart_items(&cast, &[filled_box([50_000, 10_000, 51_000, 11_000])]).is_none());
}

#[test]
fn bounds_a_cubic_curve_by_its_turning_points_or_by_its_control_points() {
    // From (0, 0) through the control points (0, 100) and (100, 100) to (100, 0) pt, the curve
    // reaches 75 pt down at its middle.
    let at = |x, y| Point {
        x: hundredths(x),
        y: hundredths(y),
    };
    let commands = [
        PathCommand::MoveTo(at(0, 0)),
        PathCommand::CubicTo(at(0, 10_000), at(10_000, 10_000), at(10_000, 0)),
    ];
    assert_eq!(
        bounds_of(&commands, Curves::Turns),
        Some(edges_of([0, 0, 10_000, 7_500]))
    );
    assert_eq!(
        bounds_of(&commands, Curves::ControlPoints),
        Some(edges_of([0, 0, 10_000, 10_000]))
    );
}

#[test]
fn counts_a_quadratic_curve_by_its_furthest_point() {
    assert_eq!(curve_extreme([0, 10, 0]), Some(5));
    assert_eq!(curve_extreme([10, -10, 10]), Some(0));
    // It reaches 120 / 9 at two thirds of the way.
    assert_eq!(curve_extreme([0, 20, 10]), Some(13));
    // A curve that turns at no point between its ends.
    assert_eq!(curve_extreme([0, 5, 10]), None);
    assert_eq!(curve_extreme([0, 8, 10]), None);
}

fn page_of(items: Vec<Item>) -> Page {
    Page::new(
        hundredths(61_200),
        hundredths(79_200),
        f_office_paint::Orientation::Portrait,
        items,
    )
}

fn sample_shadow_item() -> Item {
    let offset = ShadowOffset::of(Length::from_emus(38_100).unwrap(), 2_700_000);
    let mut out = items(
        Length::from_emus(50_800).unwrap(),
        offset,
        black(43_000),
        &shape(),
    )
    .unwrap();
    out.pop().unwrap()
}

fn image_size(item: &Item) -> (Length, Length) {
    let Item::Image(img) = item else {
        panic!("expected image item");
    };
    (img.width, img.height)
}

#[test]
fn trims_only_effect_pictures_after_prior_office_art_or_image_across_pages() {
    let first = sample_shadow_item();
    let second = sample_shadow_item();
    let third = sample_shadow_item();
    let orig = image_size(&first);
    // 212 x 112 px over 152.40 x 80.40 pt -> half pixel is 0.3594.. pt (36 hundredths).
    let expected_trimmed = (
        orig.0 - half_pixel_trim(orig.0, 212).unwrap(),
        orig.1 - half_pixel_trim(orig.1, 112).unwrap(),
    );

    // Native table borders/shading (Item::Rect) before the first shadow do NOT trigger trimming.
    let native_rect = Item::Rect(Rect {
        x: hundredths(7_200),
        y: hundredths(7_200),
        width: hundredths(14_400),
        height: hundredths(1_800),
        color: Rgb { r: 0, g: 0, b: 0 },
    });
    let mut pages = vec![
        page_of(vec![native_rect, first]),
        page_of(vec![second]),
        page_of(vec![third]),
    ];
    trim_effect_pictures(&mut pages);

    assert_eq!(image_size(&pages[0].items()[1]), orig);
    assert_eq!(image_size(&pages[1].items()[0]), expected_trimmed);
    assert_eq!(image_size(&pages[2].items()[0]), expected_trimmed);
}

#[test]
fn prior_path_or_raster_image_trims_even_first_effect_picture() {
    let first = sample_shadow_item();
    let orig = image_size(&first);
    let expected_trimmed = (
        orig.0 - half_pixel_trim(orig.0, 212).unwrap(),
        orig.1 - half_pixel_trim(orig.1, 112).unwrap(),
    );

    // Prior DrawingML/VML vector shape (Item::Path) on page 1 trims shadow on page 2.
    let mut by_path = vec![
        page_of(vec![filled_box([7_200, 7_200, 10_800, 10_800])]),
        page_of(vec![first.clone()]),
    ];
    trim_effect_pictures(&mut by_path);
    assert_eq!(image_size(&by_path[1].items()[0]), expected_trimmed);

    // Prior plain raster image on page 1 trims shadow on page 1.
    let plain_png = Item::Image(ImageItem {
        x: hundredths(7_200),
        y: hundredths(7_200),
        width: hundredths(3_600),
        height: hundredths(3_600),
        clip: None,
        turn: None,
        image: Image {
            format: ImageFormat::Png,
            data: Vec::<u8>::new().into(),
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            inks: InkConversion::EmbeddedProfile,
        },
    });
    let mut by_image = vec![page_of(vec![plain_png, first])];
    trim_effect_pictures(&mut by_image);
    assert_eq!(image_size(&by_image[0].items()[1]), expected_trimmed);
}

#[test]
fn does_not_double_trim_chart_shadow_inside_own_group_but_marks_office_art_seen() {
    let cast = ChartCast {
        blur: Length::from_emus(40_000).unwrap(),
        offset: ShadowOffset::of(Length::from_emus(23_000).unwrap(), 5_400_000),
        scale: ShadowScale::WHOLE,
        color: black(35_000),
        clip: edges_of(PLOT_CLIP),
    };
    let Some(ChartShadow::Picture(chart_pic)) = chart_items(&cast, &[filled_box(SERIES_COLUMNS)])
    else {
        panic!("not a picture");
    };
    let chart_size = image_size(&chart_pic);
    let chart_group = Item::Group(f_office_paint::Group {
        clip: None,
        items: vec![chart_pic],
        places: GroupPlaces::Own,
        opacity: Opacity::FULL,
    });
    let later = sample_shadow_item();
    let later_orig = image_size(&later);
    let later_trimmed = (
        later_orig.0 - half_pixel_trim(later_orig.0, 212).unwrap(),
        later_orig.1 - half_pixel_trim(later_orig.1, 112).unwrap(),
    );

    let mut pages = vec![page_of(vec![chart_group]), page_of(vec![later])];
    trim_effect_pictures(&mut pages);

    let Item::Group(group) = &pages[0].items()[0] else {
        panic!("expected group");
    };
    assert_eq!(image_size(&group.items[0]), chart_size);
    assert_eq!(image_size(&pages[1].items()[0]), later_trimmed);
}

#[test]
fn trimmable_effect_header_matches_encoded_scene_tags() {
    let shadow_bytes = Picture {
        width: 212,
        height: 112,
        scene: Scene::Shadow(Shadow {
            outlines: Vec::new(),
            mask: None,
            blur: PixelLength::ZERO,
            dilate: PixelLength::ZERO,
            color: [0, 0, 0],
            opacity: Share::ratio(1, 2).unwrap(),
        }),
    }
    .encode();
    assert_eq!(trimmable_effect_pixels(&shadow_bytes), Some((212, 112)));

    let pixels_bytes = Picture {
        width: 8,
        height: 8,
        scene: Scene::Pixels(f_office_effects::Pixels::new(vec![[0, 0, 0, 255]; 64])),
    }
    .encode();
    assert_eq!(trimmable_effect_pixels(&pixels_bytes), None);
}
