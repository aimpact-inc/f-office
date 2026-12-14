//! Tests of the reference layer of the package check, on small DOCX packages: a valid document
//! has no finding, and each fault gives its finding at its part and path.

use f_office_opc::{Limits, Package};

use super::{ReferenceFindingKind as Kind, check_references};
use crate::ns;
use crate::testing::{Builder, DOCUMENT, Replaced as _, WordParts as _, package, word};

/// One finding as a test compares it: its part, its path and its kind.
type Found = (String, Option<String>, Kind);

/// A drawing whose `wp:docPr` has the `id` `id` and whose picture names the relationship `pic`.
fn drawing(id: u32) -> String {
    format!(
        r#"<w:drawing><wp:inline xmlns:wp="{wp}" xmlns:a="{a}"><wp:docPr id="{id}" name="d"/><a:graphic><a:graphicData><a:blip r:embed="pic"/></a:graphicData></a:graphic></wp:inline></w:drawing>"#,
        wp = ns::WP,
        a = ns::A,
    )
}

/// The body of the valid document: a styled paragraph in a list with a bookmark, a comment and
/// a hyperlink, a paragraph with a drawing, one with alternate content whose fallback repeats
/// its choice, and a section with a header.
fn body() -> String {
    let first = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:bookmarkStart w:id="0" w:name="a"/><w:commentRangeStart w:id="0"/><w:r><w:t>a</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:bookmarkEnd w:id="0"/><w:hyperlink r:id="link"><w:r><w:t>b</w:t></w:r></w:hyperlink></w:p>"#;
    let second = format!(
        r#"<w:p><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r>{}</w:r></w:p>"#,
        drawing(1)
    );
    let third = format!(
        r#"<w:p><w:r><mc:AlternateContent xmlns:mc="{mc}"><mc:Choice Requires="wps">{choice}</mc:Choice><mc:Fallback><w:pPr><w:pStyle w:val="Fallback"/></w:pPr>{fallback}</mc:Fallback></mc:AlternateContent></w:r></w:p>"#,
        mc = ns::MC,
        choice = drawing(2),
        fallback = drawing(2),
    );
    let section = r#"<w:sectPr><w:headerReference w:type="default" r:id="head"/></w:sectPr>"#;
    format!("<w:body>{first}{second}{third}{section}</w:body>")
}

/// A valid document with the main document part `document`: its styles, numbering, comments,
/// a header with a bookmark of its own, a picture and a hyperlink outside the package.
fn valid_with(document: &str) -> Builder {
    package(word("document", document))
        .word_part(
            "s",
            "styles",
            "styles.xml",
            "styles",
            r#"<w:style w:type="paragraph" w:styleId="Heading1"/>"#,
        )
        .word_part(
            "n",
            "numbering",
            "numbering.xml",
            "numbering",
            r#"<w:abstractNum w:abstractNumId="0"/><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        )
        .word_part(
            "c",
            "comments",
            "comments.xml",
            "comments",
            r#"<w:comment w:id="0"><w:p/></w:comment>"#,
        )
        .word_part(
            "head",
            "header",
            "header1.xml",
            "hdr",
            r#"<w:p><w:bookmarkStart w:id="1" w:name="b"/><w:bookmarkEnd w:id="1"/></w:p>"#,
        )
        .relationship(DOCUMENT, "foot", "footer", "header1.xml")
        .relationship(DOCUMENT, "pic", "image", "media/a.png")
        .part("word/media/a.png", "png")
        .external_relationship(DOCUMENT, "link", "hyperlink", "https://example.com")
}

/// The findings of the package of `builder`.
fn found_in(builder: Builder) -> Vec<Found> {
    let package = Package::open(&builder.zip().unwrap(), &Limits::default()).unwrap();
    (check_references(&package).unwrap().into_iter())
        .map(|finding| (finding.part, finding.path, finding.kind))
        .collect()
}

/// The findings of the valid document whose body has `from` replaced by `to`.
fn found_with(from: &str, to: &str) -> Vec<Found> {
    found_in(valid_with(&body().replaced(from, to)))
}

/// A finding of `kind` in `part` at `path`.
fn at(part: &str, path: &str, kind: Kind) -> Found {
    (part.to_owned(), Some(path.to_owned()), kind)
}

/// A finding of `kind` in the main document part at `path`.
fn in_document(path: &str, kind: Kind) -> Found {
    at(DOCUMENT, path, kind)
}

/// The path of the first paragraph's element `rest`.
fn first(rest: &str) -> String {
    format!("w:document/w:body/w:p[1]/{rest}")
}

#[test]
fn a_valid_document_has_no_finding() {
    assert_eq!(found_in(valid_with(&body())), []);
}

#[test]
fn finds_a_reference_to_a_relationship_that_its_part_does_not_have() {
    assert_eq!(
        found_with(r#"r:id="link""#, r#"r:id="nothing""#),
        [in_document(&first("w:hyperlink"), Kind::NoSuchRelationship)]
    );
}

#[test]
fn finds_a_reference_to_a_relationship_of_a_type_that_does_not_fit() {
    assert_eq!(
        found_with(r#"r:id="head""#, r#"r:id="foot""#),
        [in_document(
            "w:document/w:body/w:sectPr/w:headerReference",
            Kind::RelationshipTypeMismatch
        )]
    );
}

#[test]
fn checks_the_relationships_in_a_fallback_too() {
    let found = found_with(
        "<mc:Fallback>",
        r#"<mc:Fallback><w:hyperlink r:id="none"/>"#,
    );
    assert_eq!(
        found,
        [in_document(
            "w:document/w:body/w:p[3]/w:r/mc:AlternateContent/mc:Fallback/w:hyperlink",
            Kind::NoSuchRelationship
        )]
    );
}

#[test]
fn finds_a_comment_range_element_that_names_no_comment() {
    let found = found_with(
        r#"<w:commentReference w:id="0"/>"#,
        r#"<w:commentReference w:id="7"/>"#,
    );
    assert_eq!(
        found,
        [in_document(
            &first("w:r[2]/w:commentReference"),
            Kind::NoSuchComment
        )]
    );
}

#[test]
fn finds_references_to_parts_that_the_document_lacks() {
    let document = body();
    let builder = package(word("document", &document))
        .relationship(DOCUMENT, "head", "header", "header1.xml")
        .part("word/header1.xml", word("hdr", ""))
        .relationship(DOCUMENT, "pic", "image", "media/a.png")
        .part("word/media/a.png", "png")
        .external_relationship(DOCUMENT, "link", "hyperlink", "https://example.com");
    let kinds: Vec<Kind> = (found_in(builder).into_iter())
        .map(|(_, _, kind)| kind)
        .collect();
    assert_eq!(
        kinds,
        [
            Kind::NoSuchStyle,
            Kind::NoSuchNumbering,
            Kind::NoSuchComment,
            Kind::NoSuchComment,
            Kind::NoSuchComment,
        ]
    );
}

#[test]
fn finds_a_comment_range_without_an_end_and_one_without_a_start() {
    let found = found_with(
        r#"<w:commentRangeEnd w:id="0"/>"#,
        r#"<w:commentRangeEnd w:id="9"/>"#,
    );
    assert_eq!(
        found,
        [
            in_document(&first("w:commentRangeEnd"), Kind::NoSuchComment),
            in_document(&first("w:commentRangeStart"), Kind::CommentRangeUnpaired),
            in_document(&first("w:commentRangeEnd"), Kind::CommentRangeUnpaired),
        ]
    );
}

#[test]
fn finds_a_list_without_a_num() {
    assert_eq!(
        found_with(r#"<w:numId w:val="1"/>"#, r#"<w:numId w:val="4"/>"#),
        [in_document(
            &first("w:pPr/w:numPr/w:numId"),
            Kind::NoSuchNumbering
        )]
    );
}

#[test]
fn finds_a_style_that_the_styles_part_does_not_define() {
    assert_eq!(
        found_with(
            r#"<w:pStyle w:val="Heading1"/>"#,
            r#"<w:pStyle w:val="Missing"/>"#
        ),
        [in_document(&first("w:pPr/w:pStyle"), Kind::NoSuchStyle)]
    );
}

#[test]
fn finds_a_drawing_whose_id_an_earlier_one_has_and_not_one_in_a_fallback() {
    assert_eq!(
        found_with(r#"id="1" name="d""#, r#"id="2" name="d""#),
        [in_document(
            "w:document/w:body/w:p[3]/w:r/mc:AlternateContent/mc:Choice/w:drawing/wp:inline/wp:docPr",
            Kind::DuplicateDrawingId
        )]
    );
}

#[test]
fn finds_a_bookmark_whose_id_a_bookmark_of_another_part_has() {
    let found = found_with(
        r#"<w:bookmarkStart w:id="0" w:name="a"/>"#,
        r#"<w:bookmarkStart w:id="1" w:name="a"/>"#,
    );
    assert_eq!(
        found,
        [at(
            "word/header1.xml",
            "w:hdr/w:p/w:bookmarkStart",
            Kind::DuplicateBookmarkId
        )]
    );
}

#[test]
fn finds_a_part_that_does_not_read_as_xml() {
    let mut entries = valid_with(&body()).entries();
    for (name, bytes) in &mut entries {
        if name == "word/header1.xml" {
            *bytes = b"<w:hdr>".to_vec();
        }
    }
    let package =
        Package::open(&crate::testing::zip(entries).unwrap(), &Limits::default()).unwrap();
    let found: Vec<Found> = (check_references(&package).unwrap().into_iter())
        .map(|finding| (finding.part, finding.path, finding.kind))
        .collect();
    assert_eq!(found, [("word/header1.xml".to_owned(), None, Kind::NotXml)]);
}

#[test]
fn a_package_without_a_main_document_has_no_finding_here() {
    let builder = Builder::default().part(DOCUMENT, word("document", "<w:body/>"));
    assert_eq!(found_in(builder), []);
}

#[test]
fn names_each_kind() {
    let kinds = [
        (Kind::NotXml, "not-xml"),
        (Kind::NoSuchRelationship, "no-such-relationship"),
        (Kind::RelationshipTypeMismatch, "relationship-type-mismatch"),
        (Kind::NoSuchComment, "no-such-comment"),
        (Kind::NoSuchNote, "no-such-note"),
        (Kind::CommentRangeUnpaired, "comment-range-unpaired"),
        (Kind::NoSuchNumbering, "no-such-numbering"),
        (Kind::NoSuchStyle, "no-such-style"),
        (Kind::DuplicateDrawingId, "duplicate-drawing-id"),
        (Kind::DuplicateBookmarkId, "duplicate-bookmark-id"),
    ];
    for (kind, name) in kinds {
        assert_eq!(kind.name(), name);
    }
}
