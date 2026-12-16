//! Tests of the transactions of a document's source: each edit changes only the XML that it
//! must and records what it changed, a split and a join follow Word's keys, a refused
//! transaction leaves the version as it was, undo and redo make each version current again as
//! it was, and random edits keep the text of every paragraph equal to the text that a fresh
//! reader reads from the written bytes.

mod clipboard;
mod definitions;
mod format;
mod lists;
mod navigation;
mod package;
mod query;
mod rich;
mod staged;
mod tables;
mod tracking;

use std::collections::HashMap;
use std::sync::Arc;

use f_office_opc::{Limits as PackageLimits, Package};
use f_office_xml::{Document, Limits, NodeKey, XmlPart};

use super::{
    BlockChange, Commit, Edit, EditDefinitions, EditPosition, EditRange, HistoryLimits,
    HistoryMode, Refusal, SourceDocument, TextChange,
};
use crate::ns::{R, W, W14};
use crate::testing::{self, WordParts};
use crate::text_source::Affinity;
use crate::{MarkupMode, Options, PreparedDocx, TextBlockKind};

/// The markup mode whose text is the text with its tracked changes accepted.
const ACCEPTED: MarkupMode = MarkupMode::NoMarkup;

/// A main document whose body holds `body`.
fn document(body: &str) -> String {
    format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:w14="{W14}"><w:body>{body}</w:body></w:document>"#
    )
}

/// The source of the main document whose body holds `body`, whose edits take `definitions`.
fn source_with(body: &str, definitions: EditDefinitions) -> SourceDocument {
    let bytes = Arc::from(document(body).into_bytes());
    let part = XmlPart::parse(bytes, &Limits::default(), &[]).unwrap();
    SourceDocument::new(part, ACCEPTED, definitions)
}

/// The source of the main document whose body holds `body`.
fn source(body: &str) -> SourceDocument {
    source_with(body, EditDefinitions::default())
}

/// The paragraphs of the body of `part` that are its children.
fn paragraphs(part: &XmlPart) -> Vec<NodeKey> {
    let root = part.root_element().unwrap();
    let body = part
        .children(root)
        .find(|child| part.is(*child, W, "body"))
        .unwrap();
    part.children(body)
        .filter(|child| part.is(*child, W, "p"))
        .collect()
}

/// The text of each paragraph of the body of `source`.
fn texts(source: &SourceDocument) -> Vec<String> {
    paragraphs(source.main())
        .into_iter()
        .map(|paragraph| source.text(paragraph).unwrap().text().to_owned())
        .collect()
}

/// The markup of the body of the current version of `source`.
fn body(source: &SourceDocument) -> String {
    let xml = String::from_utf8(source.main().to_bytes()).unwrap();
    let start = xml.find("<w:body>").unwrap() + "<w:body>".len();
    let end = xml.rfind("</w:body>").unwrap();
    xml[start..end].to_owned()
}

/// The place at the byte `offset` of `paragraph`, on the side `affinity`.
const fn at(paragraph: NodeKey, offset: usize, affinity: Affinity) -> EditPosition {
    EditPosition::new(paragraph, offset, affinity)
}

/// Puts `text` in place of the text from `start` to `end` as one transaction of its own.
fn replace(
    source: &mut SourceDocument,
    (start, end): (EditPosition, EditPosition),
    text: &str,
) -> Result<Commit, Refusal> {
    let edit = Edit::ReplaceText {
        range: EditRange::new(start, end),
        text: text.to_owned(),
    };
    source.apply(&[edit], None, HistoryMode::New)
}

/// Splits the paragraph at `place` as one transaction of its own.
fn split(source: &mut SourceDocument, place: EditPosition) -> Commit {
    source
        .apply(
            &[Edit::SplitParagraph { at: place }],
            None,
            HistoryMode::New,
        )
        .unwrap()
}

/// Joins the paragraph `second` to `first` as one transaction of its own.
fn merge(source: &mut SourceDocument, first: NodeKey, second: NodeKey) -> Commit {
    source
        .apply(
            &[Edit::MergeParagraphs { first, second }],
            None,
            HistoryMode::New,
        )
        .unwrap()
}

#[test]
fn typing_changes_only_the_bytes_of_its_text_element() {
    let body_xml =
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Hello</w:t></w:r><w:r><w:t>world</w:t></w:r></w:p>";
    let mut before = source(body_xml);
    let paragraph = paragraphs(before.main())[0];
    let place = at(paragraph, 5, Affinity::Before);
    let commit = replace(&mut before, (place, place), " big").unwrap();
    assert_eq!(
        body(&before),
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Hello big</w:t></w:r><w:r><w:t>world</w:t></w:r></w:p>"
    );
    assert_eq!(
        commit.changes.blocks,
        [BlockChange::Changed { node: paragraph }]
    );
    let typed = TextChange {
        paragraph,
        range: 5..5,
        inserted: 4,
    };
    assert_eq!(commit.changes.text, [typed]);
    let caret = at(paragraph, 9, Affinity::Before);
    assert_eq!(commit.selection, Some(EditRange::caret(caret)));

    let mut after = source(body_xml);
    let place = at(paragraph, 5, Affinity::After);
    replace(&mut after, (place, place), " big").unwrap();
    assert_eq!(
        body(&after),
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> bigworld</w:t></w:r></w:p>"#
    );
}

#[test]
fn typed_tabs_and_line_feeds_become_their_elements() {
    let mut source = source("<w:p><w:r><w:t>xy</w:t></w:r></w:p>");
    let paragraph = paragraphs(source.main())[0];
    let place = at(paragraph, 1, Affinity::Before);
    let commit = replace(&mut source, (place, place), "a\tb\nc").unwrap();
    assert_eq!(
        body(&source),
        "<w:p><w:r><w:t>xa</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>cy</w:t></w:r></w:p>"
    );
    assert_eq!(texts(&source), ["xa\tb\ncy"]);
    let caret = at(paragraph, 6, Affinity::Before);
    assert_eq!(commit.selection, Some(EditRange::caret(caret)));
}

#[test]
fn text_typed_into_an_empty_paragraph_takes_the_properties_of_its_mark() {
    let mark = r#"<w:rPr><w:b/><w:ins w:id="1" w:author="a"/></w:rPr>"#;
    let mut source = source(&format!("<w:p><w:pPr>{mark}</w:pPr></w:p>"));
    let paragraph = paragraphs(source.main())[0];
    let place = at(paragraph, 0, Affinity::Before);
    replace(&mut source, (place, place), "hi").unwrap();
    assert_eq!(
        body(&source),
        format!("<w:p><w:pPr>{mark}</w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>hi</w:t></w:r></w:p>")
    );
}

#[test]
fn a_deleted_range_removes_its_text_its_tabs_and_the_runs_that_it_empties() {
    let mut source = source(concat!(
        "<w:p><w:r><w:t>ab</w:t><w:tab/><w:t>cd</w:t></w:r>",
        "<w:bookmarkStart w:id=\"4\" w:name=\"k\"/>",
        "<w:r><w:rPr><w:i/></w:rPr><w:t>ef</w:t></w:r></w:p>",
    ));
    let paragraph = paragraphs(source.main())[0];
    let range = (
        at(paragraph, 1, Affinity::After),
        at(paragraph, 6, Affinity::Before),
    );
    replace(&mut source, range, "").unwrap();
    assert_eq!(
        body(&source),
        concat!(
            "<w:p><w:r><w:t>a</w:t></w:r><w:bookmarkStart w:id=\"4\" w:name=\"k\"/>",
            "<w:r><w:rPr><w:i/></w:rPr><w:t>f</w:t></w:r></w:p>",
        )
    );
}

/// "See ", a VML rectangle in its text line, and " end".
const SHAPE_IN_LINE: &str = concat!(
    r#"<w:p xmlns:v="urn:schemas-microsoft-com:vml"><w:r><w:t xml:space="preserve">See </w:t></w:r>"#,
    r#"<w:r><w:pict><v:rect style="width:24pt;height:12pt"/></w:pict></w:r>"#,
    r#"<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#,
);

#[test]
fn a_deleted_object_place_removes_the_whole_object_in_one_step() {
    let mut source = source(SHAPE_IN_LINE);
    let original = source.main().to_bytes();
    let paragraph = paragraphs(source.main())[0];
    assert_eq!(texts(&source), ["See \u{FFFC} end"]);
    let object = (
        at(paragraph, 4, Affinity::After),
        at(paragraph, 7, Affinity::Before),
    );
    let commit = replace(&mut source, object, "").unwrap();
    assert_eq!(texts(&source), ["See  end"]);
    assert_eq!(
        body(&source),
        concat!(
            r#"<w:p xmlns:v="urn:schemas-microsoft-com:vml"><w:r><w:t xml:space="preserve">See </w:t></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#,
        )
    );
    assert_eq!(
        commit.changes.text,
        [TextChange {
            paragraph,
            range: 4..7,
            inserted: 0,
        }]
    );
    source.undo().unwrap();
    assert_eq!(source.main().to_bytes(), original);
    assert!(source.undo().is_none(), "the object went in one step");
}

#[test]
fn counts_and_copies_of_text_leave_out_an_object_in_its_line() {
    let source = source(SHAPE_IN_LINE);
    let paragraph = paragraphs(source.main())[0];
    let counts = source.word_count(None);
    assert_eq!(
        (
            counts.words,
            counts.chars_with_spaces,
            counts.chars_no_spaces
        ),
        (2, 8, 6)
    );
    let all = EditRange::new(
        at(paragraph, 0, Affinity::After),
        at(paragraph, "See \u{FFFC} end".len(), Affinity::Before),
    );
    assert_eq!(source.plain_text(Some(all)), "See \u{FFFC} end");
    let copied = source.copy(all).unwrap();
    assert_eq!(copied.plain_text, "See  end");
    assert!(
        copied.ooxml.contains("<w:pict>"),
        "the copy keeps the object"
    );
}

#[test]
fn a_replacement_over_three_paragraphs_keeps_the_first_and_its_markers() {
    let mut source = source(concat!(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>",
        "<w:p><w:bookmarkStart w:id=\"5\" w:name=\"m\"/><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id=\"5\"/></w:p>",
        "<w:p><w:r><w:t>three</w:t></w:r></w:p>",
    ));
    let [one, two, three] = paragraphs(source.main())[..] else {
        panic!("three paragraphs");
    };
    let range = (at(one, 1, Affinity::Before), at(three, 2, Affinity::Before));
    let commit = replace(&mut source, range, "X").unwrap();
    assert_eq!(
        body(&source),
        concat!(
            "<w:p><w:r><w:t>oX</w:t></w:r><w:bookmarkStart w:id=\"5\" w:name=\"m\"/>",
            "<w:bookmarkEnd w:id=\"5\"/><w:r><w:t>ree</w:t></w:r></w:p>",
        )
    );
    let blocks = [
        BlockChange::Changed { node: one },
        BlockChange::Removed { node: two },
        BlockChange::Removed { node: three },
    ];
    assert_eq!(commit.changes.blocks, blocks);
    let moved = |paragraph, offset| {
        commit
            .positions
            .map(at(paragraph, offset, Affinity::Before))
    };
    assert_eq!(moved(two, 1), at(one, 2, Affinity::Before));
    assert_eq!(moved(three, 4), at(one, 4, Affinity::Before));
    assert_eq!(moved(one, 0), at(one, 0, Affinity::Before));
}

#[test]
fn a_split_inside_a_bold_hyperlink_copies_its_containers() {
    let mut source = source(concat!(
        r#"<w:p w14:paraId="0A0B0C0D" w14:textId="01020304"><w:pPr><w:jc w:val="center"/>"#,
        r#"<w:rPr><w:sz w:val="40"/></w:rPr><w:sectPr><w:pgSz w:w="12240"/></w:sectPr></w:pPr>"#,
        r#"<w:hyperlink r:id="rId9"><w:r><w:rPr><w:b/></w:rPr><w:t>linktext</w:t></w:r></w:hyperlink></w:p>"#,
    ));
    let first = paragraphs(source.main())[0];
    let commit = split(&mut source, at(first, 4, Affinity::Before));
    let [kept, new] = paragraphs(source.main())[..] else {
        panic!("two paragraphs");
    };
    assert_eq!(kept, first);
    assert_eq!(texts(&source), ["link", "text"]);
    let blocks = [
        BlockChange::Changed { node: first },
        BlockChange::Inserted { node: new },
    ];
    assert_eq!(commit.changes.blocks, blocks);
    let caret = at(new, 0, Affinity::After);
    assert_eq!(commit.selection, Some(EditRange::caret(caret)));
    assert_eq!(
        body(&source),
        concat!(
            r#"<w:p w14:paraId="0A0B0C0D" w14:textId="01020304"><w:pPr><w:jc w:val="center"/>"#,
            r#"<w:rPr><w:sz w:val="40"/></w:rPr></w:pPr>"#,
            r#"<w:hyperlink r:id="rId9"><w:r><w:rPr><w:b/></w:rPr><w:t>link</w:t></w:r></w:hyperlink></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:b/></w:rPr><w:sectPr><w:pgSz w:w="12240"/></w:sectPr></w:pPr>"#,
            r#"<w:hyperlink r:id="rId9"><w:r><w:rPr><w:b/></w:rPr><w:t>text</w:t></w:r></w:hyperlink></w:p>"#,
        )
    );
    let moved = commit.positions.map(at(first, 6, Affinity::Before));
    assert_eq!(moved, at(new, 2, Affinity::Before));
    let end = commit.positions.map(at(first, 4, Affinity::Before));
    assert_eq!(end, at(first, 4, Affinity::Before));
}

/// The style of the paragraph that Enter at the end of a heading starts, when the heading's
/// style is followed by `following` and the default paragraph style is `Normal`.
fn style_after_heading(following: &str) -> String {
    let definitions = EditDefinitions {
        following: [("Heading1".to_owned(), following.to_owned())].into(),
        default_paragraph: Some("Normal".to_owned()),
        listed: HashMap::new(),
    };
    let mut source = source_with(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        definitions,
    );
    let heading = paragraphs(source.main())[0];
    split(&mut source, at(heading, 5, Affinity::Before));
    let xml = body(&source);
    xml[xml.find("</w:p>").unwrap() + "</w:p>".len()..].to_owned()
}

#[test]
fn enter_at_the_end_of_a_heading_starts_a_paragraph_of_the_following_style() {
    assert_eq!(
        style_after_heading("BodyText"),
        r#"<w:p><w:pPr><w:pStyle w:val="BodyText"/></w:pPr></w:p>"#
    );
    assert_eq!(style_after_heading("Normal"), "<w:p></w:p>");
    assert_eq!(
        style_after_heading("Heading1"),
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>"#
    );
}

#[test]
fn the_styles_part_gives_the_following_and_the_default_paragraph_style() {
    let xml = testing::word(
        "styles",
        concat!(
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"/>"#,
            r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:next w:val="Normal"/></w:style>"#,
            r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"/>"#,
        ),
    );
    let styles = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let definitions = super::styles::read(&styles);
    assert_eq!(definitions.default_paragraph.as_deref(), Some("Normal"));
    assert_eq!(definitions.following.len(), 1);
    assert_eq!(definitions.following["Heading1"], "Normal");
}

#[test]
fn enter_on_an_empty_list_item_ends_the_list() {
    let mut source = source(
        r#"<w:p><w:pPr><w:jc w:val="left"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr></w:p>"#,
    );
    let item = paragraphs(source.main())[0];
    let commit = split(&mut source, at(item, 0, Affinity::Before));
    assert_eq!(
        body(&source),
        r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr></w:p>"#
    );
    assert_eq!(commit.changes.blocks, [BlockChange::Changed { node: item }]);
}

#[test]
fn a_joined_paragraph_keeps_the_first_properties_and_the_second_section_end() {
    let mut source = source(concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:jc w:val="right"/><w:sectPr/></w:pPr><w:r><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let [first, second] = paragraphs(source.main())[..] else {
        panic!("two paragraphs");
    };
    let commit = merge(&mut source, first, second);
    assert_eq!(
        body(&source),
        r#"<w:p><w:pPr><w:jc w:val="center"/><w:sectPr/></w:pPr><w:r><w:t>ab</w:t></w:r><w:r><w:t>cd</w:t></w:r></w:p>"#
    );
    let caret = at(first, 2, Affinity::Before);
    assert_eq!(commit.selection, Some(EditRange::caret(caret)));
    let moved = commit.positions.map(at(second, 1, Affinity::Before));
    assert_eq!(moved, at(first, 3, Affinity::Before));
}

#[test]
fn an_empty_first_paragraph_takes_the_properties_of_the_one_joined_to_it() {
    let mut source = source(concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let [first, second] = paragraphs(source.main())[..] else {
        panic!("two paragraphs");
    };
    merge(&mut source, first, second);
    assert_eq!(
        body(&source),
        r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>cd</w:t></w:r></w:p>"#
    );
}

/// Types `text` at the end of the first paragraph of `source`, joined to the last entry of its
/// history when `mode` says so.
fn type_at_end(source: &mut SourceDocument, text: &str, mode: HistoryMode) -> Commit {
    let paragraph = paragraphs(source.main())[0];
    let end = source.text(paragraph).unwrap().text().len();
    let place = at(paragraph, end, Affinity::Before);
    let edit = Edit::ReplaceText {
        range: EditRange::caret(place),
        text: text.to_owned(),
    };
    source.apply(&[edit], None, mode).unwrap()
}

/// A source of one paragraph of the text `abc`, its bytes, and the commits and bytes of two
/// transactions that type `x` and `y` at its end.
fn typed_twice() -> (SourceDocument, [Vec<u8>; 3], [Commit; 2]) {
    let mut source = source("<w:p><w:r><w:t>abc</w:t></w:r></w:p>");
    let original = source.main().to_bytes();
    let first = type_at_end(&mut source, "x", HistoryMode::New);
    let once = source.main().to_bytes();
    let second = type_at_end(&mut source, "y", HistoryMode::New);
    let twice = source.main().to_bytes();
    (source, [original, once, twice], [first, second])
}

#[test]
fn an_undo_makes_the_version_before_current_again_as_it_was() {
    let (mut source, [original, once, _], [first, second]) = typed_twice();
    let undone = source.undo().unwrap();
    assert_eq!(source.main().to_bytes(), once);
    assert_eq!((undone.before, undone.after), (second.after, second.before));
    assert_eq!(undone.changes.text, [second.changes.text[0].inverse()]);
    assert!(second.revision < undone.revision);
    source.undo().unwrap();
    assert_eq!(source.main().to_bytes(), original);
    assert_eq!(
        (source.version(), texts(&source)),
        (first.before, vec!["abc".to_owned()])
    );
    assert!(source.undo().is_none());
}

/// An edit that puts `text` at the byte `offset` of `paragraph`, as an input method's
/// composition does.
fn composed(paragraph: NodeKey, offset: usize, text: &str) -> Edit {
    Edit::ReplaceText {
        range: EditRange::caret(at(paragraph, offset, Affinity::Before)),
        text: text.to_owned(),
    }
}

/// What a composition keeps of `source`: its version, its revision and the entries of its
/// history.
fn kept(source: &SourceDocument) -> (super::VersionId, super::PublicationRevision, usize) {
    (
        source.version(),
        source.revision(),
        source.history_entry_count(),
    )
}

#[test]
fn a_composition_shows_over_the_committed_version_and_keeps_its_version() {
    let (mut source, _, _) = typed_twice();
    let paragraph = paragraphs(source.main())[0];
    let before = kept(&source);
    let first = source
        .compose(&[composed(paragraph, 5, "\u{304b}")])
        .unwrap();
    let second = source
        .compose(&[composed(paragraph, 5, "\u{304b}\u{306a}")])
        .unwrap();
    assert_eq!(texts(&source), ["abcxy\u{304b}\u{306a}"]);
    assert_eq!(
        (
            kept(&source),
            first.changes.text.len(),
            second.changes.text.len()
        ),
        (before, 1, 2),
        "the composition before goes, then the new one comes"
    );
    assert_eq!(
        [first, second].map(|commit| (commit.before, commit.after, commit.revision)),
        [(before.0, before.0, before.1); 2]
    );
}

#[test]
fn the_end_of_a_composition_gives_the_committed_version_back() {
    let (mut source, [_, _, twice], _) = typed_twice();
    let paragraph = paragraphs(source.main())[0];
    let shown = source
        .compose(&[composed(paragraph, 5, "\u{304b}\u{306a}")])
        .unwrap();
    let ended = source.end_composition().unwrap();
    assert_eq!(source.main().to_bytes(), twice);
    assert_eq!(ended.changes.text, [shown.changes.text[0].inverse()]);
    let after_shown = at(paragraph, 11, Affinity::Before);
    assert_eq!(ended.positions.map(after_shown).offset, 5);
    assert!(source.end_composition().is_none());
}

#[test]
fn a_transaction_under_a_composition_takes_it_back_first() {
    let (mut source, [_, _, twice], _) = typed_twice();
    let paragraph = paragraphs(source.main())[0];
    let shown = source
        .compose(&[composed(paragraph, 5, "\u{304b}\u{306a}")])
        .unwrap();
    let refused = source.apply(&[composed(paragraph, 12, "z")], None, HistoryMode::New);
    assert_eq!(
        (refused.is_err(), texts(&source)),
        (true, vec!["abcxy\u{304b}\u{306a}".to_owned()]),
        "a place past the committed text is refused, and the composition stays"
    );
    let typed = source
        .apply(&[composed(paragraph, 5, "z")], None, HistoryMode::New)
        .unwrap();
    assert_eq!(
        (texts(&source), &typed.changes.text[0]),
        (vec!["abcxyz".to_owned()], &shown.changes.text[0].inverse())
    );
    source.undo().unwrap();
    assert_eq!(
        source.main().to_bytes(),
        twice,
        "the history holds no composition"
    );
    assert!(source.end_composition().is_none());
}

#[test]
fn an_undo_under_a_composition_takes_it_back_first() {
    let (mut source, [_, once, _], _) = typed_twice();
    let paragraph = paragraphs(source.main())[0];
    source
        .compose(&[composed(paragraph, 5, "\u{304b}")])
        .unwrap();
    let undone = source.undo().unwrap();
    assert_eq!(
        (source.main().to_bytes(), undone.changes.text.len()),
        (once, 2)
    );
    assert!(source.end_composition().is_none());
}

#[test]
fn a_redo_makes_the_version_after_current_again_with_its_identities() {
    let (mut source, [_, once, twice], [first, _]) = typed_twice();
    let paragraph = paragraphs(source.main())[0];
    source.undo().unwrap();
    let undone = source.undo().unwrap();
    let redone = source.redo().unwrap();
    assert_eq!(source.main().to_bytes(), once);
    assert_eq!(redone.after, first.after);
    assert!(undone.revision < redone.revision);
    source.redo().unwrap();
    assert_eq!(source.main().to_bytes(), twice);
    assert!(!source.can_redo());
    assert_eq!(source.text(paragraph).unwrap().text(), "abcxy");
}

#[test]
fn joined_transactions_undo_together() {
    let mut source = source("<w:p><w:r><w:t>abc</w:t></w:r></w:p>");
    let original = source.main().to_bytes();
    type_at_end(&mut source, "x", HistoryMode::New);
    type_at_end(&mut source, "y", HistoryMode::Join);
    type_at_end(&mut source, "z", HistoryMode::Join);
    let undone = source.undo().unwrap();
    assert_eq!(source.main().to_bytes(), original);
    assert_eq!(undone.changes.text.len(), 3);
    let caret = undone
        .positions
        .map(at(paragraphs(source.main())[0], 6, Affinity::Before));
    assert_eq!(caret.offset, 3);
    assert!(!source.can_undo());
}

#[test]
fn the_history_drops_its_oldest_entries_beyond_its_limits() {
    let mut source = source("<w:p><w:r><w:t>abc</w:t></w:r></w:p>");
    source.set_history_limits(HistoryLimits::new(2, usize::MAX));
    for letter in ["x", "y", "z"] {
        type_at_end(&mut source, letter, HistoryMode::New);
    }
    assert!(source.undo().is_some());
    assert!(source.undo().is_some());
    assert!(source.undo().is_none());
    assert_eq!(texts(&source), ["abcx"]);
    source.set_history_limits(HistoryLimits::new(10, 1));
    assert!(!source.can_redo());
}

/// Checks that `edits` are refused with `refusal` and leave the version of `source` as it was.
fn check_refused(source: &mut SourceDocument, edits: &[Edit], refusal: &Refusal) {
    let (bytes, version, revision) = (
        source.main().to_bytes(),
        source.version(),
        source.revision(),
    );
    let refused = source.apply(edits, None, HistoryMode::New);
    assert_eq!(refused.as_ref().err(), Some(refusal));
    assert_eq!(source.main().to_bytes(), bytes);
    assert_eq!((source.version(), source.revision()), (version, revision));
    assert!(!source.can_undo());
}

#[test]
fn a_refused_transaction_leaves_the_version_as_it_was() {
    let mut source = source("<w:p><w:r><w:t>free</w:t></w:r></w:p>");
    let free = paragraphs(source.main())[0];
    let typing = |paragraph, offset, text: &str| Edit::ReplaceText {
        range: EditRange::caret(at(paragraph, offset, Affinity::Before)),
        text: text.to_owned(),
    };
    let backward = Edit::ReplaceText {
        range: EditRange::new(at(free, 3, Affinity::Before), at(free, 1, Affinity::Before)),
        text: String::new(),
    };
    check_refused(&mut source, &[backward], &Refusal::Backward);
    check_refused(
        &mut source,
        &[typing(free, 1, "a\rb")],
        &Refusal::ParagraphBreak,
    );
    check_refused(&mut source, &[typing(free, 9, "a")], &Refusal::OffText);
    let both = [typing(free, 0, "kept?"), typing(free, 99, "no")];
    check_refused(&mut source, &both, &Refusal::OffText);
}

/// The paragraph of the content control of the body of `source`.
fn controlled_paragraph(source: &SourceDocument) -> NodeKey {
    let part = source.main();
    let body = part.children(part.root_element().unwrap()).next().unwrap();
    let control = part
        .children(body)
        .find(|child| part.is(*child, W, "sdt"))
        .unwrap();
    let content = part
        .children(control)
        .find(|child| part.is(*child, W, "sdtContent"))
        .unwrap();
    part.children(content).next().unwrap()
}

#[test]
fn locked_content_and_edits_across_containers_are_refused() {
    let mut source = source(concat!(
        "<w:p><w:r><w:t>free</w:t></w:r></w:p>",
        r#"<w:sdt><w:sdtPr><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent>"#,
        "<w:p><w:r><w:t>locked</w:t></w:r></w:p></w:sdtContent></w:sdt>",
    ));
    let free = paragraphs(source.main())[0];
    let locked = controlled_paragraph(&source);
    let typing = Edit::ReplaceText {
        range: EditRange::caret(at(locked, 2, Affinity::Before)),
        text: "x".to_owned(),
    };
    check_refused(&mut source, &[typing], &Refusal::Locked);
    let across = Edit::ReplaceText {
        range: EditRange::new(
            at(free, 2, Affinity::Before),
            at(locked, 2, Affinity::Before),
        ),
        text: String::new(),
    };
    check_refused(&mut source, &[across], &Refusal::AcrossContainers);
    let join = Edit::MergeParagraphs {
        first: free,
        second: locked,
    };
    check_refused(&mut source, &[join], &Refusal::AcrossContainers);
}

/// A generator of pseudo-random numbers with a fixed seed (xorshift64), so that a failure
/// repeats.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number below `count`.
    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(count).unwrap()).unwrap()
    }

    fn affinity(&mut self) -> Affinity {
        if self.below(2) == 0 {
            Affinity::Before
        } else {
            Affinity::After
        }
    }

    /// A boundary of the characters of `text`.
    fn boundary(&mut self, text: &str) -> usize {
        let boundaries: Vec<usize> = text
            .char_indices()
            .map(|(at, _)| at)
            .chain([text.len()])
            .collect();
        boundaries[self.below(boundaries.len())]
    }

    /// Text to type: none, or one or two pieces with spaces at the edges, tabs, line feeds,
    /// characters that XML escapes and characters of more than one byte.
    fn text(&mut self) -> String {
        const PIECES: [&str; 8] = ["a", "bc", " ", "é", "\t", "\n", "&<", "z "];
        (0..self.below(3))
            .map(|_| PIECES[self.below(PIECES.len())])
            .collect()
    }
}

/// The paragraphs that the random edits expect: their elements and their texts.
struct Model {
    keys: Vec<NodeKey>,
    texts: Vec<String>,
}

impl Model {
    fn of(source: &SourceDocument) -> Self {
        Self {
            keys: paragraphs(source.main()),
            texts: texts(source),
        }
    }

    fn check(&self, source: &SourceDocument) {
        assert_eq!(paragraphs(source.main()), self.keys);
        assert_eq!(texts(source), self.texts);
    }
}

/// Replaces random text of one paragraph of the model.
fn replace_within(seeded: &mut Seeded, source: &mut SourceDocument, model: &mut Model) {
    let index = seeded.below(model.keys.len());
    let text = &model.texts[index];
    let (one, two) = (seeded.boundary(text), seeded.boundary(text));
    let (start, end) = (one.min(two), one.max(two));
    let typed = seeded.text();
    let key = model.keys[index];
    let range = (
        at(key, start, seeded.affinity()),
        at(key, end, seeded.affinity()),
    );
    replace(source, range, &typed).unwrap();
    model.texts[index].replace_range(start..end, &typed);
}

/// Replaces random text from one paragraph of the model to a later one.
fn replace_across(seeded: &mut Seeded, source: &mut SourceDocument, model: &mut Model) {
    let count = model.keys.len();
    let first = seeded.below(count - 1);
    let last = first + 1 + seeded.below(count - 1 - first);
    let start = seeded.boundary(&model.texts[first]);
    let end = seeded.boundary(&model.texts[last]);
    let typed = seeded.text();
    let range = (
        at(model.keys[first], start, seeded.affinity()),
        at(model.keys[last], end, seeded.affinity()),
    );
    replace(source, range, &typed).unwrap();
    let joined = [
        &model.texts[first][..start],
        &typed,
        &model.texts[last][end..],
    ]
    .concat();
    model.texts[first] = joined;
    model.texts.drain(first + 1..=last);
    model.keys.drain(first + 1..=last);
}

/// Splits a random paragraph of the model at a random place.
fn split_random(seeded: &mut Seeded, source: &mut SourceDocument, model: &mut Model) {
    let index = seeded.below(model.keys.len());
    let offset = seeded.boundary(&model.texts[index]);
    let commit = split(source, at(model.keys[index], offset, seeded.affinity()));
    let new = commit.selection.unwrap().start.paragraph;
    let tail = model.texts[index].split_off(offset);
    model.texts.insert(index + 1, tail);
    model.keys.insert(index + 1, new);
}

/// Joins a random paragraph of the model to the one before it.
fn merge_random(seeded: &mut Seeded, source: &mut SourceDocument, model: &mut Model) {
    let index = seeded.below(model.keys.len() - 1);
    merge(source, model.keys[index], model.keys[index + 1]);
    let second = model.texts.remove(index + 1);
    model.texts[index].push_str(&second);
    model.keys.remove(index + 1);
}

/// Makes one random edit on `source` and the model.
fn step(seeded: &mut Seeded, source: &mut SourceDocument, model: &mut Model) {
    let many = model.keys.len() > 1;
    match seeded.below(4) {
        1 if many => replace_across(seeded, source, model),
        2 => split_random(seeded, source, model),
        3 if many => merge_random(seeded, source, model),
        _ => replace_within(seeded, source, model),
    }
}

/// The texts of the paragraphs of the body that a fresh reader reads from `document`.
fn read_again(document: Vec<u8>) -> Vec<String> {
    let bytes = testing::package(document).plain_styles().zip().unwrap();
    let package = Package::open(&bytes, &PackageLimits::default()).unwrap();
    let prepared = PreparedDocx::open(package, &Options::base()).unwrap();
    prepared
        .text_blocks()
        .into_iter()
        .filter_map(|block| match block.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text),
            TextBlockKind::Table { .. } => None,
        })
        .collect()
}

/// A body of four paragraphs of runs, some bold, with tabs and a break.
const RANDOM_BODY: &str = concat!(
    "<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>cd</w:t></w:r></w:p>",
    "<w:p><w:r><w:t xml:space=\"preserve\">e f </w:t><w:tab/><w:t>g</w:t></w:r></w:p>",
    "<w:p/>",
    "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t>hi</w:t><w:br/><w:t>j</w:t></w:r></w:p>",
);

#[test]
fn random_edits_keep_every_paragraph_equal_to_a_fresh_reading() {
    for seed in [0x5EED_0001_u64, 0x5EED_0002, 0x5EED_0003, 0x5EED_0004] {
        let mut seeded = Seeded(seed);
        let mut source = source(RANDOM_BODY);
        let original = source.main().to_bytes();
        let mut model = Model::of(&source);
        for _ in 0..60 {
            step(&mut seeded, &mut source, &mut model);
            model.check(&source);
        }
        let last = source.main().to_bytes();
        assert_eq!(read_again(last.clone()), model.texts, "seed {seed:#x}");
        while source.undo().is_some() {}
        assert_eq!(source.main().to_bytes(), original, "seed {seed:#x}");
        while source.redo().is_some() {}
        assert_eq!(source.main().to_bytes(), last, "seed {seed:#x}");
    }
}

#[test]
fn a_prepared_document_gives_its_source_with_its_styles() {
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"/>"#,
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:next w:val="BodyText"/></w:style>"#,
    );
    let heading =
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#;
    let bytes = testing::package(document(heading))
        .word_part("rStyles", "styles", "styles.xml", "styles", styles)
        .zip()
        .unwrap();
    let package = Package::open(&bytes, &PackageLimits::default()).unwrap();
    let options = Options::base();
    let prepared = PreparedDocx::open(package, &options).unwrap();
    let mut source = prepared.source_document().unwrap();
    assert_eq!(source.markup(), options.markup_mode);
    let heading = paragraphs(source.main())[0];
    split(&mut source, at(heading, 5, Affinity::Before));
    let new = r#"<w:p><w:pPr><w:pStyle w:val="BodyText"/></w:pPr></w:p>"#;
    assert!(body(&source).ends_with(new));
}
