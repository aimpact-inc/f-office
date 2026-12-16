//! Tests of the edits of breaks, hyperlinks, pictures and sections: a page break in a run of its
//! own; a hyperlink made of a range with its relationship, one with the tip that its edit names,
//! and one removed with its relationship, which a written package keeps while another
//! hyperlink names it; a picture with its file, relationship and content type, also a WebP file that
//! the display list has no format for; and the page setup of a section in the order of the
//! schema.

use f_office_opc::{Limits, Package};
use f_office_units::Length;

use super::super::{
    BlockChange, BreakKind, Edit, EditPosition, EditRange, PageOrientation, SectionProperty,
    SectionStart, SourceDocument,
};
use super::package::{all_paragraphs, apply_checked, body, part_text, section, word_package};
use crate::LinkTarget;
use crate::patch::{ImageFile, Inline};
use crate::testing::DOCUMENT;
use crate::text_source::Affinity;
use f_office_paint::ImageFormat;

#[test]
fn a_page_break_goes_in_a_run_of_its_own_with_the_run_s_properties() {
    let original = word_package(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>onetwo</w:t></w:r></w:p>",
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertBreak {
            at: EditPosition::new(paragraph, 3, Affinity::After),
            kind: BreakKind::Page,
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>one</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:br w:type="page"/></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>two</w:t></w:r></w:p>"#,
        )
    );
    let paragraph = all_paragraphs(&applied.source)[0];
    assert_eq!(applied.source.text(paragraph).unwrap().text(), "one\ntwo");
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(EditPosition::new(
            paragraph,
            4,
            Affinity::Before
        )))
    );
}

#[test]
fn a_hyperlink_of_a_range_adds_its_relationship_and_styles_its_runs() {
    let original = word_package(
        "<w:p><w:r><w:t>see the site now</w:t></w:r></w:p>",
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::SetHyperlink {
            range: EditRange::new(
                EditPosition::new(paragraph, 4, Affinity::After),
                EditPosition::new(paragraph, 12, Affinity::Before),
            ),
            target: LinkTarget::External("https://example.com/".to_owned()),
            style: Some("Hyperlink".to_owned()),
            tooltip: None,
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">see </w:t></w:r>"#,
            r#"<w:hyperlink r:id="rId1" w:history="1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>the site</w:t></w:r></w:hyperlink>"#,
            r#"<w:r><w:t xml:space="preserve"> now</w:t></w:r></w:p>"#,
        )
    );
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains(concat!(
        r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" "#,
        r#"Target="https://example.com/" TargetMode="External"/>"#,
    )));
}

#[test]
fn a_hyperlink_shows_the_tip_that_its_edit_names_and_no_other() {
    let original = word_package(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">see </w:t></w:r><w:hyperlink r:id="rIdLink" w:tooltip="Old tip" w:history="1">"#,
            r#"<w:r><w:t>the site</w:t></w:r></w:hyperlink></w:p>"#,
        ),
        |builder| {
            builder.external_relationship(DOCUMENT, "rIdLink", "hyperlink", "https://example.com/")
        },
    );
    let link = |source: &SourceDocument, tooltip: Option<&str>| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::SetHyperlink {
            range: EditRange::new(
                EditPosition::new(paragraph, 4, Affinity::After),
                EditPosition::new(paragraph, 12, Affinity::Before),
            ),
            target: LinkTarget::External("https://example.org/".to_owned()),
            style: None,
            tooltip: tooltip.map(str::to_owned),
        }]
    };
    let tipped = apply_checked(&original, |source| link(source, Some("The plan")));
    let tipped_body = body(&tipped.source);
    assert!(
        tipped_body.contains(r#"w:tooltip="The plan""#) && !tipped_body.contains("Old tip"),
        "{tipped_body}"
    );
    let untipped = apply_checked(&original, |source| link(source, None));
    let untipped_body = body(&untipped.source);
    assert!(!untipped_body.contains("w:tooltip"), "{untipped_body}");
}

#[test]
fn a_removed_hyperlink_keeps_its_text_and_releases_its_relationship() {
    let original = word_package(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">see </w:t></w:r><w:hyperlink r:id="rIdLink" w:history="1">"#,
            r#"<w:r><w:rPr><w:rStyle w:val="Hyperlink"/><w:b/></w:rPr><w:t>the site</w:t></w:r></w:hyperlink></w:p>"#,
        ),
        |builder| {
            builder.external_relationship(DOCUMENT, "rIdLink", "hyperlink", "https://example.com/")
        },
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        let caret = EditPosition::new(paragraph, 6, Affinity::Before);
        vec![Edit::RemoveHyperlink {
            range: EditRange::caret(caret),
            style: Some("Hyperlink".to_owned()),
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">see </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>the site</w:t></w:r></w:p>"#,
        )
    );
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(!relationships.contains("rIdLink"));
    // The edit changes no part beside the main part: the package writer leaves the
    // relationship out.
    assert_eq!(applied.source.changed_parts(), []);
}

#[test]
fn a_removed_hyperlink_keeps_a_relationship_that_another_hyperlink_names() {
    let link = concat!(
        r#"<w:p><w:hyperlink r:id="rIdLink" w:history="1">"#,
        r#"<w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>the site</w:t></w:r></w:hyperlink></w:p>"#,
    );
    let original = word_package(&format!("{link}{link}"), |builder| {
        builder.external_relationship(DOCUMENT, "rIdLink", "hyperlink", "https://example.com/")
    });
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        let caret = EditPosition::new(paragraph, 3, Affinity::Before);
        vec![Edit::RemoveHyperlink {
            range: EditRange::caret(caret),
            style: Some("Hyperlink".to_owned()),
        }]
    });
    assert_eq!(body(&applied.source).matches("rIdLink").count(), 1);
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains("rIdLink"));
}

/// The bytes of a PNG file of one pixel's header, which the picture's part holds.
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0x1F, 0x15, 0xC4, 0x89]);
    bytes
}

#[test]
fn a_picture_adds_its_file_its_relationship_and_its_content_type() {
    let original = word_package("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", |builder| builder);
    let size = (
        Length::from_points(72).unwrap(),
        Length::from_points(36).unwrap(),
    );
    let file = ImageFile::new(ImageFormat::Png, png(), size).unwrap();
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertPicture {
            at: EditPosition::new(paragraph, 1, Affinity::After),
            picture: Inline::new(file, "A square".to_owned()),
        }]
    });
    let markup = body(&applied.source);
    assert!(markup.starts_with(
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0""#
    ));
    assert!(markup.contains(r#"<wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Picture 1" descr="A square"/>"#));
    assert!(markup.contains(r#"<a:blip r:embed="rId1"/>"#));
    assert!(markup.ends_with("</w:drawing></w:r><w:r><w:t>b</w:t></w:r></w:p>"));
    let package = Package::open(&applied.bytes, &Limits::default()).unwrap();
    assert_eq!(
        package.read_part("word/media/image1.png").unwrap(),
        Some(png())
    );
    let types = part_text(&applied.bytes, "[Content_Types].xml").unwrap();
    assert!(types.contains(r#"<Default Extension="png" ContentType="image/png"/>"#));
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains(
        r#"Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>"#
    ));
}

/// A PNG picture of one inch by half an inch.
fn square() -> Inline {
    let size = (
        Length::from_points(72).unwrap(),
        Length::from_points(36).unwrap(),
    );
    let file = ImageFile::new(ImageFormat::Png, png(), size).unwrap();
    Inline::new(file, "A square".to_owned())
}

/// The markup of the body after a picture of `width` by `height` points without a size of its
/// own goes into the first paragraph of `body`.
fn body_with_picture(body_xml: &str, (width, height): (i64, i64)) -> String {
    let original = word_package(body_xml, |builder| builder);
    let size = (
        Length::from_points(width).unwrap(),
        Length::from_points(height).unwrap(),
    );
    let file = ImageFile::new(ImageFormat::Png, png(), size).unwrap();
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertPicture {
            at: EditPosition::new(paragraph, 1, Affinity::After),
            picture: Inline::new(file, "A picture".to_owned()),
        }]
    });
    body(&applied.source)
}

#[test]
fn a_picture_wider_than_the_first_column_of_its_section_takes_its_width() {
    // Columns of two and four inches: a picture of six inches by two goes to two inches by two
    // thirds of an inch.
    let markup = body_with_picture(
        concat!(
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/>"#,
            r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
            r#"<w:cols w:num="2" w:space="720" w:equalWidth="0"><w:col w:w="2880" w:space="720"/><w:col w:w="5760"/></w:cols>"#,
            r#"</w:sectPr></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#,
        ),
        (432, 144),
    );
    assert!(
        markup.contains(r#"<wp:extent cx="1828800" cy="609600"/>"#),
        "{markup}"
    );
}

#[test]
fn a_picture_taller_than_the_page_keeps_its_height() {
    let markup = body_with_picture("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", (72, 1_440));
    assert!(
        markup.contains(r#"<wp:extent cx="914400" cy="18288000"/>"#),
        "{markup}"
    );
}

#[test]
fn a_picture_stands_in_its_text_line_with_the_caret_after_it() {
    let original = word_package("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", |builder| builder);
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertPicture {
            at: EditPosition::new(paragraph, 1, Affinity::After),
            picture: square(),
        }]
    });
    let paragraph = all_paragraphs(&applied.source)[0];
    assert_eq!(applied.source.text(paragraph).unwrap().text(), "a\u{FFFC}b");
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(EditPosition::new(
            paragraph,
            "a\u{FFFC}".len(),
            Affinity::Before
        )))
    );
}

#[test]
fn an_edit_after_a_picture_names_a_place_of_the_text_before_the_transaction() {
    let original = word_package("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", |builder| builder);
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![
            Edit::InsertPicture {
                at: EditPosition::new(paragraph, 1, Affinity::After),
                picture: square(),
            },
            Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paragraph, 2, Affinity::Before)),
                text: "c".to_owned(),
            },
        ]
    });
    let paragraph = all_paragraphs(&applied.source)[0];
    assert_eq!(
        applied.source.text(paragraph).unwrap().text(),
        "a\u{FFFC}bc"
    );
}

#[test]
fn a_webp_picture_keeps_its_file_and_takes_its_content_type() {
    let original = word_package("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", |builder| builder);
    let mut webp = b"RIFF\x16\0\0\0WEBPVP8L\x05\0\0\0\x2F".to_vec();
    webp.extend_from_slice(&[0, 0, 0, 0, 0]);
    let size = (
        Length::from_points(1).unwrap(),
        Length::from_points(1).unwrap(),
    );
    let file = ImageFile::new_webp(webp.clone(), size).unwrap();
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertPicture {
            at: EditPosition::new(paragraph, 1, Affinity::After),
            picture: Inline::new(file, "A dot".to_owned()),
        }]
    });
    let package = Package::open(&applied.bytes, &Limits::default()).unwrap();
    assert_eq!(
        package.read_part("word/media/image1.webp").unwrap(),
        Some(webp)
    );
    let types = part_text(&applied.bytes, "[Content_Types].xml").unwrap();
    assert!(types.contains(r#"<Default Extension="webp" ContentType="image/webp"/>"#));
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains(r#"Target="media/image1.webp"/>"#));
}

#[test]
fn page_setup_writes_the_section_in_the_order_of_the_schema() {
    let original = word_package("<w:p><w:r><w:t>text</w:t></w:r></w:p>", |builder| builder);
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        let caret = EditPosition::new(paragraph, 0, Affinity::After);
        vec![Edit::SetSectionProperties {
            range: EditRange::caret(caret),
            properties: vec![
                SectionProperty::Columns {
                    count: 2,
                    space: 720,
                },
                SectionProperty::Margins {
                    top: 1080,
                    right: 1080,
                    bottom: 1080,
                    left: 1080,
                    header: 720,
                    footer: 720,
                    gutter: 0,
                },
                SectionProperty::PageSize {
                    width: 15840,
                    height: 12240,
                    orientation: PageOrientation::Landscape,
                },
                SectionProperty::Start(SectionStart::Continuous),
            ],
        }]
    });
    assert_eq!(
        section(&applied.source),
        concat!(
            r#"<w:sectPr w:rsidR="00A1B2C3"><w:type w:val="continuous"/>"#,
            r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>"#,
            r#"<w:pgMar w:top="1080" w:right="1080" w:bottom="1080" w:left="1080" w:header="720" w:footer="720" w:gutter="0"/>"#,
            r#"<w:cols w:num="2" w:space="720"/></w:sectPr>"#,
        )
    );
    assert!(matches!(
        applied.commit.changes.blocks.as_slice(),
        [BlockChange::Changed { .. }]
    ));
}
