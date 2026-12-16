//! The hyperlinks that a change touches, written as HYPERLINK fields: each way that a change
//! touches a hyperlink, the instruction's parts and their order, and the hyperlinks that stay.

use std::sync::Arc;

use f_office_xml::{Document as XmlDoc, Limits, XmlPart};

use super::touched_hyperlinks_as_fields;
use crate::redline::XML_ALIASES;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The paragraph `content` in a main part, rewritten; `None` when no hyperlink changed.
fn rewritten(content: &str) -> Option<String> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p>{content}</w:p></w:body></w:document>"#
    );
    let mut part =
        XmlPart::parse(Arc::from(xml.into_bytes()), &Limits::default(), XML_ALIASES).unwrap();
    let target = |id: &str| (id == "rId1").then(|| "https://example.com/guide".to_owned());
    touched_hyperlinks_as_fields(&mut part, &target)
        .unwrap()
        .then(|| {
            let out = String::from_utf8(part.to_bytes()).unwrap();
            let start = out.find("<w:p>").unwrap() + "<w:p>".len();
            let end = out.rfind("</w:p>").unwrap();
            out[start..end].to_owned()
        })
}

fn field(instruction_element: &str, instruction: &str, result: &str) -> String {
    format!(
        concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            "<w:r><w:{0}>{1}</w:{0}></w:r>",
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            "{2}",
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        ),
        instruction_element,
        instruction.replace('"', "&quot;"),
        result
    )
}

const GUIDE: &str = r#"HYPERLINK "https://example.com/guide" \h"#;
const INSERTED: &str = r#"<w:ins w:id="1" w:author="A" w:date="2026-12-01T00:00:00Z">"#;
const DELETED: &str = r#"<w:del w:id="2" w:author="A" w:date="2026-12-01T00:00:00Z">"#;

#[test]
fn a_hyperlink_that_no_change_touches_stays_an_element() {
    let untouched = r#"<w:hyperlink r:id="rId1"><w:r><w:t>guide</w:t></w:r></w:hyperlink>"#;
    let elsewhere = format!("{untouched}{INSERTED}<w:r><w:t>new</w:t></w:r></w:ins>");
    assert_eq!(rewritten(untouched), None);
    assert_eq!(rewritten(&elsewhere), None);
}

#[test]
fn a_change_inside_the_text_goes_into_the_field_result() {
    let inner = format!(
        r#"{INSERTED}<w:r><w:t xml:space="preserve">short </w:t></w:r></w:ins><w:r><w:t>guide</w:t></w:r>"#
    );
    let link = format!(r#"<w:hyperlink r:id="rId1">{inner}</w:hyperlink>"#);
    assert_eq!(rewritten(&link), Some(field("instrText", GUIDE, &inner)));
}

#[test]
fn a_hyperlink_inserted_or_deleted_whole_is_one_mark_around_the_field() {
    let inserted = format!(
        r#"<w:hyperlink r:id="rId1">{INSERTED}<w:r><w:t>guide</w:t></w:r></w:ins></w:hyperlink>"#
    );
    assert_eq!(
        rewritten(&inserted),
        Some(format!(
            "{INSERTED}{}</w:ins>",
            field("instrText", GUIDE, "<w:r><w:t>guide</w:t></w:r>")
        ))
    );
    let deleted = format!(
        r#"<w:hyperlink r:id="rId1">{DELETED}<w:r><w:delText>guide</w:delText></w:r></w:del></w:hyperlink>"#
    );
    assert_eq!(
        rewritten(&deleted),
        Some(format!(
            "{DELETED}{}</w:del>",
            field(
                "delInstrText",
                GUIDE,
                "<w:r><w:delText>guide</w:delText></w:r>"
            )
        ))
    );
    let within = format!(
        r#"{DELETED}<w:hyperlink r:id="rId1"><w:r><w:delText>guide</w:delText></w:r></w:hyperlink></w:del>"#
    );
    assert_eq!(
        rewritten(&within),
        Some(format!(
            "{DELETED}{}</w:del>",
            field(
                "delInstrText",
                GUIDE,
                "<w:r><w:delText>guide</w:delText></w:r>"
            )
        ))
    );
}

#[test]
fn the_instruction_names_the_target_bookmark_frame_and_tooltip_in_that_order() {
    let link = |attributes: &str| {
        format!(
            "<w:hyperlink{attributes}>{INSERTED}<w:r><w:t>guide</w:t></w:r></w:ins></w:hyperlink>"
        )
    };
    let instruction = |attributes: &str| {
        let out = rewritten(&link(attributes))?;
        let start = out.find("<w:instrText>")? + "<w:instrText>".len();
        Some(out[start..out.find("</w:instrText>")?].replace("&quot;", "\""))
    };
    assert_eq!(
        instruction(
            r#" r:id="rId1" w:anchor="part" w:tooltip="Open &quot;it&quot;" w:tgtFrame="_blank" w:history="1""#
        )
        .as_deref(),
        Some(r#"HYPERLINK "https://example.com/guide" \l "part" \t "_blank" \o "Open \"it\"""#)
    );
    assert_eq!(
        instruction(r#" w:anchor="part" w:history="0""#).as_deref(),
        Some(r#"HYPERLINK \l "part" \h"#)
    );
    assert_eq!(
        instruction(r#" r:id="rId1" w:history="true""#).as_deref(),
        Some(r#"HYPERLINK "https://example.com/guide""#)
    );
    assert_eq!(instruction(r#" r:id="rId9""#), None);
}

#[test]
fn a_part_whose_main_namespace_has_no_prefix_declares_one_for_the_field_attributes() {
    let xml = format!(
        r#"<document xmlns="{W}" xmlns:r="{R}"><body><p><hyperlink r:id="rId1"><ins w:id="1" xmlns:w="{W}" w:author="A"><r><t>guide</t></r></ins></hyperlink></p></body></document>"#
    );
    let mut part =
        XmlPart::parse(Arc::from(xml.into_bytes()), &Limits::default(), XML_ALIASES).unwrap();
    let target = |_: &str| Some("https://example.com/guide".to_owned());
    assert!(touched_hyperlinks_as_fields(&mut part, &target).unwrap());
    let out = String::from_utf8(part.to_bytes()).unwrap();
    assert!(out.contains(&format!(
        r#"<fldChar xmlns:w="{W}" w:fldCharType="begin"/>"#
    )));
    XmlDoc::parse_with_aliases(out.as_bytes(), &Limits::default(), XML_ALIASES).unwrap();
}
