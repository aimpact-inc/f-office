//! The change projection: the edits of the document's source, laid out again from the blocks
//! that they change, against a layout of the edited source from scratch.

use f_office_xml::{NodeKey, XmlPart};

use super::*;
use crate::ns::W;
use crate::revisions::MarkupMode;
use crate::text_blocks::Address;
use crate::text_map::TextStory;
use crate::text_source::Affinity;
use crate::transaction::{
    Edit, EditPosition, EditRange, HistoryMode, NewTable, PageOrientation, RunProperty,
    SectionProperty,
};

/// A paragraph of the test documents, of `words` words.
fn paragraph(index: usize, words: usize) -> String {
    let text: Vec<&str> = (0..words)
        .map(|word| {
            [
                "The", "quick", "brown", "fox", "jumps", "over", "lazy", "dogs",
            ][word % 8]
        })
        .collect();
    format!(
        "<w:p><w:r><w:t xml:space=\"preserve\">{index:03} {}</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r></w:p>",
        text.join(" ")
    )
}

/// A body of `count` paragraphs of different lengths.
fn paragraphs_body(count: usize) -> String {
    (0..count)
        .map(|index| paragraph(index, 6 + index % 23))
        .collect()
}

/// A table of two rows of two cells.
const TABLE: &str = "<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr>\
    <w:tblGrid><w:gridCol w:w=\"4000\"/><w:gridCol w:w=\"4000\"/></w:tblGrid>\
    <w:tr><w:tc><w:p><w:r><w:t>first cell</w:t></w:r></w:p></w:tc>\
    <w:tc><w:p><w:r><w:t>second cell</w:t></w:r></w:p><w:p><w:r><w:t>more</w:t></w:r></w:p></w:tc></w:tr>\
    <w:tr><w:tc><w:p><w:r><w:t>third cell</w:t></w:r></w:p></w:tc>\
    <w:tc><w:p><w:r><w:t>fourth cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";

/// A paragraph that ends a section of the kind `kind`.
fn section_end(kind: &str) -> String {
    format!(
        "<w:p><w:pPr><w:sectPr><w:type w:val=\"{kind}\"/><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
         </w:sectPr></w:pPr><w:r><w:t>Section end</w:t></w:r></w:p>"
    )
}

/// A body that the reader reads one child at a time: paragraphs, a bookmark at the body's
/// level, a table and two section ends.
fn streamed_body() -> String {
    format!(
        "{}<w:bookmarkStart w:id=\"0\" w:name=\"mark\"/>{}<w:bookmarkEnd w:id=\"0\"/>{TABLE}{}{}{}{}<w:p/>{}",
        paragraphs_body(12),
        paragraph(12, 9),
        paragraphs_body(10),
        section_end("continuous"),
        paragraphs_body(14),
        section_end("nextPage"),
        paragraphs_body(8),
    )
}

/// A body that the reader reads as a tree: a field and a content control among paragraphs.
fn tree_body() -> String {
    format!(
        "{}<w:p><w:r><w:t xml:space=\"preserve\">Page </w:t></w:r><w:fldSimple w:instr=\" PAGE \"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>\
         {}<w:sdt><w:sdtPr><w:id w:val=\"7\"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>{TABLE}{}",
        paragraphs_body(10),
        paragraphs_body(12),
        paragraphs_body(3),
        paragraphs_body(12),
    )
}

/// The engine of the document of `body`, with its fonts.
fn open(body: &str) -> (EditableLayoutEngine, FontDb, ArtPictures) {
    open_in(body, MarkupMode::NoMarkup)
}

/// The engine of the document of `body` shown in the markup mode `mode`, with its fonts.
fn open_in(body: &str, mode: MarkupMode) -> (EditableLayoutEngine, FontDb, ArtPictures) {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let bytes = docx_of_body(body);
    let options = Options {
        markup_mode: mode,
        ..Options::default()
    };
    let engine = EditableLayoutEngine::open_bytes(&bytes, options, (&fonts, &art), None).unwrap();
    (engine, fonts, art)
}

/// Checks that the engine's pages are those of a layout from scratch of its source's current
/// version.
fn check_fresh(engine: &mut EditableLayoutEngine, fonts: (&FontDb, &ArtPictures)) {
    check_fresh_in(engine, fonts, MarkupMode::NoMarkup);
}

/// [`check_fresh`] for an engine that shows its document in the markup mode `mode`.
fn check_fresh_in(
    engine: &mut EditableLayoutEngine,
    (fonts, art): (&FontDb, &ArtPictures),
    mode: MarkupMode,
) {
    check_fresh_styled(engine, (fonts, art), (mode, ""));
}

/// [`check_fresh_in`] for a document whose styles part holds the styles `styles` beside those
/// of the blank document.
fn check_fresh_styled(
    engine: &mut EditableLayoutEngine,
    (fonts, art): (&FontDb, &ArtPictures),
    (mode, styles): (MarkupMode, &str),
) {
    let main = engine.source().main().to_bytes();
    let bytes = docx_of_main(String::from_utf8(main).unwrap(), styles);
    check_fresh_package(engine, (fonts, art), (mode, &bytes));
}

/// [`check_fresh`] with every part that the source's edits changed: the package that the source
/// writes from `original`, the package that the engine opened.
fn check_fresh_written(
    engine: &mut EditableLayoutEngine,
    fonts: (&FontDb, &ArtPictures),
    original: &[u8],
) {
    let bytes = engine
        .source()
        .write_package(original, &Limits::default())
        .unwrap();
    check_fresh_package(engine, fonts, (MarkupMode::NoMarkup, &bytes));
}

/// Checks that the engine's pages and blocks are those of a layout and a reading from scratch of
/// the package `bytes`, shown in the markup mode `mode`.
fn check_fresh_package(
    engine: &mut EditableLayoutEngine,
    (fonts, art): (&FontDb, &ArtPictures),
    (mode, bytes): (MarkupMode, &[u8]),
) {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let options = Options {
        markup_mode: mode,
        ..Options::default()
    };
    let fresh = crate::layout_lines(&package, (fonts, art), &options)
        .unwrap()
        .value;
    super::tail::assert_checkpoints_in_order(engine);
    engine.assert_windows_fresh();
    assert_eq!(engine.pages().len(), fresh.list.pages().len());
    assert_first_pages_match(engine, &fresh, engine.pages().len());
    let opened = EditableLayoutEngine::open_bytes(bytes, options, (fonts, art), None).unwrap();
    let mut blocks = engine.parsed.body.blocks.clone();
    let fresh_paragraphs = crate::body::all_paragraphs(&opened.parsed.body.blocks);
    for (paragraph, fresh) in crate::body::paragraphs_mut(&mut blocks)
        .into_iter()
        .zip(fresh_paragraphs)
    {
        paragraph.id = fresh.id;
    }
    assert!(
        blocks == opened.parsed.body.blocks,
        "the blocks differ from a reading from scratch"
    );
}

/// The paragraphs of the body of `part`, those in table cells and content controls among them,
/// in order.
fn paragraphs(part: &XmlPart) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack = vec![part.root_element().unwrap()];
    while let Some(at) = stack.pop() {
        if part.is(at, W, "p") {
            found.push(at);
            continue;
        }
        let mut children: Vec<NodeKey> = part.children(at).collect();
        children.reverse();
        stack.extend(children);
    }
    found
}

/// The paragraph `index` of the body, and its text.
fn paragraph_of(engine: &mut EditableLayoutEngine, index: usize) -> (NodeKey, String) {
    let source = engine.source();
    let key = paragraphs(source.main())[index];
    let text = source.text(key).unwrap().text().to_owned();
    (key, text)
}

/// What a refused projection must leave as it was: the source's main part, version, revision
/// and history, and the engine's blocks and pages.
fn kept_state(engine: &EditableLayoutEngine) -> impl PartialEq + std::fmt::Debug + use<> {
    let source = engine.source();
    (
        source.main().to_bytes(),
        (source.version(), source.revision()),
        (source.can_undo(), source.can_redo()),
        engine.parsed.body.blocks.clone(),
        engine.pages().to_vec(),
    )
}

/// The place `offset` of the paragraph `key`.
const fn at(key: NodeKey, offset: usize) -> EditPosition {
    EditPosition::new(key, offset, Affinity::After)
}

/// Runs `edits` as one transaction.
fn edit(
    engine: &mut EditableLayoutEngine,
    edits: &[Edit],
    fonts: (&FontDb, &ArtPictures),
) -> IncrementalEditUpdate {
    engine
        .edit(edits, (None, HistoryMode::New), fonts)
        .unwrap()
        .1
}

/// Typing in a paragraph reads that paragraph again and lays it out in place on its page.
#[test]
fn typing_lays_out_the_paragraph_in_place() {
    let (mut engine, fonts, art) = open(&paragraphs_body(80));
    assert!(engine.pages().len() >= 2, "expected several pages");
    let (key, _) = paragraph_of(&mut engine, 25);
    let range = EditRange::caret(at(key, 0));
    let typed = Edit::ReplaceText {
        range,
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert!(
        update.fast_path,
        "a typed letter keeps the paragraph's height"
    );
    assert_eq!(update.laid_out_blocks, 25..26);
    check_fresh(&mut engine, (&fonts, &art));
}

/// A letter typed in a paragraph after empty paragraphs, in a body that the reader reads as a
/// tree, lays out that paragraph in place: no reading window starts at an empty paragraph, so
/// the window of the edit takes the empty paragraphs again, and the splice leaves them out as
/// they did not change.
#[test]
fn typing_after_empty_paragraphs_of_a_tree_lays_out_the_paragraph_in_place() {
    let body = format!(
        "{}<w:p/><w:p/>{}{}",
        tree_body(),
        paragraph(90, 12),
        paragraphs_body(10)
    );
    let (mut engine, fonts, art) = open(&body);
    let index = paragraphs(engine.source().main()).len() - 11;
    let (key, _) = paragraph_of(&mut engine, index);
    let block = engine.body_block_of(key).unwrap();
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 4)),
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert!(update.fast_path, "{update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    check_fresh(&mut engine, (&fonts, &art));
}

/// On a page that holds a table, the paragraphs after the table keep the places of their items
/// among the page's items, where the cells' items went into groups under their clips: a word
/// made bold, which changes the count of its paragraph's items, and a letter typed in the next
/// paragraph each lay out their paragraph alone in place.
#[test]
fn the_paragraphs_after_a_table_of_their_page_lay_out_in_place() {
    let body = format!("{}{TABLE}{}", paragraphs_body(4), paragraphs_body(60));
    let (mut engine, fonts, art) = open(&body);
    // The four paragraphs before the table and the five of its cells come first.
    let (key, _) = paragraph_of(&mut engine, 9);
    let block = engine.body_block_of(key).unwrap();
    let bold = Edit::SetRunProperties {
        range: EditRange::new(at(key, 4), at(key, 9)),
        properties: vec![RunProperty::Bold(Some(true))],
    };
    let update = edit(&mut engine, &[bold], (&fonts, &art));
    assert!(update.fast_path, "a word made bold: {update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    check_fresh(&mut engine, (&fonts, &art));
    let (key, _) = paragraph_of(&mut engine, 10);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert!(update.fast_path, "a typed letter: {update:?}");
    assert_eq!(update.laid_out_blocks, block + 1..block + 2);
    check_fresh(&mut engine, (&fonts, &art));
}

/// [`TABLE`] with a fixed layout and width, whose columns do not fit their text.
fn fixed_table() -> String {
    TABLE.replace(
        "<w:tblW w:w=\"0\" w:type=\"auto\"/>",
        "<w:tblW w:w=\"8000\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/>",
    )
}

/// A letter typed at the start of the paragraph `key`.
fn typed_at_start(key: NodeKey) -> Edit {
    Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    }
}

/// The first word of the paragraph `key`, of `letters` letters, made bold.
fn first_word_bold(key: NodeKey, letters: usize) -> Edit {
    Edit::SetRunProperties {
        range: EditRange::new(at(key, 0), at(key, letters)),
        properties: vec![RunProperty::Bold(Some(true))],
    }
}

/// An edit of the text of one cell of a table that keeps the height of the cell's row lays out
/// that cell alone in place: a letter typed in a cell of the second row, the first word of a
/// cell of the first row made bold, and a letter taken out of the last cell, after a word made
/// bold in a paragraph before the table on the same page added items before the cells' items.
#[test]
fn typing_bold_and_backspace_in_a_table_cell_lay_out_the_cell_in_place() {
    let body = format!(
        "{}{}{}",
        paragraphs_body(4),
        fixed_table(),
        paragraphs_body(60)
    );
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    // The four paragraphs before the table come first, then the five of its cells.
    let (third, _) = paragraph_of(&mut engine, 7);
    let block = engine.body_block_of(third).unwrap();
    let update = edit(&mut engine, &[typed_at_start(third)], fonts);
    assert!(update.fast_path, "a letter typed in a cell: {update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    assert_eq!(update.fast_path_bailout, None);
    check_fresh(&mut engine, fonts);
    let (first, _) = paragraph_of(&mut engine, 4);
    let update = edit(&mut engine, &[first_word_bold(first, 5)], fonts);
    assert!(update.fast_path, "a word of a cell made bold: {update:?}");
    check_fresh(&mut engine, fonts);
    let (before, _) = paragraph_of(&mut engine, 2);
    let update = edit(&mut engine, &[first_word_bold(before, 3)], fonts);
    assert!(
        update.fast_path,
        "a word before the table made bold: {update:?}"
    );
    check_fresh(&mut engine, fonts);
    let (fourth, _) = paragraph_of(&mut engine, 8);
    let backspace = Edit::ReplaceText {
        range: EditRange::new(at(fourth, 1), at(fourth, 2)),
        text: String::new(),
    };
    let update = edit(&mut engine, &[backspace], fonts);
    assert!(update.fast_path, "a letter taken out of a cell: {update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    check_fresh(&mut engine, fonts);
}

/// A letter typed in a cell of a table with cell spacing, zero spacing too, whose cells have no
/// text clip and whose items join the page one by one, lays out that cell alone in place.
#[test]
fn typing_in_a_cell_of_a_table_with_cell_spacing_lays_out_the_cell_in_place() {
    for spacing in ["0", "40"] {
        let table = fixed_table().replace(
            "<w:tblLayout w:type=\"fixed\"/>",
            &format!(
                "<w:tblLayout w:type=\"fixed\"/>\
                 <w:tblCellSpacing w:w=\"{spacing}\" w:type=\"dxa\"/>"
            ),
        );
        let body = format!("{}{table}{}", paragraphs_body(4), paragraphs_body(60));
        let (mut engine, fonts, art) = open(&body);
        let fonts = (&fonts, &art);
        let (third, _) = paragraph_of(&mut engine, 7);
        let block = engine.body_block_of(third).unwrap();
        let update = edit(&mut engine, &[typed_at_start(third)], fonts);
        assert!(update.fast_path, "spacing {spacing}: {update:?}");
        assert_eq!(update.laid_out_blocks, block..block + 1);
        check_fresh(&mut engine, fonts);
    }
}

/// A letter typed in a cell of the second row of a table with dashed lines, whose first row's
/// lines come before the cell's items as groups of dashes, lays out that cell alone in place.
#[test]
fn typing_in_a_cell_below_dashed_table_lines_lays_out_the_cell_in_place() {
    let dashed = |side: &str| {
        format!("<w:{side} w:val=\"dashed\" w:sz=\"4\" w:space=\"0\" w:color=\"000000\"/>")
    };
    let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .map(|side| dashed(side))
        .collect();
    let table = fixed_table().replace(
        "<w:tblLayout w:type=\"fixed\"/>",
        &format!("<w:tblLayout w:type=\"fixed\"/><w:tblBorders>{borders}</w:tblBorders>"),
    );
    let body = format!("{}{table}{}", paragraphs_body(4), paragraphs_body(60));
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    let (fourth, _) = paragraph_of(&mut engine, 8);
    let block = engine.body_block_of(fourth).unwrap();
    let update = edit(&mut engine, &[typed_at_start(fourth)], fonts);
    assert!(update.fast_path, "{update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    check_fresh(&mut engine, fonts);
}

/// An edit of the text of a cell that changes what the cell gives the table does not lay out
/// the cell alone: words typed into a cell of a table of fixed columns until its row grows, and
/// a letter typed into a cell of a table whose columns fit their text, which widens its column.
#[test]
fn a_cell_that_grows_its_row_or_widens_its_column_lays_out_the_rows_again() {
    let body = format!(
        "{}{}{}",
        paragraphs_body(4),
        fixed_table(),
        paragraphs_body(60)
    );
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    let (third, _) = paragraph_of(&mut engine, 7);
    let words = Edit::ReplaceText {
        range: EditRange::caret(at(third, 0)),
        text: "more words ".repeat(12),
    };
    let update = edit(&mut engine, &[words], fonts);
    assert!(!update.fast_path, "{update:?}");
    assert_eq!(
        update.fast_path_bailout,
        Some(FastPathBailout::HeightChanged)
    );
    check_fresh(&mut engine, fonts);
    let body = format!("{}{TABLE}{}", paragraphs_body(4), paragraphs_body(60));
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    let (third, _) = paragraph_of(&mut engine, 7);
    let update = edit(&mut engine, &[typed_at_start(third)], fonts);
    assert!(!update.fast_path, "{update:?}");
    assert_eq!(
        update.fast_path_bailout,
        Some(FastPathBailout::TableGridChanged)
    );
    check_fresh(&mut engine, fonts);
}

/// A paragraph of a section that starts on the page after the start of another section, with
/// a wider left margin, does not lay out alone with the margins of the section in which its
/// page starts: a typed letter there lays out the page again, as a layout from scratch does.
#[test]
fn a_paragraph_of_a_section_that_starts_on_its_page_keeps_its_margins() {
    let second_section_end = "<w:p><w:pPr><w:sectPr><w:type w:val=\"continuous\"/>\
        <w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" \
        w:bottom=\"1440\" w:left=\"2880\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
        </w:sectPr></w:pPr><w:r><w:t>Section end</w:t></w:r></w:p>";
    let body = format!(
        "{}{}{}{second_section_end}{}",
        paragraphs_body(4),
        section_end("nextPage"),
        paragraphs_body(8),
        paragraphs_body(30),
    );
    let (mut engine, fonts, art) = open(&body);
    // The second section's third paragraph, after the four of the first and its end.
    let (key, _) = paragraph_of(&mut engine, 7);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert_eq!(
        update.fast_path_bailout,
        Some(FastPathBailout::SectionChanged),
        "a typed letter: {update:?}"
    );
    check_fresh(&mut engine, (&fonts, &art));
}

/// A paragraph of a section that numbers every fifth line lays out alone with the count of the
/// lines before it: a typed letter in a paragraph in the middle of a page keeps its numbers on
/// the lines that a layout from scratch numbers.
#[test]
fn a_paragraph_alone_keeps_the_count_of_the_numbered_lines_before_it() {
    let numbered_section_end = "<w:p><w:pPr><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
        <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" \
        w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
        <w:lnNumType w:countBy=\"5\" w:restart=\"continuous\"/></w:sectPr></w:pPr>\
        <w:r><w:t>Section end</w:t></w:r></w:p>";
    let body = format!("{}{numbered_section_end}", paragraphs_body(40));
    let (mut engine, fonts, art) = open(&body);
    let (key, _) = paragraph_of(&mut engine, 9);
    let block = engine.body_block_of(key).unwrap();
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert!(update.fast_path, "a typed letter: {update:?}");
    assert_eq!(update.laid_out_blocks, block..block + 1);
    check_fresh(&mut engine, (&fonts, &art));
}

/// A body of `count` paragraphs of different lengths whose paragraph 25 holds a highlighted
/// word and a hyperlink to a bookmark.
fn marked_words_body(count: usize) -> String {
    (0..count)
        .map(|index| {
            if index == 25 {
                "<w:p><w:r><w:t xml:space=\"preserve\">The quick </w:t></w:r>\
                 <w:r><w:rPr><w:highlight w:val=\"yellow\"/></w:rPr><w:t>brown</w:t></w:r>\
                 <w:r><w:t xml:space=\"preserve\"> fox jumps over the </w:t></w:r>\
                 <w:hyperlink w:anchor=\"target\"><w:r><w:t>lazy</w:t></w:r></w:hyperlink>\
                 <w:r><w:t xml:space=\"preserve\"> dogs</w:t></w:r></w:p>"
                    .to_owned()
            } else {
                paragraph(index, 6 + index % 23)
            }
        })
        .collect()
}

/// A highlight of a word keeps the lines of its paragraph, which the layout lays out alone in
/// place with the fills of the highlight before the text of their line.
#[test]
fn a_highlight_of_a_word_lays_out_its_paragraph_in_place() {
    let (mut engine, fonts, art) = open(&paragraphs_body(80));
    let (key, _) = paragraph_of(&mut engine, 25);
    let highlight = Edit::SetRunProperties {
        range: EditRange::new(at(key, 4), at(key, 9)),
        properties: vec![RunProperty::Highlight(Some(
            crate::props::HighlightColor::Yellow,
        ))],
    };
    let update = edit(&mut engine, &[highlight], (&fonts, &art));
    assert!(update.fast_path, "{update:?}");
    assert_eq!(update.laid_out_blocks, 25..26);
    check_fresh(&mut engine, (&fonts, &art));
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    };
    let update = edit(&mut engine, &[typed], (&fonts, &art));
    assert!(
        update.fast_path,
        "typing in a highlighted paragraph: {update:?}"
    );
    check_fresh(&mut engine, (&fonts, &art));
}

/// Typing in a paragraph with a highlighted word and a hyperlink lays the paragraph out alone in
/// place: the edges of the hyperlink show nothing and change nothing past it.
#[test]
fn typing_beside_a_highlight_and_in_a_hyperlink_lays_out_the_paragraph_in_place() {
    let (mut engine, fonts, art) = open(&marked_words_body(80));
    let (key, text) = paragraph_of(&mut engine, 25);
    for place in [0, text.find("lazy").unwrap() + 2] {
        let typed = Edit::ReplaceText {
            range: EditRange::caret(at(key, place)),
            text: "X".to_owned(),
        };
        let update = edit(&mut engine, &[typed], (&fonts, &art));
        assert!(update.fast_path, "typing at {place}: {update:?}");
        assert_eq!(update.laid_out_blocks, 25..26);
        check_fresh(&mut engine, (&fonts, &art));
    }
}

/// Enter and Backspace read the paragraphs that they change again and lay out the pages from
/// the first that holds one of them, and undo and redo lay out the versions that they make
/// current.
#[test]
fn enter_backspace_undo_and_redo_lay_out_their_versions() {
    let (mut engine, fonts, art) = open(&paragraphs_body(150));
    let fonts = (&fonts, &art);
    let (key, text) = paragraph_of(&mut engine, 45);
    let update = edit(
        &mut engine,
        &[Edit::SplitParagraph {
            at: at(key, text.len() / 2),
        }],
        fonts,
    );
    assert!(!update.fast_path);
    assert!(
        update.converged_early,
        "a new line moves the pages until they converge"
    );
    check_fresh(&mut engine, fonts);
    let (second, _) = paragraph_of(&mut engine, 46);
    let merge = Edit::MergeParagraphs { first: key, second };
    edit(&mut engine, &[merge], fonts);
    check_fresh(&mut engine, fonts);
    for _ in 0..2 {
        assert!(engine.undo(fonts).unwrap().is_some());
        check_fresh(&mut engine, fonts);
    }
    assert!(engine.redo(fonts).unwrap().is_some());
    check_fresh(&mut engine, fonts);
}

/// A paragraph of the body lies in its own block, and a paragraph of a table cell in the
/// table's block.
#[test]
fn a_node_of_the_source_lies_in_the_block_of_its_child_of_the_body() {
    let (engine, _fonts, _art) = open(&streamed_body());
    let (body, children, in_cell, table) = {
        let part = engine.source().main();
        let body = part.parent(paragraphs(part)[0]).unwrap();
        let children: Vec<NodeKey> = part.children(body).collect();
        let in_cell = paragraphs(part)
            .into_iter()
            .find(|paragraph| part.parent(*paragraph) != Some(body))
            .unwrap();
        let mut table = in_cell;
        while part.parent(table) != Some(body) {
            table = part.parent(table).unwrap();
        }
        (body, children, in_cell, table)
    };
    for (index, child) in children.iter().take(12).enumerate() {
        assert_eq!(engine.body_block_of(*child), Some(index));
    }
    let table_block = engine.body_block_of(table);
    assert!(table_block > Some(12));
    assert_eq!(engine.body_block_of(in_cell), table_block);
    assert_eq!(
        engine.body_block_of(body),
        None,
        "the body is no child of itself"
    );
}

/// Shows `text` at the byte 4 of the body's paragraph 25 as a composition, and checks that the
/// engine laid out that paragraph alone in place, with no new version of the source.
fn compose_in_paragraph_25(
    engine: &mut EditableLayoutEngine,
    text: &str,
    fonts: (&FontDb, &ArtPictures),
) {
    let (key, _) = paragraph_of(engine, 25);
    let version = engine.source().version();
    let composed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 4)),
        text: text.to_owned(),
    };
    let (commit, update) = engine.compose(&[composed], fonts).unwrap();
    assert!(update.fast_path, "composing {text}: {update:?}");
    assert_eq!(
        (update.laid_out_blocks, commit.before, commit.after),
        (25..26, version, version)
    );
    assert_eq!(&paragraph_of(engine, 25).1[4..4 + text.len()], text);
    check_fresh(engine, fonts);
}

/// Each change of a composition lays out its paragraph alone in place and makes no version and
/// no step of the history, and its end gives the pages of the committed version back.
#[test]
fn a_composition_lays_out_its_paragraph_alone_and_its_end_gives_the_pages_back() {
    let (mut engine, fonts, art) = open(&paragraphs_body(80));
    let fonts = (&fonts, &art);
    let pages = engine.pages().to_vec();
    for text in ["\u{304b}", "\u{304b}\u{306a}", "\u{4eee}\u{540d}"] {
        compose_in_paragraph_25(&mut engine, text, fonts);
    }
    assert!(!engine.source().can_undo());
    let (_, update) = engine.end_composition(fonts).unwrap().unwrap();
    assert!(update.fast_path, "the end of the composition: {update:?}");
    assert_eq!(engine.pages(), pages.as_slice());
    check_fresh(&mut engine, fonts);
    assert!(engine.end_composition(fonts).unwrap().is_none());
}

/// The seeded source of the random edits.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(count.max(1)).unwrap()).unwrap()
    }

    /// Words to type, sometimes enough for more lines.
    fn text(&mut self) -> String {
        let words = [1, 3, 40][self.below(3)];
        (0..words)
            .map(|_| ["ab ", "word ", "longer "][self.below(3)])
            .collect()
    }
}

/// The paragraph after `paragraph` in its container, when the element after it is one.
fn next_paragraph(part: &XmlPart, paragraph: NodeKey) -> Option<NodeKey> {
    let parent = part.parent(paragraph)?;
    let siblings: Vec<NodeKey> = part
        .children(parent)
        .filter(|child| part.name(*child).is_some())
        .collect();
    let index = siblings.iter().position(|child| *child == paragraph)?;
    siblings
        .get(index + 1)
        .copied()
        .filter(|next| part.is(*next, W, "p"))
}

/// A random edit of the engine's current version: typing over a range of a paragraph, Enter
/// or Backspace.
fn random_edit(seeded: &mut Seeded, engine: &mut EditableLayoutEngine) -> Option<Edit> {
    let source = engine.source();
    let all = paragraphs(source.main());
    let key = all[seeded.below(all.len())];
    let length = source.text(key).ok()?.text().len();
    let start = seeded.below(length + 1);
    let end = start + seeded.below(length - start + 1);
    Some(match seeded.below(4) {
        0 => Edit::SplitParagraph { at: at(key, start) },
        1 => Edit::MergeParagraphs {
            first: key,
            second: next_paragraph(source.main(), key)?,
        },
        _ => Edit::ReplaceText {
            range: EditRange::new(at(key, start), at(key, end)),
            text: seeded.text(),
        },
    })
}

/// One random step: an edit, an undo or a redo; whether it changed the version.
fn random_step(
    seeded: &mut Seeded,
    engine: &mut EditableLayoutEngine,
    fonts: (&FontDb, &ArtPictures),
) -> bool {
    let done = match seeded.below(8) {
        0 => engine.undo(fonts).map(|step| step.is_some()),
        1 => engine.redo(fonts).map(|step| step.is_some()),
        _ => match random_edit(seeded, engine) {
            Some(made) => engine
                .edit(&[made], (None, HistoryMode::New), fonts)
                .map(|_| true),
            None => Ok(false),
        },
    };
    match done {
        Ok(changed) => changed,
        Err(EditFailure::Refused(_)) => false,
        Err(other) => panic!("the engine failed: {other}"),
    }
}

/// Random edits, undos and redos of documents that the reader reads one child at a time and as
/// a tree give the pages of a layout of each version from scratch.
#[test]
fn random_edits_lay_out_as_a_layout_from_scratch() {
    let documents = [
        (streamed_body(), 0x9e37_79b9),
        (streamed_body(), 0xc2b2_ae35),
        (streamed_body(), 0x27d4_eb2f),
        (tree_body(), 0x85eb_ca6b),
        (tree_body(), 0x1656_67b1),
    ];
    for (body, seed) in documents {
        let (mut engine, fonts, art) = open(&body);
        let mut seeded = Seeded(seed);
        let mut changed = 0;
        for _ in 0..40 {
            if random_step(&mut seeded, &mut engine, (&fonts, &art)) {
                changed += 1;
                check_fresh(&mut engine, (&fonts, &art));
            }
        }
        assert!(changed >= 20, "only {changed} steps changed the document");
    }
}

/// A paragraph with an inline picture of the part that the relationship `rIdPicture` names.
const PICTURE_PARAGRAPH: &str = concat!(
    r#"<w:p><w:r><w:t xml:space="preserve">Before the picture </w:t></w:r><w:r>"#,
    r#"<w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    r#"<wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/>"#,
    r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic>"#,
    r#"<pic:nvPicPr><pic:cNvPr id="1" name="picture.png"/><pic:cNvPicPr/></pic:nvPicPr>"#,
    r#"<pic:blipFill><a:blip r:embed="rIdPicture"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
    r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm>"#,
    r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#,
    r#"</wp:inline></w:drawing></w:r><w:r><w:t xml:space="preserve"> and after it.</w:t></w:r></w:p>"#,
);

/// The header of a PNG file of 16 by 12 pixels, which gives the picture its size.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    16, 0, 0, 0, 12, 8, 2, 0, 0, 0, 0, 0, 0, 0,
];

/// A part of the blank document, with what a document whose main part is `main` and that holds
/// the picture of [`PICTURE_PARAGRAPH`] changes in it.
fn with_picture(name: &str, xml: &str, main: &str) -> String {
    match name {
        "word/document.xml" => main.to_owned(),
        "word/_rels/document.xml.rels" => xml.replace(
            "</Relationships>",
            "<Relationship Id=\"rIdPicture\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/picture.png\"/></Relationships>",
        ),
        "[Content_Types].xml" => xml.replace(
            "</Types>",
            "<Default Extension=\"png\" ContentType=\"image/png\"/></Types>",
        ),
        _ => xml.to_owned(),
    }
}

/// The engine of a document whose body is `body` and whose package holds the picture of
/// [`PICTURE_PARAGRAPH`].
fn open_with_picture(body: &str) -> (EditableLayoutEngine, FontDb, ArtPictures) {
    let main = format!(
        "<w:document xmlns:w=\"{W}\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let parts: Vec<(&str, String)> = BlankDocument::default()
        .parts()
        .unwrap()
        .into_iter()
        .map(|(name, xml)| (name, with_picture(name, &xml, &main)))
        .collect();
    let mut files: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    files.push(("word/media/picture.png", PNG));
    let bytes = write_new_package(&files, &Limits::default()).unwrap();
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    (engine, fonts, art)
}

/// A picture before an edit stays the same picture when the engine reads its body again, so
/// that a letter typed pages after it lays out its paragraph alone and an Enter lays out the
/// pages from its own.
#[test]
fn a_picture_before_an_edit_keeps_the_pages_before_it() {
    let body = format!("{}{PICTURE_PARAGRAPH}{}", tree_body(), paragraphs_body(150));
    let (mut engine, fonts, art) = open_with_picture(&body);
    let fonts = (&fonts, &art);
    let count = paragraphs(engine.source().main()).len();
    let block = engine.parsed.body.blocks.len() - 20;
    let (key, text) = paragraph_of(&mut engine, count - 20);
    let page = engine.slots.to_vec()[block].as_ref().map(|slot| slot.page);
    assert!(page > Some(2), "the edits run pages after the first");
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, text.len() / 2)),
        text: "x".to_owned(),
    };
    let update = edit(&mut engine, &[typed], fonts);
    assert!(
        update.fast_path,
        "a typed letter keeps the paragraph's height"
    );
    assert_eq!(update.laid_out_blocks, block..block + 1);
    let split = Edit::SplitParagraph {
        at: at(key, text.len() / 2),
    };
    let update = edit(&mut engine, &[split], fonts);
    assert!(
        (1..=block).contains(&update.laid_out_blocks.start),
        "an Enter lays out from the checkpoint of its page"
    );
    assert_eq!(
        update.dirty_pages.first().map(|dirty| dirty.page),
        page,
        "an Enter lays out the pages from its own"
    );
}

/// A paragraph whose text starts with `marker`, which the tests find it by.
fn marked(marker: &str) -> String {
    format!(
        "<w:p><w:r><w:t xml:space=\"preserve\">{marker} The quick brown fox jumps over the lazy dogs</w:t></w:r></w:p>"
    )
}

/// A body that the reader reads as a tree, with what a reading state carries from child to
/// child: the range of a comment over paragraphs, a complex field over three paragraphs, a
/// deleted paragraph mark, an insertion and a deletion at a paragraph's end, whose characters
/// wait for the next paragraph's first run, a content control and a table.
fn carrying_body() -> String {
    let date = "w:date=\"2026-01-01T00:00:00Z\"";
    [
        paragraphs_body(6),
        "<w:p><w:commentRangeStart w:id=\"3\"/><w:r><w:t>Comment starts</w:t></w:r></w:p>".to_owned(),
        marked("INCOMMENT"),
        format!(
            "<w:p><w:r><w:t>Comment ends</w:t></w:r><w:commentRangeEnd w:id=\"3\"/>\
             <w:r><w:commentReference w:id=\"3\"/></w:r></w:p>{}",
            paragraphs_body(4)
        ),
        "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> QUOTE \"a\" </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>Field starts</w:t></w:r></w:p>"
            .to_owned(),
        marked("INFIELD"),
        "<w:p><w:r><w:t>Field ends</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>".to_owned(),
        paragraphs_body(4),
        format!(
            "<w:p><w:pPr><w:rPr><w:del w:id=\"10\" w:author=\"A\" {date}/></w:rPr></w:pPr>\
             <w:r><w:t>JOINS the next paragraph</w:t></w:r></w:p>\
             <w:p><w:ins w:id=\"11\" w:author=\"A\" {date}><w:r><w:t>TRACKED insertion </w:t></w:r></w:ins>\
             <w:r><w:t>and kept text</w:t></w:r>\
             <w:del w:id=\"12\" w:author=\"B\" {date}><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>"
        ),
        marked("AFTERTRACKED"),
        paragraphs_body(4),
        format!(
            "<w:sdt><w:sdtPr><w:id w:val=\"7\"/></w:sdtPr><w:sdtContent>{}{}</w:sdtContent></w:sdt>",
            marked("INCONTROL"),
            paragraph(1, 9)
        ),
        TABLE.to_owned(),
        paragraphs_body(30),
    ]
    .concat()
}

/// The paragraph whose text starts with `marker`, and its text.
fn paragraph_marked(engine: &mut EditableLayoutEngine, marker: &str) -> (NodeKey, String) {
    let source = engine.source();
    paragraphs(source.main())
        .into_iter()
        .find_map(|key| {
            let text = source.text(key).ok()?.text().to_owned();
            text.starts_with(marker).then_some((key, text))
        })
        .unwrap_or_else(|| panic!("no paragraph starts with {marker}"))
}

/// Types a letter in the middle of the paragraph whose text starts with `marker`, and gives the
/// update and the number of readings of the whole body that it took.
fn type_in(
    engine: &mut EditableLayoutEngine,
    marker: &str,
    fonts: (&FontDb, &ArtPictures),
) -> (IncrementalEditUpdate, u64) {
    let (key, text) = paragraph_marked(engine, marker);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, text.len() / 2)),
        text: "x".to_owned(),
    };
    let before = crate::work::layout_work().whole_reads;
    let update = edit(engine, &[typed], fonts);
    (update, crate::work::layout_work().whole_reads - before)
}

/// In a body that the reader reads as a tree, typing reads only the children around the letter,
/// from the reading state before them: in a paragraph, in a comment's range, in a field over
/// paragraphs, after a tracked change, in a content control and in a table's cell. Typing in a
/// paragraph that holds a mark of a comment reads the whole body.
#[test]
fn typing_in_a_tree_body_reads_the_children_around_it() {
    let (mut engine, fonts, art) = open(&carrying_body());
    assert!(!engine.parsed.body_streams);
    let fonts = (&fonts, &art);
    for marker in [
        "005",
        "INCOMMENT",
        "INFIELD",
        "AFTERTRACKED",
        "INCONTROL",
        "020",
    ] {
        let (_, whole) = type_in(&mut engine, marker, fonts);
        assert_eq!(whole, 0, "typing in {marker} read the whole body");
        check_fresh(&mut engine, fonts);
    }
    let (update, whole) = type_in(&mut engine, "first cell", fonts);
    assert_eq!(whole, 0, "typing in a cell read the whole body");
    assert!(!update.laid_out_blocks.is_empty());
    check_fresh(&mut engine, fonts);
    for marker in ["Comment starts", "Comment ends"] {
        let (_, whole) = type_in(&mut engine, marker, fonts);
        assert_eq!(whole, 1, "typing in {marker} read a window alone");
        check_fresh(&mut engine, fonts);
    }
}

/// In a body that the reader reads one child at a time, typing in a table's cell reads only the
/// table.
#[test]
fn typing_in_a_streamed_cell_reads_its_table() {
    let body = [paragraphs_body(20), TABLE.to_owned(), paragraphs_body(40)].concat();
    let (mut engine, fonts, art) = open(&body);
    assert!(engine.parsed.body_streams);
    let fonts = (&fonts, &art);
    for marker in ["first cell", "fourth cell", "more"] {
        let (_, whole) = type_in(&mut engine, marker, fonts);
        assert_eq!(whole, 0, "typing in {marker} read the whole body");
        check_fresh(&mut engine, fonts);
    }
}

/// Random edits, undos and redos of a body that the reader reads as a tree, with what a reading
/// state carries, give the pages of a layout of each version from scratch, in each markup mode.
#[test]
fn random_edits_of_a_carrying_body_lay_out_as_from_scratch() {
    let runs: [(MarkupMode, u64, usize); 5] = [
        (MarkupMode::NoMarkup, 0x2545_f491, 40),
        (MarkupMode::NoMarkup, 0x9e37_79b9, 40),
        (MarkupMode::SimpleMarkup, 0x6a09_e667, 40),
        (MarkupMode::AllMarkup, 0xf_736a_e311, 80),
        (MarkupMode::Original, 0x3c6e_f372, 40),
    ];
    for (mode, seed, steps) in runs {
        let (mut engine, fonts, art) = open_in(&carrying_body(), mode);
        let mut seeded = Seeded(seed);
        let mut changed = 0;
        for _ in 0..steps {
            if random_step(&mut seeded, &mut engine, (&fonts, &art)) {
                changed += 1;
                check_fresh_in(&mut engine, (&fonts, &art), mode);
            }
        }
        assert!(
            changed >= steps / 2,
            "only {changed} steps changed the document"
        );
    }
}

/// Runs `step` on `engine` while the readings of a version fail, and checks that it fails and
/// leaves the engine and its source as they were.
fn refused<T: std::fmt::Debug>(
    engine: &mut EditableLayoutEngine,
    step: impl FnOnce(&mut EditableLayoutEngine) -> Result<T, EditFailure>,
) {
    let before = kept_state(engine);
    crate::editable_layout::projection::fail_reads(true);
    let failed = step(engine);
    crate::editable_layout::projection::fail_reads(false);
    assert!(matches!(failed, Err(EditFailure::Unread(_))), "{failed:?}");
    assert_eq!(
        kept_state(engine),
        before,
        "a refused step changed the engine"
    );
}

/// A version that the engine cannot read leaves the engine and its source as they were: the
/// source takes the step back exactly, also a transaction that joined the last entry of the
/// history, an undo and a redo, and the engine takes edits again.
#[test]
fn a_version_that_does_not_read_leaves_the_engine_and_its_source_as_they_were() {
    let (mut engine, fonts, art) = open(&paragraphs_body(20));
    let fonts = (&fonts, &art);
    let (key, text) = paragraph_of(&mut engine, 5);
    let typed = |offset: usize| Edit::ReplaceText {
        range: EditRange::caret(at(key, offset)),
        text: "x".to_owned(),
    };
    engine
        .edit(&[typed(1)], (None, HistoryMode::New), fonts)
        .unwrap();
    engine
        .edit(&[typed(2)], (None, HistoryMode::Join), fonts)
        .unwrap();
    refused(&mut engine, |engine| {
        engine.edit(&[typed(3)], (None, HistoryMode::Join), fonts)
    });
    refused(&mut engine, |engine| engine.undo(fonts));
    engine.undo(fonts).unwrap().unwrap();
    assert_eq!(
        paragraph_of(&mut engine, 5).1,
        text,
        "the undo took back both letters"
    );
    refused(&mut engine, |engine| engine.redo(fonts));
    engine.redo(fonts).unwrap().unwrap();
    refused(&mut engine, |engine| {
        engine.edit(&[typed(3)], (None, HistoryMode::New), fonts)
    });
    edit(&mut engine, &[typed(3)], fonts);
    check_fresh(&mut engine, fonts);
}

/// A refused transaction gives back what it took from the history: the undone entries that it
/// ended, and the oldest entry that the limits of the history dropped for it.
#[test]
fn a_refused_transaction_gives_back_the_entries_that_it_took() {
    let (mut engine, fonts, art) = open(&paragraphs_body(8));
    let fonts = (&fonts, &art);
    engine
        .source_mut()
        .set_history_limits(crate::transaction::HistoryLimits::new(2, usize::MAX));
    let (key, text) = paragraph_of(&mut engine, 3);
    let typed = |offset: usize| Edit::ReplaceText {
        range: EditRange::caret(at(key, offset)),
        text: "x".to_owned(),
    };
    edit(&mut engine, &[typed(1)], fonts);
    edit(&mut engine, &[typed(2)], fonts);
    engine.undo(fonts).unwrap().unwrap();
    refused(&mut engine, |engine| {
        engine.edit(&[typed(1)], (None, HistoryMode::New), fonts)
    });
    engine.redo(fonts).unwrap().unwrap();
    refused(&mut engine, |engine| {
        engine.edit(&[typed(3)], (None, HistoryMode::New), fonts)
    });
    engine.undo(fonts).unwrap().unwrap();
    engine.undo(fonts).unwrap().unwrap();
    assert_eq!(
        paragraph_of(&mut engine, 3).1,
        text,
        "the undos took back both letters"
    );
    assert!(engine.undo(fonts).unwrap().is_none());
}

/// A paragraph style of a large font, which the tests of a change of the styles add.
const LARGE_STYLE: &str = r#"<w:style w:type="paragraph" w:styleId="Large"><w:name w:val="Large"/><w:rPr><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr></w:style>"#;

/// Types a letter at the start of the paragraph `1` as a step of the source, and lays it out
/// with the parts `parts` beside the main part, as the source gives them when the step changed
/// the parts `changed`.
fn step_with_parts(
    engine: &mut EditableLayoutEngine,
    (parts, changed): (&[(&str, &[u8])], &[&str]),
    fonts: (&FontDb, &ArtPictures),
) -> Result<IncrementalEditUpdate, EditFailure> {
    let (key, _) = paragraph_of(engine, 1);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "x".to_owned(),
    };
    let (commit, step) = engine
        .source_mut()
        .apply_step(&[typed], None, HistoryMode::New)
        .unwrap();
    let change = crate::editable_layout::projection::PartsChange { parts, changed };
    engine.project((&commit.changes, &change), step, fonts)
}

/// The bytes of the part `name` of the engine's package, as text.
fn part_text(engine: &EditableLayoutEngine, name: &str) -> String {
    String::from_utf8(engine.package.read_part(name).unwrap().unwrap()).unwrap()
}

/// A paragraph that takes the style `Large` ([`LARGE_STYLE`]).
fn large_paragraph(index: usize) -> String {
    paragraph(index, 12).replacen(
        "<w:p>",
        "<w:p><w:pPr><w:pStyle w:val=\"Large\"/></w:pPr>",
        1,
    )
}

/// A copy of a paragraph that takes the style `Large`, from a document that defines it: a
/// paste of it adds the style to a document that lacks it.
fn large_fragment(fonts: (&FontDb, &ArtPictures)) -> crate::transaction::Fragment {
    let body = format!("{}{}", large_paragraph(0), large_paragraph(1));
    let bytes = docx_of_body_and_styles(&body, LARGE_STYLE);
    let other = EditableLayoutEngine::open_bytes(&bytes, Options::default(), fonts, None).unwrap();
    let keys = paragraphs(other.source().main());
    other
        .source()
        .copy(EditRange::new(at(keys[0], 0), at(keys[1], 0)))
        .unwrap()
}

/// Pastes `fragment` at the start of the paragraph `index`.
fn paste_at(
    engine: &mut EditableLayoutEngine,
    (index, fragment): (usize, crate::transaction::Fragment),
    fonts: (&FontDb, &ArtPictures),
) -> IncrementalEditUpdate {
    let (key, _) = paragraph_of(engine, index);
    let paste = Edit::Paste {
        range: EditRange::caret(at(key, 0)),
        fragment,
        text_only: false,
    };
    edit(engine, &[paste], fonts)
}

/// A step that defines a style that paragraphs named before, which the engine read as a
/// missing style, lays out the whole document again with it.
#[test]
fn a_style_that_the_text_named_before_lays_out_the_document_again_with_it() {
    let body: String = (0..120).map(large_paragraph).collect();
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    let pages = engine.pages().len();
    assert!(pages > 2);
    let fragment = large_fragment(fonts);
    paste_at(&mut engine, (110, fragment), fonts);
    assert!(
        engine.pages().len() > pages,
        "the large style made more pages"
    );
    check_fresh_styled(&mut engine, fonts, (MarkupMode::NoMarkup, LARGE_STYLE));
    let (key, _) = paragraph_of(&mut engine, 3);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "y".to_owned(),
    };
    edit(&mut engine, &[typed], fonts);
    check_fresh_styled(&mut engine, fonts, (MarkupMode::NoMarkup, LARGE_STYLE));
}

/// A step that only adds a style, which no text named before, lays out again only from the
/// text that it changed, and a later step that applies the style lays out with it.
#[test]
fn a_style_that_only_adds_lays_out_again_from_the_changed_text() {
    let (mut engine, fonts, art) = open(&paragraphs_body(60));
    let fonts = (&fonts, &art);
    assert!(engine.pages().len() > 2);
    let fragment = large_fragment(fonts);
    let update = paste_at(&mut engine, (50, fragment), fonts);
    assert!(
        update.laid_out_blocks.start > 0,
        "the step laid out the blocks {:?}, not only those from the page of the paste",
        update.laid_out_blocks
    );
    check_fresh_styled(&mut engine, fonts, (MarkupMode::NoMarkup, LARGE_STYLE));
    let (key, _) = paragraph_of(&mut engine, 12);
    let styled = Edit::SetParagraphProperties {
        range: EditRange::caret(at(key, 0)),
        properties: vec![crate::transaction::ParagraphProperty::Style(Some(
            "Large".to_owned(),
        ))],
    };
    edit(&mut engine, &[styled], fonts);
    check_fresh_styled(&mut engine, fonts, (MarkupMode::NoMarkup, LARGE_STYLE));
}

/// A step that adds a style, whose version the engine cannot read, leaves the styles of the
/// source's format context as they were, and the same step after it lays out with the style.
#[test]
fn a_refused_step_that_adds_a_style_keeps_the_styles() {
    let (mut engine, fonts, art) = open(&paragraphs_body(60));
    let fonts = (&fonts, &art);
    let fragment = large_fragment(fonts);
    let paste = |engine: &mut EditableLayoutEngine| {
        let (key, _) = paragraph_of(engine, 50);
        let paste = Edit::Paste {
            range: EditRange::caret(at(key, 0)),
            fragment: fragment.clone(),
            text_only: false,
        };
        engine.edit(&[paste], (None, HistoryMode::New), fonts)
    };
    let large = |engine: &EditableLayoutEngine| {
        engine
            .source()
            .styles()
            .is_some_and(|styles| styles.has("Large"))
    };
    refused(&mut engine, paste);
    assert!(!large(&engine), "the refused step left its styles");
    paste(&mut engine).unwrap();
    assert!(large(&engine));
    check_fresh_styled(&mut engine, fonts, (MarkupMode::NoMarkup, LARGE_STYLE));
}

/// A numbered list of one level whose labels read "(1)", "(2)" and on.
fn numbered_list() -> crate::transaction::ListDefinition {
    crate::transaction::ListDefinition::new(vec![crate::transaction::LevelDefinition::new(
        "decimal",
        "(%1)",
        1,
        (720, 360),
    )])
}

/// Puts the paragraphs `paragraphs` into a new list ([`numbered_list`]).
fn new_list(
    engine: &mut EditableLayoutEngine,
    paragraphs: std::ops::Range<usize>,
    fonts: (&FontDb, &ArtPictures),
) -> IncrementalEditUpdate {
    let (first, _) = paragraph_of(engine, paragraphs.start);
    let (last, _) = paragraph_of(engine, paragraphs.end - 1);
    let listed = Edit::NewList {
        range: EditRange::new(at(first, 0), at(last, 0)),
        list: numbered_list(),
    };
    edit(engine, &[listed], fonts)
}

/// The XML `xml` without the empty element that names `target`, such as a relationship or an
/// override of a content type.
fn without_element_naming(xml: &str, target: &str) -> String {
    let at = xml.find(target).unwrap();
    let start = xml[..at].rfind('<').unwrap();
    let end = at + xml[at..].find("/>").unwrap() + 2;
    format!("{}{}", &xml[..start], &xml[end..])
}

/// The package of the document of `body` without a numbering part, as of a document that has
/// no list.
fn docx_without_numbering(body: &str) -> Vec<u8> {
    let mut parts = BlankDocument::default().parts().unwrap();
    parts.retain(|(name, _)| *name != "word/numbering.xml");
    for (name, xml) in &mut parts {
        match *name {
            "word/document.xml" => *xml = crate::testing::word_2013_document(body),
            "word/_rels/document.xml.rels" | "[Content_Types].xml" => {
                *xml = without_element_naming(xml, "numbering.xml");
            }
            _ => {}
        }
    }
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    write_new_package(&refs, &Limits::default()).unwrap()
}

/// A step that only adds a list, which no text named before, lays out again only from the
/// text that it changed, the first list of a document without a numbering part and a list that
/// joins the part, and the pages after it number their paragraphs with the lists of the version.
#[test]
fn a_list_that_only_adds_lays_out_again_from_the_changed_text() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let fonts = (&fonts, &art);
    let bytes = docx_without_numbering(&paragraphs_body(60));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), fonts, None).unwrap();
    assert!(engine.pages().len() > 2);
    let update = new_list(&mut engine, 50..53, fonts);
    assert!(
        update.laid_out_blocks.start > 0,
        "the first list laid out the blocks {:?}",
        update.laid_out_blocks
    );
    check_fresh_written(&mut engine, fonts, &bytes);
    let update = new_list(&mut engine, 55..57, fonts);
    assert!(
        update.laid_out_blocks.start > 0,
        "the second list laid out the blocks {:?}",
        update.laid_out_blocks
    );
    check_fresh_written(&mut engine, fonts, &bytes);
    let (key, _) = paragraph_of(&mut engine, 51);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "y".to_owned(),
    };
    edit(&mut engine, &[typed], fonts);
    check_fresh_written(&mut engine, fonts, &bytes);
}

/// A step that defines a list that paragraphs named before, which the engine numbered as a
/// list that the part lacks, lays out the whole document again with it. The numbering part of
/// the test documents defines the lists 1 and 2, so the new lists take the IDs 3 and 4.
#[test]
fn a_list_that_the_text_named_before_lays_out_the_document_again_with_it() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let fonts = (&fonts, &art);
    let named =
        "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"4\"/></w:numPr></w:pPr>";
    let body: String = (0..120)
        .map(|index| {
            let text = paragraph(index, 12);
            if index < 30 {
                text.replacen("<w:p>", named, 1)
            } else {
                text
            }
        })
        .collect();
    let bytes = docx_of_body(&body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), fonts, None).unwrap();
    assert!(engine.pages().len() > 2);
    new_list(&mut engine, 100..101, fonts);
    check_fresh_written(&mut engine, fonts, &bytes);
    new_list(&mut engine, 110..111, fonts);
    check_fresh_written(&mut engine, fonts, &bytes);
}

/// A step that adds a picture keeps the store of the pictures, so that the pictures that the
/// engine read stay equal; a step that changes a picture that the engine read reads the whole
/// document again, with a store of its own.
#[test]
fn a_new_picture_keeps_the_store_and_a_changed_picture_reads_the_document_again() {
    let body = format!(
        "{}{PICTURE_PARAGRAPH}{}",
        paragraphs_body(3),
        paragraphs_body(10)
    );
    let (mut engine, fonts, art) = open_with_picture(&body);
    let fonts = (&fonts, &art);
    let before = interned_store(&engine);
    let picture_block = engine.parsed.body.blocks[3].clone();
    let rels = added_picture_relationships(&engine);
    let added = [
        ("word/media/added.png", PNG),
        (RELATIONSHIPS, rels.as_bytes()),
    ];
    step_with_parts(
        &mut engine,
        (&added, &["word/media/added.png", RELATIONSHIPS]),
        fonts,
    )
    .unwrap();
    assert_eq!(
        interned_store(&engine),
        before,
        "the store of the pictures stayed"
    );
    assert_eq!(engine.parsed.body.blocks[3], picture_block);
    assert_eq!(
        engine
            .package
            .read_part("word/media/added.png")
            .unwrap()
            .as_deref(),
        Some(PNG)
    );
    let mut other = PNG.to_vec();
    other.push(0);
    let changed = [
        ("word/media/picture.png", other.as_slice()),
        (RELATIONSHIPS, rels.as_bytes()),
    ];
    step_with_parts(&mut engine, (&changed, &["word/media/picture.png"]), fonts).unwrap();
    assert_ne!(
        interned_store(&engine),
        before,
        "a changed picture starts a store of its own"
    );
    assert_eq!(
        engine.package.read_part("word/media/picture.png").unwrap(),
        Some(other)
    );
}

/// A step that adds a picture, whose version the engine cannot read, leaves the engine's
/// package and the store of its pictures as they were.
#[test]
fn a_refused_step_with_a_new_picture_keeps_the_package() {
    let body = format!("{PICTURE_PARAGRAPH}{}", paragraphs_body(8));
    let (mut engine, fonts, art) = open_with_picture(&body);
    let fonts = (&fonts, &art);
    let before = interned_store(&engine);
    let rels = added_picture_relationships(&engine);
    let added = [
        ("word/media/added.png", PNG),
        (RELATIONSHIPS, rels.as_bytes()),
    ];
    refused(&mut engine, |engine| {
        step_with_parts(
            engine,
            (&added, &["word/media/added.png", RELATIONSHIPS]),
            fonts,
        )
    });
    assert_eq!(
        engine.package.read_part("word/media/added.png").unwrap(),
        None
    );
    assert_eq!(interned_store(&engine), before);
}

/// The main part's relationships part of the test documents.
const RELATIONSHIPS: &str = "word/_rels/document.xml.rels";

/// The main part's relationships of the engine's package, with an image relationship to the
/// part `word/media/added.png`.
fn added_picture_relationships(engine: &EditableLayoutEngine) -> String {
    part_text(engine, RELATIONSHIPS).replace(
        "</Relationships>",
        "<Relationship Id=\"rIdAdded\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/added.png\"/></Relationships>",
    )
}

/// The image reference that the engine's loader gives the picture of [`PICTURE_PARAGRAPH`].
fn interned_store(engine: &EditableLayoutEngine) -> f_office_paint::ImageRef {
    let loader = &engine.parsed.image_loader;
    loader.intern(
        "word/media/picture.png",
        f_office_paint::ImageFormat::Png,
        0,
    )
}

/// The bytes that the engine's picture store gives for the part `name`.
fn picture_bytes(engine: &EditableLayoutEngine, name: &str) -> Option<Vec<u8>> {
    let loader = &engine.parsed.image_loader;
    let picture = loader.intern(name, f_office_paint::ImageFormat::Png, 0);
    picture.load().map(|bytes| bytes.to_vec())
}

/// A picture that an edit inserts draws from the package that the engine reads again with the
/// parts of the source's version, while the pictures that the engine read stay in their store;
/// its undo leaves the picture's part out of the package and its redo puts it back.
#[test]
fn an_inserted_picture_draws_and_its_undo_and_redo_lay_out_their_versions() {
    let (mut engine, fonts, art) =
        open_with_picture(&format!("{PICTURE_PARAGRAPH}{}", paragraphs_body(6)));
    let fonts = (&fonts, &art);
    let before = interned_store(&engine);
    let (key, _) = paragraph_of(&mut engine, 2);
    let size = (
        f_office_units::Length::from_points(72).unwrap(),
        f_office_units::Length::from_points(36).unwrap(),
    );
    let file =
        crate::patch::ImageFile::new(f_office_paint::ImageFormat::Png, PNG.to_vec(), size).unwrap();
    let inserted = Edit::InsertPicture {
        at: at(key, 1),
        picture: crate::patch::Inline::new(file, "A square".to_owned()),
    };
    let (commit, _) = engine
        .edit(&[inserted], (None, HistoryMode::New), fonts)
        .unwrap();
    let added: Vec<String> = commit
        .changes
        .parts
        .iter()
        .filter(|name| name.starts_with("word/media/"))
        .cloned()
        .collect();
    assert_eq!(added.len(), 1, "{:?}", commit.changes.parts);
    let name = added[0].as_str();
    assert_eq!(picture_bytes(&engine, name).as_deref(), Some(PNG));
    assert_eq!(
        interned_store(&engine),
        before,
        "the store of the pictures stayed"
    );
    let blocks = engine.parsed.body.blocks.len();
    engine.undo(fonts).unwrap().unwrap();
    assert_eq!(engine.package.read_part(name).unwrap(), None);
    assert_eq!(engine.parsed.body.blocks.len(), blocks);
    engine.redo(fonts).unwrap().unwrap();
    assert_eq!(picture_bytes(&engine, name).as_deref(), Some(PNG));
}

/// The address of each paragraph head of the body's story text of `engine`, with whether it
/// names the elements that its paragraph was read from.
fn head_addresses(engine: &EditableLayoutEngine) -> Vec<(Option<Address>, bool)> {
    engine
        .text_map()
        .story_heads()
        .into_iter()
        .filter(|(story, _)| *story == TextStory::Body)
        .flat_map(|(_, heads)| heads)
        .map(|head| (head.address, head.source_spans.is_some()))
        .collect()
}

/// A table that an edit puts in gives the paragraphs of its cells their addresses, and the
/// paragraphs and the table after it the numbers that a reading from scratch gives them.
#[test]
fn a_new_table_gives_its_cells_and_the_blocks_after_it_their_addresses() {
    let body = format!("{}{TABLE}{}", paragraphs_body(3), paragraphs_body(2));
    let (mut engine, fonts, art) = open(&body);
    let (key, _) = paragraph_of(&mut engine, 1);
    edit(
        &mut engine,
        &[Edit::InsertTable {
            at: at(key, 4),
            table: NewTable::new(2, 3, 9000),
        }],
        (&fonts, &art),
    );
    check_fresh(&mut engine, (&fonts, &art));
    let main = engine.source().main().to_bytes();
    let bytes = docx_of_main(String::from_utf8(main).unwrap(), "");
    let fresh =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let heads = head_addresses(&engine);
    assert!(
        heads.iter().all(|(address, _)| address.is_some()),
        "{heads:?}"
    );
    assert_eq!(heads, head_addresses(&fresh));
}

/// A change of the margins, the columns or the page size of a section that a page break ends,
/// whose geometry every page holds, lays out the pages again from the body's start only through
/// the page after the viewport horizon: the pages that show the document are those of a layout
/// from scratch, the cached pages after them wait, and the steps lay out the rest to the layout
/// from scratch.
#[test]
fn a_change_of_the_section_pauses_after_the_horizon() {
    let changes = [
        SectionProperty::Margins {
            top: 1440,
            right: 1440,
            bottom: 1440,
            left: 2880,
            header: 720,
            footer: 720,
            gutter: 0,
        },
        SectionProperty::Columns {
            count: 2,
            space: 720,
        },
        SectionProperty::PageSize {
            width: 15840,
            height: 12240,
            orientation: PageOrientation::Landscape,
        },
    ];
    let body = [
        paragraphs_body(400),
        section_end("nextPage"),
        paragraphs_body(3),
    ]
    .concat();
    for change in changes {
        let (mut engine, fonts, art) = open(&body);
        engine.set_viewport_horizon(Some(1));
        let pages = engine.pages().len();
        assert!(pages >= 10, "{pages} pages");
        let (key, _) = paragraph_of(&mut engine, 0);
        let update = edit(
            &mut engine,
            &[Edit::SetSectionProperties {
                range: EditRange::caret(at(key, 0)),
                properties: vec![change],
            }],
            (&fonts, &art),
        );
        assert!(update.reflowed_pages <= 4, "{change:?}: {update:?}");
        let shown = engine.pending_tail_page();
        assert!(shown.is_some(), "{change:?}: {update:?}");
        let main = engine.source().main().to_bytes();
        let bytes = docx_of_main(String::from_utf8(main).unwrap(), "");
        let fresh = cold_layout_of(&bytes, &fonts, &art);
        assert_first_pages_match(&engine, &fresh, shown.unwrap_or_default());
        let mut steps = 0;
        while engine.step_tail_reflow(3, (&fonts, &art)).is_some() {
            steps += 1;
        }
        assert!(steps >= 2, "{change:?}: {steps} steps");
        check_fresh(&mut engine, (&fonts, &art));
        assert_eq!(
            engine.text_map().story(TextStory::Body),
            fresh.text_map.story(TextStory::Body)
        );
    }
}

/// A paragraph that ends a section of the kind `kind` of `count` columns.
fn columns_section_end(kind: &str, count: usize) -> String {
    format!(
        "<w:p><w:pPr><w:sectPr><w:type w:val=\"{kind}\"/><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
         <w:cols w:num=\"{count}\" w:space=\"720\"/></w:sectPr></w:pPr><w:r><w:t>Section end</w:t></w:r></w:p>"
    )
}

/// Forty random edits, undos and redos of the document of `body`, from each of `seeds`, give
/// the pages of a layout from scratch after each step that changes the document, and at least
/// twenty steps change it.
fn random_steps_match_a_layout_from_scratch(body: &str, seeds: [u64; 2]) {
    for seed in seeds {
        let (mut engine, fonts, art) = open(body);
        let mut seeded = Seeded(seed);
        let mut changed = 0;
        for _ in 0..40 {
            if random_step(&mut seeded, &mut engine, (&fonts, &art)) {
                changed += 1;
                check_fresh(&mut engine, (&fonts, &art));
            }
        }
        assert!(changed >= 20, "only {changed} steps changed the document");
    }
}

/// A body of a section of two columns over several pages, with a table, a section of three
/// columns and a last section of one column.
fn columns_body() -> String {
    format!(
        "{}{TABLE}{}{}{}{}{}",
        paragraphs_body(40),
        paragraphs_body(140),
        columns_section_end("nextPage", 2),
        paragraphs_body(90),
        columns_section_end("nextPage", 3),
        paragraphs_body(30),
    )
}

/// Typing on a later page of a section of columns lays out the pages again from a page of the
/// section, not from the first page, and gives the pages of a layout from scratch; so do random
/// edits, undos and redos there.
#[test]
fn edits_in_columns_lay_out_from_a_page_of_the_columns() {
    let (mut engine, fonts, art) = open(&columns_body());
    let pages = engine.pages().len();
    assert!(pages >= 6, "{pages} pages");
    let (key, _) = paragraph_of(&mut engine, 150);
    let update = edit(
        &mut engine,
        &[Edit::ReplaceText {
            range: EditRange::caret(at(key, 0)),
            text: "More words in the column ".to_owned(),
        }],
        (&fonts, &art),
    );
    assert!(update.laid_out_blocks.start > 0, "{update:?}");
    check_fresh(&mut engine, (&fonts, &art));
    random_steps_match_a_layout_from_scratch(&columns_body(), [0x9e37_79b9, 0x85eb_ca6b]);
}

/// A body of a section of one column over several pages, a section of two columns that starts
/// on its last page and balances its columns over more than one page, as a continuous section
/// break after it asks, and a section of one column over several pages after it.
fn balanced_columns_body() -> String {
    format!(
        "{}{}{}{}{}{}{}",
        paragraphs_body(120),
        columns_section_end("nextPage", 1),
        paragraphs_body(130),
        columns_section_end("continuous", 2),
        paragraphs_body(160),
        columns_section_end("continuous", 1),
        paragraphs_body(3),
    )
}

/// A section that balances its columns keeps the page checkpoints of the pages before and
/// after it: an edit that adds lines on a page after it lays out from a page after it, an edit
/// in it from a page before it, and both give the pages of a layout from scratch; so do random
/// edits, undos and redos.
#[test]
fn a_section_of_balanced_columns_keeps_the_checkpoints_around_it() {
    let (mut engine, fonts, art) = open(&balanced_columns_body());
    let pages = engine.pages().len();
    assert!(pages >= 8, "{pages} pages");
    assert!(engine.checkpoint_disabled.is_empty());
    let words = "Words that make the paragraph longer by more than one line of the page, \
                 so that the lines after it move down. ";
    for (paragraph, first_block) in [(400, 260), (180, 1)] {
        let (key, _) = paragraph_of(&mut engine, paragraph);
        let update = edit(
            &mut engine,
            &[Edit::ReplaceText {
                range: EditRange::caret(at(key, 0)),
                text: words.repeat(2),
            }],
            (&fonts, &art),
        );
        assert!(!update.fast_path, "{update:?}");
        assert!(
            update.laid_out_blocks.start >= first_block,
            "paragraph {paragraph}: {update:?}"
        );
        assert!(
            update.reflowed_pages < pages,
            "paragraph {paragraph}: {update:?}"
        );
        check_fresh(&mut engine, (&fonts, &art));
    }
    random_steps_match_a_layout_from_scratch(&balanced_columns_body(), [0x9e37_79b9, 0x85eb_ca6b]);
}

/// A heading kept with the next paragraph and its lines together, as the built-in heading
/// styles keep them, of `index`.
fn kept_heading(index: usize) -> String {
    format!(
        "<w:p><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"240\"/></w:pPr>\
         <w:r><w:rPr><w:sz w:val=\"32\"/></w:rPr><w:t>Heading {index:03}</w:t></w:r></w:p>"
    )
}

/// Sections of a kept heading and three paragraphs after it, `count` of them.
fn headings_body(count: usize) -> String {
    let mut body = String::new();
    for index in 0..count {
        body.push_str(&kept_heading(index));
        body.push_str(&paragraph(4 * index, 30 + index % 11));
        body.push_str(&paragraph(4 * index + 1, 12));
        body.push_str(&paragraph(4 * index + 2, 20));
    }
    body
}

/// The first page that holds a line of the body's paragraph `index`.
fn page_of_paragraph(engine: &EditableLayoutEngine, index: usize) -> Option<usize> {
    (0..engine.pages().len()).find(|&page| {
        engine
            .text_map()
            .page(page)
            .iter()
            .any(|line| line.story == TextStory::Body && line.paragraph == index)
    })
}

/// Typing in a heading kept with the next paragraph, and in the paragraph after it, lays out
/// that paragraph alone, as typing in any other paragraph does, and gives the pages of a layout
/// from scratch; so do random edits, undos and redos among kept headings.
#[test]
fn typing_in_a_kept_heading_and_after_it_lays_out_the_paragraph_alone() {
    let (mut engine, fonts, art) = open(&headings_body(60));
    let pages = engine.pages().len();
    assert!(pages >= 8, "{pages} pages");
    // The heading of section 30 and the paragraph after it.
    for paragraph in [120, 121] {
        let (key, text) = paragraph_of(&mut engine, paragraph);
        let update = edit(
            &mut engine,
            &[Edit::ReplaceText {
                range: EditRange::caret(at(key, text.len() / 2)),
                text: "x".to_owned(),
            }],
            (&fonts, &art),
        );
        assert!(update.fast_path, "paragraph {paragraph}: {update:?}");
        check_fresh(&mut engine, (&fonts, &art));
    }
    random_steps_match_a_layout_from_scratch(&headings_body(40), [0x27d4_eb2f, 0x1656_67b1]);
}

/// A page that starts with a kept heading that the chain of the heading and the paragraph after
/// it moved there starts the layout of an edit after that chain: an edit that adds lines to the
/// second paragraph after the heading lays out from the heading's page, not from the page
/// before, and gives the pages of a layout from scratch.
#[test]
fn an_edit_after_a_moved_chain_lays_out_from_its_page() {
    let (mut engine, fonts, art) = open(&headings_body(60));
    let first = engine
        .checkpoints
        .to_vec()
        .iter()
        .find(|ckpt| ckpt.resume == crate::layout::Resume::AfterMovedChain)
        .map(|ckpt| ckpt.first_block_idx)
        .expect("a page that starts with a moved chain");
    let (key, _) = paragraph_of(&mut engine, first + 2);
    let words = "Words that make the paragraph longer by more than one line of the page. ";
    let update = edit(
        &mut engine,
        &[Edit::ReplaceText {
            range: EditRange::caret(at(key, 0)),
            text: words.repeat(2),
        }],
        (&fonts, &art),
    );
    assert!(!update.fast_path, "{update:?}");
    assert!(
        update.laid_out_blocks.start >= first,
        "block {first}: {update:?}"
    );
    check_fresh(&mut engine, (&fonts, &art));
}

/// A paragraph with the space before `before` twips, a kept heading, and after it a paragraph of
/// five lines that line breaks end, each one run, whose line `tall` holds text of 28 pt and the
/// others text of 12 pt.
fn chain_body(before: usize, tall: usize) -> String {
    let lines: Vec<String> = (0..5)
        .map(|line| {
            let size = if line == tall { 56 } else { 24 };
            format!(
                "<w:r><w:rPr><w:sz w:val=\"{size}\"/></w:rPr>\
                 <w:t xml:space=\"preserve\">Line{line} words</w:t></w:r>"
            )
        })
        .collect();
    format!(
        "<w:p><w:pPr><w:spacing w:before=\"{before}\"/></w:pPr><w:r><w:t>Spacer</w:t></w:r></w:p>\
         {}<w:p>{}</w:p><w:p><w:r><w:t>End</w:t></w:r></w:p>",
        kept_heading(0),
        lines.join("<w:r><w:br/></w:r>"),
    )
}

/// Whether the kept heading of [`chain_body`] with `before` and `tall` lies on the second page.
fn heading_moves(before: usize, tall: usize) -> bool {
    let (engine, _, _) = open(&chain_body(before, tall));
    page_of_paragraph(&engine, 1) == Some(1)
}

/// The paragraph after a kept heading that a chain moved to the next page, whose first lines
/// become lower while its height stays, lets the heading and its first lines stay on the page
/// before: the layout of the paragraph alone, which keeps its height and its page, does not
/// stand, the layout starts at the page before the heading, which decided where the heading
/// goes, and the pages are those of a layout from scratch.
#[test]
fn lower_first_lines_after_a_kept_heading_lay_out_the_chain_again() {
    // The least space before the first paragraph that moves the chain when the tall line is
    // the paragraph's first; with the tall line last, the chain then stays.
    let (mut low, mut high) = (0, 14_400);
    while low < high {
        let middle = usize::midpoint(low, high);
        if heading_moves(middle, 0) {
            high = middle;
        } else {
            low = middle + 20;
        }
    }
    assert!(heading_moves(low, 0) && !heading_moves(low, 4), "{low}");
    let (mut engine, fonts, art) = open(&chain_body(low, 0));
    let (key, text) = paragraph_of(&mut engine, 2);
    let range_of = |line: usize| {
        let word = format!("Line{line} words");
        let start = text.find(&word).unwrap();
        EditRange::new(at(key, start), at(key, start + word.len()))
    };
    let update = edit(
        &mut engine,
        &[
            Edit::SetRunProperties {
                range: range_of(0),
                properties: vec![RunProperty::Size(Some(24))],
            },
            Edit::SetRunProperties {
                range: range_of(4),
                properties: vec![RunProperty::Size(Some(56))],
            },
        ],
        (&fonts, &art),
    );
    assert!(!update.fast_path, "{update:?}");
    check_fresh(&mut engine, (&fonts, &art));
    assert_eq!(page_of_paragraph(&engine, 1), Some(0));
}

/// A paragraph with `<w:pageBreakBefore/>` and 24 pt space before in a pre-Mode-15 document keeps
/// its space before when an incremental reflow resumes from that page's checkpoint.
#[test]
fn page_break_before_heading_keeps_space_before_on_incremental_reflow() {
    use crate::testing::WordParts;
    let body = concat!(
        r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>Lead paragraph.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="BreakHeading"/></w:pPr><w:r><w:t>Heading One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>First body paragraph on page two.</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Second body paragraph on page two.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:spacing w:after="160"/></w:pPr><w:r><w:t>Preceding with after space.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="BreakHeading"/></w:pPr><w:r><w:t>Heading Two</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>First body paragraph on page three.</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Second body paragraph on page three.</w:t></w:r></w:p>"#,
    );
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>"#,
        r#"<w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w:sz w:val="22"/></w:rPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="BreakHeading"><w:name w:val="BreakHeading"/>"#,
        r#"<w:basedOn w:val="Normal"/><w:pPr><w:pageBreakBefore/><w:spacing w:before="480" w:after="120"/></w:pPr></w:style>"#,
    );
    let settings = concat!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" "#,
        r#"w:uri="http://schemas.microsoft.com/office/word" w:val="12"/></w:compat>"#,
    );
    let bytes = crate::testing::docx(body)
        .word_part("rStyles", "styles", "styles.xml", "styles", styles)
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            settings,
        )
        .zip()
        .unwrap();
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_eq!(engine.pages().len(), 3);
    // Delete across the two body paragraphs on page 2 (forcing checkpoint reflow from page 2),
    // then again on page 3 (where the paragraph before the page break had 8 pt space-after).
    for (p_a, p_b) in [(2, 3), (5, 6)] {
        let (key_a, text_a) = paragraph_of(&mut engine, p_a);
        let (key_b, _) = paragraph_of(&mut engine, p_b);
        let update = edit(
            &mut engine,
            &[Edit::ReplaceText {
                range: EditRange::new(at(key_a, text_a.len() / 2), at(key_b, 5)),
                text: String::new(),
            }],
            (&fonts, &art),
        );
        assert!(!update.fast_path, "{update:?}");
        check_fresh_written(&mut engine, (&fonts, &art), &bytes);
    }
}

fn floating_wrap_paragraph(index: usize) -> String {
    use crate::ns::{A, WP, WPS};
    let id = index + 1;
    let body = "A sentence of plain words wraps beside the anchored box on its right side. ";
    format!(
        "<w:p><w:r><w:drawing><wp:anchor xmlns:wp=\"{WP}\" simplePos=\"0\" relativeHeight=\"{id}\" \
         behindDoc=\"0\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\">\
         <wp:simplePos x=\"0\" y=\"0\"/>\
         <wp:positionH relativeFrom=\"column\"><wp:align>right</wp:align></wp:positionH>\
         <wp:positionV relativeFrom=\"paragraph\"><wp:posOffset>0</wp:posOffset></wp:positionV>\
         <wp:extent cx=\"914400\" cy=\"457200\"/><wp:wrapSquare wrapText=\"bothSides\"/>\
         <wp:docPr id=\"{id}\" name=\"Shape {id}\"/>\
         <a:graphic xmlns:a=\"{A}\"><a:graphicData><wps:wsp xmlns:wps=\"{WPS}\">\
         <wps:spPr><a:prstGeom prst=\"rect\"/></wps:spPr><wps:bodyPr/>\
         </wps:wsp></a:graphicData></a:graphic>\
         </wp:anchor></w:drawing></w:r>\
         <w:r><w:t xml:space=\"preserve\">Item {index:03} {body}{body}{body}</w:t></w:r></w:p>"
    )
}

fn long_paragraph_doc(count: usize, anchor: &str, sentence: impl Fn(usize) -> String) -> String {
    let mut text = String::new();
    for n in 0..count {
        if n == count / 2 {
            text.push_str(anchor);
        }
        text.push_str(&sentence(n));
    }
    format!(
        "<w:p><w:r><w:t>Before.</w:t></w:r></w:p>\
         <w:p><w:r><w:t>{}</w:t></w:r></w:p>\
         <w:p><w:r><w:t>After.</w:t></w:r></w:p>",
        text.trim_end(),
    )
}

fn insert_after_marker(
    engine: &mut EditableLayoutEngine,
    block: usize,
    marker: &str,
    inserted: &str,
    (fonts, art): (&FontDb, &ArtPictures),
) -> IncrementalEditUpdate {
    let (key, para_text) = paragraph_of(engine, block);
    let pos = para_text.find(marker).unwrap() + marker.len();
    edit(
        engine,
        &[Edit::ReplaceText {
            range: EditRange::caret(at(key, pos)),
            text: inserted.to_owned(),
        }],
        (fonts, art),
    )
}

/// Paragraph-anchored floating wrap drawings clear at `new_page()`, so subsequent pages whose
/// first paragraph moved wholly there remain resumable and converge locally instead of walking
/// back to page 0.
#[test]
fn floating_picture_pages_record_resumable_checkpoints_and_converge_locally() {
    let body: String = (0..100).map(floating_wrap_paragraph).collect();
    let (mut engine, fonts, art) = open(&body);
    let pages = engine.pages().len();
    assert!(pages >= 8, "expected >= 8 pages, got {pages}");
    let update = insert_after_marker(&mut engine, 50, "Item 050", "x", (&fonts, &art));
    assert!(
        update.laid_out_blocks.start > 0 && update.reflowed_pages < pages,
        "floating-picture edit should resume locally and converge early: {update:?}"
    );
    check_fresh(&mut engine, (&fonts, &art));
}

/// Typing inside a multi-page single paragraph updates only the changed page(s) instead of
/// reflowing and invalidating every page of the paragraph.
#[test]
fn long_single_paragraph_edit_updates_only_changed_pages() {
    let body = long_paragraph_doc(420, "Midanchor ", |n| {
        format!(
            "Sentence {n:04} fills out a long paragraph spanning many consecutive pages of text. "
        )
    });
    let (mut engine, fonts, art) = open(&body);
    let pages = engine.pages().len();
    assert!(pages >= 8, "expected >= 8 pages, got {pages}");
    engine.set_viewport_horizon(Some(pages / 2 + 1));
    let update = insert_after_marker(&mut engine, 1, "Midanchor", "x", (&fonts, &art));
    assert!(
        update.reflowed_pages <= 4 && update.dirty_pages.len() <= 4,
        "long-paragraph edit should stay local (pages={pages}): {update:?}"
    );
    engine.finish_pending_reflow((&fonts, &art));
    check_fresh(&mut engine, (&fonts, &art));
}

/// A multi-page single-paragraph edit whose word wraps ripple past `viewport_horizon` stays on
/// the multi-page fast path, defers off-screen pages, settles them incrementally via
/// `step_tail_reflow` / `finish_pending_reflow`, and preserves exact cold parity across undo and
/// height-changing edits.
#[test]
fn long_single_paragraph_ripple_defers_past_horizon_and_matches_cold_on_settle_and_undo() {
    let body = long_paragraph_doc(520, "Longanchor marks the middle. ", |n| {
        format!("Sentence {n:05} of the stress document goes on with plain words. ")
    });
    let (mut engine, fonts, art) = open(&body);
    let pages = engine.pages().len();
    assert!(pages >= 8, "expected >= 8 pages, got {pages}");
    let horizon = pages / 2;
    engine.set_viewport_horizon(Some(horizon));

    let update = insert_after_marker(&mut engine, 1, "Longanchor", "x", (&fonts, &art));
    assert!(
        update.fast_path && update.reflowed_pages == 0 && update.dirty_pages.len() <= 3,
        "expected bounded multi-page fast update (pages={pages}): {update:?}"
    );
    if let Some(first_pending) = engine.pending_tail_page() {
        assert!(first_pending > horizon + 1);
        assert!(engine.step_tail_reflow(1, (&fonts, &art)).is_some());
        assert!(
            engine
                .pending_tail_page()
                .is_none_or(|next| next > first_pending)
        );
    }
    engine.finish_pending_reflow((&fonts, &art));
    assert!(!engine.has_pending_tail_reflow());
    check_fresh(&mut engine, (&fonts, &art));

    let _ = insert_after_marker(&mut engine, 1, "Longanchorx", "y", (&fonts, &art));
    let _ = engine.undo((&fonts, &art)).expect("undo");
    engine.finish_pending_reflow((&fonts, &art));
    check_fresh(&mut engine, (&fonts, &art));

    let added = "Extra words to force additional lines and grow the paragraph height. ".repeat(12);
    let _ = insert_after_marker(&mut engine, 1, "Longanchorx", &added, (&fonts, &art));
    engine.finish_pending_reflow((&fonts, &art));
    check_fresh(&mut engine, (&fonts, &art));
}
