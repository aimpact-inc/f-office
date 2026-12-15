//! The one layout walk: the whole layout, the streaming layout that pauses after each block or
//! page, and the editor's recorded layout and its reflows lay out the same pages and the same
//! lines.

use std::fmt::Write as _;

use super::*;
use crate::testing::{WordParts as _, docx};
use crate::{LaidOut, LayoutStep};

/// A Letter page with a header and a footer of their own (`h1`, `f1`), as the inside of a
/// section's `w:sectPr`.
const PAGE: &str = concat!(
    r#"<w:headerReference w:type="default" r:id="h1"/>"#,
    r#"<w:footerReference w:type="default" r:id="f1"/>"#,
    r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
);

fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// `count` paragraphs of one line each, numbered from `first`.
fn lines(first: usize, count: usize) -> String {
    (first..first + count).fold(String::new(), |mut body, i| {
        let _ = write!(body, "{}", para(&format!("Line {i:03} of the body.")));
        body
    })
}

/// A paragraph of about `lines` lines.
fn long_paragraph(lines: usize) -> String {
    para(&"Words of an edit that wrap onto many more lines of the page. ".repeat(lines * 3 / 2))
}

/// A document whose body is `body` with a last section of [`PAGE`], whose header and footer
/// each hold one line.
fn with_header_and_footer(body: &str) -> Vec<u8> {
    docx(&format!("{body}<w:sectPr>{PAGE}</w:sectPr>"))
        .plain_styles()
        .word_part(
            "h1",
            "header",
            "header1.xml",
            "hdr",
            &para("The running head"),
        )
        .word_part(
            "f1",
            "footer",
            "footer1.xml",
            "ftr",
            &para("The running foot"),
        )
        .zip()
        .unwrap()
}

/// A floating table of one cell that holds `text`; two of them in a row are one table.
fn floating_table(text: &str) -> String {
    format!(
        concat!(
            r#"<w:tbl><w:tblPr>"#,
            r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="0"/>"#,
            r#"<w:tblW w:w="4000" w:type="dxa"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        ),
        para(text)
    )
}

/// A table of `rows` rows of one cell each, which runs over pages.
fn long_table(rows: usize) -> String {
    let mut table = String::from(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid>"#,
    );
    for row in 0..rows {
        let _ = write!(
            table,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            para(&format!("Row {row:03} of the table."))
        );
    }
    table.push_str("</w:tbl>");
    table
}

/// The layout of `bytes` by the streaming layout, which pauses once the body has `max_pages`
/// more finished pages or after `max_blocks` blocks in each slice.
fn streamed(
    bytes: &[u8],
    (fonts, art): (&FontDb, &ArtPictures),
    (max_pages, max_blocks): (Option<usize>, usize),
) -> LaidOut {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let mut layout = crate::PreparedDocx::open(package, &Options::default())
        .unwrap()
        .into_incremental();
    loop {
        let step = layout.step((fonts, art), max_pages, max_blocks).unwrap();
        if let LayoutStep::Finished { laid_out, .. } = step {
            return laid_out.value;
        }
    }
}

/// Checks that `ours`, a layout of `what`, has the pages, the drawing items with their glyph
/// places, and the text map lines of `theirs`.
fn assert_same_layout(ours: &LaidOut, theirs: &LaidOut, what: &str) {
    let (our_pages, their_pages) = (ours.list.pages(), theirs.list.pages());
    assert_eq!(our_pages.len(), their_pages.len(), "{what}: page count");
    for (page, (our, their)) in our_pages.iter().zip(their_pages).enumerate() {
        assert_eq!(our.items(), their.items(), "{what}: items of page {page}");
        assert_eq!(
            ours.text_map.page(page),
            theirs.text_map.page(page),
            "{what}: lines of page {page}"
        );
    }
}

/// The text of the body lines of page `page` of `engine`.
fn body_text_of_page(engine: &EditableLayoutEngine, page: usize) -> String {
    let paragraphs = engine.text_map().story(crate::text_map::TextStory::Body);
    engine
        .text_map()
        .page(page)
        .iter()
        .filter_map(|line| {
            let paragraph = paragraphs.get(line.paragraph)?;
            paragraph.text.get(line.start as usize..line.end as usize)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The body of the document of [`every_walk_lays_out_the_same_pages_and_lines`], with `edited`
/// as its sixth block: a section that ends on a page of its own, with two floating tables that
/// are one table and a table that runs over pages, and a second section.
fn sections_and_tables(edited: &str) -> String {
    format!(
        "{}{edited}{}{}{}{}{}{}<w:p><w:pPr><w:sectPr>{PAGE}</w:sectPr></w:pPr>{}</w:p>{}",
        lines(0, 5),
        lines(6, 4),
        floating_table("First floating row"),
        floating_table("Second floating row"),
        para("After the floating tables."),
        long_table(100),
        lines(100, 30),
        "<w:r><w:t>End of the first section.</w:t></w:r>",
        lines(200, 20),
    )
}

/// The whole layout, the streaming layout with a pause after each block (also between the two
/// floating tables that are one table) or after each page, and the editor's recorded layout and
/// its reflow after an edit lay out the same pages, glyph places and lines.
#[test]
fn every_walk_lays_out_the_same_pages_and_lines() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let bytes = with_header_and_footer(&sections_and_tables(&para("Line 005 of the body.")));
    let whole = cold_layout_of(&bytes, &fonts, &art);
    assert!(
        whole.list.pages().len() >= 4,
        "the document must run over pages"
    );
    for (what, budget) in [
        ("a pause after each block", (None, 1)),
        ("a pause after each page", (Some(1), usize::MAX)),
    ] {
        let stream = streamed(&bytes, (&fonts, &art), budget);
        assert_same_layout(&stream, &whole, what);
    }
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let first_page = body_text_of_page(&engine, 0);
    for row in ["First floating row", "Second floating row"] {
        assert!(first_page.contains(row), "{row} is missing: {first_page:?}");
    }

    let update = engine
        .update_paragraph(5, &long_paragraph(25), (&fonts, &art))
        .unwrap();
    assert!(!update.fast_path, "the edit must lay the pages out again");
    let edited = with_header_and_footer(&sections_and_tables(&long_paragraph(25)));
    assert_matches_layout_of(&engine, &edited, &fonts, &art);
}

/// A reflow that adds pages gives its pages the lines of their headers and footers, and keeps
/// those of the pages before and after it with their pages.
#[test]
fn a_reflow_keeps_the_lines_of_the_headers_and_footers_of_every_page() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| format!("{}{edited}{}", lines(0, 70), lines(71, 79));
    let bytes = with_header_and_footer(&body(&para("Line 070 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let pages_before = engine.pages().len();

    let update = engine
        .update_paragraph(70, &long_paragraph(60), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path && update.reflowed_pages < update.total_pages,
        "the edit must reflow from its page's checkpoint: {update:?}"
    );
    assert!(
        engine.pages().len() > pages_before,
        "the edit must add a page"
    );
    assert_matches_layout_of(
        &engine,
        &with_header_and_footer(&body(&long_paragraph(60))),
        &fonts,
        &art,
    );
}

/// A reflow from a page inside a section that ends before a later section ends the section as a
/// whole layout does: the section's last paragraph, which ends with a page break, gives the
/// next section's first paragraph its space before.
#[test]
fn a_reflow_inside_an_earlier_section_ends_that_section_as_a_whole_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| {
        format!(
            "{}{edited}{}{}{}{}",
            lines(0, 60),
            lines(61, 9),
            concat!(
                r#"<w:p><w:pPr><w:spacing w:after="480"/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/>"#,
                r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                r#"</w:sectPr></w:pPr><w:r><w:t>End of the first section.</w:t><w:br w:type="page"/></w:r></w:p>"#,
            ),
            r#"<w:p><w:pPr><w:spacing w:before="720"/></w:pPr><w:r><w:t>Start of the second section.</w:t></w:r></w:p>"#,
            lines(100, 10),
        )
    };
    let bytes = docx_of_body(&body(&para("Line 060 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);

    let update = engine
        .update_paragraph(60, &long_paragraph(25), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path && update.reflowed_pages < update.total_pages,
        "the edit must reflow from a page inside the first section: {update:?}"
    );
    assert_matches_layout_of(
        &engine,
        &docx_of_body(&body(&long_paragraph(25))),
        &fonts,
        &art,
    );
}
