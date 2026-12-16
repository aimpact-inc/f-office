//! Tests of the typed payloads, the comment and the picture in line with the text, and of the
//! operations on whole parts, with the other parts that they change and add.

use f_office_opc::{Limits, write_package};
use f_office_paint::ImageFormat;
use f_office_units::Length;

use super::super::{
    At, Comment, ImageFile, Inline, NewRelationship, Operation, PatchFault, Payload, Position,
    TextFault, TrackChanges, Verb, WholePartFault,
};
use super::{
    CONTENT_TYPES, File, add_xml, address, at, has_part, p, part_text, path, remove_node,
    replace_node, replace_text, texts, with_value,
};
use crate::testing::{WordParts as _, assert_frozen, changed_parts};

/// A comment by Ann on the paragraph at `address`, or on its range `text`.
fn comment(address_text: &str, text: Option<&str>) -> Operation {
    let mut operation = at(Verb::Add, address(address_text));
    operation.text = text.map(str::to_owned);
    operation.payload = Some(Payload::Comment(Comment::new(
        "Ann".to_owned(),
        "Check this.".to_owned(),
    )));
    operation
}

/// An inch, in a length.
fn inches(count: i64) -> Length {
    Length::from_emus(count * 914_400).unwrap()
}

/// A PNG file of `width` by `height` inches at its resolution.
fn png(own: (i64, i64)) -> ImageFile {
    ImageFile::new(
        ImageFormat::Png,
        b"\x89PNG\r\n\x1a\nbytes".to_vec(),
        (inches(own.0), inches(own.1)),
    )
    .unwrap()
}

/// A picture after the paragraph or the table at `address`, of a PNG file of `own` inches, with
/// the size `size` of its drawing.
fn inline(
    address_text: &str,
    own: (i64, i64),
    size: (Option<Length>, Option<Length>),
) -> Operation {
    let mut picture = Inline::new(png(own), "A chart".to_owned());
    (picture.cx, picture.cy) = size;
    let mut operation = at(Verb::Add, address(address_text));
    operation.pos = Some(Position::After);
    operation.payload = Some(Payload::Inline(picture));
    operation
}

/// An operation of `verb` on the whole part `part`.
fn whole(verb: Verb, part: &str, payload: Option<Payload>) -> Operation {
    let mut operation = Operation::new(verb);
    operation.part = Some(part.to_owned());
    operation.payload = payload;
    operation
}

/// An add of the part `part` with the content `value` and a relationship `id` from the main
/// document part.
fn new_part(part: &str, value: &str, id: &str) -> Operation {
    let mut operation = whole(Verb::Add, part, Some(Payload::Value(value.to_owned())));
    operation.rel = Some(NewRelationship::new(
        "word/document.xml".to_owned(),
        id.to_owned(),
    ));
    operation
}

/// A table of one row of one cell with `text`, with a grid, and a paragraph after it.
fn table(text: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>{}"#,
        p(text),
        p("end")
    )
}

#[test]
fn comments_on_a_paragraph_and_adds_the_comments_part() {
    let body = r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Pay now</w:t></w:r></w:p>"#;
    let file = File::new(body);
    let (bytes, blocks) = file.edited_file(&[comment("p1", None)]);
    let main = part_text(&bytes, "word/document.xml");
    assert!(
        main.contains(r#"<w:pPr><w:jc w:val="left"/></w:pPr><w:commentRangeStart w:id="0"/><w:r><w:t>Pay now</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#),
        "{main}"
    );
    let comments = part_text(&bytes, "word/comments.xml");
    assert!(
        comments.contains(r#"<w:comment w:id="0" w:author="Ann"><w:p w14:paraId="00000001"><w:r><w:annotationRef/></w:r><w:r><w:t>Check this.</w:t></w:r></w:p></w:comment>"#),
        "{comments}"
    );
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        relationships.contains(r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>"#)
            && relationships.contains(r#"Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/>"#),
        "{relationships}"
    );
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#)
            && types.contains(r#"<Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/>"#),
        "{types}"
    );
    assert_eq!(texts(&blocks), ["Pay now"]);
}

#[test]
fn comments_on_the_one_match_of_a_range_and_cuts_its_run() {
    let file = File::new(&p("Pay in 30 days now"));
    let (xml, blocks) = file.edited(&[comment("p1", Some("30 days"))]);
    assert!(
        xml.contains(r#"<w:r><w:t xml:space="preserve">Pay in </w:t></w:r><w:commentRangeStart w:id="0"/><w:r><w:t>30 days</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t xml:space="preserve"> now</w:t></w:r>"#),
        "{xml}"
    );
    assert_eq!(texts(&blocks), ["Pay in 30 days now"]);
    let runs =
        "<w:p><w:r><w:t>Pay </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>now</w:t></w:r></w:p>";
    let (xml, _) = File::new(runs).edited(&[comment("p1", Some("now"))]);
    assert!(
        xml.contains(r#"<w:commentRangeStart w:id="0"/><w:r><w:rPr><w:b/></w:rPr><w:t>now</w:t></w:r><w:commentRangeEnd w:id="0"/>"#),
        "{xml}"
    );
    assert_eq!(
        File::new(&p("one")).fault(&[comment("p1", Some("two"))]),
        (Some(0), PatchFault::Text(TextFault::NotFound))
    );
}

#[test]
fn adds_a_comment_to_the_comments_part_with_the_next_id_and_its_fields() {
    let body = format!(
        r#"<w:p><w:commentRangeStart w:id="7"/><w:r><w:t>x</w:t></w:r><w:commentRangeEnd w:id="7"/></w:p>{}"#,
        p("y")
    );
    let held = r#"<w:comment w:id="3" w:author="Bo"><w:p/></w:comment>"#;
    let file = File::with(&body, |builder| {
        builder
            .relationship("word/document.xml", "c", "comments", "comments.xml")
            .part("word/comments.xml", crate::testing::word("comments", held))
    });
    let mut dated = comment("p1", None);
    if let Some(Payload::Comment(fields)) = &mut dated.payload {
        fields.initials = Some("A".to_owned());
        fields.date = Some("2026-12-04T10:00:00Z".to_owned());
    }
    let (bytes, _) = file.edited_file(&[comment("p2", None), dated]);
    let comments = part_text(&bytes, "word/comments.xml");
    assert!(
        comments.contains(r#"<w:comment w:id="8" w:author="Ann">"#)
            && comments.contains(
                r#"<w:comment w:id="9" w:author="Ann" w:date="2026-12-04T10:00:00Z" w:initials="A">"#
            )
            && comments.ends_with("</w:comment></w:comments>"),
        "{comments}"
    );
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(!types.contains("/word/comments.xml"), "{types}");
    assert!(types.contains("/word/commentsExtended.xml"), "{types}");
}

#[test]
fn puts_new_properties_before_the_start_of_a_comment_in_either_order() {
    let file = File::new(&p("text"));
    let properties = add_xml(
        address("p1"),
        Position::Prepend,
        r#"<w:pPr><w:pStyle w:val="Quote"/></w:pPr>"#,
    );
    for operations in [
        [comment("p1", None), properties.clone()],
        [properties.clone(), comment("p1", None)],
    ] {
        let (xml, blocks) = file.edited(&operations);
        assert!(
            xml.contains(
                r#"<w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr><w:commentRangeStart w:id="0"/>"#
            ),
            "{xml}"
        );
        assert_eq!(super::style_at(&blocks, "p1"), Some("Quote"));
    }
}

#[test]
fn refuses_a_comment_without_an_author_or_on_a_table() {
    let file = File::new(&table("a"));
    let mut anonymous = comment("p1", None);
    if let Some(Payload::Comment(fields)) = &mut anonymous.payload {
        fields.author = " ".to_owned();
    }
    assert_eq!(file.fault(&[anonymous]), (Some(0), PatchFault::EmptyAuthor));
    assert!(matches!(
        file.fault(&[comment("t1", None)]),
        (Some(0), PatchFault::WrongKind { .. })
    ));
}

/// The file of two paragraphs with a picture after each, the second one inch wide.
fn two_pictures() -> (Vec<u8>, Vec<crate::TextBlock>) {
    let file = File::new(&format!("{}{}", p("one"), p("two")));
    file.edited_file(&[
        inline("p1", (2, 1), (None, None)),
        inline("p2", (2, 1), (Some(inches(1)), None)),
    ])
}

#[test]
fn adds_pictures_with_their_sizes_ids_and_relationships() {
    let (bytes, blocks) = two_pictures();
    let main = part_text(&bytes, "word/document.xml");
    assert!(
        main.contains(r#"<wp:extent cx="1828800" cy="914400"/><wp:docPr id="1" name="Picture 1" descr="A chart"/>"#),
        "{main}"
    );
    assert!(
        main.contains(r#"<wp:extent cx="914400" cy="457200"/><wp:docPr id="2" name="Picture 2" descr="A chart"/>"#),
        "{main}"
    );
    assert!(main.contains(r#"<a:blip r:embed="rId1"/>"#), "{main}");
    assert!(main.contains(r#"<a:blip r:embed="rId2"/>"#), "{main}");
    assert_eq!(texts(&blocks), ["one", "{PICTURE}", "two", "{PICTURE}"]);
}

#[test]
fn adds_pictures_with_their_parts_and_one_content_type() {
    let (bytes, _) = two_pictures();
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        relationships.contains(r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.png"/>"#),
        "{relationships}"
    );
    assert!(has_part(&bytes, "word/media/image1.png"));
    let types = part_text(&bytes, "[Content_Types].xml");
    assert_eq!(types.matches(r#"Extension="png""#).count(), 1, "{types}");
}

#[test]
fn adds_a_gif_picture_as_a_gif_part_with_its_content_type() {
    let gif = ImageFile::new(
        ImageFormat::Gif,
        b"GIF89a bytes".to_vec(),
        (inches(1), inches(1)),
    )
    .unwrap();
    assert_eq!(gif.format(), ImageFormat::Gif);
    let mut operation = inline("p1", (1, 1), (None, None));
    operation.payload = Some(Payload::Inline(Inline::new(gif, "A GIF".to_owned())));
    let (bytes, blocks) = File::new(&p("one")).edited_file(&[operation]);
    assert!(has_part(&bytes, "word/media/image1.gif"));
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"<Default Extension="gif" ContentType="image/gif"/>"#),
        "{types}"
    );
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        relationships.contains(r#"Target="media/image1.gif""#),
        "{relationships}"
    );
    assert_eq!(texts(&blocks), ["one", "{PICTURE}"]);
}

/// The content types of the test files with the `Default` elements `defaults` before their
/// own.
fn types_with(defaults: &str) -> String {
    super::CONTENT_TYPES.replacen("<Default ", &format!("{defaults}<Default "), 1)
}

#[test]
fn reads_the_first_of_two_defaults_of_the_extension_of_a_picture() {
    let first_png = types_with(concat!(
        r#"<Default Extension="png" ContentType="image/png"/>"#,
        r#"<Default Extension="png" ContentType="image/other"/>"#,
    ));
    let (bytes, _) = File::with_types(&p("one"), &first_png, |builder| builder)
        .edited_file(&[inline("p1", (2, 1), (None, None))]);
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(!types.contains("/word/media/image1.png"), "{types}");
    let other_first = types_with(concat!(
        r#"<Default Extension="png" ContentType="image/other"/>"#,
        r#"<Default Extension="png" ContentType="image/png"/>"#,
    ));
    let (bytes, _) = File::with_types(&p("one"), &other_first, |builder| builder)
        .edited_file(&[inline("p1", (2, 1), (None, None))]);
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"<Override PartName="/word/media/image1.png" ContentType="image/png"/>"#),
        "{types}"
    );
}

#[test]
fn refuses_a_picture_when_the_content_types_part_does_not_read() {
    let file = File::with_types(&p("one"), "<Types", |builder| builder);
    let (_, fault) = file.fault(&[inline("p1", (2, 1), (None, None))]);
    let PatchFault::Part { part, why } = fault else {
        panic!("{fault:?}");
    };
    assert_eq!(part, "[Content_Types].xml");
    assert!(why.starts_with("malformed XML"), "{why}");
}

#[test]
fn adds_a_picture_inside_a_paragraph_at_its_start_or_its_end() {
    let file = File::new(&p("text"));
    let mut first = inline("p1", (1, 1), (None, None));
    first.pos = Some(Position::Prepend);
    let mut last = inline("p1", (1, 1), (None, None));
    last.pos = Some(Position::Append);
    let (_, blocks) = file.edited(&[first]);
    assert_eq!(texts(&blocks), ["{PICTURE}text"]);
    let (_, blocks) = file.edited(&[last]);
    assert_eq!(texts(&blocks), ["text{PICTURE}"]);
}

#[test]
fn makes_a_picture_wider_than_its_column_as_wide_as_the_column() {
    let section = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let file = File::new(&format!("{}{section}", p("one")));
    let (xml, _) = file.edited(&[inline("p1", (10, 5), (None, None))]);
    assert!(
        xml.contains(r#"<wp:extent cx="5943600" cy="2971800"/>"#),
        "{xml}"
    );
    let (xml, _) = file.edited(&[inline("p1", (10, 5), (None, Some(inches(4))))]);
    assert!(
        xml.contains(r#"<wp:extent cx="7315200" cy="3657600"/>"#),
        "{xml}"
    );
}

#[test]
fn refuses_a_picture_without_a_text_that_describes_it_or_at_a_row() {
    let file = File::new(&table("a"));
    let mut nameless = inline("p1", (1, 1), (None, None));
    if let Some(Payload::Inline(picture)) = &mut nameless.payload {
        picture.descr.clear();
    }
    assert_eq!(file.fault(&[nameless]), (Some(0), PatchFault::EmptyDescr));
    assert!(matches!(
        file.fault(&[inline("t1/r1", (1, 1), (None, None))]),
        (Some(0), PatchFault::WrongKind { .. })
    ));
    assert_eq!(
        file.fault(&[inline("p1", (1, 1), (Some(Length::ZERO), None))]),
        (Some(0), PatchFault::ImageSize)
    );
    assert!(
        ImageFile::new(ImageFormat::Bmp, Vec::new(), (inches(1), inches(1))).is_none()
            && ImageFile::new(ImageFormat::Png, Vec::new(), (Length::ZERO, inches(1))).is_none()
    );
}

#[test]
fn adds_a_header_part_with_its_relationship_and_content_type_and_a_reference_to_it() {
    let section = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#;
    let file = File::new(&format!("{}{section}", p("one")));
    let header = crate::testing::word("hdr", &p("Head"));
    let reference = add_xml(
        path("w:document/w:body/w:sectPr"),
        Position::Prepend,
        r#"<w:headerReference w:type="default" r:id="rId9"/>"#,
    );
    let operations = [new_part("word/header1.xml", &header, "rId9"), reference];
    assert!(file.plan(&operations).unwrap().expected.is_none());
    let (bytes, blocks) = file.edited_file(&operations);
    assert_eq!(part_text(&bytes, "word/header1.xml"), header);
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        relationships.contains(r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>"#),
        "{relationships}"
    );
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#),
        "{types}"
    );
    let main = part_text(&bytes, "word/document.xml");
    assert!(
        main.contains(r#"<w:sectPr><w:headerReference w:type="default" r:id="rId9"/><w:pgSz"#),
        "{main}"
    );
    assert_eq!(texts(&blocks), ["one"]);
}

#[test]
fn adds_a_binary_part_with_the_default_content_type_of_its_extension() {
    let file = File::new(&p("one"));
    let mut picture = whole(
        Verb::Add,
        "word/media/logo.png",
        Some(Payload::File(b"\x89PNG\r\n\x1a\nbytes".to_vec())),
    );
    picture.rel = Some(NewRelationship::new(
        "/word/document.xml".to_owned(),
        "rIdLogo".to_owned(),
    ));
    let (bytes, _) = file.edited_file(&[picture]);
    assert!(has_part(&bytes, "word/media/logo.png"));
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"<Default Extension="png" ContentType="image/png"/>"#),
        "{types}"
    );
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        relationships.contains(r#"Id="rIdLogo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/logo.png""#),
        "{relationships}"
    );
}

#[test]
fn refuses_a_new_part_that_is_there_or_whose_name_kind_or_relationship_does_not_fit() {
    let file = File::new(&p("one"));
    let header = crate::testing::word("hdr", &p("Head"));
    let mut stranger = new_part("word/header1.xml", &header, "rId9");
    stranger.rel = Some(NewRelationship::new(
        "word/missing.xml".to_owned(),
        "rId9".to_owned(),
    ));
    let cases = [
        (
            vec![new_part("word/styles.xml", &header, "rId9")],
            0,
            WholePartFault::Exists("word/styles.xml".to_owned()),
        ),
        (
            vec![
                new_part("word/header1.xml", &header, "rId9"),
                new_part("word/header1.xml", &header, "rId10"),
            ],
            1,
            WholePartFault::Exists("word/header1.xml".to_owned()),
        ),
        (
            vec![new_part("word/../header1.xml", &header, "rId9")],
            0,
            WholePartFault::Name("word/../header1.xml".to_owned()),
        ),
        (
            vec![new_part("word/extra.xml", "<extra/>", "rId9")],
            0,
            WholePartFault::UnknownKind("word/extra.xml".to_owned()),
        ),
        (
            vec![new_part("word/header1.xml", &header, "styles")],
            0,
            WholePartFault::RelationshipIdTaken("styles".to_owned()),
        ),
        (
            vec![stranger],
            0,
            WholePartFault::NoRelationshipSource("word/missing.xml".to_owned()),
        ),
    ];
    for (operations, edit, fault) in cases {
        assert_eq!(
            file.fault(&operations),
            (Some(edit), PatchFault::WholePart(fault))
        );
    }
    assert!(matches!(
        file.fault(&[new_part("word/header1.xml", "<w:hdr", "rId9")]),
        (
            Some(0),
            PatchFault::WholePart(WholePartFault::ValueNotXml(_))
        )
    ));
}

#[test]
fn replaces_a_whole_part_and_refuses_another_change_of_it() {
    let file = File::new(&p("one"));
    let styles = crate::testing::word("styles", crate::testing::PLAIN_STYLES);
    let replace = whole(
        Verb::Replace,
        "word/styles.xml",
        Some(Payload::Value(styles.clone())),
    );
    let (bytes, _) = file.edited_file(std::slice::from_ref(&replace));
    assert_eq!(part_text(&bytes, "word/styles.xml"), styles);
    let mut rename = replace_node(
        path("w:styles/w:style[@w:styleId='Quote']/w:name/@w:val"),
        Some("Quote"),
        "Intense Quote",
    );
    rename.part = Some("word/styles.xml".to_owned());
    assert_eq!(
        file.fault(&[replace.clone(), rename]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
    assert_eq!(
        file.fault(&[replace.clone(), replace]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
    assert_eq!(
        file.fault(&[whole(
            Verb::Replace,
            "word/missing.xml",
            Some(Payload::Value("<x/>".to_owned()))
        )]),
        (
            Some(0),
            PatchFault::NoSuchPart("word/missing.xml".to_owned())
        )
    );
    // A replace of the main document part as a whole leaves the blocks unknown, and no range
    // of its text can change with it.
    let main = crate::testing::word("document", &format!("<w:body>{}</w:body>", p("new")));
    let replace_main = whole(
        Verb::Replace,
        "word/document.xml",
        Some(Payload::Value(main)),
    );
    assert!(
        file.plan(std::slice::from_ref(&replace_main))
            .unwrap()
            .expected
            .is_none()
    );
    assert_eq!(
        file.fault(&[replace_main, replace_text("p1", "one", "two")]),
        (Some(1), PatchFault::Overlap { other: 0 })
    );
}

#[test]
fn removes_a_part_with_its_own_relationships_and_the_package_relationship_to_it() {
    let file = File::with(&p("one"), |builder| {
        builder
            .word_part("rIdHeader", "header", "header1.xml", "hdr", &p("head"))
            .relationship("word/header1.xml", "rId1", "image", "media/logo.png")
            .part("word/media/logo.png", [1_u8, 2])
            .relationship("", "rIdTop", "header", "word/header1.xml")
    });
    let (bytes, _) = file.edited_file(&[whole(Verb::Remove, "word/header1.xml", None)]);
    assert!(!has_part(&bytes, "word/header1.xml"));
    assert!(!has_part(&bytes, "word/_rels/header1.xml.rels"));
    assert!(has_part(&bytes, "word/media/logo.png"));
    let package = part_text(&bytes, "_rels/.rels");
    assert!(!package.contains("rIdTop"), "{package}");
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(!relationships.contains("rIdHeader"), "{relationships}");
}

#[test]
fn removes_a_part_with_its_content_type_and_the_relationships_to_it() {
    let file = File::new(&p("one"));
    let (bytes, blocks) = file.edited_file(&[whole(Verb::Remove, "word/styles.xml", None)]);
    assert!(!has_part(&bytes, "word/styles.xml"));
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(!types.contains("/word/styles.xml"), "{types}");
    assert!(types.contains("/word/document.xml"), "{types}");
    let relationships = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(!relationships.contains("styles.xml"), "{relationships}");
    assert_eq!(texts(&blocks), ["one"]);
    assert_eq!(
        file.fault(&[whole(Verb::Remove, "word/missing.xml", None)]),
        (
            Some(0),
            PatchFault::NoSuchPart("word/missing.xml".to_owned())
        )
    );
    assert_eq!(
        file.fault(&[with_value(
            whole(Verb::Remove, "word/styles.xml", None),
            "<x/>"
        )]),
        (
            Some(0),
            PatchFault::Shape(super::super::ShapeFault::ContentOnRemove)
        )
    );
}

#[test]
fn adds_an_inline_svg_in_word_dual_form_and_lays_out_vectors_with_png_fallback() {
    fn count_leaves(items: &[f_office_paint::Item], paths: &mut usize, images: &mut usize) {
        for item in items {
            match item {
                f_office_paint::Item::Path(_) => *paths += 1,
                f_office_paint::Item::Image(_) => *images += 1,
                f_office_paint::Item::Group(group) => count_leaves(&group.items, paths, images),
                _ => {}
            }
        }
    }

    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">
        <rect x="0" y="0" width="100" height="100" fill="#1A73E8"/>
        <circle cx="50" cy="50" r="30" fill="#188038"/>
    </svg>"##;
    let fallback_png = b"\x89PNG\r\n\x1a\nfallback".to_vec();
    let image =
        ImageFile::new_svg(svg.to_vec(), fallback_png.clone(), (inches(2), inches(2))).unwrap();
    let mut op = at(Verb::Add, address("p1"));
    op.pos = Some(Position::After);
    op.payload = Some(Payload::Inline(Inline::new(image, "Diagram".to_owned())));
    let file = File::new(&p("one"));
    let (bytes, _) = file.edited_file(&[op]);
    assert!(has_part(&bytes, "word/media/image1.png"));
    assert!(has_part(&bytes, "word/media/image1.svg"));
    let types = part_text(&bytes, "[Content_Types].xml");
    assert!(
        types.contains(r#"Extension="svg" ContentType="image/svg+xml""#),
        "{types}"
    );
    let main = part_text(&bytes, "word/document.xml");
    assert!(main.contains("asvg:svgBlip"), "{main}");
    let rels = part_text(&bytes, "word/_rels/document.xml.rels");
    assert!(
        rels.contains("media/image1.png") && rels.contains("media/image1.svg"),
        "{rels}"
    );

    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let fonts = f_office_fonts::FontDb::new();
    let art = crate::ArtPictures::default();
    let list = crate::layout_lines(&pkg, (&fonts, &art), &crate::Options::default())
        .unwrap()
        .value
        .list;
    let (mut paths, mut images) = (0, 0);
    count_leaves(list.pages()[0].items(), &mut paths, &mut images);
    assert_eq!((paths, images), (2, 0));

    // When the SVG uses an unsupported filter, layout falls back cleanly to the paired PNG.
    let filtered = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
        <defs><filter id="b"><feGaussianBlur stdDeviation="3"/></filter></defs>
        <circle cx="50" cy="50" r="30" fill="#1A73E8" filter="url(#b)"/>
    </svg>"##;
    let fallback_img =
        ImageFile::new_svg(filtered.to_vec(), fallback_png, (inches(2), inches(2))).unwrap();
    let mut op2 = at(Verb::Add, address("p1"));
    op2.pos = Some(Position::After);
    op2.payload = Some(Payload::Inline(Inline::new(
        fallback_img,
        "Filtered".to_owned(),
    )));
    let (bytes2, _) = file.edited_file(&[op2]);
    let pkg2 = f_office_opc::Package::open(&bytes2, &f_office_opc::Limits::default()).unwrap();
    let list2 = crate::layout_lines(&pkg2, (&fonts, &art), &crate::Options::default())
        .unwrap()
        .value
        .list;
    let (mut paths2, mut images2) = (0, 0);
    count_leaves(list2.pages()[0].items(), &mut paths2, &mut images2);
    assert_eq!((paths2, images2), (0, 1));
}

#[test]
fn an_svg_text_that_cannot_be_placed_warns_in_the_part_that_holds_the_picture() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">
        <rect x="0" y="0" width="100" height="100" fill="#1A73E8"/>
        <text x="10" y="50" font-size="20" transform="scale(1e400)">Far</text>
    </svg>"##;
    let fallback_png = b"\x89PNG\r\n\x1a\nfallback".to_vec();
    let image = ImageFile::new_svg(svg.to_vec(), fallback_png, (inches(2), inches(2))).unwrap();
    let mut op = at(Verb::Add, address("p1"));
    op.pos = Some(Position::After);
    op.payload = Some(Payload::Inline(Inline::new(image, "Diagram".to_owned())));
    let (bytes, _) = File::new(&p("one")).edited_file(&[op]);
    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let fonts = f_office_fonts::FontDb::new();
    let art = crate::ArtPictures::default();
    let warnings = crate::layout_lines(&pkg, (&fonts, &art), &crate::Options::default())
        .unwrap()
        .warnings;
    let warning = crate::Warning::Svg {
        part: f_office_warnings::Name::new("word/document.xml"),
        warning: crate::SvgWarning::TextNotPlaced,
    };
    assert_eq!(warnings.count(&warning), 1);
    assert_eq!(warning.kind(), "svg-text-not-placed");
    assert_eq!(warning.omission_class(), Some("drawing-detail-skipped"));
}

/// A file whose main document part does not parse, with a header that the main part names: a
/// paragraph "head" and a paragraph that is an insertion. Its body has no blocks.
fn broken_main() -> File {
    let document =
        crate::testing::word("document", "<w:body><w:p><w:r><w:t>x</w:t></w:r></w:body>");
    let bytes = crate::testing::package(document)
        .part("[Content_Types].xml", CONTENT_TYPES)
        .word_part(
            "rIdHeader",
            "header",
            "header1.xml",
            "hdr",
            &format!(
                r#"{}<w:p><w:ins w:id="1" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#,
                p("head")
            ),
        )
        .zip()
        .unwrap();
    File {
        bytes,
        blocks: Vec::new(),
    }
}

/// A replace of the text of the header of [`broken_main`].
fn header_text() -> Operation {
    let mut operation = replace_node(path("w:hdr/w:p[1]/w:r/w:t/text()"), Some("head"), "top");
    operation.part = Some("word/header1.xml".to_owned());
    operation
}

/// Each list of operations on [`broken_main`]: what it does, whether it tracks its changes,
/// and the list.
fn broken_main_edits() -> Vec<(&'static str, bool, Vec<Operation>)> {
    let mut accept_header = Operation::new(Verb::Accept);
    accept_header.at = Some(At::AllRevisions);
    accept_header.part = Some("word/header1.xml".to_owned());
    vec![
        (
            "a replace of the whole main part",
            false,
            vec![whole(
                Verb::Replace,
                "word/document.xml",
                Some(Payload::Value(crate::testing::word(
                    "document",
                    &format!("<w:body>{}</w:body>", p("fixed")),
                ))),
            )],
        ),
        (
            "a replace of a node of the header",
            false,
            vec![header_text()],
        ),
        (
            "a tracked replace of a node of the header",
            true,
            vec![header_text()],
        ),
        (
            "an accept of every revision of the header",
            false,
            vec![accept_header],
        ),
        (
            "an add of a part that the main part names",
            false,
            vec![new_part(
                "word/footer1.xml",
                &crate::testing::word("ftr", &p("foot")),
                "rIdFooter",
            )],
        ),
        (
            "a removal of the header",
            false,
            vec![whole(Verb::Remove, "word/header1.xml", None)],
        ),
        (
            "a replace of text of the main part",
            false,
            vec![replace_text("p1", "x", "y")],
        ),
        (
            "a removal of a node of the main part by its path",
            false,
            vec![remove_node(path("w:document/w:body/w:p"), None)],
        ),
    ]
}

#[test]
fn edits_the_named_parts_of_a_file_whose_main_part_does_not_parse_as_frozen() {
    let file = broken_main();
    let expected: Vec<(&str, &str)> = vec![
        (
            "a replace of the whole main part",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">fixed</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "a replace of a node of the header",
            r#"word/header1.xml = <w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:p><w:r><w:t xml:space="preserve">top</w:t></w:r></w:p><w:p><w:ins w:id="1" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins></w:p></w:hdr>"#,
        ),
        (
            "a tracked replace of a node of the header",
            r#"fault of Some(0): MainPart("the main document part does not parse")"#,
        ),
        (
            "an accept of every revision of the header",
            r#"word/header1.xml = <w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:p><w:r><w:t xml:space="preserve">head</w:t></w:r></w:p><w:p><w:r><w:t>new</w:t></w:r></w:p></w:hdr>"#,
        ),
        (
            "an add of a part that the main part names",
            concat!(
                r#"[Content_Types].xml = <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
                "\n  ",
                r#"word/_rels/document.xml.rels = <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdHeader" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdFooter" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#,
                "\n  ",
                r#"word/footer1.xml = <w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:p><w:r><w:t xml:space="preserve">foot</w:t></w:r></w:p></w:ftr>"#,
            ),
        ),
        (
            "a removal of the header",
            concat!(
                r#"word/_rels/document.xml.rels = <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#,
                "\n  ",
                "-word/header1.xml",
            ),
        ),
        (
            "a replace of text of the main part",
            r#"fault of None: MainPart("malformed XML: ill-formed document: expected `</w:p>`, but `</w:body>` was found")"#,
        ),
        (
            "a removal of a node of the main part by its path",
            r#"fault of None: MainPart("malformed XML: ill-formed document: expected `</w:p>`, but `</w:body>` was found")"#,
        ),
    ];
    let found: Vec<(&str, String)> = broken_main_edits()
        .into_iter()
        .map(|(name, tracked, operations)| {
            let planned = if tracked {
                file.plan_tracked(&operations, TrackChanges::new("Ann".to_owned()))
            } else {
                file.plan(&operations)
            };
            let outcome = match planned {
                Ok(planned) => changed_parts(
                    &file.bytes,
                    &write_package(&file.bytes, &planned.part_changes(), &Limits::default())
                        .unwrap(),
                )
                .unwrap(),
                Err(error) => format!("fault of {:?}: {:?}", error.edit, error.fault),
            };
            (name, outcome)
        })
        .collect();
    assert_frozen(&found, &expected);
}
