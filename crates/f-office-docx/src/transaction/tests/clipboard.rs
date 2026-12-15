//! Tests of clipboard copy and paste (`SourceDocument::copy` and `Edit::Paste`): inline and
//! multi-paragraph copy/paste via `XmlPart::copy_node`, plain-text paste taking the target
//! place's formatting, cross-document style/list/hyperlink/picture merging, sanitized HTML and
//! raw OOXML fallback paste, undo/redo byte restoration, and refusals.

use f_office_opc::{Limits, Package};
use f_office_paint::ImageFormat;
use f_office_units::Length;

use super::super::{Edit, EditRange, Fragment, HistoryMode, ListDefinition, Refusal};
use super::package::{
    all_paragraphs, apply_checked, body, open, part_text, read_texts, word_package,
    word_package_styled, word_package_unstyled,
};
use super::{at, paragraphs, source, texts};
use crate::LinkTarget;
use crate::patch::{ImageFile, Inline};
use crate::text_source::Affinity;

/// Minimal valid 1x1 PNG bytes for picture clipboard round-trip tests.
fn sample_png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0x1F, 0x15, 0xC4, 0x89]);
    bytes
}

#[test]
fn inline_copy_and_paste_preserves_run_formatting_and_undo_restores_bytes() {
    let original = word_package(
        concat!(
            "<w:p><w:r><w:t xml:space=\"preserve\">Hello </w:t></w:r>",
            "<w:r><w:rPr><w:b/><w:color w:val=\"C00000\"/></w:rPr><w:t>bold</w:t></w:r>",
            "<w:r><w:t xml:space=\"preserve\"> world</w:t></w:r></w:p>",
        ),
        |b| b,
    );
    let doc = open(&original);
    let p = all_paragraphs(&doc)[0];
    // Copy "lo bold w" (bytes 3..12).
    let fragment = doc
        .copy(EditRange::new(
            at(p, 3, Affinity::After),
            at(p, 12, Affinity::Before),
        ))
        .unwrap();
    assert_eq!(
        (fragment.plain_text.as_str(), fragment.html.as_str()),
        ("lo bold w", "<p>lo <strong>bold</strong> w</p>")
    );
    assert!(fragment.ooxml.contains("<w:b/>") && fragment.ooxml.contains(r#"w:val="C00000""#));

    // Paste at the end of the paragraph and verify PackageCheck + undo/redo via apply_checked.
    let applied = apply_checked(&original, |src| {
        let para = all_paragraphs(src)[0];
        vec![Edit::Paste {
            range: EditRange::caret(at(para, 16, Affinity::Before)),
            fragment: fragment.clone(),
            text_only: false,
        }]
    });
    assert_eq!(read_texts(&applied.bytes), ["Hello bold worldlo bold w"]);
    let para = all_paragraphs(&applied.source)[0];
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(at(para, 25, Affinity::Before)))
    );
    let markup = body(&applied.source);
    assert_eq!(
        (
            markup.matches("<w:b/>").count(),
            markup.matches(r#"w:val="C00000""#).count(),
        ),
        (2, 2),
        "{markup}"
    );
}

#[test]
fn multi_paragraph_copy_and_paste_splits_target_and_maps_tail_positions() {
    let original = word_package(
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>First</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>Middle</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>Last</w:t></w:r></w:p>"#,
        ),
        |b| b,
    );
    let src_doc = open(&original);
    let src_paras = all_paragraphs(&src_doc);
    // Copy from "rst" in First across Middle to "La" in Last.
    let fragment = src_doc
        .copy(EditRange::new(
            at(src_paras[0], 2, Affinity::After),
            at(src_paras[2], 2, Affinity::Before),
        ))
        .unwrap();
    assert_eq!(fragment.plain_text, "rst\nMiddle\nLa");
    assert_eq!(
        fragment.html,
        "<p><strong>rst</strong></p><p><em>Middle</em></p><p><u>La</u></p>"
    );

    let target_pkg = word_package("<w:p><w:r><w:t>HEADTAIL</w:t></w:r></w:p>", |b| b);
    let applied = apply_checked(&target_pkg, |src| {
        let p = all_paragraphs(src)[0];
        vec![Edit::Paste {
            range: EditRange::caret(at(p, 4, Affinity::After)),
            fragment: fragment.clone(),
            text_only: false,
        }]
    });
    assert_eq!(read_texts(&applied.bytes), ["HEADrst", "Middle", "LaTAIL"]);
    let paras = all_paragraphs(&applied.source);
    assert_eq!(paras.len(), 3);
    // Tail position (p0, 6 -> "AI" in TAIL) maps cleanly to (p2, 2 + 2 = 4).
    let tail_before = at(paras[0], 6, Affinity::After);
    assert_eq!(
        applied.commit.positions.map(tail_before),
        at(paras[2], 4, Affinity::After)
    );
    // Middle paragraph keeps center alignment.
    let markup = body(&applied.source);
    assert!(markup.contains(r#"<w:jc w:val="center"/>"#), "{markup}");
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(at(paras[2], 2, Affinity::Before)))
    );
}

#[test]
fn paste_replaces_non_empty_cross_paragraph_selection() {
    let original = word_package(
        concat!(
            "<w:p><w:r><w:t>Alpha one</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>Middle gone</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>Omega two</w:t></w:r></w:p>",
        ),
        |b| b,
    );
    let fragment = Fragment::new(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>NEW</w:t></w:r></w:p>".to_owned(),
        String::new(),
        "NEW".to_owned(),
    );
    let applied = apply_checked(&original, |src| {
        let paras = all_paragraphs(src);
        vec![Edit::Paste {
            range: EditRange::new(
                at(paras[0], 6, Affinity::After),
                at(paras[2], 5, Affinity::Before),
            ),
            fragment: fragment.clone(),
            text_only: false,
        }]
    });
    assert_eq!(read_texts(&applied.bytes), ["Alpha NEW two"]);
    assert!(body(&applied.source).contains("<w:b/>"));
}

#[test]
fn text_only_paste_uses_target_formatting_and_splits_multiline_inside_lists() {
    let original = word_package(
        "<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>StartEnd</w:t></w:r></w:p>",
        |b| b,
    );
    // Rich bold fragment pasted with text_only: true takes target's italic and drops bold.
    let rich_bold = Fragment::new(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Line1</w:t></w:r></w:p>".to_owned(),
        "<p><strong>Line1</strong></p>".to_owned(),
        "Line1\r\n\r\nLine3".to_owned(),
    );
    let applied = apply_checked(&original, |src| {
        let p = all_paragraphs(src)[0];
        vec![
            Edit::NewList {
                range: EditRange::caret(at(p, 0, Affinity::After)),
                list: ListDefinition::bullets(),
            },
            Edit::Paste {
                range: EditRange::caret(at(p, 5, Affinity::Before)),
                fragment: rich_bold.clone(),
                text_only: true,
            },
        ]
    });
    assert_eq!(read_texts(&applied.bytes), ["StartLine1", "", "Line3End"]);
    let markup = body(&applied.source);
    assert!(
        !markup.contains("<w:b/>"),
        "text_only must not paste bold: {markup}"
    );
    assert!(
        markup.contains("<w:i/>"),
        "text_only must keep target italic: {markup}"
    );
    // All 3 paragraphs stay in the list (empty middle line did not leave the list).
    assert_eq!(markup.matches("<w:numPr>").count(), 3, "{markup}");
}

fn styled_quote_fragment() -> Fragment {
    let custom_styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="AccentQuote"><w:name w:val="Accent Quote"/><w:basedOn w:val="Normal"/><w:rPr><w:color w:val="2E74B5"/></w:rPr></w:style>"#,
        r#"<w:style w:type="character" w:styleId="CodeSpan"><w:name w:val="Code Span"/><w:rPr><w:rFonts w:ascii="Consolas"/></w:rPr></w:style>"#,
    );
    let src_pkg = word_package_styled(
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="AccentQuote"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:rStyle w:val="CodeSpan"/></w:rPr><w:t>quoted</w:t></w:r></w:p>"#,
        ),
        custom_styles,
        |b| b,
    );
    let src_doc = open(&src_pkg);
    let sp = all_paragraphs(&src_doc)[0];
    src_doc
        .copy(EditRange::new(
            at(sp, 0, Affinity::After),
            at(sp, 6, Affinity::Before),
        ))
        .unwrap()
}

#[test]
fn cross_document_paste_adds_missing_custom_styles_without_overwriting_existing() {
    let fragment = styled_quote_fragment();
    assert!(
        fragment.ooxml.contains(r#"w:styleId="AccentQuote""#)
            && fragment.ooxml.contains(r#"w:styleId="CodeSpan""#)
    );

    // Paste into a target document that has Normal (default) but lacks AccentQuote and CodeSpan.
    let target_pkg = word_package("<w:p/>", |b| b);
    let applied = apply_checked(&target_pkg, |dst| {
        let p = all_paragraphs(dst)[0];
        vec![Edit::Paste {
            range: EditRange::caret(at(p, 0, Affinity::After)),
            fragment: fragment.clone(),
            text_only: false,
        }]
    });
    assert_eq!(read_texts(&applied.bytes), ["quoted"]);
    let target_styles = part_text(&applied.bytes, "word/styles.xml").unwrap();
    assert!(
        target_styles.contains(r#"w:styleId="AccentQuote""#)
            && target_styles.contains(r#"w:styleId="CodeSpan""#)
    );
    // Must not duplicate Normal or create two default paragraph styles.
    assert_eq!(
        (
            target_styles.matches(r#"w:styleId="Normal""#).count(),
            target_styles.matches(r#"w:default="1""#).count(),
        ),
        (1, 2)
    );
}

#[test]
fn cross_document_style_paste_creates_styles_part_when_target_has_none() {
    let fragment = styled_quote_fragment();
    let unstyled_pkg = word_package_unstyled("<w:p/>");
    let applied = apply_checked(&unstyled_pkg, |dst| {
        let p = all_paragraphs(dst)[0];
        vec![Edit::Paste {
            range: EditRange::caret(at(p, 0, Affinity::After)),
            fragment: fragment.clone(),
            text_only: false,
        }]
    });
    let created_styles = part_text(&applied.bytes, "word/styles.xml").unwrap();
    assert!(
        created_styles.contains(r#"w:styleId="AccentQuote""#)
            && created_styles.contains(r#"w:styleId="CodeSpan""#)
    );
}

fn numbered_item_fragment() -> (Vec<u8>, Fragment) {
    let src_pkg = word_package("<w:p><w:r><w:t>Item one</w:t></w:r></w:p>", |b| b);
    let mut src_doc = open(&src_pkg);
    let sp = all_paragraphs(&src_doc)[0];
    src_doc
        .apply(
            &[Edit::NewList {
                range: EditRange::caret(at(sp, 0, Affinity::After)),
                list: ListDefinition::numbers(),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let fragment = src_doc
        .copy(EditRange::new(
            at(sp, 0, Affinity::After),
            at(sp, 8, Affinity::Before),
        ))
        .unwrap();
    (src_pkg, fragment)
}

#[test]
fn same_document_list_paste_reuses_existing_num_id() {
    let (src_pkg, fragment) = numbered_item_fragment();
    assert!(
        fragment.ooxml.contains("<w:numbering") && fragment.ooxml.contains(r#"w:val="decimal""#)
    );

    let mut same_doc = open(&src_pkg);
    let p0 = all_paragraphs(&same_doc)[0];
    same_doc
        .apply(
            &[
                Edit::NewList {
                    range: EditRange::caret(at(p0, 0, Affinity::After)),
                    list: ListDefinition::numbers(),
                },
                Edit::SplitParagraph {
                    at: at(p0, 8, Affinity::Before),
                },
            ],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let p1 = all_paragraphs(&same_doc)[1];
    same_doc
        .apply(
            &[Edit::Paste {
                range: EditRange::caret(at(p1, 0, Affinity::After)),
                fragment,
                text_only: false,
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let same_num = same_doc
        .changed_parts()
        .into_iter()
        .find(|p| p.name == "word/numbering.xml")
        .unwrap();
    let same_num_xml = String::from_utf8(same_num.bytes.to_vec()).unwrap();
    assert_eq!(same_num_xml.matches("<w:num ").count(), 1, "{same_num_xml}");
}

#[test]
fn cross_document_list_paste_remaps_colliding_num_ids() {
    let (_, fragment) = numbered_item_fragment();
    // Cross-document paste into a target whose numId=1 is BULLETS allocates numId=2 for NUMBERS.
    let dst_pkg = word_package("<w:p><w:r><w:t>Bullet</w:t></w:r></w:p><w:p/>", |b| b);
    let applied = apply_checked(&dst_pkg, |dst| {
        let paras = all_paragraphs(dst);
        vec![
            Edit::NewList {
                range: EditRange::caret(at(paras[0], 0, Affinity::After)),
                list: ListDefinition::bullets(),
            },
            Edit::Paste {
                range: EditRange::caret(at(paras[1], 0, Affinity::After)),
                fragment: fragment.clone(),
                text_only: false,
            },
        ]
    });
    assert_eq!(read_texts(&applied.bytes), ["Bullet", "Item one"]);
    let dst_num = part_text(&applied.bytes, "word/numbering.xml").unwrap();
    assert!(
        dst_num.contains(r#"w:numId="1""#)
            && dst_num.contains(r#"w:numId="2""#)
            && dst_num.contains(r#"w:val="bullet""#)
            && dst_num.contains(r#"w:val="decimal""#),
        "{dst_num}"
    );
    assert!(body(&applied.source).contains(r#"<w:numId w:val="2"/>"#));
}

fn picture_and_hyperlink_fragment() -> Fragment {
    let src_pkg = word_package("<w:p><w:r><w:t>ab link end</w:t></w:r></w:p>", |b| b);
    let mut src_doc = open(&src_pkg);
    let sp = all_paragraphs(&src_doc)[0];
    let size = (
        Length::from_points(48).unwrap(),
        Length::from_points(24).unwrap(),
    );
    let file = ImageFile::new(ImageFormat::Png, sample_png(), size).unwrap();
    src_doc
        .apply(
            &[
                Edit::InsertPicture {
                    at: at(sp, 1, Affinity::After),
                    picture: Inline::new(file, "Tiny dot".to_owned()),
                },
                Edit::SetHyperlink {
                    range: EditRange::new(at(sp, 3, Affinity::After), at(sp, 7, Affinity::Before)),
                    target: LinkTarget::External("https://example.org/docs".to_owned()),
                    style: Some("Hyperlink".to_owned()),
                    tooltip: None,
                },
            ],
            None,
            HistoryMode::New,
        )
        .unwrap();
    // The picture stands in the text as one object replacement character.
    let end = src_doc.text(sp).unwrap().text().len();
    assert_eq!(end, "ab link end".len() + '\u{FFFC}'.len_utf8());
    src_doc
        .copy(EditRange::new(
            at(sp, 0, Affinity::After),
            at(sp, end, Affinity::Before),
        ))
        .unwrap()
}

#[test]
fn picture_and_hyperlink_copy_and_paste_transfer_media_and_remap_ids_cleanly() {
    let fragment = picture_and_hyperlink_fragment();
    assert_eq!(fragment.plain_text, "ab link end");
    assert!(
        fragment
            .html
            .contains(r#"<a href="https://example.org/docs">link</a>"#)
            && fragment.ooxml.contains("<fo:media ")
            && fragment.ooxml.contains("<fo:rel ")
    );

    // Paste TWICE into a blank target document: distinct media files, distinct rIds, distinct wp:docPr/@id!
    let dst_pkg = word_package("<w:p/>", |b| b);
    let applied = apply_checked(&dst_pkg, |dst| {
        let p = all_paragraphs(dst)[0];
        vec![
            Edit::Paste {
                range: EditRange::caret(at(p, 0, Affinity::After)),
                fragment: fragment.clone(),
                text_only: false,
            },
            Edit::Paste {
                range: EditRange::caret(at(p, 0, Affinity::After)),
                fragment: fragment.clone(),
                text_only: false,
            },
        ]
    });
    assert_eq!(
        read_texts(&applied.bytes),
        ["a{PICTURE}b link enda{PICTURE}b link end"]
    );
    let pkg = Package::open(&applied.bytes, &Limits::default()).unwrap();
    assert_eq!(
        (
            pkg.read_part("word/media/image1.png").unwrap(),
            pkg.read_part("word/media/image2.png").unwrap(),
        ),
        (Some(sample_png()), Some(sample_png()))
    );
    let rels = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(
        rels.contains("https://example.org/docs")
            && rels.contains("media/image1.png")
            && rels.contains("media/image2.png"),
        "{rels}"
    );
}

#[test]
fn html_fallback_paste_sanitizes_scripts_and_preserves_inline_formatting() {
    let original = word_package("<w:p><w:r><w:t>Start</w:t></w:r></w:p>", |b| b);
    let html_only = Fragment::new(
        String::new(),
        "<p>Hi <strong>bold &amp;</strong><script>alert(1)</script> <em>it</em><br>line</p><p><u>Two</u></p>"
            .to_owned(),
        "Hi bold & it\nline\nTwo".to_owned(),
    );
    let applied = apply_checked(&original, |dst| {
        let p = all_paragraphs(dst)[0];
        vec![Edit::Paste {
            range: EditRange::caret(at(p, 5, Affinity::Before)),
            fragment: html_only.clone(),
            text_only: false,
        }]
    });
    assert_eq!(
        read_texts(&applied.bytes),
        ["StartHi bold & it\nline", "Two"]
    );
    let markup = body(&applied.source);
    assert!(!markup.contains("alert"), "{markup}");
    assert!(markup.contains("<w:b/>"), "{markup}");
    assert!(markup.contains("<w:i/>"), "{markup}");
    assert!(markup.contains(r#"<w:u w:val="single"/>"#), "{markup}");
}

#[test]
fn copy_enforces_bounds_and_strips_bookmark_markers() {
    let mut doc = source(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="B"/><w:r><w:t>Hello</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p>"#,
    );
    let p0 = paragraphs(doc.main())[0];
    assert_eq!(
        doc.copy(EditRange::caret(at(p0, 2, Affinity::Before)))
            .unwrap(),
        Fragment::default()
    );
    assert_eq!(
        doc.copy(EditRange::new(
            at(p0, 4, Affinity::Before),
            at(p0, 1, Affinity::After),
        )),
        Err(Refusal::Backward)
    );
    assert_eq!(
        doc.copy(EditRange::new(
            at(p0, 0, Affinity::After),
            at(p0, 99, Affinity::Before),
        )),
        Err(Refusal::OffText)
    );
    let frag = doc
        .copy(EditRange::new(
            at(p0, 0, Affinity::After),
            at(p0, 5, Affinity::Before),
        ))
        .unwrap();
    assert!(!frag.ooxml.contains("bookmarkStart") && !frag.ooxml.contains("bookmarkEnd"));
    doc.apply(
        &[Edit::Paste {
            range: EditRange::caret(at(p0, 5, Affinity::Before)),
            fragment: frag,
            text_only: false,
        }],
        None,
        HistoryMode::New,
    )
    .unwrap();
    assert_eq!(texts(&doc), ["HelloHello"]);
}

#[test]
fn locked_content_can_be_copied_but_refuses_paste_atomically() {
    let mut doc = source(concat!(
        r"<w:p><w:r><w:t>Hello</w:t></w:r></w:p>",
        r#"<w:sdt><w:sdtPr><w:lock w:val="sdtContentLocked"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Locked</w:t></w:r></w:p></w:sdtContent></w:sdt>"#,
    ));
    let locked_p = all_paragraphs(&doc)[1];
    let locked_frag = doc
        .copy(EditRange::new(
            at(locked_p, 0, Affinity::After),
            at(locked_p, 6, Affinity::Before),
        ))
        .unwrap();
    assert_eq!(locked_frag.plain_text, "Locked");
    let before_version = doc.version();
    assert_eq!(
        doc.apply(
            &[Edit::Paste {
                range: EditRange::caret(at(locked_p, 0, Affinity::After)),
                fragment: Fragment::plain("x"),
                text_only: false,
            }],
            None,
            HistoryMode::New,
        ),
        Err(Refusal::Locked)
    );
    assert_eq!(doc.version(), before_version);
}
