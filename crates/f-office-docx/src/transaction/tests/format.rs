//! Tests of the edits of formatting: the properties of part of a run, of runs across
//! paragraphs and of paragraphs, written in the order of the schemas; the direct formatting
//! that clearing keeps; and the properties that the Format Painter copies.

use super::super::{
    Edit, EditPosition, EditRange, FirstLine, FontSlot, HistoryMode, ParagraphProperty, Refusal,
    RunProperty, TabStopKind,
};
use super::package::{all_paragraphs, apply_checked, body, open, read_texts, word_package};
use crate::params::MAX_TAB_STOP_POSITION;
use crate::text_source::Affinity;
use crate::{Alignment, BorderLine, BorderSide, BorderStyle, LineStyle, Underline};
use f_office_units::Length;

/// The range from the byte `start` of the paragraph `first` to the byte `end` of `last`.
const fn range(
    (first, start): (f_office_xml::NodeKey, usize),
    (last, end): (f_office_xml::NodeKey, usize),
) -> EditRange {
    EditRange::new(
        EditPosition::new(first, start, Affinity::After),
        EditPosition::new(last, end, Affinity::Before),
    )
}

#[test]
fn run_properties_split_the_run_and_take_the_order_of_the_schema() {
    let original = word_package(
        r#"<w:p><w:r><w:rPr><w:i/><w:color w:val="FF0000"/></w:rPr><w:t>Hello world</w:t></w:r></w:p>"#,
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::SetRunProperties {
            range: range((paragraph, 6), (paragraph, 11)),
            properties: vec![
                RunProperty::Size(Some(28)),
                RunProperty::Bold(Some(true)),
                RunProperty::Underline(Some(Underline::Single)),
                RunProperty::Font(FontSlot::Ascii, Some("Arial".to_owned())),
            ],
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:r><w:rPr><w:i/><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">Hello </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:rFonts w:ascii="Arial"/><w:b/><w:i/><w:color w:val="FF0000"/><w:sz w:val="28"/><w:u w:val="single"/></w:rPr><w:t>world</w:t></w:r></w:p>"#,
        )
    );
    assert_eq!(read_texts(&applied.bytes), ["Hello world"]);
}

#[test]
fn run_properties_across_paragraphs_reach_the_marks_between() {
    let original = word_package(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>",
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        vec![Edit::SetRunProperties {
            range: range((paragraphs[0], 1), (paragraphs[1], 2)),
            properties: vec![RunProperty::Italic(Some(true))],
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:pPr><w:rPr><w:i/></w:rPr></w:pPr><w:r><w:t>o</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>ne</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>tw</w:t></w:r><w:r><w:t>o</w:t></w:r></w:p>"#,
        )
    );
    assert_eq!(read_texts(&applied.bytes), ["one", "two"]);
}

#[test]
fn clearing_run_formatting_keeps_the_character_style() {
    let original = word_package(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Strong"/><w:b/><w:sz w:val="40"/></w:rPr><w:t>bold</w:t></w:r></w:p>"#,
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::ClearRunProperties {
            range: range((paragraph, 0), (paragraph, 4)),
        }]
    });
    assert_eq!(
        body(&applied.source),
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>bold</w:t></w:r></w:p>"#
    );
}

#[test]
fn paragraph_properties_take_the_order_of_the_schema_and_keep_the_others() {
    let original = word_package(
        r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="right"/><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        |builder| builder,
    );
    let rule = BorderLine::new(
        BorderStyle::Lines(LineStyle::Single),
        Length::from_eighth_points(6).unwrap(),
        Length::from_points(1).unwrap(),
        None,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::SetParagraphProperties {
            range: range((paragraph, 0), (paragraph, 0)),
            properties: vec![
                ParagraphProperty::Alignment(Some(Alignment::Center)),
                ParagraphProperty::Style(Some("Heading1".to_owned())),
                ParagraphProperty::SpaceAfter(Some(120)),
                ParagraphProperty::IndentStart(Some(720)),
                ParagraphProperty::FirstLine(Some(FirstLine::Hanging(360))),
                ParagraphProperty::Border(BorderSide::Bottom, Some(rule)),
            ],
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/>"#,
            r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#,
            r#"<w:spacing w:after="120"/><w:ind w:left="720" w:hanging="360"/><w:jc w:val="center"/>"#,
            r#"<w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        )
    );
}

#[test]
fn clearing_paragraph_formatting_keeps_the_style_the_mark_and_the_section() {
    let original = word_package(
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="0"/></w:numPr>"#,
            r#"<w:spacing w:after="0"/><w:jc w:val="center"/><w:rPr><w:i/></w:rPr></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        ),
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::ClearParagraphProperties {
            range: range((paragraph, 2), (paragraph, 2)),
        }]
    });
    assert_eq!(
        body(&applied.source),
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:rPr><w:i/></w:rPr></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#
    );
}

#[test]
fn the_format_painter_copies_the_run_properties_of_its_place() {
    let original = word_package(
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="00FF00"/></w:rPr><w:t>source</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>target</w:t></w:r></w:p>"#,
        ),
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        vec![Edit::CopyFormatting {
            from: EditPosition::new(paragraphs[0], 3, Affinity::After),
            to: range((paragraphs[1], 0), (paragraphs[1], 6)),
            paragraphs: false,
        }]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="00FF00"/></w:rPr><w:t>source</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="00FF00"/></w:rPr><w:t>target</w:t></w:r></w:p>"#,
        )
    );
}

#[test]
fn a_tab_stop_past_the_farthest_place_is_refused() {
    let mut source = open(&word_package("<w:p/>", |builder| builder));
    let paragraph = all_paragraphs(&source)[0];
    let set = |position| Edit::SetParagraphProperties {
        range: range((paragraph, 0), (paragraph, 0)),
        properties: vec![ParagraphProperty::Tab(position, None)],
    };
    for position in [MAX_TAB_STOP_POSITION + 1, -MAX_TAB_STOP_POSITION - 1] {
        assert_eq!(
            source
                .apply(&[set(position)], None, HistoryMode::New)
                .map(|_| ()),
            Err(Refusal::InvalidValue)
        );
    }
    for position in [MAX_TAB_STOP_POSITION, -MAX_TAB_STOP_POSITION] {
        assert!(
            source
                .apply(&[set(position)], None, HistoryMode::New)
                .is_ok()
        );
    }
}

#[test]
fn tab_stops_keep_the_order_of_their_places_and_go_with_the_last() {
    let original = word_package(
        concat!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="1440"/><w:tab w:val="right" w:pos="4320"/></w:tabs>"#,
            r#"<w:jc w:val="center"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>two</w:t></w:r></w:p>"#,
        ),
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        vec![
            Edit::SetParagraphProperties {
                range: range((paragraphs[0], 0), (paragraphs[0], 0)),
                properties: vec![
                    ParagraphProperty::Tab(2880, Some(TabStopKind::Center)),
                    ParagraphProperty::Tab(1440, None),
                    ParagraphProperty::Tab(4320, Some(TabStopKind::Decimal)),
                    ParagraphProperty::Tab(-360, Some(TabStopKind::Clear)),
                ],
            },
            Edit::SetParagraphProperties {
                range: range((paragraphs[1], 0), (paragraphs[1], 0)),
                properties: vec![ParagraphProperty::Tab(720, None)],
            },
        ]
    });
    assert_eq!(
        body(&applied.source),
        concat!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="clear" w:pos="-360"/><w:tab w:val="center" w:pos="2880"/>"#,
            r#"<w:tab w:val="decimal" w:pos="4320"/></w:tabs><w:jc w:val="center"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>two</w:t></w:r></w:p>"#,
        )
    );
}
