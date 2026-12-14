//! The rules and the outcomes of the edit check, on small generated documents.

use f_office_docx::testing;

use super::{Case, EditOutcome, Made, edits, once_word, other_parts_kept};
use crate::Options;
use crate::edit::{At, Operation, Payload, Position};
use crate::test_fonts::carlito;

/// A styles part with the paragraph style `Heading1`.
const STYLES: &str =
    r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>"#;

/// The content types part of a test file, which a comment and a picture change.
const CONTENT_TYPES: &str = concat!(
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    "</Types>",
);

/// A test file of `body`, with the styles part of [`STYLES`] and a content types part.
fn file(body: &str) -> Vec<u8> {
    testing::docx(body)
        .relationship(testing::DOCUMENT, "styles", "styles", "styles.xml")
        .part("word/styles.xml", testing::word("styles", STYLES))
        .part("[Content_Types].xml", CONTENT_TYPES)
        .zip()
        .unwrap()
}

fn outcomes(body: &str) -> Vec<(Case, EditOutcome)> {
    edits(&file(body), &carlito(), &Options::base()).unwrap()
}

fn paragraph(ppr: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// A made operation whose new file lays out and keeps the other parts, with `blocks_confirmed`.
const fn made(blocks_confirmed: Option<bool>) -> EditOutcome {
    EditOutcome::Made(Made {
        lays_out: true,
        blocks_confirmed,
        other_parts_kept: true,
        note_kept: false,
    })
}

#[test]
fn takes_a_word_that_the_text_holds_once_and_no_brace_touches() {
    assert_eq!(once_word("The {PAGE} heading, heading Fees"), Some("Fees"));
    assert_eq!(once_word("PAGE {PAGE}"), None);
    assert_eq!(once_word("a bcd e"), None);
    assert_eq!(once_word("früh Grüße"), Some("früh"));
}

/// A table of the grid `columns` and the rows `rows`, the cells of each row with one paragraph
/// of each text, after the row properties of that row.
fn table(columns: usize, rows: &[(&str, &[&str])]) -> String {
    let mut xml = format!(
        "<w:tbl><w:tblGrid>{}</w:tblGrid>",
        r#"<w:gridCol w:w="2000"/>"#.repeat(columns)
    );
    for (properties, cells) in rows {
        xml.push_str("<w:tr><w:trPr>");
        xml.push_str(properties);
        xml.push_str("</w:trPr>");
        for text in *cells {
            xml.push_str("<w:tc>");
            xml.push_str(&paragraph("", text));
            xml.push_str("</w:tc>");
        }
        xml.push_str("</w:tr>");
    }
    xml + "</w:tbl>"
}

/// The operation of the rule of `case` in the file `docx`, in short: its verb, its address,
/// its range of text and its position.
fn operation(case: Case, docx: &[u8]) -> String {
    let blocks = crate::Document::open(docx, &carlito(), &Options::base())
        .unwrap()
        .value
        .text_blocks()
        .to_vec();
    let Operation {
        verb,
        at,
        text,
        pos,
        payload,
        ..
    } = case.operation(docx, &blocks).unwrap();
    let Some(At::Address(at)) = at else {
        panic!("{case:?}: {at:?}");
    };
    let mut short = format!("{} {at}", verb.name());
    for word in [text.as_deref(), pos.map(Position::name)]
        .into_iter()
        .flatten()
    {
        short.push(' ');
        short.push_str(word);
    }
    if let Some(Payload::Value(value)) = payload {
        short = format!("{short} {value:?}");
    }
    short
}

#[test]
fn makes_each_case_at_the_block_of_its_rule_and_checks_the_new_file() {
    let heading = r#"<w:pStyle w:val="Heading1"/>"#;
    let body = [
        "<w:p/>".to_owned(),
        paragraph(heading, "Title"),
        paragraph("", "Some text here"),
        table(1, &[("", &["In cell"])]),
        paragraph("", "Last words"),
    ]
    .concat();
    let docx = file(&body);
    let operations = [
        r#"replace p2 Title "[Title]""#,
        r#"add p2 Title after " [added]""#,
        "remove p2 Title",
        "remove p2",
        "add p2",
        "add p2 Title",
        "add p2 after",
        "add p2 append",
    ];
    for (case, expected) in Case::ALL.into_iter().zip(operations) {
        assert_eq!(operation(case, &docx), expected, "{case:?}");
    }
    let found = outcomes(&body);
    let expected = [
        made(Some(true)),
        made(Some(true)),
        made(Some(true)),
        made(None),
        made(None),
        made(None),
        made(Some(true)),
        made(Some(true)),
    ];
    let expected: Vec<_> = Case::ALL.into_iter().zip(expected).collect();
    assert_eq!(found, expected);
}

#[test]
fn counts_a_case_without_a_block_apart_from_a_refused_operation() {
    let found = outcomes("<w:p/>");
    assert!(
        found
            .iter()
            .all(|(_, outcome)| *outcome == EditOutcome::NoAddress),
        "{found:?}"
    );
    let crossing = "<w:p><w:r><w:t>Fe</w:t></w:r><w:hyperlink><w:r><w:t>es</w:t></w:r></w:hyperlink></w:p><w:p/>";
    assert_eq!(
        outcomes(crossing)[0],
        (
            Case::ReplaceText,
            EditOutcome::Refused("match crosses the edge of w:hyperlink".to_owned())
        )
    );
    let tracked = format!(
        r#"{}<w:p><w:ins w:id="1" w:author="a"><w:r><w:t>added</w:t></w:r></w:ins></w:p><w:p/>"#,
        paragraph("", "Plain words")
    );
    assert_eq!(
        outcomes(&tracked)[0],
        (
            Case::ReplaceText,
            EditOutcome::Made(Made {
                lays_out: true,
                blocks_confirmed: Some(true),
                other_parts_kept: true,
                note_kept: false,
            })
        )
    );
}

#[test]
fn keeps_other_parts_unless_the_case_changes_or_adds_them() {
    let before = file(&paragraph("", "words"));
    let more = testing::docx(&paragraph("", "other words"))
        .relationship(testing::DOCUMENT, "styles", "styles", "styles.xml")
        .part("word/styles.xml", testing::word("styles", STYLES))
        .part("[Content_Types].xml", CONTENT_TYPES)
        .part("word/media/image1.png", "png")
        .zip()
        .unwrap();
    assert!(other_parts_kept(Case::ReplaceText, &before, &before, false));
    assert!(!other_parts_kept(Case::ReplaceText, &before, &more, false));
    assert!(other_parts_kept(Case::InlineAfter, &before, &more, false));
    let restyled = testing::docx(&paragraph("", "words"))
        .relationship(testing::DOCUMENT, "styles", "styles", "styles.xml")
        .part("word/styles.xml", testing::word("styles", ""))
        .part("[Content_Types].xml", CONTENT_TYPES)
        .zip()
        .unwrap();
    assert!(!other_parts_kept(
        Case::InlineAfter,
        &before,
        &restyled,
        false
    ));
}
