//! The change projection: the edits of the document's source, laid out again from the blocks
//! that they change, against a layout of the edited source from scratch.

use f_office_xml::{NodeKey, XmlPart};

use super::*;
use crate::ns::W;
use crate::revisions::MarkupMode;
use crate::text_blocks::Address;
use crate::text_map::TextStory;
use crate::text_source::Affinity;
use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode, NewTable};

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
    let engine = EditableLayoutEngine::open_bytes(&bytes, options, (&fonts, &art)).unwrap();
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
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    let options = Options {
        markup_mode: mode,
        ..Options::default()
    };
    let fresh = crate::layout_lines(&package, (fonts, art), &options)
        .unwrap()
        .value;
    assert_eq!(engine.pages().len(), fresh.list.pages().len());
    assert_first_pages_match(engine, &fresh, engine.pages().len());
    let opened = EditableLayoutEngine::open_bytes(&bytes, options, (fonts, art)).unwrap();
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

/// An undone transaction that the history drops is not redone, and the pages stay those of the
/// version before it.
#[test]
fn a_dropped_redo_leaves_nothing_to_redo_and_the_pages_as_they_are() {
    let (mut engine, fonts, art) = open(&paragraphs_body(12));
    let fonts = (&fonts, &art);
    let (key, _) = paragraph_of(&mut engine, 3);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, 0)),
        text: "X".to_owned(),
    };
    edit(&mut engine, &[typed], fonts);
    assert!(engine.undo(fonts).unwrap().is_some());
    let pages = engine.pages().to_vec();
    engine.drop_redo();
    assert!(engine.redo(fonts).unwrap().is_none());
    assert_eq!(engine.pages(), pages.as_slice());
    check_fresh(&mut engine, fonts);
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
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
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
    let page = engine.slots[block].as_ref().map(|slot| slot.page);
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
) -> (IncrementalEditUpdate, usize) {
    let (key, text) = paragraph_marked(engine, marker);
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(key, text.len() / 2)),
        text: "x".to_owned(),
    };
    let before = crate::editable_layout::projection::whole_reads();
    let update = edit(engine, &[typed], fonts);
    (
        update,
        crate::editable_layout::projection::whole_reads() - before,
    )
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

/// A step that changes the styles lays out the whole document again with them.
#[test]
fn a_change_of_the_styles_lays_out_the_document_again_with_them() {
    let body: String = (0..30)
        .map(|index| {
            paragraph(index, 12).replacen(
                "<w:p>",
                "<w:p><w:pPr><w:pStyle w:val=\"Large\"/></w:pPr>",
                1,
            )
        })
        .collect();
    let (mut engine, fonts, art) = open(&body);
    let fonts = (&fonts, &art);
    let pages = engine.pages().len();
    let styles = part_text(&engine, "word/styles.xml")
        .replace("</w:styles>", &format!("{LARGE_STYLE}</w:styles>"));
    let parts = [("word/styles.xml", styles.as_bytes())];
    step_with_parts(&mut engine, (&parts, &["word/styles.xml"]), fonts).unwrap();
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
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
    let heads = head_addresses(&engine);
    assert!(
        heads.iter().all(|(address, _)| address.is_some()),
        "{heads:?}"
    );
    assert_eq!(heads, head_addresses(&fresh));
}
