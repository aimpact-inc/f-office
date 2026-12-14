//! Unit tests for [`super::EditableDoc`].

use f_office_opc::{Limits, Package, write_new_package};

use super::*;
use crate::blank::BlankDocument;

fn make_docx_with_body(body_inner: &str) -> Vec<u8> {
    let mut parts = BlankDocument::default().parts().unwrap();
    for (name, xml) in &mut parts {
        if *name == "word/document.xml" {
            *xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:body>{body_inner}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            );
        }
    }
    let slices: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    write_new_package(&slices, &Limits::default()).unwrap()
}

fn read_part_utf8(docx: &[u8], part: &str) -> String {
    let pkg = Package::open(docx, &Limits::default()).unwrap();
    std::str::from_utf8(pkg.part(part).unwrap())
        .unwrap()
        .to_owned()
}

#[test]
fn untouched_docx_is_byte_identical() {
    let bytes = make_docx_with_body(
        r#"<w:p w14:paraId="1234"><w:r><w:t>Hello untouched</w:t></w:r></w:p>"#,
    );
    let doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    assert!(!doc.is_dirty());
    assert_eq!(doc.to_docx_bytes().unwrap(), bytes);
}

#[test]
fn untouched_paragraph_stays_byte_identical_when_sibling_edited() {
    let raw_p1 = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:shd w:val="clear" w:fill="EEEEEE"/></w:pPr><w:r><w:t xml:space="preserve">Keep me exact</w:t></w:r></w:p>"#;
    let raw_tbl = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let raw_p2 = "<w:p><w:r><w:t>Edit me</w:t></w:r></w:p>";
    let bytes = make_docx_with_body(&format!("{raw_p1}{raw_tbl}{raw_p2}"));
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();

    let blocks = &doc.story(StoryId::Body).unwrap().blocks;
    assert_eq!(blocks.len(), 3);
    let p2_id = blocks[2].id();
    let end = doc
        .insert_text(DocPosition::new(StoryId::Body, p2_id, 7), " now", None)
        .unwrap();
    assert_eq!(end.offset, 11);

    let out = doc.to_docx_bytes().unwrap();
    let xml = read_part_utf8(&out, "word/document.xml");
    assert!(
        xml.contains(raw_p1),
        "untouched paragraph XML must stay byte-identical"
    );
    assert!(
        xml.contains(raw_tbl),
        "opaque table XML must stay byte-identical"
    );
    assert!(xml.contains("Edit me now"));
}

#[test]
fn locked_sdt_and_complex_field_return_typed_refusals() {
    let locked_sdt = r#"<w:sdt><w:sdtPr><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Locked</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;
    let field_p = r#"<w:p><w:r><w:t>Page </w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#;
    let bytes = make_docx_with_body(&format!("{locked_sdt}{field_p}"));
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let blocks = &doc.story(StoryId::Body).unwrap().blocks;
    let sdt_id = blocks[0].id();
    let field_p_id = blocks[1].id();

    let err = doc
        .insert_text(DocPosition::new(StoryId::Body, sdt_id, 0), "x", None)
        .unwrap_err();
    assert_eq!(err, EditRefusal::LockedSdt);
    assert_eq!(
        err.user_message(),
        "This change is not allowed because the selection is locked."
    );

    // Deleting over the inline fldSimple refuses with ComplexField.
    let del_err = doc
        .delete_range(DocRange::new(
            DocPosition::new(StoryId::Body, field_p_id, 0),
            DocPosition::new(StoryId::Body, field_p_id, 5 + '\u{FFFC}'.len_utf8()),
        ))
        .unwrap_err();
    assert_eq!(del_err, EditRefusal::ComplexField);
}

#[test]
fn tracked_changes_mint_transient_ids_only_on_export() {
    let mut doc = EditableDoc::blank().unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let after = doc.insert_text(start, "Hello world", None).unwrap();
    doc.set_track_changes(Some(TrackingAuthor {
        author: "Alice".to_owned(),
        date: "2026-12-14T01:00:00Z".to_owned(),
    }));
    let after_ins = doc.insert_text(after, "!", None).unwrap();
    assert_eq!(after_ins.offset, 12);
    doc.delete_range(DocRange::new(
        DocPosition::new(StoryId::Body, start.node_id, 0),
        DocPosition::new(StoryId::Body, start.node_id, 5),
    ))
    .unwrap();

    let bytes1 = doc.to_docx_bytes().unwrap();
    let bytes2 = doc.to_docx_bytes().unwrap();
    assert_eq!(
        bytes1, bytes2,
        "export must be deterministic with zero w:id churn"
    );
    let xml = read_part_utf8(&bytes1, "word/document.xml");
    assert!(xml.contains(r#"<w:del w:id="0" w:author="Alice""#));
    assert!(xml.contains(r#"<w:delText xml:space="preserve">Hello</w:delText>"#));
    assert!(xml.contains(r#"<w:ins w:id="1" w:author="Alice""#));
}

#[test]
fn hyperlink_adds_external_relationship_and_roundtrips() {
    let mut doc = EditableDoc::blank().unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let end = doc.insert_text(start, "Visit F-Office", None).unwrap();
    doc.set_hyperlink(
        DocRange::new(DocPosition::new(StoryId::Body, start.node_id, 6), end),
        "https://f-office.com",
        Some("F-Office"),
    )
    .unwrap();
    let fmt = doc
        .selection_format(DocRange::collapsed(DocPosition::new(
            StoryId::Body,
            start.node_id,
            8,
        )))
        .unwrap();
    assert_eq!(fmt.active_link_url.as_deref(), Some("https://f-office.com"));

    let out = doc.to_docx_bytes().unwrap();
    let rels = read_part_utf8(&out, "word/_rels/document.xml.rels");
    assert!(rels.contains(r#"Target="https://f-office.com" TargetMode="External""#));

    let reopened = EditableDoc::from_docx_bytes(&out).unwrap();
    assert_eq!(reopened.plain_text(StoryId::Body), "Visit F-Office");
    let reopened_id = reopened.start_position(StoryId::Body).unwrap().node_id;
    let fmt2 = reopened
        .selection_format(DocRange::collapsed(DocPosition::new(
            StoryId::Body,
            reopened_id,
            8,
        )))
        .unwrap();
    assert_eq!(
        fmt2.active_link_url.as_deref(),
        Some("https://f-office.com")
    );
}

#[test]
fn clipboard_ooxml_html_and_plain_roundtrip() {
    let mut doc = EditableDoc::blank().unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let end = doc.insert_text(start, "Bold text", None).unwrap();
    doc.apply_run_format(
        DocRange::new(start, DocPosition::new(StoryId::Body, start.node_id, 4)),
        |p| p.bold = Some(true),
    )
    .unwrap();
    let payload = doc.export_clipboard(DocRange::new(start, end)).unwrap();
    assert_eq!(payload.plain_text, "Bold text");
    assert!(
        payload
            .html
            .as_deref()
            .unwrap()
            .contains("<strong>Bold</strong>")
    );
    assert!(
        payload
            .ooxml_fragment
            .as_deref()
            .unwrap()
            .contains("<w:b/>")
    );

    let caret = doc
        .import_clipboard(DocRange::collapsed(end), &payload, false)
        .unwrap();
    assert_eq!(doc.plain_text(StoryId::Body), "Bold textBold text");
    assert_eq!(caret.offset, 18);
}

#[test]
fn split_empty_list_item_exits_list_and_heading_follows_with_normal() {
    let mut doc = EditableDoc::blank().unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let end = doc.insert_text(start, "Chapter 1", None).unwrap();
    doc.apply_style(DocRange::collapsed(start), BuiltInStyle::Heading1)
        .unwrap();
    let next = doc.split_paragraph(end).unwrap();
    let fmt = doc.selection_format(DocRange::collapsed(next)).unwrap();
    assert_eq!(fmt.style, Some(BuiltInStyle::Normal));

    doc.apply_list(DocRange::collapsed(next), Some(1), 0)
        .unwrap();
    let after_enter = doc.split_paragraph(next).unwrap();
    assert_eq!(after_enter.node_id, next.node_id);
    assert_eq!(
        doc.selection_format(DocRange::collapsed(after_enter))
            .unwrap()
            .list_kind,
        None
    );
}

const PRESERVED_MARKUP_BODY: &str = concat!(
    r#"<w:p>"#,
    r#"<w:bookmarkStart w:id="0" w:name="_Toc100"/>"#,
    r#"<w:commentRangeStart w:id="7"/>"#,
    r#"<w:r><w:t>Heading</w:t></w:r>"#,
    r#"<w:commentRangeEnd w:id="7"/>"#,
    r#"<w:r><w:commentReference w:id="7"/></w:r>"#,
    r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="2"/></w:r>"#,
    r#"<w:r><w:br w:type="column"/></w:r>"#,
    r#"<w:bookmarkEnd w:id="0"/>"#,
    r#"</w:p>"#,
    r#"<w:p><w:pPr>"#,
    r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#,
    r#"<w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/>"#,
    r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9360"/></w:tabs>"#,
    r#"<w:bidi/>"#,
    r#"<w:spacing w:before="120" w:beforeLines="50" w:afterAutospacing="1"/>"#,
    r#"<w:ind w:left="720" w:firstLine="360" w:hanging="540" w:leftChars="100"/>"#,
    r#"<w:jc w:val="distribute"/>"#,
    r#"<w:outlineLvl w:val="0"/>"#,
    r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#,
    r#"</w:pPr><w:r><w:t>SectionEnd</w:t></w:r></w:p>"#,
    r#"<w:p>"#,
    r#"<w:r><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsia="SimSun" w:cs="Tahoma"/><w:b/><w:vanish/><w:color w:val="2F5496" w:themeColor="accent1"/><w:highlight w:val="white"/><w:u w:val="double" w:color="FF0000"/><w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA"/></w:rPr><w:t>Alpha</w:t></w:r>"#,
    r#"<w:r><w:rPr><w:highlight w:val="none"/><w:sz w:val="24"/></w:rPr><w:t>Beta</w:t></w:r>"#,
    r#"</w:p>"#,
    r#"<w:p>"#,
    r#"<w:r><w:t>Pre </w:t></w:r>"#,
    r#"<w:ins w:id="10"><w:r><w:t>Added</w:t></w:r></w:ins>"#,
    r#"<w:hyperlink w:anchor="top"><w:r><w:t>Link</w:t><w:tab/></w:r></w:hyperlink>"#,
    r#"</w:p>"#,
);

#[test]
fn edited_paragraph_preserves_all_unmodeled_markup_and_properties() {
    let bytes = make_docx_with_body(PRESERVED_MARKUP_BODY);
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let block_ids: Vec<NodeId> = doc
        .story(StoryId::Body)
        .unwrap()
        .blocks
        .iter()
        .map(BlockNode::id)
        .collect();

    // Verify hanging takes precedence over firstLine (matching main reader).
    let p1 = doc.paragraph(StoryId::Body, block_ids[1]).unwrap();
    assert_eq!(p1.props.indent_first_line_twips, Some(-540));

    // Edit text in every single paragraph so all 4 are dirty and serialized from the AST.
    doc.insert_text(DocPosition::new(StoryId::Body, block_ids[0], 7), "!", None)
        .unwrap();
    doc.insert_text(DocPosition::new(StoryId::Body, block_ids[1], 10), "!", None)
        .unwrap();
    doc.insert_text(DocPosition::new(StoryId::Body, block_ids[2], 5), "!", None)
        .unwrap();
    doc.insert_text(
        DocPosition::new(StoryId::Body, block_ids[3], 4),
        "ok ",
        None,
    )
    .unwrap();

    let out = doc.to_docx_bytes().unwrap();
    let xml = read_part_utf8(&out, "word/document.xml");

    for expected in [
        r#"<w:bookmarkStart w:id="0" w:name="_Toc100"/>"#,
        r#"<w:bookmarkEnd w:id="0"/>"#,
        r#"<w:commentRangeStart w:id="7"/>"#,
        r#"<w:commentRangeEnd w:id="7"/>"#,
        r#"<w:commentReference w:id="7"/>"#,
        r#"<w:footnoteReference w:id="2"/>"#,
        r#"<w:br w:type="column"/>"#,
        "Heading!",
        r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#,
        r#"<w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/>"#,
        r#"<w:tab w:val="right" w:leader="dot" w:pos="9360"/>"#,
        "<w:bidi/>",
        r#"w:beforeLines="50""#,
        r#"w:firstLine="360" w:hanging="540" w:leftChars="100""#,
        r#"<w:jc w:val="distribute"/>"#,
        r#"<w:outlineLvl w:val="0"/>"#,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#,
        r#"<w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsia="SimSun" w:cs="Tahoma"/>"#,
        "<w:vanish/>",
        r#"<w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA"/>"#,
        r#"<w:color w:val="2F5496" w:themeColor="accent1"/>"#,
        r#"<w:u w:val="double" w:color="FF0000"/>"#,
        r#"<w:highlight w:val="white"/>"#,
        r#"<w:highlight w:val="none"/>"#,
        r#"<w:hyperlink w:anchor="top"><w:r><w:t>Link</w:t><w:tab/></w:r></w:hyperlink>"#,
    ] {
        assert!(xml.contains(expected), "missing `{expected}` in {xml}");
    }
    for forbidden in [
        "<w:bCs",
        "<w:szCs",
        r#"w:author="Author""#,
        "2026-01-01T00:00:00Z",
    ] {
        assert!(
            !xml.contains(forbidden),
            "unexpected `{forbidden}` in {xml}"
        );
    }

    // Verify the edited paragraph XML passes full package/XSD checks with zero added findings.
    let check = crate::package_check::PackageCheck::of(crate::Target::default()).unwrap();
    let before = check.check(&bytes, &Limits::default()).unwrap();
    let after = check.check(&out, &Limits::default()).unwrap();
    assert_eq!(
        after.len(),
        before.len(),
        "editing added package/XSD findings: {after:?} (before: {before:?})",
    );
}
