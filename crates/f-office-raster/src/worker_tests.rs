//! The raster worker's engine against the viewer's own rasterizer, through the client: faces
//! that the worker loads in another order than the viewer, an image that many pages share,
//! responses that come too late, and files that the worker drops to keep within its budget.

use std::sync::Arc;
use std::time::Duration;

use f_office_fonts::open_fonts::OpenFont;
use f_office_fonts::{FontDb, FontId};
use f_office_paint::testing::{carlito, encoded, image_item, page, pt};
use f_office_paint::{Glyph, GlyphRun, Image, ImageData, Item, Page, Rgb};

use crate::protocol::{each_item_mut, image_of};
use crate::{
    FontKey, PixelOrder, PixelRegion, Pixmap, RasterClient, RasterFailure, RasterRequest,
    RasterResponse, RasterWorkerEngine, ResourceDigest, Stale, page_size, render_page,
    render_region,
};

const DPI: u32 = 96;

/// A clock that always gives the same time, which the tests do not read.
fn no_time() -> Duration {
    Duration::ZERO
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

/// A line of 40 glyphs of `font` with its baseline `top` points from the top of the page.
fn line(font: FontId, top: i32) -> Item {
    let glyphs = (0..40)
        .map(|index: i32| Glyph {
            id: u32::try_from(3 + index).expect("a glyph ID"),
            x: pt(36 + 13 * index),
            y: pt(top),
            text_start: 0,
            text_end: 0,
        })
        .collect();
    Item::Glyphs(GlyphRun {
        font,
        size: pt(11),
        color: Rgb {
            r: 20,
            g: 40,
            b: 90,
        },
        text: String::from("text that a drawing does not read"),
        glyphs,
        outline: None,
        filled: true,
        effect: false,
        turn: None,
    })
}

/// A Letter page with a line of each of `fonts`.
fn lines_page(fonts: &[FontId]) -> Page {
    let items = (0..)
        .zip(fonts)
        .map(|(index, &font)| line(font, 72 + 30 * index));
    page(612, 792, items.collect())
}

/// A PNG picture of 24 by 16 pixels whose colors start from `shade`.
fn picture(shade: u8) -> Image {
    let pixels = image::RgbaImage::from_fn(24, 16, |x, y| {
        let x = u8::try_from(x * 10).expect("a channel");
        let y = u8::try_from(y * 15).expect("a channel");
        image::Rgba([x, y, shade, 255])
    });
    encoded(pixels, image::ImageFormat::Png).expect("a PNG file")
}

/// The same picture as `image` with bytes of its own.
fn copy_of(image: &Image) -> Image {
    let bytes = image.load_bytes().expect("the bytes");
    Image::new(Arc::<[u8]>::from(bytes.to_vec()))
}

/// The bytes of the images of a request's page.
fn image_bytes(request: &RasterRequest) -> usize {
    let mut items = request.page.items().to_vec();
    let mut bytes = 0;
    each_item_mut(&mut items, &mut |item| {
        if let Some(image) = image_of(item)
            && let ImageData::Inline(held) = &image.data
        {
            bytes += held.len();
        }
    });
    bytes
}

/// The pixels of a response.
fn pixels(response: &RasterResponse) -> &Pixmap {
    &response.drawing.as_ref().expect("a drawing").value
}

/// Sends `page`, the page `index` in `version`, through `client` to `engine`, and gives the
/// response, which the client takes as current.
fn draw(
    (client, engine): (&mut RasterClient, &mut RasterWorkerEngine),
    page: &Page,
    fonts: &FontDb,
    (index, version): (u32, u64),
) -> RasterResponse {
    let request = client.request(page, fonts, (index, version), whole(page), DPI);
    let response = engine.execute(request, &no_time);
    assert_eq!(client.receive(&response), Ok(()));
    response
}

/// The viewer's fonts, Carlito and the faces of the open fonts, and four of their faces from
/// the first to the last, each in a file of its own.
fn viewer_faces() -> (FontDb, [FontId; 4]) {
    let (mut fonts, carlito) = carlito().expect("Carlito");
    let mut faces = vec![carlito];
    for font in OpenFont::all() {
        for file in &font.files {
            faces.extend(fonts.add_static(file.bytes).expect("an open font"));
        }
    }
    let last = faces.len() - 1;
    let chosen = [faces[0], faces[last / 3], faces[2 * last / 3], faces[last]];
    assert!(
        chosen[3].index() > 3,
        "the open fonts give the viewer more faces"
    );
    (fonts, chosen)
}

/// The worker's ID of the viewer's font `viewer`, by the faces `keys` that a request named.
fn worker_id(
    engine: &mut RasterWorkerEngine,
    keys: &[(FontId, FontKey)],
    viewer: FontId,
) -> FontId {
    let (_, face) = keys
        .iter()
        .find(|(font, _)| *font == viewer)
        .expect("a face");
    engine.worker_face(*face).expect("a worker face")
}

#[test]
fn faces_that_the_worker_loads_in_reverse_order_draw_the_viewer_page() {
    let (viewer_fonts, chosen) = viewer_faces();
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let mut engine = RasterWorkerEngine::new();
    let mut keys = Vec::new();
    // Each page has one more face than the one before, from the viewer's last face, so that
    // the worker loads the faces in reverse order and gives them IDs other than the viewer's.
    for count in 1..=chosen.len() {
        let fonts = &chosen[chosen.len() - count..];
        let page = lines_page(fonts);
        let request = client.request(&page, &viewer_fonts, (0, 1), whole(&page), DPI);
        assert_eq!(
            request.font_files.len(),
            1,
            "one new font file for each page"
        );
        keys = request
            .fonts
            .iter()
            .map(|font| (font.font, font.face))
            .collect();
        let response = engine.execute(request, &no_time);
        assert_eq!(client.receive(&response), Ok(()));
        let local = render_page(&page, &viewer_fonts, DPI).expect("the page");
        assert_eq!(pixels(&response), &local.value, "{count} faces");
    }
    // The worker's first face is the viewer's last, and its last the viewer's first.
    assert_eq!(
        worker_id(&mut engine, &keys, chosen[3]),
        FontId::from_index(0)
    );
    assert_eq!(
        worker_id(&mut engine, &keys, chosen[0]),
        FontId::from_index(3)
    );
}

#[test]
fn an_image_on_fifty_pages_goes_to_the_worker_once() {
    let fonts = FontDb::new();
    let image = picture(200);
    let file_bytes = image.load_bytes().expect("the bytes").len();
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let mut engine = RasterWorkerEngine::new();
    let (mut files, mut sent) = (0, 0);
    for index in 0..50 {
        // Every other page holds a copy of the file, with the same bytes at another address.
        let shown = if index % 2 == 0 {
            image.clone()
        } else {
            copy_of(&image)
        };
        let x = 36 + 7 * i32::try_from(index).expect("a small index");
        let page = page(612, 792, vec![image_item(&shown, (x, 100, 200, 120), None)]);
        let request = client.request(&page, &fonts, (index, 1), whole(&page), DPI);
        assert_eq!(image_bytes(&request), 0, "the page carries no image bytes");
        files += request.image_files.len();
        sent += request
            .image_files
            .iter()
            .map(|file| file.bytes().len())
            .sum::<usize>();
        let response = engine.execute(request, &no_time);
        assert_eq!(client.receive(&response), Ok(()));
        let local = render_page(&page, &fonts, DPI).expect("the page");
        assert_eq!(pixels(&response), &local.value, "page {index}");
    }
    assert_eq!((files, sent), (1, file_bytes));
    assert_eq!(engine.held_files(), 1);
}

/// A worker's answers to requests of a page of one line, the page 2 of a document.
struct Answers {
    fonts: FontDb,
    page: Page,
    engine: RasterWorkerEngine,
}

impl Answers {
    fn new() -> Self {
        let (fonts, font) = carlito().expect("Carlito");
        Self {
            page: lines_page(&[font]),
            fonts,
            engine: RasterWorkerEngine::new(),
        }
    }

    /// The ID of the request that `client` makes of the page in `version`, and the response.
    fn answer(&mut self, client: &mut RasterClient, version: u64) -> (u64, RasterResponse) {
        let request = client.request(
            &self.page,
            &self.fonts,
            (2, version),
            whole(&self.page),
            DPI,
        );
        (
            request.identity.request_id,
            self.engine.execute(request, &no_time),
        )
    }
}

#[test]
fn a_response_that_the_client_does_not_wait_for_is_stale() {
    let mut worker = Answers::new();
    let mut client = RasterClient::new(7, PixelOrder::Rgba);
    let (_, current) = worker.answer(&mut client, 1);
    assert_eq!(client.receive(&current), Ok(()));
    // A response that the client took once, or of a request that it no longer waits for.
    assert_eq!(client.receive(&current), Err(Stale::Request));
    let (id, cancelled) = worker.answer(&mut client, 1);
    assert!(client.cancel(id));
    assert_eq!(client.receive(&cancelled), Err(Stale::Request));
}

#[test]
fn a_response_of_an_earlier_layout_or_document_is_stale() {
    let mut worker = Answers::new();
    let mut client = RasterClient::new(7, PixelOrder::Rgba);
    let mut answer = |client: &mut RasterClient, version| worker.answer(client, version);
    // The page's layout changed after the request.
    let (_, earlier) = answer(&mut client, 1);
    client.page_changed(2, 2);
    assert_eq!(client.receive(&earlier), Err(Stale::PageVersion));
    // A request of the page's current version is current again.
    let (_, again) = answer(&mut client, 2);
    assert_eq!(client.receive(&again), Ok(()));
    // The viewer opened another document after the request.
    let (_, opened) = answer(&mut client, 2);
    client.set_document(8);
    assert_eq!(client.receive(&opened), Err(Stale::Document));
}

#[test]
fn the_worker_drops_the_least_recently_used_files_beyond_its_budget() {
    let fonts = FontDb::new();
    let pictures = [picture(10), picture(120), picture(240)];
    let largest = pictures
        .iter()
        .map(|image| image.load_bytes().expect("the bytes").len())
        .max()
        .expect("three pictures");
    let digest = |index: usize| ResourceDigest::of(&pictures[index].load_bytes().expect("bytes"));
    let pages = pictures.each_ref().map(|image| {
        page(
            612,
            792,
            vec![image_item(image, (100, 100, 200, 120), None)],
        )
    });
    // Room for two of the pictures and not three.
    let mut engine = RasterWorkerEngine::with_budgets(largest * 5 / 2, 1 << 20);
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let send = |index: usize, client: &mut RasterClient, engine: &mut RasterWorkerEngine| {
        let request = client.request(&pages[index], &fonts, (0, 1), whole(&pages[index]), DPI);
        let sent = request.image_files.len();
        let response = engine.execute(request, &no_time);
        assert_eq!(client.receive(&response), Ok(()));
        let local = render_page(&pages[index], &fonts, DPI).expect("the page");
        assert_eq!(pixels(&response), &local.value, "picture {index}");
        (sent, response.evicted)
    };
    assert_eq!(send(0, &mut client, &mut engine), (1, vec![]));
    assert_eq!(send(1, &mut client, &mut engine), (1, vec![]));
    // The first picture is used again, so the second is the least recently used.
    assert_eq!(send(0, &mut client, &mut engine), (0, vec![]));
    assert_eq!(send(2, &mut client, &mut engine), (1, vec![digest(1)]));
    // The client sends the second picture again, and the worker drops the first.
    assert_eq!(send(1, &mut client, &mut engine), (1, vec![digest(0)]));
    assert_eq!(engine.held_files(), 2);
    assert!(engine.held_bytes() <= largest * 5 / 2);
}

#[test]
fn a_worker_that_lacks_a_file_asks_for_it_and_gets_it_with_the_next_request() {
    let (fonts, font) = carlito().expect("Carlito");
    let image = picture(90);
    let mut items = vec![line(font, 72)];
    items.push(image_item(&image, (100, 200, 120, 80), None));
    let page = page(612, 792, items);
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    draw(
        (&mut client, &mut RasterWorkerEngine::new()),
        &page,
        &fonts,
        (0, 1),
    );
    // A new worker, such as one that a browser started again, holds no file.
    let mut engine = RasterWorkerEngine::new();
    let request = client.request(&page, &fonts, (0, 1), whole(&page), DPI);
    assert!(request.font_files.is_empty() && request.image_files.is_empty());
    let response = engine.execute(request, &no_time);
    assert_eq!(client.receive(&response), Ok(()));
    let Err(RasterFailure::Missing(missing)) = &response.drawing else {
        panic!("the worker draws without the files: {:?}", response.drawing);
    };
    assert_eq!(missing.len(), 2);
    let again = draw((&mut client, &mut engine), &page, &fonts, (0, 1));
    let local = render_page(&page, &fonts, DPI).expect("the page");
    assert_eq!(pixels(&again), &local.value);
}

#[test]
fn fonts_that_the_worker_drops_load_again_with_new_ids() {
    let (mut viewer_fonts, carlito) = carlito().expect("Carlito");
    let mut faces = vec![carlito];
    let files: Vec<&'static [u8]> = OpenFont::all()
        .into_iter()
        .flat_map(|font| font.files.into_iter().map(|file| file.bytes))
        .take(2)
        .collect();
    for bytes in &files {
        faces.extend(viewer_fonts.add_static(bytes).expect("an open font"));
    }
    let largest = faces
        .iter()
        .map(|&face| viewer_fonts.data(face).expect("a file").0.len())
        .max()
        .expect("three files");
    // Room for the largest font file, and so for one file only.
    let mut engine = RasterWorkerEngine::with_budgets(largest, 1 << 20);
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    for (step, &face) in faces.iter().chain(&faces).enumerate() {
        let page = lines_page(&[face]);
        let response = draw((&mut client, &mut engine), &page, &viewer_fonts, (0, 1));
        let local = render_page(&page, &viewer_fonts, DPI).expect("the page");
        assert_eq!(pixels(&response), &local.value, "step {step}");
        assert_eq!(engine.held_files(), 1, "step {step}");
    }
}

#[test]
fn a_region_of_the_worker_is_the_region_of_the_viewer() {
    let (fonts, font) = carlito().expect("Carlito");
    let image = picture(40);
    let mut items = vec![line(font, 72), line(font, 100)];
    items.push(image_item(&image, (60, 80, 200, 120), None));
    let page = page(612, 792, items);
    let region = PixelRegion {
        x: 70,
        y: 90,
        width: 300,
        height: 61,
    };
    let mut client = RasterClient::new(1, PixelOrder::Rgba);
    let mut engine = RasterWorkerEngine::new();
    let response = engine.execute(client.request(&page, &fonts, (0, 1), region, DPI), &no_time);
    assert_eq!(client.receive(&response), Ok(()));
    let local = render_region(&page, &fonts, region, DPI).expect("the region");
    assert_eq!(pixels(&response), &local.value);
}

#[test]
fn each_request_draws_at_its_own_resolution_in_the_client_order() {
    let (fonts, font) = carlito().expect("Carlito");
    let page = lines_page(&[font]);
    let mut client = RasterClient::new(1, PixelOrder::Bgra);
    let mut engine = RasterWorkerEngine::new();
    let region = |dpi| {
        let (width, height) = page_size(&page, dpi).expect("a page size");
        PixelRegion {
            x: 0,
            y: 0,
            width,
            height,
        }
    };
    let requests =
        [DPI, 2 * DPI].map(|dpi| client.request(&page, &fonts, (0, 1), region(dpi), dpi));
    for (request, dpi) in requests.into_iter().zip([DPI, 2 * DPI]) {
        let response = engine.execute(request, &no_time);
        assert_eq!(client.receive(&response), Ok(()), "{dpi} dpi");
        let local = render_page(&page, &fonts, dpi).expect("the page").value;
        assert_eq!(pixels(&response).order(), PixelOrder::Bgra);
        assert_eq!(
            pixels(&response),
            &local.in_order(PixelOrder::Bgra),
            "{dpi} dpi"
        );
    }
}
