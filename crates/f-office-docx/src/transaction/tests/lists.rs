//! Tests of the edits of lists: a new list added to a numbering part that the edit makes, with
//! its relationship and content type; levels changed within their bounds; and a paragraph of a
//! list style taken out of its list.

use super::super::{Edit, EditPosition, EditRange, LevelDefinition, ListDefinition, ListPlace};
use super::package::{
    all_paragraphs, apply_checked, body, part_text, read_texts, word_package, word_package_styled,
};
use crate::testing::WordParts;
use crate::text_source::Affinity;

/// The range of the whole of the paragraphs `first` to `last`.
fn whole(source: &super::super::SourceDocument, first: usize, last: usize) -> EditRange {
    let paragraphs = all_paragraphs(source);
    let end = source.text(paragraphs[last]).unwrap().text().len();
    EditRange::new(
        EditPosition::new(paragraphs[first], 0, Affinity::After),
        EditPosition::new(paragraphs[last], end, Affinity::Before),
    )
}

/// A numbering part of one list `1` of a decimal level.
const NUMBERING: &str = concat!(
    r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/></w:lvl>"#,
    r#"<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2."/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum>"#,
    r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
);

#[test]
fn a_new_list_adds_the_numbering_part_with_its_relationship_and_content_type() {
    let original = word_package(
        "<w:p><w:r><w:t>first</w:t></w:r></w:p><w:p><w:r><w:t>second</w:t></w:r></w:p>",
        |builder| builder,
    );
    let bullets = ListDefinition::new(vec![
        LevelDefinition::new("bullet", "\u{F0B7}", 1, (720, 360)).with_font("Symbol"),
        LevelDefinition::new("bullet", "o", 1, (1440, 360)).with_font("Courier New"),
    ]);
    let applied = apply_checked(&original, |source| {
        vec![Edit::NewList {
            range: whole(source, 0, 1),
            list: bullets,
        }]
    });
    let reference = r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#;
    assert_eq!(
        body(&applied.source),
        format!(
            "<w:p>{reference}<w:r><w:t>first</w:t></w:r></w:p><w:p>{reference}<w:r><w:t>second</w:t></w:r></w:p>"
        )
    );
    let numbering = part_text(&applied.bytes, "word/numbering.xml").unwrap();
    assert!(numbering.contains(concat!(
        r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>"#,
        r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val=""#,
        "\u{F0B7}",
        r#""/><w:lvlJc w:val="left"/>"#,
        r#"<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol" w:hint="default"/></w:rPr></w:lvl>"#,
    )));
    assert!(
        numbering
            .ends_with(r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#)
    );
    let types = part_text(&applied.bytes, "[Content_Types].xml").unwrap();
    assert!(types.contains(
        r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#
    ));
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains("/relationships/numbering\" Target=\"numbering.xml\""));
    assert_eq!(read_texts(&applied.bytes), ["first", "second"]);
    assert_eq!(
        applied.commit.changes.parts,
        [
            "[Content_Types].xml",
            "word/_rels/document.xml.rels",
            "word/numbering.xml"
        ]
    );
}

/// A body of a list paragraph at `level`, a list paragraph at the last of the nine levels and a
/// paragraph of no list.
fn leveled_body(level: u8) -> String {
    format!(
        concat!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="8"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>plain</w:t></w:r></w:p>"#,
        ),
        level = level
    )
}

#[test]
fn a_level_change_moves_list_paragraphs_within_the_nine_levels() {
    let original = word_package(&leveled_body(0), |builder| {
        builder.word_part(
            "rIdNumbering",
            "numbering",
            "numbering.xml",
            "numbering",
            NUMBERING,
        )
    });
    let applied = apply_checked(&original, |source| {
        vec![Edit::ChangeListLevel {
            range: whole(source, 0, 2),
            levels: 1,
        }]
    });
    assert_eq!(body(&applied.source), leveled_body(1));
}

#[test]
fn a_paragraph_of_a_list_style_leaves_its_list_by_the_list_zero() {
    let item =
        r#"<w:p><w:pPr><w:pStyle w:val="ListNumber"/></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#;
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="ListNumber"><w:name w:val="List Number"/><w:basedOn w:val="Normal"/>"#,
        r#"<w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>"#,
    );
    let original = word_package_styled(item, styles, |builder| {
        builder.word_part(
            "rIdNumbering",
            "numbering",
            "numbering.xml",
            "numbering",
            NUMBERING,
        )
    });
    let applied = apply_checked(&original, |source| {
        vec![Edit::SetList {
            range: whole(source, 0, 0),
            list: None,
        }]
    });
    assert_eq!(
        body(&applied.source),
        r#"<w:p><w:pPr><w:pStyle w:val="ListNumber"/><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#
    );
    let again = apply_checked(&original, |source| {
        vec![Edit::SetList {
            range: whole(source, 0, 0),
            list: Some(ListPlace::new(1, 1)),
        }]
    });
    assert_eq!(
        body(&again.source),
        r#"<w:p><w:pPr><w:pStyle w:val="ListNumber"/><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#
    );
}
