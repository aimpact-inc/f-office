//! Tests that the two frontends of editing write the same XML: an edit list through
//! [`super::super::apply`] and the edits of the source of the document ([`SourceDocument`]) give
//! the same main document part, the same relationships of it and the same content types, for a
//! text edit, a picture, a hyperlink and a tracked text edit.

use std::ops::Range;

use f_office_docx::testing::{self, WordParts as _};
use f_office_opc::Limits;

use super::super::{
    EditLimits, EditOptions, Inline, Operation, Payload, Position, TrackChanges, Verb,
};
use super::{blocks_of, part, png_file, replace_text, target};
use crate::transaction::{Affinity, Edit, EditPosition, EditRange, HistoryMode, NodeKey};
use crate::{Length, LinkTarget, Options, PreparedDocument, Target};

/// The parts that both frontends must write alike.
const COMPARED: [&str; 3] = [
    "word/document.xml",
    "word/_rels/document.xml.rels",
    "[Content_Types].xml",
];

/// The one paragraph of the test document.
const PARAGRAPH: &str = "<w:p><w:r><w:t>Hello world</w:t></w:r></w:p>";

/// The revision author of the tracked edits.
const AUTHOR: &str = "Alice";

/// The content types part of the test document.
const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;

/// The test document: [`PARAGRAPH`] with a content types part and a styles part, and a settings
/// part that holds `settings` when it is given.
fn original(settings: Option<&str>) -> Vec<u8> {
    let builder = testing::docx(PARAGRAPH)
        .plain_styles()
        .part("[Content_Types].xml", TYPES);
    let builder = match settings {
        Some(content) => builder.word_part(
            "rIdSettings",
            "settings",
            "settings.xml",
            "settings",
            content,
        ),
        None => builder,
    };
    builder.zip().unwrap()
}

/// The file `original` after the edit list `operations` with the options `options`.
fn by_list(original: &[u8], operations: &[Operation], options: &EditOptions) -> Vec<u8> {
    super::super::apply(
        original,
        &blocks_of(original),
        operations,
        Target::default(),
        options,
    )
    .unwrap()
    .value
    .docx
}

/// The file `original` after the edits that `edits` gives for the key of its first paragraph,
/// made on its source by the revision author `author` in one transaction.
fn by_source(
    original: &[u8],
    author: Option<&str>,
    edits: impl FnOnce(NodeKey) -> Vec<Edit>,
) -> Vec<u8> {
    let mut source = PreparedDocument::open(original, &Options::base())
        .unwrap()
        .source_document()
        .unwrap();
    source.set_revision_author(author.map(str::to_owned));
    let edits = edits(source.paragraphs()[0]);
    source.apply(&edits, None, HistoryMode::New).unwrap();
    source.write_package(original, &Limits::default()).unwrap()
}

/// Checks that the files `listed` and `edited` hold the same [`COMPARED`] parts, and that the
/// main document part of both holds `written`, so that no test passes on an edit that changed
/// nothing.
#[track_caller]
fn assert_same_parts(listed: &[u8], edited: &[u8], written: &str) {
    for name in COMPARED {
        let by_list = String::from_utf8(part(listed, name)).unwrap();
        let by_source = String::from_utf8(part(edited, name)).unwrap();
        assert_eq!(by_list, by_source, "{name}");
    }
    let main = String::from_utf8(part(listed, "word/document.xml")).unwrap();
    assert!(main.contains(written), "{main}");
}

/// The range of the bytes `bytes` of the text of `paragraph`.
fn range(paragraph: NodeKey, bytes: Range<usize>) -> EditRange {
    EditRange::new(
        EditPosition::new(paragraph, bytes.start, Affinity::After),
        EditPosition::new(paragraph, bytes.end, Affinity::Before),
    )
}

#[test]
fn a_text_edit_writes_the_same_parts_by_list_and_by_source() {
    let original = original(None);
    let listed = by_list(
        &original,
        &[replace_text("p1", "world", "there")],
        &EditOptions::default(),
    );
    let edited = by_source(&original, None, |paragraph| {
        vec![Edit::ReplaceText {
            range: range(paragraph, 6..11),
            text: "there".to_owned(),
        }]
    });
    assert_same_parts(&listed, &edited, "there");
}

#[test]
fn a_picture_writes_the_same_parts_by_list_and_by_source() {
    let original = original(None);
    let image = super::super::image_file(png_file(192, 96), &EditLimits::default()).unwrap();
    let mut picture = Inline::new(image, "A chart".to_owned());
    picture.cx = Length::from_emus(914_400);
    picture.cy = Length::from_emus(457_200);
    let mut operation = Operation::new(Verb::Add);
    operation.at = Some(target("p1"));
    operation.pos = Some(Position::Append);
    operation.payload = Some(Payload::Inline(picture.clone()));
    let listed = by_list(&original, &[operation], &EditOptions::default());
    let edited = by_source(&original, None, |paragraph| {
        vec![Edit::InsertPicture {
            at: EditPosition::new(paragraph, 11, Affinity::Before),
            picture,
        }]
    });
    assert_same_parts(&listed, &edited, r#"descr="A chart""#);
}

#[test]
fn a_hyperlink_writes_the_same_parts_by_list_and_by_source() {
    let original = original(None);
    let linked = r#"<w:p><w:r><w:t xml:space="preserve">Hello </w:t></w:r><w:hyperlink r:id="rId1" w:history="1"><w:r><w:t>world</w:t></w:r></w:hyperlink></w:p>"#;
    let mut paragraph = Operation::new(Verb::Replace);
    paragraph.at = Some(target("w:document/w:body/w:p[1]"));
    paragraph.expect = Some(PARAGRAPH.to_owned());
    paragraph.payload = Some(Payload::Value(linked.to_owned()));
    let mut relationship = Operation::new(Verb::Add);
    relationship.part = Some("word/_rels/document.xml.rels".to_owned());
    relationship.at = Some(target("Relationships"));
    relationship.pos = Some(Position::Append);
    relationship.payload = Some(Payload::Value(
        r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/>"#
            .to_owned(),
    ));
    let listed = by_list(
        &original,
        &[paragraph, relationship],
        &EditOptions::default(),
    );
    let edited = by_source(&original, None, |paragraph| {
        vec![Edit::SetHyperlink {
            range: range(paragraph, 6..11),
            target: LinkTarget::External("https://example.com/".to_owned()),
            style: None,
            tooltip: None,
        }]
    });
    assert_same_parts(&listed, &edited, "<w:hyperlink");
}

#[test]
fn a_tracked_text_edit_writes_the_same_parts_by_list_and_by_source() {
    let original = original(Some("<w:trackRevisions/>"));
    let mut options = EditOptions::default();
    options.track_changes = Some(TrackChanges::new(AUTHOR.to_owned()));
    let listed = by_list(&original, &[replace_text("p1", "world", "there")], &options);
    let edited = by_source(&original, Some(AUTHOR), |paragraph| {
        vec![Edit::ReplaceText {
            range: range(paragraph, 6..11),
            text: "there".to_owned(),
        }]
    });
    assert_same_parts(&listed, &edited, "<w:delText>world</w:delText>");
}
