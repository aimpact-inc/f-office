//! Unit tests for [`super::EditableDoc`].

use std::fmt::Write as _;

use f_office_opc::{Limits, Package, write_new_package};

use super::*;
use crate::blank::BlankDocument;

fn document_xml_with_body(body_inner: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:body>{body_inner}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    )
}

fn make_docx_with_body(body_inner: &str) -> Vec<u8> {
    let mut parts = BlankDocument::default().parts().unwrap();
    for (name, xml) in &mut parts {
        if *name == "word/document.xml" {
            *xml = document_xml_with_body(body_inner);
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

fn make_minimal_docx(body_inner: &str) -> Vec<u8> {
    make_docx_with_custom_parts(body_inner, None, None)
}

fn body_ids(doc: &EditableDoc) -> Vec<NodeId> {
    doc.story(StoryId::Body)
        .unwrap()
        .blocks
        .iter()
        .map(BlockNode::id)
        .collect()
}

fn list_kind_at(doc: &EditableDoc, id: NodeId) -> Option<ListKind> {
    doc.selection_format(DocRange::collapsed(DocPosition::new(StoryId::Body, id, 0)))
        .unwrap()
        .list_kind
}

fn assert_clean_package(docx: &[u8]) {
    let check = crate::package_check::PackageCheck::of(crate::Target::default()).unwrap();
    let findings = check.check(docx, &Limits::default()).unwrap();
    assert_eq!(findings, [], "unexpected package_check findings");
}

fn make_docx_with_custom_parts(
    body_inner: &str,
    styles_xml: Option<&str>,
    numbering_xml: Option<&str>,
) -> Vec<u8> {
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    );
    let mut doc_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut parts: Vec<(&str, Vec<u8>)> = Vec::new();
    let mut rid = 1_u32;
    if let Some(styles) = styles_xml {
        ct.push_str(r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#);
        let _ = write!(
            doc_rels,
            r#"<Relationship Id="rId{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
        );
        rid += 1;
        parts.push(("word/styles.xml", styles.as_bytes().to_vec()));
    }
    if let Some(numbering) = numbering_xml {
        ct.push_str(r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#);
        let _ = write!(
            doc_rels,
            r#"<Relationship Id="rId{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#
        );
        parts.push(("word/numbering.xml", numbering.as_bytes().to_vec()));
    }
    ct.push_str("</Types>");
    doc_rels.push_str("</Relationships>");
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = document_xml_with_body(body_inner);
    parts.push(("[Content_Types].xml", ct.into_bytes()));
    parts.push(("_rels/.rels", root_rels.as_bytes().to_vec()));
    parts.push(("word/document.xml", doc.into_bytes()));
    if styles_xml.is_some() || numbering_xml.is_some() {
        parts.push(("word/_rels/document.xml.rels", doc_rels.into_bytes()));
    }
    let slices: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    write_new_package(&slices, &Limits::default()).unwrap()
}

fn assert_reopened_minimal_styles_and_lists(out: &[u8], styles: &[BuiltInStyle]) {
    let reopened = EditableDoc::from_docx_bytes(out).unwrap();
    let rids = body_ids(&reopened);
    for (idx, &style) in styles.iter().enumerate() {
        let pos = DocRange::collapsed(DocPosition::new(StoryId::Body, rids[idx], 0));
        assert_eq!(reopened.selection_format(pos).unwrap().style, Some(style));
    }
    assert_eq!(list_kind_at(&reopened, rids[9]), Some(ListKind::Bulleted));
    assert_eq!(list_kind_at(&reopened, rids[10]), Some(ListKind::Numbered));
    assert!(reopened.list_label_prefix_bytes(StoryId::Body, rids[9]) > 0);
    assert!(reopened.list_label_prefix_bytes(StoryId::Body, rids[10]) > 0);
}

#[test]
fn minimal_docx_synthesizes_builtin_styles_and_lists_passing_package_check() {
    let mut body = String::new();
    for i in 0..12 {
        let _ = write!(body, "<w:p><w:r><w:t>Para {i}</w:t></w:r></w:p>");
    }
    let minimal = make_minimal_docx(&body);
    assert_clean_package(&minimal);

    let mut doc = EditableDoc::from_docx_bytes(&minimal).unwrap();
    let ids = body_ids(&doc);
    let at = |idx: usize| DocRange::collapsed(DocPosition::new(StoryId::Body, ids[idx], 0));

    let styles = [
        BuiltInStyle::Title,
        BuiltInStyle::Subtitle,
        BuiltInStyle::Heading1,
        BuiltInStyle::Heading2,
        BuiltInStyle::Heading3,
        BuiltInStyle::Heading4,
        BuiltInStyle::Heading5,
        BuiltInStyle::Heading6,
        BuiltInStyle::ListBullet,
    ];
    for (idx, style) in styles.into_iter().enumerate() {
        doc.apply_style(at(idx), style).unwrap();
    }
    doc.apply_bullets(at(9), BulletChoice::Disc).unwrap();
    doc.apply_numbering(at(10), NumberingChoice::Decimal)
        .unwrap();
    doc.apply_bullets(at(11), BulletChoice::Disc).unwrap();

    assert_eq!(
        doc.selection_format(at(0)).unwrap().font_size_half_pt,
        Some(56)
    );
    assert_eq!(doc.selection_format(at(2)).unwrap().bold, TriState::On);
    assert_eq!(list_kind_at(&doc, ids[9]), Some(ListKind::Bulleted));
    assert_eq!(list_kind_at(&doc, ids[10]), Some(ListKind::Numbered));
    assert_eq!(
        doc.paragraph(StoryId::Body, ids[9]).unwrap().props.num_id,
        doc.paragraph(StoryId::Body, ids[11]).unwrap().props.num_id,
    );

    let out = doc.to_docx_bytes().unwrap();
    assert_clean_package(&out);
    assert_reopened_minimal_styles_and_lists(&out, &styles);
}

fn assert_numbering_xsd_order_and_reopened_kinds(out: &[u8]) {
    assert_clean_package(out);
    let num_xml = read_part_utf8(out, "word/numbering.xml");
    let last_abstract = num_xml.rfind("</w:abstractNum>").unwrap();
    let first_num = num_xml.find("<w:num ").unwrap();
    let mac_cleanup = num_xml.find("<w:numIdMacAtCleanup").unwrap();
    assert!(
        last_abstract < first_num && first_num < mac_cleanup,
        "CT_Numbering order violated in {num_xml}"
    );
    let reopened = EditableDoc::from_docx_bytes(out).unwrap();
    let rids = body_ids(&reopened);
    assert_eq!(list_kind_at(&reopened, rids[0]), Some(ListKind::Numbered));
    assert_eq!(list_kind_at(&reopened, rids[1]), Some(ListKind::Bulleted));
}

#[test]
fn applying_bullets_preserves_existing_num_id_1_decimal_list() {
    let existing_numbering = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:numIdMacAtCleanup w:val="1"/></w:numbering>"#;
    let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Existing numbered</w:t></w:r></w:p><w:p><w:r><w:t>New bullet</w:t></w:r></w:p>"#;
    let docx = make_docx_with_custom_parts(body, None, Some(existing_numbering));
    assert_clean_package(&docx);

    let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let ids = body_ids(&doc);
    assert_eq!(list_kind_at(&doc, ids[0]), Some(ListKind::Numbered));

    doc.apply_bullets(
        DocRange::collapsed(DocPosition::new(StoryId::Body, ids[1], 0)),
        BulletChoice::Disc,
    )
    .unwrap();

    let p0 = doc.paragraph(StoryId::Body, ids[0]).unwrap();
    let p1 = doc.paragraph(StoryId::Body, ids[1]).unwrap();
    assert_eq!(p0.props.num_id, Some(1));
    assert!(p1.props.num_id.is_some_and(|id| id >= 2));
    assert_eq!(list_kind_at(&doc, ids[0]), Some(ListKind::Numbered));
    assert_eq!(list_kind_at(&doc, ids[1]), Some(ListKind::Bulleted));

    let out = doc.to_docx_bytes().unwrap();
    assert_numbering_xsd_order_and_reopened_kinds(&out);
}

#[test]
fn existing_custom_heading1_is_preserved_untouched() {
    let custom_styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:color w:val="C00000"/><w:sz w:val="44"/><w:szCs w:val="44"/></w:rPr></w:style></w:styles>"#;
    let docx = make_docx_with_custom_parts(
        "<w:p><w:r><w:t>Title</w:t></w:r></w:p>",
        Some(custom_styles),
        None,
    );
    let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    doc.apply_style(DocRange::collapsed(start), BuiltInStyle::Heading1)
        .unwrap();

    let fmt = doc.selection_format(DocRange::collapsed(start)).unwrap();
    assert_eq!(fmt.style, Some(BuiltInStyle::Heading1));
    assert_eq!(fmt.font_size_half_pt, Some(44));
    assert_eq!(fmt.text_color_hex.as_deref(), Some("C00000"));

    let out = doc.to_docx_bytes().unwrap();
    assert_clean_package(&out);
    assert_eq!(read_part_utf8(&out, "word/styles.xml"), custom_styles);
}

#[test]
fn combining_hyperlink_and_synthesized_styles_and_numbering_in_one_save() {
    let minimal = make_minimal_docx("<w:p><w:r><w:t>Click here</w:t></w:r></w:p>");
    let mut doc = EditableDoc::from_docx_bytes(&minimal).unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let end = DocPosition::new(StoryId::Body, start.node_id, 10);
    doc.apply_style(DocRange::collapsed(start), BuiltInStyle::Heading1)
        .unwrap();
    doc.apply_bullets(DocRange::collapsed(start), BulletChoice::Disc)
        .unwrap();
    doc.set_hyperlink(DocRange::new(start, end), "https://example.com", None)
        .unwrap();

    let out = doc.to_docx_bytes().unwrap();
    let check = crate::package_check::PackageCheck::of(crate::Target::default()).unwrap();
    let findings = check.check(&out, &Limits::default()).unwrap();
    assert!(
        findings.is_empty(),
        "combined hyperlink + styles + numbering save must pass package_check: {findings:?}"
    );
    let rels = read_part_utf8(&out, "word/_rels/document.xml.rels");
    assert!(rels.contains("https://example.com"));
    assert!(
        rels.contains("http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles")
    );
    assert!(
        rels.contains(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering"
        )
    );
}

#[test]
fn refused_style_or_list_edit_on_locked_sdt_leaves_doc_clean() {
    let locked = r#"<w:sdt><w:sdtPr><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Locked</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;
    let minimal = make_minimal_docx(locked);
    let mut doc = EditableDoc::from_docx_bytes(&minimal).unwrap();
    let id = doc.story(StoryId::Body).unwrap().blocks[0].id();
    let range = DocRange::collapsed(DocPosition::new(StoryId::Body, id, 0));

    assert_eq!(
        doc.apply_style(range, BuiltInStyle::Heading1),
        Err(EditRefusal::LockedSdt)
    );
    assert_eq!(
        doc.apply_bullets(range, BulletChoice::Disc),
        Err(EditRefusal::LockedSdt)
    );
    assert_eq!(
        doc.apply_numbering(range, NumberingChoice::Decimal),
        Err(EditRefusal::LockedSdt)
    );
    assert!(!doc.is_dirty());
    assert_eq!(doc.to_docx_bytes().unwrap(), minimal);
}

#[test]
fn structural_undo_patches_restore_exact_state_and_id_index() {
    let minimal = make_minimal_docx("<w:p><w:r><w:t>Hello world</w:t></w:r></w:p>");
    let mut doc = EditableDoc::from_docx_bytes(&minimal).unwrap();
    let initial = doc.clone();

    // 1. Split paragraph (1 -> 2 blocks).
    let start = doc.start_position(StoryId::Body).unwrap();
    let split_at = DocPosition::new(StoryId::Body, start.node_id, 5);
    let d1 = doc.begin_story_undo(DocRange::collapsed(split_at), false, false);
    let second = doc.split_paragraph(split_at).unwrap();
    let p1 = doc.finish_undo(d1);
    let after_split = doc.clone();

    // 2. Synthesize Heading1 on the second paragraph.
    let d2 = doc.begin_story_undo(DocRange::collapsed(second), false, false);
    doc.apply_style(DocRange::collapsed(second), BuiltInStyle::Heading1)
        .unwrap();
    let p2 = doc.finish_undo(d2);
    let after_style = doc.clone();

    // 3. Merge second paragraph back into first via delete_backward (2 -> 1 blocks).
    let d3 = doc.begin_story_undo(DocRange::collapsed(second), true, false);
    let _ = doc.delete_backward(second).unwrap();
    let p3 = doc.finish_undo(d3);

    // 4. Page setup edit via O(1) PageSetup patch.
    let d4 = doc.begin_page_setup_undo();
    let mut setup = doc.page_setup().clone();
    setup.margin_left_twips = 1800;
    doc.set_page_setup(setup).unwrap();
    let p4 = doc.finish_undo(d4);
    let final_doc = doc.clone();

    // Unwind all 4 patches and verify exact equality + byte-identical original DOCX.
    let r4 = doc.apply_undo_patch(p4);
    let r3 = doc.apply_undo_patch(p3);
    assert_eq!(doc, after_style);
    let r2 = doc.apply_undo_patch(p2);
    assert_eq!(doc, after_split);
    let r1 = doc.apply_undo_patch(p1);
    assert_eq!(doc, initial);
    assert_eq!(doc.to_docx_bytes().unwrap(), minimal);

    // Replay forward via inverse patches and verify id_index consistency.
    let _ = doc.apply_undo_patch(r1);
    assert_eq!(doc.body_block_index(second.node_id), Some(1));
    let _ = doc.apply_undo_patch(r2);
    let _ = doc.apply_undo_patch(r3);
    let _ = doc.apply_undo_patch(r4);
    assert_eq!(doc, final_doc);
}

/// A delete across paragraphs keeps the bookmark marks of all the text that it deletes, as a
/// delete inside one paragraph keeps them, so that no bookmark loses its start or its end.
#[test]
fn delete_across_paragraphs_keeps_the_bookmark_marks_of_the_deleted_text() {
    let bytes = make_docx_with_body(concat!(
        r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:bookmarkStart w:id="1" w:name="middle"/><w:r><w:t>Two</w:t></w:r></w:p>"#,
        r#"<w:p><w:bookmarkStart w:id="2" w:name="last"/><w:r><w:t>Three</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="1"/><w:r><w:t>Four</w:t></w:r><w:bookmarkEnd w:id="2"/></w:p>"#,
    ));
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let ids = body_ids(&doc);
    doc.delete_range(DocRange::new(
        DocPosition::new(StoryId::Body, ids[0], 1),
        DocPosition::new(StoryId::Body, ids[2], 2),
    ))
    .unwrap();

    let xml = read_part_utf8(&doc.to_docx_bytes().unwrap(), "word/document.xml");
    let body = &xml[xml.find("<w:body>").unwrap()..];
    let order: Vec<usize> = [
        r#"<w:bookmarkStart w:id="1" w:name="middle"/>"#,
        r#"<w:bookmarkStart w:id="2" w:name="last"/>"#,
        "ree",
        r#"<w:bookmarkEnd w:id="1"/>"#,
        "Four",
        r#"<w:bookmarkEnd w:id="2"/>"#,
    ]
    .iter()
    .map(|mark| {
        body.find(mark)
            .unwrap_or_else(|| panic!("missing `{mark}` in {body}"))
    })
    .collect();
    assert!(order.is_sorted(), "marks out of order in {body}");
    assert_eq!(
        body.matches("<w:p>").count() + body.matches("<w:p ").count(),
        1
    );
}

/// The body of a document whose first section ends with a paragraph of its own, between two
/// others.
const SECTION_END_BODY: &str = concat!(
    r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:jc w:val="center"/><w:sectPr><w:type w:val="nextPage"/>"#,
    r#"<w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>Three</w:t></w:r></w:p>"#,
);

/// The number of paragraphs of the saved body of `doc`, and the number of them that end a
/// section.
fn saved_section_ends(doc: &EditableDoc) -> (usize, usize) {
    let xml = read_part_utf8(&doc.to_docx_bytes().unwrap(), "word/document.xml");
    let body = &xml[xml.find("<w:body>").unwrap()..];
    let paragraphs = body.matches("<w:p>").count() + body.matches("<w:p ").count();
    let ends = body.matches("<w:sectPr>").count() + body.matches("<w:sectPr ").count();
    (paragraphs, ends - 1)
}

/// Clearing the formatting of the paragraph that ends a section clears its formatting and keeps
/// its section break, which is no formatting.
#[test]
fn clear_formatting_keeps_the_section_break() {
    let mut doc = EditableDoc::from_docx_bytes(&make_docx_with_body(SECTION_END_BODY)).unwrap();
    let id = doc.story(StoryId::Body).unwrap().blocks[1].id();
    doc.clear_formatting(DocRange::collapsed(DocPosition::new(StoryId::Body, id, 1)))
        .unwrap();
    assert_eq!(
        doc.paragraph(StoryId::Body, id).unwrap().props.alignment,
        None
    );
    assert_eq!(saved_section_ends(&doc), (3, 1));
}

/// A merge of the paragraph before a section's last paragraph into it keeps the section break
/// of the last paragraph, whose mark the merge keeps.
#[test]
fn merge_into_the_last_paragraph_of_a_section_keeps_its_section_break() {
    let mut doc = EditableDoc::from_docx_bytes(&make_docx_with_body(SECTION_END_BODY)).unwrap();
    let id = doc.story(StoryId::Body).unwrap().blocks[1].id();
    doc.delete_backward(DocPosition::new(StoryId::Body, id, 0))
        .unwrap();
    assert_eq!(saved_section_ends(&doc), (2, 1));
}

/// A tracked change of paragraph formatting records the earlier paragraph properties without
/// the paragraph mark's run properties and the section break, which the earlier properties of
/// a paragraph cannot hold, so that the saved document stays valid.
#[test]
fn tracked_paragraph_change_records_only_paragraph_properties() {
    let bytes = make_docx_with_body(concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:b/></w:rPr><w:sectPr>"#,
        r#"<w:type w:val="nextPage"/><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:pPr>"#,
        r#"<w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Two</w:t></w:r></w:p>"#,
    ));
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let id = doc.story(StoryId::Body).unwrap().blocks[0].id();
    doc.set_track_changes(Some(TrackingAuthor {
        author: "Alice".to_owned(),
        date: "2026-12-14T01:00:00Z".to_owned(),
    }));
    doc.indent_delta(
        DocRange::collapsed(DocPosition::new(StoryId::Body, id, 1)),
        360,
    )
    .unwrap();

    let out = doc.to_docx_bytes().unwrap();
    let xml = read_part_utf8(&out, "word/document.xml");
    let change = &xml[xml.find("<w:pPrChange").unwrap()..xml.find("</w:pPrChange>").unwrap()];
    assert!(change.contains(r#"<w:jc w:val="center"/>"#), "{change}");
    assert!(
        !change.contains("<w:rPr>") && !change.contains("<w:sectPr"),
        "{change}"
    );
    let check = crate::package_check::PackageCheck::of(crate::Target::default()).unwrap();
    let before = check.check(&bytes, &Limits::default()).unwrap();
    let after = check.check(&out, &Limits::default()).unwrap();
    assert_eq!(after.len(), before.len(), "{after:?} (before: {before:?})");
}

/// An edit that adds a style or list definition moves the definitions revision, and an edit that
/// takes a definition that the document already holds leaves it, so that a layout that follows
/// edits paragraph by paragraph knows when it must lay out the whole document again.
#[test]
fn definitions_revision_counts_the_edits_that_add_a_definition() {
    let docx = make_minimal_docx(concat!(
        r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Two</w:t></w:r></w:p>"#,
    ));
    let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let ids = body_ids(&doc);
    let at = |id| DocRange::collapsed(DocPosition::new(StoryId::Body, id, 0));
    assert_eq!(doc.definitions_revision(), 0);
    doc.apply_numbering(at(ids[0]), NumberingChoice::Decimal)
        .unwrap();
    assert_eq!(doc.definitions_revision(), 1);
    doc.apply_numbering(at(ids[1]), NumberingChoice::Decimal)
        .unwrap();
    assert_eq!(doc.definitions_revision(), 1);
    doc.apply_style(at(ids[1]), BuiltInStyle::Heading1).unwrap();
    assert_eq!(doc.definitions_revision(), 2);
    doc.apply_style(at(ids[0]), BuiltInStyle::Heading1).unwrap();
    doc.apply_style(at(ids[0]), BuiltInStyle::Normal).unwrap();
    assert_eq!(doc.definitions_revision(), 2);
}

/// Applies the character formats that the font box, the size box, bold, italic and the text color
/// set to `range`.
fn format_characters(doc: &mut EditableDoc, range: DocRange) {
    doc.apply_run_format(range, |p| {
        p.font_family = Some("Georgia".to_owned());
        p.font_size_half_pt = Some(36);
        p.bold = Some(true);
        p.italic = Some(true);
        p.set_color_hex(Some("C00000".to_owned()));
    })
    .unwrap();
}

/// Asserts that the formatting of `range` is the one of [`format_characters`].
#[track_caller]
fn assert_formatted(doc: &EditableDoc, range: DocRange) {
    let fmt = doc.selection_format(range).unwrap();
    assert_eq!(fmt.font_family.as_deref(), Some("Georgia"), "{range:?}");
    assert_eq!(fmt.font_size_half_pt, Some(36), "{range:?}");
    assert_eq!(fmt.bold, TriState::On, "{range:?}");
    assert_eq!(fmt.italic, TriState::On, "{range:?}");
    assert_eq!(fmt.text_color_hex.as_deref(), Some("C00000"), "{range:?}");
}

/// A selection that crosses the end of a paragraph holds that paragraph's mark, as in Word: a
/// character format of the selection applies to the mark too, and the formatting of the
/// selection reads the mark and the selected characters, and nothing outside them. So the font
/// box shows the font just chosen for each selection: one that ends at the start of the next
/// paragraph, one that starts at the end of a paragraph's text, one that holds an empty
/// paragraph, and one that holds only a paragraph mark. Before, a selection read the caret's
/// formatting where it held no character of a paragraph, the font, the size and the color
/// showed empty after the change, and the mark kept its formatting.
#[test]
fn a_character_format_over_paragraph_ends_shows_in_the_selection_format() {
    let body = concat!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr><w:t>One two</w:t></w:r></w:p>"#,
        r#"<w:p/>"#,
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr><w:t>Three four</w:t></w:r></w:p>"#,
    );
    let docx = make_minimal_docx(body);
    let span = |doc: &EditableDoc, (a, from): (usize, usize), (b, to): (usize, usize)| {
        let ids = body_ids(doc);
        DocRange::new(
            DocPosition::new(StoryId::Body, ids[a], from),
            DocPosition::new(StoryId::Body, ids[b], to),
        )
    };
    let cases = [
        ((0, 4), (1, 0)),
        ((0, 7), (2, 5)),
        ((0, 4), (2, 5)),
        ((0, 7), (1, 0)),
        ((1, 0), (2, 0)),
        ((2, 5), (0, 7)),
    ];
    for (from, to) in cases {
        let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
        let range = span(&doc, from, to);
        format_characters(&mut doc, range);
        assert_formatted(&doc, range);
        let reopened = EditableDoc::from_docx_bytes(&doc.to_docx_bytes().unwrap()).unwrap();
        assert_formatted(&reopened, span(&reopened, from, to));
    }
}

/// The marks that a selection crosses take its character format, and the mark of the paragraph
/// where it ends, which it does not hold, keeps its own, as in Word.
#[test]
fn a_character_format_applies_to_the_marks_that_the_selection_holds() {
    let docx = make_minimal_docx(concat!(
        r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p/>"#,
        r#"<w:p><w:r><w:t>Two</w:t></w:r></w:p>"#,
    ));
    let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let ids = body_ids(&doc);
    format_characters(
        &mut doc,
        DocRange::new(
            DocPosition::new(StoryId::Body, ids[0], 1),
            DocPosition::new(StoryId::Body, ids[2], 2),
        ),
    );
    let mark = |index: usize| {
        let Some(BlockNode::Paragraph(para)) = doc.story(StoryId::Body).unwrap().blocks.get(index)
        else {
            panic!("paragraph {index}");
        };
        para.props
            .mark_run_props
            .as_deref()
            .and_then(|props| props.font_family.clone())
    };
    assert_eq!(mark(0).as_deref(), Some("Georgia"));
    assert_eq!(mark(1).as_deref(), Some("Georgia"));
    assert_eq!(mark(2), None);
    // The empty paragraph's next text takes its mark's format, as in Word.
    let caret = DocRange::collapsed(DocPosition::new(StoryId::Body, ids[1], 0));
    assert_formatted(&doc, caret);
}

/// A selection of part of a hyperlink or of a tracked insertion reads the runs that it holds:
/// the first of two runs is not bold where the second is, and a character format of the first
/// shows in the selection's formatting.
#[test]
fn a_selection_of_part_of_a_link_or_an_insertion_reads_only_its_runs() {
    let docx = make_minimal_docx(concat!(
        r#"<w:p><w:hyperlink w:anchor="here"><w:r><w:t>ab</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>cd</w:t></w:r></w:hyperlink></w:p>"#,
        r#"<w:p><w:ins w:id="1" w:author="A" w:date="2026-12-14T00:00:00Z"><w:r><w:t>ef</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>gh</w:t></w:r></w:ins></w:p>"#,
    ));
    for index in 0..2 {
        let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
        let id = body_ids(&doc)[index];
        let range = DocRange::new(
            DocPosition::new(StoryId::Body, id, 0),
            DocPosition::new(StoryId::Body, id, 2),
        );
        assert_eq!(doc.selection_format(range).unwrap().bold, TriState::Off);
        format_characters(&mut doc, range);
        assert_formatted(&doc, range);
    }
}

/// Under tracked changes, the marks that a selection crosses record their former formatting, as
/// their runs do, and the file keeps it.
#[test]
fn a_tracked_character_format_records_the_marks_former_formatting() {
    let docx = make_minimal_docx(concat!(
        r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Two</w:t></w:r></w:p>"#,
    ));
    let mut doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    doc.set_track_changes(Some(TrackingAuthor {
        author: "Alice".to_owned(),
        date: "2026-12-14T01:00:00Z".to_owned(),
    }));
    let ids = body_ids(&doc);
    let range = DocRange::new(
        DocPosition::new(StoryId::Body, ids[0], 1),
        DocPosition::new(StoryId::Body, ids[1], 2),
    );
    format_characters(&mut doc, range);
    assert_formatted(&doc, range);
    let out = doc.to_docx_bytes().unwrap();
    let xml = read_part_utf8(&out, "word/document.xml");
    let first = xml.split("</w:p>").next().unwrap();
    let mark = first
        .split("<w:pPr>")
        .nth(1)
        .and_then(|ppr| ppr.split("</w:pPr>").next())
        .unwrap_or_else(|| panic!("the first paragraph has no w:pPr: {first}"));
    assert!(
        mark.contains("<w:rFonts") && mark.contains("<w:rPrChange"),
        "{mark}"
    );
}

/// A run that names a theme font as well as a font draws the theme's font, which the theme
/// attribute names before the font, and the selection's formatting names that font too.
#[test]
fn the_selection_format_names_the_theme_font_that_a_run_draws() {
    let docx = make_minimal_docx(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/></w:rPr><w:t>One</w:t></w:r></w:p>"#,
    );
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let id = body_ids(&doc)[0];
    let range = DocRange::new(
        DocPosition::new(StoryId::Body, id, 0),
        DocPosition::new(StoryId::Body, id, 3),
    );
    let context = &doc.style_context;
    let theme_major = context
        .theme
        .latin_family(
            &crate::props::FontRef::MajorLatin,
            context.latin_theme_script,
        )
        .map(str::to_owned);
    assert!(theme_major.is_some());
    assert_ne!(theme_major.as_deref(), Some("Arial"));
    assert_eq!(
        doc.selection_format(range).unwrap().font_family,
        theme_major
    );
}

fn load_test_fonts() -> f_office_fonts::FontDb {
    let mut fonts = f_office_fonts::FontDb::new();
    for path in [
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            let _ = fonts.add_font(bytes);
        }
    }
    fonts
}

fn assert_table_layout_cells(out: &[u8], expected_len: usize, first: &str, second: &str) {
    assert_clean_package(out);
    let xml = read_part_utf8(out, "word/document.xml");
    assert!(xml.contains(first) && xml.contains(second));

    let fonts = load_test_fonts();
    let engine = crate::EditableLayoutEngine::open_bytes(
        out,
        crate::Options::default(),
        (&fonts, &crate::ArtPictures::default()),
    )
    .unwrap();
    let story = engine.text_map().story(crate::TextStory::Body);
    assert_eq!(story.len(), expected_len);
    if !fonts.is_empty() {
        assert_eq!(
            (story[0].text.as_str(), story[1].text.as_str()),
            (first, second)
        );
    }
}

#[test]
fn insert_table_builds_valid_ooxml_passes_package_check_and_layouts() {
    let mut doc = EditableDoc::blank().unwrap();
    let mut setup = doc.page_setup().clone();
    setup.width_twips = 12_240;
    setup.margin_left_twips = 1_440;
    setup.margin_right_twips = 1_440;
    doc.set_page_setup(setup).unwrap();

    let start = doc.start_position(StoryId::Body).unwrap();
    let cell00 = doc.insert_table(start, 3, 4).unwrap();
    let blocks = &doc.story(StoryId::Body).unwrap().blocks;
    let BlockNode::Table(tbl) = &blocks[0] else {
        panic!("expected BlockNode::Table at index 0");
    };
    assert_eq!(
        (
            cell00.story,
            cell00.offset,
            blocks.len(),
            tbl.rows.len(),
            tbl.col_widths_twips.len(),
            tbl.col_widths_twips.iter().copied().sum::<i32>(),
            tbl.rows[0].cells[0].paragraphs[0].id,
        ),
        (StoryId::Body, 0, 2, 3, 4, 9_360, cell00.node_id),
    );

    let after_type = doc.insert_text(cell00, "Cell A1", None).unwrap();
    doc.apply_run_format(DocRange::new(cell00, after_type), |p| p.bold = Some(true))
        .unwrap();
    let second_para = doc.split_paragraph(after_type).unwrap();
    let _ = doc.insert_text(second_para, "Line 2", None).unwrap();

    let out = doc.to_docx_bytes().unwrap();
    // 12 cells + 1 extra paragraph in cell (0,0) + 1 trailing body paragraph = 14 paragraphs.
    assert_table_layout_cells(&out, 14, "Cell A1", "Line 2");
}

#[test]
fn insert_table_mid_paragraph_and_end_preserves_siblings_and_undoes_o1() {
    let raw_p1 = "<w:p><w:r><w:t>Hello world</w:t></w:r></w:p>";
    let raw_p2 = "<w:p><w:r><w:t>Keep untouched</w:t></w:r></w:p>";
    let bytes = make_docx_with_body(&format!("{raw_p1}{raw_p2}"));
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let initial = doc.clone();

    let p1_id = doc.story(StoryId::Body).unwrap().blocks[0].id();
    let p2_id = doc.story(StoryId::Body).unwrap().blocks[1].id();
    let mid = DocPosition::new(StoryId::Body, p1_id, 5);

    let draft = doc.begin_story_undo(DocRange::collapsed(mid), false, false);
    let cell00 = doc.insert_table(mid, 2, 3).unwrap();
    let undo_patch = doc.finish_undo(draft);
    let after_insert = doc.clone();

    let out = doc.to_docx_bytes().unwrap();
    let xml = read_part_utf8(&out, "word/document.xml");
    assert_clean_package(&out);
    assert_eq!(
        (
            doc.body_block_count(),
            doc.paragraph(StoryId::Body, p1_id).unwrap().plain_text(),
            doc.paragraph(StoryId::Body, cell00.node_id)
                .unwrap()
                .plain_text(),
            doc.body_block_index(p2_id),
            doc.body_block_index(cell00.node_id),
            xml.contains(raw_p2),
        ),
        (4, "Hello".to_owned(), String::new(), Some(3), None, true),
    );

    let redo_patch = doc.apply_undo_patch(undo_patch);
    let restored_ok = doc == initial
        && doc.to_docx_bytes().unwrap() == bytes
        && doc.body_block_index(p2_id) == Some(1)
        && doc.paragraph(StoryId::Body, cell00.node_id).is_none();
    let _ = doc.apply_undo_patch(redo_patch);
    assert_eq!(
        (
            restored_ok,
            doc == after_insert,
            doc.paragraph(StoryId::Body, cell00.node_id).is_some(),
        ),
        (true, true, true),
    );
}

#[test]
fn insert_table_refuses_invalid_bounds_non_body_and_nested_tables() {
    let mut doc = EditableDoc::blank().unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();

    let bounds_rejected = [(0, 2), (2, 0), (21, 2), (2, 21)]
        .into_iter()
        .all(|(r, c)| {
            matches!(
                doc.insert_table(start, r, c),
                Err(EditRefusal::InvalidArgument(_))
            )
        });
    let non_body = DocPosition::new(StoryId::Header(0), start.node_id, 0);
    let non_body_rejected = matches!(
        doc.insert_table(non_body, 2, 2),
        Err(EditRefusal::InvalidArgument(_))
    );
    let stayed_clean = !doc.is_dirty();
    let cell00 = doc.insert_table(start, 2, 2).unwrap();
    let nested_rejected = matches!(
        doc.insert_table(cell00, 2, 2),
        Err(EditRefusal::InvalidArgument(_))
    );
    assert_eq!(
        (
            bounds_rejected,
            non_body_rejected,
            stayed_clean,
            nested_rejected
        ),
        (true, true, true, true),
    );
}
