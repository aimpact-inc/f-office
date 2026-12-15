//! Tests of the source queries: the plain text and the word count of the body and of a range,
//! the ranges that a search finds, the page setup of the section that holds a place, and the
//! formatting of a caret or a selection, the tab stops of a paragraph and the theme.

use f_office_xml::NodeKey;

use super::super::{
    BuiltInStyle, Edit, EditRange, FindQuery, FirstLine, HistoryMode, ListKind, PageOrientation,
    PageSetup, ParagraphProperty, Refusal, SourceDocument, TabStop, TabStopKind, TriState,
    WordCount,
};
use super::package::{open, word_package_styled};
use super::{at, source};
use crate::sources::StoryKey;
use crate::testing::{Builder, WordParts};
use crate::text_source::Affinity;
use crate::{Alignment, HighlightColor, LineSpacing, LinkTarget, VerticalAlign};

/// A body of a paragraph, a table of one cell, and two paragraphs, one with a line break.
const BODY: &str = concat!(
    "<w:p><w:r><w:t>One fish</w:t></w:r></w:p>",
    "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Two Fish</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
    "<w:p><w:r><w:t>red</w:t><w:br/><w:t>fishes</w:t></w:r></w:p>",
    "<w:p/>",
);

#[test]
fn the_plain_text_reads_the_paragraphs_and_cells_in_order() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    assert_eq!(source.plain_text(None), "One fish\nTwo Fish\nred\nfishes\n");
    let range = EditRange::new(
        at(paragraphs[0], 4, Affinity::After),
        at(paragraphs[2], 3, Affinity::Before),
    );
    assert_eq!(source.plain_text(Some(range)), "fish\nTwo Fish\nred");
    let within = EditRange::new(
        at(paragraphs[1], 1, Affinity::After),
        at(paragraphs[1], 3, Affinity::Before),
    );
    assert_eq!(source.plain_text(Some(within)), "wo");
}

#[test]
fn a_range_backwards_or_inside_a_character_has_no_text() {
    let source = source("<w:p><w:r><w:t>caf\u{e9}</w:t></w:r></w:p><w:p/>");
    let paragraphs = source.paragraphs();
    let backwards = EditRange::new(
        at(paragraphs[1], 0, Affinity::After),
        at(paragraphs[0], 0, Affinity::Before),
    );
    let inside = EditRange::new(
        at(paragraphs[0], 0, Affinity::After),
        at(paragraphs[0], 4, Affinity::Before),
    );
    assert_eq!(
        (
            source.plain_text(Some(backwards)),
            source.plain_text(Some(inside))
        ),
        (String::new(), String::new())
    );
}

#[test]
fn the_word_count_counts_the_body_or_the_range() {
    let source = source(BODY);
    let whole = source.word_count(None);
    assert_eq!(
        (
            whole.pages,
            whole.words,
            whole.chars_with_spaces,
            whole.chars_no_spaces,
            whole.paragraphs,
            whole.lines
        ),
        (1, 6, 26, 23, 4, 5)
    );
    let paragraphs = source.paragraphs();
    let range = EditRange::new(
        at(paragraphs[0], 4, Affinity::After),
        at(paragraphs[1], 3, Affinity::Before),
    );
    let part = source.word_count(Some(range));
    assert_eq!(
        (
            part.words,
            part.chars_with_spaces,
            part.paragraphs,
            part.lines
        ),
        (2, 7, 2, 2)
    );
    let caret = EditRange::caret(at(paragraphs[0], 4, Affinity::After));
    assert_eq!(source.word_count(Some(caret)), whole);
}

/// The matches of `query` in `source`, inside `within` when it is given, each as the index of
/// its paragraph in the body and its two offsets.
fn found(
    source: &SourceDocument,
    query: &FindQuery,
    within: Option<EditRange>,
) -> Vec<(Option<usize>, usize, usize)> {
    let paragraphs = source.paragraphs();
    source
        .find(query, within)
        .into_iter()
        .map(|range| {
            let paragraph = paragraphs.iter().position(|&p| p == range.start.paragraph);
            (paragraph, range.start.offset, range.end.offset)
        })
        .collect()
}

fn fish() -> FindQuery {
    FindQuery::new("fish".to_owned())
}

#[test]
fn the_counts_of_each_paragraph_add_up_to_the_count_of_the_body() {
    let source = source(BODY);
    let mut added = WordCount {
        pages: 1,
        ..WordCount::default()
    };
    for paragraph in source.paragraphs() {
        let mut count = WordCount::default();
        count.add_paragraph(source.text(paragraph).unwrap().text());
        assert_eq!((count.pages, count.paragraphs), (0, 1));
        added += count;
    }
    assert_eq!(added, source.word_count(None));
}

#[test]
fn find_matches_by_case_and_word() {
    let source = source(BODY);
    assert_eq!(
        found(&source, &fish(), None),
        vec![(Some(0), 4, 8), (Some(1), 4, 8), (Some(2), 4, 8)]
    );
    assert_eq!(
        found(&source, &fish().with_match_case(true), None),
        vec![(Some(0), 4, 8), (Some(2), 4, 8)]
    );
    assert_eq!(
        found(&source, &fish().with_whole_word(true), None),
        vec![(Some(0), 4, 8), (Some(1), 4, 8)]
    );
    assert_eq!(
        source.find(&FindQuery::new(String::new()), None),
        Vec::new()
    );
    let first = source.find(&fish(), None)[0];
    assert_eq!(
        (first.start.affinity, first.end.affinity),
        (Affinity::After, Affinity::Before)
    );
}

#[test]
fn find_in_a_range_keeps_the_matches_that_lie_wholly_in_it() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    let between = |first: usize, start: usize, last: usize, end: usize| {
        Some(EditRange::new(
            at(paragraphs[first], start, Affinity::After),
            at(paragraphs[last], end, Affinity::Before),
        ))
    };
    assert_eq!(
        found(&source, &fish(), between(0, 5, 2, 10)),
        vec![(Some(1), 4, 8), (Some(2), 4, 8)]
    );
    assert_eq!(
        found(&source, &fish(), between(0, 0, 2, 7)),
        vec![(Some(0), 4, 8), (Some(1), 4, 8)]
    );
    // The text around a match decides whether it is a whole word, also outside the range.
    assert_eq!(
        found(&source, &fish().with_whole_word(true), between(2, 0, 2, 8)),
        vec![]
    );
}

#[test]
fn the_page_setup_is_that_of_the_section_that_holds_the_place() {
    let source = source(concat!(
        "<w:p><w:r><w:t>first</w:t></w:r></w:p>",
        "<w:tbl><w:tr><w:tc><w:p><w:pPr><w:sectPr><w:pgSz w:w=\"1000\" w:h=\"2000\"/>",
        "</w:sectPr></w:pPr></w:p></w:tc></w:tr></w:tbl>",
        "<w:p><w:pPr><w:sectPr><w:pgSz w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"/>",
        "<w:pgMar w:top=\"720\" w:bottom=\"-1440\" w:left=\"1in\" w:right=\"900\" ",
        "w:header=\"360\" w:footer=\"400\" w:gutter=\"180\"/><w:cols w:space=\"360\"><w:col/><w:col/></w:cols>",
        "</w:sectPr></w:pPr></w:p>",
        "<w:p><w:r><w:t>second</w:t></w:r></w:p>",
        "<w:sectPr/>",
    ));
    let paragraphs = source.paragraphs();
    let first = source.page_setup(at(paragraphs[0], 0, Affinity::After));
    assert_eq!(
        (
            first.width_twips,
            first.height_twips,
            first.orientation,
            first.columns,
            first.column_space_twips
        ),
        (15_840, 12_240, PageOrientation::Landscape, 2, 360)
    );
    assert_eq!(
        (
            first.margin_top_twips,
            first.margin_bottom_twips,
            first.margin_left_twips,
            first.margin_right_twips,
            first.header_twips,
            first.footer_twips,
            first.gutter_twips
        ),
        (720, -1440, 1440, 900, 360, 400, 180)
    );
    // A section's properties in a table cell end no section: the cell's paragraph is in the
    // first section.
    assert_eq!(
        source.page_setup(at(paragraphs[1], 0, Affinity::After)),
        first
    );
    let last = paragraphs.len() - 1;
    assert_eq!(
        source.page_setup(at(paragraphs[last], 0, Affinity::After)),
        PageSetup::default()
    );
    assert_eq!(
        (
            PageSetup::default().width_twips,
            PageSetup::default().column_space_twips
        ),
        (12_240, 720)
    );
}

#[test]
fn the_page_setup_of_a_place_in_a_content_control_or_a_text_box() {
    let source = source(concat!(
        "<w:sdt><w:sdtContent><w:p><w:r><w:t>held</w:t></w:r></w:p>",
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="1000" w:h="2000"/></w:sectPr></w:pPr></w:p>"#,
        "</w:sdtContent></w:sdt>",
        "<w:p><w:r><w:pict><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:pict></w:r></w:p>",
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="3000" w:h="4000"/></w:sectPr></w:pPr></w:p>"#,
        r#"<w:sectPr><w:pgSz w:w="5000" w:h="6000"/></w:sectPr>"#,
    ));
    let paragraphs = source.paragraphs();
    let width = |paragraph| {
        source
            .page_setup(at(paragraph, 0, Affinity::After))
            .width_twips
    };
    assert_eq!(width(paragraphs[0]), 1000);
    assert_eq!(width(paragraphs[2]), 3000);
    let part = source.main();
    let pict = part
        .children(paragraphs[2])
        .flat_map(|run| part.children(run))
        .find(|&child| part.is(child, crate::ns::W, "pict"))
        .unwrap();
    let boxed = part.children(pict).next().unwrap();
    // A paragraph of another story is in no section of the body: it takes the body's own.
    assert_eq!(width(boxed), 5000);
}

#[test]
fn the_stories_are_the_body() {
    assert_eq!(source(BODY).stories(), vec![StoryKey::Body]);
}

/// The styles of the tests of the selection format: run defaults of 11 points, `Normal`, a
/// heading that keeps with the next paragraph in bold at 16 points, a bold character style, and
/// a table style whose first row is bold.
const STYLES: &str = concat!(
    r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>"#,
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>"#,
    r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>"#,
    r#"<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>"#,
    r#"<w:style w:type="table" w:styleId="Banded"><w:name w:val="Banded"/><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr></w:style>"#,
);

/// A heading; a paragraph of plain text, text of a character style and text of direct
/// formatting; an empty paragraph whose mark is bold; a table of two rows of one cell; and a
/// paragraph of direct paragraph formatting.
const FORMATTED: &str = concat!(
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t xml:space="preserve">plain </w:t></w:r>"#,
    r#"<w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>strong</w:t></w:r>"#,
    r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:i/><w:color w:val="FF0000"/><w:highlight w:val="yellow"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>red</w:t></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:rPr><w:b/></w:rPr></w:pPr></w:p>"#,
    r#"<w:tbl><w:tblPr><w:tblStyle w:val="Banded"/><w:tblLook w:val="0020" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/></w:tblPr>"#,
    r#"<w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>"#,
    r#"<w:tr><w:tc><w:p><w:r><w:t>top</w:t></w:r></w:p></w:tc></w:tr>"#,
    r#"<w:tr><w:tc><w:p><w:r><w:t>low</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="4320"/><w:tab w:val="left" w:pos="1440"/></w:tabs>"#,
    r#"<w:spacing w:before="120" w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:hanging="360"/><w:jc w:val="center"/></w:pPr>"#,
    r#"<w:r><w:t>set</w:t></w:r></w:p>"#,
);

/// The source of a package whose body holds `body`, with the styles [`STYLES`] and what `more`
/// adds, as a prepared document gives it.
fn formatted(body: &str, more: impl FnOnce(Builder) -> Builder) -> SourceDocument {
    open(&word_package_styled(body, STYLES, more))
}

/// The range from the place `from` of the paragraph `first` to the place `to` of `last`.
fn span(first: NodeKey, from: usize, last: NodeKey, to: usize) -> EditRange {
    EditRange::new(
        at(first, from, Affinity::After),
        at(last, to, Affinity::Before),
    )
}

/// The caret at the place `offset` of the paragraph `paragraph`.
fn caret(paragraph: NodeKey, offset: usize) -> EditRange {
    EditRange::caret(at(paragraph, offset, Affinity::After))
}

#[test]
fn the_selection_format_takes_styles_character_styles_and_own_formatting() {
    let source = formatted(FORMATTED, |builder| builder);
    let paragraphs = source.paragraphs();
    let format = |range| source.selection_format(range).unwrap();
    let heading = format(caret(paragraphs[0], 2));
    assert_eq!(
        (
            heading.bold,
            heading.style,
            heading.style_id.as_deref(),
            heading.font_size_half_pt,
            heading.keep_with_next
        ),
        (
            TriState::On,
            Some(BuiltInStyle::Heading(1)),
            Some("Heading1"),
            Some(32),
            true
        )
    );
    let plain_and_strong = format(span(paragraphs[1], 0, paragraphs[1], 12));
    assert_eq!(
        (
            plain_and_strong.bold,
            plain_and_strong.italic,
            plain_and_strong.font_size_half_pt,
            plain_and_strong.style
        ),
        (
            TriState::Mixed,
            TriState::Off,
            Some(22),
            Some(BuiltInStyle::Normal)
        )
    );
    let red = format(span(paragraphs[1], 12, paragraphs[1], 15));
    assert_eq!(
        (
            red.italic,
            red.text_color_hex.as_deref(),
            red.highlight,
            red.vertical_align,
            red.font_family.as_deref()
        ),
        (
            TriState::On,
            Some("FF0000"),
            Some(HighlightColor::Yellow),
            Some(VerticalAlign::Superscript),
            Some("Arial")
        )
    );
    // The heading's mark and text are bold, the plain text is not, and the styles differ.
    let across = format(span(paragraphs[0], 0, paragraphs[1], 5));
    assert_eq!(
        (across.bold, across.style, across.style_id),
        (TriState::Mixed, None, None)
    );
}

#[test]
fn a_caret_shows_the_text_before_it_or_the_mark_of_an_empty_paragraph() {
    let source = formatted(FORMATTED, |builder| builder);
    let paragraphs = source.paragraphs();
    let bold = |range| source.selection_format(range).unwrap().bold;
    assert_eq!(
        [
            bold(caret(paragraphs[1], 0)),
            bold(caret(paragraphs[1], 6)),
            bold(caret(paragraphs[1], 7)),
            bold(caret(paragraphs[1], 12)),
            bold(caret(paragraphs[2], 0)),
        ],
        [
            TriState::Off,
            TriState::Off,
            TriState::On,
            TriState::On,
            TriState::On
        ]
    );
}

#[test]
fn a_cell_takes_the_regions_of_its_table_style() {
    let source = formatted(FORMATTED, |builder| builder);
    let paragraphs = source.paragraphs();
    let bold = |paragraph| source.selection_format(caret(paragraph, 1)).unwrap().bold;
    assert_eq!(
        (bold(paragraphs[3]), bold(paragraphs[4])),
        (TriState::On, TriState::Off)
    );
}

#[test]
fn the_selection_format_shows_the_paragraph_values_and_tab_stops() {
    let source = formatted(FORMATTED, |builder| builder);
    let paragraph = source.paragraphs()[5];
    let format = source.selection_format(caret(paragraph, 1)).unwrap();
    assert_eq!(
        (
            format.alignment,
            format.line_spacing,
            format.space_before_twips,
            format.has_space_before,
            format.indent_start_twips,
            format.first_line
        ),
        (
            Some(Alignment::Center),
            Some(LineSpacing::Auto(360)),
            Some(120),
            true,
            Some(720),
            Some(FirstLine::Hanging(360))
        )
    );
    let stops = vec![
        TabStop::new(1440, TabStopKind::Left),
        TabStop::new(4320, TabStopKind::Right),
    ];
    assert_eq!(format.tab_stops, stops);
    assert_eq!(source.tab_stops(paragraph), stops);
}

#[test]
fn the_selection_format_shows_the_kind_and_level_of_lists() {
    let numbering = concat!(
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/></w:lvl>"#,
        r#"<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%2."/></w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    );
    let source = formatted(
        concat!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p>"#,
        ),
        |builder| {
            builder.word_part(
                "rIdNumbering",
                "numbering",
                "numbering.xml",
                "numbering",
                numbering,
            )
        },
    );
    let paragraphs = source.paragraphs();
    let list = |range| {
        let format = source.selection_format(range).unwrap();
        (format.list_kind, format.list_level)
    };
    assert_eq!(
        [
            list(caret(paragraphs[0], 1)),
            list(caret(paragraphs[1], 1)),
            list(span(paragraphs[0], 1, paragraphs[1], 1)),
        ],
        [
            (Some(ListKind::Bulleted), Some(0)),
            (Some(ListKind::Numbered), Some(1)),
            (None, None),
        ]
    );
}

#[test]
fn the_selection_format_names_the_hyperlink_that_an_edit_made() {
    let mut source = formatted(
        "<w:p><w:r><w:t>see the site now</w:t></w:r></w:p>",
        |builder| builder,
    );
    let paragraph = source.paragraphs()[0];
    source
        .apply(
            &[Edit::SetHyperlink {
                range: span(paragraph, 4, paragraph, 12),
                target: LinkTarget::External("https://example.com/".to_owned()),
                style: None,
                tooltip: None,
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let paragraph = source.paragraphs()[0];
    let link = |range| source.selection_format(range).unwrap().active_link_url;
    assert_eq!(
        (
            link(span(paragraph, 6, paragraph, 8)),
            link(caret(paragraph, 9)),
            link(caret(paragraph, 2))
        ),
        (
            Some("https://example.com/".to_owned()),
            Some("https://example.com/".to_owned()),
            None
        )
    );
}

#[test]
fn the_link_range_is_the_text_of_the_hyperlink_at_the_caret() {
    let mut source = formatted(
        "<w:p><w:r><w:t>see the site now and here</w:t></w:r></w:p>",
        |builder| builder,
    );
    let paragraph = source.paragraphs()[0];
    let link = |range, url: &str| Edit::SetHyperlink {
        range,
        target: LinkTarget::External(url.to_owned()),
        style: None,
        tooltip: None,
    };
    source
        .apply(
            &[
                link(span(paragraph, 4, paragraph, 12), "https://example.com/a"),
                link(span(paragraph, 12, paragraph, 16), "https://example.com/b"),
            ],
            None,
            HistoryMode::New,
        )
        .unwrap();
    let paragraph = source.paragraphs()[0];
    let range = |offset| {
        source
            .link_range(at(paragraph, offset, Affinity::After))
            .map(|range| (range.start.offset, range.end.offset))
    };
    // Inside the first link, at its start, and at the end that it shares with the second, the
    // range is the first link's; inside the second it is the second's; outside both none.
    assert_eq!(
        [
            range(2),
            range(4),
            range(8),
            range(12),
            range(14),
            range(20)
        ],
        [
            None,
            Some((4, 12)),
            Some((4, 12)),
            Some((4, 12)),
            Some((12, 16)),
            None
        ]
    );
}

#[test]
fn the_styles_are_read_again_after_an_edit_adds_one_and_after_its_undo() {
    let mut source = formatted("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", |builder| {
        builder
    });
    let paragraph = source.paragraphs()[0];
    let shown = |source: &SourceDocument| {
        let format = source.selection_format(caret(paragraph, 1)).unwrap();
        (format.style, format.bold, format.font_size_half_pt)
    };
    source
        .apply(
            &[
                Edit::AddStyle {
                    style: BuiltInStyle::Heading(2),
                },
                Edit::SetParagraphProperties {
                    range: caret(paragraph, 0),
                    properties: vec![ParagraphProperty::Style(Some("Heading2".to_owned()))],
                },
            ],
            None,
            HistoryMode::New,
        )
        .unwrap();
    assert_eq!(
        shown(&source),
        (Some(BuiltInStyle::Heading(2)), TriState::On, Some(26))
    );
    source.undo().unwrap();
    assert_eq!(
        shown(&source),
        (Some(BuiltInStyle::Normal), TriState::Off, Some(22))
    );
}

#[test]
fn a_selection_format_refuses_a_range_that_names_no_text() {
    let source = formatted(FORMATTED, |builder| builder);
    let paragraphs = source.paragraphs();
    let body = source.main().parent(paragraphs[0]).unwrap();
    assert_eq!(
        [
            source.selection_format(span(paragraphs[1], 0, paragraphs[0], 0)),
            source.selection_format(caret(body, 0)),
            source.selection_format(caret(paragraphs[0], 9)),
        ],
        [
            Err(Refusal::Backward),
            Err(Refusal::NoSuchParagraph),
            Err(Refusal::OffText)
        ]
    );
}

#[test]
fn a_source_without_its_reader_has_no_formats() {
    let source = source(BODY);
    let paragraph = source.paragraphs()[0];
    assert_eq!(
        source.selection_format(caret(paragraph, 0)),
        Err(Refusal::NoSuchPart)
    );
    assert_eq!(source.tab_stops(paragraph), Vec::new());
    assert_eq!(source.theme_fonts(), (None, None));
    assert_eq!(source.theme_colors(), [None; 10]);
}

#[test]
fn the_theme_of_a_document_without_one_is_the_template_s() {
    let source = formatted(FORMATTED, |builder| builder);
    let (headings, body) = source.theme_fonts();
    assert!(headings.is_some() && body.is_some());
    assert!(source.theme_colors().iter().all(Option::is_some));
}
