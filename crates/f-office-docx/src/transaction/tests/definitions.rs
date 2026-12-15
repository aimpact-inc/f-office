//! Tests of the definitions that an edit adds when the document lacks them: a built-in style
//! written into the styles part once, with the style that it is based on, and into a styles
//! part that the edit makes; the definitions that later edits take from the new style, and
//! lose on its undo; and the lists of a blank document, which the source finds again in its
//! numbering part.

use super::super::{
    BuiltInStyle, Edit, EditPosition, EditRange, HistoryMode, ListDefinition, ParagraphProperty,
};
use super::package::{
    all_paragraphs, apply_checked, body, open, part_text, word_package, word_package_styled,
    word_package_unstyled,
};
use crate::blank::BlankDocument;
use crate::testing::WordParts;
use crate::text_source::Affinity;

/// The caret at the start of the first paragraph of `source`.
fn at_start(source: &super::super::SourceDocument) -> EditRange {
    EditRange::caret(EditPosition::new(
        all_paragraphs(source)[0],
        0,
        Affinity::After,
    ))
}

/// The style `Normal` as the edit writes it, the default paragraph style.
const NORMAL: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#;

#[test]
fn a_built_in_style_joins_the_styles_part_with_normal_when_it_lacks_both() {
    let styles = r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>"#;
    let original = word_package_styled(
        "<w:p><w:r><w:t>Part one</w:t></w:r></w:p>",
        styles,
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        vec![
            Edit::AddStyle {
                style: BuiltInStyle::Heading(2),
            },
            Edit::SetParagraphProperties {
                range: at_start(source),
                properties: vec![ParagraphProperty::Style(Some("Heading2".to_owned()))],
            },
        ]
    });
    let written = part_text(&applied.bytes, "word/styles.xml").unwrap();
    assert!(written.ends_with(&format!(
        r#"{styles}{NORMAL}<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="26"/><w:szCs w:val="26"/></w:rPr></w:style></w:styles>"#
    )));
    assert_eq!(applied.commit.changes.parts, ["word/styles.xml"]);
}

#[test]
fn the_table_and_the_link_styles_join_with_their_bases_when_the_part_lacks_them() {
    let styles = r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>"#;
    let original = word_package_styled(
        "<w:p><w:r><w:t>Part one</w:t></w:r></w:p>",
        styles,
        |builder| builder,
    );
    let applied = apply_checked(&original, |_| {
        vec![
            Edit::AddStyle {
                style: BuiltInStyle::Hyperlink,
            },
            Edit::AddStyle {
                style: BuiltInStyle::TableGrid,
            },
        ]
    });
    let written = part_text(&applied.bytes, "word/styles.xml").unwrap();
    // The default character style is there, so the link style comes alone; the default table
    // style is not, so it comes before the table style as the default of its type. The table
    // styles are those of a blank document.
    assert!(written.ends_with(&format!(
        concat!(
            r#"{styles}<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1" w:themeColor="hyperlink"/><w:u w:val="single"/></w:rPr></w:style>"#,
            "{normal_table}{grid}</w:styles>"
        ),
        styles = styles,
        normal_table = blank_style("TableNormal"),
        grid = blank_style("TableGrid"),
    )));
}

/// The element of the style `id` in the styles part of a blank document.
fn blank_style(id: &str) -> String {
    let parts = BlankDocument::default().parts().unwrap();
    let (_, styles) = parts
        .iter()
        .find(|(name, _)| *name == "word/styles.xml")
        .unwrap();
    let at = styles.find(&format!(r#" w:styleId="{id}""#)).unwrap();
    let start = styles[..at].rfind("<w:style ").unwrap();
    let end = at + styles[at..].find("</w:style>").unwrap() + "</w:style>".len();
    styles[start..end].to_owned()
}

#[test]
fn a_built_in_style_that_the_styles_part_has_changes_no_part() {
    let original = word_package("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", |builder| {
        builder
    });
    let applied = apply_checked(&original, |_| {
        vec![Edit::AddStyle {
            style: BuiltInStyle::Heading(1),
        }]
    });
    assert_eq!(applied.commit.changes.parts, Vec::<String>::new());
    assert_eq!(applied.source.changed_parts(), []);
}

#[test]
fn a_heading_level_outside_one_to_six_is_refused() {
    let mut source = open(&word_package("<w:p/>", |builder| builder));
    for level in [0, 7] {
        assert_eq!(
            source.apply(
                &[Edit::AddStyle {
                    style: BuiltInStyle::Heading(level),
                }],
                None,
                HistoryMode::New,
            ),
            Err(super::super::Refusal::InvalidValue)
        );
    }
}

#[test]
fn a_built_in_style_makes_the_styles_part_when_the_source_has_none() {
    let original = word_package_unstyled("<w:p><w:r><w:t>Report</w:t></w:r></w:p>");
    let applied = apply_checked(&original, |_| {
        vec![Edit::AddStyle {
            style: BuiltInStyle::Title,
        }]
    });
    let written = part_text(&applied.bytes, "word/styles.xml").unwrap();
    assert!(written.contains(&format!(
        r#"{NORMAL}<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/>"#
    )));
    let types = part_text(&applied.bytes, "[Content_Types].xml").unwrap();
    assert!(types.contains(
        r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#
    ));
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(relationships.contains("/relationships/styles\" Target=\"styles.xml\""));
    assert_eq!(
        applied.commit.changes.parts,
        [
            "[Content_Types].xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml"
        ]
    );
}

/// Splits the first paragraph of `source` at its end, as the Enter key there does.
fn enter_at_end(source: &mut super::super::SourceDocument) {
    let paragraph = all_paragraphs(source)[0];
    let end = source.text(paragraph).unwrap().text().len();
    source
        .apply(
            &[Edit::SplitParagraph {
                at: EditPosition::new(paragraph, end, Affinity::Before),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
}

/// Gives the first paragraph of `source` the style `Title`, with its definition when `define`.
fn title(source: &mut super::super::SourceDocument, define: bool) {
    let mut edits = Vec::new();
    if define {
        edits.push(Edit::AddStyle {
            style: BuiltInStyle::Title,
        });
    }
    edits.push(Edit::SetParagraphProperties {
        range: at_start(source),
        properties: vec![ParagraphProperty::Style(Some("Title".to_owned()))],
    });
    source.apply(&edits, None, HistoryMode::New).unwrap();
}

#[test]
fn later_edits_take_the_definitions_of_an_added_style_until_its_undo() {
    let mut source = open(&word_package_unstyled(
        "<w:p><w:r><w:t>Report</w:t></w:r></w:p>",
    ));
    title(&mut source, true);
    enter_at_end(&mut source);
    // The new paragraph follows the title in `Normal`, the default paragraph style.
    assert_eq!(
        body(&source),
        r#"<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p><w:p></w:p>"#
    );
    source.undo().unwrap();
    source.undo().unwrap();
    assert_eq!(source.changed_parts(), []);
    title(&mut source, false);
    enter_at_end(&mut source);
    // Without the styles part, no following style is known, and the new paragraph keeps the
    // style of the paragraph that it was split from.
    assert_eq!(
        body(&source),
        r#"<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr></w:p>"#
    );
}

#[test]
fn the_lists_of_a_blank_document_have_nine_levels_half_an_inch_apart() {
    let bullets = ListDefinition::bullets();
    let numbers = ListDefinition::numbers();
    assert_eq!(bullets.levels.len(), 9);
    assert_eq!(numbers.levels.len(), 9);
    let first = &bullets.levels[0];
    assert_eq!(
        (first.format.as_str(), first.text.as_str()),
        ("bullet", "\u{2022}")
    );
    assert_eq!((first.indent, first.hanging), (720, 360));
    let third = &numbers.levels[2];
    assert_eq!(
        (third.format.as_str(), third.text.as_str()),
        ("lowerRoman", "%3.")
    );
    assert_eq!(numbers.levels[8].indent, 6480);
}

/// A numbering part whose list `1` overrides its levels and whose list `2` does not, both of a
/// numbered list of a blank document.
const NUMBERING: &str = concat!(
    r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum>"#,
    r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/></w:lvlOverride></w:num>"#,
    r#"<w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num>"#,
);

#[test]
fn a_list_like_a_definition_is_found_again_without_overrides() {
    let original = word_package("<w:p><w:r><w:t>item</w:t></w:r></w:p>", |builder| {
        builder.word_part(
            "rIdNumbering",
            "numbering",
            "numbering.xml",
            "numbering",
            NUMBERING,
        )
    });
    let mut source = open(&original);
    assert_eq!(source.list_like(&ListDefinition::numbers()), Some(2));
    assert_eq!(source.list_like(&ListDefinition::bullets()), None);
    let range = at_start(&source);
    source
        .apply(
            &[Edit::NewList {
                range,
                list: ListDefinition::bullets(),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    assert_eq!(source.list_like(&ListDefinition::bullets()), Some(3));
    let unstyled = open(&word_package_unstyled("<w:p/>"));
    assert_eq!(unstyled.list_like(&ListDefinition::numbers()), None);
}
