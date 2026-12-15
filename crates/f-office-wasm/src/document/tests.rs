//! Tests of the plain Rust API.

use std::rc::Rc;

use f_office::{Configuration, ConfigurationError, DateTime, Options, Target, TextStory};
use f_office_fonts::FontError;
use f_office_raster::RasterError;

use super::{Document, Error, Renderer};
use crate::options::{OpenOptions, options_from_json};
use crate::testing::{CARLITO, TWO_PAGES, docx, ink};

fn with_carlito() -> Renderer {
    let mut renderer = Renderer::new();
    assert_eq!(renderer.add_font(CARLITO), Ok(1));
    renderer
}

fn two_pages(renderer: &Renderer) -> Document {
    renderer
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .unwrap()
}

#[test]
fn loads_hyphenation_patterns_into_its_own_layouts_only() {
    use f_office::{HyphenationLanguage, HyphenationLoadError, HyphenationPatterns};
    let embedded = HyphenationPatterns::embedded();
    let mut renderer = Renderer::new();
    let other = Renderer::new();
    // A load of a language that the build embeds changes nothing.
    let tex = "\\patterns{\n1ge\n}\n";
    let german = embedded.has(HyphenationLanguage::German);
    assert_eq!(
        renderer.load_hyphenation_language("de-DE", tex),
        Ok(!german)
    );
    assert_eq!(renderer.load_hyphenation_language("de", tex), Ok(false));
    assert_eq!(
        renderer.load_hyphenation_language("ja", tex),
        Err(Error::HyphenationLanguage("ja".to_owned()))
    );
    let italian = embedded.has(HyphenationLanguage::Italian);
    assert_eq!(
        renderer.load_hyphenation_language("it", "% no patterns\n"),
        if italian {
            Ok(false)
        } else {
            Err(Error::Hyphenation(HyphenationLoadError::Empty))
        }
    );
    // The renderer's patterns replace those of the options, and another renderer keeps its own.
    let mut options = Options::default();
    options.hyphenation_patterns = HyphenationPatterns::empty();
    assert!(
        renderer
            .with_patterns(&options)
            .hyphenation_patterns
            .has(HyphenationLanguage::German)
    );
    assert_eq!(other.with_patterns(&options).hyphenation_patterns, embedded);
}

#[test]
fn adds_every_face_of_a_font() {
    let mut renderer = with_carlito();
    assert_eq!(renderer.add_font(CARLITO), Ok(1));
    assert_eq!(renderer.fonts.borrow().len(), 2);
}

#[test]
fn rejects_data_that_is_not_a_font() {
    let mut renderer = Renderer::new();
    let error = Error::Font(FontError::NotAFont);
    assert_eq!(renderer.add_font(b"not a font"), Err(error));
    assert!(renderer.fonts.borrow().is_empty());
}

#[test]
fn opens_a_docx_into_pages() {
    let document = two_pages(&with_carlito());
    assert_eq!(document.page_count(), 2);
    // The 4000 twip width snaps to 1667 device dots (200.04 pt), and pixel sizes round down.
    assert_eq!(document.page_size(0, 72), Ok((200, 300)));
    assert_eq!(document.page_size(1, 144), Ok((400, 600)));
}

/// The layout takes the target of the caller's options: each target's pages are the pages that
/// F-Office lays out for it with the same options.
#[test]
fn lays_out_for_the_target_of_the_options() {
    let renderer = with_carlito();
    let fonts = renderer.fonts.borrow();
    for target in Target::all() {
        let mut options = Options::default();
        options.configuration = Configuration::of(target);
        let document = renderer.open_docx(&docx(TWO_PAGES), &options).unwrap();
        let own = f_office::Document::open(&docx(TWO_PAGES), &fonts, &options).unwrap();
        let page = own.value.page(0).unwrap();
        assert_eq!(document.page(0), Ok(page), "{target}");
    }
}

/// JavaScript names a target by its ID in `OpenOptions`, which reads once into the options;
/// without one the options are the defaults, with Word for Windows.
#[test]
fn reads_the_target_that_javascript_names_by_its_id() {
    assert_eq!(options_from_json(None), Ok(Options::default()));
    for target in Target::all() {
        let json = format!(r#"{{"target":"{target}"}}"#);
        let read = options_from_json(Some(&json)).map(|options| options.configuration.target);
        assert_eq!(read, Ok(Some(target)));
    }
    let unknown = ConfigurationError::UnknownTarget("word-1".to_owned());
    assert_eq!(
        options_from_json(Some(r#"{"target":"word-1"}"#)),
        Err(Error::Target(unknown))
    );
}

/// JavaScript gives the date and time that date fields show as text in `OpenOptions`, which reads
/// once into the options.
#[test]
fn reads_the_date_and_time_that_javascript_gives() {
    let at = options_from_json(Some(r#"{"now":"2026-11-24T09:05:30Z"}"#)).map(|o| o.now);
    let now = DateTime {
        year: 2026,
        month: 11,
        day: 24,
        hour: 9,
        minute: 5,
        second: 30,
    };
    assert_eq!(at, Ok(Some(now)));
    assert_eq!(
        OpenOptions::default().into_options(),
        Ok(Options::default())
    );
    let wrong = options_from_json(Some(r#"{"now":"24 November"}"#));
    assert_eq!(wrong, Err(Error::Time("24 November".to_owned())));
    assert_eq!(
        Error::Time("x".to_owned()).to_string(),
        "cannot read the date and time \"x\""
    );
}

#[test]
fn rejects_a_file_that_is_not_a_docx() {
    let error = with_carlito()
        .open_docx(b"not a zip", &Options::default())
        .unwrap_err();
    assert!(matches!(error, Error::Docx(_)));
}

#[test]
fn draws_text_on_every_page() {
    let document = two_pages(&with_carlito());
    for index in 0..2 {
        let pixmap = document.render_page(index, 96).unwrap().value;
        assert_eq!((pixmap.width(), pixmap.height()), (266, 400));
        assert_eq!(pixmap.data().len(), 266 * 400 * 4);
        assert!(ink(&pixmap) > 50, "page {index}");
    }
}

/// The PDF is the engine's PDF of the same pages with the renderer's fonts.
#[test]
fn writes_its_pages_as_the_engines_pdf_with_the_fonts() {
    let renderer = with_carlito();
    let document = two_pages(&renderer);
    let pdf = document.write_pdf().unwrap();
    assert!(pdf.value.starts_with(b"%PDF-"));
    assert_eq!(pdf.warnings.len(), 0);
    let fonts = renderer.fonts.borrow();
    let own = f_office::Document::open(&docx(TWO_PAGES), &fonts, &Options::default()).unwrap();
    assert_eq!(pdf.value, own.value.write_pdf().unwrap().value);
}

#[test]
fn an_open_document_keeps_its_layout_when_fonts_are_added() {
    let mut renderer = Renderer::new();
    let before = two_pages(&renderer);
    renderer.add_font(CARLITO).unwrap();
    let after = two_pages(&renderer);
    assert_eq!(ink(&before.render_page(0, 72).unwrap().value), 0);
    assert!(ink(&after.render_page(0, 72).unwrap().value) > 0);
}

#[test]
fn rejects_a_page_index_out_of_range() {
    let document = two_pages(&with_carlito());
    for index in [2, u32::MAX] {
        let missing = Error::NoPage { index, count: 2 };
        assert_eq!(document.page_size(index, 72), Err(missing.clone()));
        assert_eq!(document.page(index), Err(missing.clone()));
        assert_eq!(document.render_page(index, 72), Err(missing));
    }
}

#[test]
fn passes_on_raster_errors() {
    let document = two_pages(&with_carlito());
    // At 200,000 dpi the page is far wider than the longest side that the rasterizer draws.
    let error = Error::Raster(RasterError::PageSize);
    assert_eq!(document.page_size(0, 200_000), Err(error.clone()));
    assert_eq!(document.render_page(0, 200_000), Err(error));
}

#[test]
fn refuses_images_with_too_many_pixels() {
    let document = two_pages(&with_carlito());
    // At 2,500 dpi each side of the page is within the rasterizer's limit, but the area is not.
    let error = Error::Raster(RasterError::TooManyPixels {
        width: 6_945,
        height: 10_416,
    });
    assert_eq!(document.render_page(0, 2_500), Err(error));
    assert_eq!(document.page_size(0, 2_500), Ok((6_945, 10_416)));
}

#[test]
fn reports_fonts_that_are_in_use() {
    let mut renderer = with_carlito();
    let document = two_pages(&renderer);
    let fonts = Rc::clone(&renderer.fonts);
    let writing = fonts.borrow_mut();
    // An open document owns its shallow font snapshot, so rendering never contends with Renderer.
    assert!(document.render_page(0, 72).is_ok());
    let opened = renderer
        .open_docx(&docx(TWO_PAGES), &Options::default())
        .map(|_| ());
    assert_eq!(opened, Err(Error::Busy));
    drop(writing);
    let _reading = fonts.borrow();
    assert_eq!(renderer.add_font(CARLITO), Err(Error::Busy));
}

/// Each error writes its own text, and its chain the text of each cause after it.
#[test]
fn errors_read_as_sentences() {
    let cases = [
        (
            Error::Font(FontError::NotAFont),
            "cannot add the font: the data is not an OpenType font",
        ),
        (
            Error::NoPage { index: 3, count: 2 },
            "page index 3 is out of range, because the page count is 2",
        ),
        (
            Error::Raster(RasterError::TooManyPixels {
                width: 1,
                height: 2,
            }),
            "cannot draw the page: the page image would be 1 by 2 pixels, which is more than \
             67108864 pixels",
        ),
        (
            Error::Raster(RasterError::PageSize),
            "cannot draw the page: the page size cannot be drawn",
        ),
        (
            Error::Target(ConfigurationError::UnknownTarget("word-1".to_owned())),
            "cannot lay out for the target: no target is named \"word-1\"",
        ),
        (Error::Busy, "the fonts are in use by another call"),
    ];
    for (error, message) in cases {
        assert_eq!(f_office::error_chain(&error), message);
    }
    assert_eq!(
        Error::Font(FontError::NotAFont).to_string(),
        "cannot add the font"
    );
    let docx = with_carlito()
        .open_docx(b"not a zip", &Options::default())
        .unwrap_err();
    assert_eq!(docx.to_string(), "cannot open the DOCX file");
    let text = f_office::error_chain(&docx);
    assert_eq!(
        text,
        "cannot open the DOCX file: the package could not be read: not a ZIP package"
    );
}

#[test]
fn keeps_the_warnings_of_the_layout() {
    let renderer = with_carlito();
    let mut installed = Options::default();
    installed
        .configuration
        .fonts
        .installed
        .insert("Carlito".to_owned(), true);
    let carlito_doc = TWO_PAGES.replace("Calibri", "Carlito");
    assert!(
        renderer
            .open_docx(&docx(&carlito_doc), &installed)
            .unwrap()
            .warnings()
            .is_empty()
    );
    let document = two_pages(&renderer);
    let texts: Vec<String> = document
        .warnings()
        .iter()
        .map(|(w, _)| w.to_string())
        .collect();
    assert_eq!(texts, ["font Calibri is drawn with Carlito"]);
}

#[test]
fn gives_the_text_map_of_a_page_and_the_text_of_a_story() {
    let document = two_pages(&with_carlito());
    let second = document.text_map(1).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].story, TextStory::Body);
    let story = document.story_text(TextStory::Body);
    assert_eq!(story.len(), 1);
    // The page break ends the first line, and the second line starts after it.
    let text = &story[0].text;
    assert_eq!(text, "One\nTwo");
    assert_eq!(text.get(second[0].start as usize..), Some("Two"));
    assert_eq!(
        document.text_map(2),
        Err(Error::NoPage { index: 2, count: 2 })
    );
}

#[test]
fn gives_the_text_maps_of_several_pages_as_those_of_each_page() {
    let document = two_pages(&with_carlito());
    let both = document.text_maps(&[1, 0]).unwrap();
    let each = [document.text_map(1).unwrap(), document.text_map(0).unwrap()];
    assert_eq!(both, each);
    assert_eq!(
        document.text_maps(&[0, 2]),
        Err(Error::NoPage { index: 2, count: 2 })
    );
}

#[test]
fn preserves_final_pass_warnings_and_block_units_after_incremental_open() {
    let renderer = with_carlito();
    let bytes = docx(TWO_PAGES);
    let options = Options::default();
    let sync_doc = renderer.open_docx(&bytes, &options).unwrap();

    let prepared = f_office::PreparedDocument::open(&bytes, &options).unwrap();
    let expected_blocks = prepared.block_count();
    let (mut inc_doc, continuation, first) = renderer.begin_open_prepared(prepared).unwrap();
    assert_eq!(
        (first.complete, first.blocks_total, first.pass),
        (false, expected_blocks, 1)
    );

    let progress = renderer
        .finish_document(&mut inc_doc, continuation.expect("multi-page continuation"))
        .unwrap();
    assert_eq!(
        (
            progress.complete,
            progress.blocks_done,
            progress.blocks_total,
            progress.pass
        ),
        (true, expected_blocks, expected_blocks, 1)
    );
    assert_eq!(inc_doc.warnings(), sync_doc.warnings());
}

#[test]
fn gives_a_call_of_a_base_tool_the_fonts_of_the_renderer() {
    let renderer = with_carlito();
    let mut files = f_office_cli::ToolFiles::new();
    files.files.push(f_office_cli::ToolFile::new(
        "Pages/two.docx",
        docx(TWO_PAGES),
    ));
    let arguments =
        r#"{"file": "Pages/two.docx", "to": "png", "pages": {"first": 2, "last": 2}, "dpi": 72}"#;
    let done = |call| match call {
        f_office_cli::ToolCall::Done(result) => result,
        other => panic!("a call that is done: {other:?}"),
    };
    let result = done(
        f_office_cli::call_tool(
            "convert",
            arguments,
            files.clone(),
            Some(renderer.tool_layout().unwrap()),
            std::time::UNIX_EPOCH,
        )
        .unwrap(),
    );
    assert!(!result.failed, "{}", result.text);
    let [f_office_cli::ToolBlock::Png(png)] = result.blocks.as_slice() else {
        panic!("one image: {} blocks", result.blocks.len());
    };
    // The width and the height of the image: a page of 200 by 300 points at 72 pixels per inch.
    let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (200, 300));

    let without = done(
        f_office_cli::call_tool("convert", arguments, files, None, std::time::UNIX_EPOCH).unwrap(),
    );
    assert!(without.failed);
    assert!(
        without.text.starts_with("error[no-fonts]: "),
        "{}",
        without.text
    );
}
