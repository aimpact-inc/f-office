//! Unit tests for [`super::EditableDoc`].

use std::fmt::Write as _;

use f_office_opc::{Limits, Package, write_new_package};

use super::*;
use crate::blank::BlankDocument;
use crate::testing::{word_2013_document, word_2013_paragraph, word_2013_table};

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
    let laid_out = laid_out_paragraphs(out, crate::TextStory::Body);
    assert!(
        laid_out[9].label_len > 0,
        "the bulleted paragraph shows a label"
    );
    assert!(
        laid_out[10].label_len > 0,
        "the numbered paragraph shows a label"
    );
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

const CARLITO: &[u8] = include_bytes!(concat!(
    env!(
        "F_OFFICE_UNIT_TEST_FONTS",
        "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
    ),
    "/Carlito-Regular.ttf"
));

/// A package whose main part declares the namespaces that Word 2013 and later write, with the
/// prefixes that they ignore, and holds `body`.
fn make_word_2013_docx(body: &str) -> Vec<u8> {
    word_2013_package(body, None)
}

/// The package of [`make_word_2013_docx`] with the footnotes part `footnotes`, when it is given,
/// which the main document names.
fn word_2013_package(body: &str, footnotes: Option<&str>) -> Vec<u8> {
    package_of(&word_2013_parts(body, footnotes))
}

/// The package of the parts `parts`, each a name and its XML.
fn package_of(parts: &[(&'static str, String)]) -> Vec<u8> {
    let slices: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    write_new_package(&slices, &Limits::default()).unwrap()
}

/// The parts of [`word_2013_package`].
fn word_2013_parts(body: &str, footnotes: Option<&str>) -> Vec<(&'static str, String)> {
    let xml = word_2013_document(body);
    let mut parts = BlankDocument::default().parts().unwrap();
    for (name, part) in &mut parts {
        match *name {
            "word/document.xml" => part.clone_from(&xml),
            // Word's own default font, for which the test font stands in.
            "word/styles.xml" => *part = part.replace("\"Arial\"", "\"Calibri\""),
            "[Content_Types].xml" if footnotes.is_some() => {
                *part = part.replace(
                    "</Types>",
                    concat!(
                        r#"<Override PartName="/word/footnotes.xml" ContentType="application/"#,
                        r#"vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#
                    ),
                );
            }
            "word/_rels/document.xml.rels" if footnotes.is_some() => {
                *part = part.replace(
                    "</Relationships>",
                    concat!(
                        r#"<Relationship Id="rId900" Type="http://schemas.openxmlformats.org/"#,
                        r#"officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#
                    ),
                );
            }
            _ => {}
        }
    }
    if let Some(footnotes) = footnotes {
        parts.push(("word/footnotes.xml", footnotes.to_owned()));
    }
    parts
}

/// The text of each paragraph of `laid_out`, the layout's text of a story.
fn laid_out_texts(laid_out: &[crate::StoryParagraph]) -> Vec<&str> {
    laid_out
        .iter()
        .map(|paragraph| paragraph.text.as_str())
        .collect()
}

/// The IDs of the top-level paragraphs of `story` of `doc`, in their order.
fn paragraph_ids(doc: &EditableDoc, story: StoryId) -> Vec<NodeId> {
    doc.story(story)
        .unwrap()
        .blocks
        .iter()
        .filter_map(|block| match block {
            BlockNode::Paragraph(own) => Some(own.id),
            BlockNode::Table(_) | BlockNode::Opaque(_) => None,
        })
        .collect()
}

/// Adds to `parts`, the parts of [`word_2013_parts`], the section's default header
/// `header1.xml`, whose root holds `content`.
fn add_default_header(parts: &mut Vec<(&'static str, String)>, content: &str) {
    for (name, part) in parts.iter_mut() {
        match *name {
            "word/document.xml" => {
                *part = part.replace(
                    r#"<w:sectPr w:rsidR="00A1B2C3">"#,
                    r#"<w:sectPr w:rsidR="00A1B2C3"><w:headerReference w:type="default" r:id="rId901"/>"#,
                );
            }
            "[Content_Types].xml" => {
                *part = part.replace(
                    "</Types>",
                    concat!(
                        r#"<Override PartName="/word/header1.xml" ContentType="application/"#,
                        r#"vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#
                    ),
                );
            }
            "word/_rels/document.xml.rels" => {
                *part = part.replace(
                    "</Relationships>",
                    concat!(
                        r#"<Relationship Id="rId901" Type="http://schemas.openxmlformats.org/"#,
                        r#"officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#
                    ),
                );
            }
            _ => {}
        }
    }
    parts.push((
        "word/header1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{}" xmlns:w14="{}" xmlns:mc="{}" mc:Ignorable="w14">{content}</w:hdr>"#,
            crate::ns::W,
            crate::ns::W14,
            crate::ns::MC,
        ),
    ));
}

/// Asserts that the paragraphs of `story` of `doc` and the paragraphs that the layout gives to
/// the story's text, `laid_out`, map one to one by their addresses: each laid-out paragraph has
/// the block that holds it, an editable paragraph has the same text as its laid-out paragraph,
/// and each editable paragraph is one laid-out paragraph, in the same order.
fn assert_paragraph_bijection(
    doc: &EditableDoc,
    story: StoryId,
    laid_out: &[crate::StoryParagraph],
) {
    let mut shown = Vec::new();
    for (index, paragraph) in laid_out.iter().enumerate() {
        let address = paragraph
            .address
            .as_ref()
            .unwrap_or_else(|| panic!("laid-out paragraph {index} has no address"));
        let block = doc
            .block_at_address(story, address)
            .unwrap_or_else(|| panic!("no block holds laid-out paragraph {index} at {address}"));
        if let BlockNode::Paragraph(own) = block {
            assert_eq!(
                own.plain_text(),
                paragraph.text,
                "text of paragraph {index}"
            );
            shown.push(own.id);
        }
    }
    let paragraphs = paragraph_ids(doc, story);
    assert_eq!(
        shown, paragraphs,
        "each editable paragraph is one laid-out paragraph, in order"
    );
}

/// A paragraph as Word 2013 and later write it whose mark is a tracked deletion, with `text` in
/// one run, or with no run when `text` is empty.
fn word_paragraph_deleted_mark(id: u32, text: &str) -> String {
    let run = if text.is_empty() {
        String::new()
    } else {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    format!(
        concat!(
            r#"<w:p w14:paraId="{id:08X}" w14:textId="{id:08X}" w:rsidR="00A1B2C3" w:rsidDel="00A1B2C3">"#,
            r#"<w:pPr><w:rPr><w:del w:id="{id}" w:author="A" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr>"#,
            r#"{run}</w:p>"#
        ),
        id = id,
        run = run
    )
}

/// Asserts, for each paragraph of `laid_out`, the layout's text of `story`, whose block is a
/// paragraph, that the text that `doc` gives it is its text after its list label, and that each
/// offset of its text past the label, on a character's boundary, maps to a position of `doc`
/// that maps back to the offset, or, for a position inside an inline node that `doc` keeps
/// whole, back to an offset that maps to the same position.
fn assert_laid_out_offsets(doc: &EditableDoc, story: StoryId, laid_out: &[crate::StoryParagraph]) {
    for (index, paragraph) in laid_out.iter().enumerate() {
        let head = paragraph.head();
        let Some(address) = &head.address else {
            continue;
        };
        let Some(BlockNode::Paragraph(_)) = doc.block_at_address(story, address) else {
            continue;
        };
        let label = paragraph.label_len as usize;
        assert_eq!(
            doc.laid_out_text(story, &head).as_deref(),
            paragraph.text.get(label..),
            "the text of laid-out paragraph {index}"
        );
        for offset in
            (label..=paragraph.text.len()).filter(|&at| paragraph.text.is_char_boundary(at))
        {
            let position = doc
                .position_at_laid_out(story, &head, offset)
                .unwrap_or_else(|| {
                    panic!("byte {offset} of laid-out paragraph {index} maps to no position")
                });
            let back = doc.laid_out_offset(story, &head, (position.node_id, position.offset));
            if inside_opaque(
                doc.paragraph(story, position.node_id).unwrap(),
                position.offset,
            ) {
                // A place inside an inline node that the editable document keeps whole, where an
                // edit is refused, maps back into that node's text, to a place that maps to it.
                let back = back.unwrap();
                assert_eq!(
                    doc.position_at_laid_out(story, &head, back),
                    Some(position),
                    "byte {offset} of laid-out paragraph {index}, inside a kept node, maps back to {back}"
                );
            } else {
                assert_eq!(
                    back,
                    Some(offset),
                    "byte {offset} of laid-out paragraph {index} maps back"
                );
            }
        }
    }
}

/// Whether the place `offset` of `paragraph` lies strictly inside an opaque inline node.
fn inside_opaque(paragraph: &ParagraphNode, offset: usize) -> bool {
    let mut start = 0;
    paragraph.children.iter().any(|child| {
        let len = child.text_len();
        let inside =
            matches!(child, InlineNode::Opaque(_)) && start < offset && offset < start + len;
        start += len;
        inside
    })
}

/// Asserts the places of the first two laid-out paragraphs of the body of
/// [`joined_paragraphs_show_in_the_laid_out_paragraph_of_the_next`], `heads`, in `doc`, whose
/// top-level paragraphs are `ids`.
fn assert_joined_places(doc: &EditableDoc, heads: &[crate::ParagraphHead], ids: &[NodeId]) {
    let first = &heads[0];
    assert_eq!(
        doc.block_at_address(StoryId::Body, first.address.as_ref().unwrap())
            .map(BlockNode::id),
        Some(ids[1]),
        "the block of the joined text is the paragraph whose mark stays"
    );
    assert_eq!(
        doc.laid_out_offset(StoryId::Body, first, (ids[0], 2)),
        Some(2)
    );
    assert_eq!(
        doc.laid_out_offset(StoryId::Body, first, (ids[1], 0)),
        Some(6)
    );
    assert_eq!(
        doc.position_at_laid_out(StoryId::Body, first, 5),
        Some(DocPosition::new(StoryId::Body, ids[0], 5))
    );
    assert_eq!(
        doc.position_at_laid_out(StoryId::Body, first, 6),
        Some(DocPosition::new(StoryId::Body, ids[1], 0)),
        "the place between two joined texts is the start of the later paragraph"
    );
    let second = &heads[1];
    assert_eq!(
        doc.laid_out_offset(StoryId::Body, second, (ids[3], 1)),
        Some(7)
    );
    assert_eq!(
        doc.position_at_laid_out(StoryId::Body, second, 11),
        Some(DocPosition::new(StoryId::Body, ids[4], 1))
    );
}

/// A paragraph whose mark is a tracked deletion joins the next paragraph in the layout's text,
/// once the reader takes the changes: the laid-out paragraph shows the text of each paragraph of
/// a chain of such paragraphs and then that of the paragraph whose mark stays, at the step of
/// that paragraph. Before a table, such a paragraph stays with what it holds, or goes with
/// nothing left in it.
#[test]
fn joined_paragraphs_show_in_the_laid_out_paragraph_of_the_next() {
    let body = [
        word_paragraph_deleted_mark(0x7101, "Alpha "),
        word_2013_paragraph(0x7102, "Beta"),
        word_paragraph_deleted_mark(0x7103, "Gamma "),
        word_paragraph_deleted_mark(0x7104, "Eps "),
        word_2013_paragraph(0x7105, "Delta"),
        word_paragraph_deleted_mark(0x7106, ""),
        word_2013_table(0x7107, &[word_2013_paragraph(0x7108, "Cell one")]),
        word_paragraph_deleted_mark(0x7109, "Zeta"),
        word_2013_table(0x710A, &[word_2013_paragraph(0x710B, "Cell two")]),
        word_2013_paragraph(0x710C, "End"),
    ]
    .concat();
    let docx = make_word_2013_docx(&body);
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Body);
    let texts = laid_out_texts(&laid_out);
    assert_eq!(
        texts,
        [
            "Alpha Beta",
            "Gamma Eps Delta",
            "Cell one",
            "Zeta",
            "Cell two",
            "End"
        ]
    );
    let heads: Vec<_> = laid_out.iter().map(crate::StoryParagraph::head).collect();
    let ids = paragraph_ids(&doc, StoryId::Body);
    let at: Vec<Option<usize>> = ids
        .iter()
        .map(|&id| doc.story_paragraph_index(StoryId::Body, id, &heads))
        .collect();
    // The empty paragraph before the first table goes; the others show where their text is.
    assert_eq!(
        at,
        [
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            None,
            Some(3),
            Some(5)
        ]
    );
    assert_joined_places(&doc, &heads, &ids);
    assert_laid_out_offsets(&doc, StoryId::Body, &laid_out);
}

/// A page break shows in the layout's text as the line end that ends its line, and a page break
/// that ends its paragraph shows nothing, as the paragraph keeps no line for its mark after it;
/// where the document keeps that line (`w:splitPgBreakAndParaMark` before compatibility mode
/// 15), the break ends its line there too.
#[test]
fn page_breaks_show_as_the_layout_shows_them() {
    let page_break = |id: u32, before: &str, after: &str| {
        let run = |text: &str| {
            if text.is_empty() {
                String::new()
            } else {
                format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
            }
        };
        format!(
            r#"<w:p w14:paraId="{id:08X}" w14:textId="{id:08X}">{}<w:r><w:br w:type="page"/></w:r>{}</w:p>"#,
            run(before),
            run(after)
        )
    };
    let body = [
        page_break(0x7201, "One", ""),
        page_break(0x7202, "Two", "Three"),
        page_break(0x7203, "", ""),
        word_2013_paragraph(0x7204, "Four"),
    ]
    .concat();
    let dropped = make_word_2013_docx(&body);
    let mut parts = word_2013_parts(&body, None);
    for (name, part) in &mut parts {
        if *name == "word/settings.xml" {
            *part = part
                .replace("<w:compat>", "<w:compat><w:splitPgBreakAndParaMark/>")
                .replace(r#"w:val="15""#, r#"w:val="14""#);
        }
    }
    let kept = package_of(&parts);
    for (docx, texts) in [
        (dropped, ["One", "Two\nThree", "", "Four"]),
        (kept, ["One\n", "Two\nThree", "\n", "Four"]),
    ] {
        let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
        let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Body);
        let laid = laid_out_texts(&laid_out);
        assert_eq!(laid, texts);
        assert_laid_out_offsets(&doc, StoryId::Body, &laid_out);
    }
}

/// A column break shows in the layout's text as the line end that ends its line; before
/// compatibility mode 15 a column break that starts a line of the body, at the start of its
/// paragraph or after another break, shows nothing, as the layout gives a line that holds only
/// the break no room. Where the target gives a page or column break in a table cell no effect,
/// the break shows nothing there; where a page or column break in a header ends its line as a
/// text-wrapping break does, it shows a line end there in every mode, also at the start of a
/// line and at the end of its paragraph.
#[test]
fn column_breaks_show_as_the_layout_shows_them() {
    let paragraph = |id: u32, inner: &str| {
        format!(r#"<w:p w14:paraId="{id:08X}" w14:textId="{id:08X}">{inner}</w:p>"#)
    };
    let text = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let column = r#"<w:r><w:br w:type="column"/></w:r>"#;
    let page = r#"<w:r><w:br w:type="page"/></w:r>"#;
    let line = "<w:r><w:br/></w:r>";
    let body = [
        paragraph(0x7301, &[column, &text("One")].concat()),
        paragraph(
            0x7302,
            &[text("Two"), column.to_owned(), text("Three")].concat(),
        ),
        paragraph(
            0x7303,
            &[
                text("Four"),
                line.to_owned(),
                column.to_owned(),
                text("Five"),
            ]
            .concat(),
        ),
        paragraph(0x7304, column),
        word_2013_table(
            0x7305,
            &[paragraph(
                0x7306,
                &[
                    text("Six"),
                    page.to_owned(),
                    column.to_owned(),
                    text("Seven"),
                ]
                .concat(),
            )],
        ),
        word_2013_paragraph(0x7307, "Eight"),
    ]
    .concat();
    let header = [
        paragraph(0x7311, &[column, &text("Nine")].concat()),
        paragraph(0x7312, &[text("Ten"), page.to_owned()].concat()),
    ]
    .concat();
    let package = |mode: &str| {
        let mut parts = word_2013_parts(&body, None);
        for (name, part) in &mut parts {
            if *name == "word/settings.xml" {
                *part = part.replace(r#"w:val="15""#, mode);
            }
        }
        add_default_header(&mut parts, &header);
        package_of(&parts)
    };
    for (docx, texts) in [
        (
            package(r#"w:val="15""#),
            [
                "\nOne",
                "Two\nThree",
                "Four\n\nFive",
                "\n",
                "SixSeven",
                "Eight",
            ],
        ),
        (
            package(r#"w:val="14""#),
            ["One", "Two\nThree", "Four\nFive", "", "SixSeven", "Eight"],
        ),
    ] {
        let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
        let map = laid_out_text_map(&docx);
        for (story, laid_out, texts) in [
            (StoryId::Body, map.story(crate::TextStory::Body), &texts[..]),
            (
                StoryId::Header(0),
                map.story(crate::TextStory::Header { page: 0 }),
                &["\nNine", "Ten\n"][..],
            ),
        ] {
            let laid = laid_out_texts(&laid_out);
            assert_eq!(laid, texts);
            assert_laid_out_offsets(&doc, story, &laid_out);
        }
    }
}

/// The list label at the start of a laid-out paragraph is the label that the layout draws, which
/// counts the items of the list in a table too: after a table whose cell holds the ninth item,
/// the next item shows the number 10, whose label is a byte longer than that of the item before.
#[test]
fn list_labels_are_those_that_the_layout_draws() {
    let numbering = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="8"/><w:numFmt w:val="decimal"/>"#,
        r#"<w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = [
        item("one"),
        format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            item("two")
        ),
        item("three"),
    ]
    .concat();
    let docx = make_docx_with_custom_parts(&body, None, Some(numbering));
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Body);
    let shown: Vec<(&str, u32)> = laid_out
        .iter()
        .map(|paragraph| (paragraph.text.as_str(), paragraph.label_len))
        .collect();
    assert_eq!(shown, [("8.\tone", 3), ("9.\ttwo", 3), ("10.\tthree", 4)]);
    assert_laid_out_offsets(&doc, StoryId::Body, &laid_out);
}

/// Inline markup shows in the editable document the text that the layout shows of it: a column
/// break is a break of its own with the line end that ends its line, in a paragraph of its own
/// too; and a hyperlink that holds proofing marks and a break, a tracked insertion that holds a
/// comment's marks and a smart tag, which the editable document keeps whole, show their text.
#[test]
fn inline_markup_shows_its_laid_out_text() {
    let body = [
        r#"<w:p><w:r><w:t>One</w:t></w:r><w:r><w:br w:type="column"/></w:r><w:r><w:t>Two</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#,
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:hyperlink w:anchor="here">"#,
            r#"<w:proofErr w:type="spellStart"/><w:r><w:t>Link</w:t></w:r><w:proofErr w:type="spellEnd"/>"#,
            r#"<w:r><w:br/><w:t>Next</w:t></w:r></w:hyperlink></w:p>"#
        ),
        concat!(
            r#"<w:p><w:commentRangeStart w:id="0"/><w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z">"#,
            r#"<w:r><w:t>Added</w:t></w:r><w:commentRangeEnd w:id="0"/>"#,
            r#"<w:r><w:commentReference w:id="0"/></w:r></w:ins></w:p>"#
        ),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">In </w:t></w:r>"#,
            r#"<w:smartTag w:uri="urn:schemas-microsoft-com:office:smarttags" w:element="place"><w:r><w:t>Town</w:t></w:r></w:smartTag></w:p>"#
        ),
    ]
    .concat();
    let docx = make_word_2013_docx(&body);
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let first = &doc.story(StoryId::Body).unwrap().blocks[0];
    let BlockNode::Paragraph(first) = first else {
        panic!("the first block is a paragraph");
    };
    assert!(
        first.children.iter().any(|child| matches!(
            child,
            InlineNode::Break {
                kind: BreakKind::Column,
                ..
            }
        )),
        "a column break is a break of its own"
    );
    let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Body);
    let texts = laid_out_texts(&laid_out);
    assert_eq!(
        texts,
        ["One\nTwo", "\n", "See Link\nNext", "Added", "In Town"]
    );
    assert_laid_out_offsets(&doc, StoryId::Body, &laid_out);
    let saved = doc.to_docx_bytes().unwrap();
    assert_eq!(saved, docx, "the untouched document saves to its own bytes");
}

/// The paragraphs that the layout of `docx` gives to the text of `story`.
fn laid_out_paragraphs(docx: &[u8], story: crate::TextStory) -> Vec<crate::StoryParagraph> {
    laid_out_text_map(docx).story(story)
}

/// The text map of the layout of `docx`.
fn laid_out_text_map(docx: &[u8]) -> crate::TextMap {
    let mut fonts = f_office_fonts::FontDb::new();
    fonts.add_font(CARLITO).unwrap();
    let package = Package::open(docx, &Limits::default()).unwrap();
    crate::layout_lines(
        &package,
        (&fonts, &crate::ArtPictures::default()),
        &crate::Options::default(),
    )
    .unwrap()
    .value
    .text_map
}

/// The blocks of an editable document hold the paragraphs of the layout's story text at their
/// addresses through the blocks that Word 2013 and later write: tables whose paragraphs carry
/// `w14` identifiers, tables in tables, content controls with `w15` properties, the shown branch
/// of markup compatibility, custom markup, deleted runs and pictures.
#[test]
fn blocks_hold_the_laid_out_paragraphs_through_word_2013_blocks() {
    let picture = concat!(
        r#"<w:p w14:paraId="0000A001" w14:textId="0000A001"><w:r><w:drawing>"#,
        r#"<wp:inline distT="0" distB="0" distL="0" distR="0" wp14:anchorId="0000A002" wp14:editId="0000A002">"#,
        r#"<wp:extent cx="457200" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/>"#,
        r#"<wp:docPr id="1" name="Picture 1"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>"#,
        r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
        r#"<pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="Picture 1"/><pic:cNvPicPr/></pic:nvPicPr>"#,
        r#"<pic:blipFill><a:blip r:embed="rId900"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
        r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
        r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    let deleted = concat!(
        r#"<w:p w14:paraId="0000A003" w14:textId="0000A003"><w:r><w:t xml:space="preserve">Kept </w:t></w:r>"#,
        r#"<w:del w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>"#
    );
    let nested = word_2013_table(
        0xB001,
        &[
            word_2013_paragraph(0xB002, "Inner one"),
            format!(
                "{}{}",
                word_2013_paragraph(0xB003, "Inner two"),
                word_2013_paragraph(0xB004, "Inner three")
            ),
        ],
    );
    let outer = word_2013_table(
        0xC001,
        &[
            format!("{}{deleted}", word_2013_paragraph(0xC002, "Cell one")),
            format!("{nested}{}", word_2013_paragraph(0xC003, "After inner")),
            picture.to_owned(),
        ],
    );
    let control = format!(
        concat!(
            r#"<w:sdt><w:sdtPr><w:id w:val="-1234567890"/><w15:appearance w15:val="hidden"/>"#,
            r#"<w:docPartObj><w:docPartGallery w:val="Cover Pages"/><w:docPartUnique/></w:docPartObj></w:sdtPr>"#,
            r#"<w:sdtEndPr/><w:sdtContent>{}{}{}</w:sdtContent></w:sdt>"#
        ),
        word_2013_paragraph(0xD001, "Control one"),
        word_2013_table(0xD002, &[word_2013_paragraph(0xD003, "Control cell")]),
        word_2013_paragraph(0xD004, "Control two"),
    );
    let alternate = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="w14">{}</mc:Choice><mc:Fallback>{}{}</mc:Fallback></mc:AlternateContent>"#,
        word_2013_paragraph(0xE001, "Shown branch"),
        word_2013_paragraph(0xE002, "Fallback one"),
        word_2013_paragraph(0xE003, "Fallback two"),
    );
    let custom = format!(
        r#"<w:customXml w:element="item">{}</w:customXml>"#,
        word_2013_paragraph(0xE004, "Custom markup")
    );
    let body = [
        word_2013_paragraph(0xF001, "Before"),
        outer,
        word_2013_paragraph(0xF002, "Between"),
        control,
        word_2013_paragraph(0xF003, "Middle"),
        alternate,
        custom,
        word_2013_paragraph(0xF004, "After"),
    ]
    .concat();
    let docx = make_word_2013_docx(&body);
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Body);
    // Each paragraph above, the shown branch once and no fallback paragraph.
    assert_eq!(laid_out.len(), 16);
    assert_paragraph_bijection(&doc, StoryId::Body, &laid_out);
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

/// The block of each note of the footnotes of `doc` whose text the layout shows in `laid_out`, in
/// its order, where each shown note's text ends with one of `texts` and its block holds that text.
fn shown_note_blocks(
    doc: &EditableDoc,
    laid_out: &[crate::StoryParagraph],
    texts: &[&str],
) -> Vec<NodeId> {
    let mut notes_shown = Vec::new();
    for paragraph in laid_out {
        let Some(address) = &paragraph.address else {
            continue;
        };
        let BlockNode::Opaque(block) = doc.block_at_address(StoryId::Footnotes, address).unwrap()
        else {
            panic!("the note at {address} is a paragraph block");
        };
        let shown: Vec<&str> = texts
            .iter()
            .copied()
            .filter(|text| paragraph.text.ends_with(text))
            .collect();
        assert_eq!(
            shown.len(),
            1,
            "the note at {address} shows one note's text"
        );
        assert!(
            block.raw_xml.contains(shown[0]),
            "the block of the note at {address} is the note that the layout shows"
        );
        notes_shown.push(block.id);
    }
    notes_shown
}

/// The notes of a notes story hold the paragraphs of the layout's text of the footnotes at their
/// addresses: a separator and a continuation separator hold none, each normal note holds its
/// own paragraph, and of two notes of one ID, the second right after the first, the one whose
/// text the layout shows holds it, and the note after them is the second note.
#[test]
fn note_blocks_hold_the_laid_out_notes_through_separators_and_a_repeated_id() {
    let note = |id: i32, paragraph: u32, text: &str| {
        format!(
            concat!(
                r#"<w:footnote w:id="{id}"><w:p w14:paraId="{paragraph:08X}" w14:textId="{paragraph:08X}">"#,
                r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>"#,
                r#"<w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:footnote>"#
            ),
            id = id,
            paragraph = paragraph,
            text = text
        )
    };
    let texts = ["First note", "Second note", "Repeated note"];
    let notes = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:footnotes xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#,
            r#" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#,
            r#" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14">"#,
            r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>"#,
            r#"<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#,
            "{}{}{}</w:footnotes>"
        ),
        note(1, 0x7001, texts[0]),
        note(1, 0x7003, texts[2]),
        note(2, 0x7002, texts[1]),
    );
    let reference = |id: i32| {
        format!(
            r#"<w:p><w:r><w:t>See</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
        )
    };
    let body = [reference(1), reference(2)].concat();
    let docx = word_2013_package(&body, Some(&notes));
    let doc = EditableDoc::from_docx_bytes(&docx).unwrap();
    let laid_out = laid_out_paragraphs(&docx, crate::TextStory::Footnotes);
    let notes_shown = shown_note_blocks(&doc, &laid_out, &texts);
    assert_eq!(notes_shown.len(), 2, "the layout shows two notes");
    assert_ne!(
        notes_shown[0], notes_shown[1],
        "each note has its own block"
    );
    let heads: Vec<_> = laid_out.iter().map(crate::StoryParagraph::head).collect();
    for (index, id) in notes_shown.iter().enumerate() {
        let at = doc.story_paragraph_index(StoryId::Footnotes, *id, &heads);
        assert_eq!(
            at.and_then(|at| laid_out.get(at)?.address.clone()),
            laid_out
                .iter()
                .filter_map(|paragraph| paragraph.address.clone())
                .nth(index),
            "note {index} starts at its laid-out paragraph"
        );
    }
    let text_map = laid_out_text_map(&docx);
    let stories = text_map.story_heads();
    assert!(stories.len() >= 2, "the body and the footnotes have heads");
    for (story, heads) in stories {
        let read: Vec<_> = text_map
            .story(story)
            .iter()
            .map(crate::StoryParagraph::head)
            .collect();
        assert_eq!(heads, read, "the heads of {story:?} are those of its text");
    }
}

#[test]
fn insert_column_break_and_horizontal_line_pass_package_check_and_round_trip() {
    let mut doc = EditableDoc::blank().unwrap();
    let p0 = doc.start_position(StoryId::Body).unwrap();
    let end = doc.insert_text(p0, "AlphaBeta", None).unwrap();

    // Column break in the middle of paragraph 0.
    let mid = DocPosition::new(StoryId::Body, p0.node_id, 5);
    let after_break = doc.insert_break(mid, BreakKind::Column).unwrap();
    assert_eq!(after_break.offset, 6);

    // Horizontal line splits mid-paragraph and places caret on clean trailing paragraph.
    let after_rule = doc.insert_horizontal_line(after_break).unwrap();
    let after_end_rule = doc
        .insert_horizontal_line(DocPosition::new(StoryId::Body, after_rule.node_id, 4))
        .unwrap();
    assert_eq!(after_end_rule.offset, 0);
    // Horizontal line on an empty paragraph converts it and moves caret to a fresh paragraph.
    let after_empty_rule = doc.insert_horizontal_line(after_end_rule).unwrap();
    assert_eq!(after_empty_rule.offset, 0);

    let out = doc.to_docx_bytes().unwrap();
    assert_clean_package(&out);
    let xml = read_part_utf8(&out, "word/document.xml");
    assert!(xml.contains(r#"<w:br w:type="column"/>"#));
    assert_eq!(
        xml.matches(
            r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#
        )
        .count(),
        3
    );

    // Round-trip re-open preserves BreakKind::Column and horizontal rule borders.
    let reopened = EditableDoc::from_docx_bytes(&out).unwrap();
    let body = reopened.story(StoryId::Body).unwrap();
    let BlockNode::Paragraph(first) = &body.blocks[0] else {
        panic!("expected paragraph");
    };
    assert!(first.children.iter().any(|node| matches!(
        node,
        InlineNode::Break {
            kind: BreakKind::Column,
            ..
        }
    )));
    let _ = end;
}

fn export_columns_xml(doc: &mut EditableDoc, columns: u8) -> (Vec<u8>, String) {
    doc.set_columns(columns).unwrap();
    let out = doc.to_docx_bytes().unwrap();
    assert_clean_package(&out);
    let xml = read_part_utf8(&out, "word/document.xml");
    (out, xml)
}

#[test]
fn set_columns_updates_sect_pr_in_schema_order_and_passes_package_check() {
    let raw = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Multi column text</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:pgNumType w:start="1"/><w:docGrid w:linePitch="360"/></w:sectPr></w:body></w:document>"#;
    let mut parts = BlankDocument::default().parts().unwrap();
    for (name, xml) in &mut parts {
        if *name == "word/document.xml" {
            *xml = raw.to_owned();
        }
    }
    let slices: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    let bytes = write_new_package(&slices, &Limits::default()).unwrap();
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    assert_eq!(doc.page_setup().columns, 1);

    // Reject invalid counts cleanly.
    let rejected = [0_u8, 46]
        .into_iter()
        .all(|n| matches!(doc.set_columns(n), Err(EditRefusal::InvalidArgument(_))));
    assert!(rejected);

    // Switch to 2 columns -> verify schema order (pgNumType < cols < docGrid) + PackageCheck 0.
    let (two_bytes, two_xml) = export_columns_xml(&mut doc, 2);
    let reopened_two = EditableDoc::from_docx_bytes(&two_bytes).unwrap();
    let (_, three_xml) = export_columns_xml(&mut doc, 3);
    let (one_bytes, one_xml) = export_columns_xml(&mut doc, 1);
    let reopened_one = EditableDoc::from_docx_bytes(&one_bytes).unwrap();
    assert_eq!(
        (
            two_xml.contains(r#"<w:cols w:num="2" w:space="720"/>"#),
            two_xml.find("<w:pgNumType") < two_xml.find("<w:cols"),
            two_xml.find("<w:cols") < two_xml.find("<w:docGrid"),
            reopened_two.page_setup().columns,
            reopened_two.page_setup().column_space_twips,
            three_xml.contains(r#"<w:cols w:num="3" w:space="720"/>"#),
            !one_xml.contains(r#"w:num=""#),
            reopened_one.page_setup().columns,
        ),
        (true, true, true, 2, 720, true, true, 1),
    );
}

/// The editable table at top-level block `idx` of the body.
fn body_table(doc: &EditableDoc, idx: usize) -> &TableNode {
    match &doc.story(StoryId::Body).unwrap().blocks[idx] {
        BlockNode::Table(table) => table,
        other => panic!("block {idx} is not an editable table: {other:?}"),
    }
}

/// The first paragraph of cell (`row`, `col`) of `table`.
fn cell_para(table: &TableNode, row: usize, col: usize) -> NodeId {
    table.rows[row].cells[col].paragraphs[0].id
}

/// The rows, the grid widths, and whether every row holds one cell of its grid column's width
/// for each grid column.
fn table_shape(table: &TableNode) -> (usize, Vec<i32>, bool) {
    let grid = table.rows.iter().all(|row| {
        row.cells
            .iter()
            .map(|cell| cell.width_twips)
            .eq(table.col_widths_twips.iter().copied())
    });
    (table.rows.len(), table.col_widths_twips.clone(), grid)
}

/// The counts of `w:gridCol`, `w:tr` and `w:tc` elements and the `w:tblW` width of the saved
/// main document of `docx`.
fn saved_table_counts(docx: &[u8]) -> (usize, usize, usize, Option<String>) {
    let xml = read_part_utf8(docx, "word/document.xml");
    let width = xml
        .split_once("<w:tblW w:w=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(width, _)| width.to_owned());
    (
        xml.matches("<w:gridCol ").count(),
        xml.matches("<w:tr>").count(),
        xml.matches("<w:tc>").count(),
        width,
    )
}

/// A blank document whose body is 9,361 twips wide and starts with an editable `rows` x `cols`
/// table, and the start of the table's first cell.
fn doc_with_table(rows: usize, cols: usize) -> (EditableDoc, DocPosition) {
    let mut doc = EditableDoc::blank().unwrap();
    let mut setup = doc.page_setup().clone();
    setup.width_twips = 12_241;
    setup.margin_left_twips = 1_440;
    setup.margin_right_twips = 1_440;
    doc.set_page_setup(setup).unwrap();
    let start = doc.start_position(StoryId::Body).unwrap();
    let cell00 = doc.insert_table(start, rows, cols).unwrap();
    (doc, cell00)
}

/// Applies `edit` at `range` as one undo step, checks that the saved package has no findings,
/// that Undo gives back the document and its bytes and that Redo gives back the edit, and
/// returns the caret.
fn table_edit_round_trip(doc: &mut EditableDoc, range: DocRange, edit: TableEdit) -> DocPosition {
    let before = doc.clone();
    let before_bytes = doc.to_docx_bytes().unwrap();
    let draft = doc.begin_story_undo(range, false, false);
    let caret = doc.edit_table(range, edit).unwrap();
    let undo = doc.finish_undo(draft);
    let after = doc.clone();
    let after_bytes = doc.to_docx_bytes().unwrap();
    assert_clean_package(&after_bytes);
    let redo = doc.apply_undo_patch(undo);
    assert!(
        *doc == before && doc.to_docx_bytes().unwrap() == before_bytes,
        "Undo of {edit:?} gives back the document"
    );
    let _ = doc.apply_undo_patch(redo);
    assert!(
        *doc == after && doc.to_docx_bytes().unwrap() == after_bytes,
        "Redo of {edit:?} gives back the edit"
    );
    caret
}

/// A 2 x 4 table from `doc_with_table` with bold text in cell (0, 1), and the starts of cells
/// (0, 0) and (0, 1).
fn table_with_bold_cell() -> (EditableDoc, DocPosition, DocPosition) {
    let (mut base, cell00) = doc_with_table(2, 4);
    let cell01 = DocPosition::new(StoryId::Body, cell_para(body_table(&base, 0), 0, 1), 0);
    let typed = base.insert_text(cell01, "B1", None).unwrap();
    base.apply_run_format(DocRange::new(cell01, typed), |p| p.bold = Some(true))
        .unwrap();
    assert_eq!(
        table_shape(body_table(&base, 0)),
        (2, vec![2_341, 2_340, 2_340, 2_340], true)
    );
    (base, cell00, cell01)
}

#[test]
fn table_edits_keep_the_grid_valid_and_undo_in_one_step() {
    let (base, cell00, cell01) = table_with_bold_cell();

    // The caret in cell (0, 0) copies the first column's 2,341 twips; in cell (0, 1) the
    // second's 2,340.
    // The caret's cell after the edit, and its text: a new cell is empty, and after a delete
    // the caret is in the cell that took the first deleted cell's place.
    let cases = [
        (
            cell00,
            TableEdit::InsertRowAbove,
            (3, vec![2_341, 2_340, 2_340, 2_340]),
            (0, 0),
            "",
        ),
        (
            cell01,
            TableEdit::InsertRowBelow,
            (3, vec![2_341, 2_340, 2_340, 2_340]),
            (1, 1),
            "",
        ),
        (
            cell00,
            TableEdit::InsertColumnLeft,
            (2, vec![2_341, 2_341, 2_340, 2_340, 2_340]),
            (0, 0),
            "",
        ),
        (
            cell01,
            TableEdit::InsertColumnRight,
            (2, vec![2_341, 2_340, 2_340, 2_340, 2_340]),
            (0, 2),
            "",
        ),
        (
            cell01,
            TableEdit::DeleteRow,
            (1, vec![2_341, 2_340, 2_340, 2_340]),
            (0, 1),
            "",
        ),
        (
            cell00,
            TableEdit::DeleteColumn,
            (2, vec![2_340, 2_340, 2_340]),
            (0, 0),
            "B1",
        ),
    ];
    for (at, edit, (rows, widths), (caret_row, caret_col), text) in cases {
        let mut doc = base.clone();
        let caret = table_edit_round_trip(&mut doc, DocRange::collapsed(at), edit);
        let table = body_table(&doc, 0);
        let out = doc.to_docx_bytes().unwrap();
        let cols = widths.len();
        let total: i32 = widths.iter().sum();
        assert_eq!(
            (
                table_shape(table),
                caret,
                saved_table_counts(&out),
                doc.paragraph(StoryId::Body, caret.node_id)
                    .unwrap()
                    .plain_text(),
            ),
            (
                (rows, widths, true),
                DocPosition::new(StoryId::Body, cell_para(table, caret_row, caret_col), 0),
                (cols, rows, rows * cols, Some(total.to_string())),
                text.to_owned(),
            ),
            "{edit:?}"
        );
    }
}

#[test]
fn new_rows_copy_paragraph_properties_and_deleted_columns_take_their_text() {
    let (base, cell00, cell01) = table_with_bold_cell();

    // A new row's cells take the properties of the paragraphs of the row they copy, with empty
    // text: the mark of the bold cell stays as it was, and no tracked change is copied.
    let mut doc = base.clone();
    let caret = doc
        .edit_table(DocRange::collapsed(cell01), TableEdit::InsertRowBelow)
        .unwrap();
    let source = &body_table(&doc, 0).rows[0].cells[1].paragraphs[0];
    let copy = doc.paragraph(StoryId::Body, caret.node_id).unwrap();
    assert_eq!(
        (
            copy.props.clone(),
            copy.children.len(),
            copy.props.ppr_change.is_none()
        ),
        (source.props.clone(), 0, true)
    );

    // The deleted column held the typed text; the table's layout has one paragraph per cell
    // and the body's last paragraph.
    let mut doc = base.clone();
    let _ = doc
        .edit_table(DocRange::collapsed(cell01), TableEdit::DeleteColumn)
        .unwrap();
    let out = doc.to_docx_bytes().unwrap();
    assert!(!read_part_utf8(&out, "word/document.xml").contains("B1"));
    let _ = doc
        .edit_table(DocRange::collapsed(cell00), TableEdit::InsertRowBelow)
        .unwrap();
    let start = DocPosition::new(StoryId::Body, cell_para(body_table(&doc, 0), 0, 0), 0);
    let _ = doc.insert_text(start, "A1", None).unwrap();
    // 3 rows of 3 cells and the body's last paragraph.
    assert_table_layout_cells(&doc.to_docx_bytes().unwrap(), 10, "A1", "");
}

#[test]
fn deleting_every_row_or_column_or_the_table_leaves_the_paragraph_after_it() {
    for edit in [
        TableEdit::DeleteRow,
        TableEdit::DeleteColumn,
        TableEdit::DeleteTable,
    ] {
        let (mut doc, cell00) = doc_with_table(1, 1);
        let after_id = doc.story(StoryId::Body).unwrap().blocks[1].id();
        let caret = table_edit_round_trip(&mut doc, DocRange::collapsed(cell00), edit);
        let out = doc.to_docx_bytes().unwrap();
        assert_eq!(
            (
                caret,
                doc.body_block_count(),
                saved_table_counts(&out),
                doc.is_in_table_cell(caret),
            ),
            (
                DocPosition::new(StoryId::Body, after_id, 0),
                1,
                (0, 0, 0, None),
                false,
            ),
            "{edit:?}"
        );
    }

    // A selection over two rows and two columns of a 3 x 3 table changes both of them.
    let (base, cell00) = doc_with_table(3, 3);
    let cell11 = DocPosition::new(StoryId::Body, cell_para(body_table(&base, 0), 1, 1), 0);
    let both = DocRange::new(cell11, cell00);
    let mut rows = base.clone();
    let _ = table_edit_round_trip(&mut rows, both, TableEdit::InsertRowBelow);
    let mut columns = base.clone();
    let _ = table_edit_round_trip(&mut columns, both, TableEdit::DeleteColumn);
    assert_eq!(
        (
            table_shape(body_table(&rows, 0)).0,
            table_shape(body_table(&columns, 0)).1,
        ),
        (5, vec![3_120]),
    );
}

#[test]
fn next_and_previous_cell_contents_follow_reading_order() {
    let (mut doc, cell00) = doc_with_table(2, 2);
    let table = body_table(&doc, 0);
    let [c01, c10, c11] = [(0, 1), (1, 0), (1, 1)].map(|(r, c)| cell_para(table, r, c));
    let at = |id| DocPosition::new(StoryId::Body, id, 0);
    let typed = doc.insert_text(at(c01), "ab", None).unwrap();
    let second = doc.split_paragraph(typed).unwrap();
    let end = doc.insert_text(second, "c", None).unwrap();
    let body_end = doc.end_position(StoryId::Body).unwrap();
    assert_eq!(
        (
            doc.next_cell_contents(cell00),
            doc.next_cell_contents(end),
            doc.next_cell_contents(at(c11)),
            doc.previous_cell_contents(at(c10)),
            doc.previous_cell_contents(cell00),
            doc.next_cell_contents(body_end),
            doc.is_in_table_cell(end),
            doc.is_in_table_cell(body_end),
        ),
        (
            Some(DocRange::new(at(c01), end)),
            Some(DocRange::collapsed(at(c10))),
            None,
            Some(DocRange::new(at(c01), end)),
            None,
            None,
            true,
            false,
        ),
    );
}

#[test]
fn table_edits_refuse_outside_editable_tables_and_keep_merged_cells_untouched() {
    let merged = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:vMerge/></w:tcPr><w:p/></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#,
        "<w:p><w:r><w:t>After</w:t></w:r></w:p>",
    );
    let bytes = make_docx_with_body(merged);
    let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
    let blocks = &doc.story(StoryId::Body).unwrap().blocks;
    let opaque = DocPosition::new(StoryId::Body, blocks[0].id(), 0);
    let after = DocPosition::new(StoryId::Body, blocks[1].id(), 0);
    let all_edits = [
        TableEdit::InsertRowAbove,
        TableEdit::InsertRowBelow,
        TableEdit::InsertColumnLeft,
        TableEdit::InsertColumnRight,
        TableEdit::DeleteRow,
        TableEdit::DeleteColumn,
        TableEdit::DeleteTable,
    ];
    for edit in all_edits {
        assert_eq!(
            (
                doc.edit_table(DocRange::collapsed(opaque), edit),
                doc.edit_table(DocRange::collapsed(after), edit),
            ),
            (
                Err(EditRefusal::OpaqueNode(OpaqueKind::Table)),
                Err(EditRefusal::InvalidArgument(
                    "Place the cursor in a table first.".to_owned()
                )),
            ),
            "{edit:?}"
        );
    }
    assert_eq!(
        (doc.is_dirty(), doc.to_docx_bytes().unwrap() == bytes),
        (false, true)
    );

    // Two tables, two stories, and tracked changes.
    let (mut doc, cell00) = doc_with_table(1, 1);
    let end = doc.end_position(StoryId::Body).unwrap();
    let second = doc.insert_table(end, 1, 1).unwrap();
    let header = DocPosition::new(StoryId::Header(0), cell00.node_id, 0);
    let before = doc.clone();
    let refusals = (
        doc.edit_table(DocRange::new(cell00, second), TableEdit::DeleteRow),
        doc.edit_table(DocRange::new(cell00, header), TableEdit::DeleteRow),
    );
    doc.set_track_changes(Some(TrackingAuthor {
        author: "Editor".to_owned(),
        date: "2026-12-15T00:00:00Z".to_owned(),
    }));
    let tracked = doc.edit_table(DocRange::collapsed(cell00), TableEdit::InsertRowAbove);
    doc.set_track_changes(None);
    assert_eq!(
        (refusals, tracked, doc == before),
        (
            (
                Err(EditRefusal::InvalidArgument(
                    "Select cells of one table only.".to_owned()
                )),
                Err(EditRefusal::CrossStorySelection),
            ),
            Err(EditRefusal::InvalidArgument(
                "Rows, columns and tables cannot be changed while changes are tracked.".to_owned()
            )),
            true,
        ),
    );
}
