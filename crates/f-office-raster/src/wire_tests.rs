//! The byte form of a raster worker's messages: a request and a response of every kind read back
//! as they were, a request that goes through bytes draws the viewer's pixels, and bytes that are
//! cut, too long or not a message do not read.

use std::sync::Arc;
use std::time::Duration;

use f_office_fonts::{FontDb, FontError, FontId, OutlineError};
use f_office_paint::testing::{carlito, encoded, page, pt};
use f_office_paint::{
    Clip, ColorEffect, FillRule, Glyph, GlyphRun, GradientItem, GradientStop, Group, GroupClip,
    GroupPlaces, Image, ImageColor, ImageFault, ImageFormat, ImageItem, InkConversion, Item, Join,
    Opacity, Orientation, Outline, Page, PathCommand, PathItem, Point, Rect, Rgb, TilingItem, Turn,
};

use crate::{
    MAX_GROUP_DEPTH, PixelOrder, PixelRegion, Pixmap, RasterClient, RasterError, RasterFailure,
    RasterRequest, RasterResponse, RasterTiming, RasterWorkerEngine, RequestIdentity,
    ResourceDigest, Warned, Warning, Warnings, WireError, page_size, render_page,
};

const DPI: u32 = 96;

const INK: Rgb = Rgb {
    r: 200,
    g: 30,
    b: 60,
};

/// A point `x` and `y` points from the page's top left corner.
fn point(x: i32, y: i32) -> Point {
    Point { x: pt(x), y: pt(y) }
}

/// An outline of each kind of path command, from (`x`, `y`).
fn outline(x: i32, y: i32) -> Vec<PathCommand> {
    vec![
        PathCommand::MoveTo(point(x, y)),
        PathCommand::LineTo(point(x + 50, y)),
        PathCommand::QuadTo(point(x + 60, y + 10), point(x + 50, y + 30)),
        PathCommand::CubicTo(
            point(x + 40, y + 40),
            point(x + 20, y + 40),
            point(x + 10, y + 30),
        ),
        PathCommand::Close,
    ]
}

/// A quarter turn.
const TURN: Turn = Turn {
    xx: 0,
    yx: Turn::SCALE,
    xy: -Turn::SCALE,
    yy: 0,
};

/// A run of four glyphs of `font` with an outline, turned, unfilled and with an effect.
fn glyphs(font: FontId) -> Item {
    let glyphs = (0..4)
        .map(|index: i32| Glyph {
            id: u32::try_from(36 + index).expect("a glyph ID"),
            x: pt(40 + 12 * index),
            y: pt(60),
            text_start: 0,
            text_end: 0,
        })
        .collect();
    Item::Glyphs(GlyphRun {
        font,
        size: pt(14),
        color: INK,
        text: String::new(),
        glyphs,
        outline: Some(Outline {
            width: pt(1),
            color: Rgb::BLACK,
            join: Join::Miter,
        }),
        filled: false,
        effect: true,
        turn: Some(TURN),
    })
}

/// A PNG picture of 8 by 8 pixels at half opacity, with every color effect and the ink table.
fn picture() -> Image {
    let pixels = image::RgbaImage::from_fn(8, 8, |x, y| {
        let x = u8::try_from(x * 30).expect("a channel");
        image::Rgba([x, 90, u8::try_from(y * 30).expect("a channel"), 255])
    });
    let mut image = encoded(pixels, image::ImageFormat::Png).expect("a PNG file");
    image.opacity = Opacity::clamped(Opacity::FULL.share() / 2);
    image.color = ImageColor::Effects(Arc::from(vec![
        ColorEffect::Luminance {
            bright: 10_000,
            contrast: -5_000,
        },
        ColorEffect::BiLevel { threshold: 40_000 },
        ColorEffect::Duotone {
            dark: Rgb::BLACK,
            light: INK,
        },
        ColorEffect::ColorChange {
            from: INK,
            to: Rgb::BLACK,
            to_alpha: 128,
            use_alpha: true,
        },
        ColorEffect::Gray709,
    ]));
    image.inks = InkConversion::InkTable;
    image
}

/// The paints of a page: a rectangle, a path, an axial and a radial gradient, a tiling and an
/// image.
fn paints(image: &Image) -> Vec<Item> {
    let stops = vec![
        GradientStop::new(GradientStop::START, INK),
        GradientStop::new(GradientStop::END, Rgb::BLACK),
    ];
    let radial = GradientItem::radial(
        outline(200, 300),
        FillRule::NonZero,
        (point(220, 320), pt(2)),
        (point(230, 330), pt(30)),
        stops.clone(),
    );
    vec![
        Item::Rect(Rect {
            x: pt(20),
            y: pt(100),
            width: pt(80),
            height: pt(20),
            color: INK,
        }),
        Item::Path(PathItem {
            commands: outline(20, 140),
            color: INK,
            fill_rule: FillRule::EvenOdd,
        }),
        Item::Gradient(GradientItem::new(
            outline(120, 140),
            FillRule::NonZero,
            (point(120, 140), point(180, 180)),
            stops,
        )),
        Item::Gradient(radial),
        Item::Tiling(TilingItem::new(
            outline(300, 140),
            FillRule::EvenOdd,
            point(300, 140),
            (pt(8), pt(8)),
            Some(TURN),
            image.clone(),
        )),
        Item::Image(ImageItem {
            x: pt(40),
            y: pt(400),
            width: pt(64),
            height: pt(48),
            clip: Some(Clip {
                x: pt(44),
                y: pt(404),
                width: pt(50),
                height: pt(30),
            }),
            turn: Some(TURN),
            image: image.clone(),
        }),
    ]
}

/// Groups of each kind of places, one inside another, with clips and an opacity.
fn groups() -> Item {
    let rect = || {
        Item::Rect(Rect {
            x: pt(400),
            y: pt(500),
            width: pt(40),
            height: pt(10),
            color: INK,
        })
    };
    let dashes = Group::of_dashes(vec![rect()], [pt(400), pt(500), pt(30), pt(10)], true);
    let stroked = Group {
        items: vec![rect(), Item::Group(dashes)],
        clip: Some(GroupClip {
            commands: outline(390, 490),
            fill_rule: FillRule::EvenOdd,
        }),
        places: GroupPlaces::Stroked { width: pt(1) },
        opacity: Opacity::clamped(30_000),
    };
    let points = Group {
        places: GroupPlaces::Points,
        ..Group::new(vec![Item::Group(stroked)])
    };
    let clip = GroupClip::rect(pt(380), pt(480), pt(200), pt(100));
    let cell = Group::of_cell(vec![Item::Group(points)], clip.clone());
    Item::Group(Group::of_page(vec![Item::Group(cell)], clip))
}

/// A landscape page with an item of every kind, and the fonts of its glyphs.
fn every_kind() -> (FontDb, Page) {
    let (fonts, font) = carlito().expect("Carlito");
    let mut items = vec![glyphs(font)];
    items.extend(paints(&picture()));
    items.push(groups());
    let page = Page::new(pt(792), pt(612), Orientation::Landscape, items);
    (fonts, page)
}

/// The whole of `page` at [`DPI`].
fn whole(page: &Page) -> PixelRegion {
    let (width, height) = page_size(page, DPI).expect("a page size");
    PixelRegion {
        x: 0,
        y: 0,
        width,
        height,
    }
}

/// A clock that always gives the same time.
fn no_time() -> Duration {
    Duration::ZERO
}

#[test]
fn a_request_of_every_kind_of_item_reads_back_as_it_was() {
    let (fonts, page) = every_kind();
    let mut client = RasterClient::new(3, PixelOrder::Bgra);
    let request = client.request(&page, &fonts, (4, 9), whole(&page), DPI);
    assert_eq!(request.font_files.len(), 1);
    assert_eq!(request.image_files.len(), 1);
    let bytes = request.to_bytes().expect("the bytes");
    assert_eq!(RasterRequest::from_bytes(&bytes), Ok(request));
}

#[test]
fn a_request_that_goes_through_bytes_draws_the_viewer_page() {
    let (fonts, page) = every_kind();
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let request = client.request(&page, &fonts, (0, 1), whole(&page), DPI);
    let request = RasterRequest::from_bytes(&request.to_bytes().expect("the bytes"));
    let response = RasterWorkerEngine::new().execute(request.expect("a request"), &no_time);
    let header = response.to_bytes().expect("the bytes");
    let drawn = response.drawing.expect("a drawing");
    let pixels = drawn.value.clone().into_data();
    let response = RasterResponse::from_bytes(&header, pixels).expect("a response");
    assert_eq!(client.receive(&response), Ok(()));
    let local = render_page(&page, &fonts, DPI).expect("the page");
    assert_eq!(response.drawing.map(|drawn| drawn.value), Ok(local.value));
}

/// A response of `drawing` to the request 5 of page 2.
fn response(drawing: Result<Warned<Pixmap>, RasterFailure>) -> RasterResponse {
    RasterResponse {
        identity: RequestIdentity {
            doc_gen: 8,
            request_id: 5,
            page_index: 2,
            page_version: 11,
            dpi: 144,
        },
        region: PixelRegion {
            x: 1,
            y: 2,
            width: 3,
            height: 2,
        },
        drawing,
        timing: RasterTiming {
            resources: Duration::from_micros(1_250),
            drawing: Duration::from_millis(31),
        },
        evicted: vec![
            ResourceDigest::of(b"a font"),
            ResourceDigest::of(b"a picture"),
        ],
    }
}

/// `response` in bytes and read back, with the pixels of its drawing apart.
fn read_back(response: &RasterResponse) -> Result<RasterResponse, WireError> {
    let pixels = response
        .drawing
        .as_ref()
        .map_or_else(|_| Vec::new(), |drawn| drawn.value.data().to_vec());
    RasterResponse::from_bytes(&response.to_bytes()?, pixels)
}

#[test]
fn a_drawing_with_warnings_reads_back_with_its_pixels() {
    let pixmap = Pixmap::new(3, 2, (0..24).collect()).expect("a pixmap");
    let mut warnings = Warnings::new();
    let skipped = Warning::ImageSkipped {
        format: ImageFormat::Tiff,
        fault: ImageFault::Data,
    };
    warnings.add(skipped, 2);
    warnings.push(Warning::GlyphSkipped {
        font: FontId::from_index(3),
        glyph: 7,
        cause: OutlineError::Unreadable,
    });
    for order in [PixelOrder::Rgba, PixelOrder::Bgra] {
        let drawn = Warned::new(pixmap.clone().in_order(order), warnings.clone());
        let drawing = response(Ok(drawn));
        assert_eq!(read_back(&drawing), Ok(drawing));
    }
}

#[test]
fn each_failure_reads_back_as_it_was() {
    let file = ResourceDigest::of(b"a font file");
    let font = FontId::from_index(2);
    let failures = [
        RasterFailure::Missing(vec![file, ResourceDigest::of(b"a picture")]),
        RasterFailure::Font {
            file,
            error: FontError::BadTable("hmtx"),
        },
        RasterFailure::Font {
            file,
            error: FontError::NotAFont,
        },
        RasterFailure::Font {
            file,
            error: FontError::TooManyFaces,
        },
        RasterFailure::Images { named: 3, held: 2 },
        RasterFailure::Raster(RasterError::PageSize),
        RasterFailure::Raster(RasterError::TooManyPixels {
            width: 90_000,
            height: 4,
        }),
        RasterFailure::Raster(RasterError::UnknownFont(font)),
        RasterFailure::Raster(RasterError::UnknownGlyph { font, glyph: 9 }),
    ];
    for failure in failures {
        let failed = response(Err(failure));
        assert_eq!(read_back(&failed), Ok(failed));
    }
}

#[test]
fn bytes_cut_short_or_followed_by_more_do_not_read() {
    let (fonts, page) = every_kind();
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let bytes = client
        .request(&page, &fonts, (0, 1), whole(&page), DPI)
        .to_bytes()
        .expect("the bytes");
    for end in 0..bytes.len() {
        let cut = bytes.get(..end).expect("a part of the bytes");
        assert!(RasterRequest::from_bytes(cut).is_err(), "cut at {end}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(RasterRequest::from_bytes(&longer), Err(WireError::Trailing));
}

#[test]
fn a_response_is_not_a_request_and_pixels_must_fill_the_drawing() {
    let failed = response(Err(RasterFailure::Raster(RasterError::PageSize)));
    let bytes = failed.to_bytes().expect("the bytes");
    assert_eq!(
        RasterRequest::from_bytes(&bytes),
        Err(WireError::Kind {
            what: "message",
            kind: 2
        })
    );
    assert_eq!(
        RasterResponse::from_bytes(&bytes, vec![0; 4]),
        Err(WireError::Pixels)
    );
    let pixmap = Pixmap::new(3, 2, vec![255; 24]).expect("a pixmap");
    let drawn = response(Ok(Warned::new(pixmap, Warnings::new())));
    let bytes = drawn.to_bytes().expect("the bytes");
    assert_eq!(
        RasterResponse::from_bytes(&bytes, vec![255; 20]),
        Err(WireError::Pixels)
    );
}

/// A page of a rectangle inside `depth` groups.
fn nested(depth: usize) -> Page {
    let rect = Item::Rect(Rect {
        x: pt(10),
        y: pt(10),
        width: pt(10),
        height: pt(10),
        color: INK,
    });
    let item = (0..depth).fold(rect, |item, _| Item::Group(Group::new(vec![item])));
    page(100, 100, vec![item])
}

#[test]
fn groups_read_up_to_the_depth_limit() {
    let fonts = FontDb::new();
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let mut bytes_of = |page: &Page| {
        let request = client.request(page, &fonts, (0, 1), whole(page), DPI);
        (request.page.clone(), request.to_bytes().expect("the bytes"))
    };
    let (deepest, bytes) = bytes_of(&nested(MAX_GROUP_DEPTH));
    let read = RasterRequest::from_bytes(&bytes).expect("a request");
    assert_eq!(read.page, deepest);
    let (_, bytes) = bytes_of(&nested(MAX_GROUP_DEPTH + 1));
    assert_eq!(RasterRequest::from_bytes(&bytes), Err(WireError::Depth));
}

#[test]
fn a_table_that_the_byte_form_does_not_list_has_no_byte_form() {
    let failed = response(Err(RasterFailure::Font {
        file: ResourceDigest::of(b"a font file"),
        error: FontError::BadTable("zzzz"),
    }));
    assert_eq!(failed.to_bytes(), Err(WireError::Unwritable("font table")));
}
