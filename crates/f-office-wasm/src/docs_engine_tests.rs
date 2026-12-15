//! Tests of selection, copy and search on the text maps and story text that the engine gives
//! for documents laid out in Carlito: two columns, a table, a header, a footnote, soft wraps,
//! a ligature and a mixed line of left-to-right and right-to-left text.

use f_office_docs::{Down, GAP, HitKind, PIXELS_PER_POINT, PointerEvent, PointerKind, Viewer};
use f_office_docx::testing::{WordParts, docx};

use crate::{Document, LinkTarget, Renderer, TextLine, TextStory, options_from_json};

fn over(viewer: &mut Viewer, page: usize, (x, y): (f64, f64)) -> (f64, f64) {
    let frame = viewer.frame();
    let shown = frame
        .pages
        .iter()
        .find(|shown| shown.index == page)
        .unwrap();
    let scale = frame.zoom * PIXELS_PER_POINT;
    (
        shown.place.left + x * scale - frame.scroll.0,
        shown.place.top + y * scale - frame.scroll.1,
    )
}

const CARLITO: &[u8] = include_bytes!(concat!(
    env!(
        "F_OFFICE_UNIT_TEST_FONTS",
        "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
    ),
    "/Carlito-Regular.ttf"
));

/// The properties of a run in Calibri (drawn by Carlito on the default target).
const CARLITO_RUN: &str =
    r#"<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/></w:rPr>"#;

/// A page of 200 by 300 points with margins of half an inch.
const PAGE: &str = r#"<w:pgSz w:w="4000" w:h="6000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/>"#;

/// A paragraph of one Carlito run of `text`.
fn para(text: &str) -> String {
    format!(r#"<w:p><w:r>{CARLITO_RUN}<w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// The body `body` with a last section of [`PAGE`] and `section`.
fn body(body: &str, section: &str) -> String {
    format!("{body}<w:sectPr>{section}{PAGE}</w:sectPr>")
}

/// The document `docx` laid out in Carlito.
fn laid_out(docx: &[u8]) -> Document {
    let mut renderer = Renderer::default();
    renderer.add_font(CARLITO).unwrap();
    renderer
        .open_docx(docx, &options_from_json(None).unwrap())
        .unwrap()
}

/// A viewer of `document` with the text map of each page and the story text of each story on
/// them, as a shell gives them.
fn viewer_of(document: &Document) -> Viewer {
    let mut viewer = Viewer::new(document.page_points(), document.outline());
    viewer.resize(800.0, 600.0, 1.0);
    let mut stories: Vec<TextStory> = Vec::new();
    for page in 0..document.page_count() {
        let lines = document.text_map(page).unwrap();
        for line in &lines {
            if !stories.contains(&line.story) {
                stories.push(line.story);
            }
        }
        viewer.set_page_text(page as usize, &lines);
    }
    for story in stories {
        viewer.set_story_text(story, document.story_text(story));
    }
    viewer
}

/// The middle of the box of `line`, in points, a step `right` from its left edge.
fn in_line(line: &TextLine, right: f64) -> (f64, f64) {
    let left = line.clusters.first().unwrap().left.points_f64();
    (
        left + right,
        line.top.points_f64() + line.height.points_f64() / 2.0,
    )
}

/// Presses at the point of `page` at `at`, drags to `to` and releases.
fn drag(viewer: &mut Viewer, page: usize, at: (f64, f64), to: (f64, f64)) {
    let press = over(viewer, page, at);
    viewer.pointer(PointerEvent::Down(Down {
        at: press,
        primary: true,
        pointer: PointerKind::Mouse,
        shift: false,
        command: false,
        time: 0.0,
        hit: HitKind::Page,
    }));
    let end = over(viewer, page, to);
    viewer.pointer(PointerEvent::Move {
        at: end,
        time: 16.0,
    });
    viewer.pointer(PointerEvent::Up {
        at: end,
        time: 32.0,
    });
}

const LONG: &str = "Pages stay pixels, and the engine says where each piece of text lies on them.";

#[test]
fn copies_wrapped_lines_without_a_break_at_each_wrap() {
    let document = laid_out(&docx(&body(&para(LONG), "")).zip().unwrap());
    let lines = document.text_map(0).unwrap();
    assert!(lines.len() >= 3, "{lines:?}");
    let mut viewer = viewer_of(&document);
    viewer.select_all();
    assert_eq!(viewer.selected_text(), LONG);
    // One box for each line.
    assert_eq!(viewer.frame().selection.len(), lines.len());
    // A drag from the first line to the start of the second copies the first line's text.
    let (first, second) = (&lines[0], &lines[1]);
    drag(&mut viewer, 0, in_line(first, -5.0), in_line(second, -5.0));
    assert_eq!(viewer.selected_text(), &LONG[..second.start as usize]);
}

/// The viewer's search, the search of the WebAssembly interface and the engine's search find the
/// same matches: with full case folding, and across the wrap of a paragraph.
#[test]
fn finds_what_the_engine_finds_with_full_case_folding_and_across_a_wrap() {
    let text = body(&format!("{}{}", para(LONG), para("Über über")), "");
    let document = laid_out(&docx(&text).zip().unwrap());
    let lines = document.text_map(0).unwrap();
    assert!(lines.len() >= 3 && lines[1].paragraph == 0, "{lines:?}");
    let wrap = lines[1].start as usize;
    let mut viewer = viewer_of(&document);
    for query in ["über", &LONG[wrap - 6..wrap + 5]] {
        let found = document.search(query, crate::SearchOptions::default());
        assert_eq!(viewer.find(query), found.len(), "{query:?}");
        assert!(!found.is_empty(), "{query:?}");
    }
    assert_eq!(viewer.find("ÜBER"), 2);
}

#[test]
fn hits_the_line_of_the_column_under_the_point() {
    let column_break =
        format!(r#"<w:p><w:r>{CARLITO_RUN}<w:br w:type="column"/><w:t>Right</w:t></w:r></w:p>"#);
    let text = body(
        &format!("{}{column_break}", para("Left")),
        r#"<w:cols w:num="2" w:space="360"/>"#,
    );
    let document = laid_out(&docx(&text).zip().unwrap());
    let lines = document.text_map(0).unwrap();
    let right = lines
        .iter()
        .find(|line| line.clusters[0].left.points_f64() > 100.0)
        .unwrap();
    let mut viewer = viewer_of(&document);
    drag(&mut viewer, 0, in_line(right, -1.0), in_line(right, 200.0));
    assert_eq!(viewer.selected_text(), "Right");
}

#[test]
fn copies_the_cells_of_a_row_with_tabs_and_the_rows_with_line_breaks() {
    let cell = |text: &str| format!("<w:tc>{}</w:tc>", para(text));
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let table = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1200"/><w:gridCol w:w="1200"/></w:tblGrid>{}{}</w:tbl>{}"#,
        row("a", "b"),
        row("c", "d"),
        para("after")
    );
    let document = laid_out(&docx(&body(&table, "")).zip().unwrap());
    let mut viewer = viewer_of(&document);
    viewer.select_all();
    assert_eq!(viewer.selected_text(), "a\tb\nc\td\nafter");
}

/// One page with "Head" in its header, `note` in a footnote of "Body", and the body text.
fn with_header_and_footnote() -> Document {
    let reference = format!(r#"<w:r>{CARLITO_RUN}<w:footnoteReference w:id="1"/></w:r>"#);
    let body_text = format!("<w:p><w:r>{CARLITO_RUN}<w:t>Body</w:t></w:r>{reference}</w:p>");
    let section = r#"<w:headerReference w:type="default" r:id="h1"/>"#;
    let notes = format!(
        r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r>{CARLITO_RUN}<w:t xml:space="preserve">Note</w:t></w:r></w:p></w:footnote>"#
    );
    let package = docx(&body(&body_text, section))
        .word_part("h1", "header", "header1.xml", "hdr", &para("Head"))
        .word_part("n1", "footnotes", "footnotes.xml", "footnotes", &notes);
    laid_out(&package.zip().unwrap())
}

#[test]
fn keeps_a_drag_from_the_body_out_of_the_header_and_reads_the_footnote_as_its_story() {
    let document = with_header_and_footnote();
    let lines = document.text_map(0).unwrap();
    let of = |story: TextStory| lines.iter().find(|line| line.story == story).unwrap();
    let (head, body, note) = (
        of(TextStory::Header { page: 0 }),
        of(TextStory::Body),
        of(TextStory::Footnotes),
    );
    let mut viewer = viewer_of(&document);
    drag(&mut viewer, 0, in_line(body, 200.0), in_line(head, 1.0));
    let (anchor, focus) = viewer.selection().unwrap();
    assert_eq!(
        (anchor.story, focus.story),
        (TextStory::Body, TextStory::Body)
    );
    assert_eq!(viewer.selected_text(), "Body1");
    // A press in the footnote makes Ctrl+A select the footnotes.
    drag(&mut viewer, 0, in_line(note, 1.0), in_line(note, 1.0));
    viewer.select_all();
    assert!(
        viewer.selected_text().ends_with("Note"),
        "{}",
        viewer.selected_text()
    );
    assert_eq!(viewer.find("note"), 1);
}

#[test]
fn divides_a_ligature_of_the_layout_between_its_letters() {
    let w14 = "http://schemas.microsoft.com/office/word/2010/wordml";
    let run = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w14:ligatures xmlns:w14="{w14}" w14:val="standard"/></w:rPr><w:t>office</w:t></w:r></w:p>"#
    );
    let settings = r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;
    let package =
        docx(&body(&run, "")).word_part("s1", "settings", "settings.xml", "settings", settings);
    let document = laid_out(&package.zip().unwrap());
    let line = document.text_map(0).unwrap().remove(0);
    let ligature = line
        .clusters
        .iter()
        .find(|cluster| cluster.end - cluster.start == 3)
        .unwrap();
    let (left, right) = (ligature.left.points_f64(), ligature.right.points_f64());
    let mut viewer = viewer_of(&document);
    // From the start of "ffi" to two thirds of its width: "ff".
    let height = in_line(&line, 0.0).1;
    drag(
        &mut viewer,
        0,
        (left + 0.1, height),
        (left + (right - left) * 2.0 / 3.0, height),
    );
    assert_eq!(viewer.selected_text(), "ff");
}

#[test]
fn selects_a_mixed_line_by_the_visual_places_of_its_clusters() {
    let document = laid_out(
        &docx(&body(&para("abc \u{5D0}\u{5D1}\u{5D2}"), ""))
            .zip()
            .unwrap(),
    );
    let line = document.text_map(0).unwrap().remove(0);
    let alef = line
        .clusters
        .iter()
        .find(|cluster| cluster.start == 4)
        .unwrap();
    let gimel = line
        .clusters
        .iter()
        .find(|cluster| cluster.start == 8)
        .unwrap();
    assert!(alef.left > gimel.left, "{line:?}");
    let mut viewer = viewer_of(&document);
    let height = in_line(&line, 0.0).1;
    // From the right edge of alef, where the Hebrew word starts, to the left edge of gimel.
    drag(
        &mut viewer,
        0,
        (alef.right.points_f64() - 0.1, height),
        (gimel.left.points_f64() + 0.1, height),
    );
    assert_eq!(viewer.selected_text(), "\u{5D0}\u{5D1}\u{5D2}");
}

#[test]
fn reads_a_page_with_its_headings_at_their_outline_levels() {
    let heading = format!(
        r#"<w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r>{CARLITO_RUN}<w:t>Part one</w:t></w:r></w:p>"#
    );
    let text = body(&format!("{heading}{}", para(LONG)), "");
    let viewer = viewer_of(&laid_out(&docx(&text).zip().unwrap()));
    let read: Vec<(String, Option<u8>)> = viewer
        .reading_text(0)
        .into_iter()
        .map(|paragraph| (paragraph.text, paragraph.outline_level))
        .collect();
    assert_eq!(
        read,
        [("Part one".to_owned(), Some(1)), (LONG.to_owned(), None)]
    );
}

/// A paragraph of one Carlito run of `text` with the outline level 0 and the properties
/// `properties`.
fn heading(text: &str, properties: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{properties}<w:outlineLvl w:val="0"/></w:pPr><w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// Three headings on the first page, a heading at the top of the second and one at its foot,
/// each with filler text after it, and a viewer of them in a viewport lower than a page, so that
/// only the last heading lies past the end of the scroll.
fn headings() -> (Document, Viewer) {
    let filler = para("Some text.").repeat(2);
    let text = [
        heading("One", ""),
        filler.clone(),
        heading("Two", ""),
        filler.clone(),
        heading("Three", ""),
        heading("Four", "<w:pageBreakBefore/>"),
        filler.repeat(2),
        heading("Five", ""),
    ]
    .concat();
    let document = laid_out(&docx(&body(&text, "")).zip().unwrap());
    let mut viewer = viewer_of(&document);
    viewer.resize(800.0, 300.0, 1.0);
    (document, viewer)
}

/// How far below the viewport's top the first line of the outline's heading `index` stands, in
/// CSS pixels.
fn shown_at(document: &Document, viewer: &mut Viewer, index: usize) -> f64 {
    let entry = &document.outline()[index];
    let paragraph = (document.story_text(TextStory::Body).iter())
        .position(|paragraph| paragraph.head.address.as_ref() == Some(&entry.address))
        .unwrap();
    let lines = document
        .text_map(u32::try_from(entry.page).unwrap())
        .unwrap();
    let line = lines
        .iter()
        .find(|line| line.paragraph == paragraph)
        .unwrap();
    let frame = viewer.frame();
    let page = entry.page;
    let place = frame
        .pages
        .iter()
        .find(|shown| shown.index == page)
        .unwrap()
        .place;
    place.top + line.top.points_f64() * frame.zoom * PIXELS_PER_POINT - frame.scroll.1
}

#[test]
fn goes_to_the_line_of_each_heading_and_names_it_at_once() {
    let (document, mut viewer) = headings();
    let pages: Vec<(String, usize)> = (document.outline().into_iter())
        .map(|entry| (entry.text, entry.page))
        .collect();
    let expected = [
        ("One", 0),
        ("Two", 0),
        ("Three", 0),
        ("Four", 1),
        ("Five", 1),
    ];
    assert_eq!(pages, expected.map(|(text, page)| (text.to_owned(), page)));
    // Also one of several headings on a page, and one on the page already shown.
    for index in [1, 0, 2, 3] {
        viewer.go_to_heading(index);
        assert!(
            (shown_at(&document, &mut viewer, index) - GAP).abs() < 1e-9,
            "{index}"
        );
        assert_eq!(viewer.frame().current_heading, Some(index));
    }
}

#[test]
fn names_the_heading_whose_line_starts_at_the_top_after_a_scroll() {
    let (_, mut viewer) = headings();
    viewer.go_to_heading(1);
    let scroll = viewer.frame().scroll;
    viewer.scroll_to(scroll.0, scroll.1 + 2.0);
    assert_eq!(viewer.frame().current_heading, Some(1));
    viewer.scroll_to(scroll.0, scroll.1 - 20.0);
    assert_eq!(viewer.frame().current_heading, Some(0));
    viewer.scroll_to(scroll.0, 0.0);
    assert_eq!(viewer.frame().current_heading, None);
}

#[test]
fn keeps_a_heading_past_the_end_of_the_scroll_named_until_the_reader_scrolls() {
    let (document, mut viewer) = headings();
    viewer.go_to_heading(4);
    assert!(shown_at(&document, &mut viewer, 4) > GAP + 1.0);
    assert_eq!(viewer.frame().current_heading, Some(4));
    let scroll = viewer.frame().scroll;
    viewer.scroll_to(scroll.0, scroll.1 - 5.0);
    assert_eq!(viewer.frame().current_heading, Some(3));
}

/// The runs of a field of the code `code` whose shown result is the runs `result`.
fn field(code: &str, result: &str) -> String {
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    format!(
        r#"{}<w:r><w:instrText xml:space="preserve">{code}</w:instrText></w:r>{}{result}{}"#,
        mark("begin"),
        mark("separate"),
        mark("end"),
    )
}

/// An entry of a table of contents on the first page, a link whose page number is a link of
/// its own, and the heading that both go to, on the second page, with a viewer of them in a
/// viewport lower than a page.
fn linked_entry() -> (Document, Viewer) {
    let run = |content: &str| format!("<w:r>{CARLITO_RUN}{content}</w:r>");
    let page = field(r" PAGEREF _Toc1 \h ", &run("<w:t>2</w:t>"));
    let entry = field(
        r#" HYPERLINK \l "_Toc1" \o "To the heading" "#,
        &format!("{}{}{page}", run("<w:t>Entry</w:t>"), run("<w:tab/>")),
    );
    let heading = format!(
        r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr>{}<w:bookmarkStart w:id="1" w:name="_Toc1"/>{}<w:bookmarkEnd w:id="1"/></w:p>"#,
        run(r#"<w:t xml:space="preserve">The </w:t>"#),
        run("<w:t>heading</w:t>"),
    );
    let text = [format!("<w:p>{entry}</w:p>"), heading, para(LONG)].concat();
    let document = laid_out(&docx(&body(&text, "")).zip().unwrap());
    let mut viewer = viewer_of(&document);
    viewer.resize(800.0, 300.0, 1.0);
    (document, viewer)
}

#[test]
fn gives_the_innermost_link_under_a_point() {
    let (document, mut viewer) = linked_entry();
    let lines = document.text_map(0).unwrap();
    let entry_line = &lines[0];
    let mut link_at = |point| {
        let at = over(&mut viewer, 0, point);
        (viewer.link_at(at)).map(|link| (link.target.clone(), link.tooltip.clone()))
    };
    let heading = LinkTarget::Bookmark("_Toc1".to_owned());
    let outer = link_at(in_line(entry_line, 3.0));
    assert_eq!(
        outer,
        Some((heading.clone(), Some("To the heading".to_owned())))
    );
    let right = entry_line.clusters.last().unwrap().right.points_f64();
    let number = (right - 1.0, in_line(entry_line, 0.0).1);
    assert_eq!(link_at(number), Some((heading, None)));
    // Below the entry's line, no link.
    assert_eq!(link_at((number.0, number.1 + 40.0)), None);
}

#[test]
fn lists_the_links_of_a_page_with_their_text_and_boxes_an_outer_link_first() {
    let (document, viewer) = linked_entry();
    let text_map = document.text_map(0).unwrap();
    let clusters = &text_map[0].clusters;
    let links = viewer.page_links(0);
    let listed: Vec<(&str, Option<&str>, usize)> = (links.iter())
        .map(|shown| {
            let tooltip = shown.link.tooltip.as_deref();
            (shown.text.as_str(), tooltip, shown.boxes.len())
        })
        .collect();
    assert_eq!(
        listed,
        [("Entry\t2", Some("To the heading"), 1), ("2", None, 1)]
    );
    let (entry, number) = (links[0].boxes[0], links[1].boxes[0]);
    let left = clusters.first().unwrap().left.points_f64();
    let right = clusters.last().unwrap().right.points_f64();
    assert!((entry.left - left).abs() < 1e-9);
    assert!((entry.left + entry.width - right).abs() < 1e-9);
    assert!(number.left > entry.left + entry.width / 2.0);
    assert!((number.left + number.width - right).abs() < 1e-9);
    assert_eq!(
        (entry.page, entry.top, entry.height),
        (number.page, number.top, number.height)
    );
    // The page of the heading shows no link.
    assert_eq!(viewer.page_links(1), []);
}

#[test]
fn goes_to_the_line_of_a_bookmark_on_a_later_page() {
    let (document, mut viewer) = linked_entry();
    let (place, address) = viewer.bookmark("_Toc1").unwrap();
    assert_eq!(place.at.offset, 4);
    assert_eq!(document.paragraph_page(address.unwrap()), Some(1));
    assert!(viewer.has_paragraph(1, place) && !viewer.has_paragraph(0, place));
    assert!(!viewer.go_to_text(0, place));
    assert!(viewer.go_to_text(1, place));
    let line = (document.text_map(1).unwrap().into_iter())
        .find(|line| line.paragraph == place.at.paragraph)
        .unwrap();
    let frame = viewer.frame();
    let shown = frame.pages.iter().find(|shown| shown.index == 1).unwrap();
    let top = shown.place.top + line.top.points_f64() * frame.zoom * PIXELS_PER_POINT;
    assert!((top - frame.scroll.1 - GAP).abs() < 1e-9);
    assert_eq!(viewer.bookmark("Nowhere"), None);
}
