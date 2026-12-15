//! Tests that write display lists with glyphs from Carlito and read the PDF back with hayro.

use f_office_fonts::{FontDb, FontId};
use f_office_paint::testing::{
    CARLITO, carlito, encoded, encoded_with_profile, image_item, page, pt, rect, zero_png,
};
use f_office_paint::{
    self as paint, Clip, DisplayList, Glyph, GlyphRun, GradientItem, GradientStop, Group,
    GroupClip, ImageFault, ImageFormat, Item, Orientation, Page, Painted, PathCommand, PathItem,
    Rect, Rgb, TilingItem,
};
use f_office_units::Length;
use hayro::hayro_interpret::font::GlyphRun as ShownRun;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::pattern::Pattern;
use hayro::hayro_interpret::shading::ShadingType;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, FillRule, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, interpret_page,
};
use hayro::hayro_syntax::object::dict::keys::MEDIA_BOX;
use hayro::hayro_syntax::object::{Array, ObjectIdentifier};
use hayro::hayro_syntax::{Filter, Pdf};
use hayro::kurbo::{Affine, BezPath, Join, Point, Rect as Area, Shape};

use super::{Error, Warning, write_pdf as write_warned};

/// The half-EMUs of a point.
const POINT: i64 = Length::UNITS_PER_POINT;

const RED: Rgb = Rgb { r: 200, g: 0, b: 0 };
const TEAL: Rgb = Rgb {
    r: 10,
    g: 120,
    b: 130,
};

/// The PDF of a display list without its warnings, for the tests that do not read them.
fn write_pdf(list: &DisplayList, fonts: &FontDb) -> Result<Vec<u8>, Error> {
    write_warned(list, fonts).map(|written| written.value)
}

/// Where a run starts and how its glyphs move away from their natural positions.
#[derive(Clone, Copy)]
struct Placement {
    /// The origin of the first glyph, in half-EMUs.
    x: i64,
    y: i64,
    /// Space added after each glyph, in half-EMUs, as justification adds it.
    extra: i64,
    /// The distance that every second glyph moves up, in half-EMUs.
    rise: i64,
}

impl Placement {
    fn at(x: i64, y: i64) -> Self {
        Self {
            x,
            y,
            extra: 0,
            rise: 0,
        }
    }
}

/// Lays out `text` in Carlito with one glyph for each character, each after the advance of the
/// one before it.
fn run(fonts: &FontDb, font: FontId, text: &str, size: Length, color: Rgb, at: Placement) -> Item {
    let units_per_em = i64::from(fonts.metrics(font).unwrap().units_per_em);
    let mut x = at.x;
    let mut glyphs = Vec::new();
    for (index, (start, ch)) in text.char_indices().enumerate() {
        let id = fonts.glyph_id(font, ch).unwrap();
        let rise = if index % 2 == 1 { at.rise } else { 0 };
        glyphs.push(Glyph {
            id,
            x: Length::from_units(x),
            y: Length::from_units(at.y - rise),
            text_start: u32::try_from(start).unwrap(),
            text_end: u32::try_from(start + ch.len_utf8()).unwrap(),
        });
        let advance = i64::from(fonts.advance(font, id).unwrap());
        x += advance * size.units() / units_per_em + at.extra;
    }
    Item::Glyphs(GlyphRun {
        font,
        size,
        color,
        text: text.to_owned(),
        glyphs,
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    })
}

/// Two pages with runs at sizes, colors, spacings and baselines that do not fall on whole
/// points, and with rectangles.
fn sample(fonts: &FontDb, font: FontId) -> DisplayList {
    let size = |units| Length::from_units(units);
    let first = Page::new(
        pt(612),
        pt(792),
        Orientation::Portrait,
        vec![
            run(
                fonts,
                font,
                "Hello, PDF world!",
                pt(12),
                Rgb::BLACK,
                Placement::at(1_828_813, 1_841_517),
            ),
            Item::Rect(Rect {
                x: size(1_828_813),
                y: size(1_900_000),
                width: pt(80),
                height: size(12_700),
                color: Rgb::BLACK,
            }),
            run(
                fonts,
                font,
                "Justified text, with spaces.",
                size(266_700),
                RED,
                Placement {
                    extra: 4_321,
                    ..Placement::at(1_828_813, 2_500_133)
                },
            ),
            run(
                fonts,
                font,
                "x2y3",
                pt(11),
                TEAL,
                Placement {
                    rise: 76_200,
                    ..Placement::at(2_000_000, 3_000_000)
                },
            ),
        ],
    );
    let second = Page::new(
        size(7_620_127),
        pt(200),
        Orientation::Portrait,
        vec![
            rect(10, 10, 100, 30, TEAL),
            run(
                fonts,
                font,
                "Ünïcödé €",
                pt(24),
                Rgb::BLACK,
                Placement::at(pt(20).units(), pt(100).units()),
            ),
            run(
                fonts,
                font,
                "Z",
                pt(30),
                RED,
                Placement::at(pt(200).units(), pt(150).units()),
            ),
        ],
    );
    DisplayList::new(vec![first, second])
}

/// A glyph that the PDF shows: its text, and its baseline origin in points from the top left
/// corner of the page.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    text: String,
    x: f64,
    y: f64,
    color: [u8; 4],
}

/// An area that the PDF fills: its bounds in points from the top left corner of the page, its
/// color, and whether it fills with the even-odd rule.
#[derive(Clone, Debug, PartialEq)]
struct Filled {
    bounds: [f64; 4],
    color: [u8; 4],
    even_odd: bool,
    /// The product of the opacities of the transparency groups around the fill.
    opacity: f32,
    /// Transformed path endpoints read by `hayro-interpret`.
    points: Vec<(f64, f64)>,
}

/// An area that the PDF fills with an axial or a radial shading.
#[derive(Clone, Debug, PartialEq)]
struct Shaded {
    /// The ends of the axis, or the centres of the circles, in points from the top left corner
    /// of the page.
    axis: (Point, Point),
    /// The radii of the circles of a radial shading in points, or `None` for an axial one.
    radii: Option<(f64, f64)>,
    extend: [bool; 2],
    /// The color of the shading's function at 21 places evenly apart along the axis, from its
    /// start to its end.
    colors: Vec<[u8; 3]>,
}

impl Shaded {
    /// The axial or radial shading of `paint`, or `None` for a color or another pattern.
    fn of(paint: &Paint<'_>) -> Option<Self> {
        let Paint::Pattern(pattern) = paint else {
            return None;
        };
        let Pattern::Shading(shading) = &**pattern else {
            return None;
        };
        let ShadingType::RadialAxial {
            coords,
            domain,
            function,
            extend,
            axial,
        } = &*shading.shading.shading_type
        else {
            return None;
        };
        let coords = coords.map(f64::from);
        let ([x0, y0, x1, y1], radii) = if *axial {
            ([coords[0], coords[1], coords[2], coords[3]], None)
        } else {
            let scale = shading.matrix.determinant().abs().sqrt();
            (
                [coords[0], coords[1], coords[3], coords[4]],
                Some((coords[2] * scale, coords[5] * scale)),
            )
        };
        let axis = (
            shading.matrix * Point::new(x0, y0),
            shading.matrix * Point::new(x1, y1),
        );
        let colors = (0..=20_u8)
            .map(|step| {
                let input = domain[0] + f32::from(step) / 20.0 * (domain[1] - domain[0]);
                let mut out = [0.0_f32; 3];
                function.eval(&[input], &mut out).unwrap();
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                out.map(|value| (value * 255.0).round().clamp(0.0, 255.0) as u8)
            })
            .collect();
        Some(Self {
            axis,
            radii,
            extend: *extend,
            colors,
        })
    }
}

/// An area that the PDF fills with a tiling pattern.
#[derive(Clone, Debug, PartialEq)]
struct Tiled {
    /// The box of the cell and its steps across and down, in the pattern's own space.
    bbox: [f64; 4],
    steps: (f64, f64),
    /// Where the pattern's matrix places the points (0, 0), (1, 0) and (0, 1) of the pattern's
    /// space, in points from the top left corner of the page.
    corners: [Point; 3],
    /// The bounds of each image that the first cell draws, in points from the top left corner
    /// of the page.
    images: Vec<[f64; 4]>,
}

impl Tiled {
    /// The tiling pattern of `paint`, or `None` for a color or another pattern.
    fn of(paint: &Paint<'_>) -> Option<Self> {
        let Paint::Pattern(pattern) = paint else {
            return None;
        };
        let Pattern::Tiling(tiling) = &**pattern else {
            return None;
        };
        let mut cell = Reader::default();
        tiling.interpret(&mut cell, tiling.matrix, false)?;
        Some(Self {
            bbox: corners(tiling.bbox),
            steps: (f64::from(tiling.x_step), f64::from(tiling.y_step)),
            corners: [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
                .map(|(x, y)| tiling.matrix * Point::new(x, y)),
            images: cell.drawn.iter().map(|drawn| drawn.bounds).collect(),
        })
    }
}

/// One page as hayro reads it.
#[derive(Default)]
struct Reader {
    /// The page size in points.
    size: (f32, f32),
    shown: Vec<Shown>,
    /// How far right a step up each glyph goes, over the step: 0 for an upright glyph.
    leans: Vec<f64>,
    /// The color, line width and join of each glyph run that the PDF strokes.
    stroked: Vec<([u8; 4], f32, Join)>,
    filled: Vec<Filled>,
    shaded: Vec<Shaded>,
    tiled: Vec<Tiled>,
    drawn: Vec<Drawn>,
    /// The bounds of each clip path on the clip stack.
    clips: Vec<Area>,
    /// The opacity of each enclosing transparency group.
    opacities: Vec<f32>,
}

/// An image that the PDF draws.
#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    /// The bounds of the whole image in points from the top left corner of the page.
    bounds: [f64; 4],
    /// The bounds of the clips that cut it, intersected.
    clip: Option<[f64; 4]>,
    /// Its size in pixels.
    pixels: (u32, u32),
    /// The stream data of a JPEG image, which the PDF holds without another filter.
    jpeg: Option<Vec<u8>>,
    /// The PDF object of the image.
    object: ObjectIdentifier,
    opacity: f32,
    /// The first decoded RGB and alpha sample, for image color tests.
    sample: Option<([u8; 3], u8)>,
    /// The lengths in points of the image's row and of its column on the page.
    sides: [f64; 2],
    /// The row and the column scaled to the length one: across and down of each.
    turn: [f64; 4],
}

fn corners(area: Area) -> [f64; 4] {
    [area.x0, area.y0, area.x1, area.y1]
}

fn color_of(paint: &Paint<'_>) -> [u8; 4] {
    match paint {
        Paint::Color(color) => color.to_rgba().to_rgba8(),
        Paint::Pattern(_) => [0; 4],
    }
}

impl<'a> Device<'a> for Reader {
    fn draw_glyph_run(&mut self, run: &ShownRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let color = color_of(&props.paint);
        // A run that is filled and stroked comes once for each, and its text counts once.
        if let DrawMode::Stroke(stroke) = mode {
            self.stroked
                .push((color, stroke.line_width, stroke.line_join));
            return;
        }
        self.leans.extend(run.glyphs().iter().map(|glyph| {
            // A step up the glyph goes (c, d) on the page, whose y grows down.
            let [_, _, c, d, _, _] = (props.transform * glyph.transform()).as_coeffs();
            c / -d
        }));
        self.shown.extend(run.glyphs().iter().map(|glyph| {
            let origin = props.transform * glyph.transform() * Point::ORIGIN;
            let text = match glyph.as_unicode() {
                Some(BfString::Char(ch)) => ch.to_string(),
                Some(BfString::String(text)) => text,
                None => String::from("\u{fffd}"),
            };
            Shown {
                text,
                x: origin.x,
                y: origin.y,
                color,
            }
        }));
    }

    fn pop_transparency_group(&mut self) {
        self.opacities.pop();
    }

    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let transformed = props.transform * path.clone();
        let area = transformed.bounding_box();
        let points = transformed
            .elements()
            .iter()
            .filter_map(|el| match *el {
                hayro::hayro_interpret::kurbo::PathEl::MoveTo(p)
                | hayro::hayro_interpret::kurbo::PathEl::LineTo(p) => Some((p.x, p.y)),
                _ => None,
            })
            .collect();
        self.shaded.extend(Shaded::of(&props.paint));
        self.tiled.extend(Tiled::of(&props.paint));
        self.filled.push(Filled {
            bounds: [area.x0, area.y0, area.x1, area.y1],
            color: color_of(&props.paint),
            even_odd: matches!(mode, DrawMode::Fill(FillRule::EvenOdd)),
            opacity: self.opacities.iter().product(),
            points,
        });
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let Image::Raster(raster) = &image else {
            return;
        };
        let pixels = (image.width(), image.height());
        let whole = Area::new(0.0, 0.0, f64::from(pixels.0), f64::from(pixels.1));
        let stream = raster.stream();
        let jpeg = (stream.filters().as_slice() == [Filter::DctDecode])
            .then(|| stream.raw_data().into_owned());
        let mut sample = None;
        raster.with_rgba(
            |data, alpha| {
                use hayro::hayro_interpret::ImageData;
                let color = match data {
                    ImageData::Rgb(rgb) => rgb.data.get(..3).and_then(|v| v.try_into().ok()),
                    ImageData::Luma(luma) => luma.data.first().map(|&v| [v; 3]),
                };
                let alpha = alpha.and_then(|a| a.data.first().copied()).unwrap_or(255);
                sample = color.map(|color| (color, alpha));
            },
            None,
        );
        let origin = props.transform * Point::ORIGIN;
        let row = props.transform * Point::new(f64::from(pixels.0), 0.0) - origin;
        let column = props.transform * Point::new(0.0, f64::from(pixels.1)) - origin;
        let sides = [row.hypot(), column.hypot()];
        let turn = [
            row.x / sides[0],
            row.y / sides[0],
            column.x / sides[1],
            column.y / sides[1],
        ];
        self.drawn.push(Drawn {
            sides,
            turn,
            bounds: corners((props.transform * whole.to_path(0.1)).bounding_box()),
            clip: self
                .clips
                .iter()
                .copied()
                .reduce(|a, b| a.intersect(b))
                .map(corners),
            pixels,
            jpeg,
            object: stream.obj_id(),
            opacity: self.opacities.iter().product(),
            sample,
        });
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.clips.push(clip.path.bounding_box());
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_transparency_group(&mut self, opacity: f32, _: Option<SoftMask<'a>>, _: BlendMode) {
        self.opacities.push(opacity);
    }
}

/// Reads each page of a PDF: its size, the glyphs that it shows and the areas that it fills.
/// The page is turned upright with the height that its media box writes as a decimal, as a
/// reader that reads every number in double precision turns it.
fn read(pdf: &[u8]) -> Vec<Reader> {
    let pdf = Pdf::new(pdf.to_vec()).unwrap();
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings::default();
    let mut pages = Vec::new();
    for page in pdf.pages().iter() {
        let size = page.render_dimensions();
        let bounds = Area::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
        let media = page.raw().get::<Array<'_>>(MEDIA_BOX).unwrap();
        let top = media.iter::<f64>().nth(3).unwrap();
        let transform = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, top]);
        let mut context = Context::new(transform, bounds, &cache, page.xref(), settings.clone());
        let mut reader = Reader {
            size,
            ..Reader::default()
        };
        interpret_page(page, &mut context, &mut reader);
        pages.push(reader);
    }
    pages
}

fn points(length: Length) -> f64 {
    f64::from(i32::try_from(length.units()).unwrap()) / per_point()
}

/// The half-EMUs of a point, as a number of points read from a PDF multiplies them.
fn per_point() -> f64 {
    f64::from(i32::try_from(POINT).unwrap())
}

/// Whether a place in points read from the PDF lies within half a half-EMU of `expected`, so
/// that both round to the same half-EMU.
fn same_place(points: f64, expected: f64) -> bool {
    ((points - expected) * per_point()).abs() < 0.5
}

/// The glyphs of a display list page as the PDF should show them.
fn expected(page: &Page) -> Vec<Shown> {
    let runs = page.painted().into_iter().filter_map(|item| match item {
        Painted::Glyphs(run) => Some(run),
        Painted::Rect(_)
        | Painted::Path(_)
        | Painted::Gradient(_)
        | Painted::Tiling(_)
        | Painted::Image(_)
        | Painted::ClipStart(_)
        | Painted::ClipEnd
        | Painted::LayerStart(_)
        | Painted::LayerEnd => None,
    });
    let mut shown = Vec::new();
    for run in runs {
        let color = [run.color.r, run.color.g, run.color.b, 255];
        shown.extend(run.glyphs.iter().map(|glyph| Shown {
            text: run.glyph_text(glyph).unwrap().to_owned(),
            x: points(glyph.x),
            y: points(glyph.y),
            color,
        }));
    }
    shown
}

/// Returns the largest distance between the glyph origins of the PDF and the display list.
/// The largest distance between a glyph origin in the PDF and in the display list, in
/// half-EMUs.
fn largest_position_error(list: &DisplayList, pdf: &[u8]) -> f64 {
    let read = read(pdf);
    assert_eq!(read.len(), list.pages().len());
    let mut largest: f64 = 0.0;
    for (read, page) in read.iter().zip(list.pages()) {
        let expected = expected(page);
        assert_eq!(read.shown.len(), expected.len());
        for (shown, expected) in read.shown.iter().zip(&expected) {
            largest = largest.max((shown.x - expected.x).hypot(shown.y - expected.y));
        }
    }
    largest * per_point()
}

#[test]
fn writes_one_page_of_the_same_size_for_each_page() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let sizes: Vec<(f32, f32)> = read(&pdf).into_iter().map(|page| page.size).collect();
    assert_eq!(sizes.len(), list.pages().len());
    for (size, page) in sizes.iter().zip(list.pages()) {
        assert!(
            (f64::from(size.0) - points(page.width())).abs() < 0.000_1,
            "{size:?}"
        );
        assert!(
            (f64::from(size.1) - points(page.height())).abs() < 0.000_1,
            "{size:?}"
        );
    }
    assert_eq!(sizes, [(612.0, 792.0), (300.005, 200.0)]);
}

/// The glyph origins that hayro reads from the PDF lie within half a half-EMU of the display
/// list's, so that each comes back at its own half-EMU.
#[test]
fn places_each_glyph_at_its_display_list_origin() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let error = largest_position_error(&list, &pdf);
    assert!(error < 0.5, "{error}");
}

/// How many times the content streams of a PDF give the operator `name`, as a word or at the
/// start of one, which a string or a name may follow without a space between them.
fn operators(pdf: &[u8], name: &[u8]) -> usize {
    let pdf = Pdf::new(pdf.to_vec()).unwrap();
    pdf.objects()
        .into_iter()
        .filter_map(hayro::hayro_syntax::object::Object::into_stream)
        .filter_map(|stream| stream.decoded().ok())
        .map(|content| {
            content
                .split(u8::is_ascii_whitespace)
                .filter(|word| word.starts_with(name))
                .count()
        })
        .sum()
}

/// The glyphs of a run within the reach of one anchor are one text object in which most glyphs
/// go on in the text position of the glyphs before them, and every glyph comes back at its own
/// half-EMU, on a baseline at a whole point as well as between points.
#[test]
fn writes_a_run_as_one_text_object_with_each_glyph_at_its_own_half_emu() {
    let (fonts, font) = carlito().unwrap();
    let text = "Each glyph of a long justified line keeps its own place in one text object.";
    let size = Length::from_units(11 * POINT);
    let items = [100 * POINT, 200 * POINT + 7].map(|y| {
        let at = Placement {
            x: 72 * POINT + 13,
            y,
            extra: 1_237,
            rise: 0,
        };
        run(&fonts, font, text, size, RED, at)
    });
    let list = DisplayList::new(vec![page(612, 792, items.to_vec())]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    // Each line is about 420 pt long: two anchors, each with a reach of 256 pt.
    assert_eq!(operators(&pdf, b"BT"), 4);
    let read = read(&pdf).remove(0);
    let expected = expected(&list.pages()[0]);
    assert_eq!(read.shown.len(), expected.len());
    // Most glyphs go on in the text position of the glyphs before them.
    let positions = operators(&pdf, b"Tm");
    assert!(
        positions * 4 <= expected.len(),
        "{positions} text positions"
    );
    for (shown, glyph) in read.shown.iter().zip(&expected) {
        assert!(
            same_place(shown.x, glyph.x) && same_place(shown.y, glyph.y),
            "{shown:?} {glyph:?}"
        );
    }
}

/// krilla starts a text position of its own at its pen position for a glyph that needs a text
/// span of its own, here the space glyph when it shows a no-break space after it showed a space.
/// Each such glyph still lies at its own half-EMU.
#[test]
fn places_a_glyph_with_a_text_span_of_its_own_at_its_own_half_emu() {
    let (fonts, font) = carlito().unwrap();
    let space = fonts.glyph_id(font, ' ').unwrap();
    let words = [
        "Each", "line", "of", "this", "test", "has", "spaces", "and", "fixed",
    ];
    let text = (0..36)
        .map(|index| words[index % words.len()])
        .collect::<Vec<_>>()
        .join(" \u{a0}");
    let size = Length::from_units(11 * POINT + 1_016);
    let items = (0..12).map(|line| {
        let at = Placement {
            x: 36 * POINT + 977 * line,
            y: (60 + 20 * line) * POINT + 3,
            extra: 1_237 + 101 * line,
            rise: 0,
        };
        let mut item = run(&fonts, font, &text, size, RED, at);
        if let Item::Glyphs(run) = &mut item {
            for glyph in &mut run.glyphs {
                if run.text[glyph.text_start as usize..].starts_with('\u{a0}') {
                    glyph.id = space;
                }
            }
        }
        item
    });
    let list = DisplayList::new(vec![page(1_400, 400, items.collect())]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let key = b"/ActualText";
    let spans: usize = Pdf::new(pdf.clone())
        .unwrap()
        .objects()
        .into_iter()
        .filter_map(hayro::hayro_syntax::object::Object::into_stream)
        .filter_map(|stream| stream.decoded().ok())
        .map(|content| content.windows(key.len()).filter(|w| w == key).count())
        .sum();
    assert!(spans >= 12, "{spans} text spans");
    let read = read(&pdf).remove(0);
    let expected = expected(&list.pages()[0]);
    assert_eq!(read.shown.len(), expected.len());
    for (shown, glyph) in read.shown.iter().zip(&expected) {
        assert!(
            same_place(shown.x, glyph.x) && same_place(shown.y, glyph.y),
            "{shown:?} {glyph:?}"
        );
    }
}

/// The boxes of the forms of a PDF, from their `/BBox` arrays.
fn form_boxes(pdf: &[u8]) -> Vec<Vec<f64>> {
    let key = b"/BBox";
    (0..pdf.len())
        .filter(|&at| pdf[at..].starts_with(key))
        .map(|at| {
            let rest = &pdf[at + key.len()..];
            let start = rest.iter().position(|&byte| byte == b'[').unwrap() + 1;
            let end = rest.iter().position(|&byte| byte == b']').unwrap();
            std::str::from_utf8(&rest[start..end])
                .unwrap()
                .split_ascii_whitespace()
                .map(|number| number.parse().unwrap())
                .collect()
        })
        .collect()
}

/// When the glyphs of a run are one text object, the box of the form that holds them still
/// reaches past the last glyph's advance, so that a reader draws all of its ink.
#[test]
fn bounds_the_drawing_of_a_run_past_its_last_glyph() {
    let (fonts, font) = carlito().unwrap();
    // Far longer than the font's box, which krilla places at the start of the run.
    let item = run(
        &fonts,
        font,
        "Basic paragraph",
        pt(24),
        RED,
        Placement::at(0, 1_000_000),
    );
    let Item::Glyphs(glyphs) = &item else {
        unreachable!("a run gives glyphs");
    };
    let last = glyphs.glyphs.last().unwrap();
    let units = f64::from(fonts.metrics(font).unwrap().units_per_em);
    let advance = f64::from(fonts.advance(font, last.id).unwrap()) / units * 24.0;
    let right = last.x.points_f64() + advance;
    let pdf = write_pdf(&DisplayList::new(vec![page(300, 100, vec![item])]), &fonts).unwrap();
    assert_eq!(operators(&pdf, b"BT"), 1, "the run is one text object");
    let boxes = form_boxes(&pdf);
    assert_ne!(boxes, Vec::<Vec<f64>>::new());
    assert!(
        boxes.iter().all(|area| area[2] >= right),
        "{boxes:?} {right}"
    );
}

/// Whether a distance in points read from the PDF rounds to the half-EMUs `units`.
fn reads_as(points: f64, units: i64) -> bool {
    same_place(
        points,
        f64::from(i32::try_from(units).unwrap()) / per_point(),
    )
}

/// An A3 page with a long justified run, a turned run, a rectangle, a path
/// and an image low on the page, each at places that fall between whole points.
fn low_on_a_large_page(fonts: &FontDb, font: FontId) -> DisplayList {
    let line = "Places low on a large page come back at their own half-EMU, glyph by glyph.";
    let justified = run(
        fonts,
        font,
        line,
        Length::from_units(279_407),
        Rgb::BLACK,
        Placement {
            extra: 4_321,
            rise: 1_777,
            ..Placement::at(pt(40).units() + 7, pt(1_100).units() + 13)
        },
    );
    let mut turned = run(
        fonts,
        font,
        "Turned",
        pt(14),
        RED,
        Placement::at(pt(700).units() + 11, pt(1_000).units() + 5),
    );
    if let Item::Glyphs(glyphs) = &mut turned {
        // A quarter turn, with each glyph below the one before it.
        glyphs.turn = Some(paint::Turn {
            xx: 0,
            yx: 1_000_000,
            xy: -1_000_000,
            yy: 0,
        });
        let first = glyphs.glyphs[0].clone();
        for glyph in &mut glyphs.glyphs {
            let along = glyph.x.units() - first.x.units();
            glyph.x = first.x;
            glyph.y = Length::from_units(first.y.units() + along);
        }
    }
    let at = |units: i64| Length::from_units(units);
    let filled = Item::Rect(Rect {
        x: at(pt(600).units() + 3),
        y: at(pt(1_150).units() + 9),
        width: at(pt(200).units() + 1),
        height: at(12_701),
        color: TEAL,
    });
    let corner = |x: i64, y: i64| paint::Point { x: at(x), y: at(y) };
    let path = Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(corner(pt(520).units() + 1, pt(1_120).units() + 3)),
            PathCommand::LineTo(corner(pt(560).units() + 5, pt(1_121).units() + 7)),
            PathCommand::LineTo(corner(pt(540).units() + 9, pt(1_140).units() + 11)),
            PathCommand::Close,
        ],
        color: RED,
        fill_rule: paint::FillRule::NonZero,
    });
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let mut picture = image_item(&png, (600, 1_050, 40, 30), None);
    if let Item::Image(image) = &mut picture {
        image.x = at(image.x.units() + 17);
        image.y = at(image.y.units() + 19);
        image.width = at(image.width.units() + 3);
    }
    let items = vec![justified, turned, filled, path, picture];
    DisplayList::new(vec![Page::new(
        // A3 in twentieths of a point, 841.9 by 1,190.55 points, which single precision does
        // not hold.
        Length::from_units(16_838 * 1_270),
        Length::from_units(23_811 * 1_270),
        Orientation::Portrait,
        items,
    )])
}

/// Single precision holds a place of 512 points or more only to about 1.5 half-EMUs, and a
/// run's advances add a rounding at each glyph; the anchors and the text position of each
/// glyph give each place back at its own half-EMU.
#[test]
fn gives_each_place_back_at_its_own_half_emu_low_on_a_large_page() {
    let (fonts, font) = carlito().unwrap();
    let list = low_on_a_large_page(&fonts, font);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let read = read(&pdf).remove(0);
    let expected = expected(&list.pages()[0]);
    assert_eq!(read.shown.len(), expected.len());
    // The expected places are whole half-EMUs, so the PDF's place lies within half a
    // half-EMU of the expected one.
    for (shown, glyph) in read.shown.iter().zip(&expected) {
        assert!(
            same_place(shown.x, glyph.x) && same_place(shown.y, glyph.y),
            "{shown:?} {glyph:?}"
        );
    }
    let [rect, path] = [&read.filled[0], &read.filled[1]];
    let rect_edges = [600 * POINT + 3, 1_150 * POINT + 9, 800 * POINT + 4, 0];
    let rect_bottom = 1_150 * POINT + 9 + 12_701;
    let rect_units = [rect_edges[0], rect_edges[1], rect_edges[2], rect_bottom];
    let path_units = [
        520 * POINT + 1,
        1_120 * POINT + 3,
        560 * POINT + 5,
        1_140 * POINT + 11,
    ];
    for (bounds, units) in [(rect.bounds, rect_units), (path.bounds, path_units)] {
        let read_back = bounds.iter().zip(units).all(|(&p, u)| reads_as(p, u));
        assert!(read_back, "{bounds:?} {units:?}");
    }
    let image = [
        600 * POINT + 17,
        1_050 * POINT + 19,
        640 * POINT + 20,
        1_080 * POINT + 19,
    ];
    let bounds = read.drawn[0].bounds;
    let read_back = bounds.iter().zip(image).all(|(&p, u)| reads_as(p, u));
    assert!(read_back, "{bounds:?} {image:?}");
}

#[test]
fn keeps_the_text_and_color_of_each_glyph() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let pdf = write_pdf(&list, &fonts).unwrap();
    for (read, page) in read(&pdf).iter().zip(list.pages()) {
        let texts = |glyphs: &[Shown]| glyphs.iter().map(|g| g.text.clone()).collect::<String>();
        let colors = |glyphs: &[Shown]| glyphs.iter().map(|g| g.color).collect::<Vec<_>>();
        let expected = expected(page);
        assert_eq!(texts(&read.shown), texts(&expected));
        assert_eq!(colors(&read.shown), colors(&expected));
    }
    let runs: String = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.text.as_str()),
            Item::Rect(_)
            | Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_)
            | Item::Image(_)
            | Item::Group(_) => None,
        })
        .collect();
    assert_eq!(runs, "Hello, PDF world!Justified text, with spaces.x2y3");
}

/// Writes "Hi" in red with a yellow outline of `width` and reads the page back.
fn outlined_page(width: Length) -> Reader {
    let (fonts, font) = carlito().unwrap();
    let mut item = run(&fonts, font, "Hi", pt(24), RED, Placement::at(0, 1_000_000));
    if let Item::Glyphs(glyphs) = &mut item {
        glyphs.outline = Some(paint::Outline {
            width,
            color: Rgb {
                r: 255,
                g: 255,
                b: 0,
            },
            join: paint::Join::Round,
        });
    }
    let list = DisplayList::new(vec![page(200, 100, vec![item])]);
    read(&write_pdf(&list, &fonts).unwrap()).remove(0)
}

#[test]
fn strokes_each_glyph_of_a_run_with_an_outline_once_with_round_joins() {
    let page = outlined_page(Length::from_emus(11_112).unwrap());
    // The two glyphs go on in one text position, which is stroked once.
    assert_eq!(page.stroked.len(), 1);
    let all = page.stroked.iter().all(|&(color, width, join)| {
        color == [255, 255, 0, 255] && (width - 0.875).abs() < 1e-4 && matches!(join, Join::Round)
    });
    assert!(all, "{:?}", page.stroked);
    // The text and its fill stay as they are.
    let text: String = page.shown.iter().map(|g| g.text.as_str()).collect();
    assert_eq!(text, "Hi");
    assert_eq!(page.shown[0].color, [200, 0, 0, 255]);
}

#[test]
fn leaves_out_an_outline_without_width() {
    assert_eq!(outlined_page(Length::ZERO).stroked.len(), 0);
}

#[test]
fn writes_the_same_bytes_every_time() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let first = write_pdf(&list, &fonts).unwrap();
    let (other_fonts, other_font) = carlito().unwrap();
    let second = write_pdf(&sample(&other_fonts, other_font), &other_fonts).unwrap();
    assert_eq!(first, second);
    assert!(first.starts_with(b"%PDF-1.7"));
}

#[test]
fn shows_a_glyph_for_several_characters_once() {
    let (fonts, font) = carlito().unwrap();
    let ligature = fonts.glyph_id(font, '\u{fb01}').unwrap();
    let mut item = run(
        &fonts,
        font,
        "a fine",
        pt(12),
        Rgb::BLACK,
        Placement::at(0, pt(50).units()),
    );
    let Item::Glyphs(glyph_run) = &mut item else {
        unreachable!()
    };
    // "fi" becomes one glyph that shows two characters.
    glyph_run.glyphs[2].id = ligature;
    glyph_run.glyphs[2].text_end = 4;
    glyph_run.glyphs.remove(3);
    let list = DisplayList::new(vec![page(100, 100, vec![item])]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let shown = &read(&pdf)[0].shown;
    let texts: Vec<&str> = shown.iter().map(|glyph| glyph.text.as_str()).collect();
    assert_eq!(texts, ["a", " ", "fi", "n", "e"]);
    assert!(largest_position_error(&list, &pdf) < 0.5);
}

#[test]
fn skips_runs_without_glyphs_or_size_and_rectangles_without_area() {
    let (fonts, font) = carlito().unwrap();
    let empty = Item::Glyphs(GlyphRun {
        font,
        size: pt(12),
        color: Rgb::BLACK,
        text: String::new(),
        glyphs: Vec::new(),
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    });
    let sizeless = run(
        &fonts,
        font,
        "gone",
        Length::ZERO,
        Rgb::BLACK,
        Placement::at(0, 0),
    );
    let flat = rect(1, 1, 0, 5, RED);
    let thin = rect(1, 1, 5, 0, RED);
    let page = |items| {
        DisplayList::new(vec![Page::new(
            pt(10),
            pt(10),
            Orientation::Portrait,
            items,
        )])
    };
    let skipped = write_pdf(&page(vec![empty, sizeless, flat, thin]), &fonts).unwrap();
    assert_eq!(skipped, write_pdf(&page(vec![]), &fonts).unwrap());
    let read = &read(&skipped)[0];
    assert_eq!((read.shown.len(), read.filled.len()), (0, 0));
}

#[test]
fn fills_each_rectangle_at_its_place_in_its_color() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let filled: Vec<Vec<Filled>> = read(&write_pdf(&list, &fonts).unwrap())
        .into_iter()
        .map(|page| page.filled)
        .collect();
    let black = [0, 0, 0, 255];
    let teal = [TEAL.r, TEAL.g, TEAL.b, 255];
    let wanted = [
        vec![([72.0, 74.803, 152.0, 75.303], black)],
        vec![([10.0, 10.0, 110.0, 40.0], teal)],
    ];
    for (filled, wanted) in filled.iter().zip(&wanted) {
        assert_eq!(filled.len(), wanted.len());
        for (area, (bounds, color)) in filled.iter().zip(wanted) {
            assert_eq!(area.color, *color);
            for (edge, wanted_edge) in area.bounds.iter().zip(bounds) {
                assert!((edge - wanted_edge).abs() < 0.001, "{area:?}");
            }
        }
    }
}

#[test]
fn paints_the_items_of_a_layer_in_a_transparency_group_at_its_opacity() {
    // A black square, then a layer at 40% of two teal squares that overlap, then a black
    // square again: the teal squares fill inside a transparency group of opacity 0.4, which
    // their fills keep at their own full alpha, and the squares around the layer are opaque.
    let fonts = FontDb::new();
    let layer = Item::Group(Group::at_opacity(
        vec![rect(1, 1, 4, 4, TEAL), rect(3, 3, 4, 4, TEAL)],
        paint::Opacity::clamped(40_000),
    ));
    let items = vec![
        rect(0, 0, 2, 2, Rgb::BLACK),
        layer,
        rect(8, 8, 2, 2, Rgb::BLACK),
    ];
    let pdf = write_pdf(&DisplayList::new(vec![page(10, 10, items)]), &fonts).unwrap();
    let filled = &read(&pdf)[0].filled;
    let opacities: Vec<f32> = filled.iter().map(|area| area.opacity).collect();
    assert_eq!(opacities, [1.0, 0.4, 0.4, 1.0]);
    let teal = [TEAL.r, TEAL.g, TEAL.b, 255];
    assert!(
        filled[1..3].iter().all(|area| area.color == teal),
        "{filled:?}"
    );
}

#[test]
fn fills_rectangles_with_negative_sides_from_the_other_edge() {
    let fonts = FontDb::new();
    let page = |item| {
        DisplayList::new(vec![Page::new(
            pt(10),
            pt(10),
            Orientation::Portrait,
            vec![item],
        )])
    };
    let forward = write_pdf(&page(rect(2, 3, 4, 5, RED)), &fonts).unwrap();
    let backward = write_pdf(&page(rect(6, 8, -4, -5, RED)), &fonts).unwrap();
    assert_eq!(forward, backward);
    let area = &read(&forward)[0].filled[0];
    assert_eq!(area.bounds, [2.0, 3.0, 6.0, 8.0]);
}

#[test]
fn fills_each_path_with_its_curves_color_and_rule() {
    let at = |x, y| paint::Point { x: pt(x), y: pt(y) };
    // A square from (1, 1) to (9, 9) whose lower right corner is a quadratic curve and whose
    // lower left corner is a cubic curve.
    let commands = vec![
        PathCommand::MoveTo(at(1, 1)),
        PathCommand::LineTo(at(9, 1)),
        PathCommand::LineTo(at(9, 5)),
        PathCommand::QuadTo(at(9, 9), at(5, 9)),
        PathCommand::CubicTo(at(3, 9), at(1, 7), at(1, 5)),
        PathCommand::Close,
    ];
    let path = |fill_rule| {
        Item::Path(PathItem {
            commands: commands.clone(),
            color: TEAL,
            fill_rule,
        })
    };
    let empty = Item::Path(PathItem {
        commands: Vec::new(),
        color: RED,
        fill_rule: paint::FillRule::NonZero,
    });
    let list = DisplayList::new(vec![Page::new(
        pt(10),
        pt(10),
        Orientation::Portrait,
        vec![
            path(paint::FillRule::NonZero),
            path(paint::FillRule::EvenOdd),
            empty,
        ],
    )]);
    let filled = &read(&write_pdf(&list, &FontDb::new()).unwrap())[0].filled;
    let rules: Vec<bool> = filled.iter().map(|area| area.even_odd).collect();
    assert_eq!(rules, [false, true]);
    for area in filled {
        assert_eq!(area.color, [TEAL.r, TEAL.g, TEAL.b, 255]);
        for (edge, wanted) in area.bounds.iter().zip([1.0, 1.0, 9.0, 9.0]) {
            assert!((edge - wanted).abs() < 0.001, "{area:?}");
        }
    }
}

#[test]
fn fills_a_path_with_an_axial_shading_that_gives_the_colors_of_its_gradient() {
    let at = |x, y| paint::Point { x: pt(x), y: pt(y) };
    let commands = vec![
        PathCommand::MoveTo(at(100, 100)),
        PathCommand::LineTo(at(300, 100)),
        PathCommand::LineTo(at(300, 150)),
        PathCommand::LineTo(at(100, 150)),
        PathCommand::Close,
    ];
    // The axis runs from the top right corner to the left, twice as long as the shape, with two
    // stops at the same place in the middle, as Word's gradients of charts have.
    let stops = vec![
        GradientStop::new(GradientStop::START, Rgb::WHITE),
        GradientStop::new(250_000, TEAL),
        GradientStop::new(500_000, RED),
        GradientStop::new(500_000, Rgb { r: 0, g: 0, b: 90 }),
        GradientStop::new(GradientStop::END, Rgb::BLACK),
    ];
    let gradient = GradientItem::new(
        commands,
        paint::FillRule::NonZero,
        (at(300, 100), at(-100, 100)),
        stops,
    );
    let flat = GradientItem::new(
        gradient.commands.clone(),
        paint::FillRule::NonZero,
        (at(300, 100), at(300, 100)),
        gradient.stops.clone(),
    );
    let list = DisplayList::new(vec![Page::new(
        pt(400),
        pt(400),
        Orientation::Portrait,
        vec![Item::Gradient(gradient.clone()), Item::Gradient(flat)],
    )]);
    let page = &read(&write_pdf(&list, &FontDb::new()).unwrap())[0];
    let [shaded] = page.shaded.as_slice() else {
        panic!("not one shading: {:?}", page.shaded);
    };
    assert!(same_place(shaded.axis.0.x, 300.0) && same_place(shaded.axis.0.y, 100.0));
    assert!(same_place(shaded.axis.1.x, -100.0) && same_place(shaded.axis.1.y, 100.0));
    assert_eq!(shaded.extend, [true, true]);
    assert_colors_of(shaded, &gradient);
    // An axis without length fills the shape with the color of its start.
    assert_eq!(page.filled.len(), 2);
    assert_eq!(page.filled[1].color, [255, 255, 255, 255]);
    assert_eq!(shaded.radii, None);
}

#[test]
fn fills_a_path_with_a_radial_shading_of_the_circles_of_its_gradient() {
    let at = |x, y| paint::Point { x: pt(x), y: pt(y) };
    let commands = vec![
        PathCommand::MoveTo(at(100, 100)),
        PathCommand::LineTo(at(300, 100)),
        PathCommand::LineTo(at(300, 150)),
        PathCommand::LineTo(at(100, 150)),
        PathCommand::Close,
    ];
    let stops = vec![
        GradientStop::new(GradientStop::START, Rgb::WHITE),
        GradientStop::new(GradientStop::END, TEAL),
    ];
    let gradient = GradientItem::radial(
        commands,
        paint::FillRule::NonZero,
        (at(200, 125), pt(0)),
        (at(210, 120), pt(150)),
        stops,
    );
    // Two circles that are one fill the shape with the color of the start.
    let flat = GradientItem::radial(
        gradient.commands.clone(),
        paint::FillRule::NonZero,
        (at(200, 125), pt(20)),
        (at(200, 125), pt(20)),
        gradient.stops.clone(),
    );
    let list = DisplayList::new(vec![Page::new(
        pt(400),
        pt(400),
        Orientation::Portrait,
        vec![Item::Gradient(gradient.clone()), Item::Gradient(flat)],
    )]);
    let page = &read(&write_pdf(&list, &FontDb::new()).unwrap())[0];
    let [shaded] = page.shaded.as_slice() else {
        panic!("not one shading: {:?}", page.shaded);
    };
    assert!(same_place(shaded.axis.0.x, 200.0) && same_place(shaded.axis.0.y, 125.0));
    assert!(same_place(shaded.axis.1.x, 210.0) && same_place(shaded.axis.1.y, 120.0));
    let (start_radius, end_radius) = shaded.radii.expect("a radial shading");
    assert!(same_place(start_radius, 0.0) && same_place(end_radius, 150.0));
    assert_eq!(shaded.extend, [true, true]);
    assert_colors_of(shaded, &gradient);
    assert_eq!(page.filled.len(), 2);
    assert_eq!(page.filled[1].color, [255, 255, 255, 255]);
}

#[test]
fn fills_a_path_with_a_tiling_pattern_whose_cell_is_one_copy_of_the_picture() {
    let at = |x, y| paint::Point { x: pt(x), y: pt(y) };
    let commands = vec![
        PathCommand::MoveTo(at(0, 0)),
        PathCommand::LineTo(at(50, 0)),
        PathCommand::LineTo(at(50, 50)),
        PathCommand::LineTo(at(0, 50)),
        PathCommand::Close,
    ];
    let picture = encoded(gray(2, 2), image::ImageFormat::Png).unwrap();
    // Copies of 6 by 4 points, the first with its top left corner at (10, 20).
    let tiling = TilingItem::new(
        commands,
        paint::FillRule::NonZero,
        at(10, 20),
        (pt(6), pt(4)),
        None,
        picture,
    );
    let list = DisplayList::new(vec![Page::new(
        pt(100),
        pt(100),
        Orientation::Portrait,
        vec![Item::Tiling(tiling)],
    )]);
    let page = &read(&write_pdf(&list, &FontDb::new()).unwrap())[0];
    let [tiled] = page.tiled.as_slice() else {
        panic!("not one tiling pattern: {:?}", page.tiled);
    };
    assert_eq!(
        (tiled.bbox, tiled.steps),
        ([0.0, 0.0, 1.0, 1.0], (1.0, 1.0))
    );
    // The unit square of the pattern lies on the first copy, with its first corner at the
    // copy's bottom left.
    let [origin, across, up] = tiled.corners;
    for (point, (x, y)) in
        [origin, across, up]
            .iter()
            .zip([(10.0, 24.0), (16.0, 24.0), (10.0, 20.0)])
    {
        assert!(
            same_place(point.x, x) && same_place(point.y, y),
            "{point:?}"
        );
    }
    // The cell draws the picture over the whole copy, and the path is filled once.
    let [image] = tiled.images.as_slice() else {
        panic!("not one picture in the cell: {:?}", tiled.images);
    };
    for (side, wanted) in image.iter().zip([10.0, 20.0, 16.0, 24.0]) {
        assert!(same_place(*side, wanted), "{image:?}");
    }
    assert_eq!(page.filled.len(), 1);
}

/// Checks that the colors of a shading's function at 21 places from its start to its end lie
/// within 1 of the colors of `gradient` there.
fn assert_colors_of(shaded: &Shaded, gradient: &GradientItem) {
    for (step, color) in (0..=20_u32).zip(&shaded.colors) {
        let wanted = gradient.color_at(i64::from(step * 50_000));
        let close = |a: u8, b: u8| a.abs_diff(b) <= 1;
        assert!(
            close(color[0], wanted.r) && close(color[1], wanted.g) && close(color[2], wanted.b),
            "{step}: {color:?} against {wanted:?}"
        );
    }
}

/// Paths and rectangles that reach from near the left edge of the page to more than 512 points
/// to the right, and down more than 512 points, so that their far edges lie more than 256
/// points from their middles: each edge comes back at its own half-EMU.
#[test]
fn gives_the_far_edges_of_a_wide_fill_back_at_their_own_half_emus() {
    let mut items = Vec::new();
    let mut wanted = Vec::new();
    for step in 0..200_i32 {
        let left = 254_000 + 3_217 + step * 7;
        let top = 508_000 + 1_009 + step * 13;
        let right = 13_462_000 + 3_217 + step * 1_013;
        let bottom = 15_748_000 + 2_111 + step * 911;
        let at = |x: i32, y: i32| paint::Point {
            x: Length::from_units(x.into()),
            y: Length::from_units(y.into()),
        };
        items.push(Item::Path(PathItem {
            commands: vec![
                PathCommand::MoveTo(at(left, top)),
                PathCommand::LineTo(at(right, top)),
                PathCommand::LineTo(at(right, bottom)),
                PathCommand::LineTo(at(left, bottom)),
                PathCommand::Close,
            ],
            color: TEAL,
            fill_rule: paint::FillRule::NonZero,
        }));
        items.push(Item::Rect(Rect {
            x: Length::from_units(left.into()),
            y: Length::from_units(top.into()),
            width: Length::from_units((right - left).into()),
            height: Length::from_units((bottom - top).into()),
            color: TEAL,
        }));
        wanted.extend([[left, top, right, bottom]; 2]);
    }
    let list = DisplayList::new(vec![Page::new(
        pt(600),
        pt(800),
        Orientation::Portrait,
        items,
    )]);
    let filled = &read(&write_pdf(&list, &FontDb::new()).unwrap())[0].filled;
    assert_eq!(filled.len(), wanted.len());
    for (area, wanted) in filled.iter().zip(&wanted) {
        for (edge, units) in area.bounds.iter().zip(wanted) {
            assert!(reads_as(*edge, i64::from(*units)), "{area:?} {wanted:?}");
        }
    }
}

#[test]
fn writes_no_metadata() {
    let (fonts, font) = carlito().unwrap();
    let pdf = write_pdf(&sample(&fonts, font), &fonts).unwrap();
    assert!(!pdf.windows(9).any(|window| window == b"/Metadata"));
}

#[test]
fn rejects_lists_that_pdf_cannot_hold() {
    let (fonts, font) = carlito().unwrap();
    let page = |width, items| Page::new(width, pt(10), Orientation::Portrait, items);
    let list = |pages| DisplayList::new(pages);
    assert_eq!(write_pdf(&list(vec![]), &fonts), Err(Error::NoPages));
    assert_eq!(
        write_pdf(&list(vec![page(Length::ZERO, vec![])]), &fonts),
        Err(Error::PageSize)
    );
    let text = run(&fonts, font, "ab", pt(10), Rgb::BLACK, Placement::at(0, 0));
    let other = FontId::from_index(1);
    let mut unknown_font = text.clone();
    let mut unknown_glyph = text.clone();
    let mut outside = text.clone();
    let mut split = run(&fonts, font, "é", pt(10), Rgb::BLACK, Placement::at(0, 0));
    if let (Item::Glyphs(a), Item::Glyphs(b), Item::Glyphs(c), Item::Glyphs(d)) = (
        &mut unknown_font,
        &mut unknown_glyph,
        &mut outside,
        &mut split,
    ) {
        a.font = other;
        b.glyphs[1].id = 60_000;
        c.glyphs[1].text_end = 3;
        d.glyphs[0].text_end = 1;
    }
    let one = |item| write_pdf(&list(vec![page(pt(10), vec![item])]), &fonts);
    assert_eq!(one(unknown_font), Err(Error::UnknownFont(other)));
    assert_eq!(
        one(unknown_glyph),
        Err(Error::UnknownGlyph {
            font,
            glyph: 60_000
        })
    );
    assert_eq!(one(outside), Err(Error::TextRange));
    assert_eq!(one(split), Err(Error::TextRange));
}

/// A run that stops the file inside a group with a clip gives its error: krilla's surface,
/// which asserts that each push has its pop when it is dropped, does not stop the program.
#[test]
fn gives_the_error_of_a_run_inside_a_clipped_group() {
    let (fonts, font) = carlito().unwrap();
    let mut text = run(&fonts, font, "ab", pt(10), Rgb::BLACK, Placement::at(0, 0));
    if let Item::Glyphs(glyphs) = &mut text {
        glyphs.glyphs[1].id = 60_000;
    }
    let clipped = Item::Group(Group {
        items: vec![text],
        clip: Some(GroupClip::rect(pt(1), pt(1), pt(5), pt(5))),
        places: f_office_paint::GroupPlaces::Own,
        opacity: paint::Opacity::FULL,
    });
    let list = DisplayList::new(vec![Page::new(
        pt(10),
        pt(10),
        Orientation::Portrait,
        vec![clipped],
    )]);
    let glyph = 60_000;
    assert_eq!(
        write_pdf(&list, &fonts),
        Err(Error::UnknownGlyph { font, glyph })
    );
}

/// Returns Carlito with its `loca` table renamed, so that krilla cannot find the outlines in
/// `glyf` when it subsets the font.
fn without_glyph_locations() -> Vec<u8> {
    let mut data = CARLITO.to_vec();
    let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
    let record = (0..tables)
        .map(|index| 12 + 16 * index)
        .find(|&at| &data[at..at + 4] == b"loca")
        .unwrap();
    data[record..record + 4].copy_from_slice(b"zzzz");
    data
}

#[test]
fn reports_a_font_that_krilla_cannot_embed() {
    let mut fonts = FontDb::new();
    let font = fonts.add_font(without_glyph_locations()).unwrap()[0];
    let list = DisplayList::new(vec![Page::new(
        pt(10),
        pt(10),
        Orientation::Portrait,
        vec![run(
            &fonts,
            font,
            "a",
            pt(10),
            Rgb::BLACK,
            Placement::at(0, 0),
        )],
    )]);
    let error = write_pdf(&list, &fonts).unwrap_err();
    assert!(matches!(error, Error::Write(_)), "{error:?}");
}

#[test]
fn errors_print() {
    let font = FontId::from_index(2);
    let errors = [
        Error::NoPages,
        Error::PageSize,
        Error::UnknownFont(font),
        Error::UnreadableFont(font),
        Error::UnknownGlyph { font, glyph: 7 },
        Error::TextRange,
        Error::Clip,
        Error::Write("broken".to_owned()),
    ];
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert_eq!(
        messages,
        [
            "the display list has no page",
            "a page has a size that is not positive",
            "the font database has no font 2",
            "font 2 cannot be embedded",
            "font 2 has no glyph 7",
            "a glyph's text range is not in its run's text",
            "a group's clip is not a path that krilla can build",
            "the PDF cannot be written: broken",
        ]
    );
}

/// A gray image of `width` by `height` pixels, lighter to the right.
fn gray(width: u32, height: u32) -> image::GrayImage {
    image::GrayImage::from_fn(width, height, |x, _| {
        image::Luma([u8::try_from((x * 40).min(255)).unwrap()])
    })
}

/// The page of the image tests, 300 by 200 points, with `items`.
fn image_page(items: Vec<Item>) -> Page {
    page(300, 200, items)
}

#[test]
fn draws_each_image_in_its_rectangle() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let jpeg = encoded(gray(5, 2), image::ImageFormat::Jpeg).unwrap();
    let list = DisplayList::new(vec![image_page(vec![
        image_item(&png, (10, 20, 40, 30), None),
        image_item(&jpeg, (100, 50, 50, 20), None),
    ])]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let drawn = &read(&pdf)[0].drawn;
    assert_eq!(drawn.len(), 2);
    let [first, second] = [&drawn[0], &drawn[1]];
    assert_eq!(first.pixels, (4, 3));
    assert_eq!(first.jpeg, None);
    assert_eq!(second.pixels, (5, 2));
    // The JPEG file goes into the PDF without a change.
    assert_eq!(
        second.jpeg.as_deref(),
        Some(&jpeg.load_bytes().unwrap()[..])
    );
    assert_near(first.bounds, [10.0, 20.0, 50.0, 50.0]);
    assert_near(second.bounds, [100.0, 50.0, 150.0, 70.0]);
}

/// What a reader that converts through `profile` draws for the RGB color `stored`.
fn through_profile(profile: &[u8], stored: [u8; 3]) -> [u8; 3] {
    use moxcms::{ColorProfile, Layout, TransformOptions};

    let source = ColorProfile::new_from_slice(profile).unwrap();
    let transform = source
        .create_transform_8bit(
            Layout::Rgb,
            &ColorProfile::new_srgb(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .unwrap();
    let mut drawn = [0; 3];
    transform.transform(&stored, &mut drawn).unwrap();
    drawn
}

#[test]
fn draws_the_stored_colors_of_a_file_whose_profile_the_picture_decode_does_not_apply() {
    let mut profile = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
    // Version 2.1: krilla keeps a profile in a PDF 1.7 file only up to version 4.2, and moxcms
    // writes 4.4.
    profile[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
    let stored = [100, 200, 100];
    // A reader that kept the profile would draw another color.
    let converted = through_profile(&profile, stored);
    assert!(
        converted
            .iter()
            .zip(stored)
            .any(|(a, b)| a.abs_diff(b) > 20),
        "{converted:?}"
    );
    let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb(stored));
    // A JPEG file of quality 100 of one color decodes within a level or two of it.
    for (format, tolerance) in [(image::ImageFormat::Png, 0), (image::ImageFormat::Jpeg, 3)] {
        let picture = encoded_with_profile(&pixels, format, profile.clone()).unwrap();
        let list = DisplayList::new(vec![image_page(vec![image_item(
            &picture,
            (10, 20, 40, 30),
            None,
        )])]);
        let pdf = write_pdf(&list, &FontDb::new()).unwrap();
        let (rgb, _) = read(&pdf)[0].drawn[0].sample.unwrap();
        assert!(
            rgb.iter()
                .zip(stored)
                .all(|(a, b)| a.abs_diff(b) <= tolerance),
            "{format:?} {rgb:?}"
        );
    }
}

#[test]
fn grayscale_uses_have_separate_cached_pixels_and_keep_alpha() {
    for (encoding, alpha) in [
        (image::ImageFormat::Png, 96),
        (image::ImageFormat::Jpeg, 255),
    ] {
        let original = grayscale_source(encoding);
        let mut gray = original.clone();
        gray.color = paint::ImageColor::Gray709;
        for gray_first in [true, false] {
            let color_item = image_item(&original, (10, 20, 40, 30), None);
            let gray_item = image_item(&gray, (60, 20, 40, 30), None);
            let items = if gray_first {
                vec![gray_item, color_item]
            } else {
                vec![color_item, gray_item]
            };
            let list = DisplayList::new(vec![image_page(vec![Item::Group(Group::new(items))])]);
            let pdf = write_pdf(&list, &FontDb::new()).unwrap();
            let pages = read(&pdf);
            let drawn = &pages[0].drawn;
            let (gray, color) = if gray_first {
                (&drawn[0], &drawn[1])
            } else {
                (&drawn[1], &drawn[0])
            };
            assert_grayscale_use(gray, color, &original, alpha);
        }
    }
}

/// Encodes the same colored test patch, retaining alpha in PNG only.
fn grayscale_source(encoding: image::ImageFormat) -> paint::Image {
    let pixels = image::RgbaImage::from_pixel(4, 3, image::Rgba([19, 67, 139, 96]));
    encoded(pixels, encoding).unwrap()
}

/// Checks decoded color, alpha, object separation and unchanged JPEG bytes.
fn assert_grayscale_use(gray: &Drawn, color: &Drawn, original: &paint::Image, expected_alpha: u8) {
    assert_ne!(gray.object, color.object);
    let (rgb, alpha) = gray.sample.unwrap();
    assert!(rgb.iter().all(|v| v.abs_diff(61) <= 1), "{rgb:?}");
    assert_eq!(alpha, expected_alpha);
    let (rgb, original_alpha) = color.sample.unwrap();
    assert!(rgb[2] > rgb[0] + 100);
    assert_eq!(alpha, original_alpha);
    assert_eq!(gray.jpeg, None);
    let original_bytes = original.load_bytes().unwrap();
    assert_eq!(
        color.jpeg.as_deref(),
        (original.format == ImageFormat::Jpeg).then_some(&original_bytes[..])
    );
}

#[test]
fn shares_image_bytes_but_keeps_each_uses_opacity() {
    let fonts = FontDb::new();
    let mut png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let opaque = image_item(&png, (10, 20, 40, 30), None);
    png.opacity = f_office_paint::Opacity::clamped(10_000);
    let pale = image_item(&png, (60, 20, 40, 30), None);
    let list = DisplayList::new(vec![image_page(vec![
        Item::Group(Group::new(vec![pale])),
        opaque,
    ])]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let drawn = &read(&pdf)[0].drawn;
    assert_eq!(drawn.len(), 2);
    assert!((drawn[0].opacity - 0.1).abs() < 0.00001);
    assert_eq!(drawn[1].opacity, 1.0);
    assert_eq!(drawn[0].object, drawn[1].object);
    assert_near(drawn[0].bounds, [60.0, 20.0, 100.0, 50.0]);
}

/// Checks that each edge of a rectangle in points lies at the half-EMU of its expected edge.
#[track_caller]
fn assert_near(shown: [f64; 4], expected: [f64; 4]) {
    for (a, b) in shown.iter().zip(expected) {
        assert!(same_place(*a, b), "{shown:?} {expected:?}");
    }
}

#[test]
fn moves_the_glyphs_of_a_turned_or_scaled_run_back_through_the_turns_inverse() {
    let glyph = |x: i64, y: i64| Glyph {
        id: 1,
        x: Length::from_units(x),
        y: Length::from_units(y),
        text_start: 0,
        text_end: 1,
    };
    let run = GlyphRun {
        font: FontId::from_index(0),
        size: pt(12),
        color: Rgb::BLACK,
        text: "ab".to_owned(),
        glyphs: vec![glyph(1_000, 2_000), glyph(1_600, 2_000)],
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    };
    let places = |turn| {
        super::upright_run(&run, turn)
            .glyphs
            .iter()
            .map(|g| (g.x.units(), g.y.units()))
            .collect::<Vec<_>>()
    };
    let one = paint::Turn::SCALE;
    // A run drawn at half its width: the second glyph's offset of 600 along the run is 1,200
    // upright, so that the factor puts it back at 600.
    let half = paint::Turn {
        xx: one / 2,
        yx: 0,
        xy: 0,
        yy: one,
    };
    assert_eq!(places(half), [(1_000, 2_000), (2_200, 2_000)]);
    // A quarter turn whose steps along the run go down the page: its inverse is its transpose.
    let down = paint::Turn {
        xx: 0,
        yx: one,
        xy: -one,
        yy: 0,
    };
    assert_eq!(places(down), [(1_000, 2_000), (1_000, 1_400)]);
}

/// A run whose turn slants it shows each glyph leaning by the slant, at its own half-EMU.
#[test]
fn leans_each_glyph_of_a_slanted_run_at_its_own_place() {
    let (fonts, font) = carlito().unwrap();
    let mut slanted = run(
        &fonts,
        font,
        "Lean",
        pt(20),
        Rgb::BLACK,
        Placement::at(pt(50).units() + 3, pt(100).units() + 7),
    );
    let Item::Glyphs(glyphs) = &mut slanted else {
        panic!("a run of glyphs");
    };
    // A step up each glyph goes a third of the step to the right.
    glyphs.turn = Some(paint::Turn {
        xx: paint::Turn::SCALE,
        yx: 0,
        xy: -333_333,
        yy: paint::Turn::SCALE,
    });
    let places: Vec<_> = glyphs
        .glyphs
        .iter()
        .map(|g| (g.x.units(), g.y.units()))
        .collect();
    let list = DisplayList::new(vec![Page::new(
        pt(300),
        pt(200),
        Orientation::Portrait,
        vec![slanted],
    )]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let read = read(&pdf);
    let page = &read[0];
    assert_eq!(page.leans.len(), 4);
    for lean in &page.leans {
        assert!((lean - 0.333_333).abs() < 0.000_001, "{lean}");
    }
    assert_eq!(page.shown.len(), places.len());
    for (shown, (x, y)) in page.shown.iter().zip(places) {
        assert!(reads_as(shown.x, x) && reads_as(shown.y, y), "{shown:?}");
    }
}

#[test]
fn turns_an_image_about_the_centre_of_its_rectangle() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let mut item = image_item(&png, (10, 20, 40, 30), None);
    let one = paint::Turn::SCALE;
    if let Item::Image(image) = &mut item {
        image.turn = Some(paint::Turn {
            xx: 0,
            yx: one,
            xy: -one,
            yy: 0,
        });
    }
    let list = DisplayList::new(vec![image_page(vec![item])]);
    let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
    // A quarter turn about the centre (30, 35) stands the 40 by 30 rectangle on end.
    assert_near(drawn[0].bounds, [15.0, 15.0, 45.0, 55.0]);
}

#[test]
fn places_a_turned_image_at_its_own_half_emus() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let (x, y, across, down): (i32, i32, i32, i32) = (3_060_737, 4_150_919, 10_768_731, 8_660_133);
    let one = paint::Turn::SCALE;
    let item = Item::Image(paint::ImageItem {
        x: Length::from_units(x.into()),
        y: Length::from_units(y.into()),
        width: Length::from_units(across.into()),
        height: Length::from_units(down.into()),
        clip: None,
        turn: Some(paint::Turn {
            xx: 0,
            yx: one,
            xy: -one,
            yy: 0,
        }),
        image: png,
    });
    let list = DisplayList::new(vec![page(600, 800, vec![item])]);
    let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
    // The turn stands the rectangle on end about its centre, in points.
    let unit = 1.0 / per_point();
    let (centre_x, centre_y) = (
        (f64::from(x) + f64::from(across) / 2.0) * unit,
        (f64::from(y) + f64::from(down) / 2.0) * unit,
    );
    let (half_across, half_down) = (f64::from(across) / 2.0 * unit, f64::from(down) / 2.0 * unit);
    let expected = [
        centre_x - half_down,
        centre_y - half_across,
        centre_x + half_down,
        centre_y + half_across,
    ];
    for (shown, wanted) in drawn[0].bounds.iter().zip(expected) {
        assert!(
            (shown - wanted).abs() < 0.4 * unit,
            "{:?} {expected:?}",
            drawn[0].bounds
        );
    }
}

#[test]
fn gives_the_far_edges_of_a_long_picture_back_at_their_own_half_emus() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let one = paint::Turn::SCALE;
    for step in 0..60_i32 {
        // Sides of 600 to 900 pt, and even, so that the turned picture's edges lie at whole
        // half-EMUs.
        let (x, y) = (127_000 + step * 3_217, 254_000 + step * 1_009);
        let (across, down) = (15_240_002 + step * 101_014, 20_320_000 + step * 77_912);
        let item = |turn| {
            Item::Image(paint::ImageItem {
                x: Length::from_units(x.into()),
                y: Length::from_units(y.into()),
                width: Length::from_units(across.into()),
                height: Length::from_units(down.into()),
                clip: None,
                turn,
                image: png.clone(),
            })
        };
        let quarter = paint::Turn {
            xx: 0,
            yx: one,
            xy: -one,
            yy: 0,
        };
        let list = DisplayList::new(vec![page(
            1_200,
            1_400,
            vec![item(None), item(Some(quarter))],
        )]);
        let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
        let (centre_x, centre_y) = (x + across / 2, y + down / 2);
        let expected = [
            [x, y, x + across, y + down],
            [
                centre_x - down / 2,
                centre_y - across / 2,
                centre_x + down / 2,
                centre_y + across / 2,
            ],
        ];
        for (picture, wanted) in drawn.iter().zip(expected) {
            for (shown, units) in picture.bounds.iter().zip(wanted) {
                assert!(
                    reads_as(*shown, units.into()),
                    "step {step}: {:?} {wanted:?}",
                    picture.bounds
                );
            }
        }
    }
}

#[test]
fn gives_the_sides_and_turn_of_a_picture_turned_by_another_angle_back() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    // Turned by 30 and by 45 degrees in millionths whose length lies nearest one.
    for [cos, sin] in [[866_026, 499_999], [707_107, 707_107]] {
        for step in 0..40_i32 {
            // Sides of 50 to 850 pt, where a side that the turn's row stretches by its length
            // lies several half-EMUs off.
            let (x, y) = (127_000 + step * 3_217, 254_000 + step * 1_009);
            let (across, down) = (1_270_001 + step * 507_013, 2_540_000 + step * 389_561);
            let turn = paint::Turn {
                xx: cos,
                yx: sin,
                xy: -sin,
                yy: cos,
            };
            let item = Item::Image(paint::ImageItem {
                x: Length::from_units(x.into()),
                y: Length::from_units(y.into()),
                width: Length::from_units(across.into()),
                height: Length::from_units(down.into()),
                clip: None,
                turn: Some(turn),
                image: png.clone(),
            });
            let list = DisplayList::new(vec![page(1_400, 1_600, vec![item])]);
            let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
            let [row, column] = drawn[0].sides;
            assert!(
                reads_as(row, across.into()) && reads_as(column, down.into()),
                "step {step}: {:?} {across} {down}",
                drawn[0].sides
            );
            let scale = f64::from(paint::Turn::SCALE);
            let entries = drawn[0].turn.map(|entry| (entry * scale).round());
            let wanted = [cos, sin, -sin, cos].map(f64::from);
            assert_eq!(entries, wanted, "step {step}");
        }
    }
}

#[test]
fn shows_an_image_inside_its_clip() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let mut item = image_item(&png, (10, 20, 40, 30), None);
    if let Item::Image(image) = &mut item {
        image.clip = Some(Clip {
            x: pt(20),
            y: pt(25),
            width: pt(10),
            height: pt(5),
        });
    }
    let list = DisplayList::new(vec![image_page(vec![item])]);
    let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
    assert_near(drawn[0].clip.unwrap(), [20.0, 25.0, 30.0, 30.0]);
    assert_near(drawn[0].bounds, [10.0, 20.0, 50.0, 50.0]);
}

#[test]
fn shows_the_items_of_a_group_inside_its_clip_and_ends_the_clip_after_them() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let clip = GroupClip::rect(pt(20), pt(25), pt(10), pt(5));
    let group = Item::Group(Group {
        items: vec![image_item(&png, (10, 20, 40, 30), None)],
        clip: Some(clip),
        places: f_office_paint::GroupPlaces::Own,
        opacity: paint::Opacity::FULL,
    });
    let after = image_item(&png, (10, 20, 40, 30), None);
    let list = DisplayList::new(vec![image_page(vec![group, after])]);
    let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
    assert_near(drawn[0].clip.unwrap(), [20.0, 25.0, 30.0, 30.0]);
    // After the group, only the box of the image's own form clips it, which holds the image.
    assert_near(drawn[1].clip.unwrap(), drawn[1].bounds);
}

#[test]
fn places_an_image_far_below_the_foot_of_the_page_exactly() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    // A page 841.92 pt tall, whose last bit in single precision a sum past 1024 pt drops, and
    // an image whose bottom lies 778.08 pt below the page's foot, so that the turn of the
    // page's height and the move to the image's foot together pass 1024 pt.
    let page = Page::new(
        pt(300),
        pt(841) + Length::from_units(23_368),
        Orientation::Portrait,
        vec![image_item(&png, (10, 20, 40, 1600), None)],
    );
    let drawn = &read(&write_pdf(&DisplayList::new(vec![page]), &fonts).unwrap())[0].drawn;
    let bottom = drawn[0].bounds[3];
    assert!((bottom - 1620.0).abs() < 1e-5, "{bottom}");
}

#[test]
fn keeps_a_clip_that_cuts_almost_nothing_from_the_clip_around_it() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    // The inner clip ends 51 half-EMUs, 0.002 pt, left of the outer one, which a reader that
    // leaves out a rectangle clip within 1/256 pt of the clip in force would not apply.
    let narrower = pt(10) - Length::from_units(51);
    let plain = GroupClip::rect(pt(20), pt(25), narrower, pt(5));
    let mut repeated_corner = plain.clone();
    let repeated = repeated_corner.commands[1];
    repeated_corner.commands.insert(2, repeated);
    // Repeated corners must drop via `fill_commands` before `clip_commands` adds the closing line.
    let cleaned = paint::fill_commands(&repeated_corner.commands);
    let emitted = crate::clip_commands(&cleaned);
    assert_eq!(emitted.len(), 6);
    assert_eq!(
        emitted[4],
        PathCommand::LineTo(paint::Point {
            x: pt(20),
            y: pt(25),
        })
    );
    assert_eq!(emitted[5], PathCommand::Close);
    for inner_clip in [plain, repeated_corner] {
        let inner = Item::Group(Group {
            items: vec![image_item(&png, (10, 20, 40, 30), None)],
            clip: Some(inner_clip),
            places: f_office_paint::GroupPlaces::Own,
            opacity: paint::Opacity::FULL,
        });
        let outer = Item::Group(Group {
            items: vec![inner],
            clip: Some(GroupClip::rect(pt(20), pt(25), pt(10), pt(5))),
            places: f_office_paint::GroupPlaces::Own,
            opacity: paint::Opacity::FULL,
        });
        let list = DisplayList::new(vec![image_page(vec![outer])]);
        let drawn = &read(&write_pdf(&list, &fonts).unwrap())[0].drawn;
        let right = drawn[0].clip.unwrap()[2];
        assert!(
            (right - (30.0 - 51.0 / per_point())).abs() < 1e-4,
            "{right}"
        );
    }
}

#[test]
fn embeds_an_image_once_for_every_page_that_shows_it() {
    let fonts = FontDb::new();
    let png = encoded(gray(30, 30), image::ImageFormat::Png).unwrap();
    let page = || image_page(vec![image_item(&png, (10, 20, 40, 30), None)]);
    let one = write_pdf(&DisplayList::new(vec![page()]), &fonts).unwrap();
    let three = write_pdf(&DisplayList::new(vec![page(), page(), page()]), &fonts).unwrap();
    let objects = |pdf: &[u8]| {
        let mut objects: Vec<ObjectIdentifier> = read(pdf)
            .iter()
            .flat_map(|page| page.drawn.iter().map(|drawn| drawn.object))
            .collect();
        let drawn = objects.len();
        objects.dedup();
        (drawn, objects.len())
    };
    assert_eq!(objects(&one), (1, 1));
    assert_eq!(objects(&three), (3, 1));
}

#[test]
fn gives_wide_image_clip_edges_back_at_their_own_half_emus() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    // Clips across 130..900 pt must round-trip all four edges and both widths and heights within
    // half a half-EMU (including arbitrary non-twip odd half-EMU sizes).
    for step in 0..40_i32 {
        let x_units = 1_828_813 + step * 3_217;
        let y_units = 1_828_819 + step * 1_009;
        let w_units = 3_302_003 + step * 487_111;
        let h_units = 3_302_007 + step * 431_213;
        let clip = paint::Clip {
            x: Length::from_units(i64::from(x_units)),
            y: Length::from_units(i64::from(y_units)),
            width: Length::from_units(i64::from(w_units)),
            height: Length::from_units(i64::from(h_units)),
        };
        let item = Item::Image(paint::ImageItem {
            x: clip.x - pt(20),
            y: clip.y - pt(20),
            width: clip.width + pt(40),
            height: clip.height + pt(40),
            clip: Some(clip),
            turn: None,
            image: png.clone(),
        });
        let page = Page::new(pt(1_200), pt(1_200), Orientation::Portrait, vec![item]);
        let drawn = &read(&write_pdf(&DisplayList::new(vec![page]), &fonts).unwrap())[0].drawn;
        let got = drawn[0].clip.unwrap();
        let expected = [x_units, y_units, x_units + w_units, y_units + h_units];
        for (actual_pt, want_units) in got.into_iter().zip(expected) {
            assert!(
                reads_as(actual_pt, i64::from(want_units)),
                "step {step}: edge {actual_pt} pt != {want_units} units"
            );
        }
        assert!(
            reads_as(got[2] - got[0], i64::from(w_units)),
            "step {step}: width {} pt != {w_units} units",
            got[2] - got[0]
        );
        assert!(
            reads_as(got[3] - got[1], i64::from(h_units)),
            "step {step}: height {} pt != {h_units} units",
            got[3] - got[1]
        );
    }
}

#[test]
fn gives_quarter_turned_odd_picture_sides_back_at_their_own_half_emus() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let one = paint::Turn::SCALE;
    let quarter = paint::Turn {
        xx: 0,
        yx: one,
        xy: -one,
        yy: 0,
    };
    for step in 0..40_i32 {
        let (x, y) = (127_000 + step * 3_217, 254_000 + step * 1_009);
        let (across, down) = (15_240_001 + step * 101_013, 20_320_003 + step * 77_911);
        let item = Item::Image(paint::ImageItem {
            x: Length::from_units(i64::from(x)),
            y: Length::from_units(i64::from(y)),
            width: Length::from_units(i64::from(across)),
            height: Length::from_units(i64::from(down)),
            clip: None,
            turn: Some(quarter),
            image: png.clone(),
        });
        let page = Page::new(pt(1_200), pt(1_400), Orientation::Portrait, vec![item]);
        let drawn = &read(&write_pdf(&DisplayList::new(vec![page]), &fonts).unwrap())[0].drawn;
        let [row, column] = drawn[0].sides;
        assert!(
            reads_as(row, i64::from(across)) && reads_as(column, i64::from(down)),
            "step {step}: {:?} != ({across}, {down})",
            drawn[0].sides
        );
    }
}

#[test]
fn leaves_out_images_that_it_cannot_embed() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let gif = paint::Image {
        format: ImageFormat::Gif,
        ..png.clone()
    };
    let emf = paint::Image {
        format: ImageFormat::Emf,
        ..gif.clone()
    };
    let mut clipped = image_item(&png, (0, 0, 10, 10), None);
    if let Item::Image(image) = &mut clipped {
        image.clip = Some(Clip {
            x: pt(0),
            y: pt(0),
            width: pt(0),
            height: pt(10),
        });
    }
    let list = DisplayList::new(vec![image_page(vec![
        image_item(&gif, (0, 0, 10, 10), None),
        image_item(&emf, (0, 0, 10, 10), None),
        image_item(
            &paint::Image::new(b"\xFF\xD8\xFF".to_vec()),
            (0, 0, 10, 10),
            None,
        ),
        image_item(&png, (0, 0, 0, 10), None),
        image_item(&png, (0, 0, 10, -10), None),
        clipped,
    ])]);
    let written = write_warned(&list, &fonts).unwrap();
    // Only the image with a clip without area reaches the page, and its clip shows nothing.
    let drawn = &read(&written.value)[0].drawn;
    assert_eq!(drawn.len(), 1);
    let clip = drawn[0].clip.unwrap();
    assert!(clip[2] - clip[0] < 0.001, "{clip:?}");
    // Only the images that would show something are warned of: the GIF and the JPEG, whose data
    // does not decode in their formats, and the metafile, which the PDF does not draw. An image
    // without area shows nothing.
    let warnings: Vec<(Warning, u32)> = written
        .warnings
        .iter()
        .map(|(warning, count)| (warning.clone(), count))
        .collect();
    let skipped = |format, fault| Warning::ImageSkipped { format, fault };
    assert_eq!(
        warnings,
        [
            (skipped(ImageFormat::Gif, ImageFault::Data), 1),
            (skipped(ImageFormat::Emf, ImageFault::Format), 1),
            (skipped(ImageFormat::Jpeg, ImageFault::Data), 1),
        ]
    );
}

/// Writes the PNG file `png` beside a small PNG image, and checks that only the small image is
/// drawn and that the PNG file is left out with `fault`.
fn assert_left_out(png: Vec<u8>, fault: ImageFault) {
    let fonts = FontDb::new();
    let large = paint::Image::new(png);
    assert_eq!(large.format, ImageFormat::Png);
    let small = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let list = DisplayList::new(vec![image_page(vec![
        image_item(&large, (0, 0, 10, 10), None),
        image_item(&small, (10, 20, 40, 30), None),
    ])]);
    let written = write_warned(&list, &fonts).unwrap();
    let drawn = &read(&written.value)[0].drawn;
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].pixels, (4, 3));
    let warnings: Vec<(Warning, u32)> = written
        .warnings
        .iter()
        .map(|(warning, count)| (warning.clone(), count))
        .collect();
    let format = ImageFormat::Png;
    assert_eq!(warnings, [(Warning::ImageSkipped { format, fault }, 1)]);
}

/// A PNG file whose header reads but whose pixels do not decode is left out with a warning, as
/// the raster leaves it out, and the rest of the PDF is written; krilla would decode its pixels
/// only while it writes the file, and fail the whole file.
#[test]
fn leaves_out_a_png_file_whose_pixels_do_not_decode() {
    let png = encoded(gray(5, 2), image::ImageFormat::Png).unwrap();
    let png_bytes = png.load_bytes().unwrap();
    let idat = png_bytes
        .windows(4)
        .position(|name| name == b"IDAT")
        .unwrap();
    // The file up to the first two bytes of its compressed pixels, whose header still reads.
    let damaged = png_bytes[..idat + 6].to_vec();
    let header =
        image::ImageReader::with_format(std::io::Cursor::new(&damaged), image::ImageFormat::Png);
    assert_eq!(header.into_dimensions().ok(), Some((5, 2)));
    assert_left_out(damaged, ImageFault::Data);
}

#[test]
fn leaves_out_a_png_file_whose_pixels_need_more_than_the_limit() {
    // 8,192 by 8,193 RGBA pixels with 8 bits a channel need 32 KiB more than the limit of the
    // picture decode, and one row fewer fits. krilla would decode the file into one buffer of
    // all its pixels.
    let bytes = |rows: u64| 8_192 * rows * 4;
    assert!(bytes(8_193) > paint::MAX_DECODED_BYTES);
    assert!(bytes(8_192) <= paint::MAX_DECODED_BYTES);
    assert_left_out(zero_png(8_192, 8_193, 8).unwrap(), ImageFault::Limit);
}

#[test]
fn leaves_out_a_png_file_of_16_bit_samples_whose_decoder_needs_more_than_the_limit() {
    // 8,192 by 4,097 RGBA pixels need half the limit with 8 bits a channel, but their decoder
    // keeps 16 bits a channel, as krilla does, and needs 32 KiB more than the limit; one row
    // fewer fits.
    let bytes = |rows: u64| 8_192 * rows * 8;
    assert!(bytes(4_097) > paint::MAX_DECODED_BYTES);
    assert!(bytes(4_096) <= paint::MAX_DECODED_BYTES);
    // The decode counts the decoder's own pixels of 8 bytes, as a small file shows.
    let small = zero_png(4, 3, 16).unwrap();
    let decode = |limit| paint::decode_file(&small, ImageFormat::Png, limit).map(drop);
    assert_eq!(decode(4 * 3 * 8 - 1), Err(ImageFault::Limit));
    assert_eq!(decode(4 * 3 * 8), Ok(()));
    assert_left_out(zero_png(8_192, 4_097, 16).unwrap(), ImageFault::Limit);
}

#[test]
fn draws_gif_bmp_and_tiff_images_as_png_files() {
    let fonts = FontDb::new();
    let pixels = image::RgbaImage::from_pixel(4, 3, image::Rgba([0, 0, 0, 255]));
    let images = [
        image::ImageFormat::Gif,
        image::ImageFormat::Bmp,
        image::ImageFormat::Tiff,
    ]
    .map(|encoding| encoded(pixels.clone(), encoding).unwrap());
    let lefts = [10, 100, 190];
    let items = images
        .iter()
        .zip(lefts)
        .map(|(image, left)| image_item(image, (left, 20, 40, 30), None))
        .collect();
    let written = write_warned(&DisplayList::new(vec![image_page(items)]), &fonts).unwrap();
    assert!(written.warnings.is_empty());
    let drawn = &read(&written.value)[0].drawn;
    assert_eq!(drawn.len(), 3);
    for (drawn, left) in drawn.iter().zip(lefts) {
        let left = f64::from(left);
        assert_eq!(drawn.pixels, (4, 3));
        assert_eq!(drawn.jpeg, None);
        let (color, alpha) = drawn.sample.unwrap();
        assert!(color.iter().all(|&value| value < 16), "{color:?}");
        assert_eq!(alpha, 255);
        assert_near(drawn.bounds, [left, 20.0, left + 40.0, 50.0]);
    }
}

#[test]
fn warns_of_each_use_of_an_image_that_it_leaves_out_and_names_its_kind() {
    let fonts = FontDb::new();
    let broken = paint::Image::new(b"\xFF\xD8\xFF".to_vec());
    let page = || image_page(vec![image_item(&broken, (0, 0, 10, 10), None)]);
    let list = DisplayList::new(vec![page(), page()]);
    let written = write_warned(&list, &fonts).unwrap();
    let warning = Warning::ImageSkipped {
        format: ImageFormat::Jpeg,
        fault: ImageFault::Data,
    };
    assert_eq!(written.warnings.iter().collect::<Vec<_>>(), [(&warning, 2)]);
    assert_eq!(warning.kind(), "pdf-image-skipped");
    assert_eq!(
        warning.to_string(),
        "an image in JPEG format is left out of the PDF: its data does not decode"
    );
    let metafile = Warning::ImageSkipped {
        format: ImageFormat::Emf,
        fault: ImageFault::Format,
    };
    assert_eq!(
        metafile.to_string(),
        "an image in EMF format is left out of the PDF: the output draws no image of this format"
    );
}

#[test]
fn streams_objects_incrementally_to_writer_matching_write_pdf() {
    struct CountingWriter {
        buf: Vec<u8>,
        write_calls: usize,
        flushes: usize,
    }
    impl std::io::Write for CountingWriter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.write_calls += 1;
            self.buf.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let mut sink = CountingWriter {
        buf: Vec::new(),
        write_calls: 0,
        flushes: 0,
    };
    super::write_pdf_to(&list, &fonts, &mut sink).unwrap();
    assert!(
        sink.write_calls >= 10,
        "expected incremental object writes, got {}",
        sink.write_calls
    );
    assert_eq!(sink.flushes, 1);
    assert_eq!(sink.buf, write_pdf(&list, &fonts).unwrap());
}

/// Multi-glyph clusters in a 45-degree turned run must come back at each glyph's exact half-EMU
/// rather than losing half-EMUs to integer truncation in the inverse transform.
#[test]
fn places_multi_glyph_clusters_of_a_diagonal_run_at_their_own_half_emus() {
    let (fonts, font) = carlito().unwrap();
    let part = 707_107_i32;
    let turn45 = paint::Turn {
        xx: part,
        yx: -part,
        xy: part,
        yy: part,
    };
    let mut items = Vec::new();
    let mut expected = Vec::new();
    for i in 0..40_i64 {
        let mut item = run(
            &fonts,
            font,
            "ab",
            pt(9),
            Rgb::BLACK,
            Placement::at(
                (80 + i * 11) * POINT + i * 317,
                (120 + (i % 10) * 37) * POINT + i * 521,
            ),
        );
        if let Item::Glyphs(glyphs) = &mut item {
            glyphs.turn = Some(turn45);
            let first = glyphs.glyphs[0].clone();
            for (idx, glyph) in glyphs.glyphs.iter_mut().enumerate() {
                let along = if idx == 0 { 0 } else { 5_000 + i * 317 };
                let step = i64::try_from(
                    i128::from(along) * i128::from(part) / i128::from(paint::Turn::SCALE),
                )
                .unwrap();
                glyph.x = Length::from_units(first.x.units() + step);
                glyph.y = Length::from_units(first.y.units() - step);
                glyph.text_start = 0;
                glyph.text_end = 2;
                expected.push((glyph.x.units(), glyph.y.units()));
            }
        }
        items.push(item);
    }
    let list = DisplayList::new(vec![Page::new(
        pt(612),
        pt(792),
        Orientation::Portrait,
        items,
    )]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let page = &read(&pdf)[0];
    assert_eq!(page.shown.len(), expected.len());
    for (shown, (x, y)) in page.shown.iter().zip(expected) {
        assert!(
            reads_as(shown.x, x) && reads_as(shown.y, y),
            "expected ({x}, {y}) half-EMUs, got ({}, {})",
            shown.x * per_point(),
            shown.y * per_point(),
        );
    }
}

#[test]
fn writes_external_and_internal_link_annotations_deterministically() {
    use hayro::hayro_syntax::object::dict::keys::{A, ANNOTS, BORDER, D, RECT, S, SUBTYPE, URI};
    use hayro::hayro_syntax::object::{Dict, Name as PdfName, Object, String as PdfStr};

    use super::{
        PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfRect, write_pdf_with_navigation,
    };

    let fonts = FontDb::new();
    let list = DisplayList::new(vec![page(200, 300, vec![]), page(200, 300, vec![])]);
    let nav = PdfNavigation::new(
        vec![
            PdfLink::new(
                0,
                PdfRect::new(pt(20), pt(40), pt(80), pt(12)),
                PdfLinkTarget::Uri("https://f-office.org/docs".to_owned()),
            ),
            PdfLink::new(
                0,
                PdfRect::new(pt(20), pt(60), pt(70), pt(12)),
                PdfLinkTarget::Destination(PdfDestination::new(1, Some(pt(15)), Some(pt(50)))),
            ),
            PdfLink::new(
                5,
                PdfRect::new(pt(10), pt(10), pt(10), pt(10)),
                PdfLinkTarget::Uri("https://ignored.invalid".to_owned()),
            ),
            PdfLink::new(
                0,
                PdfRect::new(pt(10), pt(10), Length::ZERO, pt(10)),
                PdfLinkTarget::Uri("https://zero-width.invalid".to_owned()),
            ),
        ],
        Vec::new(),
    );

    let first = write_pdf_with_navigation(&list, &fonts, &nav)
        .unwrap()
        .value;
    let second = write_pdf_with_navigation(&list, &fonts, &nav)
        .unwrap()
        .value;
    assert_eq!(first, second);

    let parsed = Pdf::new(first).unwrap();
    let pages = parsed.pages();
    let annots: Vec<Dict<'_>> = pages[0]
        .raw()
        .get::<Array<'_>>(ANNOTS)
        .unwrap()
        .iter::<Dict<'_>>()
        .collect();
    let ext = &annots[0];
    let ext_action = ext.get::<Dict<'_>>(A).unwrap();
    let goto = annots[1].get::<Dict<'_>>(A).unwrap();
    let dest_objs: Vec<Object<'_>> = goto
        .get::<Array<'_>>(D)
        .unwrap()
        .iter::<Object<'_>>()
        .collect();

    assert_eq!(
        (
            annots.len(),
            pages[1].raw().get::<Array<'_>>(ANNOTS).is_none(),
            ext.get::<PdfName<'_>>(SUBTYPE).unwrap().as_str(),
            ext.get::<Array<'_>>(BORDER)
                .unwrap()
                .iter::<f32>()
                .collect::<Vec<_>>(),
            ext.get::<Array<'_>>(RECT)
                .unwrap()
                .iter::<f32>()
                .collect::<Vec<_>>(),
            ext_action.get::<PdfName<'_>>(S).unwrap().as_str(),
            ext_action.get::<PdfStr<'_>>(URI).unwrap().as_ref(),
            goto.get::<PdfName<'_>>(S).unwrap().as_str(),
            dest_objs.len(),
            matches!(dest_objs[4], Object::Null(_)),
        ),
        (
            2,
            true,
            "Link",
            vec![0.0, 0.0, 0.0],
            vec![20.0, 248.0, 100.0, 260.0],
            "URI",
            b"https://f-office.org/docs".as_slice(),
            "GoTo",
            5,
            true,
        )
    );
}

#[test]
fn writes_hierarchical_outlines_deterministically() {
    use hayro::hayro_syntax::object::dict::keys::{
        COUNT, DEST, FIRST, LAST, NEXT, OUTLINES, PARENT, PREV, TITLE,
    };
    use hayro::hayro_syntax::object::{Dict, String as PdfStr};

    use super::{PdfDestination, PdfNavigation, PdfOutlineItem, write_pdf_with_navigation};

    let fonts = FontDb::new();
    let list = DisplayList::new(vec![page(200, 300, vec![]), page(200, 300, vec![])]);
    let nav = PdfNavigation::new(
        Vec::new(),
        vec![
            PdfOutlineItem::new(
                0,
                "Introduction".to_owned(),
                PdfDestination::new(0, Some(pt(20)), Some(pt(24))),
            ),
            PdfOutlineItem::new(
                2,
                "Skipped Level — Überblick".to_owned(),
                PdfDestination::new(0, Some(pt(20)), Some(pt(100))),
            ),
            PdfOutlineItem::new(
                0,
                "Appendix".to_owned(),
                PdfDestination::new(1, None, Some(pt(30))),
            ),
        ],
    );

    let first = write_pdf_with_navigation(&list, &fonts, &nav)
        .unwrap()
        .value;
    let second = write_pdf_with_navigation(&list, &fonts, &nav)
        .unwrap()
        .value;
    assert_eq!(first, second);

    let parsed = Pdf::new(first).unwrap();
    let xref = parsed.xref();
    let root = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let outlines_ref = root.get_ref(OUTLINES).unwrap();
    let outlines = root.get::<Dict<'_>>(OUTLINES).unwrap();
    let first_ref = outlines.get_ref(FIRST).unwrap();
    let last_ref = outlines.get_ref(LAST).unwrap();
    let first_item = outlines.get::<Dict<'_>>(FIRST).unwrap();
    let last_item = outlines.get::<Dict<'_>>(LAST).unwrap();
    let child = first_item.get::<Dict<'_>>(FIRST).unwrap();

    assert_eq!(
        (
            outlines.get::<i32>(COUNT).unwrap(),
            first_item.get::<PdfStr<'_>>(TITLE).unwrap().as_ref(),
            first_item.get::<i32>(COUNT).unwrap(),
            first_item.get_ref(PARENT),
            first_item.get_ref(NEXT),
            first_item.get_ref(PREV),
        ),
        (
            3,
            b"Introduction".as_slice(),
            1,
            Some(outlines_ref),
            Some(last_ref),
            None,
        )
    );
    assert!(first_item.get::<Array<'_>>(DEST).is_some());
    assert_eq!(
        (
            child.get_ref(PARENT),
            child
                .get::<PdfStr<'_>>(TITLE)
                .unwrap()
                .starts_with(&[0xFE, 0xFF]),
            last_item.get::<PdfStr<'_>>(TITLE).unwrap().as_ref(),
            last_item.get_ref(PARENT),
            last_item.get_ref(PREV),
            last_item.get_ref(NEXT),
        ),
        (
            Some(first_ref),
            true,
            b"Appendix".as_slice(),
            Some(outlines_ref),
            Some(first_ref),
            None,
        )
    );
}

#[test]
fn empty_text_glyph_layer_wraps_in_empty_actual_text() {
    let (fonts, font) = carlito().unwrap();
    let gid = fonts.glyph_id(font, 'A').unwrap();
    let layer0 = Item::Glyphs(GlyphRun {
        font,
        size: Length::from_units(12 * POINT),
        color: RED,
        text: "A".to_owned(),
        glyphs: vec![Glyph {
            id: gid,
            x: Length::from_units(72 * POINT),
            y: Length::from_units(100 * POINT),
            text_start: 0,
            text_end: 1,
        }],
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    });
    let layer1 = Item::Glyphs(GlyphRun {
        font,
        size: Length::from_units(12 * POINT),
        color: Rgb { r: 0, g: 0, b: 255 },
        text: String::new(),
        glyphs: vec![Glyph {
            id: gid,
            x: Length::from_units(72 * POINT),
            y: Length::from_units(100 * POINT),
            text_start: 0,
            text_end: 0,
        }],
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    });
    let list = DisplayList::new(vec![page(300, 200, vec![layer0, layer1])]);
    let pdf = write_pdf(&list, &fonts).unwrap();
    let key = b"/ActualText";
    let spans: usize = Pdf::new(pdf)
        .unwrap()
        .objects()
        .into_iter()
        .filter_map(hayro::hayro_syntax::object::Object::into_stream)
        .filter_map(|stream| stream.decoded().ok())
        .map(|content| content.windows(key.len()).filter(|w| w == key).count())
        .sum();
    assert_eq!(spans, 1);
}

#[test]
fn filled_and_outlined_run_suppresses_text_on_stroke_pass() {
    let (fonts, font) = carlito().unwrap();
    let count_actual_text = |pdf: &[u8]| -> usize {
        let key = b"/ActualText";
        Pdf::new(pdf.to_vec())
            .unwrap()
            .objects()
            .into_iter()
            .filter_map(hayro::hayro_syntax::object::Object::into_stream)
            .filter_map(|stream| stream.decoded().ok())
            .map(|content| content.windows(key.len()).filter(|w| w == key).count())
            .sum()
    };
    let mut filled_and_outlined = run(
        &fonts,
        font,
        "Outlined",
        pt(12),
        Rgb::BLACK,
        Placement::at(72 * POINT, 100 * POINT),
    );
    if let Item::Glyphs(glyphs) = &mut filled_and_outlined {
        glyphs.outline = Some(paint::Outline {
            color: Rgb { r: 200, g: 0, b: 0 },
            width: Length::from_units(POINT),
            join: paint::Join::Round,
        });
    }
    let pdf_both = write_pdf(
        &DisplayList::new(vec![page(300, 200, vec![filled_and_outlined])]),
        &fonts,
    )
    .unwrap();
    // The fill pass emits normal text; the stroke pass wraps in empty `/ActualText <FEFF>` so
    // PDF text extractors do not duplicate the word.
    assert_eq!(count_actual_text(&pdf_both), 1);

    let mut stroke_only = run(
        &fonts,
        font,
        "Outlined",
        pt(12),
        Rgb::BLACK,
        Placement::at(72 * POINT, 100 * POINT),
    );
    if let Item::Glyphs(glyphs) = &mut stroke_only {
        glyphs.filled = false;
        glyphs.outline = Some(paint::Outline {
            color: Rgb { r: 200, g: 0, b: 0 },
            width: Length::from_units(POINT),
            join: paint::Join::Round,
        });
    }
    let pdf_stroke = write_pdf(
        &DisplayList::new(vec![page(300, 200, vec![stroke_only])]),
        &fonts,
    )
    .unwrap();
    // A stroke-only run has no fill pass, so its text is not suppressed.
    assert_eq!(count_actual_text(&pdf_stroke), 0);
}

#[test]
fn reused_cid_in_multi_glyph_cluster_triggers_actual_text_in_both_orders() {
    let (fonts, font) = carlito().unwrap();
    let gid_a = fonts.glyph_id(font, 'a').unwrap();
    let gid_b = fonts.glyph_id(font, 'b').unwrap();
    let standalone_b = |y: i64| {
        Item::Glyphs(GlyphRun {
            font,
            size: Length::from_units(12 * POINT),
            color: Rgb::BLACK,
            text: "b".to_owned(),
            glyphs: vec![Glyph {
                id: gid_b,
                x: Length::from_units(72 * POINT),
                y: Length::from_units(y * POINT),
                text_start: 0,
                text_end: 1,
            }],
            outline: None,
            filled: true,
            effect: false,
            turn: None,
        })
    };
    let cluster_ab = |y: i64| {
        Item::Glyphs(GlyphRun {
            font,
            size: Length::from_units(12 * POINT),
            color: Rgb::BLACK,
            text: "ab".to_owned(),
            glyphs: vec![
                Glyph {
                    id: gid_a,
                    x: Length::from_units(72 * POINT),
                    y: Length::from_units(y * POINT),
                    text_start: 0,
                    text_end: 2,
                },
                Glyph {
                    id: gid_b,
                    x: Length::from_units(80 * POINT),
                    y: Length::from_units(y * POINT),
                    text_start: 0,
                    text_end: 2,
                },
            ],
            outline: None,
            filled: true,
            effect: false,
            turn: None,
        })
    };
    let count_actual_text = |items: Vec<Item>| -> usize {
        let pdf = write_pdf(&DisplayList::new(vec![page(300, 200, items)]), &fonts).unwrap();
        let key = b"/ActualText";
        Pdf::new(pdf)
            .unwrap()
            .objects()
            .into_iter()
            .filter_map(hayro::hayro_syntax::object::Object::into_stream)
            .filter_map(|stream| stream.decoded().ok())
            .map(|content| content.windows(key.len()).filter(|w| w == key).count())
            .sum()
    };
    // Order 1: standalone 'b' first, then multi-glyph cluster [a, b] sharing "ab".
    assert!(count_actual_text(vec![standalone_b(80), cluster_ab(100)]) >= 1);
    // Order 2: multi-glyph cluster [a, b] first, then standalone 'b' must ALSO emit /ActualText
    // because CID(b) was claimed with "" in the cluster.
    assert!(count_actual_text(vec![cluster_ab(80), standalone_b(100)]) >= 2);
}

#[cfg(feature = "development")]
#[test]
fn feeds_each_place_target_and_title_of_the_navigation() {
    use super::{PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect};

    struct Fed(Vec<u8>);
    impl paint::ContentHasher for Fed {
        fn update(&mut self, bytes: &[u8]) {
            self.0.extend_from_slice(bytes);
        }
        fn update_image_payload(&mut self, _: &paint::Image) {}
    }
    let fed = |navigation: &PdfNavigation| {
        let mut fed = Fed(Vec::new());
        navigation.feed_content(&mut fed);
        fed.0
    };
    let at = |top: i64| PdfDestination::new(1, Some(Length::ZERO), Some(Length::from_units(top)));
    let area = PdfRect::new(Length::ZERO, Length::ZERO, pt(10), pt(5));
    let navigation = |top: i64, target: PdfLinkTarget, title: &str| {
        PdfNavigation::new(
            vec![PdfLink::new(0, area, target)],
            vec![PdfOutlineItem::new(0, title.to_owned(), at(top))],
        )
    };
    let inside = || PdfLinkTarget::Destination(at(100));
    let base = fed(&navigation(100, inside(), "A"));
    assert_eq!(base, fed(&navigation(100, inside(), "A")));
    for other in [
        navigation(101, inside(), "A"),
        navigation(100, PdfLinkTarget::Destination(at(101)), "A"),
        navigation(
            100,
            PdfLinkTarget::Uri("https://example.com/".to_owned()),
            "A",
        ),
        navigation(100, inside(), "B"),
        PdfNavigation::new(
            Vec::new(),
            vec![PdfOutlineItem::new(0, "A".to_owned(), at(100))],
        ),
    ] {
        assert_ne!(base, fed(&other));
    }
}

#[test]
fn preserves_slanted_four_corner_path_vertices_past_reader_rect_snap() {
    let fonts = FontDb::new();
    // Tilt by 76 half-EMUs (~0.003 pt < 1/256 pt = 0.00390625 pt): hayro-interpret's
    // `path_as_rect` snaps a 5-element path to its axis-aligned bounding box unless the writer
    // emits the closing LineTo before Close.
    let tilt = Length::from_units(76);
    let corner = |x, y| paint::Point { x, y };
    let quad = PathItem {
        commands: vec![
            PathCommand::MoveTo(corner(pt(20), pt(20))),
            PathCommand::LineTo(corner(pt(140), pt(20) + tilt)),
            PathCommand::LineTo(corner(pt(140), pt(24) + tilt)),
            PathCommand::LineTo(corner(pt(20), pt(24))),
            PathCommand::Close,
        ],
        color: RED,
        fill_rule: paint::FillRule::NonZero,
    };
    let page = Page::new(
        pt(180),
        pt(50),
        Orientation::Portrait,
        vec![Item::Path(quad)],
    );
    let pdf = write_pdf(&DisplayList::new(vec![page]), &fonts).unwrap();
    let pts = &read(&pdf)[0].filled[0].points;
    assert_eq!(pts.len(), 5, "expected 5 explicit vertices, got {pts:?}");
    assert!((pts[0].1 - 20.0).abs() < 1e-4, "{pts:?}");
    assert!(
        (pts[1].1 - (20.0 + tilt.points_f64())).abs() < 1e-4,
        "slanted corner was snapped to rect: {pts:?}"
    );
}

#[test]
fn keeps_in_page_vertices_of_off_page_group_clips_at_their_half_emus() {
    let fonts = FontDb::new();
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    // A rectangular GroupClip extending 50,000 pt off-page: anchoring at the page-clamped span
    // keeps the in-page left/top edges at their exact half-EMUs without splitting the clip.
    let left = pt(100) + Length::from_units(13);
    let top = pt(25) + Length::from_units(7);
    let group = Item::Group(Group {
        items: vec![image_item(&png, (90, 20, 40, 30), None)],
        clip: Some(GroupClip::rect(left, top, pt(50_000), pt(30_000))),
        places: f_office_paint::GroupPlaces::Own,
        opacity: paint::Opacity::FULL,
    });
    let page = Page::new(pt(300), pt(500), Orientation::Portrait, vec![group]);
    let drawn = &read(&write_pdf(&DisplayList::new(vec![page]), &fonts).unwrap())[0].drawn;
    let clip = drawn[0].clip.unwrap();
    assert!(reads_as(clip[0], left.units()), "{clip:?} vs {left:?}");
    assert!(reads_as(clip[1], top.units()), "{clip:?} vs {top:?}");
}
